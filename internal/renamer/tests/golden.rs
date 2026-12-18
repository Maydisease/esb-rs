// Replay the textual scope forests from tools/oracle/renamer/main.go.
use go_std::FxHashMap as HashMap;

use ast::{Ref, Symbol, SymbolMap};
use esbuild_renamer::*;
use js_ast::{Scope, ScopeId, ScopeTree, SymbolUse};

#[derive(Default)]
struct Forest<'a> {
    symbols: SymbolMap<'a>,
    trees: Vec<ScopeTree<'a>>,
    stable: Vec<u32>,
    uses: HashMap<Ref, SymbolUse>,
    decls: Vec<Ref>,
    refs: Vec<Ref>,
    top: Vec<Ref>,
}

fn number(text: &str) -> u32 {
    text.parse().unwrap()
}

fn place<'a>(scope: &mut Scope<'a>, key: &'a str, r: Ref) {
    match key.as_bytes()[0] {
        b'm' => {
            scope.members.insert(key.as_bytes(), js_ast::ScopeMember { r#ref: r, ..Default::default() });
        }
        b'g' => scope.generated.push(r),
        b'l' => scope.label.r#ref = r,
        b'd' => (), // Detached
        _ => panic!("placement {key}"),
    }
}

fn parse(input: &str) -> Forest<'_> {
    let mut f = Forest::default();
    for (source, file) in input.split('|').enumerate() {
        let fields: Vec<_> = file.split(';').collect();
        f.stable.push(number(fields[0]));
        let mut tree = ScopeTree::default();
        for p in fields[1].split(',') {
            let parent = (!p.starts_with('-')).then(|| ScopeId(number(p.trim_end_matches('!'))));
            let mut scope = Scope { parent, contains_direct_eval: p.ends_with('!'), ..Default::default() };
            scope.label.r#ref = ast::INVALID_REF;
            let id = tree.new_scope(scope);
            if let Some(parent) = parent {
                tree[parent].children.push(id);
            }
        }
        let mut symbols = Vec::new();
        // Use distinct suffixes as borrowed map keys even for identical symbol descriptions.
        let mut key = fields[2];
        for (inner, token) in fields[2].split_ascii_whitespace().enumerate() {
            let parts: Vec<_> = token.split(':').collect();
            let r = Ref { source_index: source as u32, inner_index: inner as u32 };
            let mut s = Symbol {
                original_name: parts[1].as_bytes(),
                kind: ast::SymbolOther,
                link: ast::AtomicRef::new(ast::INVALID_REF),
                ..Default::default()
            };
            match token.as_bytes()[1] {
                b'O' => (),
                b'U' => s.kind = ast::SymbolUnbound,
                b'F' => s.flags = ast::MUST_NOT_BE_RENAMED,
                b'J' => s.flags = ast::MUST_START_WITH_CAPITAL_LETTER_FOR_JSX,
                b'P' => s.kind = ast::SymbolPrivateField,
                b'S' => s.kind = ast::SymbolPrivateStaticGetSetPair,
                b'M' => s.kind = ast::SymbolMangledProp,
                b'L' => s.kind = ast::SymbolLabel,
                _ => panic!("kind {token}"),
            }
            if let Some(link) = parts.get(3) {
                let (src, idx) = link[1..].split_once('.').unwrap();
                let target = Ref { source_index: number(src), inner_index: number(idx) };
                if link.starts_with('=') {
                    s.set_link(target);
                } else {
                    s.namespace_alias = Some(Box::new(ast::NamespaceAlias { namespace_ref: target, alias: b"" }));
                }
            }
            if parts[2] != "-" {
                f.uses.insert(r, SymbolUse { count_estimate: number(parts[2].trim_end_matches('+')) });
                if parts[2].ends_with('+') {
                    f.decls.push(r);
                }
            }
            symbols.push(s);
            f.refs.push(r);
            let id = ScopeId(number(&parts[0][2..]));
            place(&mut tree[id], key, r);
            key = key[token.len()..].trim_start();
            if id == ScopeId(0) && !token.starts_with('d') {
                f.top.push(r);
            }
        }
        for copy in fields[3].split_ascii_whitespace() {
            let (scope, inner) = copy[1..].split_once('=').unwrap();
            let r = Ref { source_index: source as u32, inner_index: number(inner) };
            place(&mut tree[ScopeId(number(scope))], copy, r);
        }
        f.symbols.symbols_for_source.push(symbols);
        f.trees.push(tree);
    }
    f
}

impl Forest<'_> {
    fn names(&self, renamer: &dyn Renamer) -> String {
        format!(
            "[{}]",
            self.refs
                .iter()
                .map(|&r| String::from_utf8_lossy(renamer.name_for_symbol(r)))
                .collect::<Vec<_>>()
                .join(",")
        )
    }
}

fn check_tree(line: usize, fields: &[&str], words: &HashMap<Vec<u8>, u32>) {
    let mut f = parse(fields[1]);
    let roots: Vec<_> = f.trees.iter().map(|tree| (tree, ScopeId(0))).collect();
    let reserved = compute_reserved_names(&roots, &f.symbols);
    let mut extras: Vec<_> =
        reserved.keys().filter(|k| !words.contains_key(*k)).map(|k| std::str::from_utf8(k).unwrap()).collect();
    extras.sort();
    if extras.first() == Some(&"") {
        extras[0] = "<empty>";
    }
    assert_eq!(extras.join(","), fields[2], "reserved at {line}");
    assert!(reserved.values().all(|&v| v == 1));
    let mut first = ast::SlotCounts::default();
    let mut slots = Vec::new();
    for (tree, symbols) in f.trees.iter().zip(&mut f.symbols.symbols_for_source) {
        let counts = assign_nested_scope_slots(tree, ScopeId(0), symbols);
        first.union_max(counts);
        let [a, b, c, d] = counts.0;
        slots.push(format!("[{a} {b} {c} {d}]"));
        for s in symbols {
            let slot = s.nested_scope_slot;
            slots.push(if slot.is_valid() { slot.get_index().to_string() } else { "-".to_owned() });
        }
    }
    assert_eq!(slots.join(","), fields[6], "nested slots at {line}");
    let noop = new_no_op_renamer(&f.symbols);
    assert_eq!(f.names(&noop), fields[3], "no-op at {line}");
    let mut min = new_minify_renamer(&f.symbols, first, reserved.clone());
    let mut top = Vec::new();
    min.accumulate_symbol_use_counts(&mut top, &f.uses, &f.stable);
    for &r in &f.decls {
        min.accumulate_symbol_count(&mut top, r, 1, &f.stable);
    }
    top.sort_by_key(StableSymbolCount::sort_key);
    let order: Vec<_> = top
        .iter()
        .map(|s| format!("{}/{}.{}/{}", s.stable_source_index, s.r#ref.source_index, s.r#ref.inner_index, s.count))
        .collect();
    assert_eq!(order.join(","), fields[4], "stable counts at {line}");
    min.allocate_top_level_symbol_slots(&top);
    assert_eq!(f.names(&min), fields[5], "allocated at {line}");
    let mut minifier = ast::default_name_minifier_js();
    if !fields[7].is_empty() {
        let mut freq = ast::CharFreq::default();
        freq.scan(fields[7], 1);
        minifier = minifier.shuffle_by_char_freq(&freq);
    }
    min.assign_names_by_frequency(&minifier);
    assert_eq!(f.names(&min), fields[8], "minified at {line}");

    let mut num = new_number_renamer(&f.symbols, reserved);
    for &r in &f.top {
        num.add_top_level_symbol(r);
    }
    assert_eq!(f.names(&num), fields[9], "numbered top-level at {line}");
    let nested =
        f.trees.iter().enumerate().map(|(i, tree)| (i as u32, (tree, tree[ScopeId(0)].children.as_slice()))).collect();
    num.assign_names_by_scope(&nested);
    assert_eq!(f.names(&num), fields[10], "numbered nested at {line}");
}

fn check_exports(line: usize, fields: &[&str]) {
    let mut export = ExportRenamer::default();
    let mut renamed = Vec::new();
    let mut minified = Vec::new();
    for name in fields[1].split(',') {
        renamed.push(String::from_utf8(export.next_renamed_name(name.as_bytes())).unwrap());
        minified.push(export.next_minified_name());
    }
    assert_eq!(renamed.join(","), fields[2], "renamed exports at {line}");
    assert_eq!(minified.join(","), fields[3], "minified exports at {line}");
}

fn check_invalid(line: usize, fields: &[&str]) {
    let raw: Vec<_> =
        (0..fields[1].len()).step_by(2).map(|i| u8::from_str_radix(&fields[1][i..i + 2], 16).unwrap()).collect();
    // The name is the original bytes, including truncated rune sequences, like in Go
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0].push(Symbol {
        kind: if fields[2] == "true" { ast::SymbolPrivateField } else { ast::SymbolOther },
        original_name: &raw,
        link: ast::AtomicRef::new(ast::INVALID_REF),
        ..Default::default()
    });
    let mut num = new_number_renamer(&symbols, HashMap::default());
    num.add_top_level_symbol(Ref::default());
    assert_eq!(num.name_for_symbol(Ref::default()), fields[3].as_bytes(), "invalid name at {line}");
}

#[test]
fn golden() {
    let words = compute_reserved_names(&[], &SymbolMap::default());
    for (i, row) in include_str!("golden/renamer.tsv").lines().enumerate() {
        let fields: Vec<_> = row.split('\t').collect();
        match fields[0] {
            "words" => {
                let mut keys: Vec<_> = words.keys().map(|k| std::str::from_utf8(k).unwrap()).collect();
                keys.sort();
                assert_eq!(keys.join(","), fields[1]);
            }
            "tree" => check_tree(i + 1, &fields, &words),
            "exports" => check_exports(i + 1, &fields),
            "invalid" => check_invalid(i + 1, &fields),
            _ => panic!("unknown row {row}"),
        }
    }
}

// There are no package tests in internal/renamer at the pinned commit.
// Reconstruct the symbol/scope inputs of the renaming cases from
// internal/bundler_tests/bundler_default_test.go and check the names in
// snapshots/snapshots_default.txt independently of the randomized oracle.
fn assigned(input: &str, histogram: &str) -> (String, String) {
    let mut f = parse(input);
    let mut first = ast::SlotCounts::default();
    for (tree, symbols) in f.trees.iter().zip(&mut f.symbols.symbols_for_source) {
        first.union_max(assign_nested_scope_slots(tree, ScopeId(0), symbols));
    }
    let mut num = new_number_renamer(&f.symbols, HashMap::default());
    for &r in &f.top {
        num.add_top_level_symbol(r);
    }
    num.assign_names_by_scope(
        &f.trees.iter().enumerate().map(|(i, t)| (i as u32, (t, t[ScopeId(0)].children.as_slice()))).collect(),
    );
    let mut min = new_minify_renamer(&f.symbols, first, HashMap::default());
    let mut top = Vec::new();
    min.accumulate_symbol_use_counts(&mut top, &f.uses, &f.stable);
    top.sort_by_key(StableSymbolCount::sort_key);
    min.allocate_top_level_symbol_slots(&top);
    let mut freq = ast::CharFreq::default();
    freq.scan(histogram, 1);
    min.assign_names_by_frequency(&ast::default_name_minifier_js().shuffle_by_char_freq(&freq));
    (f.names(&num), f.names(&min))
}

#[test]
fn rename_nested_var() {
    let (numbered, _) = assigned(
        "0;-,0,0;mO0:foo:1 mO0:topLevel:1 mO0:nested:1 mO0:fn:1 mO2:inner:1;m1=2|\
         1;-,0,0;mO0:topLevel:1 mO0:nested:1 mO0:fn:1 mO2:inner:1;m1=1",
        "",
    );
    assert_eq!(numbered, "[foo,topLevel,nested,fn,inner,topLevel2,nested2,fn2,inner]");
}

#[test]
fn rename_and_minify_private_identifiers_no_bundle() {
    let (numbered, minified) = assigned(
        "0;-,0,1,0,3;mP1:#foo:1 mP2:#foo:1 mP2:#foo2:1 mP2:#bar:1 mP1:#bar:1 \
         mP3:#foo:1 mP4:#foo2:1 mP4:#foo:1 mP4:#bar:1 mP3:#bar:1;",
        "aaaaaoooosssffr",
    );
    assert_eq!(numbered, "[#foo,#foo2,#foo22,#bar2,#bar,#foo,#foo2,#foo3,#bar2,#bar]");
    assert_eq!(minified, "[#a,#s,#f,#r,#o,#a,#s,#f,#r,#o]");
}

#[test]
fn rename_and_minify_sibling_labels_no_bundle() {
    // These labels should all share the same minified names
    let (numbered, minified) =
        assigned("0;-,0,1,0,3,0,5;lL1:foo:1 lL2:bar:1 lL3:foo2:1 lL4:bar2:1 lL5:foo:1 lL6:bar:1;", "");
    assert_eq!(numbered, "[foo,bar,foo2,bar2,foo,bar]");
    assert_eq!(minified, "[a,b,a,b,a,b]");
}

#[test]
fn minify_nested_labels_no_bundle() {
    let mut parents = vec!["-".to_owned()];
    let mut labels = Vec::new();
    for i in 1..=333 {
        parents.push((i - 1).to_string());
        labels.push(format!("lL{i}:L{i:03}:1"));
    }
    let (_, minified) = assigned(&format!("0;{};{};", parents.join(","), labels.join(" ")), "nl");
    assert!(minified.starts_with("[l,n,a,b,c,d,e,f,g,h,i,j,k,m,o,p,"));
    assert!(minified.contains(",en,fn,gn,hn,jn,kn,")); // "in" is a keyword
    assert!(minified.ends_with(",Zc,_c,$c,ld,nd,ad,bd,cd,dd,ed,fd,gd,hd]"));
}
