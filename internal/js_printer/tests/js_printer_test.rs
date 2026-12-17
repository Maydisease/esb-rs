//! TestBinaryOperatorVisitor needs an iterative constructor and destructor.
//! All other expectPrinted calls from js_printer_test.go run in golden.rs.

use arena::Arena;
use esbuild_js_printer::{print, Options};
use js_ast::{BinOpAssign, BinOpLogicalOr, EBinary, ECall, EIdentifier, Expr, Part, SExpr, Stmt, E, S};

#[test]
fn test_binary_operator_visitor() {
    // Make sure deeply-nested ASTs don't cause a stack overflow
    let data = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/js_printer.tsv")).unwrap();
    let line = data.lines().find_map(|s| s.strip_prefix("D\t")).unwrap();
    let (count, _) = line.split_once('\t').unwrap();
    let count = count.parse::<usize>().unwrap();
    assert_eq!(count, 10_000);
    let arena = Arena::new();
    let alloc = arena.alloc();
    let mut tree = js_ast_text::load(
        r#"AST
  exports_kind: ExportsNone
  exports_ref: invalid
  module_ref: invalid
  wrapper_ref: invalid
  symbols [2]
    0: Symbol b"x" kind=SymbolUnbound link=invalid
    1: Symbol b"f" kind=SymbolUnbound link=invalid
  scopes [1] module_scope=0
    0: Scope kind=ScopeEntry strict=SloppyMode label=invalid@0
  parts [0]
"#,
        alloc,
    );
    let ident = |inner_index| Expr {
        data: E::EIdentifier(
            alloc.new_box(EIdentifier { r#ref: ast::Ref { source_index: 0, inner_index }, ..Default::default() }),
        ),
        ..Default::default()
    };
    let call = || Expr {
        data: E::ECall(alloc.new_box(ECall { target: ident(1), ..Default::default() })),
        ..Default::default()
    };
    let binary = |left, op, right| Expr {
        data: E::EBinary(alloc.new_box(EBinary { left, op, right, ..Default::default() })),
        ..Default::default()
    };
    let mut expr = call();
    for _ in 0..count {
        expr = binary(expr, BinOpLogicalOr, call());
    }
    let value = binary(ident(0), BinOpAssign, expr);
    let stmt = Stmt { data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })), ..Default::default() };
    tree.parts.push(Part { stmts: alloc.vec_from_iter([stmt]), ..Default::default() });
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = tree.symbols.clone();
    let result = print(&tree, &symbols, &renamer::new_no_op_renamer(&symbols), Options::default());

    // Exercise the same tree with the late constant-folding pass enabled.
    let minified = print(
        &tree,
        &symbols,
        &renamer::new_no_op_renamer(&symbols),
        Options { minify_syntax: true, ..Default::default() },
    );

    // Note: Drop for a heap-allocated Rust tree would itself recurse 10,000
    // times. Tear the spine down explicitly before making assertions.
    let S::SExpr(s) = &mut tree.parts[0].stmts[0].data else { unreachable!() };
    let E::EBinary(assign) = &mut s.value.data else { unreachable!() };
    let mut expr = assign.right.take();
    while let E::EBinary(mut b) = expr.data {
        expr = b.left.take();
    }

    let x = "x = f()".to_owned() + &" || f()".repeat(count) + ";\n";
    assert_eq!(result.js, x.as_bytes());
    assert_eq!(minified.js, x.as_bytes());
}
