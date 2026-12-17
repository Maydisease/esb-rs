//! Port of esbuild's "internal/css_parser/css_decls_border_radius.go".

use arena::{Alloc, CloneIn};
use css_ast::{
    tokens_equal_ignoring_whitespace, DBorderRadius, RDeclaration, Rule, Token, WhitespaceFlags, R, WHITESPACE_AFTER,
    WHITESPACE_BEFORE,
};
use css_lexer::{TDelimSlash, TEndOfFile};
use logger::{Loc, Range};

use crate::css_decls::{compact_token_quad, expand_token_quad};
use crate::css_decls_box::{UnitSafetyStatus, UnitSafetyTracker};

pub(crate) const BORDER_RADIUS_TOP_LEFT: usize = 0;
pub(crate) const BORDER_RADIUS_TOP_RIGHT: usize = 1;
pub(crate) const BORDER_RADIUS_BOTTOM_RIGHT: usize = 2;
pub(crate) const BORDER_RADIUS_BOTTOM_LEFT: usize = 3;

#[derive(Default)]
struct BorderRadiusCorner<'a> {
    first_token: Token<'a>,
    second_token: Token<'a>,
    unit_safety: UnitSafetyTracker<'a>,
    rule_index: u32,       // The index of the originating rule in the rules array
    was_single_rule: bool, // True if the originating rule was just for this side
}

#[derive(Default)]
pub(crate) struct BorderRadiusTracker<'a> {
    corners: [BorderRadiusCorner<'a>; 4],
    important: bool, // True if all active rules were flagged as "!important"
}

impl<'a> BorderRadiusTracker<'a> {
    fn update_corner(&mut self, rules: &mut [Rule<'a>], corner: usize, new: BorderRadiusCorner<'a>) {
        let old = &self.corners[corner];
        if old.first_token.kind != TEndOfFile
            && (!new.was_single_rule || old.was_single_rule)
            && old.unit_safety.status == UnitSafetyStatus::UnitSafe
            && new.unit_safety.status == UnitSafetyStatus::UnitSafe
        {
            rules[old.rule_index as usize] = Rule::default();
        }
        self.corners[corner] = new;
    }

    // Note: The declaration being processed is always the last rule in `rules`.
    pub(crate) fn mangle_corners(&mut self, alloc: Alloc<'a>, rules: &mut [Rule<'a>], minify_whitespace: bool) {
        let rule_index = (rules.len() - 1) as u32;
        let parsed = {
            let R::RDeclaration(decl) = &rules[rule_index as usize].data else { unreachable!() };
            // Reset if we see a change in the "!important" flag
            if self.important != decl.important {
                self.corners = Default::default();
                self.important = decl.important;
            }

            let tokens = &decl.value;
            let mut before_split = tokens.len();
            let mut after_split = tokens.len();

            // Search for the single slash if present
            for (i, t) in tokens.iter().enumerate() {
                if t.kind == TDelimSlash {
                    if before_split == tokens.len() {
                        before_split = i;
                        after_split = i + 1;
                    } else {
                        // Multiple slashes are an error
                        self.corners = Default::default();
                        return;
                    }
                }
            }

            // Use a single tracker for the whole rule
            let mut unit_safety = UnitSafetyTracker::default();
            for t in &tokens[..before_split] {
                unit_safety.include_unit_of(t);
            }
            for t in &tokens[after_split..] {
                unit_safety.include_unit_of(t);
            }

            let first_radii = expand_token_quad(alloc, &tokens[..before_split], b"");
            let last_radii = expand_token_quad(alloc, &tokens[after_split..], b"");

            // Stop now if the pattern wasn't matched
            let Some(first_radii) = first_radii else {
                self.corners = Default::default();
                return;
            };
            if before_split < after_split && last_radii.is_none() {
                self.corners = Default::default();
                return;
            }

            (first_radii, last_radii, unit_safety, decl.key_range)
        };

        let (first_radii, last_radii, unit_safety, key_range) = parsed;

        // Handle the first radii
        for (corner, mut t) in first_radii.into_iter().enumerate() {
            if unit_safety.status == UnitSafetyStatus::UnitSafe {
                t.turn_length_into_number_if_zero();
            }
            let second_token = t.clone_in(alloc);
            self.update_corner(
                rules,
                corner,
                BorderRadiusCorner { first_token: t, second_token, unit_safety, rule_index, was_single_rule: false },
            );
        }

        // Handle the last radii
        if let Some(last_radii) = last_radii {
            for (corner, mut t) in last_radii.into_iter().enumerate() {
                if unit_safety.status == UnitSafetyStatus::UnitSafe {
                    t.turn_length_into_number_if_zero();
                }
                self.corners[corner].second_token = t;
            }
        }

        // Success
        self.compact_rules(alloc, rules, key_range, minify_whitespace);
    }

    // Note: The declaration being processed is always the last rule in `rules`.
    pub(crate) fn mangle_corner(
        &mut self,
        alloc: Alloc<'a>,
        rules: &mut [Rule<'a>],
        minify_whitespace: bool,
        corner: usize,
    ) {
        let rule_index = (rules.len() - 1) as u32;
        let matched = {
            let R::RDeclaration(decl) = &mut rules[rule_index as usize].data else { unreachable!() };
            // Reset if we see a change in the "!important" flag
            if self.important != decl.important {
                self.corners = Default::default();
                self.important = decl.important;
            }

            let tokens = &mut decl.value;
            if (tokens.len() == 1 && tokens[0].kind.is_numeric())
                || (tokens.len() == 2 && tokens[0].kind.is_numeric() && tokens[1].kind.is_numeric())
            {
                let mut first_token = tokens[0].clone_in(alloc);
                let mut second_token =
                    if tokens.len() == 2 { tokens[1].clone_in(alloc) } else { first_token.clone_in(alloc) };

                // Check to see if these units are safe to use in every browser
                let mut unit_safety = UnitSafetyTracker::default();
                unit_safety.include_unit_of(&first_token);
                unit_safety.include_unit_of(&second_token);

                // Only collapse "0unit" into "0" if the unit is safe
                if unit_safety.status == UnitSafetyStatus::UnitSafe && first_token.turn_length_into_number_if_zero() {
                    tokens[0] = first_token.clone_in(alloc);
                }
                if tokens.len() == 2 {
                    if unit_safety.status == UnitSafetyStatus::UnitSafe
                        && second_token.turn_length_into_number_if_zero()
                    {
                        tokens[1] = second_token.clone_in(alloc);
                    }

                    // If both tokens are equal, merge them into one
                    if first_token.equal_ignoring_whitespace(&second_token) {
                        tokens[0].whitespace &= !WHITESPACE_AFTER;
                        tokens.truncate(1);
                    }
                }

                Some((first_token, second_token, unit_safety, decl.key_range))
            } else {
                None
            }
        };

        if let Some((first_token, second_token, unit_safety, key_range)) = matched {
            self.update_corner(
                rules,
                corner,
                BorderRadiusCorner { first_token, second_token, unit_safety, rule_index, was_single_rule: true },
            );
            self.compact_rules(alloc, rules, key_range, minify_whitespace);
        } else {
            self.corners = Default::default();
        }
    }

    fn compact_rules(&self, alloc: Alloc<'a>, rules: &mut [Rule<'a>], key_range: Range, minify_whitespace: bool) {
        // All tokens must be present
        if self.corners[0].first_token.kind == TEndOfFile
            || self.corners[1].first_token.kind == TEndOfFile
            || self.corners[2].first_token.kind == TEndOfFile
            || self.corners[3].first_token.kind == TEndOfFile
        {
            return;
        }

        // All tokens must have the same unit
        for side in &self.corners[1..] {
            if !side.unit_safety.is_safe_with(self.corners[0].unit_safety) {
                return;
            }
        }

        // Generate the most minimal representation
        let mut tokens = compact_token_quad(
            alloc,
            self.corners[0].first_token.clone_in(alloc),
            self.corners[1].first_token.clone_in(alloc),
            self.corners[2].first_token.clone_in(alloc),
            self.corners[3].first_token.clone_in(alloc),
            minify_whitespace,
        );
        let second_tokens = compact_token_quad(
            alloc,
            self.corners[0].second_token.clone_in(alloc),
            self.corners[1].second_token.clone_in(alloc),
            self.corners[2].second_token.clone_in(alloc),
            self.corners[3].second_token.clone_in(alloc),
            minify_whitespace,
        );
        if !tokens_equal_ignoring_whitespace(&tokens, &second_tokens) {
            let mut whitespace = WhitespaceFlags(0);
            if !minify_whitespace {
                whitespace = WHITESPACE_BEFORE | WHITESPACE_AFTER;
            }
            let slash_loc = tokens[tokens.len() - 1].loc;
            tokens
                .push(alloc, Token { loc: slash_loc, kind: TDelimSlash, text: b"/", whitespace, ..Default::default() });
            for tok in second_tokens {
                tokens.push(alloc, tok);
            }
        }

        // Remove all of the existing declarations
        let mut min_loc = Loc::default();
        for (i, corner) in self.corners.iter().enumerate() {
            let loc = rules[corner.rule_index as usize].loc;
            if i == 0 || loc.start < min_loc.start {
                min_loc = loc;
            }
            rules[corner.rule_index as usize] = Rule::default();
        }

        // Insert the combined declaration where the last rule was
        rules[self.corners[3].rule_index as usize] = Rule {
            loc: min_loc,
            data: R::RDeclaration(alloc.new_box(RDeclaration {
                key: DBorderRadius,
                key_text: b"border-radius",
                value: tokens,
                key_range,
                important: self.important,
            })),
        };
    }
}
