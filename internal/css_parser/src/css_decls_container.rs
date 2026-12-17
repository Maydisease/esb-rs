//! Port of esbuild's "internal/css_parser/css_decls_container.go".

use css_ast::Token;
use css_lexer::{TDelimSlash, TIdent, TSymbol};
use go_std::{strings::to_lower, utf8::to_string_like_go};

use crate::css_decls_font_family::is_css_wide_and_reserved_keyword;
use crate::css_parser::{bytes_to_arena_str, Parser};

impl<'a> Parser<'a, '_> {
    // Scan for container names in the "container" shorthand property
    pub(crate) fn process_container_shorthand(&mut self, tokens: &mut [Token<'a>]) {
        // Validate the syntax
        for (i, t) in tokens.iter().enumerate() {
            if t.kind == TIdent {
                continue;
            }
            if t.kind == TDelimSlash && i + 2 == tokens.len() && tokens[i + 1].kind == TIdent {
                break;
            }
            return;
        }

        // Convert any local names
        for t in tokens.iter_mut() {
            if t.kind != TIdent {
                break;
            }
            self.handle_single_container_name(t);
        }
    }

    pub(crate) fn process_container_name(&mut self, tokens: &mut [Token<'a>]) {
        // Validate the syntax
        for t in tokens.iter() {
            if t.kind != TIdent {
                return;
            }
        }

        // Convert any local names
        for t in tokens.iter_mut() {
            self.handle_single_container_name(t);
        }
    }

    fn handle_single_container_name(&mut self, token: &mut Token<'a>) {
        let lower = to_lower(&to_string_like_go(token.text));
        if lower == "none" || is_css_wide_and_reserved_keyword(&lower) {
            return;
        }

        let name = bytes_to_arena_str(self.alloc, token.text);
        token.kind = TSymbol;
        token.payload_index = self.symbol_for_name(token.loc, name).r#ref.inner_index;
    }
}
