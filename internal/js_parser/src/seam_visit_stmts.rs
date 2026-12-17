//! Interfaces to the expression and lowering passes. These are intentionally
//! limited to non-lowered inputs until the corresponding ports are integrated.
use super::*;
use js_ast::*;
use std::mem::take;

pub(super) use super::js_parser_visit_expr::{ExprIn, TypeofStringOrder};
pub(super) use super::seam_visit_expr::ObjRestMode;
#[derive(Default)]
pub(super) struct VisitFnOpts {
    pub(super) is_method: bool,
    pub(super) is_derived_class_ctor: bool,
    pub(super) is_lowered_private_method: bool,
}
#[derive(Default, PartialEq)]
pub(super) struct ClassLoweringInfo {
    pub(super) lower_all_static_fields: bool,
    pub(super) shim_super_ctor_calls: bool,
}

impl<'a> Parser<'a> {
    pub(super) fn cache_ts_enum(&mut self, r: Ref, members: HashMap<&'a [u8], TSEnumValue<'a>>) {
        self.ts_enums.insert(r, members);
    }

    pub(super) fn take_ts_enums(&mut self) -> HashMap<Ref, HashMap<&'a [u8], TSEnumValue<'a>>> {
        take(&mut self.ts_enums)
    }

    // TODO: shouldLowerUsingDeclarations and lowerUsingDeclarationContext in js_parser_lower.go.
    pub(super) fn should_lower_using_declarations(&self, _stmts: &[Stmt<'a>]) -> bool {
        false
    }
    pub(super) fn lower_using_declaration_context(&self) -> LowerUsingDeclarationContext {
        LowerUsingDeclarationContext
    }
    // TODO: lowerObjectRestInDecls, lowerObjectRestInForLoopInit,
    // lowerObjectRestInCatchBinding and lowerAssign in js_parser_lower.go.
    pub(super) fn lower_object_rest_in_decls(&mut self, decls: arena::Vec<'a, Decl<'a>>) -> arena::Vec<'a, Decl<'a>> {
        decls
    }
    pub(super) fn lower_object_rest_in_for_loop_init(&mut self, _init: &mut Stmt<'a>, _body: &mut Stmt<'a>) {}
    pub(super) fn lower_object_rest_in_catch_binding(&mut self, _catch: &mut Catch<'a>) {}
    pub(super) fn lower_assign(
        &mut self,
        target: Expr<'a>,
        value: Expr<'a>,
        _mode: ObjRestMode,
    ) -> Result<Expr<'a>, (Expr<'a>, Expr<'a>)> {
        Err((target, value))
    }
    // TODO: lowerUsingDeclarationInForOf and lowerForAwaitLoop in js_parser_lower.go.
    pub(super) fn lower_using_declaration_in_for_of(
        &mut self,
        _loc: Loc,
        _init: &mut SLocal<'a>,
        _body: &mut Stmt<'a>,
    ) {
    }
    pub(super) fn lower_for_await_loop(
        &mut self,
        loc: Loc,
        s: SForOf<'a>,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
    ) -> arena::Vec<'a, Stmt<'a>> {
        #[cfg(test)]
        super::visit_stmts_tests::LOWER_FOR_AWAIT_CALLED.set(true);
        stmts.push(self.alloc, Stmt { loc, data: S::SForOf(self.alloc.new_box(s)) });
        stmts
    }
    // TODO: computeClassLoweringInfo in js_parser_lower_class.go.
    pub(super) fn compute_class_lowering_info(&self, _class: &Class<'a>) -> ClassLoweringInfo {
        ClassLoweringInfo::default()
    }
}

// TODO: lowerUsingDeclarationContext.scanStmts and .finalize in js_parser_lower.go.
pub(super) struct LowerUsingDeclarationContext;
impl LowerUsingDeclarationContext {
    pub(super) fn scan_stmts(&mut self, _p: &mut Parser<'_>, _stmts: &[Stmt<'_>]) {}
    pub(super) fn finalize<'a>(
        self,
        _p: &mut Parser<'a>,
        stmts: arena::Vec<'a, Stmt<'a>>,
        _hoist: bool,
    ) -> arena::Vec<'a, Stmt<'a>> {
        stmts
    }
}

impl<'a> Parser<'a> {
    // TODO: lowerClass in js_parser_lower_class.go. Only non-lowered classes.
    pub(super) fn lower_class(
        &mut self,
        mut stmt: Stmt<'a>,
        expr: Expr<'a>,
        _result: super::js_parser_visit_class::VisitClassResult,
        _name: &[u8],
    ) -> (arena::Vec<'a, Stmt<'a>>, Expr<'a>) {
        if let S::SExportDefault(s) = &mut stmt.data {
            s.value.loc = stmt.loc;
            if let S::SClass(c) = &mut s.value.data {
                c.is_export = false;
            }
        }
        (self.alloc.vec_from_iter([stmt]), expr)
    }
}
