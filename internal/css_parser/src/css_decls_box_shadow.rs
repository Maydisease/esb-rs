//! Port of esbuild's "internal/css_parser/css_decls_box_shadow.go".

use arena::Vec;
use css_ast::{Token, WhitespaceFlags, WHITESPACE_AFTER, WHITESPACE_BEFORE};
use css_lexer::{TComma, TDimension, TIdent, TNumber};
use go_std::{strings::equal_fold, utf8::to_string_like_go};

use crate::css_decls_color::looks_like_color;
use crate::css_parser::Parser;

impl<'a> Parser<'a, '_> {
    fn lower_and_mangle_box_shadow(
        &mut self,
        mut tokens: Vec<'a, Token<'a>>,
        mut would_clip_color: Option<&mut bool>,
    ) -> Vec<'a, Token<'a>> {
        let mut inset_count = 0usize;
        let mut color_count = 0usize;
        let mut numbers_begin = 0usize;
        let mut numbers_count = 0usize;
        let mut numbers_done = false;
        let mut found_unexpected_token = false;

        for i in 0..tokens.len() {
            let kind = tokens[i].kind;
            if kind == TNumber || kind == TDimension {
                if numbers_done {
                    // Track if we found a non-number in between two numbers
                    found_unexpected_token = true;
                }
                if self.options.minify_syntax {
                    // "0px" => "0"
                    tokens[i].turn_length_into_number_if_zero();
                }
                if numbers_count == 0 {
                    // Track the index of the first number
                    numbers_begin = i;
                }
                numbers_count += 1;
            } else {
                if numbers_count != 0 {
                    // Track when we find a non-number after a number
                    numbers_done = true;
                }

                if looks_like_color(&tokens[i]) {
                    color_count += 1;
                    let t = std::mem::take(&mut tokens[i]);
                    tokens[i] = self.lower_and_minify_color(t, would_clip_color.as_deref_mut());
                } else if kind == TIdent && equal_fold(&to_string_like_go(tokens[i].text), "inset") {
                    inset_count += 1;
                } else {
                    // Track if we found a token other than a number, a color, or "inset"
                    found_unexpected_token = true;
                }
            }
        }

        // If everything looks like a valid rule, trim trailing zeros off the numbers.
        // There are three valid configurations of numbers:
        //
        //   offset-x | offset-y
        //   offset-x | offset-y | blur-radius
        //   offset-x | offset-y | blur-radius | spread-radius
        //
        // If omitted, blur-radius and spread-radius are implied to be zero.
        if self.options.minify_syntax
            && inset_count <= 1
            && color_count <= 1
            && numbers_count > 2
            && numbers_count <= 4
            && !found_unexpected_token
        {
            let numbers_end = numbers_begin + numbers_count;
            while numbers_count > 2 && tokens[numbers_begin + numbers_count - 1].is_zero() {
                numbers_count -= 1;
            }
            let keep_end = numbers_begin + numbers_count;
            if keep_end < numbers_end {
                let tail_len = tokens.len() - numbers_end;
                for j in 0..tail_len {
                    tokens.swap(keep_end + j, numbers_end + j);
                }
                tokens.truncate(keep_end + tail_len);
            }
        }

        // Set the whitespace flags
        let len = tokens.len();
        for (i, tok) in tokens.iter_mut().enumerate() {
            let mut whitespace = WhitespaceFlags(0);
            if i > 0 || !self.options.minify_whitespace {
                whitespace |= WHITESPACE_BEFORE;
            }
            if i + 1 < len {
                whitespace |= WHITESPACE_AFTER;
            }
            tok.whitespace = whitespace;
        }
        tokens
    }

    pub(crate) fn lower_and_mangle_box_shadows(
        &mut self,
        mut tokens: Vec<'a, Token<'a>>,
        mut would_clip_color: Option<&mut bool>,
    ) -> Vec<'a, Token<'a>> {
        let n = tokens.len();
        let mut out = self.alloc.vec_with_capacity(n);
        let mut i = 0usize;

        while i < n {
            // Find the comma or the end of the token list
            let mut comma = i;
            while comma < n && tokens[comma].kind != TComma {
                comma += 1;
            }

            // Mangle this individual shadow
            let mut shadow = self.alloc.vec_with_capacity(comma - i);
            for tok in &mut tokens[i..comma] {
                shadow.push(self.alloc, std::mem::take(tok));
            }
            let mangled = self.lower_and_mangle_box_shadow(shadow, would_clip_color.as_deref_mut());
            for tok in mangled {
                out.push(self.alloc, tok);
            }

            // Skip over the comma
            if comma < n {
                out.push(self.alloc, std::mem::take(&mut tokens[comma]));
                comma += 1;
            }
            i = comma;
        }

        out
    }
}
