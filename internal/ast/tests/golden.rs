//! Compares this crate against output captured from the real Go
//! implementation. Regenerate the data with "tools/run_oracle.sh ast".

use std::collections::HashMap;

use esbuild_ast as ast;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

const IMPORT_KINDS: [ast::ImportKind; 8] = [
    ast::ImportEntryPoint,
    ast::ImportStmt,
    ast::ImportRequire,
    ast::ImportDynamic,
    ast::ImportRequireResolve,
    ast::ImportAt,
    ast::ImportComposesFrom,
    ast::ImportURL,
];

const SYMBOL_KINDS: [ast::SymbolKind; 28] = [
    ast::SymbolUnbound,
    ast::SymbolHoisted,
    ast::SymbolHoistedFunction,
    ast::SymbolCatchIdentifier,
    ast::SymbolGeneratorOrAsyncFunction,
    ast::SymbolArguments,
    ast::SymbolClass,
    ast::SymbolClassInComputedPropertyKey,
    ast::SymbolPrivateField,
    ast::SymbolPrivateMethod,
    ast::SymbolPrivateGet,
    ast::SymbolPrivateSet,
    ast::SymbolPrivateGetSetPair,
    ast::SymbolPrivateStaticField,
    ast::SymbolPrivateStaticMethod,
    ast::SymbolPrivateStaticGet,
    ast::SymbolPrivateStaticSet,
    ast::SymbolPrivateStaticGetSetPair,
    ast::SymbolLabel,
    ast::SymbolTSEnum,
    ast::SymbolTSNamespace,
    ast::SymbolImport,
    ast::SymbolConst,
    ast::SymbolInjected,
    ast::SymbolMangledProp,
    ast::SymbolGlobalCSS,
    ast::SymbolLocalCSS,
    ast::SymbolOther,
];

fn parse_ref(text: &str) -> ast::Ref {
    let (source_index, inner_index) = text.split_once(':').unwrap();
    ast::Ref { source_index: source_index.parse().unwrap(), inner_index: inner_index.parse().unwrap() }
}

fn flag(value: bool) -> &'static str {
    if value {
        "1"
    } else {
        "0"
    }
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/ast.tsv");
    let mut counts: HashMap<&str, usize> = HashMap::new();

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        *counts.entry(f[0]).or_default() += 1;

        match f[0] {
            "importkind" => {
                let index: usize = f[1].parse().unwrap();
                let kind = IMPORT_KINDS[index];
                assert_eq!(kind as usize, index, "{context}");
                assert_eq!(kind.string_for_metafile(), f[2], "{context}");
                assert_eq!(flag(kind.is_from_css()), f[3], "{context}");
                assert_eq!(flag(kind.must_resolve_to_css()), f[4], "{context}");
            }

            "symbolkind" => {
                let index: usize = f[1].parse().unwrap();
                let kind = SYMBOL_KINDS[index];
                assert_eq!(kind as usize, index, "{context}");
                let symbol = ast::Symbol { kind, flags: ast::SymbolFlags(f[2].parse().unwrap()), ..Default::default() };
                let actual = [
                    flag(kind.is_private()).to_string(),
                    flag(kind.is_hoisted()).to_string(),
                    flag(kind.is_hoisted_or_function()).to_string(),
                    flag(kind.is_function()).to_string(),
                    flag(kind.is_unbound_or_injected()).to_string(),
                    (symbol.slot_namespace() as u8).to_string(),
                ];
                assert_eq!(actual.to_vec(), f[3..9].to_vec(), "{context}: {kind:?}");
            }

            "index32" => {
                let i = ast::make_index32(f[1].parse().unwrap());
                assert_eq!(flag(i.is_valid()), f[2], "{context}");
                assert_eq!(i.get_index().to_string(), f[3], "{context}");
                assert_eq!(flag(ast::Index32::default().is_valid()), f[4], "{context}");
            }

            "minifier" => {
                let is_js = f[1] == "1";
                let scans: usize = f[2].parse().unwrap();
                let mut freq = ast::CharFreq::default();
                for j in 0..scans {
                    freq.scan(unhex(f[3 + j * 2]), f[4 + j * 2].parse().unwrap());
                }
                let rest = &f[3 + scans * 2..];
                if rest[0] == "1" {
                    let mut other = ast::CharFreq::default();
                    other.scan("zzzzZZ99__$$", 3);
                    freq.include(&other);
                }
                let counts: Vec<String> = freq.0.iter().map(|count| count.to_string()).collect();
                assert_eq!(counts.join(","), rest[1], "{context}");

                let minifier = if is_js { ast::default_name_minifier_js() } else { ast::default_name_minifier_css() };
                let shuffled = minifier.shuffle_by_char_freq(&freq);
                let names: Vec<String> = rest[2]
                    .split(',')
                    .map(|item| {
                        let n: usize = item.split('=').next().unwrap().parse().unwrap();
                        format!("{}={}/{}", n, minifier.number_to_minified_name(n), shuffled.number_to_minified_name(n))
                    })
                    .collect();
                assert_eq!(names.join(","), rest[2], "{context}");
            }

            "merge" => {
                let mut f = f[1..].iter();
                let mut next = || *f.next().unwrap();
                let source_count: usize = next().parse().unwrap();
                let mut symbols = ast::new_symbol_map(source_count);
                let mut names: Vec<String> = Vec::new();
                let mut shape = Vec::new();
                for s in 0..source_count {
                    let count: usize = next().parse().unwrap();
                    shape.push(count);
                    for j in 0..count {
                        names.push(format!("s{s}_{j}"));

                        // Skip over the use count and flags for now
                        next();
                        next();
                    }
                }

                // The names have to outlive the symbol map, so re-read the fields now that they exist
                let mut f = line.split('\t').skip(2);
                let mut next = || f.next().unwrap();
                let mut refs = Vec::new();
                let mut name = names.iter();
                for (s, &count) in shape.iter().enumerate() {
                    assert_eq!(next().parse::<usize>().unwrap(), count);
                    for j in 0..count {
                        symbols.symbols_for_source[s].push(ast::Symbol {
                            original_name: name.next().unwrap().as_bytes(),
                            link: ast::AtomicRef::new(ast::INVALID_REF),
                            use_count_estimate: next().parse().unwrap(),
                            flags: ast::SymbolFlags(next().parse().unwrap()),
                            ..Default::default()
                        });
                        refs.push(ast::Ref { source_index: s as u32, inner_index: j as u32 });
                    }
                }

                let merge_count: usize = next().parse().unwrap();
                let mut results = Vec::new();
                for _ in 0..merge_count {
                    let old = parse_ref(next());
                    let mut new = parse_ref(next());
                    if ast::follow_symbols(&symbols, old) == ast::follow_symbols(&symbols, new) && old != new {
                        new = old;
                    }
                    let result = ast::merge_symbols(&mut symbols, old, new);
                    results.push(format!("{}:{}", result.source_index, result.inner_index));
                }
                if next() == "1" {
                    ast::follow_all_symbols(&symbols);
                }
                assert_eq!(results.join(","), next(), "{context}");

                let state: Vec<String> = refs
                    .iter()
                    .map(|&r| {
                        let followed = ast::follow_symbols(&symbols, r);
                        let symbol = symbols.get(r);
                        let link = symbol.link();
                        format!(
                            "{}/{}/{}/{}:{}/{}:{}",
                            String::from_utf8_lossy(symbol.original_name),
                            symbol.use_count_estimate,
                            symbol.flags.0,
                            link.source_index as i32,
                            link.inner_index as i32,
                            followed.source_index,
                            followed.inner_index
                        )
                    })
                    .collect();
                assert_eq!(state.join(","), next(), "{context}");
            }

            "slotcounts" => {
                let mut counts = ast::SlotCounts([1, 5, 0, 7]);
                counts.union_max(ast::SlotCounts([3, 2, 0, 9]));
                let actual: Vec<String> = counts.0.iter().map(|count| count.to_string()).collect();
                assert_eq!(actual, f[1..5].to_vec(), "{context}");
            }

            "keyword" => {
                assert_eq!(ast::AssertKeyword.string(), f[1]);
                assert_eq!(ast::WithKeyword.string(), f[2]);
            }

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    for (kind, minimum) in [("importkind", 8), ("symbolkind", 56), ("index32", 6), ("minifier", 300), ("merge", 400)] {
        assert!(counts.get(kind).copied().unwrap_or(0) >= minimum, "not enough {kind:?} cases");
    }
}

#[test]
fn layout() {
    // The Go struct is 48 bytes, and symbols are numerous enough for that to matter
    assert_eq!(std::mem::size_of::<ast::Symbol>(), 48);
    assert_eq!(std::mem::size_of::<ast::Ref>(), 8);
    assert_eq!(std::mem::size_of::<ast::Index32>(), 4);

    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ast::SymbolMap>();
    assert_send_sync::<ast::ImportRecord>();
}

#[test]
fn import_record_helpers() {
    let entries = vec![
        ast::AssertOrWithEntry {
            key: "type".encode_utf16().collect(),
            value: "json".encode_utf16().collect(),
            ..Default::default()
        },
        ast::AssertOrWithEntry { key: "x".encode_utf16().collect(), ..Default::default() },
    ];
    assert_eq!(ast::find_assert_or_with_entry(&entries, "type").map(|entry| entry.value.len()), Some(4));
    assert!(ast::find_assert_or_with_entry(&entries, "missing").is_none());

    let mut flags = ast::IS_UNUSED | ast::CONTAINS_UNIQUE_KEY;
    assert!(flags.has(ast::IS_UNUSED) && flags.has(ast::CONTAINS_UNIQUE_KEY) && !flags.has(ast::WRAP_WITH_TO_ESM));
    flags &= !ast::IS_UNUSED;
    assert_eq!(flags, ast::CONTAINS_UNIQUE_KEY);
    assert_eq!(ast::CONTAINS_UNIQUE_KEY.0, 1 << 14);
    assert_eq!(ast::CALL_CAN_BE_UNWRAPPED_IF_UNUSED.0, 1 << 10);
}
