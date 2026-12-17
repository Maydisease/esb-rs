//! Port of esbuild's "internal/css_parser/css_parser.go".
//!
//! This is mostly a normal CSS parser with one exception: the addition of
//! support for parsing https://drafts.csswg.org/css-nesting-1/.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range as StdRange;
use std::vec::Vec as StdVec;

use arena::{Alloc, Vec};
use ast::{
    CharFreq, ImportAt, ImportRecord, ImportRecordFlags, ImportURL, LocRef, Ref, Symbol, SymbolGlobalCSS,
    SymbolLocalCSS, SymbolMap, INVALID_REF, IS_UNUSED,
};
use compat::{CSSFeature, CSSPrefix, NESTING};
use config::{Loader, LoaderGlobalCSS, LoaderLocalCSS};
use css_ast::{
    known_declaration, maybe_correct_declaration_typo, media_queries_equal, rules_equal, ComplexSelector, Composes,
    CompoundSelector, CrossFileEqualityCheck, DUnknown, ImportConditions, KeyframeBlock, MediaQuery, PseudoClassIs,
    PseudoClassWhere, RAtCharset, RAtImport, RAtKeyframes, RAtLayer, RAtMedia, RAtScope, RBadDeclaration, RComment,
    RDeclaration, RKnownAt, RQualified, RSelector, RUnknownAt, Rule, Token, WhitespaceFlags, D, R, SS,
    WHITESPACE_AFTER, WHITESPACE_BEFORE,
};
use css_lexer::{
    Comment, TAtKeyword, TBadURL, TCloseBrace, TCloseBracket, TCloseParen, TColon, TComma, TDelimDot,
    TDelimExclamation, TDelimMinus, TDelimPlus, TDimension, TEndOfFile, TFunction, TIdent, TNumber, TOpenBrace,
    TOpenBracket, TOpenParen, TPercentage, TSemicolon, TString, TSymbol, TUnterminatedString, TWhitespace,
    DID_WARN_ABOUT_SINGLE_LINE_COMMENT, T, TCDC, TCDO, TURL,
};
use go_std::{
    strconv,
    strings::{equal_fold, to_lower},
};
use logger::{
    make_line_column_tracker, LineColumnTracker, Loc, Log, Msg, MsgData, Path, Range, Source, Warning,
    MSG_ID_CSS_CSS_SYNTAX_ERROR, MSG_ID_CSS_INVALID_AT_CHARSET, MSG_ID_CSS_INVALID_AT_IMPORT,
    MSG_ID_CSS_INVALID_AT_LAYER, MSG_ID_CSS_INVALID_CALC, MSG_ID_CSS_UNSUPPORTED_AT_CHARSET,
    MSG_ID_CSS_UNSUPPORTED_AT_NAMESPACE, MSG_ID_CSS_UNSUPPORTED_CSS_PROPERTY,
};

use crate::css_parser_selector::ParseSelectorOpts;
use crate::decls_seam::{is_invalid_animation_name, ComposesContext};

pub(crate) struct Parser<'a, 's> {
    pub(crate) alloc: Alloc<'a>,
    pub(crate) log: &'s Log,
    pub(crate) source: &'s Source,
    pub(crate) contents: &'a [u8],
    pub(crate) tokens: StdVec<css_lexer::Token>,
    pub(crate) all_comments: StdVec<Range>,
    pub(crate) legal_comments: StdVec<Comment>,
    pub(crate) stack: StdVec<T>,
    pub(crate) import_records: StdVec<ImportRecord>,
    pub(crate) symbols: StdVec<Symbol<'a>>,
    pub(crate) composes: HashMap<Ref, Composes<'a>>,
    pub(crate) local_symbols: StdVec<LocRef>,
    pub(crate) local_scope: HashMap<&'a str, LocRef>,
    pub(crate) global_scope: HashMap<&'a str, LocRef>,
    pub(crate) nesting_warnings: HashSet<Loc>,
    pub(crate) tracker: LineColumnTracker,
    pub(crate) enclosing_at_media: StdVec<Vec<'a, MediaQuery<'a>>>,
    pub(crate) layers_pre_import: StdVec<StdVec<&'a str>>,
    pub(crate) layers_post_import: StdVec<StdVec<&'a str>>,
    pub(crate) enclosing_layer: StdVec<&'a str>,
    pub(crate) anon_layer_count: usize,
    pub(crate) index: usize,
    pub(crate) legal_comment_index: usize,
    pub(crate) in_selector_subtree: usize,
    pub(crate) prev_error: Loc,
    pub(crate) options: Options,
    pub(crate) nesting_is_present: bool,
    pub(crate) make_local_symbols: bool,
    pub(crate) has_seen_at_import: bool,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Options {
    #[allow(dead_code)] // Used by css_decls.go (ported in a later task)
    pub(crate) css_prefix_data: HashMap<D, CSSPrefix>,
    pub(crate) original_target_env: String,
    pub(crate) unsupported_css_features: CSSFeature,
    pub(crate) minify_syntax: bool,
    pub(crate) minify_whitespace: bool,
    pub(crate) minify_identifiers: bool,
    pub(crate) symbol_mode: SymbolMode,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub(crate) enum SymbolMode {
    #[default]
    Disabled,
    Global,
    Local,
}

pub fn options_from_config(loader: Loader, options: &config::Options<'_>) -> Options {
    let symbol_mode = match loader {
        LoaderGlobalCSS => SymbolMode::Global,
        LoaderLocalCSS => SymbolMode::Local,
        _ => SymbolMode::Disabled,
    };

    Options {
        css_prefix_data: options.css_prefix_data.clone(),
        minify_syntax: options.minify_syntax,
        minify_whitespace: options.minify_whitespace,
        minify_identifiers: options.minify_identifiers,
        unsupported_css_features: options.unsupported_css_features,
        original_target_env: options.original_target_env.clone(),
        symbol_mode,
    }
}

impl Options {
    pub fn equal(&self, b: &Options) -> bool {
        self == b
    }
}

pub fn parse<'a>(alloc: Alloc<'a>, log: &Log, source: &Source, options: Options) -> css_ast::AST<'a> {
    let result =
        css_lexer::tokenize(log, source, css_lexer::Options { record_all_comments: options.minify_identifiers });
    let make_local_symbols = options.symbol_mode == SymbolMode::Local;
    // Copy the source bytes into the arena once so decoded tokens without escapes
    // can borrow directly from the arena with lifetime 'a.
    let contents = alloc.slice(&source.contents);
    let mut p = Parser {
        alloc,
        log,
        source,
        contents,
        tracker: make_line_column_tracker(Some(source)),
        options,
        tokens: result.tokens,
        all_comments: result.all_comments,
        legal_comments: result.legal_comments,
        stack: StdVec::new(),
        import_records: StdVec::new(),
        symbols: StdVec::new(),
        composes: HashMap::new(),
        local_symbols: StdVec::new(),
        local_scope: HashMap::new(),
        global_scope: HashMap::new(),
        nesting_warnings: HashSet::new(),
        enclosing_at_media: StdVec::new(),
        layers_pre_import: StdVec::new(),
        layers_post_import: StdVec::new(),
        enclosing_layer: StdVec::new(),
        anon_layer_count: 0,
        index: 0,
        legal_comment_index: 0,
        in_selector_subtree: 0,
        prev_error: Loc { start: -1 },
        nesting_is_present: false,
        make_local_symbols,
        has_seen_at_import: false,
    };
    let rules = p.parse_list_of_rules(RuleContext { is_top_level: true, parse_selectors: true });
    p.expect(TEndOfFile);
    let char_freq = p.compute_character_frequency();
    css_ast::AST {
        rules,
        char_freq,
        symbols: p.symbols,
        import_records: p.import_records,
        approximate_line_count: result.approximate_line_count,
        source_map_comment: result.source_map_comment,
        local_symbols: p.local_symbols,
        local_scope: p.local_scope,
        global_scope: p.global_scope,
        composes: p.composes,
        layers_pre_import: p.layers_pre_import,
        layers_post_import: p.layers_post_import,
    }
}

pub(crate) fn bytes_to_arena_str<'a>(alloc: Alloc<'a>, bytes: &'a [u8]) -> &'a str {
    // Note: Names and identifiers are valid UTF-8 in css_ast; invalid bytes
    // are replaced with U+FFFD (see AGENTS.md).
    match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => alloc.str(&String::from_utf8_lossy(bytes)),
    }
}

fn decoded_token_bytes<'a>(alloc: Alloc<'a>, token: css_lexer::Token, contents: &'a [u8]) -> &'a [u8] {
    match token.decoded_text(contents) {
        Cow::Borrowed(slice) => slice,
        Cow::Owned(vec) => alloc.slice(&vec),
    }
}

impl<'a> Parser<'a, '_> {
    // Compute a character frequency histogram for everything that's not a bound
    // symbol. This is used to modify how minified names are generated for slightly
    // better gzip compression. Even though it's a very small win, we still do it
    // because it's simple to do and very cheap to compute.
    fn compute_character_frequency(&self) -> Option<std::boxed::Box<CharFreq>> {
        if !self.options.minify_identifiers {
            return None;
        }

        // Add everything in the file to the histogram
        let mut char_freq = std::boxed::Box::new(CharFreq::default());
        char_freq.scan(&self.source.contents, 1);

        // Subtract out all comments
        for &comment_range in &self.all_comments {
            char_freq.scan(self.source.text_for_range(comment_range), -1);
        }

        // Subtract out all import paths
        for record in &self.import_records {
            if !record.source_index.is_valid() {
                char_freq.scan(&record.path.text, -1);
            }
        }

        // Subtract out all symbols that will be minified
        for symbol in &self.symbols {
            if symbol.kind == SymbolLocalCSS {
                char_freq.scan(symbol.original_name, -(symbol.use_count_estimate as i32));
            }
        }

        Some(char_freq)
    }

    pub(crate) fn advance(&mut self) {
        if self.index < self.tokens.len() {
            self.index += 1;
        }
    }

    pub(crate) fn at(&self, index: usize) -> css_lexer::Token {
        if index < self.tokens.len() {
            return self.tokens[index];
        }
        css_lexer::Token {
            kind: TEndOfFile,
            range: Range { loc: Loc { start: self.source.contents.len() as i32 }, len: 0 },
            ..Default::default()
        }
    }

    pub(crate) fn current(&self) -> css_lexer::Token {
        self.at(self.index)
    }

    pub(crate) fn next(&self) -> css_lexer::Token {
        self.at(self.index + 1)
    }

    pub(crate) fn raw(&self) -> &[u8] {
        let t = self.current();
        &self.source.contents[t.range.loc.start as usize..t.range.end() as usize]
    }

    pub(crate) fn decoded_bytes(&self) -> &'a [u8] {
        decoded_token_bytes(self.alloc, self.current(), self.contents)
    }

    pub(crate) fn decoded_str(&self) -> &'a str {
        bytes_to_arena_str(self.alloc, self.decoded_bytes())
    }

    pub(crate) fn peek(&self, kind: T) -> bool {
        kind == self.current().kind
    }

    pub(crate) fn eat(&mut self, kind: T) -> bool {
        if self.peek(kind) {
            self.advance();
            return true;
        }
        false
    }

    pub(crate) fn expect(&mut self, kind: T) -> bool {
        self.expect_with_matching_loc(kind, Loc { start: -1 })
    }

    pub(crate) fn expect_with_matching_loc(&mut self, kind: T, matching_loc: Loc) -> bool {
        if self.eat(kind) {
            return true;
        }
        let mut t = self.current();
        if t.flags.has(DID_WARN_ABOUT_SINGLE_LINE_COMMENT) {
            return false;
        }

        let mut suggestion = "";
        let mut notes = StdVec::new();

        let expected = kind.string();
        if let Some(inner) = expected.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
            suggestion = inner;
        }

        let text = if (kind == TSemicolon || kind == TColon)
            && self.index > 0
            && self.at(self.index - 1).kind == TWhitespace
        {
            // Have a nice error message for forgetting a trailing semicolon or colon
            t = self.at(self.index - 1);
            format!("Expected {expected}")
        } else if (kind == TCloseBrace || kind == TCloseBracket || kind == TCloseParen)
            && matching_loc.start != -1
            && (matching_loc.start as usize) < self.source.contents.len()
        {
            // Have a nice error message for forgetting a closing brace/bracket/parenthesis
            let start = matching_loc.start as usize;
            let c = strconv::quote(&self.source.contents[start..start + 1]);
            notes.push(
                self.tracker.msg_data(Range { loc: matching_loc, len: 1 }, format!("The unbalanced {c} is here:")),
            );
            format!("Expected {expected} to go with {c}")
        } else {
            match t.kind {
                TEndOfFile | TWhitespace => {
                    t.range.len = 0;
                    format!("Expected {expected} but found {}", t.kind.string())
                }
                TBadURL | TUnterminatedString => format!("Expected {expected} but found {}", t.kind.string()),
                _ => format!("Expected {expected} but found {}", strconv::quote(self.raw())),
            }
        };

        if t.range.loc.start > self.prev_error.start {
            let mut data = self.tracker.msg_data(t.range, text);
            if let Some(loc) = &mut data.location {
                loc.suggestion = suggestion.to_string();
            }
            self.log.add_msg_id(MSG_ID_CSS_CSS_SYNTAX_ERROR, Msg { kind: Warning, data, notes, ..Default::default() });
            self.prev_error = t.range.loc;
        }
        false
    }

    pub(crate) fn unexpected(&mut self) {
        let mut t = self.current();
        if t.range.loc.start > self.prev_error.start && !t.flags.has(DID_WARN_ABOUT_SINGLE_LINE_COMMENT) {
            let text = match t.kind {
                TEndOfFile | TWhitespace => {
                    t.range.len = 0;
                    format!("Unexpected {}", t.kind.string())
                }
                TBadURL | TUnterminatedString => format!("Unexpected {}", t.kind.string()),
                _ => format!("Unexpected {}", strconv::quote(self.raw())),
            };
            self.log.add_id(MSG_ID_CSS_CSS_SYNTAX_ERROR, Warning, Some(&mut self.tracker), t.range, text);
            self.prev_error = t.range.loc;
        }
    }

    pub(crate) fn symbol_for_name(&mut self, loc: Loc, name: &'a str) -> LocRef {
        let (kind, scope) = if self.make_local_symbols {
            (SymbolLocalCSS, &mut self.local_scope)
        } else {
            (SymbolGlobalCSS, &mut self.global_scope)
        };

        let entry = match scope.get(name) {
            Some(&entry) => entry,
            None => {
                let entry = LocRef {
                    loc,
                    r#ref: Ref { source_index: self.source.index, inner_index: self.symbols.len() as u32 },
                };
                let symbol = Symbol { kind, original_name: name.as_bytes(), ..Default::default() };
                symbol.set_link(INVALID_REF);
                self.symbols.push(symbol);
                scope.insert(name, entry);
                if kind == SymbolLocalCSS {
                    self.local_symbols.push(entry);
                }
                entry
            }
        };

        self.symbols[entry.r#ref.inner_index as usize].use_count_estimate += 1;
        entry
    }

    fn record_at_layer_rule(&mut self, layers: &[Vec<'a, &'a str>]) {
        if self.anon_layer_count > 0 {
            return;
        }

        for layer in layers {
            let mut full = StdVec::with_capacity(self.enclosing_layer.len() + layer.len());
            full.extend_from_slice(&self.enclosing_layer);
            full.extend(layer.iter().copied());
            self.layers_post_import.push(full);
        }
    }

    fn parse_list_of_rules(&mut self, context: RuleContext) -> Vec<'a, Rule<'a>> {
        let mut at_rule_context = AtRuleContext::default();
        if context.is_top_level {
            at_rule_context.charset_validity = AtRuleValidity::Valid;
            at_rule_context.import_validity = AtRuleValidity::Valid;
            at_rule_context.is_top_level = true;
        }
        let mut rules = self.alloc.new_vec();
        let mut did_find_at_import = false;

        loop {
            if context.is_top_level {
                self.nesting_is_present = false;
            }

            // If there are any legal comments immediately before the current token,
            // turn them all into comment rules and append them to the current rule list
            while self.legal_comment_index < self.legal_comments.len() {
                let comment = &self.legal_comments[self.legal_comment_index];
                if comment.token_index_after > self.index as u32 {
                    break;
                }
                if comment.token_index_after == self.index as u32 {
                    let text = self.alloc.slice(&comment.text);
                    rules.push(
                        self.alloc,
                        Rule { loc: comment.loc, data: R::RComment(self.alloc.new_box(RComment { text })) },
                    );
                }
                self.legal_comment_index += 1;
            }

            match self.current().kind {
                TEndOfFile => break,

                TCloseBrace => {
                    if !context.is_top_level {
                        break;
                    }
                }

                TWhitespace => {
                    self.advance();
                    continue;
                }

                TAtKeyword => {
                    let rule = self.parse_at_rule(at_rule_context);

                    // Disallow "@charset" and "@import" after other rules
                    if context.is_top_level {
                        match &rule.data {
                            R::RAtCharset(_) => {
                                // This doesn't invalidate anything because it always comes first
                            }

                            R::RAtImport(_) => {
                                did_find_at_import = true;
                                if at_rule_context.charset_validity == AtRuleValidity::Valid {
                                    at_rule_context.after_loc = rule.loc;
                                    at_rule_context.charset_validity = AtRuleValidity::InvalidAfter;
                                }
                            }

                            R::RAtLayer(r) => {
                                if at_rule_context.charset_validity == AtRuleValidity::Valid {
                                    at_rule_context.after_loc = rule.loc;
                                    at_rule_context.charset_validity = AtRuleValidity::InvalidAfter;
                                }

                                // From the specification: "Note: No @layer rules are allowed between
                                // @import and @namespace rules. Any @layer rule that comes after an
                                // @import or @namespace rule will cause any subsequent @import or
                                // @namespace rules to be ignored."
                                if at_rule_context.import_validity == AtRuleValidity::Valid
                                    && (r.rules.is_some() || did_find_at_import)
                                {
                                    at_rule_context.after_loc = rule.loc;
                                    at_rule_context.charset_validity = AtRuleValidity::InvalidAfter;
                                    at_rule_context.import_validity = AtRuleValidity::InvalidAfter;
                                }
                            }

                            _ => {
                                if at_rule_context.import_validity == AtRuleValidity::Valid {
                                    at_rule_context.after_loc = rule.loc;
                                    at_rule_context.charset_validity = AtRuleValidity::InvalidAfter;
                                    at_rule_context.import_validity = AtRuleValidity::InvalidAfter;
                                }
                            }
                        }
                    }

                    // Lower CSS nesting if it's not supported (but only at the top level)
                    if self.nesting_is_present
                        && self.options.unsupported_css_features.has(NESTING)
                        && context.is_top_level
                    {
                        rules = self.lower_nesting_in_rule(rule, rules);
                    } else {
                        rules.push(self.alloc, rule);
                    }
                    continue;
                }

                TCDO | TCDC => {
                    if context.is_top_level {
                        self.advance();
                        continue;
                    }
                }

                _ => {}
            }

            if at_rule_context.import_validity == AtRuleValidity::Valid {
                at_rule_context.after_loc = self.current().range.loc;
                at_rule_context.charset_validity = AtRuleValidity::InvalidAfter;
                at_rule_context.import_validity = AtRuleValidity::InvalidAfter;
            }

            // Note: CSS recently changed to parse and discard declarations
            // here instead of treating them as the start of a qualified rule.
            // See also: https://github.com/w3c/csswg-drafts/issues/8834
            if !context.is_top_level {
                let (scan, index) = self.scan_for_end_of_rule();
                if scan == EndOfRuleScan::Semicolon {
                    let loc = self.current().range.loc;
                    let tokens = self.convert_tokens(self.index..index);
                    rules.push(
                        self.alloc,
                        Rule { loc, data: R::RBadDeclaration(self.alloc.new_box(RBadDeclaration { tokens })) },
                    );
                    self.index = index + 1;
                    continue;
                }
            }

            let rule = if context.parse_selectors {
                self.parse_selector_rule(context.is_top_level, ParseSelectorOpts::default())
            } else {
                self.parse_qualified_rule(ParseQualifiedRuleOpts {
                    is_top_level: context.is_top_level,
                    ..Default::default()
                })
            };

            // Lower CSS nesting if it's not supported (but only at the top level)
            if self.nesting_is_present && self.options.unsupported_css_features.has(NESTING) && context.is_top_level {
                rules = self.lower_nesting_in_rule(rule, rules);
            } else {
                rules.push(self.alloc, rule);
            }
        }

        if self.options.minify_syntax {
            rules = self.mangle_rules(rules, context.is_top_level);
        }
        rules
    }

    fn parse_list_of_declarations(&mut self, opts: ListOfDeclarationsOpts<'_>) -> Vec<'a, Rule<'a>> {
        let mut list = self.alloc.new_vec();
        let mut found_nesting = false;

        loop {
            match self.current().kind {
                TWhitespace | TSemicolon => self.advance(),

                TEndOfFile | TCloseBrace => {
                    list = self.process_declarations(list, opts.composes_context);
                    if self.options.minify_syntax {
                        list = self.mangle_rules(list, false /* isTopLevel */);

                        // Pull out all unnecessarily-nested declarations and stick them at the end
                        if opts.can_inline_no_op_nesting {
                            // "a { & { x: y } }" => "a { x: y }"
                            // "a { & { b: c } d: e }" => "a { d: e; b: c }"
                            if found_nesting {
                                let mut inline_decls = self.alloc.new_vec();
                                let mut kept = self.alloc.vec_with_capacity(list.len());
                                for rule in list {
                                    let is_noop_nesting = matches!(
                                        &rule.data,
                                        R::RSelector(r)
                                            if r.selectors.len() == 1
                                                && r.selectors[0].selectors.len() == 1
                                                && r.selectors[0].selectors[0].is_single_ampersand()
                                    );
                                    if is_noop_nesting {
                                        if let R::RSelector(r) = rule.data {
                                            inline_decls.extend(self.alloc, r.into_inner().rules);
                                        }
                                        continue;
                                    }
                                    kept.push(self.alloc, rule);
                                }
                                kept.extend(self.alloc, inline_decls);
                                list = kept;
                            }
                        } else {
                            // "a, b::before { & { x: y } }" => "a, b::before { & { x: y } }"
                        }
                    }
                    return list;
                }

                TAtKeyword => {
                    if self.in_selector_subtree > 0 {
                        self.nesting_is_present = true;
                    }
                    let rule = self.parse_at_rule(AtRuleContext {
                        is_declaration_list: true,
                        can_inline_no_op_nesting: opts.can_inline_no_op_nesting,
                        ..Default::default()
                    });
                    list.push(self.alloc, rule);
                }

                // Reference: https://drafts.csswg.org/css-nesting-1/
                _ => {
                    if self.scan_for_end_of_rule().0 == EndOfRuleScan::OpenBrace {
                        self.nesting_is_present = true;
                        found_nesting = true;
                        let rule = self.parse_selector_rule(
                            false,
                            ParseSelectorOpts {
                                is_declaration_context: true,
                                composes_context: opts.composes_context,
                                ..Default::default()
                            },
                        );

                        // If this rule was a single ":global" or ":local", inline it here. This
                        // is handled differently than a bare "&" with normal CSS nesting because
                        // that would be inlined at the end of the parent rule's body instead,
                        // which is probably unexpected (e.g. it would trip people up when trying
                        // to write rules in a specific order).
                        let is_inline_local_or_global = matches!(
                            &rule.data,
                            R::RSelector(sel)
                                if sel.selectors.len() == 1
                                    && sel.selectors[0].selectors.len() == 1
                                    && sel.selectors[0].selectors[0].was_empty_from_local_or_global
                                    && sel.selectors[0].selectors[0].is_single_ampersand()
                        );
                        if is_inline_local_or_global {
                            if let R::RSelector(sel) = rule.data {
                                list.extend(self.alloc, sel.into_inner().rules);
                            }
                            continue;
                        }

                        list.push(self.alloc, rule);
                    } else {
                        let decl = self.parse_declaration();
                        list.push(self.alloc, decl);
                    }
                }
            }
        }
    }

    fn mangle_rules(&mut self, rules: Vec<'a, Rule<'a>>, is_top_level: bool) -> Vec<'a, Rule<'a>> {
        // Remove empty rules
        let mut mangled_rules = self.alloc.vec_with_capacity(rules.len());
        let mut prev_non_comment_index: Option<usize> = None;

        'next: for mut rule in rules {
            let mut is_comment = false;

            match &mut rule.data {
                R::RAtKeyframes(_) => {
                    // Do not remove empty "@keyframe foo {}" rules. Even empty rules still
                    // dispatch JavaScript animation events, so removing them changes
                    // behavior: https://bugzilla.mozilla.org/show_bug.cgi?id=1004377.
                }

                R::RAtLayer(r) => {
                    let r = &mut **r;
                    let rules_len = r.rules.as_ref().map_or(0, |rs| rs.len());
                    if rules_len == 0 && !r.names.is_empty() {
                        // Do not remove empty "@layer foo {}" rules. The specification says:
                        // "Cascade layers are sorted by the order in which they first are
                        // declared, with nested layers grouped within their parent layers
                        // before any unlayered rules." So removing empty rules could change
                        // the order in which they are first declared, and is therefore invalid.
                        //
                        // We can turn "@layer foo {}" into "@layer foo;" to be shorter. But
                        // don't collapse anonymous "@layer {}" into "@layer;" because that is
                        // a syntax error.
                        r.rules = None;
                    } else if rules_len == 1 && r.names.len() == 1 {
                        // Only collapse layers if each layer has exactly one name
                        let can_collapse = matches!(
                            &r.rules.as_ref().unwrap()[0].data,
                            R::RAtLayer(r2) if r2.names.len() == 1
                        );
                        if can_collapse {
                            // "@layer a { @layer b {} }" => "@layer a.b;"
                            // "@layer a { @layer b { c {} } }" => "@layer a.b { c {} }"
                            let inner = r.rules.take().unwrap().pop().unwrap();
                            if let R::RAtLayer(r2) = inner.data {
                                let mut r2 = r2.into_inner();
                                r.names[0].append(self.alloc, &mut r2.names[0]);
                                r.rules = r2.rules;
                            }
                        }
                    }
                }

                R::RKnownAt(r) => {
                    if r.rules.as_ref().is_none_or(|rs| rs.is_empty())
                        && at_known_rule_can_be_removed_if_empty(r.at_token)
                    {
                        continue;
                    }
                }

                R::RAtMedia(r) => {
                    if r.rules.is_empty() {
                        continue;
                    }

                    // Unwrap "@media" rules that duplicate conditions from a parent "@media"
                    // rule. This is unlikely to be authored manually but can be automatically
                    // generated when using a CSS framework such as Tailwind.
                    //
                    //   @media (min-width: 1024px) {
                    //     .md\:class {
                    //       color: red;
                    //     }
                    //     @media (min-width: 1024px) {
                    //       .md\:class {
                    //         color: red;
                    //       }
                    //     }
                    //   }
                    //
                    // This converts that code into the following:
                    //
                    //   @media (min-width: 1024px) {
                    //     .md\:class {
                    //       color: red;
                    //     }
                    //     .md\:class {
                    //       color: red;
                    //     }
                    //   }
                    //
                    // Which can then be mangled further.
                    if self.enclosing_at_media.iter().any(|queries| media_queries_equal(&r.queries, queries, None)) {
                        if let R::RAtMedia(r) = rule.data {
                            mangled_rules.extend(self.alloc, r.into_inner().rules);
                        }
                        continue 'next;
                    }
                }

                R::RSelector(r) => {
                    if r.rules.is_empty() {
                        continue;
                    }

                    // Merge adjacent selectors with the same content
                    // "a { color: red; } b { color: red; }" => "a, b { color: red; }"
                    if let Some(prev_idx) = prev_non_comment_index {
                        let can_merge = matches!(
                            &mangled_rules[prev_idx].data,
                            R::RSelector(prev)
                                if rules_equal(&r.rules, &prev.rules, None)
                                    && is_safe_selectors(&r.selectors)
                                    && is_safe_selectors(&prev.selectors)
                        );
                        if can_merge {
                            if let R::RSelector(prev) = &mut mangled_rules[prev_idx].data {
                                if let R::RSelector(r) = rule.data {
                                    'next_selector: for sel in r.into_inner().selectors {
                                        for prev_sel in &prev.selectors {
                                            if sel.equal(prev_sel, None) {
                                                // Don't add duplicate selectors more than once
                                                continue 'next_selector;
                                            }
                                        }
                                        prev.selectors.push(self.alloc, sel);
                                    }
                                }
                            }
                            continue;
                        }
                    }
                }

                R::RComment(_) => {
                    is_comment = true;
                }

                _ => {}
            }

            if !is_comment {
                prev_non_comment_index = Some(mangled_rules.len());
            }

            mangled_rules.push(self.alloc, rule);
        }

        // Mangle non-top-level rules using a back-to-front pass. Top-level rules
        // will be mangled by the linker instead for cross-file rule mangling.
        if !is_top_level {
            mangled_rules =
                remove_dead_rules_in_place(self.alloc, None, self.source.index, mangled_rules, &self.import_records);
        }

        mangled_rules
    }

    fn parse_url_or_string(&mut self) -> Option<(String, Range)> {
        let t = self.current();
        match t.kind {
            TString | TURL => {
                let text = String::from_utf8_lossy(self.decoded_bytes()).into_owned();
                self.advance();
                Some((text, t.range))
            }

            TFunction => {
                if equal_fold(self.decoded_str(), "url") {
                    let matching_loc = Loc { start: self.current().range.end() - 1 };
                    let mut i = self.index + 1;

                    // Skip over whitespace
                    while self.at(i).kind == TWhitespace {
                        i += 1;
                    }

                    // Consume a string
                    if self.at(i).kind == TString {
                        let string_index = i;
                        i += 1;

                        // Skip over whitespace
                        while self.at(i).kind == TWhitespace {
                            i += 1;
                        }

                        // Consume a closing parenthesis
                        let close = self.at(i).kind;
                        if close == TCloseParen || close == TEndOfFile {
                            let t = self.at(string_index);
                            let text = String::from_utf8_lossy(&t.decoded_text(self.contents)).into_owned();
                            self.index = i;
                            self.expect_with_matching_loc(TCloseParen, matching_loc);
                            return Some((text, t.range));
                        }
                    }
                }
                None
            }

            _ => None,
        }
    }

    fn expect_url_or_string(&mut self) -> Option<(String, Range)> {
        let res = self.parse_url_or_string();
        if res.is_none() {
            self.expect(TURL);
        }
        res
    }

    fn parse_at_rule(&mut self, context: AtRuleContext) -> Rule<'a> {
        // Parse the name
        let at_token = self.decoded_str();
        let at_range = self.current().range;
        let lower_at_token = to_lower(at_token);
        let mut kind = special_at_rule(&lower_at_token);
        self.advance();

        // Parse the prelude
        let prelude_start = self.index;
        'abort_rule_parser: {
            match lower_at_token.as_str() {
                "charset" => match context.charset_validity {
                    AtRuleValidity::Invalid => {
                        self.log.add_id(
                            MSG_ID_CSS_INVALID_AT_CHARSET,
                            Warning,
                            Some(&mut self.tracker),
                            at_range,
                            "\"@charset\" must be the first rule in the file",
                        );
                    }

                    AtRuleValidity::InvalidAfter => {
                        let note = self.tracker.msg_data(
                            Range { loc: context.after_loc, len: 0 },
                            "This rule cannot come before a \"@charset\" rule",
                        );
                        self.log.add_id_with_notes(
                            MSG_ID_CSS_INVALID_AT_CHARSET,
                            Warning,
                            Some(&mut self.tracker),
                            at_range,
                            "\"@charset\" must be the first rule in the file",
                            vec![note],
                        );
                    }

                    AtRuleValidity::Valid => {
                        kind = AtRuleKind::Empty;
                        self.expect(TWhitespace);
                        if self.peek(TString) {
                            let raw_encoding = self.decoded_bytes();
                            let encoding = bytes_to_arena_str(self.alloc, raw_encoding);
                            let range = self.current().range;
                            if !equal_fold(encoding, "UTF-8") {
                                self.log.add_id(
                                    MSG_ID_CSS_UNSUPPORTED_AT_CHARSET,
                                    Warning,
                                    Some(&mut self.tracker),
                                    range,
                                    format!(
                                        "\"UTF-8\" will be used instead of unsupported charset {}",
                                        strconv::quote(raw_encoding)
                                    ),
                                );
                            }
                            self.advance();
                            self.expect(TSemicolon);
                            return Rule {
                                loc: at_range.loc,
                                data: R::RAtCharset(self.alloc.new_box(RAtCharset { encoding })),
                            };
                        }
                        self.expect(TString);
                    }
                },

                "import" => match context.import_validity {
                    AtRuleValidity::Invalid => {
                        self.log.add_id(
                            MSG_ID_CSS_INVALID_AT_IMPORT,
                            Warning,
                            Some(&mut self.tracker),
                            at_range,
                            "\"@import\" is only valid at the top level",
                        );
                    }

                    AtRuleValidity::InvalidAfter => {
                        let note = self.tracker.msg_data(
                            Range { loc: context.after_loc, len: 0 },
                            "This rule cannot come before an \"@import\" rule",
                        );
                        self.log.add_id_with_notes(
                            MSG_ID_CSS_INVALID_AT_IMPORT,
                            Warning,
                            Some(&mut self.tracker),
                            at_range,
                            "All \"@import\" rules must come first",
                            vec![note],
                        );
                    }

                    AtRuleValidity::Valid => {
                        kind = AtRuleKind::Empty;
                        self.eat(TWhitespace);
                        if let Some((path, r)) = self.expect_url_or_string() {
                            let mut conditions = ImportConditions::default();
                            let mut import_conditions_start = self.index;

                            // Parse the optional "layer()"
                            self.eat(TWhitespace);
                            if (self.peek(TIdent) || self.peek(TFunction)) && equal_fold(self.decoded_str(), "layer") {
                                self.parse_component_value();
                                conditions.layers = self.convert_tokens(import_conditions_start..self.index);
                                import_conditions_start = self.index;

                                // Remove leading and trailing whitespace
                                if !conditions.layers.is_empty() {
                                    conditions.layers[0].whitespace &= !(WHITESPACE_BEFORE | WHITESPACE_AFTER);
                                }
                            }

                            // Parse the optional "supports()"
                            self.eat(TWhitespace);
                            if self.peek(TFunction) && equal_fold(self.decoded_str(), "supports") {
                                self.parse_component_value();
                                conditions.supports = self.convert_tokens(import_conditions_start..self.index);

                                // Remove leading and trailing whitespace
                                if !conditions.supports.is_empty() {
                                    conditions.supports[0].whitespace &= !(WHITESPACE_BEFORE | WHITESPACE_AFTER);
                                }
                            }

                            // Parse the optional media query list
                            conditions.queries = self.parse_media_query_list_until(|kind| {
                                matches!(kind, TSemicolon | TOpenBrace | TCloseBrace | TEndOfFile)
                            });
                            if self.peek(TOpenBrace) {
                                break 'abort_rule_parser; // Avoid parsing an invalid "@import" rule
                            }

                            // Check whether any import conditions are present
                            let import_conditions = if !conditions.layers.is_empty()
                                || !conditions.supports.is_empty()
                                || !conditions.queries.is_empty()
                            {
                                Some(self.alloc.new_box(conditions))
                            } else {
                                None
                            };

                            self.expect(TSemicolon);
                            let import_record_index = self.import_records.len() as u32;
                            self.import_records.push(ImportRecord {
                                kind: ImportAt,
                                path: Path { text: path, ..Default::default() },
                                range: r,
                                ..Default::default()
                            });

                            // Fill in the pre-import layers once we see the first "@import"
                            if !self.has_seen_at_import {
                                self.has_seen_at_import = true;
                                self.layers_pre_import = std::mem::take(&mut self.layers_post_import);
                            }

                            return Rule {
                                loc: at_range.loc,
                                data: R::RAtImport(
                                    self.alloc.new_box(RAtImport { import_record_index, import_conditions }),
                                ),
                            };
                        }
                    }
                },

                "keyframes" | "-webkit-keyframes" | "-moz-keyframes" | "-ms-keyframes" | "-o-keyframes" => {
                    self.eat(TWhitespace);
                    let name_loc = self.current().range.loc;
                    let name;

                    if self.peek(TIdent) {
                        let raw_name = self.decoded_bytes();
                        name = bytes_to_arena_str(self.alloc, raw_name);
                        if is_invalid_animation_name(name) {
                            let quoted = strconv::quote(raw_name);
                            let mut data = self.tracker.msg_data(
                                self.current().range,
                                format!("Cannot use {quoted} as a name for \"@keyframes\" without quotes"),
                            );
                            if let Some(loc) = &mut data.location {
                                loc.suggestion = quoted.clone();
                            }
                            let msg = Msg {
                                id: MSG_ID_CSS_CSS_SYNTAX_ERROR,
                                kind: Warning,
                                data,
                                notes: vec![MsgData {
                                    text: format!(
                                        "You can put {quoted} in quotes to prevent it from becoming a CSS keyword."
                                    ),
                                    ..Default::default()
                                }],
                                ..Default::default()
                            };
                            self.log.add_msg(msg);
                            break 'abort_rule_parser;
                        }
                        self.advance();
                    } else if self.peek(TString) {
                        // Note: Strings as names is allowed in the CSS specification and works in
                        // Firefox and Safari but Chrome has strangely decided to deliberately not
                        // support this. We always turn all string names into identifiers to avoid
                        // them silently breaking in Chrome.
                        name = self.decoded_str();
                        self.advance();
                        if !self.make_local_symbols && is_invalid_animation_name(name) {
                            break 'abort_rule_parser;
                        }
                    } else if !self.expect(TIdent) {
                        break 'abort_rule_parser;
                    } else {
                        unreachable!()
                    }

                    self.eat(TWhitespace);
                    let block_start = self.index;

                    let matching_loc = self.current().range.loc;
                    if self.expect(TOpenBrace) {
                        let mut blocks = self.alloc.new_vec();

                        'bad_syntax: loop {
                            match self.current().kind {
                                TWhitespace => {
                                    self.advance();
                                    continue;
                                }

                                TCloseBrace => {
                                    let close_brace_loc = self.current().range.loc;
                                    self.advance();
                                    let name_ref = self.symbol_for_name(name_loc, name);
                                    return Rule {
                                        loc: at_range.loc,
                                        data: R::RAtKeyframes(self.alloc.new_box(RAtKeyframes {
                                            at_token,
                                            name: name_ref,
                                            blocks,
                                            close_brace_loc,
                                        })),
                                    };
                                }

                                TEndOfFile => break 'bad_syntax,

                                TOpenBrace => {
                                    self.expect(TPercentage);
                                    break 'bad_syntax;
                                }

                                _ => {
                                    let mut selectors = self.alloc.new_vec();
                                    let mut first_selector_loc = Loc::default();

                                    'selectors: loop {
                                        let t = self.current();
                                        match t.kind {
                                            TWhitespace => {
                                                self.advance();
                                                continue;
                                            }

                                            TOpenBrace => {
                                                let block_matching_loc = self.current().range.loc;
                                                self.advance();
                                                let rules =
                                                    self.parse_list_of_declarations(ListOfDeclarationsOpts::default());
                                                let mut close_brace_loc = self.current().range.loc;
                                                if !self.expect_with_matching_loc(TCloseBrace, block_matching_loc) {
                                                    close_brace_loc = Loc::default();
                                                }

                                                // "@keyframes { from {} to { color: red } }" => "@keyframes { to { color: red } }"
                                                if !self.options.minify_syntax || !rules.is_empty() {
                                                    blocks.push(
                                                        self.alloc,
                                                        KeyframeBlock {
                                                            selectors,
                                                            rules,
                                                            loc: first_selector_loc,
                                                            close_brace_loc,
                                                        },
                                                    );
                                                }
                                                break 'selectors;
                                            }

                                            TCloseBrace | TEndOfFile => {
                                                self.expect(TOpenBrace);
                                                break 'bad_syntax;
                                            }

                                            TIdent | TPercentage => {
                                                if first_selector_loc.start == 0 {
                                                    first_selector_loc = self.current().range.loc;
                                                }
                                                let mut text = self.decoded_str();
                                                if t.kind == TIdent {
                                                    if equal_fold(text, "from") {
                                                        if self.options.minify_syntax {
                                                            text = "0%"; // "0%" is equivalent to but shorter than "from"
                                                        }
                                                    } else if !equal_fold(text, "to") {
                                                        self.expect(TPercentage);
                                                    }
                                                } else if self.options.minify_syntax && text == "100%" {
                                                    text = "to"; // "to" is equivalent to but shorter than "100%"
                                                }
                                                selectors.push(self.alloc, text);
                                                self.advance();

                                                // Keyframe selectors are comma-separated
                                                self.eat(TWhitespace);
                                                if self.eat(TComma) {
                                                    self.eat(TWhitespace);
                                                    let k = self.current().kind;
                                                    if k != TIdent && k != TPercentage {
                                                        self.expect(TPercentage);
                                                        break 'bad_syntax;
                                                    }
                                                } else {
                                                    let k = self.current().kind;
                                                    if k != TOpenBrace && k != TCloseBrace && k != TEndOfFile {
                                                        self.expect(TComma);
                                                        break 'bad_syntax;
                                                    }
                                                }
                                            }

                                            _ => {
                                                self.expect(TPercentage);
                                                break 'bad_syntax;
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Otherwise, finish parsing the body and return an unknown rule
                        while !self.peek(TCloseBrace) && !self.peek(TEndOfFile) {
                            self.parse_component_value();
                        }
                        self.expect_with_matching_loc(TCloseBrace, matching_loc);
                        let prelude = self.convert_tokens(prelude_start..block_start);
                        let (block, _) = self.convert_tokens_helper(
                            block_start..self.index,
                            TEndOfFile,
                            ConvertTokensOpts { allow_imports: true, ..Default::default() },
                        );
                        return Rule {
                            loc: at_range.loc,
                            data: R::RUnknownAt(self.alloc.new_box(RUnknownAt { at_token, prelude, block })),
                        };
                    }
                }

                "layer" => {
                    // Reference: https://developer.mozilla.org/en-US/docs/Web/CSS/@layer

                    // Read the layer name list
                    let mut names = self.alloc.new_vec();
                    self.eat(TWhitespace);
                    if self.peek(TIdent) {
                        loop {
                            let Some(ident) = self.expect_valid_layer_name_ident() else {
                                break 'abort_rule_parser;
                            };
                            let mut name = self.alloc.new_vec();
                            name.push(self.alloc, ident);
                            loop {
                                self.eat(TWhitespace);
                                if !self.eat(TDelimDot) {
                                    break;
                                }
                                self.eat(TWhitespace);
                                let Some(ident) = self.expect_valid_layer_name_ident() else {
                                    break 'abort_rule_parser;
                                };
                                name.push(self.alloc, ident);
                            }
                            names.push(self.alloc, name);
                            self.eat(TWhitespace);
                            if !self.eat(TComma) {
                                break;
                            }
                            self.eat(TWhitespace);
                        }
                    }

                    // Read the optional block
                    let matching_loc = self.current().range.loc;
                    if names.len() <= 1 && self.eat(TOpenBrace) {
                        self.record_at_layer_rule(&names);
                        let old_enclosing_layer_len = self.enclosing_layer.len();
                        if names.len() == 1 {
                            self.enclosing_layer.extend(names[0].iter().copied());
                        } else {
                            self.anon_layer_count += 1;
                        }

                        // Parse the block for this rule
                        let rules = if context.is_declaration_list {
                            self.parse_list_of_declarations(ListOfDeclarationsOpts {
                                can_inline_no_op_nesting: context.can_inline_no_op_nesting,
                                ..Default::default()
                            })
                        } else {
                            self.parse_list_of_rules(RuleContext { parse_selectors: true, ..Default::default() })
                        };

                        if names.len() != 1 {
                            self.anon_layer_count -= 1;
                        }
                        self.enclosing_layer.truncate(old_enclosing_layer_len);
                        let mut close_brace_loc = self.current().range.loc;
                        if !self.expect_with_matching_loc(TCloseBrace, matching_loc) {
                            close_brace_loc = Loc::default();
                        }
                        return Rule {
                            loc: at_range.loc,
                            data: R::RAtLayer(self.alloc.new_box(RAtLayer {
                                names,
                                rules: Some(rules),
                                close_brace_loc,
                            })),
                        };
                    }

                    // Handle lack of a block
                    if !names.is_empty() && self.eat(TSemicolon) {
                        self.record_at_layer_rule(&names);
                        return Rule {
                            loc: at_range.loc,
                            data: R::RAtLayer(self.alloc.new_box(RAtLayer { names, ..Default::default() })),
                        };
                    }

                    // Otherwise there's some kind of syntax error
                    match self.current().kind {
                        TEndOfFile => {
                            self.expect(TSemicolon);
                            self.record_at_layer_rule(&names);
                            return Rule {
                                loc: at_range.loc,
                                data: R::RAtLayer(self.alloc.new_box(RAtLayer { names, ..Default::default() })),
                            };
                        }

                        TCloseBrace => {
                            self.expect(TSemicolon);
                            if !context.is_top_level {
                                self.record_at_layer_rule(&names);
                                return Rule {
                                    loc: at_range.loc,
                                    data: R::RAtLayer(self.alloc.new_box(RAtLayer { names, ..Default::default() })),
                                };
                            }
                        }

                        TOpenBrace => {
                            self.expect(TSemicolon);
                        }

                        _ => {
                            self.unexpected();
                        }
                    }
                }

                "media" => {
                    let queries = self.parse_media_query_list_until(|kind| kind == TOpenBrace);

                    // Expect a block after the query
                    let matching_loc = self.current().range.loc;
                    if !self.expect(TOpenBrace) {
                        break 'abort_rule_parser;
                    }

                    // Push the "@media" conditions
                    self.enclosing_at_media.push(queries);

                    // Parse the block for this rule
                    let rules = if context.is_declaration_list {
                        self.parse_list_of_declarations(ListOfDeclarationsOpts {
                            can_inline_no_op_nesting: context.can_inline_no_op_nesting,
                            ..Default::default()
                        })
                    } else {
                        self.parse_list_of_rules(RuleContext { parse_selectors: true, ..Default::default() })
                    };

                    // Pop the "@media" conditions
                    let queries = self.enclosing_at_media.pop().unwrap();

                    let mut close_brace_loc = self.current().range.loc;
                    if !self.expect_with_matching_loc(TCloseBrace, matching_loc) {
                        close_brace_loc = Loc::default();
                    }

                    return Rule {
                        loc: at_range.loc,
                        data: R::RAtMedia(self.alloc.new_box(RAtMedia { queries, rules, close_brace_loc })),
                    };
                }

                "scope" => {
                    // Parse the start limit
                    let mut start = self.alloc.new_vec();
                    self.eat(TWhitespace);
                    if self.eat(TOpenParen) {
                        let Some(list) = self
                            .parse_selector_list(ParseSelectorOpts { stop_on_close_paren: true, ..Default::default() })
                        else {
                            break 'abort_rule_parser;
                        };
                        if !self.expect(TCloseParen) {
                            break 'abort_rule_parser;
                        }
                        start = list;
                        self.eat(TWhitespace);
                    }

                    // Parse the end limit
                    let mut end = self.alloc.new_vec();
                    if equal_fold(self.decoded_str(), "to") && self.eat(TIdent) {
                        self.eat(TWhitespace);
                        if !self.expect(TOpenParen) {
                            break 'abort_rule_parser;
                        }
                        let Some(list) = self
                            .parse_selector_list(ParseSelectorOpts { stop_on_close_paren: true, ..Default::default() })
                        else {
                            break 'abort_rule_parser;
                        };
                        if !self.expect(TCloseParen) {
                            break 'abort_rule_parser;
                        }
                        end = list;
                    }
                    self.eat(TWhitespace);

                    // Expect a block after the query
                    let matching_loc = self.current().range.loc;
                    if !self.expect(TOpenBrace) {
                        break 'abort_rule_parser;
                    }

                    // Parse the block for this rule
                    let rules = if context.is_declaration_list {
                        self.parse_list_of_declarations(ListOfDeclarationsOpts {
                            can_inline_no_op_nesting: context.can_inline_no_op_nesting,
                            ..Default::default()
                        })
                    } else {
                        self.parse_list_of_rules(RuleContext { parse_selectors: true, ..Default::default() })
                    };

                    let mut close_brace_loc = self.current().range.loc;
                    if !self.expect_with_matching_loc(TCloseBrace, matching_loc) {
                        close_brace_loc = Loc::default();
                    }

                    return Rule {
                        loc: at_range.loc,
                        data: R::RAtScope(self.alloc.new_box(RAtScope { start, end, rules, close_brace_loc })),
                    };
                }

                _ => {
                    if kind == AtRuleKind::Unknown && lower_at_token == "namespace" {
                        // CSS namespaces are a weird feature that appears to only really be
                        // useful for styling XML. And the world has moved on from XHTML to
                        // HTML5 so pretty much no one uses CSS namespaces anymore. They are
                        // also complicated to support in a bundler because CSS namespaces are
                        // file-scoped, which means:
                        //
                        // * Default namespaces can be different in different files, in which
                        //   case some default namespaces would have to be converted to prefixed
                        //   namespaces to avoid collisions.
                        //
                        // * Prefixed namespaces from different files can use the same name, in
                        //   which case some prefixed namespaces would need to be renamed to
                        //   avoid collisions.
                        //
                        // Instead of implementing all of that for an extremely obscure feature,
                        // CSS namespaces are just explicitly not supported.
                        self.log.add_id(
                            MSG_ID_CSS_UNSUPPORTED_AT_NAMESPACE,
                            Warning,
                            Some(&mut self.tracker),
                            at_range,
                            "\"@namespace\" rules are not supported",
                        );
                    }
                }
            }
        }

        // Parse an unknown prelude
        self.index = prelude_start;
        'prelude: loop {
            match self.current().kind {
                TOpenBrace | TEndOfFile => break 'prelude,

                TSemicolon | TCloseBrace => {
                    let prelude = self.convert_tokens(prelude_start..self.index);

                    match kind {
                        AtRuleKind::QualifiedOrEmpty => {
                            // Parse a known at rule below
                            break 'prelude;
                        }

                        AtRuleKind::Empty | AtRuleKind::Unknown => {
                            // Parse an unknown at rule
                            self.expect(TSemicolon);
                            return Rule {
                                loc: at_range.loc,
                                data: R::RUnknownAt(self.alloc.new_box(RUnknownAt {
                                    at_token,
                                    prelude,
                                    ..Default::default()
                                })),
                            };
                        }

                        _ => {
                            // Report an error for rules that should have blocks
                            self.expect(TOpenBrace);
                            self.eat(TSemicolon);
                            return Rule {
                                loc: at_range.loc,
                                data: R::RUnknownAt(self.alloc.new_box(RUnknownAt {
                                    at_token,
                                    prelude,
                                    ..Default::default()
                                })),
                            };
                        }
                    }
                }

                _ => self.parse_component_value(),
            }
        }
        let mut prelude = self.convert_tokens(prelude_start..self.index);
        let block_start = self.index;

        match kind {
            AtRuleKind::Empty => {
                // Report an error for rules that shouldn't have blocks
                self.expect(TSemicolon);
                self.parse_block(TOpenBrace, TCloseBrace);
                let block = self.convert_tokens(block_start..self.index);
                Rule {
                    loc: at_range.loc,
                    data: R::RUnknownAt(self.alloc.new_box(RUnknownAt { at_token, prelude, block })),
                }
            }

            AtRuleKind::Declarations => {
                // Parse known rules whose blocks always consist of declarations
                let matching_loc = self.current().range.loc;
                self.expect(TOpenBrace);
                let rules = self.parse_list_of_declarations(ListOfDeclarationsOpts::default());
                let mut close_brace_loc = self.current().range.loc;
                if !self.expect_with_matching_loc(TCloseBrace, matching_loc) {
                    close_brace_loc = Loc::default();
                }

                // Handle local names for "@counter-style"
                if prelude.len() == 1 && lower_at_token == "counter-style" && prelude[0].kind == TIdent {
                    let loc = prelude[0].loc;
                    let name = bytes_to_arena_str(self.alloc, prelude[0].text);
                    prelude[0].kind = TSymbol;
                    prelude[0].payload_index = self.symbol_for_name(loc, name).r#ref.inner_index;
                }

                Rule {
                    loc: at_range.loc,
                    data: R::RKnownAt(self.alloc.new_box(RKnownAt {
                        at_token,
                        prelude,
                        rules: Some(rules),
                        close_brace_loc,
                    })),
                }
            }

            AtRuleKind::InheritContext => {
                // Parse known rules whose blocks consist of whatever the current context is
                let matching_loc = self.current().range.loc;
                self.expect(TOpenBrace);

                // Parse the block for this rule
                let rules = if context.is_declaration_list {
                    self.parse_list_of_declarations(ListOfDeclarationsOpts {
                        can_inline_no_op_nesting: context.can_inline_no_op_nesting,
                        ..Default::default()
                    })
                } else {
                    self.parse_list_of_rules(RuleContext { parse_selectors: true, ..Default::default() })
                };

                let mut close_brace_loc = self.current().range.loc;
                if !self.expect_with_matching_loc(TCloseBrace, matching_loc) {
                    close_brace_loc = Loc::default();
                }

                // Handle local names for "@container"
                if !prelude.is_empty() && lower_at_token == "container" && prelude[0].kind == TIdent {
                    let name = bytes_to_arena_str(self.alloc, prelude[0].text);
                    if !equal_fold(name, "not") {
                        let loc = prelude[0].loc;
                        prelude[0].kind = TSymbol;
                        prelude[0].payload_index = self.symbol_for_name(loc, name).r#ref.inner_index;
                    }
                }

                Rule {
                    loc: at_range.loc,
                    data: R::RKnownAt(self.alloc.new_box(RKnownAt {
                        at_token,
                        prelude,
                        rules: Some(rules),
                        close_brace_loc,
                    })),
                }
            }

            AtRuleKind::QualifiedOrEmpty => {
                let matching_loc = self.current().range.loc;
                if self.eat(TOpenBrace) {
                    let rules = self.parse_list_of_rules(RuleContext { parse_selectors: true, ..Default::default() });
                    let mut close_brace_loc = self.current().range.loc;
                    if !self.expect_with_matching_loc(TCloseBrace, matching_loc) {
                        close_brace_loc = Loc::default();
                    }
                    return Rule {
                        loc: at_range.loc,
                        data: R::RKnownAt(self.alloc.new_box(RKnownAt {
                            at_token,
                            prelude,
                            rules: Some(rules),
                            close_brace_loc,
                        })),
                    };
                }
                self.expect(TSemicolon);
                Rule {
                    loc: at_range.loc,
                    data: R::RKnownAt(self.alloc.new_box(RKnownAt { at_token, prelude, ..Default::default() })),
                }
            }

            AtRuleKind::Unknown => {
                // Otherwise, parse an unknown rule
                self.parse_block(TOpenBrace, TCloseBrace);
                let (block, _) = self.convert_tokens_helper(
                    block_start..self.index,
                    TEndOfFile,
                    ConvertTokensOpts { allow_imports: true, ..Default::default() },
                );
                Rule {
                    loc: at_range.loc,
                    data: R::RUnknownAt(self.alloc.new_box(RUnknownAt { at_token, prelude, block })),
                }
            }
        }
    }

    fn expect_valid_layer_name_ident(&mut self) -> Option<&'a str> {
        let r = self.current().range;
        let text = self.decoded_str();
        if !self.expect(TIdent) {
            return None;
        }
        if matches!(text, "initial" | "inherit" | "unset") {
            self.log.add_id(
                MSG_ID_CSS_INVALID_AT_LAYER,
                Warning,
                Some(&mut self.tracker),
                r,
                format!("{} cannot be used as a layer name", strconv::quote_str(text)),
            );
            self.prev_error = r.loc;
            return None;
        }
        Some(text)
    }

    pub(crate) fn convert_tokens(&mut self, range: StdRange<usize>) -> Vec<'a, Token<'a>> {
        self.convert_tokens_helper(range, TEndOfFile, ConvertTokensOpts::default()).0
    }

    fn convert_tokens_helper(
        &mut self,
        range: StdRange<usize>,
        close: T,
        mut opts: ConvertTokensOpts,
    ) -> (Vec<'a, Token<'a>>, StdRange<usize>) {
        let mut result: Vec<'a, Token<'a>> = self.alloc.new_vec();
        let mut next_whitespace = WhitespaceFlags(0);
        let mut idx = range.start;
        let end = range.end;

        // Enable verbatim whitespace mode when the first two non-whitespace tokens
        // are a CSS variable name followed by a colon. This is because it could be
        // a form of CSS variable usage, and removing whitespace could potentially
        // break this usage. For example, the following CSS is ignored by Chrome if
        // the whitespace isn't preserved:
        //
        //   @supports (--foo: ) {
        //     html { background: green; }
        //   }
        //
        // Strangely whitespace removal doesn't cause the declaration to be ignored
        // in Firefox or Safari, so there's definitely a browser bug somewhere.
        if !opts.verbatim_whitespace {
            for i in idx..end {
                let t = self.tokens[i];
                if t.kind == TWhitespace {
                    continue;
                }
                if t.kind == TIdent && t.decoded_text(self.contents).starts_with(b"--") {
                    for j in i + 1..end {
                        let t2 = self.tokens[j];
                        if t2.kind == TWhitespace {
                            continue;
                        }
                        if t2.kind == TColon {
                            opts.verbatim_whitespace = true;
                        }
                        break;
                    }
                }
                break;
            }
        }

        while idx < end {
            let t = self.tokens[idx];
            idx += 1;
            if t.kind == close {
                break;
            }
            let mut token = Token {
                loc: t.range.loc,
                kind: t.kind,
                text: decoded_token_bytes(self.alloc, t, self.contents),
                whitespace: next_whitespace,
                ..Default::default()
            };
            next_whitespace = WhitespaceFlags(0);

            // Warn about invalid "+" and "-" operators that break the containing "calc()"
            if opts.is_inside_calc_function
                && t.kind.is_numeric()
                && !result.is_empty()
                && result[result.len() - 1].kind.is_numeric()
                && (token.text.starts_with(b"+") || token.text.starts_with(b"-"))
            {
                // "calc(1+2)" and "calc(1-2)" are invalid
                self.log.add_id(
                    MSG_ID_CSS_INVALID_CALC,
                    Warning,
                    Some(&mut self.tracker),
                    Range { loc: t.range.loc, len: 1 },
                    format!(
                        "The {} operator only works if there is whitespace on both sides",
                        strconv::quote(&token.text[..1])
                    ),
                );
            }

            match t.kind {
                TWhitespace => {
                    if let Some(last) = result.last_mut() {
                        last.whitespace |= WHITESPACE_AFTER;
                    }
                    next_whitespace = WHITESPACE_BEFORE;
                    continue;
                }

                TDelimPlus | TDelimMinus => {
                    // Warn about invalid "+" and "-" operators that break the containing "calc()"
                    if opts.is_inside_calc_function && idx < end {
                        if result.is_empty() || result[result.len() - 1].kind == TComma {
                            // "calc(-(1 + 2))" is invalid
                            self.log.add_id(
                                MSG_ID_CSS_INVALID_CALC,
                                Warning,
                                Some(&mut self.tracker),
                                t.range,
                                format!(
                                    "{} can only be used as an infix operator, not a prefix operator",
                                    strconv::quote(token.text)
                                ),
                            );
                        } else if token.whitespace != WHITESPACE_BEFORE || self.tokens[idx].kind != TWhitespace {
                            // "calc(1- 2)" and "calc(1 -(2))" are invalid
                            self.log.add_id(
                                MSG_ID_CSS_INVALID_CALC,
                                Warning,
                                Some(&mut self.tracker),
                                t.range,
                                format!(
                                    "The {} operator only works if there is whitespace on both sides",
                                    strconv::quote(token.text)
                                ),
                            );
                        }
                    }
                }

                TNumber => {
                    if self.options.minify_syntax {
                        if let Some(text) = mangle_number(self.alloc, token.text) {
                            token.text = text;
                        }
                    }
                }

                TPercentage => {
                    if self.options.minify_syntax {
                        if let Some(text) = mangle_number(self.alloc, token.percentage_value()) {
                            let mut combined = StdVec::with_capacity(text.len() + 1);
                            combined.extend_from_slice(text);
                            combined.push(b'%');
                            token.text = self.alloc.slice(&combined);
                        }
                    }
                }

                TDimension => {
                    token.unit_offset = t.unit_offset;

                    if self.options.minify_syntax {
                        if let Some(text) = mangle_number(self.alloc, token.dimension_value()) {
                            let unit = token.dimension_unit();
                            let mut combined = StdVec::with_capacity(text.len() + unit.len());
                            combined.extend_from_slice(text);
                            combined.extend_from_slice(unit);
                            token.text = self.alloc.slice(&combined);
                            token.unit_offset = text.len() as u16;
                        }

                        if let Some((value, unit)) =
                            mangle_dimension(self.alloc, token.dimension_value(), token.dimension_unit())
                        {
                            let mut combined = StdVec::with_capacity(value.len() + unit.len());
                            combined.extend_from_slice(value);
                            combined.extend_from_slice(unit);
                            token.text = self.alloc.slice(&combined);
                            token.unit_offset = value.len() as u16;
                        }
                    }
                }

                TURL => {
                    token.payload_index = self.import_records.len() as u32;
                    let mut flags = ImportRecordFlags(0);
                    if !opts.allow_imports {
                        flags |= IS_UNUSED;
                    }
                    self.import_records.push(ImportRecord {
                        kind: ImportURL,
                        path: Path { text: String::from_utf8_lossy(token.text).into_owned(), ..Default::default() },
                        range: t.range,
                        flags,
                        ..Default::default()
                    });
                    token.text = b"";
                }

                TFunction => {
                    let original_start = idx;
                    let mut nested_opts = opts;
                    let fn_name = bytes_to_arena_str(self.alloc, token.text);
                    if equal_fold(fn_name, "var") {
                        // CSS variables require verbatim whitespace for correctness
                        nested_opts.verbatim_whitespace = true;
                    }
                    if equal_fold(fn_name, "calc") {
                        nested_opts.is_inside_calc_function = true;
                    }
                    let (nested, rest) = self.convert_tokens_helper(idx..end, TCloseParen, nested_opts);
                    idx = rest.start;
                    token.children = Some(self.alloc.new_box(nested));

                    // Apply "calc" simplification rules when minifying
                    if self.options.minify_syntax && equal_fold(fn_name, "calc") {
                        token = self.try_to_reduce_calc_expression(token);
                    }

                    // Treat a URL function call with a string just like a URL token
                    let is_url_string = equal_fold(bytes_to_arena_str(self.alloc, token.text), "url")
                        && token.children.as_ref().is_some_and(|c| c.len() == 1 && c[0].kind == TString);
                    if is_url_string {
                        let url_text = token.children.as_ref().unwrap()[0].text;
                        token.kind = TURL;
                        token.text = b"";
                        token.children = None;
                        token.payload_index = self.import_records.len() as u32;
                        let mut flags = ImportRecordFlags(0);
                        if !opts.allow_imports {
                            flags |= IS_UNUSED;
                        }
                        self.import_records.push(ImportRecord {
                            kind: ImportURL,
                            path: Path { text: String::from_utf8_lossy(url_text).into_owned(), ..Default::default() },
                            range: self.tokens[original_start].range,
                            flags,
                            ..Default::default()
                        });
                    }
                }

                TOpenParen => {
                    let (nested, rest) = self.convert_tokens_helper(idx..end, TCloseParen, opts);
                    idx = rest.start;
                    token.children = Some(self.alloc.new_box(nested));
                }

                TOpenBrace => {
                    let (mut nested, rest) = self.convert_tokens_helper(idx..end, TCloseBrace, opts);
                    idx = rest.start;

                    // Pretty-printing: insert leading and trailing whitespace when not minifying
                    if !opts.verbatim_whitespace && !self.options.minify_whitespace && !nested.is_empty() {
                        nested[0].whitespace |= WHITESPACE_BEFORE;
                        let last = nested.len() - 1;
                        nested[last].whitespace |= WHITESPACE_AFTER;
                    }

                    token.children = Some(self.alloc.new_box(nested));
                }

                TOpenBracket => {
                    let (nested, rest) = self.convert_tokens_helper(idx..end, TCloseBracket, opts);
                    idx = rest.start;
                    token.children = Some(self.alloc.new_box(nested));
                }

                _ => {}
            }

            result.push(self.alloc, token);
        }

        if !opts.verbatim_whitespace {
            let len = result.len();
            for i in 0..len {
                // Always remove leading and trailing whitespace
                if i == 0 {
                    result[i].whitespace &= !WHITESPACE_BEFORE;
                }
                if i + 1 == len {
                    result[i].whitespace &= !WHITESPACE_AFTER;
                }

                if result[i].kind == TComma {
                    // Assume that whitespace can always be removed before a comma
                    result[i].whitespace &= !WHITESPACE_BEFORE;
                    if i > 0 {
                        result[i - 1].whitespace &= !WHITESPACE_AFTER;
                    }

                    // Assume whitespace can always be added after a comma
                    if self.options.minify_whitespace {
                        result[i].whitespace &= !WHITESPACE_AFTER;
                        if i + 1 < len {
                            result[i + 1].whitespace &= !WHITESPACE_BEFORE;
                        }
                    } else {
                        result[i].whitespace |= WHITESPACE_AFTER;
                        if i + 1 < len {
                            result[i + 1].whitespace |= WHITESPACE_BEFORE;
                        }
                    }
                }
            }
        }

        // Insert an explicit whitespace token if we're in verbatim mode and all
        // tokens were whitespace. In this case there is no token to attach the
        // whitespace before/after flags so this is the only way to represent this.
        // This is the only case where this function generates an explicit whitespace
        // token. It represents whitespace as flags in all other cases.
        if opts.verbatim_whitespace && result.is_empty() && next_whitespace == WHITESPACE_BEFORE {
            result.push(self.alloc, Token { kind: TWhitespace, ..Default::default() });
        }

        (result, idx..end)
    }

    fn parse_selector_rule(&mut self, is_top_level: bool, opts: ParseSelectorOpts<'_>) -> Rule<'a> {
        // Save and restore the local symbol state in case there are any bare
        // ":global" or ":local" annotations. The effect of these should be scoped
        // to within the selector rule.
        let local = self.make_local_symbols;
        let prelude_start = self.index;

        // Try parsing the prelude as a selector list
        if let Some(list) = self.parse_selector_list(opts) {
            let mut can_inline_no_op_nesting = true;
            for sel in &list {
                // We cannot transform the CSS "a, b::before { & { color: red } }" into
                // "a, b::before { color: red }" because it's basically equivalent to
                // ":is(a, b::before) { color: red }" which only applies to "a", not to
                // "b::before" because pseudo-elements are not valid within :is():
                // https://www.w3.org/TR/selectors-4/#matches-pseudo. This restriction
                // may be relaxed in the future, but this restriction hash shipped so
                // we're stuck with it: https://github.com/w3c/csswg-drafts/issues/7433.
                if sel.uses_pseudo_element() {
                    can_inline_no_op_nesting = false;
                    break;
                }
            }
            let matching_loc = self.current().range.loc;
            if self.expect(TOpenBrace) {
                self.in_selector_subtree += 1;

                // Prepare for "composes" declarations
                let mut local_composes_context;
                let composes_context = if opts.composes_context.is_some()
                    && list.len() == 1
                    && list[0].selectors.len() == 1
                    && list[0].selectors[0].is_single_ampersand()
                {
                    // Support code like this:
                    //
                    //   .foo {
                    //     :local { composes: bar }
                    //     :global { composes: baz }
                    //   }
                    //
                    opts.composes_context
                } else {
                    local_composes_context =
                        ComposesContext { parent_range: list[0].selectors[0].range(), ..Default::default() };
                    if let Some(parent_ctx) = opts.composes_context {
                        local_composes_context.problem_range = parent_ctx.parent_range;
                    }
                    for sel in &list {
                        let first = &sel.selectors[0];
                        if first.combinator.byte != 0 {
                            local_composes_context.problem_range = Range { loc: first.combinator.loc, len: 1 };
                        } else if let Some(type_selector) = &first.type_selector {
                            local_composes_context.problem_range = type_selector.range();
                        } else if !first.nesting_selector_locs.is_empty() {
                            local_composes_context.problem_range =
                                Range { loc: first.nesting_selector_locs[0], len: 1 };
                        } else {
                            for (i, ss) in first.subclass_selectors.iter().enumerate() {
                                if let SS::SSClass(class) = &ss.data {
                                    if i > 0 {
                                        local_composes_context.problem_range = ss.range;
                                    } else {
                                        local_composes_context.parent_refs.push(class.name.r#ref);
                                    }
                                } else {
                                    local_composes_context.problem_range = ss.range;
                                }
                            }
                        }
                        if local_composes_context.problem_range.len > 0 {
                            break;
                        }
                        if sel.selectors.len() > 1 {
                            local_composes_context.problem_range = sel.selectors[1].range();
                            break;
                        }
                    }
                    Some(&local_composes_context)
                };

                let rules = self
                    .parse_list_of_declarations(ListOfDeclarationsOpts { composes_context, can_inline_no_op_nesting });
                self.in_selector_subtree -= 1;
                let close_brace_loc = self.current().range.loc;
                let close_brace_loc = if self.expect_with_matching_loc(TCloseBrace, matching_loc) {
                    close_brace_loc
                } else {
                    Loc::default()
                };
                self.make_local_symbols = local;
                return Rule {
                    loc: self.tokens[prelude_start].range.loc,
                    data: R::RSelector(self.alloc.new_box(RSelector { selectors: list, rules, close_brace_loc })),
                };
            }
        }

        self.make_local_symbols = local;
        self.index = prelude_start;

        // Otherwise, parse a generic qualified rule
        self.parse_qualified_rule(ParseQualifiedRuleOpts {
            is_already_invalid: true,
            is_top_level,
            is_declaration_context: opts.is_declaration_context,
        })
    }

    fn parse_qualified_rule(&mut self, opts: ParseQualifiedRuleOpts) -> Rule<'a> {
        let prelude_start = self.index;
        let prelude_loc = self.current().range.loc;

        loop {
            match self.current().kind {
                TOpenBrace | TEndOfFile => break,

                TCloseBrace => {
                    if !opts.is_top_level {
                        break;
                    }
                }

                TSemicolon => {
                    if opts.is_declaration_context {
                        let tokens = self.convert_tokens(prelude_start..self.index);
                        return Rule {
                            loc: prelude_loc,
                            data: R::RBadDeclaration(self.alloc.new_box(RBadDeclaration { tokens })),
                        };
                    }
                }

                _ => {}
            }

            self.parse_component_value();
        }

        let prelude = self.convert_tokens(prelude_start..self.index);
        let mut rules = self.alloc.new_vec();
        let mut close_brace_loc = Loc::default();

        let matching_loc = self.current().range.loc;
        if self.eat(TOpenBrace) {
            rules = self.parse_list_of_declarations(ListOfDeclarationsOpts::default());
            let loc = self.current().range.loc;
            if self.expect_with_matching_loc(TCloseBrace, matching_loc) {
                close_brace_loc = loc;
            }
        } else if !opts.is_already_invalid {
            self.expect(TOpenBrace);
        }

        Rule {
            loc: prelude_loc,
            data: R::RQualified(self.alloc.new_box(RQualified { prelude, rules, close_brace_loc })),
        }
    }

    // Note: This was a late change to the CSS nesting syntax.
    // See also: https://github.com/w3c/csswg-drafts/issues/7961
    fn scan_for_end_of_rule(&self) -> (EndOfRuleScan, usize) {
        let mut stack = StdVec::with_capacity(4);

        // Small state machine to recognize "--foo:"
        const CUSTOM_PROP_IDENT: u8 = 0;
        const CUSTOM_PROP_COLON: u8 = 1;
        const CUSTOM_PROP_ACCEPT: u8 = 2;
        const CUSTOM_PROP_REJECT: u8 = 3;
        let mut custom_prop = CUSTOM_PROP_IDENT;

        for (i, t) in self.tokens[self.index..].iter().enumerate() {
            // People sometimes use CSS custom properties to store JSON. This is
            // problematic because the "{...}" braces look like a CSS block unless
            // this edge case is special-cased. See the (quite long) discussion on
            // https://github.com/w3c/csswg-drafts/issues/7961 for more information.
            //
            // I couldn't find any actual specification for how this is supposed to
            // work. Just a lot of discussion on GitHub. I did find this text, from
            // https://drafts.csswg.org/css-syntax/#consume-a-declaration:
            //
            //   Otherwise, if decl’s value contains a top-level simple block with
            //   an associated token of <{-token>, and also contains any other non-
            //   <whitespace-token> value, return nothing. (That is, a top-level {}-
            //   block is only allowed as the entire value of a non-custom property.)
            //
            // However, current browsers appear to accept custom properties with a
            // {}-block contained anywhere inside them, not just as the entire value.
            // So that's what I'm attempting to do here.
            if custom_prop < CUSTOM_PROP_ACCEPT {
                match custom_prop {
                    CUSTOM_PROP_IDENT => {
                        if t.kind == TIdent && self.source.contents[t.range.loc.start as usize..].starts_with(b"--") {
                            custom_prop = CUSTOM_PROP_COLON;
                        } else if t.kind != TWhitespace {
                            custom_prop = CUSTOM_PROP_REJECT;
                        }
                    }
                    CUSTOM_PROP_COLON => {
                        if t.kind == TColon {
                            custom_prop = CUSTOM_PROP_ACCEPT;
                        } else if t.kind != TWhitespace {
                            custom_prop = CUSTOM_PROP_REJECT;
                        }
                    }
                    _ => {}
                }
            }

            match t.kind {
                TSemicolon => {
                    if stack.is_empty() {
                        return (EndOfRuleScan::Semicolon, self.index + i);
                    }
                }

                TFunction | TOpenParen => stack.push(TCloseParen),

                TOpenBracket => stack.push(TCloseBracket),

                TOpenBrace => {
                    if stack.is_empty() && custom_prop != CUSTOM_PROP_ACCEPT {
                        return (EndOfRuleScan::OpenBrace, self.index + i);
                    }
                    stack.push(TCloseBrace);
                }

                TCloseParen | TCloseBracket => {
                    if stack.last() == Some(&t.kind) {
                        stack.pop();
                    }
                }

                TCloseBrace => {
                    if stack.last() == Some(&t.kind) {
                        stack.pop();
                    } else {
                        return (EndOfRuleScan::Unknown, 0);
                    }
                }

                _ => {}
            }
        }

        (EndOfRuleScan::Unknown, 0)
    }

    fn parse_declaration(&mut self) -> Rule<'a> {
        // Parse the key
        let key_start = self.index;
        let key_range = self.tokens[key_start].range;
        let key_is_ident = self.expect(TIdent);
        let mut ok = false;
        if key_is_ident {
            self.eat(TWhitespace);
            ok = self.eat(TColon);
        }

        // Parse the value
        let value_start = self.index;
        loop {
            match self.current().kind {
                TEndOfFile | TSemicolon | TCloseBrace => break,
                _ => self.parse_component_value(),
            }
        }

        // Stop now if this is not a valid declaration
        if !ok {
            if key_is_ident {
                let end = key_range.end();
                if end > self.prev_error.start {
                    self.prev_error.start = end;
                    let mut data = self.tracker.msg_data(Range { loc: Loc { start: end }, len: 0 }, "Expected \":\"");
                    if let Some(loc) = &mut data.location {
                        loc.suggestion = ":".to_string();
                    }
                    self.log.add_msg_id(MSG_ID_CSS_CSS_SYNTAX_ERROR, Msg { kind: Warning, data, ..Default::default() });
                }
            }

            let tokens = self.convert_tokens(key_start..self.index);
            return Rule {
                loc: key_range.loc,
                data: R::RBadDeclaration(self.alloc.new_box(RBadDeclaration { tokens })),
            };
        }

        let key_token = self.tokens[key_start];
        let raw_key_bytes = decoded_token_bytes(self.alloc, key_token, self.contents);
        let key_text = bytes_to_arena_str(self.alloc, raw_key_bytes);
        let mut value_end = self.index;
        let verbatim_whitespace = key_text.starts_with("--");

        // Remove trailing "!important"
        let mut important = false;
        let mut i = value_end as isize - value_start as isize - 1;
        if i >= 0 && self.tokens[value_start + i as usize].kind == TWhitespace {
            i -= 1;
        }
        if i >= 0
            && self.tokens[value_start + i as usize].kind == TIdent
            && equal_fold(
                bytes_to_arena_str(
                    self.alloc,
                    decoded_token_bytes(self.alloc, self.tokens[value_start + i as usize], self.contents),
                ),
                "important",
            )
        {
            i -= 1;
            if i >= 0 && self.tokens[value_start + i as usize].kind == TWhitespace {
                i -= 1;
            }
            if i >= 0 && self.tokens[value_start + i as usize].kind == TDelimExclamation {
                value_end = value_start + i as usize;
                important = true;
            }
        }

        let (mut result, _) = self.convert_tokens_helper(
            value_start..value_end,
            TEndOfFile,
            ConvertTokensOpts {
                allow_imports: true,

                // CSS variables require verbatim whitespace for correctness
                verbatim_whitespace,
                ..Default::default()
            },
        );

        // Insert or remove whitespace before the first token
        if !verbatim_whitespace && !result.is_empty() {
            if self.options.minify_whitespace {
                result[0].whitespace &= !WHITESPACE_BEFORE;
            } else {
                result[0].whitespace |= WHITESPACE_BEFORE;
            }
        }

        let lower_key_text = to_lower(key_text);
        let key = known_declaration(&lower_key_text).unwrap_or(DUnknown);

        // Attempt to point out trivial typos
        if key == DUnknown {
            if let Some(corrected) = maybe_correct_declaration_typo(&lower_key_text) {
                let mut data = self.tracker.msg_data(
                    key_token.range,
                    format!("{} is not a known CSS property", strconv::quote(raw_key_bytes)),
                );
                if let Some(loc) = &mut data.location {
                    loc.suggestion = corrected.to_string();
                }
                self.log.add_msg_id(
                    MSG_ID_CSS_UNSUPPORTED_CSS_PROPERTY,
                    Msg {
                        kind: Warning,
                        data,
                        notes: vec![MsgData {
                            text: format!("Did you mean {} instead?", strconv::quote_str(corrected)),
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                );
            }
        }

        Rule {
            loc: key_range.loc,
            data: R::RDeclaration(self.alloc.new_box(RDeclaration {
                key,
                key_text,
                key_range: key_token.range,
                value: result,
                important,
            })),
        }
    }

    pub(crate) fn parse_component_value(&mut self) {
        match self.current().kind {
            TFunction => self.parse_block(TFunction, TCloseParen),

            TOpenParen => self.parse_block(TOpenParen, TCloseParen),

            TOpenBrace => self.parse_block(TOpenBrace, TCloseBrace),

            TOpenBracket => self.parse_block(TOpenBracket, TCloseBracket),

            TEndOfFile => self.unexpected(),

            _ => self.advance(),
        }
    }

    fn parse_block(&mut self, open: T, close: T) {
        let current = self.current();
        let matching_start = current.range.end() - 1;
        if self.expect(open) {
            while !self.eat(close) {
                if self.peek(TEndOfFile) {
                    self.expect_with_matching_loc(close, Loc { start: matching_start });
                    return;
                }

                self.parse_component_value();
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
struct RuleContext {
    is_top_level: bool,
    parse_selectors: bool,
}

#[derive(Clone, Copy, Default)]
struct ListOfDeclarationsOpts<'c> {
    composes_context: Option<&'c ComposesContext>,
    can_inline_no_op_nesting: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum AtRuleKind {
    #[default]
    Unknown,
    Declarations,
    InheritContext,
    QualifiedOrEmpty,
    Empty,
}

fn special_at_rule(lower_at_token: &str) -> AtRuleKind {
    match lower_at_token {
        "media" | "supports" => AtRuleKind::InheritContext,

        "font-face" | "page" => AtRuleKind::Declarations,

        // These go inside "@page": https://www.w3.org/TR/css-page-3/#syntax-page-selector
        "bottom-center"
        | "bottom-left-corner"
        | "bottom-left"
        | "bottom-right-corner"
        | "bottom-right"
        | "left-bottom"
        | "left-middle"
        | "left-top"
        | "right-bottom"
        | "right-middle"
        | "right-top"
        | "top-center"
        | "top-left-corner"
        | "top-left"
        | "top-right-corner"
        | "top-right" => AtRuleKind::Declarations,

        // These properties are very deprecated and appear to only be useful for
        // mobile versions of internet explorer (which may no longer exist?), but
        // they are used by the https://ant.design/ design system so we recognize
        // them to avoid the warning.
        //
        //   Documentation: https://developer.mozilla.org/en-US/docs/Web/CSS/@viewport
        //   Discussion: https://github.com/w3c/csswg-drafts/issues/4766
        //
        "viewport" | "-ms-viewport" => AtRuleKind::Declarations,

        // This feature has been removed from the web because it's actively harmful.
        // However, there is one exception where "@-moz-document url-prefix() {" is
        // accepted by Firefox to basically be an "if Firefox" conditional rule.
        //
        //   Documentation: https://developer.mozilla.org/en-US/docs/Web/CSS/@document
        //   Discussion: https://bugzilla.mozilla.org/show_bug.cgi?id=1035091
        //
        "document" | "-moz-document" => AtRuleKind::InheritContext,

        // This is a new feature that changes how the CSS rule cascade works. It can
        // end in either a "{}" block or a ";" rule terminator so we need this special
        // case to support both.
        //
        //   Documentation: https://developer.mozilla.org/en-US/docs/Web/CSS/@layer
        //   Motivation: https://developer.chrome.com/blog/cascade-layers/
        //
        "layer" => AtRuleKind::QualifiedOrEmpty,

        // Reference: https://drafts.csswg.org/css-cascade-6/#scoped-styles
        "scope" => AtRuleKind::InheritContext,

        // Reference: https://drafts.csswg.org/css-fonts-4/#font-palette-values
        "font-palette-values" => AtRuleKind::Declarations,

        // Documentation: https://developer.mozilla.org/en-US/docs/Web/CSS/@counter-style
        // Reference: https://drafts.csswg.org/css-counter-styles/#the-counter-style-rule
        "counter-style" => AtRuleKind::Declarations,

        // Documentation: https://developer.mozilla.org/en-US/docs/Web/CSS/@font-feature-values
        // Reference: https://drafts.csswg.org/css-fonts/#font-feature-values
        "font-feature-values"
        | "annotation"
        | "character-variant"
        | "historical-forms"
        | "ornaments"
        | "styleset"
        | "stylistic"
        | "swash" => AtRuleKind::Declarations,

        // Container Queries
        // Reference: https://drafts.csswg.org/css-contain-3/#container-rule
        "container" => AtRuleKind::InheritContext,

        // Defining before-change style: the @starting-style rule
        // Reference: https://drafts.csswg.org/css-transitions-2/#defining-before-change-style-the-starting-style-rule
        "starting-style" => AtRuleKind::InheritContext,

        // Anchor Positioning
        // Reference: https://drafts.csswg.org/css-anchor-position-1/#at-ruledef-position-try
        "position-try" => AtRuleKind::Declarations,

        // @view-transition
        // Reference: https://drafts.csswg.org/css-view-transitions-2/#view-transition-rule
        "view-transition" => AtRuleKind::Declarations,

        _ => AtRuleKind::Unknown,
    }
}

fn at_known_rule_can_be_removed_if_empty(at_token: &str) -> bool {
    matches!(
        at_token,
        "media"
            | "supports"
            | "font-face"
            | "page"
            // https://www.w3.org/TR/css-page-3/#syntax-page-selector
            | "bottom-center"
            | "bottom-left-corner"
            | "bottom-left"
            | "bottom-right-corner"
            | "bottom-right"
            | "left-bottom"
            | "left-middle"
            | "left-top"
            | "right-bottom"
            | "right-middle"
            | "right-top"
            | "top-center"
            | "top-left-corner"
            | "top-left"
            | "top-right-corner"
            | "top-right"
            // https://drafts.csswg.org/css-cascade-6/#scoped-styles
            | "scope"
            // https://drafts.csswg.org/css-fonts-4/#font-palette-values
            | "font-palette-values"
            // https://drafts.csswg.org/css-contain-3/#container-rule
            | "container"
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum AtRuleValidity {
    #[default]
    Invalid,
    Valid,
    InvalidAfter,
}

#[derive(Clone, Copy, Default)]
struct AtRuleContext {
    after_loc: Loc,
    charset_validity: AtRuleValidity,
    import_validity: AtRuleValidity,
    can_inline_no_op_nesting: bool,
    is_declaration_list: bool,
    is_top_level: bool,
}

#[derive(Clone, Copy, Default)]
struct ConvertTokensOpts {
    allow_imports: bool,
    verbatim_whitespace: bool,
    is_inside_calc_function: bool,
}

#[derive(Clone, Copy, Default)]
struct ParseQualifiedRuleOpts {
    is_already_invalid: bool,
    is_top_level: bool,
    is_declaration_context: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EndOfRuleScan {
    Unknown,
    Semicolon,
    OpenBrace,
}

struct RuleEntry<'r, 'a> {
    data: &'r R<'a>,
    call_counter: u32,
}

struct HashEntry<'r, 'a> {
    rules: StdVec<RuleEntry<'r, 'a>>,
}

struct CallEntry<'r> {
    import_records: &'r [ImportRecord],
    source_index: u32,
}

/// Note: In Go, `DeadRuleRemover` stores aliases to `css_ast.R` interfaces while
/// mutating rule slices in place. Under Rust's single-owner AST model,
/// `DeadRuleRemover` borrows immutable rule slices across calls (`find_live_rules`)
/// so the linker can deduplicate across files without cloning or `unsafe`.
pub struct DeadRuleRemover<'r, 'a> {
    entries: HashMap<u32, HashEntry<'r, 'a>>,
    calls: StdVec<CallEntry<'r>>,
    symbols: Option<&'r SymbolMap<'a>>,
}

pub fn make_dead_rule_mangler<'r, 'a>(symbols: Option<&'r SymbolMap<'a>>) -> DeadRuleRemover<'r, 'a> {
    DeadRuleRemover { entries: HashMap::new(), calls: StdVec::new(), symbols }
}

impl<'r, 'a> DeadRuleRemover<'r, 'a> {
    /// Returns a boolean mask (in original order) indicating which rules survive
    /// dead-selector and back-to-front duplicate removal.
    pub fn find_live_rules(
        &mut self,
        source_index: u32,
        rules: &'r [Rule<'a>],
        import_records: &'r [ImportRecord],
    ) -> StdVec<bool> {
        // The caller may call this function multiple times, each with a different
        // set of import records. Remember each set of import records for equality
        // checks later.
        let call_counter = self.calls.len() as u32;
        self.calls.push(CallEntry { import_records, source_index });

        // Remove duplicate rules, scanning from the back so we keep the last
        // duplicate. Note that the linker calls this, so we do not want to do
        // anything that modifies the rules themselves. One reason is that ASTs
        // are immutable at the linking stage. Another reason is that merging
        // CSS ASTs from separate files will mess up source maps because a single
        // AST cannot simultaneously represent offsets from multiple files.
        let mut keep = vec![false; rules.len()];
        'skip_rule: for i in (0..rules.len()).rev() {
            let rule = &rules[i];

            // Remove rules with selectors that don't apply to anything (e.g. ":is()")
            if let R::RSelector(r) = &rule.data {
                if all_selectors_are_dead(&r.selectors) {
                    continue 'skip_rule;
                }
            }

            // For duplicate rules, omit all but the last copy
            if let Some(hash) = rule.data.hash() {
                let entry = self.entries.entry(hash).or_insert_with(|| HashEntry { rules: StdVec::new() });
                for current in &entry.rules {
                    // If this rule was from another file, then pass along both arrays
                    // of import records so that the equality check for "url()" tokens
                    // can use them to check for equality.
                    let cross_file;
                    let check = if current.call_counter != call_counter {
                        let call = &self.calls[current.call_counter as usize];
                        cross_file = CrossFileEqualityCheck {
                            import_records_a: import_records,
                            import_records_b: call.import_records,
                            symbols: self.symbols,
                            source_index_a: source_index,
                            source_index_b: call.source_index,
                        };
                        Some(&cross_file)
                    } else {
                        None
                    };

                    if rule.data.equal(current.data, check) {
                        continue 'skip_rule;
                    }
                }
                entry.rules.push(RuleEntry { data: &rule.data, call_counter });
            }

            keep[i] = true;
        }

        keep
    }
}

fn remove_dead_rules_in_place<'a>(
    alloc: Alloc<'a>,
    symbols: Option<&SymbolMap<'a>>,
    source_index: u32,
    rules: Vec<'a, Rule<'a>>,
    import_records: &[ImportRecord],
) -> Vec<'a, Rule<'a>> {
    let keep = {
        let mut remover = make_dead_rule_mangler(symbols);
        remover.find_live_rules(source_index, &rules, import_records)
    };
    let mut out = alloc.vec_with_capacity(rules.len());
    for (rule, keep) in rules.into_iter().zip(keep) {
        if keep {
            out.push(alloc, rule);
        }
    }
    out
}

fn contains_dead_selectors(selectors: &[CompoundSelector<'_>]) -> bool {
    for sel in selectors {
        for ss in &sel.subclass_selectors {
            if let SS::SSPseudoClassWithSelectorList(pseudo) = &ss.data {
                if pseudo.selectors.is_empty() && (pseudo.kind == PseudoClassIs || pseudo.kind == PseudoClassWhere) {
                    // ":is()" and ":where()" never match anything when empty
                    return true;
                }
            }
        }
    }
    false
}

fn all_selectors_are_dead(selectors: &[ComplexSelector<'_>]) -> bool {
    for sel in selectors {
        if !contains_dead_selectors(&sel.selectors) {
            return false;
        }
    }
    true
}

// Reference: https://developer.mozilla.org/en-US/docs/Web/HTML/Element
fn is_non_deprecated_element_supported_by_ie7(name: &str) -> bool {
    matches!(
        name,
        "a" | "abbr"
            | "address"
            | "area"
            | "b"
            | "base"
            | "blockquote"
            | "body"
            | "br"
            | "button"
            | "caption"
            | "cite"
            | "code"
            | "col"
            | "colgroup"
            | "dd"
            | "del"
            | "dfn"
            | "div"
            | "dl"
            | "dt"
            | "em"
            | "embed"
            | "fieldset"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "head"
            | "hr"
            | "html"
            | "i"
            | "iframe"
            | "img"
            | "input"
            | "ins"
            | "kbd"
            | "label"
            | "legend"
            | "li"
            | "link"
            | "map"
            | "menu"
            | "meta"
            | "noscript"
            | "object"
            | "ol"
            | "optgroup"
            | "option"
            | "p"
            | "param"
            | "pre"
            | "q"
            | "ruby"
            | "s"
            | "samp"
            | "script"
            | "select"
            | "small"
            | "span"
            | "strong"
            | "style"
            | "sub"
            | "sup"
            | "table"
            | "tbody"
            | "td"
            | "textarea"
            | "tfoot"
            | "th"
            | "thead"
            | "title"
            | "tr"
            | "u"
            | "ul"
            | "var"
    )
}

// This only returns true if all of these selectors are considered "safe" which
// means that they are very likely to work in any browser a user might reasonably
// be using. We do NOT want to merge adjacent qualified rules with the same body
// if any of the selectors are unsafe, since then browsers which don't support
// that particular feature would ignore the entire merged qualified rule:
//
//	Input:
//	  a { color: red }
//	  b { color: red }
//	  input::-moz-placeholder { color: red }
//
//	Valid output:
//	  a, b { color: red }
//	  input::-moz-placeholder { color: red }
//
//	Invalid output:
//	  a, b, input::-moz-placeholder { color: red }
//
// This considers IE 7 and above to be a browser that a user could possibly use.
// Versions of IE less than 6 are not considered.
fn is_safe_selectors(complex_selectors: &[ComplexSelector<'_>]) -> bool {
    for complex in complex_selectors {
        for compound in &complex.selectors {
            if !compound.nesting_selector_locs.is_empty() {
                // Bail because this is an extension: https://drafts.csswg.org/css-nesting-1/
                return false;
            }

            if compound.combinator.byte != 0 {
                // "Before Internet Explorer 10, the combinator only works in standards mode"
                // Reference: https://developer.mozilla.org/en-US/docs/Web/CSS/CSS_Selectors
                return false;
            }

            if let Some(type_selector) = &compound.type_selector {
                if type_selector.namespace_prefix.is_some() {
                    // Bail if we hit a namespace, which doesn't work in IE before version 9
                    // Reference: https://developer.mozilla.org/en-US/docs/Web/CSS/Type_selectors
                    return false;
                }

                if type_selector.name.kind == TIdent
                    && !is_non_deprecated_element_supported_by_ie7(type_selector.name.text)
                {
                    // Bail if this element is either deprecated or not supported in IE 7
                    return false;
                }
            }

            for ss in &compound.subclass_selectors {
                match &ss.data {
                    SS::SSAttribute(s) => {
                        if s.matcher_modifier != 0 {
                            // Bail if we hit a case modifier, which doesn't work in IE at all
                            // Reference: https://developer.mozilla.org/en-US/docs/Web/CSS/Attribute_selectors
                            return false;
                        }
                    }

                    SS::SSPseudoClass(s) => {
                        // Bail if this pseudo class doesn't match a hard-coded list that's
                        // known to work everywhere. For example, ":focus" doesn't work in IE 7.
                        // Reference: https://developer.mozilla.org/en-US/docs/Web/CSS/Pseudo-classes
                        if s.args.is_none()
                            && !s.is_element
                            && matches!(s.name, "active" | "first-child" | "hover" | "link" | "visited")
                        {
                            continue;
                        }
                        return false;
                    }

                    SS::SSPseudoClassWithSelectorList(_) => {
                        // These definitely don't work in IE 7
                        return false;
                    }

                    _ => {}
                }
            }
        }
    }
    true
}

fn shift_dot<'a>(alloc: Alloc<'a>, mut text: &[u8], dot_offset: isize) -> Option<&'a [u8]> {
    // This doesn't handle numbers with exponents
    if text.contains(&b'e') || text.contains(&b'E') {
        return None;
    }

    // Handle a leading sign
    let mut sign: &[u8] = b"";
    if !text.is_empty() && (text[0] == b'-' || text[0] == b'+') {
        sign = &text[..1];
        text = &text[1..];
    }

    // Remove the dot
    let mut digits = StdVec::with_capacity(text.len());
    let mut dot = if let Some(pos) = text.iter().position(|&b| b == b'.') {
        digits.extend_from_slice(&text[..pos]);
        digits.extend_from_slice(&text[pos + 1..]);
        pos as isize
    } else {
        digits.extend_from_slice(text);
        text.len() as isize
    };

    // Move the dot
    dot += dot_offset;

    // Remove any leading zeros before the dot
    let mut start = 0usize;
    while start < digits.len() && dot > 0 && digits[start] == b'0' {
        start += 1;
        dot -= 1;
    }
    let mut digits = &digits[start..];

    // Remove any trailing zeros after the dot
    while !digits.is_empty() && (digits.len() as isize) > dot && digits[digits.len() - 1] == b'0' {
        digits = &digits[..digits.len() - 1];
    }

    // Does this number have no fractional component?
    if dot >= digits.len() as isize {
        let trailing_zeros = (dot - digits.len() as isize) as usize;
        let mut out = StdVec::with_capacity(sign.len() + digits.len() + trailing_zeros);
        out.extend_from_slice(sign);
        out.extend_from_slice(digits);
        out.resize(out.len() + trailing_zeros, b'0');
        return Some(alloc.slice(&out));
    }

    // Potentially add leading zeros
    let leading_zeros = if dot < 0 {
        let z = (-dot) as usize;
        dot = 0;
        z
    } else {
        0
    };

    // Insert the dot again
    let dot = dot as usize;
    let mut out = StdVec::with_capacity(sign.len() + leading_zeros + digits.len() + 1);
    out.extend_from_slice(sign);
    out.extend_from_slice(&digits[..dot]);
    out.push(b'.');
    out.resize(out.len() + leading_zeros, b'0');
    out.extend_from_slice(&digits[dot..]);
    Some(alloc.slice(&out))
}

fn mangle_dimension<'a>(alloc: Alloc<'a>, value: &'a [u8], unit: &'a [u8]) -> Option<(&'a [u8], &'a [u8])> {
    const MS_LEN: usize = 2;
    const S_LEN: usize = 1;

    // Mangle times: https://developer.mozilla.org/en-US/docs/Web/CSS/time
    let unit_str = std::str::from_utf8(unit).ok();
    if unit_str.is_some_and(|u| equal_fold(u, "ms")) {
        if let Some(shifted) = shift_dot(alloc, value, -3) {
            if shifted.len() + S_LEN < value.len() + MS_LEN {
                // Convert "ms" to "s" if shorter
                return Some((shifted, b"s"));
            }
        }
    }
    if unit_str.is_some_and(|u| equal_fold(u, "s")) {
        if let Some(shifted) = shift_dot(alloc, value, 3) {
            if shifted.len() + MS_LEN < value.len() + S_LEN {
                // Convert "s" to "ms" if shorter
                return Some((shifted, b"ms"));
            }
        }
    }

    None
}

fn mangle_number<'a>(alloc: Alloc<'a>, original: &'a [u8]) -> Option<&'a [u8]> {
    let mut t = original;

    if let Some(dot) = t.iter().position(|&b| b == b'.') {
        // Remove trailing zeros
        while !t.is_empty() && t[t.len() - 1] == b'0' {
            t = &t[..t.len() - 1];
        }

        // Remove the decimal point if it's unnecessary
        if dot + 1 == t.len() {
            t = &t[..dot];
            if t.is_empty() || t == b"+" || t == b"-" {
                let mut out = StdVec::with_capacity(t.len() + 1);
                out.extend_from_slice(t);
                out.push(b'0');
                let out = alloc.slice(&out);
                return (out != original).then_some(out);
            }
        } else {
            // Remove a leading zero
            if t.len() >= 3 && t[0] == b'0' && t[1] == b'.' && t[2].is_ascii_digit() {
                t = &t[1..];
            } else if t.len() >= 4
                && (t[0] == b'+' || t[0] == b'-')
                && t[1] == b'0'
                && t[2] == b'.'
                && t[3].is_ascii_digit()
            {
                let mut out = StdVec::with_capacity(t.len() - 1);
                out.push(t[0]);
                out.extend_from_slice(&t[2..]);
                let out = alloc.slice(&out);
                return (out != original).then_some(out);
            }
        }
    }

    (t != original).then_some(t)
}
