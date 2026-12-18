use go_std::FxHashMap as HashMap;
use std::thread;

use ast::{Ref, SlotCounts, Symbol};
use esbuild_renamer::*;
use js_ast::{Scope, ScopeId, ScopeTree, SymbolUse};

fn symbol(name: &str) -> Symbol<'_> {
    Symbol {
        original_name: name.as_bytes(),
        kind: ast::SymbolOther,
        link: ast::AtomicRef::new(ast::INVALID_REF),
        ..Default::default()
    }
}

fn scope() -> Scope<'static> {
    let mut scope = Scope::default();
    scope.label.r#ref = ast::INVALID_REF;
    scope
}

#[test]
fn parallel_symbol_counts() {
    let mut symbols = ast::new_symbol_map(1);
    let r = |inner_index| Ref { source_index: 0, inner_index };
    let mut jsx = symbol("jsx");
    jsx.flags = ast::MUST_START_WITH_CAPITAL_LETTER_FOR_JSX;
    jsx.nested_scope_slot = ast::make_index32(0);
    let mut other = symbol("other");
    other.nested_scope_slot = ast::make_index32(1);
    let link = symbol("link");
    link.set_link(r(0));
    let link2 = symbol("link2");
    link2.set_link(r(2));
    symbols.symbols_for_source[0] = vec![jsx, other, link, link2, symbol("top")];
    let mut min = new_minify_renamer(&symbols, SlotCounts([2, 0, 0, 0]), HashMap::default());
    let mut top = thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let mut top = Vec::new();
                    let uses: HashMap<_, _> = [(r(3), SymbolUse { count_estimate: 1 })].into_iter().collect();
                    for _ in 0..1000 {
                        min.accumulate_symbol_use_counts(&mut top, &uses, &[9]);
                    }
                    min.accumulate_symbol_count(&mut top, r(4), 1001, &[9]);
                    top
                })
            })
            .collect();
        workers.into_iter().flat_map(|worker| worker.join().unwrap()).collect::<Vec<_>>()
    });
    assert_eq!(top.len(), 8);
    // 8,008 top-level uses, 8,000 on the shared JSX slot, 7,999 on the other slot.
    min.accumulate_symbol_count(&mut top, r(1), 7999, &[9]);
    min.allocate_top_level_symbol_slots(&top);
    min.assign_names_by_frequency(&ast::default_name_minifier_js());
    assert_eq!(min.name_for_symbol(r(4)), "a".as_bytes());
    assert_eq!(min.name_for_symbol(r(3)), "A".as_bytes());
    assert_eq!(min.name_for_symbol(r(1)), "B".as_bytes());
}

#[test]
fn nested_names_in_many_files() {
    let mut symbols = ast::new_symbol_map(64);
    let mut trees = Vec::new();
    for (i, row) in symbols.symbols_for_source.iter_mut().enumerate() {
        *row = vec![symbol("x"), symbol("x"), symbol("x")];
        let mut tree = ScopeTree::default();
        let mut root = scope();
        root.generated.push(Ref { source_index: i as u32, inner_index: 0 });
        root.generated.push(Ref { source_index: i as u32, inner_index: 1 });
        // A nested scope may reference an already named top-level symbol in another file.
        row[2].set_link(Ref { source_index: 0, inner_index: 0 });
        root.generated.push(Ref { source_index: i as u32, inner_index: 2 });
        tree.new_scope(root);
        trees.push(tree);
    }
    let mut num = new_number_renamer(&symbols, HashMap::default());
    num.add_top_level_symbol(Ref::default());
    let roots = [ScopeId(0)];
    let jobs = trees.iter().enumerate().map(|(i, t)| (i as u32, (t, roots.as_slice()))).collect();
    num.assign_names_by_scope(&jobs);
    num.assign_names_by_scope(&jobs);
    for source_index in 0..64 {
        let name = |inner_index| num.name_for_symbol(Ref { source_index, inner_index });
        assert_eq!(name(0), if source_index == 0 { &b"x"[..] } else { b"x2" });
        assert_eq!(name(1), if source_index == 0 { &b"x2"[..] } else { b"x3" });
        assert_eq!(name(2), b"x");
    }
}

#[test]
fn ten_thousand_nested_scopes() {
    let mut tree = ScopeTree::default();
    let mut last = tree.new_scope(scope());
    let root = last;
    tree[root].contains_direct_eval = true;
    for _ in 0..10_000 {
        let id = tree.new_scope(Scope { parent: Some(last), contains_direct_eval: true, ..scope() });
        tree[last].children.push(id);
        last = id;
    }
    let pinned = Ref::default();
    let local = Ref { source_index: 0, inner_index: 1 };
    tree[last].generated = vec![pinned, local];
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = vec![Symbol { flags: ast::MUST_NOT_BE_RENAMED, ..symbol("a") }, symbol("a")];
    let reserved = compute_reserved_names(&[(&tree, root)], &symbols);
    assert_eq!(reserved.get(&b"a"[..]), Some(&1));
    let slots = assign_nested_scope_slots(&tree, root, &mut symbols.symbols_for_source[0]);
    assert_eq!(slots, SlotCounts([1, 0, 0, 0]));
    let mut num = new_number_renamer(&symbols, reserved);
    num.assign_names_by_scope(&[(0, (&tree, tree[root].children.as_slice()))].into_iter().collect());
    assert_eq!(num.name_for_symbol(local), "a2".as_bytes());
}

#[test]
fn zero_and_wrapping_reserved_counts() {
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = vec![symbol("a"), symbol("b")];
    let reserved: HashMap<_, _> = [(b"a".to_vec(), 0), (b"b".to_vec(), u32::MAX)].into_iter().collect();
    let a = Ref::default();
    let b = Ref { inner_index: 1, ..a };
    let mut num = new_number_renamer(&symbols, reserved.clone());
    num.add_top_level_symbol(a);
    num.add_top_level_symbol(b);
    assert_eq!(num.name_for_symbol(a), "a1".as_bytes());
    assert_eq!(num.name_for_symbol(b), "b0".as_bytes());
    let mut min = new_minify_renamer(&symbols, SlotCounts::default(), reserved);
    let mut top = Vec::new();
    min.accumulate_symbol_count(&mut top, a, 1, &[u32::MAX]);
    min.accumulate_symbol_count(&mut top, b, 1, &[u32::MAX]);
    min.allocate_top_level_symbol_slots(&top);
    min.assign_names_by_frequency(&ast::default_name_minifier_js());
    assert_eq!(min.name_for_symbol(a), "a".as_bytes());
    assert_eq!(min.name_for_symbol(b), "c".as_bytes());
}
