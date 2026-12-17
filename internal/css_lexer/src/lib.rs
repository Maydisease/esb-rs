//! Port of esbuild's Go package "internal/css_lexer".
//!
//! The lexer converts a source file to a stream of tokens. Unlike esbuild's
//! JavaScript lexer, this CSS lexer runs to completion before the CSS parser
//! begins, resulting in a single array of all tokens in the file.

use std::borrow::Cow;

use go_std::{go_flags, utf8};
use logger::{LineColumnTracker, Loc, Log, Range, Source, Span};

// Go constants are package-level names (e.g. "css_lexer.TIdent"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "css_lexer::TIdent").
pub use T::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum T {
    #[default]
    TEndOfFile,

    TAtKeyword,
    TUnterminatedString,
    TBadURL,
    TCDC, // "-->"
    TCDO, // "<!--"
    TCloseBrace,
    TCloseBracket,
    TCloseParen,
    TColon,
    TComma,
    TDelim,
    TDelimAmpersand,
    TDelimAsterisk,
    TDelimBar,
    TDelimCaret,
    TDelimDollar,
    TDelimDot,
    TDelimEquals,
    TDelimExclamation,
    TDelimGreaterThan,
    TDelimLessThan,
    TDelimMinus,
    TDelimPlus,
    TDelimSlash,
    TDelimTilde,
    TDimension,
    TFunction,
    THash,
    TIdent,
    TNumber,
    TOpenBrace,
    TOpenBracket,
    TOpenParen,
    TPercentage,
    TSemicolon,
    TString,
    TURL,
    TWhitespace,

    /// This is never something that the lexer generates directly. Instead this is
    /// an esbuild-specific token for global/local names that "TIdent" tokens may
    /// be changed into.
    TSymbol,
}

const TOKEN_TO_STRING: [&str; 40] = [
    "end of file",
    "@-keyword",
    "bad string token",
    "bad URL token",
    "\"-->\"",
    "\"<!--\"",
    "\"}\"",
    "\"]\"",
    "\")\"",
    "\":\"",
    "\",\"",
    "delimiter",
    "\"&\"",
    "\"*\"",
    "\"|\"",
    "\"^\"",
    "\"$\"",
    "\".\"",
    "\"=\"",
    "\"!\"",
    "\">\"",
    "\"<\"",
    "\"-\"",
    "\"+\"",
    "\"/\"",
    "\"~\"",
    "dimension",
    "function token",
    "hash token",
    "identifier",
    "number",
    "\"{\"",
    "\"[\"",
    "\"(\"",
    "percentage",
    "\";\"",
    "string token",
    "URL token",
    "whitespace",
    "identifier",
];

impl T {
    pub fn string(self) -> &'static str {
        TOKEN_TO_STRING[self as usize]
    }

    pub fn is_numeric(self) -> bool {
        self == TNumber || self == TPercentage || self == TDimension
    }
}

go_flags! {
    pub struct TokenFlags(u8);

    const IS_ID = 1 << 0;
    const DID_WARN_ABOUT_SINGLE_LINE_COMMENT = 1 << 1;
}

/// This token struct is designed to be memory-efficient. It just references a
/// range in the input file instead of directly containing the substring of text
/// since a range takes up less memory than a string.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Token {
    pub range: Range,      // 8 bytes
    pub unit_offset: u16,  // 2 bytes
    pub kind: T,           // 1 byte
    pub flags: TokenFlags, // 1 byte
}

impl Token {
    /// The result borrows from the file contents unless the token contains an
    /// escape sequence. Like the file contents, it isn't necessarily valid UTF-8.
    pub fn decoded_text<'a>(&self, contents: &'a [u8]) -> Cow<'a, [u8]> {
        let raw = &contents[self.range.loc.start as usize..self.range.end() as usize];

        match self.kind {
            TIdent | TDimension => decode_escapes_in_token(raw),

            TAtKeyword | THash => decode_escapes_in_token(&raw[1..]),

            TFunction => decode_escapes_in_token(&raw[..raw.len() - 1]),

            TString => decode_escapes_in_token(&raw[1..raw.len() - 1]),

            TURL => {
                let mut start = 4;
                let mut end = raw.len();

                // Note: URL tokens with syntax errors may not have a trailing ")"
                if raw[end - 1] == b')' {
                    end -= 1;
                }

                // Trim leading and trailing whitespace
                while start < end && is_whitespace_byte(raw[start]) {
                    start += 1;
                }
                while start < end && is_whitespace_byte(raw[end - 1]) {
                    end -= 1;
                }

                decode_escapes_in_token(&raw[start..end])
            }

            _ => Cow::Borrowed(raw),
        }
    }
}

struct Lexer<'a> {
    options: Options,
    log: &'a Log,
    source: &'a Source,
    contents: &'a [u8],
    all_comments: Vec<Range>,
    legal_comments_before: Vec<Comment>,
    source_mapping_url: Span,
    tracker: LineColumnTracker,
    approximate_newline_count: usize,
    current: usize,
    old_single_line_comment_end: Loc,

    // This is "None" at the end of the file (the Go code uses -1 for that)
    code_point: Option<char>,
    token: Token,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Comment {
    /// Like the file contents, this isn't necessarily valid UTF-8
    pub text: Vec<u8>,
    pub loc: Loc,
    pub token_index_after: u32,
}

#[derive(Clone, Default, Debug)]
pub struct TokenizeResult {
    pub tokens: Vec<Token>,
    pub all_comments: Vec<Range>,
    pub legal_comments: Vec<Comment>,
    pub source_map_comment: Span,
    pub approximate_line_count: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Options {
    pub record_all_comments: bool,
}

pub fn tokenize(log: &Log, source: &Source, options: Options) -> TokenizeResult {
    let mut lexer = Lexer {
        options,
        log,
        source,
        contents: &source.contents,
        all_comments: Vec::new(),
        legal_comments_before: Vec::new(),
        source_mapping_url: Span::default(),
        tracker: logger::make_line_column_tracker(Some(source)),
        approximate_newline_count: 0,
        current: 0,
        old_single_line_comment_end: Loc::default(),
        code_point: None,
        token: Token::default(),
    };
    lexer.step();

    // The U+FEFF character is usually a zero-width non-breaking space. However,
    // when it's used at the start of a text stream it is called a BOM (byte order
    // mark) instead and indicates that the text stream is UTF-8 encoded. This is
    // problematic for us because CSS does not treat U+FEFF as whitespace. Only
    // " \t\r\n\f" characters are treated as whitespace. Skip over the BOM if it
    // is present so it doesn't cause us trouble when we try to parse it.
    if lexer.code_point == Some('\u{FEFF}') {
        lexer.step();
    }

    lexer.next();
    let mut tokens: Vec<Token> = Vec::new();
    let mut legal_comments: Vec<Comment> = Vec::new();
    while lexer.token.kind != TEndOfFile {
        for mut comment in lexer.legal_comments_before.drain(..) {
            comment.token_index_after = tokens.len() as u32;
            legal_comments.push(comment);
        }
        tokens.push(lexer.token);
        lexer.next();
    }
    for mut comment in lexer.legal_comments_before.drain(..) {
        comment.token_index_after = tokens.len() as u32;
        legal_comments.push(comment);
    }
    TokenizeResult {
        tokens,
        all_comments: lexer.all_comments,
        legal_comments,
        approximate_line_count: lexer.approximate_newline_count as i32 + 1,
        source_map_comment: lexer.source_mapping_url,
    }
}

impl<'a> Lexer<'a> {
    #[inline]
    fn step(&mut self) {
        let (code_point, width) = utf8::decode_rune(&self.contents[self.current..]);

        // Use "None" to indicate the end of the file
        let code_point = if width == 0 { None } else { Some(code_point) };

        // Track the approximate number of newlines in the file so we can preallocate
        // the line offset table in the printer for source maps. The line offset table
        // is the #1 highest allocation in the heap profile, so this is worth doing.
        // This count is approximate because it handles "\n" and "\r\n" (the common
        // cases) but not "\r" or "\u2028" or "\u2029". Getting this wrong is harmless
        // because it's only a preallocation. The array will just grow if it's too small.
        if code_point == Some('\n') {
            self.approximate_newline_count += 1;
        }

        self.code_point = code_point;
        self.token.range.len = self.current as i32 - self.token.range.loc.start;
        self.current += width;
    }

    fn next(&mut self) {
        // Reference: https://www.w3.org/TR/css-syntax-3/

        loop {
            self.token =
                Token { range: Range { loc: Loc { start: self.token.range.end() }, len: 0 }, ..Default::default() };

            match self.code_point {
                None => self.token.kind = TEndOfFile,

                Some('/') => {
                    self.step();
                    match self.code_point {
                        Some('*') => {
                            self.step();
                            self.consume_to_end_of_multi_line_comment(self.token.range);
                            continue;
                        }
                        Some('/') => {
                            // Warn when people use "//" comments, which are invalid in CSS
                            let loc = self.token.range.loc;
                            if loc.start >= self.old_single_line_comment_end.start {
                                let contents = self.contents;
                                let mut end = self.current;
                                while end < contents.len() && !is_newline_byte(contents[end]) {
                                    end += 1;
                                }
                                self.log.add_id(
                                    logger::MSG_ID_CSS_JS_COMMENT_IN_CSS,
                                    logger::Warning,
                                    Some(&mut self.tracker),
                                    Range { loc, len: 2 },
                                    "Comments in CSS use \"/* ... */\" instead of \"//\"",
                                );
                                self.old_single_line_comment_end.start = end as i32;
                                self.token.flags |= DID_WARN_ABOUT_SINGLE_LINE_COMMENT;
                            }
                        }
                        _ => {}
                    }
                    self.token.kind = TDelimSlash;
                }

                Some(' ' | '\t' | '\n' | '\r' | '\x0C') => {
                    self.step();
                    loop {
                        if is_whitespace(self.code_point) {
                            self.step();
                        } else if self.code_point == Some('/')
                            && self.current < self.contents.len()
                            && self.contents[self.current] == b'*'
                        {
                            let start_range = Range { loc: Loc { start: self.token.range.end() }, len: 2 };
                            self.step();
                            self.step();
                            self.consume_to_end_of_multi_line_comment(start_range);
                        } else {
                            break;
                        }
                    }
                    self.token.kind = TWhitespace;
                }

                Some('"' | '\'') => self.token.kind = self.consume_string(),

                Some('#') => {
                    self.step();
                    if is_name_continue_or_eof(self.code_point) || self.is_valid_escape() {
                        self.token.kind = THash;
                        if self.would_start_identifier() {
                            self.token.flags |= IS_ID;
                        }
                        self.consume_name();
                    } else {
                        self.token.kind = TDelim;
                    }
                }

                Some('(') => {
                    self.step();
                    self.token.kind = TOpenParen;
                }

                Some(')') => {
                    self.step();
                    self.token.kind = TCloseParen;
                }

                Some('[') => {
                    self.step();
                    self.token.kind = TOpenBracket;
                }

                Some(']') => {
                    self.step();
                    self.token.kind = TCloseBracket;
                }

                Some('{') => {
                    self.step();
                    self.token.kind = TOpenBrace;
                }

                Some('}') => {
                    self.step();
                    self.token.kind = TCloseBrace;
                }

                Some(',') => {
                    self.step();
                    self.token.kind = TComma;
                }

                Some(':') => {
                    self.step();
                    self.token.kind = TColon;
                }

                Some(';') => {
                    self.step();
                    self.token.kind = TSemicolon;
                }

                Some('+') => {
                    if self.would_start_number() {
                        self.token.kind = self.consume_numeric();
                    } else {
                        self.step();
                        self.token.kind = TDelimPlus;
                    }
                }

                Some('.') => {
                    if self.would_start_number() {
                        self.token.kind = self.consume_numeric();
                    } else {
                        self.step();
                        self.token.kind = TDelimDot;
                    }
                }

                Some('-') => {
                    if self.would_start_number() {
                        self.token.kind = self.consume_numeric();
                    } else if self.contents[self.current..].starts_with(b"->") {
                        self.step();
                        self.step();
                        self.step();
                        self.token.kind = TCDC;
                    } else if self.would_start_identifier() {
                        self.token.kind = self.consume_ident_like();
                    } else {
                        self.step();
                        self.token.kind = TDelimMinus;
                    }
                }

                Some('<') => {
                    if self.contents[self.current..].starts_with(b"!--") {
                        self.step();
                        self.step();
                        self.step();
                        self.step();
                        self.token.kind = TCDO;
                    } else {
                        self.step();
                        self.token.kind = TDelimLessThan;
                    }
                }

                Some('@') => {
                    self.step();
                    if self.would_start_identifier() {
                        self.consume_name();
                        self.token.kind = TAtKeyword;
                    } else {
                        self.token.kind = TDelim;
                    }
                }

                Some('\\') => {
                    if self.is_valid_escape() {
                        self.token.kind = self.consume_ident_like();
                    } else {
                        self.step();
                        self.log.add_error(Some(&mut self.tracker), self.token.range, "Invalid escape");
                        self.token.kind = TDelim;
                    }
                }

                Some('0'..='9') => self.token.kind = self.consume_numeric(),

                Some('>') => {
                    self.step();
                    self.token.kind = TDelimGreaterThan;
                }

                Some('~') => {
                    self.step();
                    self.token.kind = TDelimTilde;
                }

                Some('&') => {
                    self.step();
                    self.token.kind = TDelimAmpersand;
                }

                Some('*') => {
                    self.step();
                    self.token.kind = TDelimAsterisk;
                }

                Some('|') => {
                    self.step();
                    self.token.kind = TDelimBar;
                }

                Some('!') => {
                    self.step();
                    self.token.kind = TDelimExclamation;
                }

                Some('=') => {
                    self.step();
                    self.token.kind = TDelimEquals;
                }

                Some('^') => {
                    self.step();
                    self.token.kind = TDelimCaret;
                }

                Some('$') => {
                    self.step();
                    self.token.kind = TDelimDollar;
                }

                Some(c) => {
                    if is_name_start(c) {
                        self.token.kind = self.consume_ident_like();
                    } else {
                        self.step();
                        self.token.kind = TDelim;
                    }
                }
            }

            return;
        }
    }

    fn consume_to_end_of_multi_line_comment(&mut self, start_range: Range) {
        let mut start_of_source_mapping_url = 0;
        let mut is_legal_comment = false;

        match self.code_point {
            Some('#' | '@') => {
                // Keep track of the contents of the "sourceMappingURL=" comment
                if self.contents[self.current..].starts_with(b" sourceMappingURL=") {
                    start_of_source_mapping_url = self.current + " sourceMappingURL=".len();
                }
            }

            Some('!') => {
                // Remember if this is a legal comment
                is_legal_comment = true;
            }

            _ => {}
        }

        loop {
            match self.code_point {
                Some('*') => {
                    let end_of_source_mapping_url = self.current - 1;
                    self.step();
                    if self.code_point == Some('/') {
                        let comment_end = self.current;
                        self.step();

                        // Record the source mapping URL
                        if start_of_source_mapping_url != 0 {
                            let mut r = Range { loc: Loc { start: start_of_source_mapping_url as i32 }, len: 0 };
                            let text = &self.contents[start_of_source_mapping_url..end_of_source_mapping_url];
                            while (r.len as usize) < text.len() && !is_whitespace_byte(text[r.len as usize]) {
                                r.len += 1;
                            }

                            // Note: The URL ends up being used as a path, and paths are
                            // strings here. Invalid UTF-8 is replaced with U+FFFD.
                            self.source_mapping_url =
                                Span { text: String::from_utf8_lossy(&text[..r.len as usize]).into_owned(), range: r };
                        }

                        // Record all comments
                        let comment_range =
                            Range { loc: start_range.loc, len: comment_end as i32 - start_range.loc.start };
                        if self.options.record_all_comments {
                            self.all_comments.push(comment_range);
                        }

                        // Record legal comments
                        let text = &self.contents[start_range.loc.start as usize..comment_end];
                        if is_legal_comment || contains_at_preserve_or_at_license(text) {
                            let text = self.source.comment_text_without_indent(comment_range).into_owned();
                            self.legal_comments_before.push(Comment {
                                loc: start_range.loc,
                                text,
                                token_index_after: 0,
                            });
                        }
                        return;
                    }
                }

                None => {
                    // This indicates the end of the file
                    let notes = vec![self.tracker.msg_data(start_range, "The multi-line comment starts here:")];
                    self.log.add_error_with_notes(
                        Some(&mut self.tracker),
                        Range { loc: Loc { start: self.token.range.end() }, len: 0 },
                        "Expected \"*/\" to terminate multi-line comment",
                        notes,
                    );
                    return;
                }

                _ => self.step(),
            }
        }
    }

    fn is_valid_escape(&self) -> bool {
        if self.code_point != Some('\\') {
            return false;
        }
        let (c, _) = utf8::decode_rune(&self.contents[self.current..]);
        !is_newline(c)
    }

    fn would_start_identifier(&self) -> bool {
        if is_name_start_or_eof(self.code_point) {
            return true;
        }

        if self.code_point == Some('-') {
            let (c, width) = utf8::decode_rune(&self.contents[self.current..]);
            if c == utf8::RUNE_ERROR && width <= 1 {
                return false; // Decoding error
            }
            if is_name_start(c) || c == '-' {
                return true;
            }
            if c == '\\' {
                let (c2, _) = utf8::decode_rune(&self.contents[self.current + width..]);
                return !is_newline(c2);
            }
            return false;
        }

        self.is_valid_escape()
    }

    fn would_start_number(&self) -> bool {
        if matches!(self.code_point, Some('0'..='9')) {
            return true;
        } else if self.code_point == Some('.') {
            let contents = self.contents;
            if self.current < contents.len() {
                return contents[self.current].is_ascii_digit();
            }
        } else if self.code_point == Some('+') || self.code_point == Some('-') {
            let contents = self.contents;
            let n = contents.len();
            if self.current < n {
                let c = contents[self.current];
                if c.is_ascii_digit() {
                    return true;
                }
                if c == b'.' && self.current + 1 < n {
                    return contents[self.current + 1].is_ascii_digit();
                }
            }
        }
        false
    }

    // Note: This function is hot in profiles
    fn consume_name(&mut self) -> Cow<'a, [u8]> {
        // Common case: no escapes, identifier is a substring of the input. Doing this
        // in a tight loop that avoids UTF-8 decoding and that increments a single
        // number instead of doing "step()" is noticeably faster. For example, doing
        // this sped up end-to-end parsing and printing of a large CSS file from 97ms
        // to 84ms (around 15% faster).
        let contents = self.contents;
        if is_name_continue_or_eof(self.code_point) {
            let n = contents.len();
            let mut i = self.current;
            while i < n && is_name_continue_byte(contents[i]) {
                i += 1;
            }
            self.current = i;
            self.step();
        }
        let raw = &contents[self.token.range.loc.start as usize..self.token.range.end() as usize];
        if !self.is_valid_escape() {
            return Cow::Borrowed(raw);
        }

        // Uncommon case: escapes, identifier is allocated
        let mut sb = raw.to_vec();
        utf8::append_rune(&mut sb, self.consume_escape());
        loop {
            match self.code_point {
                Some(c) if is_name_continue(c) => {
                    utf8::append_rune(&mut sb, c);
                    self.step();
                }
                _ if self.is_valid_escape() => utf8::append_rune(&mut sb, self.consume_escape()),
                _ => break,
            }
        }
        Cow::Owned(sb)
    }

    fn consume_escape(&mut self) -> char {
        self.step(); // Skip the backslash
        let c = self.code_point;

        if let Some(mut hex) = c.and_then(is_hex) {
            self.step();
            for _ in 0..5 {
                if let Some(next) = self.code_point.and_then(is_hex) {
                    self.step();
                    hex = hex * 16 + next;
                } else {
                    break;
                }
            }
            if is_whitespace(self.code_point) {
                self.step();
            }
            if hex == 0 || (0xD800..=0xDFFF).contains(&hex) || hex > 0x10FFFF {
                return utf8::RUNE_ERROR;
            }
            return char::from_u32(hex).unwrap_or(utf8::RUNE_ERROR);
        }

        let Some(c) = c else {
            return utf8::RUNE_ERROR;
        };

        self.step();
        c
    }

    fn consume_ident_like(&mut self) -> T {
        let name = self.consume_name();

        if self.code_point == Some('(') {
            let matching_loc = Loc { start: self.token.range.end() };
            self.step();
            if name.len() == 3 {
                let (u, r, l) = (name[0], name[1], name[2]);
                if (u == b'u' || u == b'U') && (r == b'r' || r == b'R') && (l == b'l' || l == b'L') {
                    // Save state
                    let approximate_newline_count = self.approximate_newline_count;
                    let code_point = self.code_point;
                    let token_range_len = self.token.range.len;
                    let current = self.current;

                    // Check to see if this is a URL token instead of a function
                    while is_whitespace(self.code_point) {
                        self.step();
                    }
                    if self.code_point != Some('"') && self.code_point != Some('\'') {
                        return self.consume_url(matching_loc);
                    }

                    // Restore state (i.e. backtrack)
                    self.approximate_newline_count = approximate_newline_count;
                    self.code_point = code_point;
                    self.token.range.len = token_range_len;
                    self.current = current;
                }
            }
            return TFunction;
        }

        TIdent
    }

    fn consume_url(&mut self, matching_loc: Loc) -> T {
        'valid_url: loop {
            match self.code_point {
                Some(')') => {
                    self.step();
                    return TURL;
                }

                None => {
                    let loc = Loc { start: self.token.range.end() };
                    let notes = vec![self
                        .tracker
                        .msg_data(Range { loc: matching_loc, len: 1 }, "The unbalanced \"(\" is here:")];
                    self.log.add_id_with_notes(
                        logger::MSG_ID_CSS_CSS_SYNTAX_ERROR,
                        logger::Warning,
                        Some(&mut self.tracker),
                        Range { loc, len: 0 },
                        "Expected \")\" to end URL token",
                        notes,
                    );
                    return TURL;
                }

                Some(' ' | '\t' | '\n' | '\r' | '\x0C') => {
                    self.step();
                    while is_whitespace(self.code_point) {
                        self.step();
                    }
                    if self.code_point != Some(')') {
                        let loc = Loc { start: self.token.range.end() };
                        let notes = vec![self
                            .tracker
                            .msg_data(Range { loc: matching_loc, len: 1 }, "The unbalanced \"(\" is here:")];
                        self.log.add_id_with_notes(
                            logger::MSG_ID_CSS_CSS_SYNTAX_ERROR,
                            logger::Warning,
                            Some(&mut self.tracker),
                            Range { loc, len: 0 },
                            "Expected \")\" to end URL token",
                            notes,
                        );
                        if self.code_point.is_none() {
                            return TURL;
                        }
                        break 'valid_url;
                    }
                    self.step();
                    return TURL;
                }

                Some('"' | '\'' | '(') => {
                    let r = Range { loc: Loc { start: self.token.range.end() }, len: 1 };
                    let notes = vec![self
                        .tracker
                        .msg_data(Range { loc: matching_loc, len: 1 }, "The unbalanced \"(\" is here:")];
                    self.log.add_id_with_notes(
                        logger::MSG_ID_CSS_CSS_SYNTAX_ERROR,
                        logger::Warning,
                        Some(&mut self.tracker),
                        r,
                        "Expected \")\" to end URL token",
                        notes,
                    );
                    break 'valid_url;
                }

                Some('\\') => {
                    if !self.is_valid_escape() {
                        let r = Range { loc: Loc { start: self.token.range.end() }, len: 1 };
                        self.log.add_id(
                            logger::MSG_ID_CSS_CSS_SYNTAX_ERROR,
                            logger::Warning,
                            Some(&mut self.tracker),
                            r,
                            "Invalid escape",
                        );
                        break 'valid_url;
                    }
                    self.consume_escape();
                }

                Some(c) => {
                    if is_non_printable(c) {
                        let r = Range { loc: Loc { start: self.token.range.end() }, len: 1 };
                        self.log.add_id(
                            logger::MSG_ID_CSS_CSS_SYNTAX_ERROR,
                            logger::Warning,
                            Some(&mut self.tracker),
                            r,
                            "Unexpected non-printable character in URL token",
                        );
                        break 'valid_url;
                    }
                    self.step();
                }
            }
        }

        // Consume the remnants of a bad url
        loop {
            match self.code_point {
                Some(')') | None => {
                    self.step();
                    return TBadURL;
                }

                Some('\\') => {
                    if self.is_valid_escape() {
                        self.consume_escape();
                    }
                }

                _ => {}
            }
            self.step();
        }
    }

    fn consume_string(&mut self) -> T {
        let quote = self.code_point;
        self.step();

        loop {
            match self.code_point {
                Some('\\') => {
                    self.step();

                    // Handle Windows CRLF
                    if self.code_point == Some('\r') {
                        self.step();
                        if self.code_point == Some('\n') {
                            self.step();
                        }
                        continue;
                    }

                    // Otherwise, fall through to ignore the character after the backslash
                }

                None | Some('\n' | '\r' | '\x0C') => {
                    self.log.add_id(
                        logger::MSG_ID_CSS_CSS_SYNTAX_ERROR,
                        logger::Warning,
                        Some(&mut self.tracker),
                        Range { loc: Loc { start: self.token.range.end() }, len: 0 },
                        "Unterminated string token",
                    );
                    return TUnterminatedString;
                }

                c if c == quote => {
                    self.step();
                    return TString;
                }

                _ => {}
            }
            self.step();
        }
    }

    fn consume_numeric(&mut self) -> T {
        // Skip over leading sign
        if self.code_point == Some('+') || self.code_point == Some('-') {
            self.step();
        }

        // Skip over leading digits
        while matches!(self.code_point, Some('0'..='9')) {
            self.step();
        }

        // Skip over digits after dot
        if self.code_point == Some('.') {
            self.step();
            while matches!(self.code_point, Some('0'..='9')) {
                self.step();
            }
        }

        // Skip over exponent
        if self.code_point == Some('e') || self.code_point == Some('E') {
            let contents = self.contents;

            // Look ahead before advancing to make sure this is an exponent, not a unit
            if self.current < contents.len() {
                let mut c = contents[self.current];
                if (c == b'+' || c == b'-') && self.current + 1 < contents.len() {
                    c = contents[self.current + 1];
                }

                // Only consume this if it's an exponent
                if c.is_ascii_digit() {
                    self.step();
                    if self.code_point == Some('+') || self.code_point == Some('-') {
                        self.step();
                    }
                    while matches!(self.code_point, Some('0'..='9')) {
                        self.step();
                    }
                }
            }
        }

        // Determine the numeric type
        if self.would_start_identifier() {
            self.token.unit_offset = self.token.range.len as u16;
            self.consume_name();
            return TDimension;
        }
        if self.code_point == Some('%') {
            self.step();
            return TPercentage;
        }
        TNumber
    }
}

fn contains_at_preserve_or_at_license(text: &[u8]) -> bool {
    for (i, &c) in text.iter().enumerate() {
        if c == b'@' && (text[i + 1..].starts_with(b"preserve") || text[i + 1..].starts_with(b"license")) {
            return true;
        }
    }
    false
}

pub fn would_start_identifier_without_escapes(text: &[u8]) -> bool {
    let (c, width) = utf8::decode_rune(text);
    if c == utf8::RUNE_ERROR && width <= 1 {
        return false; // Decoding error
    }
    if is_name_start(c) {
        return true;
    }

    if c == '-' {
        let (c2, width2) = utf8::decode_rune(&text[width..]);
        if c2 == utf8::RUNE_ERROR && width2 <= 1 {
            return false; // Decoding error
        }
        if is_name_start(c2) || c2 == '-' {
            return true;
        }
    }
    false
}

pub fn range_of_identifier(source: &Source, loc: Loc) -> Range {
    let text = &source.contents[loc.start as usize..];
    if text.is_empty() {
        return Range { loc, len: 0 };
    }

    let mut i = 0;
    let n = text.len();

    loop {
        let (mut c, mut width) = utf8::decode_rune(&text[i..]);

        // Note: Decoding at the end of the text gives U+FFFD with a width of
        // zero, which counts as part of a name. The Go code doesn't account for
        // that and loops forever when an identifier runs up to the end of the
        // file. Stopping there is the only deliberate difference here.
        if width == 0 {
            break;
        }

        if is_name_continue(c) {
            i += width;
            continue;
        }

        // Handle an escape
        if c == '\\' && i + 1 < n && !is_newline_byte(text[i + 1]) {
            i += width; // Skip the backslash
            (c, width) = utf8::decode_rune(&text[i..]);
            if is_hex(c).is_some() {
                i += width;
                (c, width) = utf8::decode_rune(&text[i..]);
                for _ in 0..5 {
                    if is_hex(c).is_none() {
                        break;
                    }
                    i += width;
                    (c, width) = utf8::decode_rune(&text[i..]);
                }
                if is_whitespace_char(c) {
                    i += width;
                }
            }
            continue;
        }

        break;
    }

    // Don't end with a whitespace
    if i > 0 && is_whitespace_byte(text[i - 1]) {
        i -= 1;
    }

    Range { loc, len: i as i32 }
}

#[inline]
pub fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || c as u32 >= 0x80 || c == '\x00'
}

#[inline]
pub fn is_name_continue(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-'
}

// The Go code calls these with the lexer's current code point, which is -1
// at the end of the file. That is never part of a name.
#[inline]
fn is_name_start_or_eof(c: Option<char>) -> bool {
    c.is_some_and(is_name_start)
}

#[inline]
fn is_name_continue_or_eof(c: Option<char>) -> bool {
    c.is_some_and(is_name_continue)
}

// The Go code also calls "IsNameContinue" on individual bytes converted to
// code points, which treats every byte of a multi-byte sequence as part of
// a name
#[inline]
fn is_name_continue_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c >= 0x80 || c == 0 || c == b'-'
}

fn is_newline(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\x0C')
}

fn is_newline_byte(c: u8) -> bool {
    matches!(c, b'\n' | b'\r' | 0x0C)
}

fn is_whitespace(c: Option<char>) -> bool {
    matches!(c, Some(' ' | '\t' | '\n' | '\r' | '\x0C'))
}

fn is_whitespace_char(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0C')
}

fn is_whitespace_byte(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

fn is_hex(c: char) -> Option<u32> {
    c.to_digit(16)
}

fn is_non_printable(c: char) -> bool {
    let c = c as u32;
    c <= 0x08 || c == 0x0B || (0x0E..=0x1F).contains(&c) || c == 0x7F
}

fn decode_escapes_in_token(inner: &[u8]) -> Cow<'_, [u8]> {
    let mut i = 0;

    while i < inner.len() {
        let c = inner[i];
        if c == b'\\' || c == b'\x00' {
            break;
        }
        i += 1;
    }

    if i == inner.len() {
        return Cow::Borrowed(inner);
    }

    let mut sb = inner[..i].to_vec();
    let mut inner = &inner[i..];

    while !inner.is_empty() {
        let (mut c, mut width) = utf8::decode_rune(inner);
        inner = &inner[width..];

        if c != '\\' {
            if c == '\x00' {
                c = utf8::RUNE_ERROR;
            }
            utf8::append_rune(&mut sb, c);
            continue;
        }

        if inner.is_empty() {
            utf8::append_rune(&mut sb, utf8::RUNE_ERROR);
            continue;
        }

        (c, width) = utf8::decode_rune(inner);
        inner = &inner[width..];

        let Some(mut hex) = is_hex(c) else {
            if c == '\n' || c == '\x0C' {
                continue;
            }

            // Handle Windows CRLF
            if c == '\r' {
                (c, width) = utf8::decode_rune(inner);
                if c == '\n' {
                    inner = &inner[width..];
                }
                continue;
            }

            // If we get here, this is not a valid escape. However, this is still
            // allowed. In this case the backslash is just ignored.
            utf8::append_rune(&mut sb, c);
            continue;
        };

        // Parse up to five additional hex characters (so six in total)
        for _ in 0..5 {
            if inner.is_empty() {
                break;
            }
            (c, width) = utf8::decode_rune(inner);
            if let Some(next) = is_hex(c) {
                inner = &inner[width..];
                hex = hex * 16 + next;
            } else {
                break;
            }
        }

        if !inner.is_empty() {
            (c, width) = utf8::decode_rune(inner);
            if is_whitespace_char(c) {
                inner = &inner[width..];
            }
        }

        if hex == 0 || (0xD800..=0xDFFF).contains(&hex) || hex > 0x10FFFF {
            utf8::append_rune(&mut sb, utf8::RUNE_ERROR);
            continue;
        }

        utf8::append_rune(&mut sb, char::from_u32(hex).unwrap_or(utf8::RUNE_ERROR));
    }

    Cow::Owned(sb)
}
