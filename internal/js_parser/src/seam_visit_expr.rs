//! Visit-pass dependencies outside js_parser.go:12549–16597.
//! Note: Keep temporary implementations here until the statement, symbol and
//! lowering passes land. Unsupported paths fail explicitly at their boundary.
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
}
