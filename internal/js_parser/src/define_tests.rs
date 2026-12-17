use super::*;
use config::DefineConstant;

#[path = "../tests/common/mod.rs"]
mod common;

#[test]
fn define_golden() {
    check_golden("define", |_, source, _| {
        let arena = arena::Arena::new();
        let alloc = arena.alloc();
        let (expr, inject) = parse_define_expr(alloc, &source.contents);
        let mut b = format!("{}/{}/", expr.injected_define_index.get_index(), expr.parts.join(","));
        let constant = expr.constant.map(|e| match e {
            DefineConstant::ENull(e) => E::ENull(e),
            DefineConstant::EBoolean(e) => E::EBoolean(e),
            DefineConstant::EString(e) => E::EString(alloc.new_box(e)),
            DefineConstant::ENumber(e) => E::ENumber(e),
            DefineConstant::EBigInt(e) => E::EBigInt(alloc.new_box(e)),
            DefineConstant::EUndefined(_) => panic!("unexpected undefined constant"),
        });
        common::expr_text(
            &mut b,
            &Expr { data: constant.unwrap_or(E::EMissing(js_ast::EMissing)), ..Default::default() },
        );
        b.push('/');
        common::expr_text(
            &mut b,
            &Expr { data: inject.unwrap_or(E::EMissing(js_ast::EMissing)), ..Default::default() },
        );
        b
    });
}
