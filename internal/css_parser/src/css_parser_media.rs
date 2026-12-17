//! Port of esbuild's "internal/css_parser/css_parser_media.go".

use arena::{Alloc, Vec};
use compat::MEDIA_RANGE;
use css_ast::{
    MQArbitraryTokens, MQBinary, MQBinaryOp, MQBinaryOpAnd, MQBinaryOpOr, MQCmp, MQCmpEq, MQCmpGe, MQCmpGt, MQCmpLe,
    MQCmpLt, MQCmpNone, MQNot, MQPlainOrBoolean, MQRange, MQType, MQTypeOpNone, MQTypeOpNot, MQTypeOpOnly, MediaQuery,
    Token, MQ, WHITESPACE_AFTER, WHITESPACE_BEFORE,
};
use css_lexer::{
    TCloseParen, TColon, TComma, TDelimEquals, TDelimGreaterThan, TDelimLessThan, TDelimSlash, TDimension, TEndOfFile,
    TFunction, TIdent, TNumber, TOpenParen, TWhitespace, T,
};
use go_std::{strings::equal_fold, utf8::to_string_like_go};
use logger::Loc;

use crate::css_parser::Parser;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaOr {
    WithOr,
    WithoutOr,
}

impl<'a> Parser<'a, '_> {
    // Reference: https://drafts.csswg.org/mediaqueries-4/
    pub(crate) fn parse_media_query_list_until(&mut self, stop: impl Fn(T) -> bool) -> Vec<'a, MediaQuery<'a>> {
        let mut queries = self.alloc.new_vec();
        self.eat(TWhitespace);
        while !self.peek(TEndOfFile) && !stop(self.current().kind) {
            let start = self.index;
            let query = if let Some(query) = self.parse_media_query() {
                query
            } else {
                // If parsing failed, parse an arbitrary sequence of tokens instead
                self.index = start;
                let loc = self.current().range.loc;
                while !self.peek(TEndOfFile) && !stop(self.current().kind) && !self.peek(TComma) {
                    self.parse_component_value();
                }
                let tokens = self.convert_tokens(start..self.index);
                MediaQuery { loc, data: MQ::MQArbitraryTokens(self.alloc.new_box(MQArbitraryTokens { tokens })) }
            };
            queries.push(self.alloc, query);
            self.eat(TWhitespace);
            if !self.eat(TComma) {
                break;
            }
            self.eat(TWhitespace);
        }
        queries
    }

    fn parse_media_query(&mut self) -> Option<MediaQuery<'a>> {
        let loc = self.current().range.loc;

        // Check for a media condition first
        if self.looks_like_media_condition() {
            return self.parse_media_condition(MediaOr::WithOr);
        }

        // Parse the media type and potentially the leading "not" or "only" keyword
        if !self.peek(TIdent) {
            self.expect(TIdent);
            return None;
        }
        let mut media_type = self.decoded_bytes();
        let mut keyword = to_string_like_go(media_type);
        let mut op = MQTypeOpNone;
        if equal_fold(&keyword, "not") {
            op = MQTypeOpNot;
        } else if equal_fold(&keyword, "only") {
            op = MQTypeOpOnly;
        }
        if op != MQTypeOpNone {
            self.advance();
            self.eat(TWhitespace);
            if !self.peek(TIdent) {
                self.expect(TIdent);
                return None;
            }
            media_type = self.decoded_bytes();
            keyword = to_string_like_go(media_type);
        }

        // The <media-type> production does not include the keywords "only", "not", "and", "or", and "layer".
        if equal_fold(&keyword, "only")
            || equal_fold(&keyword, "not")
            || equal_fold(&keyword, "and")
            || equal_fold(&keyword, "or")
            || equal_fold(&keyword, "layer")
        {
            self.unexpected();
            return None;
        }
        self.advance();
        self.eat(TWhitespace);

        // Potentially parse a chain of "and" operators
        let mut and_or_null = MediaQuery::default();
        if self.peek(TIdent) && equal_fold(&to_string_like_go(self.decoded_bytes()), "and") {
            self.advance();
            self.eat(TWhitespace);
            and_or_null = self.parse_media_condition(MediaOr::WithoutOr)?;
        }

        Some(MediaQuery { loc, data: MQ::MQType(self.alloc.new_box(MQType { op, r#type: media_type, and_or_null })) })
    }

    fn looks_like_media_condition(&self) -> bool {
        let kind = self.current().kind;
        kind == TOpenParen
            || kind == TFunction
            || (kind == TIdent
                && equal_fold(&to_string_like_go(self.decoded_bytes()), "not")
                && self.next().kind == TWhitespace
                && self.at(self.index + 2).kind == TOpenParen)
    }

    fn parse_media_condition(&mut self, or: MediaOr) -> Option<MediaQuery<'a>> {
        let loc = self.current().range.loc;

        // Handle a leading "not"
        if self.peek(TIdent) && equal_fold(&to_string_like_go(self.decoded_bytes()), "not") {
            self.advance();
            self.eat(TWhitespace);
            let inner = self.parse_media_in_parens()?;
            return Some(self.maybe_simplify_media_not(loc, inner));
        }

        // Parse the first term
        let first = self.parse_media_in_parens()?;
        self.eat(TWhitespace);

        // Potentially parse a chain of "and" or "or" operators
        if self.peek(TIdent) {
            let keyword = &to_string_like_go(self.decoded_bytes());
            if equal_fold(keyword, "and") || (or == MediaOr::WithOr && equal_fold(keyword, "or")) {
                let op = if keyword.len() == 2 { MQBinaryOpOr } else { MQBinaryOpAnd };
                let mut inner = self.append_media_term(self.alloc.new_vec(), first, op);
                loop {
                    self.advance();
                    self.eat(TWhitespace);
                    let next = self.parse_media_in_parens()?;
                    inner = self.append_media_term(inner, next, op);
                    self.eat(TWhitespace);
                    if !self.peek(TIdent) || !equal_fold(&to_string_like_go(self.decoded_bytes()), keyword) {
                        break;
                    }
                }
                return Some(MediaQuery { loc, data: MQ::MQBinary(self.alloc.new_box(MQBinary { op, terms: inner })) });
            }
        }

        Some(first)
    }

    fn append_media_term(
        &self,
        mut inner: Vec<'a, MediaQuery<'a>>,
        term: MediaQuery<'a>,
        op: MQBinaryOp,
    ) -> Vec<'a, MediaQuery<'a>> {
        // "(a and b) and c" => "a and b and c"
        // "(a or b) or c" => "a or b or c"
        if self.options.minify_syntax {
            if let MQ::MQBinary(binary) = term.data {
                if binary.op == op {
                    inner.extend(self.alloc, binary.into_inner().terms);
                    return inner;
                }
                inner.push(self.alloc, MediaQuery { loc: term.loc, data: MQ::MQBinary(binary) });
                return inner;
            }
        }
        inner.push(self.alloc, term);
        inner
    }

    fn parse_media_in_parens(&mut self) -> Option<MediaQuery<'a>> {
        self.eat(TWhitespace);
        let start = self.index;

        // Consume the opening token
        let is_function = self.eat(TFunction);
        if !is_function && !self.expect(TOpenParen) {
            return None;
        }
        self.eat(TWhitespace);

        // Handle a media condition
        if !is_function && self.looks_like_media_condition() {
            let inner = self.parse_media_condition(MediaOr::WithOr)?;
            self.eat(TWhitespace);
            if !self.expect(TCloseParen) {
                return None;
            }
            return Some(inner);
        }

        // Scan over the remaining tokens
        while !self.peek(TCloseParen) && !self.peek(TEndOfFile) {
            self.parse_component_value();
        }
        let end = self.index;
        if !self.expect(TCloseParen) {
            return None;
        }
        let mut tokens = self.convert_tokens(start..end);
        let loc = tokens[0].loc;

        // Potentially pattern-match the tokens inside the parentheses
        if !is_function && tokens.len() == 1 {
            if let Some(children) = tokens[0].children.as_mut() {
                if let Some(term) = parse_plain_or_boolean_media_feature(self.alloc, children) {
                    return Some(MediaQuery { loc, data: MQ::MQPlainOrBoolean(self.alloc.new_box(term)) });
                }
                if let Some(term) = parse_range_media_feature(self.alloc, children) {
                    if self.options.unsupported_css_features.has(MEDIA_RANGE) {
                        let mut terms = self.alloc.new_vec();
                        if term.before_cmp != MQCmpNone {
                            terms.push(
                                self.alloc,
                                lower_media_range(
                                    self.alloc,
                                    term.name_loc,
                                    term.name,
                                    term.before_cmp.reverse(),
                                    term.before,
                                ),
                            );
                        }
                        if term.after_cmp != MQCmpNone {
                            terms.push(
                                self.alloc,
                                lower_media_range(self.alloc, term.name_loc, term.name, term.after_cmp, term.after),
                            );
                        }
                        if terms.len() == 1 {
                            return Some(terms.pop().unwrap());
                        }
                        return Some(MediaQuery {
                            loc,
                            data: MQ::MQBinary(self.alloc.new_box(MQBinary { op: MQBinaryOpAnd, terms })),
                        });
                    }
                    return Some(MediaQuery { loc, data: MQ::MQRange(self.alloc.new_box(term)) });
                }
            }
        }
        Some(MediaQuery { loc, data: MQ::MQArbitraryTokens(self.alloc.new_box(MQArbitraryTokens { tokens })) })
    }

    fn maybe_simplify_media_not(&self, loc: Loc, mut inner: MediaQuery<'a>) -> MediaQuery<'a> {
        if self.options.minify_syntax {
            match &mut inner.data {
                MQ::MQNot(_) => {
                    // "not (not a)" => "a"
                    // "not (not (not a))" => "not a"
                    if let MQ::MQNot(data) = inner.data {
                        return data.into_inner().inner;
                    }
                }

                MQ::MQBinary(data) => {
                    // "not ((not a) and (not b))" => "a or b"
                    // "not ((not a) or (not b))" => "a and b"
                    let data = &mut **data;
                    if data.terms.iter().all(|term| matches!(term.data, MQ::MQNot(_))) {
                        let mut terms = self.alloc.vec_with_capacity(data.terms.len());
                        for term in std::mem::take(&mut data.terms) {
                            if let MQ::MQNot(not) = term.data {
                                terms.push(self.alloc, not.into_inner().inner);
                            }
                        }
                        data.op = if data.op == MQBinaryOpAnd { MQBinaryOpOr } else { MQBinaryOpAnd };
                        data.terms = terms;
                        return inner;
                    }
                }

                MQ::MQRange(data) => {
                    let data = &mut **data;
                    if (data.before_cmp == MQCmpNone && data.after_cmp != MQCmpEq)
                        || (data.after_cmp == MQCmpNone && data.before_cmp != MQCmpEq)
                    {
                        data.before_cmp = data.before_cmp.flip();
                        data.after_cmp = data.after_cmp.flip();
                        return inner;
                    }
                }

                _ => {}
            }
        }
        MediaQuery { loc, data: MQ::MQNot(self.alloc.new_box(MQNot { inner })) }
    }
}

fn lower_media_range<'a>(
    alloc: Alloc<'a>,
    loc: Loc,
    name: &'a [u8],
    cmp: MQCmp,
    value: Vec<'a, Token<'a>>,
) -> MediaQuery<'a> {
    match cmp {
        MQCmpLe => {
            // "foo <= 123" => "max-foo: 123"
            let name = alloc.slice(&[b"max-", name].concat());
            MediaQuery {
                loc,
                data: MQ::MQPlainOrBoolean(alloc.new_box(MQPlainOrBoolean { name, value_or_nil: Some(value) })),
            }
        }

        MQCmpGe => {
            // "foo >= 123" => "min-foo: 123"
            let name = alloc.slice(&[b"min-", name].concat());
            MediaQuery {
                loc,
                data: MQ::MQPlainOrBoolean(alloc.new_box(MQPlainOrBoolean { name, value_or_nil: Some(value) })),
            }
        }

        MQCmpLt => {
            // "foo < 123" => "not (min-foo: 123)"
            let name = alloc.slice(&[b"min-", name].concat());
            MediaQuery {
                loc,
                data: MQ::MQNot(alloc.new_box(MQNot {
                    inner: MediaQuery {
                        loc,
                        data: MQ::MQPlainOrBoolean(alloc.new_box(MQPlainOrBoolean { name, value_or_nil: Some(value) })),
                    },
                })),
            }
        }

        MQCmpGt => {
            // "foo > 123" => "not (max-foo: 123)"
            let name = alloc.slice(&[b"max-", name].concat());
            MediaQuery {
                loc,
                data: MQ::MQNot(alloc.new_box(MQNot {
                    inner: MediaQuery {
                        loc,
                        data: MQ::MQPlainOrBoolean(alloc.new_box(MQPlainOrBoolean { name, value_or_nil: Some(value) })),
                    },
                })),
            }
        }

        _ => {
            // "foo = 123" => "foo: 123"
            MediaQuery {
                loc,
                data: MQ::MQPlainOrBoolean(alloc.new_box(MQPlainOrBoolean { name, value_or_nil: Some(value) })),
            }
        }
    }
}

fn take_token_slice<'a>(alloc: Alloc<'a>, tokens: &mut [Token<'a>]) -> Vec<'a, Token<'a>> {
    let mut result = alloc.vec_with_capacity(tokens.len());
    for token in tokens {
        result.push(alloc, std::mem::take(token));
    }
    result
}

fn parse_plain_or_boolean_media_feature<'a>(
    alloc: Alloc<'a>,
    tokens: &mut [Token<'a>],
) -> Option<MQPlainOrBoolean<'a>> {
    if tokens.len() == 1 && tokens[0].kind == TIdent {
        return Some(MQPlainOrBoolean { name: tokens[0].text, value_or_nil: None });
    }
    if tokens.len() >= 3 && tokens[0].kind == TIdent && tokens[1].kind == TColon {
        let name = tokens[0].text;
        let (value, rest) = scan_media_value(&mut tokens[2..]);
        if rest.is_empty() {
            let value_or_nil = Some(take_token_slice(alloc, value));
            return Some(MQPlainOrBoolean { name, value_or_nil });
        }
    }
    None
}

fn parse_range_media_feature<'a>(alloc: Alloc<'a>, tokens: &mut [Token<'a>]) -> Option<MQRange<'a>> {
    let (first, rest) = scan_media_value(tokens);
    if !first.is_empty() {
        let (first_cmp, rest) = scan_media_comparison(rest);
        if first_cmp != MQCmpNone {
            let (second, rest) = scan_media_value(rest);
            if !second.is_empty() {
                if rest.is_empty() {
                    if let Some((name, name_loc)) = is_single_ident(first) {
                        return Some(MQRange {
                            name,
                            name_loc,
                            after_cmp: first_cmp,
                            after: take_token_slice(alloc, second),
                            ..Default::default()
                        });
                    } else if let Some((name, name_loc)) = is_single_ident(second) {
                        return Some(MQRange {
                            before: take_token_slice(alloc, first),
                            before_cmp: first_cmp,
                            name,
                            name_loc,
                            ..Default::default()
                        });
                    }
                } else if let Some((name, name_loc)) = is_single_ident(second) {
                    let (second_cmp, rest) = scan_media_comparison(rest);
                    if second_cmp != MQCmpNone {
                        let (f, s) = (first_cmp.dir(), second_cmp.dir());
                        if (f < 0 && s < 0) || (f > 0 && s > 0) {
                            let (third, rest) = scan_media_value(rest);
                            if !third.is_empty() && rest.is_empty() {
                                return Some(MQRange {
                                    before: take_token_slice(alloc, first),
                                    before_cmp: first_cmp,
                                    name,
                                    name_loc,
                                    after_cmp: second_cmp,
                                    after: take_token_slice(alloc, third),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

fn is_single_ident<'a>(tokens: &[Token<'a>]) -> Option<(&'a [u8], Loc)> {
    if tokens.len() == 1 && tokens[0].kind == TIdent {
        Some((tokens[0].text, tokens[0].loc))
    } else {
        None
    }
}

fn scan_media_comparison<'a, 'b>(tokens: &'b mut [Token<'a>]) -> (MQCmp, &'b mut [Token<'a>]) {
    if !tokens.is_empty() {
        match tokens[0].kind {
            TDelimEquals => return (MQCmpEq, &mut tokens[1..]),

            TDelimLessThan => {
                // Handle "<=" or "<"
                if tokens.len() >= 2
                    && tokens[1].kind == TDelimEquals
                    && ((tokens[0].whitespace & WHITESPACE_AFTER) | (tokens[1].whitespace & WHITESPACE_BEFORE)).0 == 0
                {
                    return (MQCmpLe, &mut tokens[2..]);
                }
                return (MQCmpLt, &mut tokens[1..]);
            }

            TDelimGreaterThan => {
                // Handle ">=" or ">"
                if tokens.len() >= 2
                    && tokens[1].kind == TDelimEquals
                    && ((tokens[0].whitespace & WHITESPACE_AFTER) | (tokens[1].whitespace & WHITESPACE_BEFORE)).0 == 0
                {
                    return (MQCmpGe, &mut tokens[2..]);
                }
                return (MQCmpGt, &mut tokens[1..]);
            }

            _ => {}
        }
    }

    (MQCmpNone, tokens)
}

fn scan_media_value<'a, 'b>(tokens: &'b mut [Token<'a>]) -> (&'b mut [Token<'a>], &'b mut [Token<'a>]) {
    let mut n = 0;

    if !tokens.is_empty() {
        match tokens[0].kind {
            TDimension | TIdent => n = 1,

            TNumber => {
                // Potentially recognize a ratio which is "<number> / <number>"
                if tokens.len() >= 3 && tokens[1].kind == TDelimSlash && tokens[2].kind == TNumber {
                    n = 3;
                } else {
                    n = 1;
                }
            }

            _ => {}
        }
    }

    // Trim whitespace at the endpoints
    if n > 0 {
        tokens[0].whitespace &= !WHITESPACE_BEFORE;
        tokens[n - 1].whitespace &= !WHITESPACE_AFTER;
    }

    tokens.split_at_mut(n)
}
