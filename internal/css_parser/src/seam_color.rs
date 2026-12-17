//! Temporary dependencies of the color and gradient files.

use crate::css_parser::Parser;
use css_ast::{Token, WHITESPACE_AFTER};
use css_lexer::TComma;
use logger::Loc;

// TODO: Use helpers directly once css_parser has the helpers dependency.
// Note: Include the existing helpers.F64 port instead of duplicating its arithmetic.
#[path = "../../helpers/src/float.rs"]
pub(crate) mod float;

impl<'a> Parser<'a, '_> {
    // TODO: Remove this copy when commaToken from css_decls.go is merged.
    pub(crate) fn comma_token(&self, loc: Loc) -> Token<'a> {
        let mut t = Token { loc, kind: TComma, text: b",", ..Default::default() };
        if !self.options.minify_whitespace {
            t.whitespace = WHITESPACE_AFTER;
        }
        t
    }
}
