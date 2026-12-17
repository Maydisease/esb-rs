//! Added by the lead. The other tests check that the text form round-trips
//! and that no field is lost, but a mistake that is the same in "load" and
//! in "dump" (two fields or two names swapped in both) would pass them. This
//! pins what "load" builds for one tree that Go's parser produced, field by
//! field, against values read off the Go dump by hand.

use arena::Arena;
use ast::{Ref, SymbolConst, SymbolHoisted, SymbolOther, SymbolUnbound};
use esbuild_js_ast_text::{dump, load};
use js_ast::*;
use logger::Loc;

fn golden_case(options: &str, source: &str) -> String {
    let hex: String = source.bytes().map(|b| format!("{b:02x}")).collect();
    let golden = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/js_ast_text.tsv")).unwrap();
    assert!(golden.lines().count() >= 5000);
    let line = golden
        .lines()
        .find(|line| {
            let mut f = line.split('\t');
            f.next() == Some(options) && f.next() == Some(&hex[..])
        })
        .expect("the case is in the golden data");
    line.split('\t').nth(2).unwrap().replace("\\n", "\n").replace("\\\\", "\\")
}

#[test]
fn const_x_equals_undefined() {
    let text = golden_case("default", "const x = undefined");
    let arena = Arena::new();
    let tree = load(&text, arena.alloc());
    let r = |inner_index| Ref { source_index: 0, inner_index };

    assert_eq!(tree.exports_kind, ExportsNone);
    assert_eq!((tree.exports_ref, tree.module_ref, tree.wrapper_ref), (r(2), r(3), r(5)));
    assert_eq!(tree.approximate_line_count, 1);
    assert_eq!(tree.top_level_symbol_to_parts_from_parser[&r(0)], [1]);
    assert_eq!(tree.top_level_symbol_to_parts_from_parser[&r(2)], [0]);
    assert!(!tree.uses_exports_ref && !tree.uses_module_ref && !tree.has_lazy_export);

    let symbols: Vec<_> = tree.symbols.iter().map(|symbol| (symbol.original_name, symbol.kind)).collect();
    assert_eq!(
        symbols,
        [
            (&b"x"[..], SymbolConst),
            (b"require", SymbolUnbound),
            (b"exports", SymbolHoisted),
            (b"module", SymbolHoisted),
            (b"undefined", SymbolUnbound),
            (b"require_stdin", SymbolOther),
        ]
    );

    let scope = &tree.scopes[tree.module_scope];
    assert_eq!((scope.kind, scope.strict_mode, scope.parent), (ScopeEntry, SloppyMode, None));
    assert_eq!(scope.members.len(), 2);
    assert_eq!(scope.members[&b"x"[..]], ScopeMember { r#ref: r(0), loc: Loc { start: 6 } });
    assert_eq!(scope.members[&b"undefined"[..]], ScopeMember { r#ref: r(4), loc: Loc { start: -1 } });

    assert_eq!(tree.parts.len(), 2);
    assert!(tree.parts[0].can_be_removed_if_unused && tree.parts[0].stmts.is_empty());
    let part = &tree.parts[1];
    assert!(part.can_be_removed_if_unused && !part.force_tree_shaking && !part.is_live);
    assert_eq!(part.declared_symbols, [DeclaredSymbol { r#ref: r(0), is_top_level: true }]);

    assert_eq!(part.stmts.len(), 1);
    assert_eq!(part.stmts[0].loc, Loc { start: 0 });
    let S::SLocal(local) = &part.stmts[0].data else { panic!("expected SLocal") };
    assert_eq!(local.kind, LocalConst);
    assert!(!local.is_export && !local.was_ts_import_equals);
    assert_eq!(local.decls.len(), 1);
    let decl = &local.decls[0];
    assert_eq!(decl.binding.loc, Loc { start: 6 });
    assert!(matches!(&decl.binding.data, B::BIdentifier(b) if b.r#ref == r(0)));
    let value = decl.value_or_nil.as_ref().unwrap();
    assert_eq!(value.loc, Loc { start: 10 });
    assert!(matches!(value.data, E::EUndefined(_)));

    assert_eq!(dump(&tree), text);
}
