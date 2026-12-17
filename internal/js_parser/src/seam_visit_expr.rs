//! Visit-pass dependencies outside js_parser.go:12549–16597.
//! Note: Keep temporary implementations here until the statement, symbol and
//! lowering passes land. Unsupported paths fail explicitly at their boundary.
use super::js_parser_visit_expr::{ExprIn, ExprOut, ThisArgFunc, ThisArgWrapFunc};
use super::*;
use js_ast::*;

pub(super) use super::js_parser_visit_class::{is_unsightly_primitive, CaptureValueMode};
pub(super) use super::js_parser_visit_stmts::{BindingOpts, PrependTempRefsOpts, StmtsKind};
pub(super) use super::seam_visit_stmts::VisitFnOpts;

#[derive(Default, Clone, Copy)]
pub(super) struct IdentifierOpts {
    pub(super) assign_target: AssignTarget,
    pub(super) is_call_target: bool,
    pub(super) is_dot_or_index_target: bool,
    pub(super) is_delete_target: bool,
    pub(super) prefer_quoted_key: bool,
    pub(super) was_originally_identifier: bool,
    pub(super) match_against_defines: bool,
}
pub(super) enum ObjRestMode {
    MustReturnInitExpr,
    ReturnValueIsUnused,
}

impl<'a> Parser<'a> {
    // TODO: maybeRewritePropertyAccess, js_parser.go:12939. NamespaceImportItems
    // needs byte keys and NamedImport needs to support a non-UTF-8 alias.
    pub(super) fn non_utf8_namespace_import(&mut self, _loc: Loc, _ns: Ref, _name: &'a [u8]) -> ast::LocRef {
        panic!("namespace imports with non-UTF-8 aliases")
    }
    // TODO: captureThis, js_parser_lower.go:254.
    pub(super) fn capture_this(&mut self) -> Ref {
        panic!("captureThis")
    }
    // TODO: maybeLowerSetBinOp, js_parser_lower.go:1896.
    pub(super) fn maybe_lower_set_bin_op(
        &mut self,
        left: &mut Expr<'a>,
        _op: OpCode,
        _right: &mut Expr<'a>,
    ) -> Option<Expr<'a>> {
        assert!(
            self.extract_private_index(left).is_none() && self.extract_super_property(left).is_none(),
            "maybeLowerSetBinOp"
        );
        None
    }
    // TODO: lowerNullishCoalescing, lowerExponentiationAssignmentOperator,
    // lowerNullishCoalescingAssignmentOperator and lowerLogicalAssignmentOperator,
    // js_parser_lower.go.
    pub(super) fn lower_nullish_coalescing(&mut self, _loc: Loc, _left: Expr<'a>, _right: Expr<'a>) -> Expr<'a> {
        panic!("lowerNullishCoalescing")
    }
    pub(super) fn lower_exponentiation_assignment_operator(&mut self, _loc: Loc, _e: &mut EBinary<'a>) -> Expr<'a> {
        panic!("lowerExponentiationAssignmentOperator")
    }
    pub(super) fn lower_nullish_coalescing_assignment_operator(
        &mut self,
        _loc: Loc,
        _e: &mut EBinary<'a>,
    ) -> Option<Expr<'a>> {
        assert!(
            !self.options.unsupported_js_features.has(compat::LOGICAL_ASSIGNMENT)
                && self.extract_private_index(&mut _e.left).is_none()
                && self.extract_super_property(&mut _e.left).is_none(),
            "lowerNullishCoalescingAssignmentOperator"
        );
        None
    }
    pub(super) fn lower_logical_assignment_operator(
        &mut self,
        _loc: Loc,
        _e: &mut EBinary<'a>,
        _op: OpCode,
    ) -> Option<Expr<'a>> {
        assert!(
            !self.options.unsupported_js_features.has(compat::LOGICAL_ASSIGNMENT)
                && self.extract_private_index(&mut _e.left).is_none()
                && self.extract_super_property(&mut _e.left).is_none(),
            "lowerLogicalAssignmentOperator"
        );
        None
    }
    // TODO: lowerObjectSpread, js_parser_lower.go.
    pub(super) fn lower_object_spread(&mut self, _loc: Loc, _e: arena::Box<'a, EObject<'a>>) -> Expr<'a> {
        assert!(
            !self.options.unsupported_js_features.has(compat::OBJECT_REST_SPREAD)
                || !_e.properties.iter().any(|p| p.kind == PropertySpread),
            "lowerObjectSpread"
        );
        Expr { loc: _loc, data: E::EObject(_e) }
    }
    // TODO: maybeLowerAwait, js_parser_lower.go:1069.
    pub(super) fn maybe_lower_await(&mut self, loc: Loc, e: arena::Box<'a, EAwait<'a>>) -> Expr<'a> {
        assert!(!self.options.unsupported_js_features.has(compat::ASYNC_AWAIT), "maybeLowerAwait");
        Expr { loc, data: E::EAwait(e) }
    }
}
impl<'a> Parser<'a> {
    // TODO: lowerOptionalChain, js_parser_lower.go:495. Handle the native
    // optional-chain path and dead-code elimination before lowering.
    pub(super) fn lower_optional_chain(
        &mut self,
        mut expr: Expr<'a>,
        _input: ExprIn<'a>,
        _child: ExprOut<'a>,
    ) -> (Expr<'a>, ExprOut<'a>) {
        let loc = expr.loc;
        let mut data = E::EUndefined(EUndefined);
        let mut value = &mut expr;
        let mut private = false;
        loop {
            let (next, start) = match &mut value.data {
                E::EDot(e) => {
                    let e = &mut **e;
                    (&mut e.target, e.optional_chain == OptionalChainStart)
                }
                E::EIndex(e) => {
                    let e = &mut **e;
                    private |=
                        matches!(&e.index.data,E::EPrivateIdentifier(p) if self.private_symbol_needs_to_be_lowered(p));
                    (&mut e.target, e.optional_chain == OptionalChainStart)
                }
                E::ECall(e) => {
                    let e = &mut **e;
                    (&mut e.target, e.optional_chain == OptionalChainStart)
                }
                E::EUnary(e) => {
                    data = E::EBoolean(EBoolean { value: true });
                    (&mut e.value, false)
                }
                _ => unreachable!(),
            };
            value = next;
            if start {
                break;
            }
        }
        let effects = if self.options.minify_syntax {
            to_null_or_undefined_with_side_effects(&value.data)
        } else if matches!(value.data, E::ENull(_) | E::EUndefined(_)) {
            Some((true, NoSideEffects))
        } else {
            None
        };
        if let Some((true, effects)) = effects {
            let mut result = Expr { loc, data };
            if effects == CouldHaveSideEffects {
                let left = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r)).simplify_unused_expr(
                    self.alloc,
                    value.take(),
                    self.options.unsupported_js_features,
                );
                result = join_with_comma(self.alloc, left, Some(result)).unwrap();
            }
            super::js_parser_visit_expr::binary::discard_expr(expr);
            return (result, ExprOut::default());
        }
        assert!(!private && !self.options.unsupported_js_features.has(compat::OPTIONAL_CHAIN), "lowerOptionalChain");
        (expr, ExprOut::default())
    }
}

impl<'a> Parser<'a> {
    // TODO: lowerParenthesizedOptionalChain (js_parser_lower.go:803).
    pub(super) fn lower_parenthesized_optional_chain(
        &mut self,
        _loc: Loc,
        _e: arena::Box<'a, ECall<'a>>,
        _out: ExprOut<'a>,
    ) -> Expr<'a> {
        panic!("lowerParenthesizedOptionalChain")
    }
}

impl<'a> Parser<'a> {
    // TODO: lowerTemplateLiteral (js_parser_lower.go:1765).
    pub(super) fn lower_template_literal(
        &mut self,
        _loc: Loc,
        _e: arena::Box<'a, ETemplate<'a>>,
        _tag_this_func: Option<ThisArgFunc<'a>>,
        _tag_wrap_func: Option<ThisArgWrapFunc<'a>>,
    ) -> Expr<'a> {
        panic!("lowerTemplateLiteral")
    }
    // TODO: lowerFunction, js_parser_lower.go.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_function(
        &mut self,
        _is_async: &mut bool,
        _is_generator: Option<&mut bool>,
        _args: &mut arena::Vec<'a, Arg<'a>>,
        _body_loc: Loc,
        _body: &mut SBlock<'a>,
        _prefer_expr: Option<&mut bool>,
        _has_rest_arg: &mut bool,
        _is_arrow: bool,
    ) {
        panic!("lowerFunction")
    }
}
