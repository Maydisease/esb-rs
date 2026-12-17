//! Seam for the declaration-processing, color-space, and calc-reduction files
//! (`css_decls*.go`, `css_color_spaces.go`, `css_reduce_calc.go`) which are
//! ported in a later task.

use arena::Vec;
use ast::Ref;
use css_ast::{Rule, Token};
use logger::Range;

use crate::css_parser::Parser;

// TODO: Port composesContext from css_decls_composes.go
#[derive(Default)]
pub(crate) struct ComposesContext {
    pub(crate) parent_refs: std::vec::Vec<Ref>,
    pub(crate) parent_range: Range,
    pub(crate) problem_range: Range,
}

// TODO: Port isInvalidAnimationName from css_decls_animation.go
pub(crate) fn is_invalid_animation_name(_text: &str) -> bool {
    false
}

impl<'a> Parser<'a, '_> {
    // TODO: Port processDeclarations from css_decls.go
    pub(crate) fn process_declarations(
        &mut self,
        rules: Vec<'a, Rule<'a>>,
        _composes_context: Option<&ComposesContext>,
    ) -> Vec<'a, Rule<'a>> {
        rules
    }

    // TODO: Port tryToReduceCalcExpression from css_reduce_calc.go
    pub(crate) fn try_to_reduce_calc_expression(&mut self, token: Token<'a>) -> Token<'a> {
        token
    }
}
