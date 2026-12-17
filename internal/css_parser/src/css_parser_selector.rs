//! Port of esbuild's "internal/css_parser/css_parser_selector.go".

use std::ops::Range as StdRange;

use arena::{Alloc, Vec};
use css_ast::{
    Combinator, ComplexSelector, CompoundSelector, NameToken, NamespacedName, NthIndex, PseudoClassGlobal,
    PseudoClassHas, PseudoClassIs, PseudoClassKind, PseudoClassLocal, PseudoClassNot, PseudoClassNthChild,
    PseudoClassNthLastChild, PseudoClassNthLastOfType, PseudoClassNthOfType, PseudoClassWhere, SSAttribute, SSClass,
    SSHash, SSPseudoClass, SSPseudoClassWithSelectorList, SubclassSelector, SS,
};
use css_lexer::{
    TCloseBrace, TCloseBracket, TCloseParen, TColon, TComma, TDelimAmpersand, TDelimAsterisk, TDelimBar, TDelimCaret,
    TDelimDollar, TDelimDot, TDelimEquals, TDelimExclamation, TDelimGreaterThan, TDelimMinus, TDelimPlus, TDelimTilde,
    TDimension, TEndOfFile, TFunction, THash, TIdent, TNumber, TOpenBrace, TOpenBracket, TOpenParen, TSemicolon,
    TString, TWhitespace, IS_ID,
};
use go_std::{strconv, strings::equal_fold, utf8::to_string_like_go};
use logger::{Loc, Msg, MsgData, Range, Warning, MSG_ID_CSS_CSS_SYNTAX_ERROR};

use crate::css_decls_composes::ComposesContext;
use crate::css_parser::{Parser, SymbolMode};

#[derive(Clone, Copy, Default)]
pub(crate) struct ParseSelectorOpts<'c> {
    pub(crate) composes_context: Option<&'c ComposesContext>,
    pub(crate) pseudo_class_kind: PseudoClassKind,
    pub(crate) is_declaration_context: bool,
    pub(crate) stop_on_close_paren: bool,
    pub(crate) only_one_complex_selector: bool,
    pub(crate) is_forgiving_selector_list: bool,
    pub(crate) no_leading_combinator: bool,
}

#[derive(Clone, Copy, Default)]
struct ParseComplexSelectorOpts<'c> {
    selector_opts: ParseSelectorOpts<'c>,
    is_first: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LeadingAmpersand {
    CannotRemove,
    CanAlwaysRemove,
    CanRemoveIfNotFirst,
}

impl<'a> Parser<'a, '_> {
    pub(crate) fn parse_selector_list(&mut self, opts: ParseSelectorOpts<'_>) -> Option<Vec<'a, ComplexSelector<'a>>> {
        let mut list = self.alloc.new_vec();

        // Potentially parse an empty list for ":is()" and ":where()"
        if opts.is_forgiving_selector_list && opts.stop_on_close_paren && self.peek(TCloseParen) {
            return Some(list);
        }

        // Parse the first selector
        let sel = self.parse_complex_selector(ParseComplexSelectorOpts { selector_opts: opts, is_first: true })?;
        list = self.flatten_local_and_global_selectors(list, sel);

        // Parse the remaining selectors
        if opts.only_one_complex_selector {
            let t = self.current();
            if t.kind == TComma {
                self.prev_error = t.range.loc;
                let kind = format!(":{}(...)", opts.pseudo_class_kind.string());
                let quoted_kind = strconv::quote_str(&kind);
                self.log.add_id_with_notes(
                    MSG_ID_CSS_CSS_SYNTAX_ERROR,
                    Warning,
                    Some(&mut self.tracker),
                    t.range,
                    format!("Unexpected \",\" inside {quoted_kind}"),
                    vec![MsgData {
                        text: format!(
                            "Different CSS tools behave differently in this case, so esbuild doesn't allow it. \
                             Either remove this comma or split this selector up into multiple comma-separated \
                             {quoted_kind} selectors instead."
                        ),
                        ..Default::default()
                    }],
                );
                return None;
            }
        } else {
            'skip: loop {
                self.eat(TWhitespace);
                if !self.eat(TComma) {
                    break;
                }
                self.eat(TWhitespace);
                let sel =
                    self.parse_complex_selector(ParseComplexSelectorOpts { selector_opts: opts, is_first: false })?;

                // Omit duplicate selectors
                if self.options.minify_syntax {
                    for existing in &list {
                        if sel.equal(existing, None) {
                            continue 'skip;
                        }
                    }
                }

                list = self.flatten_local_and_global_selectors(list, sel);
            }
        }

        // Remove the leading ampersand when minifying and it can be implied:
        //
        //   "a { & b {} }" => "a { b {} }"
        //
        // It can't be implied if it's not at the beginning, if there are multiple of
        // them, or if the selector list is inside of a pseudo-class selector:
        //
        //   "a { b & {} }"
        //   "a { & b & {} }"
        //   "a { :has(& b) {} }"
        //
        if self.options.minify_syntax && !opts.stop_on_close_paren {
            for sel in &mut list[1..] {
                if analyze_leading_ampersand(sel, opts.is_declaration_context) != LeadingAmpersand::CannotRemove {
                    sel.selectors.remove(0);
                }
            }

            match analyze_leading_ampersand(&list[0], opts.is_declaration_context) {
                LeadingAmpersand::CanAlwaysRemove => {
                    list[0].selectors.remove(0);
                }

                LeadingAmpersand::CanRemoveIfNotFirst => {
                    for i in 1..list.len() {
                        let sel = &list[i].selectors[0];
                        if sel.nesting_selector_locs.is_empty()
                            && (sel.combinator.byte != 0 || sel.type_selector.is_none())
                        {
                            list[0].selectors.remove(0);
                            list.swap(0, i);
                            break;
                        }
                    }
                }

                LeadingAmpersand::CannotRemove => {}
            }
        }

        Some(list)
    }

    // This handles the ":local()" and ":global()" annotations from CSS modules
    fn flatten_local_and_global_selectors(
        &mut self,
        mut list: Vec<'a, ComplexSelector<'a>>,
        mut sel: ComplexSelector<'a>,
    ) -> Vec<'a, ComplexSelector<'a>> {
        // Only do the work to flatten the whole list if there's a ":local" or a ":global"
        if self.options.symbol_mode != SymbolMode::Disabled && contains_local_or_global_selector(&sel) {
            let first_loc = sel.selectors[0].range().loc;
            let mut selectors = self.alloc.new_vec();

            for mut s in sel.selectors {
                let old_subclass_selectors = std::mem::take(&mut s.subclass_selectors);
                s.subclass_selectors = self.alloc.vec_with_capacity(old_subclass_selectors.len());

                for ss in old_subclass_selectors {
                    match ss.data {
                        SS::SSPseudoClass(ref pseudo) if pseudo.name == b"global" || pseudo.name == b"local" => {
                            // Remove bare ":global" and ":local" pseudo-classes
                            continue;
                        }

                        SS::SSPseudoClassWithSelectorList(pseudo)
                            if pseudo.kind == PseudoClassGlobal || pseudo.kind == PseudoClassLocal =>
                        {
                            let mut inner_iter =
                                pseudo.into_inner().selectors.into_iter().next().unwrap().selectors.into_iter();

                            // Replace this pseudo-class with all inner compound selectors.
                            // The first inner compound selector is merged with the compound
                            // selector before it and the last inner compound selector is
                            // merged with the compound selector after it:
                            //
                            // "div:local(.a .b):hover" => "div.a b:hover"
                            //
                            // This behavior is really strange since this is not how anything
                            // involving pseudo-classes in real CSS works at all. However, all
                            // other implementations (Lightning CSS, PostCSS, and Webpack) are
                            // consistent with this strange behavior, so we do it too.
                            let mut remaining = self.alloc.new_vec();
                            if let Some(first_inner) = inner_iter.next() {
                                if first_inner.combinator.byte == 0 {
                                    merge_compound_selectors(self.alloc, &mut s, first_inner);
                                } else {
                                    // "div:local(+ .foo):hover" => "div + .foo:hover"
                                    remaining.push(self.alloc, first_inner);
                                }
                            }
                            remaining.extend(self.alloc, inner_iter);
                            if !remaining.is_empty() {
                                if !s.is_invalid_because_empty() {
                                    // Don't add this selector if it consisted only of a bare ":global" or ":local"
                                    selectors.push(self.alloc, s);
                                }
                                let last = remaining.pop().unwrap();
                                selectors.extend(self.alloc, remaining);
                                s = last;
                            }
                            continue;
                        }

                        _ => {}
                    }

                    s.subclass_selectors.push(self.alloc, ss);
                }

                if !s.is_invalid_because_empty() {
                    // Don't add this selector if it consisted only of a bare ":global" or ":local"
                    selectors.push(self.alloc, s);
                }
            }

            if selectors.is_empty() {
                // Treat a bare ":global" or ":local" as a bare "&" nesting selector
                let mut nesting_selector_locs = self.alloc.vec_with_capacity(1);
                nesting_selector_locs.push(self.alloc, first_loc);
                selectors.push(
                    self.alloc,
                    CompoundSelector {
                        nesting_selector_locs,
                        was_empty_from_local_or_global: true,
                        ..Default::default()
                    },
                );

                // Make sure we report that nesting is present so that it can be lowered
                self.nesting_is_present = true;
            }

            sel.selectors = selectors;
        }

        list.push(self.alloc, sel);
        list
    }

    fn parse_complex_selector(&mut self, opts: ParseComplexSelectorOpts<'_>) -> Option<ComplexSelector<'a>> {
        let mut result = ComplexSelector::default();

        // This is an extension: https://drafts.csswg.org/css-nesting-1/
        let mut combinator = Combinator::default();
        if !opts.selector_opts.no_leading_combinator {
            combinator = self.parse_combinator();
            if combinator.byte != 0 {
                self.nesting_is_present = true;
                self.eat(TWhitespace);
            }
        }

        // Parent
        let mut sel = self.parse_compound_selector(ParseComplexSelectorOpts {
            selector_opts: opts.selector_opts,
            is_first: opts.is_first,
        })?;
        sel.combinator = combinator;
        result.selectors.push(self.alloc, sel);

        let stop = if opts.selector_opts.stop_on_close_paren { TCloseParen } else { TOpenBrace };
        loop {
            self.eat(TWhitespace);
            if self.peek(TEndOfFile) || self.peek(TComma) || self.peek(stop) {
                break;
            }

            // Optional combinator
            let combinator = self.parse_combinator();
            if combinator.byte != 0 {
                self.eat(TWhitespace);
            }

            // Child
            let mut sel = self.parse_compound_selector(ParseComplexSelectorOpts {
                selector_opts: opts.selector_opts,
                is_first: false,
            })?;
            sel.combinator = combinator;
            result.selectors.push(self.alloc, sel);
        }

        Some(result)
    }

    fn name_token(&self) -> NameToken<'a> {
        let t = self.current();
        NameToken { kind: t.kind, range: t.range, text: self.decoded_bytes() }
    }

    fn parse_compound_selector(&mut self, opts: ParseComplexSelectorOpts<'_>) -> Option<CompoundSelector<'a>> {
        let mut sel = CompoundSelector::default();
        let start_loc = self.current().range.loc;

        // This is an extension: https://drafts.csswg.org/css-nesting-1/
        let has_leading_nesting_selector = self.peek(TDelimAmpersand);
        if has_leading_nesting_selector {
            self.nesting_is_present = true;
            sel.nesting_selector_locs.push(self.alloc, start_loc);
            self.advance();
        }

        // Parse the type selector
        let type_selector_loc = self.current().range.loc;
        match self.current().kind {
            TDelimBar | TIdent | TDelimAsterisk => {
                let mut ns_name = NamespacedName::default();
                if !self.peek(TDelimBar) {
                    ns_name.name = self.name_token();
                    self.advance();
                } else {
                    // Hack: Create an empty "identifier" to represent this
                    ns_name.name.kind = TIdent;
                }
                if self.eat(TDelimBar) {
                    if !self.peek(TIdent) && !self.peek(TDelimAsterisk) {
                        self.expect(TIdent);
                        return None;
                    }
                    let prefix = ns_name.name;
                    ns_name.namespace_prefix = Some(self.alloc.new_box(prefix));
                    ns_name.name = self.name_token();
                    self.advance();
                }
                sel.type_selector = Some(self.alloc.new_box(ns_name));
            }
            _ => {}
        }

        // Parse the subclass selectors
        'subclass_selectors: loop {
            let subclass_token = self.current();

            match subclass_token.kind {
                THash => {
                    if !subclass_token.flags.has(IS_ID) {
                        break 'subclass_selectors;
                    }
                    let name_loc = Loc { start: subclass_token.range.loc.start + 1 };
                    let name = self.decoded_bytes();
                    let sym = self.symbol_for_name(name_loc, name);
                    sel.subclass_selectors.push(
                        self.alloc,
                        SubclassSelector {
                            range: subclass_token.range,
                            data: SS::SSHash(self.alloc.new_box(SSHash { name: sym })),
                        },
                    );
                    self.advance();
                }

                TDelimDot => {
                    self.advance();
                    let name_range = self.current().range;
                    let name = self.decoded_bytes();
                    let sym = self.symbol_for_name(name_range.loc, name);
                    sel.subclass_selectors.push(
                        self.alloc,
                        SubclassSelector {
                            range: Range {
                                loc: subclass_token.range.loc,
                                len: name_range.end() - subclass_token.range.loc.start,
                            },
                            data: SS::SSClass(self.alloc.new_box(SSClass { name: sym })),
                        },
                    );
                    if !self.expect(TIdent) {
                        return None;
                    }
                }

                TOpenBracket => {
                    let (attr, r) = self.parse_attribute_selector();
                    if r.len == 0 {
                        return None;
                    }
                    sel.subclass_selectors.push(
                        self.alloc,
                        SubclassSelector { range: r, data: SS::SSAttribute(self.alloc.new_box(attr)) },
                    );
                }

                TColon => {
                    if self.next().kind == TColon {
                        // Special-case the start of the pseudo-element selector section
                        while self.peek(TColon) {
                            let first_colon_loc = self.current().range.loc;
                            let is_element = self.next().kind == TColon;
                            if is_element {
                                self.advance();
                            }
                            let (mut pseudo, r) = self.parse_pseudo_class_selector(first_colon_loc, is_element);

                            // https://www.w3.org/TR/selectors-4/#single-colon-pseudos
                            // The four Level 2 pseudo-elements (::before, ::after, ::first-line,
                            // and ::first-letter) may, for legacy reasons, be represented using
                            // the <pseudo-class-selector> grammar, with only a single ":"
                            // character at their start.
                            if self.options.minify_syntax && is_element {
                                if let SS::SSPseudoClass(ref mut pseudo) = pseudo {
                                    if pseudo.args.as_ref().is_none_or(|a| a.is_empty())
                                        && matches!(pseudo.name, b"before" | b"after" | b"first-line" | b"first-letter")
                                    {
                                        pseudo.is_element = false;
                                    }
                                }
                            }

                            sel.subclass_selectors.push(self.alloc, SubclassSelector { range: r, data: pseudo });
                        }
                        break 'subclass_selectors;
                    }

                    let (pseudo, r) = self.parse_pseudo_class_selector(subclass_token.range.loc, false);
                    sel.subclass_selectors.push(self.alloc, SubclassSelector { range: r, data: pseudo });
                }

                TDelimAmpersand => {
                    // This is an extension: https://drafts.csswg.org/css-nesting-1/
                    self.nesting_is_present = true;
                    sel.nesting_selector_locs.push(self.alloc, subclass_token.range.loc);
                    self.advance();
                }

                _ => break 'subclass_selectors,
            }
        }

        // The compound selector must be non-empty
        if sel.is_invalid_because_empty() {
            self.unexpected();
            return None;
        }

        // Note: "&div {}" was originally valid, but is now an invalid selector:
        // https://github.com/w3c/csswg-drafts/issues/8662#issuecomment-1514977935.
        // This is because SASS already uses that syntax to mean something very
        // different, so that syntax has been removed to avoid mistakes.
        if has_leading_nesting_selector {
            if let Some(type_selector) = &sel.type_selector {
                let mut r = Range {
                    loc: type_selector_loc,
                    len: self.at(self.index - 1).range.end() - type_selector_loc.start,
                };
                let text = if let Some(prefix) = &type_selector.namespace_prefix {
                    [prefix.text, b"|", type_selector.name.text].concat()
                } else {
                    type_selector.name.text.to_vec()
                };
                // Note: logger suggestions are UTF-8 strings. The diagnostic itself quotes the original bytes.
                let mut suggestion = to_string_like_go(self.source.text_for_range(r)).into_owned();
                let how_to_fix = if opts.is_first {
                    suggestion = format!(":is({suggestion})");
                    "You can wrap this selector in \":is(...)\" as a workaround. "
                } else {
                    r = Range { loc: start_loc, len: r.end() - start_loc.start };
                    suggestion.push('&');
                    "You can move the \"&\" to the end of this selector as a workaround. "
                };
                let mut data = self.tracker.msg_data(
                    r,
                    format!("Cannot use type selector {} directly after nesting selector \"&\"", strconv::quote(&text)),
                );
                if let Some(loc) = &mut data.location {
                    loc.suggestion = suggestion;
                }
                let msg = Msg {
                    kind: Warning,
                    data,
                    notes: vec![MsgData {
                        text: format!(
                            "CSS nesting syntax does not allow the \"&\" selector to come before a type selector. \
                             {how_to_fix}\
                             This restriction exists to avoid problems with SASS nesting, where the same syntax means something very different \
                             that has no equivalent in real CSS (appending a suffix to the parent selector)."
                        ),
                        ..Default::default()
                    }],
                    ..Default::default()
                };
                self.log.add_msg_id(MSG_ID_CSS_CSS_SYNTAX_ERROR, msg);
                return None;
            }
        }

        // The type selector must always come first
        match self.current().kind {
            TDelimBar | TIdent | TDelimAsterisk => {
                self.unexpected();
                return None;
            }
            _ => {}
        }

        Some(sel)
    }

    fn parse_attribute_selector(&mut self) -> (SSAttribute<'a>, Range) {
        let mut attr = SSAttribute::default();
        let matching_loc = self.current().range.loc;
        self.advance();

        // Parse the namespaced name
        match self.current().kind {
            TDelimBar | TDelimAsterisk => {
                // "[|x]"
                // "[*|x]"
                if self.peek(TDelimAsterisk) {
                    let prefix = self.name_token();
                    self.advance();
                    attr.namespaced_name.namespace_prefix = Some(self.alloc.new_box(prefix));
                } else {
                    // "[|attr]" is equivalent to "[attr]". From the specification:
                    // "In keeping with the Namespaces in the XML recommendation, default
                    // namespaces do not apply to attributes, therefore attribute selectors
                    // without a namespace component apply only to attributes that have no
                    // namespace (equivalent to |attr)."
                }
                if !self.expect(TDelimBar) {
                    return (attr, Range::default());
                }
                attr.namespaced_name.name = self.name_token();
                if !self.expect(TIdent) {
                    return (attr, Range::default());
                }
            }

            _ => {
                // "[x]"
                // "[x|y]"
                attr.namespaced_name.name = self.name_token();
                if !self.expect(TIdent) {
                    return (attr, Range::default());
                }
                if self.next().kind != TDelimEquals && self.eat(TDelimBar) {
                    let prefix = attr.namespaced_name.name;
                    attr.namespaced_name.namespace_prefix = Some(self.alloc.new_box(prefix));
                    attr.namespaced_name.name = self.name_token();
                    if !self.expect(TIdent) {
                        return (attr, Range::default());
                    }
                }
            }
        }

        // Parse the optional matcher operator
        self.eat(TWhitespace);
        if self.eat(TDelimEquals) {
            attr.matcher_op = "=";
        } else {
            match self.current().kind {
                TDelimTilde => attr.matcher_op = "~=",
                TDelimBar => attr.matcher_op = "|=",
                TDelimCaret => attr.matcher_op = "^=",
                TDelimDollar => attr.matcher_op = "$=",
                TDelimAsterisk => attr.matcher_op = "*=",
                _ => {}
            }
            if !attr.matcher_op.is_empty() {
                self.advance();
                if !self.expect(TDelimEquals) {
                    return (attr, Range::default());
                }
            }
        }

        // Parse the optional matcher value
        if !attr.matcher_op.is_empty() {
            self.eat(TWhitespace);
            if !self.peek(TString) && !self.peek(TIdent) {
                self.unexpected();
            }
            attr.matcher_value = self.decoded_bytes();
            self.advance();
            self.eat(TWhitespace);
            if self.peek(TIdent) {
                let modifier = self.decoded_bytes();
                if modifier.len() == 1 {
                    let c = modifier[0];
                    if matches!(c, b'i' | b'I' | b's' | b'S') {
                        attr.matcher_modifier = c;
                        self.advance();
                    }
                }
            }
        }

        let mut close_range = self.current().range;
        if !self.expect_with_matching_loc(TCloseBracket, matching_loc) {
            close_range.len = 0;
        }
        let r = Range { loc: matching_loc, len: close_range.end() - matching_loc.start };
        (attr, r)
    }

    fn parse_pseudo_class_selector(&mut self, loc: Loc, is_element: bool) -> (SS<'a>, Range) {
        self.advance();

        if self.peek(TFunction) {
            let text = self.decoded_bytes();
            let matching_loc = Loc { start: self.current().range.end() - 1 };
            self.advance();

            // Potentially parse a pseudo-class with a selector list
            if !is_element {
                let mut local = self.make_local_symbols;
                let kind = match text {
                    b"global" => {
                        if self.options.symbol_mode != SymbolMode::Disabled {
                            local = false;
                        }
                        Some(PseudoClassGlobal)
                    }
                    b"has" => Some(PseudoClassHas),
                    b"is" => Some(PseudoClassIs),
                    b"local" => {
                        if self.options.symbol_mode != SymbolMode::Disabled {
                            local = true;
                        }
                        Some(PseudoClassLocal)
                    }
                    b"not" => Some(PseudoClassNot),
                    b"nth-child" => Some(PseudoClassNthChild),
                    b"nth-last-child" => Some(PseudoClassNthLastChild),
                    b"nth-of-type" => Some(PseudoClassNthOfType),
                    b"nth-last-of-type" => Some(PseudoClassNthLastOfType),
                    b"where" => Some(PseudoClassWhere),
                    _ => None,
                };
                if let Some(kind) = kind {
                    let old = self.index;
                    if kind.has_nth_index() {
                        self.eat(TWhitespace);

                        // Parse the "An+B" syntax
                        if let Some(mut index) = self.parse_nth_index() {
                            let mut selectors = self.alloc.new_vec();
                            let mut ok = true;

                            // Parse the optional "of" clause
                            if (kind == PseudoClassNthChild || kind == PseudoClassNthLastChild)
                                && self.peek(TIdent)
                                && equal_fold(&to_string_like_go(self.decoded_bytes()), "of")
                            {
                                self.advance();
                                self.eat(TWhitespace);

                                // Contain the effects of ":local" and ":global"
                                let old_local = self.make_local_symbols;
                                if let Some(list) = self.parse_selector_list(ParseSelectorOpts {
                                    stop_on_close_paren: true,
                                    no_leading_combinator: true,
                                    ..Default::default()
                                }) {
                                    selectors = list;
                                } else {
                                    ok = false;
                                }
                                self.make_local_symbols = old_local;
                            }

                            // "2n+0" => "2n"
                            if self.options.minify_syntax {
                                index.minify();
                            }

                            // Match the closing ")"
                            if ok {
                                let mut close_range = self.current().range;
                                if !self.expect_with_matching_loc(TCloseParen, matching_loc) {
                                    close_range.len = 0;
                                }
                                return (
                                    SS::SSPseudoClassWithSelectorList(
                                        self.alloc.new_box(SSPseudoClassWithSelectorList { kind, selectors, index }),
                                    ),
                                    Range { loc, len: close_range.end() - loc.start },
                                );
                            }
                        }
                    } else {
                        self.eat(TWhitespace);

                        // ":local" forces local names and ":global" forces global names
                        let old_local = self.make_local_symbols;
                        self.make_local_symbols = local;
                        let selectors = self.parse_selector_list(ParseSelectorOpts {
                            pseudo_class_kind: kind,
                            stop_on_close_paren: true,
                            only_one_complex_selector: kind == PseudoClassGlobal || kind == PseudoClassLocal,
                            is_forgiving_selector_list: kind == PseudoClassIs || kind == PseudoClassWhere,
                            ..Default::default()
                        });
                        self.make_local_symbols = old_local;

                        // Match the closing ")"
                        if let Some(selectors) = selectors {
                            let mut close_range = self.current().range;
                            if !self.expect_with_matching_loc(TCloseParen, matching_loc) {
                                close_range.len = 0;
                            }
                            return (
                                SS::SSPseudoClassWithSelectorList(self.alloc.new_box(SSPseudoClassWithSelectorList {
                                    kind,
                                    selectors,
                                    ..Default::default()
                                })),
                                Range { loc, len: close_range.end() - loc.start },
                            );
                        }
                    }
                    self.index = old;
                }
            }

            let any_range = self.parse_any_value();
            let args = self.convert_tokens(any_range);
            let mut close_range = self.current().range;
            if !self.expect_with_matching_loc(TCloseParen, matching_loc) {
                close_range.len = 0;
            }
            return (
                SS::SSPseudoClass(self.alloc.new_box(SSPseudoClass { is_element, name: text, args: Some(args) })),
                Range { loc, len: close_range.end() - loc.start },
            );
        }

        let mut name_range = self.current().range;
        let name = self.decoded_bytes();
        let mut sel = SSPseudoClass { is_element, ..Default::default() };
        if self.expect(TIdent) {
            sel.name = name;

            // ":local .local_name :global .global_name {}"
            // ":local { .local_name { :global { .global_name {} } }"
            if self.options.symbol_mode != SymbolMode::Disabled {
                match name {
                    b"local" => self.make_local_symbols = true,
                    b"global" => self.make_local_symbols = false,
                    _ => {}
                }
            }
        } else {
            name_range.len = 0;
        }
        (SS::SSPseudoClass(self.alloc.new_box(sel)), Range { loc, len: name_range.end() - loc.start })
    }

    fn parse_any_value(&mut self) -> StdRange<usize> {
        // Reference: https://drafts.csswg.org/css-syntax-3/#typedef-declaration-value

        self.stack.clear(); // Reuse allocated memory
        let start = self.index;

        loop {
            match self.current().kind {
                TCloseParen | TCloseBracket | TCloseBrace => {
                    let Some(&expected) = self.stack.last() else { break };
                    if !self.peek(expected) {
                        break;
                    }
                    self.stack.pop();
                }

                TSemicolon | TDelimExclamation => {
                    if self.stack.is_empty() {
                        break;
                    }
                }

                TOpenParen | TFunction => self.stack.push(TCloseParen),

                TOpenBracket => self.stack.push(TCloseBracket),

                TOpenBrace => self.stack.push(TCloseBrace),

                TEndOfFile => break,

                _ => {}
            }

            self.advance();
        }

        let range = start..self.index;
        if range.is_empty() {
            self.unexpected();
        }
        range
    }

    fn parse_combinator(&mut self) -> Combinator {
        let t = self.current();

        match t.kind {
            TDelimGreaterThan => {
                self.advance();
                Combinator { loc: t.range.loc, byte: b'>' }
            }

            TDelimPlus => {
                self.advance();
                Combinator { loc: t.range.loc, byte: b'+' }
            }

            TDelimTilde => {
                self.advance();
                Combinator { loc: t.range.loc, byte: b'~' }
            }

            _ => Combinator::default(),
        }
    }

    fn parse_nth_index(&mut self) -> Option<NthIndex<'a>> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Sign {
            None,
            Negative,
            Positive,
        }

        // Reference: https://drafts.csswg.org/css-syntax-3/#anb-microsyntax
        let mut t0 = self.current();
        let mut text0 = self.decoded_bytes();

        // Handle "even" and "odd"
        if t0.kind == TIdent && (text0 == b"even" || text0 == b"odd") {
            self.advance();
            self.eat(TWhitespace);
            return Some(NthIndex { a: b"", b: text0 });
        }

        // Handle a single number
        if t0.kind == TNumber {
            let mut b_neg = false;
            if let Some(rest) = text0.strip_prefix(b"-") {
                b_neg = true;
                text0 = rest;
            } else if let Some(rest) = text0.strip_prefix(b"+") {
                text0 = rest;
            }
            if let Some(mut b) = parse_integer(text0) {
                if b_neg {
                    b = self.alloc.slice(&[b"-", b].concat());
                }
                self.advance();
                self.eat(TWhitespace);
                return Some(NthIndex { a: b"", b });
            }
            self.unexpected();
            return None;
        }

        let mut a_sign = Sign::None;
        if self.eat(TDelimPlus) {
            a_sign = Sign::Positive;
            t0 = self.current();
            text0 = self.decoded_bytes();
        }

        // Everything from here must be able to contain an "n"
        if t0.kind != TIdent && t0.kind != TDimension {
            self.unexpected();
            return None;
        }

        // Check for a leading sign
        if a_sign == Sign::None {
            if let Some(rest) = text0.strip_prefix(b"-") {
                a_sign = Sign::Negative;
                text0 = rest;
            } else if let Some(rest) = text0.strip_prefix(b"+") {
                text0 = rest;
            }
        }

        // The string must contain an "n"
        let Some(n) = text0.iter().position(|&c| c == b'n') else {
            self.unexpected();
            return None;
        };

        // Parse the number before the "n"
        let a: &[u8] = if n == 0 {
            if a_sign == Sign::Negative {
                b"-1"
            } else {
                b"1"
            }
        } else if let Some(mut a_int) = parse_integer(&text0[..n]) {
            if a_sign == Sign::Negative {
                a_int = self.alloc.slice(&[b"-", a_int].concat());
            }
            a_int
        } else {
            self.unexpected();
            return None;
        };
        text0 = &text0[n + 1..];

        // Parse the stuff after the "n"
        let mut b_sign = Sign::None;
        if let Some(rest) = text0.strip_prefix(b"-") {
            text0 = rest;
            if let Some(b) = parse_integer(text0) {
                self.advance();
                self.eat(TWhitespace);
                return Some(NthIndex { a, b: self.alloc.slice(&[b"-", b].concat()) });
            }
            b_sign = Sign::Negative;
        }
        if !text0.is_empty() {
            self.unexpected();
            return None;
        }
        self.advance();
        self.eat(TWhitespace);

        // Parse an optional sign delimiter
        if b_sign == Sign::None {
            if self.eat(TDelimMinus) {
                b_sign = Sign::Negative;
                self.eat(TWhitespace);
            } else if self.eat(TDelimPlus) {
                b_sign = Sign::Positive;
                self.eat(TWhitespace);
            }
        }

        // Parse an optional trailing number
        let t1 = self.current();
        let mut text1 = self.decoded_bytes();
        if t1.kind == TNumber {
            if b_sign == Sign::None {
                if let Some(rest) = text1.strip_prefix(b"-") {
                    b_sign = Sign::Negative;
                    text1 = rest;
                } else if let Some(rest) = text1.strip_prefix(b"+") {
                    text1 = rest;
                }
            }
            if let Some(mut b) = parse_integer(text1) {
                if b_sign == Sign::Negative {
                    b = self.alloc.slice(&[b"-", b].concat());
                }
                self.advance();
                self.eat(TWhitespace);
                return Some(NthIndex { a, b });
            }
        }

        // If there is a trailing sign, then there must also be a trailing number
        if b_sign != Sign::None {
            self.expect(TNumber);
            return None;
        }

        Some(NthIndex { a, b: b"" })
    }
}

fn merge_compound_selectors<'a>(alloc: Alloc<'a>, target: &mut CompoundSelector<'a>, mut source: CompoundSelector<'a>) {
    // ".foo:local(&)" => "&.foo"
    if !source.nesting_selector_locs.is_empty() && target.nesting_selector_locs.is_empty() {
        target.nesting_selector_locs = source.nesting_selector_locs;
    }

    if let Some(source_type_selector) = source.type_selector {
        if target.type_selector.is_none() {
            // ".foo:local(div)" => "div.foo"
            target.type_selector = Some(source_type_selector);
        } else {
            // "div:local(span)" => "div:is(span)"
            //
            // Note: All other implementations of this (Lightning CSS, PostCSS, and
            // Webpack) do something really weird here. They do this instead:
            //
            // "div:local(span)" => "divspan"
            //
            // But that just seems so obviously wrong that I'm not going to do that.
            let range = source_type_selector.range();
            let mut inner_compounds = alloc.vec_with_capacity(1);
            inner_compounds
                .push(alloc, CompoundSelector { type_selector: Some(source_type_selector), ..Default::default() });
            let mut inner_complex = alloc.vec_with_capacity(1);
            inner_complex.push(alloc, ComplexSelector { selectors: inner_compounds });
            target.subclass_selectors.push(
                alloc,
                SubclassSelector {
                    range,
                    data: SS::SSPseudoClassWithSelectorList(alloc.new_box(SSPseudoClassWithSelectorList {
                        kind: PseudoClassIs,
                        selectors: inner_complex,
                        ..Default::default()
                    })),
                },
            );
        }
    }

    // ".foo:local(.bar)" => ".foo.bar"
    target.subclass_selectors.append(alloc, &mut source.subclass_selectors);
}

fn contains_local_or_global_selector(sel: &ComplexSelector<'_>) -> bool {
    for s in &sel.selectors {
        for ss in &s.subclass_selectors {
            match &ss.data {
                SS::SSPseudoClass(pseudo) => {
                    if pseudo.name == b"global" || pseudo.name == b"local" {
                        return true;
                    }
                }

                SS::SSPseudoClassWithSelectorList(pseudo) => {
                    if pseudo.kind == PseudoClassGlobal || pseudo.kind == PseudoClassLocal {
                        return true;
                    }
                }

                _ => {}
            }
        }
    }
    false
}

fn compound_selectors_contain_nesting_combinator(selectors: &[CompoundSelector<'_>]) -> bool {
    for inner in selectors {
        if !inner.nesting_selector_locs.is_empty() {
            return true;
        }
        for ss in &inner.subclass_selectors {
            if let SS::SSPseudoClassWithSelectorList(pseudo) = &ss.data {
                if pseudo.selectors.iter().any(ComplexSelector::contains_nesting_combinator) {
                    return true;
                }
            }
        }
    }
    false
}

fn analyze_leading_ampersand(sel: &ComplexSelector<'_>, is_declaration_context: bool) -> LeadingAmpersand {
    if sel.selectors.len() > 1 {
        let first = &sel.selectors[0];
        if first.is_single_ampersand() {
            let second = &sel.selectors[1];
            if second.combinator.byte == 0 && compound_selectors_contain_nesting_combinator(&sel.selectors[1..]) {
                // ".foo { & &.bar {} }" => ".foo { & &.bar {} }"
                // ".foo { & .bar:not(& .baz) {} }" => ".foo { & .bar:not(& .baz) {} }"

                // The specification says: "If a selector in the <relative-selector-list>
                // does not start with a combinator but does contain the nesting selector,
                // it is interpreted as a non-relative selector." So we don't want to
                // remove the leading "&" here as that would change the meaning to a
                // non-relative selector. See: https://www.w3.org/TR/css-nesting-1/
            } else if second.combinator.byte != 0 || second.type_selector.is_none() || !is_declaration_context {
                // "& + div {}" => "+ div {}"
                // "& div {}" => "div {}"
                // ".foo { & + div {} }" => ".foo { + div {} }"
                // ".foo { & + &.bar {} }" => ".foo { + &.bar {} }"
                // ".foo { & :hover {} }" => ".foo { :hover {} }"
                return LeadingAmpersand::CanAlwaysRemove;
            } else {
                // ".foo { & div {} }"
                // ".foo { .bar, & div {} }" => ".foo { .bar, div {} }"

                // The first iteration of CSS nesting didn't support an implicit "&" if
                // the selector started with an identifier. This was done to avoid
                // confusion with declarations in the parser, as the parser would
                // otherwise need unbounded lookahead to distinguish between the two.
                // Consider the following:
                //
                //   span {
                //     color:blue;
                //     div:hover span {}
                //   }
                //
                // The "color:blue" is a declaration while "div:hover" is actually a
                // relative selector in a nested style rule. The parser would need to
                // scan to the ";" or "{" to distinguish between the two cases.
                // Generally you want to avoid parsers with unbounded lookahead.
                //
                // However, this edge case is commonly encountered and it's confusing
                // that it doesn't work. So the CSS working group later added unbounded
                // lookahead to fix it: https://github.com/w3c/csswg-drafts/issues/7961.
                //
                // We deliberately don't take advantage of that newest syntax addition
                // here so that our output still works in browsers before that newest
                // syntax addition. We still keep a leading "&" before identifiers.
                return LeadingAmpersand::CanRemoveIfNotFirst;
            }
        }
    } else {
        // "& {}" => "& {}"
    }
    LeadingAmpersand::CannotRemove
}

fn parse_integer(bytes: &[u8]) -> Option<&[u8]> {
    let n = bytes.len();
    if n == 0 {
        return None;
    }

    // Trim leading zeros
    let mut start = 0;
    while start < n && bytes[start] == b'0' {
        start += 1;
    }

    // Make sure remaining characters are digits
    if start == n {
        return Some(b"0");
    }
    for &c in &bytes[start..] {
        if !c.is_ascii_digit() {
            return None;
        }
    }
    Some(&bytes[start..])
}
