//! Port of esbuild's "internal/css_parser/css_decls.go".

use std::collections::HashSet;

use arena::{Alloc, CloneIn, Vec};
use compat::{COLOR_FUNCTIONS, INSET_PROPERTY, KHTML_PREFIX, MOZ_PREFIX, MS_PREFIX, O_PREFIX, WEBKIT_PREFIX};
use css_ast::{
    clone_tokens_without_import_records, tokens_equal, DAnimation, DAnimationName, DBackground, DBackgroundClip,
    DBackgroundColor, DBackgroundImage, DBorderBlockEndColor, DBorderBlockStartColor, DBorderBottomColor,
    DBorderBottomLeftRadius, DBorderBottomRightRadius, DBorderColor, DBorderImage, DBorderInlineEndColor,
    DBorderInlineStartColor, DBorderLeftColor, DBorderRadius, DBorderRightColor, DBorderTopColor, DBorderTopLeftRadius,
    DBorderTopRightRadius, DBottom, DBoxShadow, DCaretColor, DColor, DColumnRuleColor, DComposes, DContainer,
    DContainerName, DFill, DFloodColor, DFont, DFontFamily, DFontWeight, DHeight, DInset, DLeft, DLightingColor,
    DListStyle, DListStyleType, DMargin, DMarginBottom, DMarginLeft, DMarginRight, DMarginTop, DMaskComposite,
    DMaskImage, DMaxHeight, DMaxWidth, DMinHeight, DMinWidth, DOutlineColor, DPadding, DPaddingBottom, DPaddingLeft,
    DPaddingRight, DPaddingTop, DPosition, DRight, DStopColor, DStroke, DTextDecorationColor, DTextEmphasisColor, DTop,
    DTransform, DUnknown, DUserSelect, DWidth, RDeclaration, Rule, Token, WhitespaceFlags, R, WHITESPACE_AFTER,
    WHITESPACE_BEFORE,
};
use css_lexer::{TComma, TIdent};
use go_std::{strings::equal_fold, utf8::to_string_like_go};
use logger::{Loc, Warning, MSG_ID_CSS_CSS_SYNTAX_ERROR};

use crate::css_decls_border_radius::{
    BorderRadiusTracker, BORDER_RADIUS_BOTTOM_LEFT, BORDER_RADIUS_BOTTOM_RIGHT, BORDER_RADIUS_TOP_LEFT,
    BORDER_RADIUS_TOP_RIGHT,
};
use crate::css_decls_box::{BoxTracker, BOX_BOTTOM, BOX_LEFT, BOX_RIGHT, BOX_TOP};
use crate::css_decls_composes::ComposesContext;
use crate::css_parser::{Parser, SymbolMode};

impl<'a> Parser<'a, '_> {
    #[allow(dead_code)] // Used by css_decls_color.go and css_decls_gradient.go
    pub(crate) fn comma_token(&self, loc: Loc) -> Token<'a> {
        let mut t = Token { loc, kind: TComma, text: b",", ..Default::default() };
        if !self.options.minify_whitespace {
            t.whitespace = WHITESPACE_AFTER;
        }
        t
    }
}

pub(crate) fn expand_token_quad<'a>(
    alloc: Alloc<'a>,
    tokens: &[Token<'a>],
    allowed_ident: &[u8],
) -> Option<[Token<'a>; 4]> {
    let n = tokens.len();
    if !(1..=4).contains(&n) {
        return None;
    }

    // Don't do this if we encounter any unexpected tokens such as "var()"
    for t in tokens {
        if !t.kind.is_numeric() && (t.kind != TIdent || allowed_ident.is_empty() || t.text != allowed_ident) {
            return None;
        }
    }

    let t0 = tokens[0].clone_in(alloc);
    let t1 = if n > 1 { tokens[1].clone_in(alloc) } else { t0.clone_in(alloc) };
    let t2 = if n > 2 { tokens[2].clone_in(alloc) } else { t0.clone_in(alloc) };
    let t3 = if n > 3 { tokens[3].clone_in(alloc) } else { t1.clone_in(alloc) };

    Some([t0, t1, t2, t3])
}

pub(crate) fn compact_token_quad<'a>(
    alloc: Alloc<'a>,
    a: Token<'a>,
    b: Token<'a>,
    c: Token<'a>,
    d: Token<'a>,
    minify_whitespace: bool,
) -> Vec<'a, Token<'a>> {
    let mut tokens = alloc.vec_with_capacity(4);
    tokens.push(alloc, a);
    tokens.push(alloc, b);
    tokens.push(alloc, c);
    tokens.push(alloc, d);
    if tokens[3].equal_ignoring_whitespace(&tokens[1]) {
        if tokens[2].equal_ignoring_whitespace(&tokens[0]) {
            if tokens[1].equal_ignoring_whitespace(&tokens[0]) {
                tokens.truncate(1);
            } else {
                tokens.truncate(2);
            }
        } else {
            tokens.truncate(3);
        }
    }
    let len = tokens.len();
    for (i, tok) in tokens.iter_mut().enumerate() {
        let mut whitespace = WhitespaceFlags(0);
        if !minify_whitespace || i > 0 {
            whitespace |= WHITESPACE_BEFORE;
        }
        if i + 1 < len {
            whitespace |= WHITESPACE_AFTER;
        }
        tok.whitespace = whitespace;
    }
    tokens
}

impl<'a> Parser<'a, '_> {
    pub(crate) fn process_declarations(
        &mut self,
        mut rules: Vec<'a, Rule<'a>>,
        composes_context: Option<&ComposesContext>,
    ) -> Vec<'a, Rule<'a>> {
        let mut margin = BoxTracker::new(DMargin, b"margin", true);
        let mut padding = BoxTracker::new(DPadding, b"padding", false);
        let mut inset = BoxTracker::new(DInset, b"inset", true);
        let mut border_radius = BorderRadiusTracker::default();
        let mut rewritten_rules: Vec<'a, Rule<'a>> = self.alloc.vec_with_capacity(rules.len());
        let mut did_warn_about_composes = false;
        let mut would_clip_color_flag = false;

        // Don't automatically generate the "inset" property if it's not supported
        if self.options.unsupported_css_features.has(INSET_PROPERTY) {
            inset.key = DUnknown;
            inset.key_text = b"";
        }

        // If this is a local class selector, track which CSS properties it declares.
        // This is used to warn when CSS "composes" is used incorrectly.
        if let Some(composes_context) = composes_context {
            for &r#ref in &composes_context.parent_refs {
                let composes = self.composes.entry(r#ref).or_default();
                for rule in &rules {
                    if let R::RDeclaration(decl) = &rule.data {
                        if decl.key != DComposes {
                            composes.properties.insert(decl.key_text, decl.key_range.loc);
                        }
                    }
                }
            }
        }

        // Only generate this map if it's needed
        let declaration_keys: Option<HashSet<&'a [u8]>> = if !self.options.css_prefix_data.is_empty()
            && rules
                .iter()
                .any(|r| matches!(&r.data, R::RDeclaration(d) if self.options.css_prefix_data.contains_key(&d.key)))
        {
            let mut keys = HashSet::new();
            for rule in &rules {
                if let R::RDeclaration(decl) = &rule.data {
                    keys.insert(decl.key_text);
                }
            }
            Some(keys)
        } else {
            None
        };

        let mut i = 0usize;
        while i < rules.len() {
            // If the previous loop iteration would have clipped a color, we will
            // duplicate it and insert the clipped copy before the unclipped copy
            let (decl_index, track_would_clip) = if would_clip_color_flag {
                would_clip_color_flag = false;
                let last_idx = rewritten_rules.len() - 1;
                let cloned_rule = {
                    let prev = &rewritten_rules[last_idx];
                    let R::RDeclaration(decl) = &prev.data else { unreachable!() };
                    Rule {
                        loc: prev.loc,
                        data: R::RDeclaration(self.alloc.new_box(RDeclaration {
                            key_text: decl.key_text,
                            value: clone_tokens_without_import_records(self.alloc, &decl.value),
                            key_range: decl.key_range,
                            key: decl.key,
                            important: decl.important,
                        })),
                    }
                };
                rewritten_rules.push(self.alloc, cloned_rule);
                let len = rewritten_rules.len();
                rewritten_rules.swap(len - 2, len - 1);
                (len - 2, false)
            } else {
                let rule = std::mem::take(&mut rules[i]);
                let is_decl = matches!(&rule.data, R::RDeclaration(_));
                rewritten_rules.push(self.alloc, rule);
                if !is_decl {
                    i += 1;
                    continue;
                }
                (rewritten_rules.len() - 1, true)
            };

            let (rule_loc, decl_key) = {
                let rule = &rewritten_rules[decl_index];
                let R::RDeclaration(decl) = &rule.data else { unreachable!() };
                (rule.loc, decl.key)
            };

            let mut would_clip_color = track_would_clip.then_some(&mut would_clip_color_flag);

            match decl_key {
                DComposes => {
                    // Only process "composes" directives if we're in "local-css" or
                    // "global-css" mode. In these cases, "composes" directives will always
                    // be removed (because they are being processed) even if they contain
                    // errors. Otherwise we leave "composes" directives there untouched and
                    // don't check them for errors.
                    if self.options.symbol_mode != SymbolMode::Disabled {
                        let popped = rewritten_rules.pop().unwrap();
                        let R::RDeclaration(decl) = popped.data else { unreachable!() };
                        match composes_context {
                            None => {
                                if !did_warn_about_composes {
                                    did_warn_about_composes = true;
                                    self.log.add_id(
                                        MSG_ID_CSS_CSS_SYNTAX_ERROR,
                                        Warning,
                                        Some(&mut self.tracker),
                                        decl.key_range,
                                        "\"composes\" is not valid here".to_string(),
                                    );
                                }
                            }
                            Some(ctx) if ctx.problem_range.len > 0 => {
                                if !did_warn_about_composes {
                                    did_warn_about_composes = true;
                                    let note = self.tracker.msg_data(
                                        ctx.problem_range,
                                        "The parent selector is not a single class selector because of the syntax here:"
                                            .to_string(),
                                    );
                                    self.log.add_id_with_notes(
                                        MSG_ID_CSS_CSS_SYNTAX_ERROR,
                                        Warning,
                                        Some(&mut self.tracker),
                                        decl.key_range,
                                        "\"composes\" only works inside single class selectors".to_string(),
                                        vec![note],
                                    );
                                }
                            }
                            Some(ctx) => {
                                self.handle_composes_pragma(ctx, &decl.value);
                            }
                        }
                        i += 1;
                        continue;
                    }
                }

                DBackground => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    for tok in decl.value.iter_mut() {
                        let t = std::mem::take(tok);
                        let t = self.lower_and_minify_color(t, would_clip_color.as_deref_mut());
                        *tok = self.lower_and_minify_gradient(t, would_clip_color.as_deref_mut());
                    }
                }

                DBackgroundImage | DBorderImage | DMaskImage => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    for tok in decl.value.iter_mut() {
                        let t = std::mem::take(tok);
                        *tok = self.lower_and_minify_gradient(t, would_clip_color.as_deref_mut());
                    }
                }

                DBackgroundColor
                | DBorderBlockEndColor
                | DBorderBlockStartColor
                | DBorderBottomColor
                | DBorderColor
                | DBorderInlineEndColor
                | DBorderInlineStartColor
                | DBorderLeftColor
                | DBorderRightColor
                | DBorderTopColor
                | DCaretColor
                | DColor
                | DColumnRuleColor
                | DFill
                | DFloodColor
                | DLightingColor
                | DOutlineColor
                | DStopColor
                | DStroke
                | DTextDecorationColor
                | DTextEmphasisColor => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    if decl.value.len() == 1 {
                        let t = std::mem::take(&mut decl.value[0]);
                        decl.value[0] = self.lower_and_minify_color(t, would_clip_color.as_deref_mut());
                    }
                }

                DTransform => {
                    if self.options.minify_syntax {
                        let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                        let value = std::mem::take(&mut decl.value);
                        decl.value = self.mangle_transforms(value);
                    }
                }

                DBoxShadow => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    let value = std::mem::take(&mut decl.value);
                    decl.value = self.lower_and_mangle_box_shadows(value, would_clip_color);
                }

                // Container name
                DContainer => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    self.process_container_shorthand(&mut decl.value);
                }
                DContainerName => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    self.process_container_name(&mut decl.value);
                }

                // Animation name
                DAnimation => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    self.process_animation_shorthand(&mut decl.value);
                }
                DAnimationName => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    self.process_animation_name(&mut decl.value);
                }

                // List style
                DListStyle => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    self.process_list_style_shorthand(&mut decl.value);
                }
                DListStyleType => {
                    let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                    if decl.value.len() == 1 {
                        self.process_list_style_type(&mut decl.value[0]);
                    }
                }

                // Font
                DFont => {
                    if self.options.minify_syntax {
                        let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                        let value = std::mem::take(&mut decl.value);
                        decl.value = self.mangle_font(value);
                    }
                }
                DFontFamily => {
                    if self.options.minify_syntax {
                        let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                        if let Some(value) = self.mangle_font_family(&decl.value) {
                            decl.value = value;
                        }
                    }
                }
                DFontWeight => {
                    if self.options.minify_syntax {
                        let R::RDeclaration(decl) = &mut rewritten_rules[decl_index].data else { unreachable!() };
                        if decl.value.len() == 1 {
                            let t = std::mem::take(&mut decl.value[0]);
                            decl.value[0] = self.mangle_font_weight(t);
                        }
                    }
                }

                // Margin
                DMargin => {
                    if self.options.minify_syntax {
                        margin.mangle_sides(self.alloc, &mut rewritten_rules, self.options.minify_whitespace);
                    }
                }
                DMarginTop => {
                    if self.options.minify_syntax {
                        margin.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_TOP);
                    }
                }
                DMarginRight => {
                    if self.options.minify_syntax {
                        margin.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_RIGHT);
                    }
                }
                DMarginBottom => {
                    if self.options.minify_syntax {
                        margin.mangle_side(
                            self.alloc,
                            &mut rewritten_rules,
                            self.options.minify_whitespace,
                            BOX_BOTTOM,
                        );
                    }
                }
                DMarginLeft => {
                    if self.options.minify_syntax {
                        margin.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_LEFT);
                    }
                }

                // Padding
                DPadding => {
                    if self.options.minify_syntax {
                        padding.mangle_sides(self.alloc, &mut rewritten_rules, self.options.minify_whitespace);
                    }
                }
                DPaddingTop => {
                    if self.options.minify_syntax {
                        padding.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_TOP);
                    }
                }
                DPaddingRight => {
                    if self.options.minify_syntax {
                        padding.mangle_side(
                            self.alloc,
                            &mut rewritten_rules,
                            self.options.minify_whitespace,
                            BOX_RIGHT,
                        );
                    }
                }
                DPaddingBottom => {
                    if self.options.minify_syntax {
                        padding.mangle_side(
                            self.alloc,
                            &mut rewritten_rules,
                            self.options.minify_whitespace,
                            BOX_BOTTOM,
                        );
                    }
                }
                DPaddingLeft => {
                    if self.options.minify_syntax {
                        padding.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_LEFT);
                    }
                }

                // Inset
                DInset => {
                    let mut did_lower = false;
                    if self.options.unsupported_css_features.has(INSET_PROPERTY) {
                        let lowered = {
                            let R::RDeclaration(decl) = &rewritten_rules[decl_index].data else { unreachable!() };
                            self.lower_inset(rule_loc, decl)
                        };
                        if let Some(decls) = lowered {
                            rewritten_rules.pop();
                            for (side, decl_rule) in decls.into_iter().enumerate() {
                                rewritten_rules.push(self.alloc, decl_rule);
                                if self.options.minify_syntax {
                                    inset.mangle_side(
                                        self.alloc,
                                        &mut rewritten_rules,
                                        self.options.minify_whitespace,
                                        side,
                                    );
                                }
                            }
                            did_lower = true;
                        }
                    }
                    if !did_lower && self.options.minify_syntax {
                        inset.mangle_sides(self.alloc, &mut rewritten_rules, self.options.minify_whitespace);
                    }
                }
                DTop => {
                    if self.options.minify_syntax {
                        inset.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_TOP);
                    }
                }
                DRight => {
                    if self.options.minify_syntax {
                        inset.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_RIGHT);
                    }
                }
                DBottom => {
                    if self.options.minify_syntax {
                        inset.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_BOTTOM);
                    }
                }
                DLeft => {
                    if self.options.minify_syntax {
                        inset.mangle_side(self.alloc, &mut rewritten_rules, self.options.minify_whitespace, BOX_LEFT);
                    }
                }

                // Border radius
                DBorderRadius => {
                    if self.options.minify_syntax {
                        border_radius.mangle_corners(self.alloc, &mut rewritten_rules, self.options.minify_whitespace);
                    }
                }
                DBorderTopLeftRadius => {
                    if self.options.minify_syntax {
                        border_radius.mangle_corner(
                            self.alloc,
                            &mut rewritten_rules,
                            self.options.minify_whitespace,
                            BORDER_RADIUS_TOP_LEFT,
                        );
                    }
                }
                DBorderTopRightRadius => {
                    if self.options.minify_syntax {
                        border_radius.mangle_corner(
                            self.alloc,
                            &mut rewritten_rules,
                            self.options.minify_whitespace,
                            BORDER_RADIUS_TOP_RIGHT,
                        );
                    }
                }
                DBorderBottomRightRadius => {
                    if self.options.minify_syntax {
                        border_radius.mangle_corner(
                            self.alloc,
                            &mut rewritten_rules,
                            self.options.minify_whitespace,
                            BORDER_RADIUS_BOTTOM_RIGHT,
                        );
                    }
                }
                DBorderBottomLeftRadius => {
                    if self.options.minify_syntax {
                        border_radius.mangle_corner(
                            self.alloc,
                            &mut rewritten_rules,
                            self.options.minify_whitespace,
                            BORDER_RADIUS_BOTTOM_LEFT,
                        );
                    }
                }

                _ => {}
            }

            if let Some(&prefixes) = self.options.css_prefix_data.get(&decl_key) {
                let keys = declaration_keys.as_ref().unwrap();
                let mut cur_decl_index = decl_index;
                if prefixes.has(WEBKIT_PREFIX) {
                    cur_decl_index = self.insert_prefixed_declaration(
                        &mut rewritten_rules,
                        "-webkit-",
                        rule_loc,
                        cur_decl_index,
                        keys,
                    );
                }
                if prefixes.has(KHTML_PREFIX) {
                    cur_decl_index = self.insert_prefixed_declaration(
                        &mut rewritten_rules,
                        "-khtml-",
                        rule_loc,
                        cur_decl_index,
                        keys,
                    );
                }
                if prefixes.has(MOZ_PREFIX) {
                    cur_decl_index =
                        self.insert_prefixed_declaration(&mut rewritten_rules, "-moz-", rule_loc, cur_decl_index, keys);
                }
                if prefixes.has(MS_PREFIX) {
                    cur_decl_index =
                        self.insert_prefixed_declaration(&mut rewritten_rules, "-ms-", rule_loc, cur_decl_index, keys);
                }
                if prefixes.has(O_PREFIX) {
                    self.insert_prefixed_declaration(&mut rewritten_rules, "-o-", rule_loc, cur_decl_index, keys);
                }
            }

            // If this loop iteration would have clipped a color, the out-of-gamut
            // colors will not be clipped and this flag will be set. We then set up the
            // next iteration of the loop to duplicate this rule and process it again
            // with color clipping enabled.
            if would_clip_color_flag {
                if self.options.unsupported_css_features.has(COLOR_FUNCTIONS) {
                    // Only do this if there was no previous instance of that property so
                    // we avoid overwriting any manually-specified fallback values
                    for prev_rule in rewritten_rules[..rewritten_rules.len().saturating_sub(1)].iter().rev() {
                        if let R::RDeclaration(prev) = &prev_rule.data {
                            if prev.key == decl_key {
                                would_clip_color_flag = false;
                                break;
                            }
                        }
                    }
                    if would_clip_color_flag {
                        // If the code above would have clipped a color outside of the sRGB gamut,
                        // process this rule again so we can generate the clipped version next time
                        continue;
                    }
                }
                would_clip_color_flag = false;
            }

            i += 1;
        }

        // Compact removed rules
        if self.options.minify_syntax {
            let mut end = 0usize;
            for i in 0..rewritten_rules.len() {
                if !matches!(rewritten_rules[i].data, R::None) {
                    rewritten_rules.swap(end, i);
                    end += 1;
                }
            }
            rewritten_rules.truncate(end);
        }

        rewritten_rules
    }

    fn insert_prefixed_declaration(
        &self,
        rules: &mut Vec<'a, Rule<'a>>,
        prefix: &str,
        loc: Loc,
        decl_index: usize,
        declaration_keys: &HashSet<&'a [u8]>,
    ) -> usize {
        let (decl_key, decl_key_text, decl_key_range, decl_important, mut value, prefixed_key) = {
            let R::RDeclaration(decl) = &rules[decl_index].data else { return decl_index };
            let prefixed_key = [prefix.as_bytes(), decl.key_text].concat();

            // Don't insert a prefixed declaration if there already is one
            if declaration_keys.contains(prefixed_key.as_slice()) {
                // We found a previous declaration with a matching prefixed property.
                // The value is ignored, which matches the behavior of "autoprefixer".
                return decl_index;
            }

            // Additional special cases for when the prefix applies
            match decl.key {
                DBackgroundClip => {
                    // The prefix is only needed for "background-clip: text"
                    if decl.value.len() != 1
                        || decl.value[0].kind != TIdent
                        || !equal_fold(&to_string_like_go(decl.value[0].text), "text")
                    {
                        return decl_index;
                    }
                }

                DPosition => {
                    // The prefix is only needed for "position: sticky"
                    if decl.value.len() != 1
                        || decl.value[0].kind != TIdent
                        || !equal_fold(&to_string_like_go(decl.value[0].text), "sticky")
                    {
                        return decl_index;
                    }
                }

                DWidth | DMinWidth | DMaxWidth | DHeight | DMinHeight | DMaxHeight => {
                    // The prefix is only needed for "width: stretch"
                    if decl.value.len() != 1
                        || decl.value[0].kind != TIdent
                        || !equal_fold(&to_string_like_go(decl.value[0].text), "stretch")
                    {
                        return decl_index;
                    }
                }

                _ => {}
            }

            (
                decl.key,
                decl.key_text,
                decl.key_range,
                decl.important,
                clone_tokens_without_import_records(self.alloc, &decl.value),
                prefixed_key,
            )
        };

        let mut key_text: &'a [u8] = self.alloc.slice(&prefixed_key);

        // Additional special cases for how to transform the contents
        match decl_key {
            DPosition => {
                // The prefix applies to the value, not the property
                key_text = decl_key_text;
                value[0].text = b"-webkit-sticky";
            }

            DWidth | DMinWidth | DMaxWidth | DHeight | DMinHeight | DMaxHeight => {
                // The prefix applies to the value, not the property
                key_text = decl_key_text;

                // This currently only applies to "stretch" (already checked above)
                match prefix {
                    "-webkit-" => value[0].text = b"-webkit-fill-available",
                    "-moz-" => value[0].text = b"-moz-available",
                    _ => {}
                }
            }

            DUserSelect => {
                // The prefix applies to the value as well as the property
                if prefix == "-moz-"
                    && value.len() == 1
                    && value[0].kind == TIdent
                    && equal_fold(&to_string_like_go(value[0].text), "none")
                {
                    value[0].text = b"-moz-none";
                }
            }

            DMaskComposite => {
                // WebKit uses different names for these values
                if prefix == "-webkit-" {
                    for token in value.iter_mut() {
                        if token.kind == TIdent {
                            match token.text {
                                b"add" => token.text = b"source-over",
                                b"subtract" => token.text = b"source-out",
                                b"intersect" => token.text = b"source-in",
                                b"exclude" => token.text = b"xor",
                                _ => {}
                            }
                        }
                    }
                }
            }

            _ => {}
        }

        // If we didn't change the key, manually search for a previous duplicate rule
        if key_text == decl_key_text {
            for rule in rules.iter() {
                if let R::RDeclaration(prev_decl) = &rule.data {
                    if prev_decl.key_text == key_text && tokens_equal(&prev_decl.value, &value, None) {
                        return decl_index;
                    }
                }
            }
        }

        let prefixed = Rule {
            loc,
            data: R::RDeclaration(self.alloc.new_box(RDeclaration {
                key_text,
                key_range: decl_key_range,
                value,
                important: decl_important,
                key: DUnknown,
            })),
        };

        // Overwrite the latest declaration with the prefixed declaration
        // Re-add the latest declaration after the inserted declaration
        let last = rules.len() - 1;
        if decl_index == last {
            let orig = std::mem::replace(&mut rules[last], prefixed);
            rules.push(self.alloc, orig);
            rules.len() - 1
        } else {
            // Note: On a color-clipping retry pass, decl_index is len - 2; clone the declaration
            // to match Go's shared pointer append at the end of rewrittenRules.
            let orig_clone = {
                let R::RDeclaration(decl) = &rules[decl_index].data else { unreachable!() };
                Rule {
                    loc,
                    data: R::RDeclaration(self.alloc.new_box(RDeclaration {
                        key_text: decl.key_text,
                        key_range: decl.key_range,
                        value: clone_tokens_without_import_records(self.alloc, &decl.value),
                        important: decl.important,
                        key: decl.key,
                    })),
                }
            };
            rules[last] = prefixed;
            rules.push(self.alloc, orig_clone);
            decl_index
        }
    }

    fn lower_inset(&self, loc: Loc, decl: &RDeclaration<'a>) -> Option<[Rule<'a>; 4]> {
        let mut tokens = expand_token_quad(self.alloc, &decl.value, b"")?;
        let mask = if self.options.minify_whitespace { WhitespaceFlags(0) } else { !WHITESPACE_AFTER };
        for tok in &mut tokens {
            tok.whitespace &= mask;
        }
        let [t0, t1, t2, t3] = tokens;
        let single = |t: Token<'a>| {
            let mut v = self.alloc.vec_with_capacity(1);
            v.push(self.alloc, t);
            v
        };
        Some([
            Rule {
                loc,
                data: R::RDeclaration(self.alloc.new_box(RDeclaration {
                    key_text: b"top",
                    key_range: decl.key_range,
                    key: DTop,
                    value: single(t0),
                    important: decl.important,
                })),
            },
            Rule {
                loc,
                data: R::RDeclaration(self.alloc.new_box(RDeclaration {
                    key_text: b"right",
                    key_range: decl.key_range,
                    key: DRight,
                    value: single(t1),
                    important: decl.important,
                })),
            },
            Rule {
                loc,
                data: R::RDeclaration(self.alloc.new_box(RDeclaration {
                    key_text: b"bottom",
                    key_range: decl.key_range,
                    key: DBottom,
                    value: single(t2),
                    important: decl.important,
                })),
            },
            Rule {
                loc,
                data: R::RDeclaration(self.alloc.new_box(RDeclaration {
                    key_text: b"left",
                    key_range: decl.key_range,
                    key: DLeft,
                    value: single(t3),
                    important: decl.important,
                })),
            },
        ])
    }
}
