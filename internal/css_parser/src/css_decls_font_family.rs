//! Port of esbuild's "internal/css_parser/css_decls_font_family.go".

use arena::{CloneIn, Vec};
use css_ast::{Token, WhitespaceFlags, WHITESPACE_BEFORE};
use css_lexer::{is_name_continue, would_start_identifier_without_escapes, TComma, TIdent, TString};
use go_std::{
    strings::to_lower,
    utf8::{runes, to_string_like_go},
};

use crate::css_parser::Parser;

// These keywords usually require special handling when parsing.

// Declaring a property to have these values explicitly specifies a particular
// defaulting behavior instead of setting the property to that identifier value.
// As specified in CSS Values and Units Level 3, all CSS properties can accept
// these values.
//
// For example, "font-family: 'inherit'" sets the font family to the font named
// "inherit" while "font-family: inherit" sets the font family to the inherited
// value.
//
// Note that other CSS specifications can define additional CSS-wide keywords,
// which we should copy here whenever new ones are created so we can quote those
// identifiers to avoid collisions with any newly-created CSS-wide keywords.
pub(crate) fn is_css_wide_and_reserved_keyword(lower: &str) -> bool {
    matches!(
        lower,
        // CSS Values and Units Level 3: https://drafts.csswg.org/css-values-3/#common-keywords
        "initial" // CSS-wide keyword
        | "inherit" // CSS-wide keyword
        | "unset" // CSS-wide keyword
        | "default" // CSS reserved keyword
        // CSS Cascading and Inheritance Level 5: https://drafts.csswg.org/css-cascade-5/#defaulting-keywords
        | "revert" // Cascade-dependent keyword
        | "revert-layer" // Cascade-dependent keyword
    )
}

// Font family names that happen to be the same as a keyword value must be
// quoted to prevent confusion with the keywords with the same names. UAs must
// not consider these keywords as matching the <family-name> type.
// Specification: https://drafts.csswg.org/css-fonts/#generic-font-families
fn is_generic_family_name(text: &str) -> bool {
    matches!(
        text,
        "serif"
            | "sans-serif"
            | "cursive"
            | "fantasy"
            | "monospace"
            | "system-ui"
            | "emoji"
            | "math"
            | "fangsong"
            | "ui-serif"
            | "ui-sans-serif"
            | "ui-monospace"
            | "ui-rounded"
    )
}

impl<'a> Parser<'a, '_> {
    // Specification: https://drafts.csswg.org/css-fonts/#font-family-prop
    pub(crate) fn mangle_font_family(&self, tokens: &[Token<'a>]) -> Option<Vec<'a, Token<'a>>> {
        let mut result = self.alloc.new_vec();
        let mut rest = self.mangle_family_name_or_generic_name(&mut result, tokens)?;

        while !rest.is_empty() && rest[0].kind == TComma {
            result.push(self.alloc, rest[0].clone_in(self.alloc));
            rest = self.mangle_family_name_or_generic_name(&mut result, &rest[1..])?;
        }

        if !rest.is_empty() {
            return None;
        }

        Some(result)
    }

    fn mangle_family_name_or_generic_name<'t>(
        &self,
        result: &mut Vec<'a, Token<'a>>,
        mut tokens: &'t [Token<'a>],
    ) -> Option<&'t [Token<'a>]> {
        if !tokens.is_empty() {
            let mut t = &tokens[0];

            // Handle <generic-family>
            if t.kind == TIdent && std::str::from_utf8(t.text).is_ok_and(is_generic_family_name) {
                result.push(self.alloc, t.clone_in(self.alloc));
                return Some(&tokens[1..]);
            }

            // Handle <family-name>
            if t.kind == TString {
                // "If a sequence of identifiers is given as a <family-name>, the computed
                // value is the name converted to a string by joining all the identifiers
                // in the sequence by single spaces."
                //
                // More information: https://mathiasbynens.be/notes/unquoted-font-family
                for name in t.text.split(|&b| b == b' ') {
                    if !is_valid_custom_ident(name, is_generic_family_name) {
                        result.push(self.alloc, t.clone_in(self.alloc));
                        return Some(&tokens[1..]);
                    }
                }
                for (i, name) in t.text.split(|&b| b == b' ').enumerate() {
                    let mut whitespace = WhitespaceFlags(0);
                    if i != 0 || !self.options.minify_whitespace {
                        whitespace = WHITESPACE_BEFORE;
                    }
                    result.push(
                        self.alloc,
                        Token { loc: t.loc, kind: TIdent, text: name, whitespace, ..Default::default() },
                    );
                }
                return Some(&tokens[1..]);
            }

            // "Font family names other than generic families must either be given
            // quoted as <string>s, or unquoted as a sequence of one or more
            // <custom-ident>."
            if t.kind == TIdent {
                loop {
                    if !is_valid_custom_ident(t.text, is_generic_family_name) {
                        return None;
                    }
                    result.push(self.alloc, t.clone_in(self.alloc));
                    tokens = &tokens[1..];
                    if tokens.is_empty() || tokens[0].kind != TIdent {
                        break;
                    }
                    t = &tokens[0];
                }
                return Some(tokens);
            }
        }

        // Anything other than the cases listed above causes us to bail
        None
    }
}

// Specification: https://drafts.csswg.org/css-values-4/#custom-idents
fn is_valid_custom_ident(text: &[u8], predefined_keywords: impl std::ops::Fn(&str) -> bool) -> bool {
    let lowered_text = to_lower(&to_string_like_go(text));

    if predefined_keywords(&lowered_text) {
        return false;
    }
    if is_css_wide_and_reserved_keyword(&lowered_text) {
        return false;
    }
    if lowered_text.is_empty() {
        return false;
    }

    // validate if it contains characters which needs to be escaped
    if !would_start_identifier_without_escapes(text) {
        return false;
    }
    for (_, c) in runes(text) {
        if !is_name_continue(c) {
            return false;
        }
    }

    true
}
