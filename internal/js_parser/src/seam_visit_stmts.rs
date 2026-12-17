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

impl<'a> Parser<'a> {
    pub(super) fn cache_ts_enum(&mut self, r: Ref, members: HashMap<&'a [u8], TSEnumValue<'a>>) {
        self.ts_enums.insert(r, members);
    }

    pub(super) fn take_ts_enums(&mut self) -> HashMap<Ref, HashMap<&'a [u8], TSEnumValue<'a>>> {
        take(&mut self.ts_enums)
    }
}
