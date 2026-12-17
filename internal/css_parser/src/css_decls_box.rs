//! Port of esbuild's "internal/css_parser/css_decls_box.go".

use arena::{Alloc, CloneIn};
use css_ast::{DUnknown, RDeclaration, Rule, Token, D, R};
use css_lexer::{TDimension, TEndOfFile, TIdent, TNumber, TPercentage};
use go_std::{strings::equal_fold, utf8::to_string_like_go};
use logger::{Loc, Range};

use crate::css_decls::{compact_token_quad, expand_token_quad};

pub(crate) const BOX_TOP: usize = 0;
pub(crate) const BOX_RIGHT: usize = 1;
pub(crate) const BOX_BOTTOM: usize = 2;
pub(crate) const BOX_LEFT: usize = 3;

#[derive(Default)]
pub(crate) struct BoxSide<'a> {
    pub(crate) token: Token<'a>,
    pub(crate) unit_safety: UnitSafetyTracker<'a>,
    pub(crate) rule_index: u32,       // The index of the originating rule in the rules array
    pub(crate) was_single_rule: bool, // True if the originating rule was just for this side
}

pub(crate) struct BoxTracker<'a> {
    pub(crate) key_text: &'a [u8],
    pub(crate) sides: [BoxSide<'a>; 4],
    pub(crate) allow_auto: bool, // If true, allow the "auto" keyword
    pub(crate) important: bool,  // True if all active rules were flagged as "!important"
    pub(crate) key: D,
}

#[repr(u8)]
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum UnitSafetyStatus {
    #[default]
    UnitSafe, // "margin: 0 1px 2cm 3%;"
    UnitUnsafeSingle, // "margin: 0 1vw 2vw 3vw;"
    UnitUnsafeMixed,  // "margin: 0 1vw 2vh 3ch;"
}

// We can only compact rules together if they have the same unit safety level.
// We want to avoid a situation where the browser treats some of the original
// rules as valid and others as invalid.
//
//	Safe:
//	  top: 1px; left: 0; bottom: 1px; right: 0;
//	  top: 1Q; left: 2Q; bottom: 3Q; right: 4Q;
//
//	Unsafe:
//	  top: 1vh; left: 2vw; bottom: 3vh; right: 4vw;
//	  top: 1Q; left: 2Q; bottom: 3Q; right: 0;
//	  inset: 1Q 0 0 0; top: 0;
#[derive(Clone, Copy, Default)]
pub(crate) struct UnitSafetyTracker<'a> {
    pub(crate) unit: &'a [u8],
    pub(crate) status: UnitSafetyStatus,
}

impl<'a> UnitSafetyTracker<'a> {
    pub(crate) fn is_safe_with(self, b: UnitSafetyTracker<'a>) -> bool {
        self.status == b.status
            && self.status != UnitSafetyStatus::UnitUnsafeMixed
            && (self.status != UnitSafetyStatus::UnitUnsafeSingle || self.unit == b.unit)
    }

    pub(crate) fn include_unit_of(&mut self, token: &Token<'a>) {
        match token.kind {
            TNumber => {
                if token.text == b"0" {
                    return;
                }
            }

            TPercentage => {
                return;
            }

            TDimension => {
                if token.dimension_unit_is_safe_length() {
                    return;
                } else {
                    let unit = token.dimension_unit();
                    if self.status == UnitSafetyStatus::UnitSafe {
                        self.status = UnitSafetyStatus::UnitUnsafeSingle;
                        self.unit = unit;
                        return;
                    } else if self.status == UnitSafetyStatus::UnitUnsafeSingle && self.unit == unit {
                        return;
                    }
                }
            }

            _ => {}
        }

        self.status = UnitSafetyStatus::UnitUnsafeMixed;
    }
}

impl<'a> BoxTracker<'a> {
    pub(crate) fn new(key: D, key_text: &'a [u8], allow_auto: bool) -> Self {
        Self { key_text, sides: Default::default(), allow_auto, important: false, key }
    }

    fn update_side(&mut self, rules: &mut [Rule<'a>], side: usize, new: BoxSide<'a>) {
        let old = &self.sides[side];
        if old.token.kind != TEndOfFile
            && (!new.was_single_rule || old.was_single_rule)
            && old.unit_safety.status == UnitSafetyStatus::UnitSafe
            && new.unit_safety.status == UnitSafetyStatus::UnitSafe
        {
            rules[old.rule_index as usize] = Rule::default();
        }
        self.sides[side] = new;
    }

    // Note: The declaration being processed is always the last rule in `rules`.
    pub(crate) fn mangle_sides(&mut self, alloc: Alloc<'a>, rules: &mut [Rule<'a>], minify_whitespace: bool) {
        let rule_index = (rules.len() - 1) as u32;
        let (decl_important, decl_key_range, quad) = {
            let R::RDeclaration(decl) = &rules[rule_index as usize].data else { unreachable!() };
            // Reset if we see a change in the "!important" flag
            if self.important != decl.important {
                self.sides = Default::default();
                self.important = decl.important;
            }

            let allowed_ident: &[u8] = if self.allow_auto { b"auto" } else { b"" };
            (decl.important, decl.key_range, expand_token_quad(alloc, &decl.value, allowed_ident))
        };
        let _ = decl_important;

        if let Some(quad) = quad {
            // Use a single tracker for the whole rule
            let mut unit_safety = UnitSafetyTracker::default();
            for t in &quad {
                if !self.allow_auto || t.kind.is_numeric() {
                    unit_safety.include_unit_of(t);
                }
            }
            for (side, mut t) in quad.into_iter().enumerate() {
                if unit_safety.status == UnitSafetyStatus::UnitSafe {
                    t.turn_length_into_number_if_zero();
                }
                self.update_side(rules, side, BoxSide { token: t, rule_index, unit_safety, was_single_rule: false });
            }
            self.compact_rules(alloc, rules, decl_key_range, minify_whitespace);
        } else {
            self.sides = Default::default();
        }
    }

    // Note: The declaration being processed is always the last rule in `rules`.
    pub(crate) fn mangle_side(
        &mut self,
        alloc: Alloc<'a>,
        rules: &mut [Rule<'a>],
        minify_whitespace: bool,
        side: usize,
    ) {
        let rule_index = (rules.len() - 1) as u32;
        let matched = {
            let R::RDeclaration(decl) = &mut rules[rule_index as usize].data else { unreachable!() };
            // Reset if we see a change in the "!important" flag
            if self.important != decl.important {
                self.sides = Default::default();
                self.important = decl.important;
            }

            if decl.value.len() == 1 {
                let t = &mut decl.value[0];
                if t.kind.is_numeric()
                    || (t.kind == TIdent && self.allow_auto && equal_fold(&to_string_like_go(t.text), "auto"))
                {
                    let mut unit_safety = UnitSafetyTracker::default();
                    if !self.allow_auto || t.kind.is_numeric() {
                        unit_safety.include_unit_of(t);
                    }
                    if unit_safety.status == UnitSafetyStatus::UnitSafe {
                        t.turn_length_into_number_if_zero();
                    }
                    Some((t.clone_in(alloc), unit_safety, decl.key_range))
                } else {
                    None
                }
            } else {
                None
            }
        };

        if let Some((t, unit_safety, key_range)) = matched {
            self.update_side(rules, side, BoxSide { token: t, rule_index, was_single_rule: true, unit_safety });
            self.compact_rules(alloc, rules, key_range, minify_whitespace);
            return;
        }

        self.sides = Default::default();
    }

    fn compact_rules(&self, alloc: Alloc<'a>, rules: &mut [Rule<'a>], key_range: Range, minify_whitespace: bool) {
        // Don't compact if the shorthand form is unsupported
        if self.key == DUnknown {
            return;
        }

        // All tokens must be present
        if self.sides[0].token.kind == TEndOfFile
            || self.sides[1].token.kind == TEndOfFile
            || self.sides[2].token.kind == TEndOfFile
            || self.sides[3].token.kind == TEndOfFile
        {
            return;
        }

        // All tokens must have the same unit
        for side in &self.sides[1..] {
            if !side.unit_safety.is_safe_with(self.sides[0].unit_safety) {
                return;
            }
        }

        // Generate the most minimal representation
        let tokens = compact_token_quad(
            alloc,
            self.sides[0].token.clone_in(alloc),
            self.sides[1].token.clone_in(alloc),
            self.sides[2].token.clone_in(alloc),
            self.sides[3].token.clone_in(alloc),
            minify_whitespace,
        );

        // Remove all of the existing declarations
        let mut min_loc = Loc::default();
        for (i, side) in self.sides.iter().enumerate() {
            let loc = rules[side.rule_index as usize].loc;
            if i == 0 || loc.start < min_loc.start {
                min_loc = loc;
            }
            rules[side.rule_index as usize] = Rule::default();
        }

        // Insert the combined declaration where the last rule was
        rules[self.sides[3].rule_index as usize] = Rule {
            loc: min_loc,
            data: R::RDeclaration(alloc.new_box(RDeclaration {
                key: self.key,
                key_text: self.key_text,
                value: tokens,
                key_range,
                important: self.important,
            })),
        };
    }
}
