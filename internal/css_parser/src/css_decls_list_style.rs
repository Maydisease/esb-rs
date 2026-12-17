//! Port of esbuild's "internal/css_parser/css_decls_list_style.go".

use css_ast::Token;
use css_lexer::{TFunction, TIdent, TString, TSymbol, TURL};
use go_std::{strings::to_lower, utf8::to_string_like_go};

use crate::css_decls_font_family::is_css_wide_and_reserved_keyword;
use crate::css_parser::{bytes_to_arena_str, Parser};

// list-style-image: <image> | none
// <image>: <url> | <gradient>
// <url>: <url()> | <src()>
// <gradient>: <linear-gradient()> | <repeating-linear-gradient()> | <radial-gradient()> | <repeating-radial-gradient()>
//
// list-style-type: <counter-style> | <string> | none (where the string is a literal bullet marker)
// <counter-style>: <counter-style-name> | <symbols()>
// <counter-style-name>: not: decimal | disc | square | circle | disclosure-open | disclosure-closed | <wide keyword>
// when parsing a <custom-ident> with conflicts, only parse one if no other thing can claim it

impl<'a> Parser<'a, '_> {
    pub(crate) fn process_list_style_shorthand(&mut self, tokens: &mut [Token<'a>]) {
        if tokens.is_empty() || tokens.len() > 3 {
            return;
        }

        let mut found_image = false;
        let mut found_position = false;
        let mut type_index: Option<usize> = None;
        let mut none_count = 0usize;

        for (i, t) in tokens.iter().enumerate() {
            match t.kind {
                TString => {
                    // "list-style-type" is definitely not a <custom-ident>
                    return;
                }

                TURL => {
                    if !found_image {
                        found_image = true;
                        continue;
                    }
                }

                TFunction => {
                    if !found_image {
                        // Note: Go has "radial-linear-gradient" (upstream typo for repeating-radial-gradient).
                        match to_lower(&to_string_like_go(t.text)).as_str() {
                            "src"
                            | "linear-gradient"
                            | "repeating-linear-gradient"
                            | "radial-gradient"
                            | "radial-linear-gradient" => {
                                found_image = true;
                                continue;
                            }
                            _ => {}
                        }
                    }
                }

                TIdent => {
                    let lower = to_lower(&to_string_like_go(t.text));

                    // Note: If "none" is present, it's ambiguous whether it applies to
                    // "list-style-image" or "list-style-type". To resolve ambiguity it's
                    // applied at the end to whichever property isn't otherwise set.
                    if lower == "none" {
                        none_count += 1;
                        continue;
                    }

                    if !found_position && (lower == "inside" || lower == "outside") {
                        found_position = true;
                        continue;
                    }

                    if type_index.is_none() {
                        if is_css_wide_and_reserved_keyword(&lower) || is_predefined_counter_style(&lower) {
                            // "list-style-type" is definitely not a <custom-ident>
                            return;
                        }
                        type_index = Some(i);
                        continue;
                    }
                }

                _ => {}
            }

            // Bail if we hit an unexpected token
            return;
        }

        if let Some(type_index) = type_index {
            // The first "none" applies to "list-style-image" if it's missing
            if !found_image && none_count > 0 {
                none_count -= 1;
            }

            if none_count > 0 {
                // "list-style-type" is "none", not a <custom-ident>
                return;
            }

            let t = &mut tokens[type_index];
            if t.kind == TIdent {
                let name = bytes_to_arena_str(self.alloc, t.text);
                t.kind = TSymbol;
                t.payload_index = self.symbol_for_name(t.loc, name).r#ref.inner_index;
            }
        }
    }

    pub(crate) fn process_list_style_type(&mut self, t: &mut Token<'a>) {
        if t.kind == TIdent {
            let lower = to_lower(&to_string_like_go(t.text));
            if lower != "none" && !is_css_wide_and_reserved_keyword(&lower) && !is_predefined_counter_style(&lower) {
                let name = bytes_to_arena_str(self.alloc, t.text);
                t.kind = TSymbol;
                t.payload_index = self.symbol_for_name(t.loc, name).r#ref.inner_index;
            }
        }
    }
}

// https://drafts.csswg.org/css-counter-styles-3/#predefined-counters
fn is_predefined_counter_style(lower: &str) -> bool {
    matches!(
        lower,
        // 6.1. Numeric:
        "arabic-indic"
            | "armenian"
            | "bengali"
            | "cambodian"
            | "cjk-decimal"
            | "decimal-leading-zero"
            | "decimal"
            | "devanagari"
            | "georgian"
            | "gujarati"
            | "gurmukhi"
            | "hebrew"
            | "kannada"
            | "khmer"
            | "lao"
            | "lower-armenian"
            | "lower-roman"
            | "malayalam"
            | "mongolian"
            | "myanmar"
            | "oriya"
            | "persian"
            | "tamil"
            | "telugu"
            | "thai"
            | "tibetan"
            | "upper-armenian"
            | "upper-roman"
            // 6.2. Alphabetic:
            | "hiragana-iroha"
            | "hiragana"
            | "katakana-iroha"
            | "katakana"
            | "lower-alpha"
            | "lower-greek"
            | "lower-latin"
            | "upper-alpha"
            | "upper-latin"
            // 6.3. Symbolic:
            | "circle"
            | "disc"
            | "disclosure-closed"
            | "disclosure-open"
            | "square"
            // 6.4. Fixed:
            | "cjk-earthly-branch"
            | "cjk-heavenly-stem"
            // 7.1.1. Japanese:
            | "japanese-formal"
            | "japanese-informal"
            // 7.1.2. Korean:
            | "korean-hangul-formal"
            | "korean-hanja-formal"
            | "korean-hanja-informal"
            // 7.1.3. Chinese:
            | "simp-chinese-formal"
            | "simp-chinese-informal"
            | "trad-chinese-formal"
            | "trad-chinese-informal"
            // 7.2. Ethiopic Numeric Counter Style:
            | "ethiopic-numeric"
    )
}
