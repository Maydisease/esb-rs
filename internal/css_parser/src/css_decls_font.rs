//! Port of esbuild's "internal/css_parser/css_decls_font.go".

use arena::{CloneIn, Vec};
use css_ast::{Token, WhitespaceFlags, WHITESPACE_AFTER, WHITESPACE_BEFORE};
use css_lexer::{TDelimSlash, TDimension, TIdent, TNumber, TPercentage, TString};
use go_std::{strings::to_lower, utf8::to_string_like_go};

use crate::css_parser::Parser;

impl<'a> Parser<'a, '_> {
    // Specification: https://drafts.csswg.org/css-fonts/#font-prop
    // [ <font-style> || <font-variant-css2> || <font-weight> || <font-stretch-css3> ]? <font-size> [ / <line-height> ]? <font-family>
    pub(crate) fn mangle_font(&self, tokens: Vec<'a, Token<'a>>) -> Vec<'a, Token<'a>> {
        let mut result = self.alloc.new_vec();

        // Scan up to the font size
        let mut pos = 0;
        while pos < tokens.len() {
            let token = &tokens[pos];
            if is_font_size(token) {
                break;
            }

            match token.kind {
                TIdent => {
                    match to_lower(&to_string_like_go(token.text)).as_str() {
                        "normal" => {
                            // "All subproperties of the font property are first reset to their initial values"
                            // This implies that "normal" doesn't do anything. Also all of the optional values
                            // contain "normal" as an option and they are unordered so it's impossible to say
                            // what property "normal" corresponds to. Just drop these tokens to save space.
                            pos += 1;
                            continue;
                        }

                        // <font-style>
                        "italic" => {}
                        "oblique" => {
                            if pos + 1 < tokens.len() && tokens[pos + 1].is_angle() {
                                result.push(self.alloc, token.clone_in(self.alloc));
                                result.push(self.alloc, tokens[pos + 1].clone_in(self.alloc));
                                pos += 2;
                                continue;
                            }
                        }

                        // <font-variant-css2>
                        "small-caps" => {}

                        // <font-weight>
                        "bold" | "bolder" | "lighter" => {
                            result.push(self.alloc, self.mangle_font_weight(token.clone_in(self.alloc)));
                            pos += 1;
                            continue;
                        }

                        // <font-stretch-css3>
                        "ultra-condensed" | "extra-condensed" | "condensed" | "semi-condensed" | "semi-expanded"
                        | "expanded" | "extra-expanded" | "ultra-expanded" => {}

                        _ => {
                            // All other tokens are unrecognized, so we bail if we hit one
                            return tokens;
                        }
                    }
                    result.push(self.alloc, token.clone_in(self.alloc));
                }

                TNumber => {
                    // "Only values greater than or equal to 1, and less than or equal to
                    // 1000, are valid, and all other values are invalid."
                    let value = std::str::from_utf8(token.text)
                        .ok()
                        .and_then(|s| s.parse::<f64>().ok())
                        .filter(|v| v.is_finite());
                    match value {
                        Some(v) if (1.0..=1000.0).contains(&v) => {}
                        _ => return tokens,
                    }
                    result.push(self.alloc, token.clone_in(self.alloc));
                }

                _ => {
                    // All other tokens are unrecognized, so we bail if we hit one
                    return tokens;
                }
            }

            pos += 1;
        }

        // <font-size>
        if pos == tokens.len() {
            return tokens;
        }
        result.push(self.alloc, tokens[pos].clone_in(self.alloc));
        pos += 1;

        // / <line-height>
        if pos < tokens.len() && tokens[pos].kind == TDelimSlash {
            if pos + 1 == tokens.len() {
                return tokens;
            }
            result.push(self.alloc, tokens[pos].clone_in(self.alloc));
            result.push(self.alloc, tokens[pos + 1].clone_in(self.alloc));
            pos += 2;

            // Remove the whitespace around the "/" character
            if self.options.minify_whitespace {
                let len = result.len();
                result[len - 3].whitespace &= !WHITESPACE_AFTER;
                result[len - 2].whitespace = WhitespaceFlags(0);
                result[len - 1].whitespace &= !WHITESPACE_BEFORE;
            }
        }

        // <font-family>
        if let Some(mut family) = self.mangle_font_family(&tokens[pos..]) {
            if !result.is_empty() && !family.is_empty() && family[0].kind != TString {
                family[0].whitespace |= WHITESPACE_BEFORE;
            }
            for tok in family {
                result.push(self.alloc, tok);
            }
            return result;
        }
        tokens
    }
}

fn is_font_size_keyword(lower: &str) -> bool {
    matches!(
        lower,
        // <absolute-size>: https://drafts.csswg.org/css-fonts/#valdef-font-size-absolute-size
        "xx-small"
            | "x-small"
            | "small"
            | "medium"
            | "large"
            | "x-large"
            | "xx-large"
            | "xxx-large"
            // <relative-size>: https://drafts.csswg.org/css-fonts/#valdef-font-size-relative-size
            | "larger"
            | "smaller"
    )
}

// Specification: https://drafts.csswg.org/css-fonts/#font-size-prop
fn is_font_size(token: &Token<'_>) -> bool {
    // <length-percentage>
    if token.kind == TDimension || token.kind == TPercentage {
        return true;
    }

    // <absolute-size> or <relative-size>
    if token.kind == TIdent {
        return is_font_size_keyword(&to_lower(&to_string_like_go(token.text)));
    }

    false
}
