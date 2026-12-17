//! Dependencies on the parallel port of js_parser_lower_class.go.
use super::*;
use js_ast::*;

impl<'a> Parser<'a> {
    // TODO: lowerSuperPropertyOrPrivateInAssign, js_parser_lower_class.go:174.
    // Reject only targets that need the class-lowering pass.
    pub(super) fn lower_super_property_or_private_in_assign(&mut self, expr: Expr<'a>) -> (Expr<'a>, bool) {
        let mut stack = vec![&expr];
        while let Some(value) = stack.pop() {
            match &value.data {
                E::ESpread(e) => stack.push(&e.value),
                E::EArray(e) => stack.extend(e.items.iter()),
                E::EObject(e) => stack.extend(e.properties.iter().filter_map(|p| p.value_or_nil.as_ref())),
                E::EDot(e) => {
                    assert!(!self.should_lower_super_property_access(&e.target), "lowerSuperPropertyOrPrivateInAssign")
                }
                E::EIndex(e) => assert!(
                    !self.should_lower_super_property_access(&e.target)
                        && !matches!(&e.index.data,E::EPrivateIdentifier(id) if self.private_symbol_needs_to_be_lowered(id)),
                    "lowerSuperPropertyOrPrivateInAssign"
                ),
                _ => {}
            }
        }
        (expr, false)
    }
    // TODO: lowerPrivateSetBinOp, js_parser_lower_class.go.
    pub(super) fn lower_private_set_bin_op(
        &mut self,
        _target: Expr<'a>,
        _loc: Loc,
        _private: &EPrivateIdentifier,
        _op: OpCode,
        _right: Expr<'a>,
    ) -> Expr<'a> {
        panic!("lowerPrivateSetBinOp")
    }
    // TODO: lowerSuperPropertySetBinOp, js_parser_lower_class.go.
    pub(super) fn lower_super_property_set_bin_op(
        &mut self,
        _loc: Loc,
        _key: Expr<'a>,
        _op: OpCode,
        _right: Expr<'a>,
    ) -> Expr<'a> {
        panic!("lowerSuperPropertySetBinOp")
    }
}
