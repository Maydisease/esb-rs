//! Seam for the color-space, color, and gradient declaration files
//! (`css_decls_color.go`, `css_color_spaces.go`, `css_decls_gradient.go`)
//! which are ported in a parallel task.

use css_ast::Token;

use crate::css_parser::Parser;

// TODO: Port looksLikeColor from css_decls_color.go
pub(crate) fn looks_like_color(_token: &Token<'_>) -> bool {
    false
}

impl<'a> Parser<'a, '_> {
    // TODO: Port lowerAndMinifyColor from css_decls_color.go
    pub(crate) fn lower_and_minify_color(
        &mut self,
        token: Token<'a>,
        _would_clip_color: Option<&mut bool>,
    ) -> Token<'a> {
        token
    }

    // TODO: Port lowerAndMinifyGradient from css_decls_gradient.go
    pub(crate) fn lower_and_minify_gradient(
        &mut self,
        token: Token<'a>,
        _would_clip_color: Option<&mut bool>,
    ) -> Token<'a> {
        token
    }
}
