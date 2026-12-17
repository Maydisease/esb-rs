//! Port of esbuild's "internal/css_parser/css_decls_font_weight.go".

use css_ast::Token;
use css_lexer::{TIdent, TNumber};
use go_std::{strings::to_lower, utf8::to_string_like_go};

use crate::css_parser::Parser;

impl<'a> Parser<'a, '_> {
    pub(crate) fn mangle_font_weight(&self, mut token: Token<'a>) -> Token<'a> {
        if token.kind != TIdent {
            return token;
        }

        match to_lower(&to_string_like_go(token.text)).as_str() {
            "normal" => {
                token.text = b"400";
                token.kind = TNumber;
            }
            "bold" => {
                token.text = b"700";
                token.kind = TNumber;
            }
            _ => {}
        }

        token
    }
}
