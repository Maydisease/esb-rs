//! Port of esbuild's Go package "internal/js_lexer".
//!
//! The lexer converts a source file to a stream of tokens. Unlike many
//! compilers, esbuild does not run the lexer to completion before the parser is
//! started. Instead, the lexer is called repeatedly by the parser as the parser
//! parses the file. This is because many tokens are context-sensitive and need
//! high-level information from the parser. Examples are regular expression
//! literals and JSX elements.
//!
//! For efficiency, the text associated with textual tokens is stored in two
//! separate ways depending on the token. Identifiers use UTF-8 encoding which
//! allows them to be slices of the input file without allocating extra memory.
//! Strings use UTF-16 encoding so they can represent unicode surrogates
//! accurately.
//!
//! In the Go version, a syntax error is reported to the log and then unwinds
//! the stack with "panic(LexerPanic{})", which the parser recovers from at
//! its entry point. Here, everything that can report a syntax error returns
//! a "Result" and the error is passed along with "?". See "LexerPanic".

use std::borrow::Cow;

use config::TSOptions;
use go_std::{go_flags, strconv, utf8};
use logger::{LineColumnTracker, Loc, Log, MsgData, Range, Source, Span};

mod snapshot;
mod tables;

pub use snapshot::Snapshot;

use tables::{jsx_entity, token_to_string};

// Go constants are package-level names (e.g. "js_lexer.TIdentifier"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "js_lexer::TIdentifier").
pub use JSONFlavor::*;
pub use KeyOrValue::*;
pub use T::*;

// If you add a new token, remember to add it to "token_to_string" too
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum T {
    #[default]
    TEndOfFile,
    TSyntaxError,

    /// "#!/usr/bin/env node"
    THashbang,

    // Literals
    TNoSubstitutionTemplateLiteral, // Contents are in lexer.string_literal() ([]uint16)
    TNumericLiteral,                // Contents are in lexer.number (float64)
    TStringLiteral,                 // Contents are in lexer.string_literal() ([]uint16)
    TBigIntegerLiteral,             // Contents are in lexer.identifier (string)

    // Pseudo-literals
    TTemplateHead,   // Contents are in lexer.string_literal() ([]uint16)
    TTemplateMiddle, // Contents are in lexer.string_literal() ([]uint16)
    TTemplateTail,   // Contents are in lexer.string_literal() ([]uint16)

    // Punctuation
    TAmpersand,
    TAmpersandAmpersand,
    TAsterisk,
    TAsteriskAsterisk,
    TAt,
    TBar,
    TBarBar,
    TCaret,
    TCloseBrace,
    TCloseBracket,
    TCloseParen,
    TColon,
    TComma,
    TDot,
    TDotDotDot,
    TEqualsEquals,
    TEqualsEqualsEquals,
    TEqualsGreaterThan,
    TExclamation,
    TExclamationEquals,
    TExclamationEqualsEquals,
    TGreaterThan,
    TGreaterThanEquals,
    TGreaterThanGreaterThan,
    TGreaterThanGreaterThanGreaterThan,
    TLessThan,
    TLessThanEquals,
    TLessThanLessThan,
    TMinus,
    TMinusMinus,
    TOpenBrace,
    TOpenBracket,
    TOpenParen,
    TPercent,
    TPlus,
    TPlusPlus,
    TQuestion,
    TQuestionDot,
    TQuestionQuestion,
    TSemicolon,
    TSlash,
    TTilde,

    // Assignments (keep in sync with is_assign() below)
    TAmpersandAmpersandEquals,
    TAmpersandEquals,
    TAsteriskAsteriskEquals,
    TAsteriskEquals,
    TBarBarEquals,
    TBarEquals,
    TCaretEquals,
    TEquals,
    TGreaterThanGreaterThanEquals,
    TGreaterThanGreaterThanGreaterThanEquals,
    TLessThanLessThanEquals,
    TMinusEquals,
    TPercentEquals,
    TPlusEquals,
    TQuestionQuestionEquals,
    TSlashEquals,

    // Class-private fields and methods
    TPrivateIdentifier,

    // Identifiers
    TIdentifier,     // Contents are in lexer.identifier (string)
    TEscapedKeyword, // A keyword that has been escaped as an identifier

    // Reserved words
    TBreak,
    TCase,
    TCatch,
    TClass,
    TConst,
    TContinue,
    TDebugger,
    TDefault,
    TDelete,
    TDo,
    TElse,
    TEnum,
    TExport,
    TExtends,
    TFalse,
    TFinally,
    TFor,
    TFunction,
    TIf,
    TImport,
    TIn,
    TInstanceof,
    TNew,
    TNull,
    TReturn,
    TSuper,
    TSwitch,
    TThis,
    TThrow,
    TTrue,
    TTry,
    TTypeof,
    TVar,
    TVoid,
    TWhile,
    TWith,
}

impl T {
    pub fn is_assign(self) -> bool {
        self >= TAmpersandAmpersandEquals && self <= TSlashEquals
    }
}

/// The equivalent of looking up a key in the "Keywords" map in Go. This is
/// called for every identifier, so it's a match on the text instead of a
/// hash table lookup.
#[inline]
pub fn keywords(text: &[u8]) -> Option<T> {
    // Reserved words
    Some(match text {
        b"break" => TBreak,
        b"case" => TCase,
        b"catch" => TCatch,
        b"class" => TClass,
        b"const" => TConst,
        b"continue" => TContinue,
        b"debugger" => TDebugger,
        b"default" => TDefault,
        b"delete" => TDelete,
        b"do" => TDo,
        b"else" => TElse,
        b"enum" => TEnum,
        b"export" => TExport,
        b"extends" => TExtends,
        b"false" => TFalse,
        b"finally" => TFinally,
        b"for" => TFor,
        b"function" => TFunction,
        b"if" => TIf,
        b"import" => TImport,
        b"in" => TIn,
        b"instanceof" => TInstanceof,
        b"new" => TNew,
        b"null" => TNull,
        b"return" => TReturn,
        b"super" => TSuper,
        b"switch" => TSwitch,
        b"this" => TThis,
        b"throw" => TThrow,
        b"true" => TTrue,
        b"try" => TTry,
        b"typeof" => TTypeof,
        b"var" => TVar,
        b"void" => TVoid,
        b"while" => TWhile,
        b"with" => TWith,
        _ => return None,
    })
}

/// The equivalent of looking up a key in the "StrictModeReservedWords" map in Go
pub fn strict_mode_reserved_words(text: &str) -> bool {
    strict_mode_reserved_words_bytes(text.as_bytes())
}

#[inline]
pub fn strict_mode_reserved_words_bytes(text: &[u8]) -> bool {
    if !(3..=10).contains(&text.len()) {
        return false;
    }
    matches!(
        text,
        b"implements"
            | b"interface"
            | b"let"
            | b"package"
            | b"private"
            | b"protected"
            | b"public"
            | b"static"
            | b"yield"
    )
}

const ASCII_IDENT_CONTINUE: [bool; 256] = {
    let mut table = [false; 256];
    let mut c = 0usize;
    while c < 128 {
        let b = c as u8;
        table[c] = b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
        c += 1;
    }
    table
};

#[inline]
fn skip_ascii_ws(contents: &[u8], mut i: usize) -> usize {
    let n = contents.len();
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use core::arch::wasm32::*;
        let sp = u8x16_splat(b' ');
        let tab = u8x16_splat(b'\t');
        while i + 16 <= n {
            // SAFETY: `i + 16 <= n` guarantees 16 readable bytes at `contents.as_ptr().add(i)`.
            let v = unsafe { v128_load(contents.as_ptr().add(i) as *const v128) };
            let ok = v128_or(u8x16_eq(v, sp), u8x16_eq(v, tab));
            let mask = u8x16_bitmask(v128_not(ok));
            if mask != 0 {
                return i + mask.trailing_zeros() as usize;
            }
            i += 16;
        }
    }
    while i < n && matches!(contents[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

#[inline]
fn skip_ascii_string_bytes(contents: &[u8], mut i: usize, quote_byte: u8, min_byte: u8) -> usize {
    let n = contents.len();
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use core::arch::wasm32::*;
        let zero = i8x16_splat(0);
        let min_v = u8x16_splat(min_byte);
        let qt_v = u8x16_splat(quote_byte);
        let bs_v = u8x16_splat(b'\\');
        let lf_v = u8x16_splat(b'\n');
        let cr_v = u8x16_splat(b'\r');
        while i + 16 <= n {
            // SAFETY: `i + 16 <= n` guarantees 16 readable bytes at `contents.as_ptr().add(i)`.
            let v = unsafe { v128_load(contents.as_ptr().add(i) as *const v128) };
            let bad = v128_or(
                v128_or(i8x16_lt(v, zero), u8x16_lt(v, min_v)),
                v128_or(v128_or(u8x16_eq(v, qt_v), u8x16_eq(v, bs_v)), v128_or(u8x16_eq(v, lf_v), u8x16_eq(v, cr_v))),
            );
            let mask = u8x16_bitmask(bad);
            if mask != 0 {
                return i + mask.trailing_zeros() as usize;
            }
            i += 16;
        }
    }
    while i < n {
        let b = contents[i];
        if b >= 0x80 || b < min_byte || b == quote_byte || b == b'\\' || b == b'\n' || b == b'\r' {
            break;
        }
        i += 1;
    }
    i
}

/// This represents a string that is maybe a substring of the current file's
/// "source.contents" string. The point of doing this is that if it is a
/// substring (the common case), then we can represent it more efficiently.
///
/// For compactness and performance, the JS AST represents identifiers as a
/// symbol reference instead of as a string. However, we need to track the
/// string between the first pass and the second pass because the string is only
/// resolved to a symbol in the second pass. To avoid allocating extra memory
/// to store the string, we instead use an index+length slice of the original JS
/// source code. That index is what "start" represents here. The length is just
/// "string.len()".
///
/// Set "start" to invalid (the zero value) if "string" is not a substring of
/// "source.contents". This is the case for escaped identifiers. For example,
/// the identifier "fo\u006f" would be "MaybeSubstring{string: "foo"}". It's
/// critical that any code changing the "string" also set "start" to the zero
/// value, which is best done by just overwriting the whole "MaybeSubstring".
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct MaybeSubstring<'a> {
    /// This borrows from the source file when it's a substring of it
    pub string: Cow<'a, str>,
    pub start: ast::Index32,
}

#[derive(Clone)]
pub struct Lexer<'a> {
    backtracking: snapshot::Backtracking<'a>,
    pub legal_comments_before_token: Vec<Range>,
    pub comments_before_token: Vec<Range>,
    pub all_comments: Vec<Range>,

    /// Note: For a "THashbang" token the Go code stores the text of the
    /// hashbang line here. That text can be arbitrary bytes, which this can
    /// only hold after replacing invalid UTF-8. Use "raw()" for the exact text.
    pub identifier: MaybeSubstring<'a>,
    log: Log,
    source: &'a Source,
    contents: &'a [u8],
    pub jsx_factory_pragma_comment: Span,
    pub jsx_fragment_pragma_comment: Span,
    pub jsx_runtime_pragma_comment: Span,
    pub jsx_import_source_pragma_comment: Span,
    pub source_mapping_url: Span,
    pub bad_arrow_in_tsx_suggestion: String,

    // Escape sequences in string literals are decoded lazily because they are
    // not interpreted inside tagged templates, and tagged templates can contain
    // invalid escape sequences. If the decoded array is nil, the encoded value
    // should be passed to "try_to_decode_escape_sequences" first.
    decoded_string_literal_or_nil: Option<Vec<u16>>,
    encoded_string_literal_text: &'a [u8],

    error_suffix: String,
    tracker: LineColumnTracker,

    encoded_string_literal_start: usize,

    pub number: f64,
    current: usize,
    start: usize,
    end: usize,
    pub approximate_newline_count: usize,
    pub could_be_bad_arrow_in_tsx: isize,
    pub bad_arrow_in_tsx_range: Range,
    pub legacy_octal_loc: Loc,
    pub await_keyword_loc: Loc,
    pub fn_or_arrow_start_loc: Loc,
    pub previous_backslash_quote_in_jsx: Range,
    pub legacy_html_comment_range: Range,

    // This is "None" at the end of the file (the Go code uses -1 for that)
    code_point: Option<char>,
    prev_error_loc: Loc,
    json: JSONFlavor,
    pub token: T,
    ts: TSOptions,
    pub has_newline_before: bool,
    pub has_comment_before: CommentBefore,
    pub is_legacy_octal_literal: bool,
    pub prev_token_was_await_keyword: bool,
    rescan_close_brace_as_template_token: bool,
    for_global_name: bool,

    /// The log is disabled during speculative scans that may backtrack
    pub is_log_disabled: bool,
}

go_flags! {
    pub struct CommentBefore(u8);

    const PURE_COMMENT_BEFORE = 1 << 0;
    const KEY_COMMENT_BEFORE = 1 << 1;
    const NO_SIDE_EFFECTS_COMMENT_BEFORE = 1 << 2;
}

/// This is the error that is returned after a syntax error has been reported
/// to the log. The Go code does "panic(LexerPanic{})" to unwind the stack up
/// to the parser's entry point. Here that's "return Err(LexerPanic)" instead,
/// which callers pass along with "?". Unwinding isn't available on every
/// platform (a WebAssembly module can't catch a panic), and this is.
///
/// The functions that report an error (such as "syntax_error") return this
/// value, so the Go code "lexer.SyntaxError()" is written as
/// "return Err(self.syntax_error())".
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct LexerPanic;

pub type LexResult<T> = Result<T, LexerPanic>;

// What "try_to_decode_escape_sequences" fails with
enum DecodeError {
    /// The value to store to "self.end" before calling "self.syntax_error()" if relevant
    SyntaxErrorAt(usize),

    /// An error was already reported
    Panic,
}

fn new_lexer_impl<'a>(
    log: Log,
    source: &'a Source,
    ts: TSOptions,
    json: JSONFlavor,
    error_suffix: String,
    for_global_name: bool,
) -> LexResult<Lexer<'a>> {
    let mut lexer = Lexer {
        backtracking: Default::default(),
        legal_comments_before_token: Vec::new(),
        comments_before_token: Vec::new(),
        all_comments: Vec::new(),
        identifier: MaybeSubstring::default(),
        log,
        source,
        contents: &source.contents,
        jsx_factory_pragma_comment: Span::default(),
        jsx_fragment_pragma_comment: Span::default(),
        jsx_runtime_pragma_comment: Span::default(),
        jsx_import_source_pragma_comment: Span::default(),
        source_mapping_url: Span::default(),
        bad_arrow_in_tsx_suggestion: String::new(),
        decoded_string_literal_or_nil: None,
        encoded_string_literal_text: &[],
        error_suffix,
        tracker: logger::make_line_column_tracker(Some(source)),
        encoded_string_literal_start: 0,
        number: 0.0,
        current: 0,
        start: 0,
        end: 0,
        approximate_newline_count: 0,
        could_be_bad_arrow_in_tsx: 0,
        bad_arrow_in_tsx_range: Range::default(),
        legacy_octal_loc: Loc::default(),
        await_keyword_loc: Loc::default(),
        fn_or_arrow_start_loc: Loc { start: -1 },
        previous_backslash_quote_in_jsx: Range::default(),
        legacy_html_comment_range: Range::default(),
        code_point: None,
        prev_error_loc: Loc { start: -1 },
        json,
        token: TEndOfFile,
        ts,
        has_newline_before: false,
        has_comment_before: CommentBefore(0),
        is_legacy_octal_literal: false,
        prev_token_was_await_keyword: false,
        rescan_close_brace_as_template_token: false,
        for_global_name,
        is_log_disabled: false,
    };
    lexer.step();
    lexer.next()?;
    Ok(lexer)
}

pub fn new_lexer<'a>(log: Log, source: &'a Source, ts: TSOptions) -> LexResult<Lexer<'a>> {
    new_lexer_impl(log, source, ts, NotJSON, String::new(), false)
}

pub fn new_lexer_global_name<'a>(log: Log, source: &'a Source) -> LexResult<Lexer<'a>> {
    new_lexer_impl(log, source, TSOptions::default(), NotJSON, String::new(), true)
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum JSONFlavor {
    /// Specification: https://json.org/
    JSON,

    /// TypeScript's JSON superset is not documented but appears to allow:
    /// - Comments: https://github.com/microsoft/TypeScript/issues/4987
    /// - Trailing commas
    /// - Full JS number syntax
    TSConfigJSON,

    /// This is used by the JavaScript lexer
    NotJSON,
}

pub fn new_lexer_json<'a>(log: Log, source: &'a Source, json: JSONFlavor, error_suffix: &str) -> LexResult<Lexer<'a>> {
    new_lexer_impl(log, source, TSOptions::default(), json, error_suffix.to_string(), false)
}

// The code point of the lexer is "None" at the end of the file, which the Go
// code represents as -1. These are the Go predicates for that representation.
#[inline]
fn is_identifier_start(code_point: Option<char>) -> bool {
    code_point.is_some_and(js_ast::is_identifier_start)
}

#[inline]
fn is_identifier_continue(code_point: Option<char>) -> bool {
    code_point.is_some_and(js_ast::is_identifier_continue)
}

#[inline]
fn is_whitespace(code_point: Option<char>) -> bool {
    code_point.is_some_and(js_ast::is_whitespace)
}

// The Go code compares the code point to 0x80, which is false for -1
#[inline]
fn is_non_ascii(code_point: Option<char>) -> bool {
    code_point.is_some_and(|c| c as u32 >= 0x80)
}

#[inline]
fn is_digit(code_point: Option<char>) -> bool {
    matches!(code_point, Some('0'..='9'))
}

// Converts ASCII text to UTF-16 (the "fast path" in the Go code)
fn ascii_to_utf16(text: &[u8]) -> Vec<u16> {
    text.iter().map(|&c| c as u16).collect()
}

// Go's "strconv.ParseFloat(text, 64)" with the error ignored, for the kinds
// of text that the lexer passes to it (decimal digits with an optional
// fraction and exponent). Both implementations round correctly.
fn parse_float(text: &str) -> f64 {
    text.parse().unwrap_or(0.0)
}

impl<'a> Lexer<'a> {
    #[inline]
    pub fn loc(&self) -> Loc {
        Loc { start: self.start as i32 }
    }

    #[inline]
    pub fn range(&self) -> Range {
        Range { loc: Loc { start: self.start as i32 }, len: (self.end - self.start) as i32 }
    }

    /// Like the file contents, this isn't necessarily valid UTF-8
    #[inline]
    pub fn raw(&self) -> &'a [u8] {
        &self.contents[self.start..self.end]
    }

    // The current token as text. This is only used for tokens that are known
    // to be valid UTF-8: identifiers consist of code points that were decoded
    // successfully, and numbers are ASCII.
    #[inline]
    fn raw_str(&self) -> &'a str {
        let raw = self.raw();
        if raw.is_ascii() {
            // SAFETY: ASCII is always valid UTF-8
            return unsafe { std::str::from_utf8_unchecked(raw) };
        }
        std::str::from_utf8(raw).expect("identifiers are valid UTF-8")
    }

    #[inline]
    fn raw_identifier(&self) -> MaybeSubstring<'a> {
        MaybeSubstring { string: Cow::Borrowed(self.raw_str()), start: ast::make_index32(self.start as u32) }
    }

    pub fn string_literal(&mut self) -> LexResult<&[u16]> {
        if self.decoded_string_literal_or_nil.is_none() {
            // Lazily decode escape sequences if needed
            match self.try_to_decode_escape_sequences(
                self.encoded_string_literal_start,
                self.encoded_string_literal_text,
                true, /* report_errors */
            ) {
                Err(DecodeError::SyntaxErrorAt(end)) => {
                    self.end = end;
                    return Err(self.syntax_error());
                }
                Err(DecodeError::Panic) => return Err(LexerPanic),
                Ok(decoded) => self.set_decoded(Some(decoded)),
            }
        }
        Ok(self.decoded_string_literal_or_nil.as_deref().unwrap())
    }

    /// The cooked value is "None" if the template contains an invalid escape
    /// sequence, which will become "undefined" for the tag
    pub fn cooked_and_raw_template_contents(&mut self) -> (Option<Vec<u16>>, Cow<'a, [u8]>) {
        let mut raw: Cow<'a, [u8]> = match self.token {
            // "`x`" or "}x`"
            TNoSubstitutionTemplateLiteral | TTemplateTail => {
                Cow::Borrowed(&self.contents[self.start + 1..self.end - 1])
            }

            // "`x${" or "}x${"
            TTemplateHead | TTemplateMiddle => Cow::Borrowed(&self.contents[self.start + 1..self.end - 2]),

            _ => Cow::Borrowed(&[]),
        };

        if raw.contains(&b'\r') {
            // From the specification:
            //
            // 11.8.6.1 Static Semantics: TV and TRV
            //
            // TV excludes the code units of LineContinuation while TRV includes
            // them. <CR><LF> and <CR> LineTerminatorSequences are normalized to
            // <LF> for both TV and TRV. An explicit EscapeSequence is needed to
            // include a <CR> or <CR><LF> sequence.

            let mut bytes = raw.into_owned();
            let mut end = 0;
            let mut i = 0;

            while i < bytes.len() {
                let mut c = bytes[i];
                i += 1;

                if c == b'\r' {
                    // Convert '\r\n' into '\n'
                    if i < bytes.len() && bytes[i] == b'\n' {
                        i += 1;
                    }

                    // Convert '\r' into '\n'
                    c = b'\n';
                }

                bytes[end] = c;
                end += 1;
            }

            bytes.truncate(end);
            raw = Cow::Owned(bytes);
        }

        // This will return nil on failure, which will become "undefined" for the tag
        let cooked = self.try_to_decode_escape_sequences(self.start + 1, &raw, false /* report_errors */).ok();
        (cooked, raw)
    }

    #[inline]
    pub fn is_identifier_or_keyword(&self) -> bool {
        self.token >= TIdentifier
    }

    #[inline]
    pub fn is_contextual_keyword(&self, text: &str) -> bool {
        self.token == TIdentifier && self.raw() == text.as_bytes()
    }

    pub fn expect_contextual_keyword(&mut self, text: &str) -> LexResult<()> {
        if !self.is_contextual_keyword(text) {
            return Err(self.expected_string(&strconv::quote_str(text)));
        }
        self.next()
    }

    #[cold]
    #[must_use = "this reports the error, and then has to be returned as an error"]
    pub fn syntax_error(&mut self) -> LexerPanic {
        let loc = Loc { start: self.end as i32 };
        let mut message = "Unexpected end of file".to_string();
        if self.end < self.contents.len() {
            let (c, _) = utf8::decode_rune(&self.contents[self.end..]);
            if (c as u32) < 0x20 {
                message = format!("Syntax error \"\\x{:02X}\"", c as u32);
            } else if c as u32 >= 0x80 {
                message = format!("Syntax error \"\\u{{{:x}}}\"", c as u32);
            } else if c != '"' {
                message = format!("Syntax error \"{c}\"");
            } else {
                message = "Syntax error '\"'".to_string();
            }
        }
        self.add_range_error(Range { loc, len: 0 }, message);
        LexerPanic
    }

    #[cold]
    #[must_use = "this reports the error, and then has to be returned as an error"]
    pub fn expected_string(&mut self, text: &str) -> LexerPanic {
        // Provide a friendly error message about "await" without "async"
        if self.prev_token_was_await_keyword {
            let mut notes = Vec::new();
            if self.fn_or_arrow_start_loc.start != -1 {
                let mut note = self.tracker.msg_data(
                    Range { loc: self.fn_or_arrow_start_loc, len: 0 },
                    "Consider adding the \"async\" keyword here:",
                );
                if let Some(location) = &mut note.location {
                    location.suggestion = "async".to_string();
                }
                notes = vec![note];
            }
            self.add_range_error_with_notes(
                range_of_identifier(self.source, self.await_keyword_loc),
                "\"await\" can only be used inside an \"async\" function",
                notes,
            );
            return LexerPanic;
        }

        let mut found = strconv::quote(self.raw());
        if self.start == self.contents.len() {
            found = "end of file".to_string();
        }

        let mut suggestion = "";
        if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
            suggestion = &text[1..text.len() - 1];
        }

        self.add_range_error_with_suggestion(
            self.range(),
            format!("Expected {}{} but found {}", text, self.error_suffix, found),
            suggestion,
        );
        LexerPanic
    }

    #[cold]
    #[must_use = "this reports the error, and then has to be returned as an error"]
    pub fn expected(&mut self, token: T) -> LexerPanic {
        if let Some(text) = token_to_string(token) {
            self.expected_string(text)
        } else {
            self.unexpected()
        }
    }

    #[cold]
    #[must_use = "this reports the error, and then has to be returned as an error"]
    pub fn unexpected(&mut self) -> LexerPanic {
        let mut found = strconv::quote(self.raw());
        if self.start == self.contents.len() {
            found = "end of file".to_string();
        }
        self.add_range_error(self.range(), format!("Unexpected {}{}", found, self.error_suffix));
        LexerPanic
    }

    #[inline]
    pub fn expect(&mut self, token: T) -> LexResult<()> {
        if self.token != token {
            return Err(self.expected(token));
        }
        self.next()
    }

    pub fn expect_or_insert_semicolon(&mut self) -> LexResult<()> {
        if self.token == TSemicolon
            || (!self.has_newline_before && self.token != TCloseBrace && self.token != TEndOfFile)
        {
            self.expect(TSemicolon)?;
        }
        Ok(())
    }

    /// This parses a single "<" token. If that is the first part of a longer token,
    /// this function splits off the first "<" and leaves the remainder of the
    /// current token as another, smaller token. For example, "<<=" becomes "<=".
    pub fn expect_less_than(&mut self, is_inside_jsx_element: bool) -> LexResult<()> {
        match self.token {
            TLessThan => {
                if is_inside_jsx_element {
                    self.next_inside_jsx_element()?;
                } else {
                    self.next()?;
                }
            }

            TLessThanEquals => {
                self.token = TEquals;
                self.start += 1;
                self.maybe_expand_equals();
            }

            TLessThanLessThan => {
                self.token = TLessThan;
                self.start += 1;
            }

            TLessThanLessThanEquals => {
                self.token = TLessThanEquals;
                self.start += 1;
            }

            _ => return Err(self.expected(TLessThan)),
        }
        Ok(())
    }

    /// This parses a single ">" token. If that is the first part of a longer token,
    /// this function splits off the first ">" and leaves the remainder of the
    /// current token as another, smaller token. For example, ">>=" becomes ">=".
    pub fn expect_greater_than(&mut self, is_inside_jsx_element: bool) -> LexResult<()> {
        match self.token {
            TGreaterThan => {
                if is_inside_jsx_element {
                    self.next_inside_jsx_element()?;
                } else {
                    self.next()?;
                }
            }

            TGreaterThanEquals => {
                self.token = TEquals;
                self.start += 1;
                self.maybe_expand_equals();
            }

            TGreaterThanGreaterThan => {
                self.token = TGreaterThan;
                self.start += 1;
            }

            TGreaterThanGreaterThanEquals => {
                self.token = TGreaterThanEquals;
                self.start += 1;
            }

            TGreaterThanGreaterThanGreaterThan => {
                self.token = TGreaterThanGreaterThan;
                self.start += 1;
            }

            TGreaterThanGreaterThanGreaterThanEquals => {
                self.token = TGreaterThanGreaterThanEquals;
                self.start += 1;
            }

            _ => return Err(self.expected(TGreaterThan)),
        }
        Ok(())
    }

    fn maybe_expand_equals(&mut self) {
        match self.code_point {
            Some('>') => {
                // "=" + ">" = "=>"
                self.token = TEqualsGreaterThan;
                self.step();
            }

            Some('=') => {
                // "=" + "=" = "=="
                self.token = TEqualsEquals;
                self.step();

                // Note: The Go code compares the token (not the code point) to
                // the character '=' here. That's never true since the token was
                // just set above, so this never turns "==" into "===". This is
                // kept as-is to match what Go does.
                if self.token as u8 == b'=' {
                    // "=" + "==" = "==="
                    self.token = TEqualsEqualsEquals;
                    self.step();
                }
            }

            _ => {}
        }
    }

    pub fn expect_jsx_element_child(&mut self, token: T) -> LexResult<()> {
        if self.token != token {
            return Err(self.expected(token));
        }
        self.next_jsx_element_child();
        Ok(())
    }

    pub fn next_jsx_element_child(&mut self) {
        self.has_newline_before = false;
        let original_start = self.end;

        self.start = self.end;
        self.token = TEndOfFile;

        match self.code_point {
            // This indicates the end of the file
            None => self.token = TEndOfFile,

            Some('{') => {
                self.step();
                self.token = TOpenBrace;
            }

            Some('<') => {
                self.step();
                self.token = TLessThan;
            }

            _ => {
                let mut needs_fixing = false;

                loop {
                    match self.code_point {
                        // Stop when the string ends
                        None | Some('{' | '<') => break,

                        Some('&' | '\r' | '\n' | '\u{2028}' | '\u{2029}') => {
                            // This needs fixing if it has an entity or if it's a multi-line string
                            needs_fixing = true;
                            self.step();
                        }

                        Some(code_point @ ('}' | '>')) => {
                            // These technically aren't valid JSX: https://facebook.github.io/jsx/
                            //
                            //   JSXTextCharacter :
                            //     * SourceCharacter but not one of {, <, > or }
                            //
                            let replacement = if code_point == '}' { "{'}'}" } else { "{'>'}" };
                            let mut msg = logger::Msg {
                                kind: logger::Error,
                                data: self.tracker.msg_data(
                                    Range { loc: Loc { start: self.end as i32 }, len: 1 },
                                    format!("The character \"{code_point}\" is not valid inside a JSX element"),
                                ),
                                ..Default::default()
                            };

                            // Attempt to provide a better error message if this looks like an arrow function
                            if self.could_be_bad_arrow_in_tsx > 0
                                && code_point == '>'
                                && self.contents[self.end - 1] == b'='
                            {
                                let mut note = self.tracker.msg_data(
                                    self.bad_arrow_in_tsx_range,
                                    concat!(
                                        "TypeScript's TSX syntax interprets arrow functions with a single generic type parameter as an opening JSX element. ",
                                        "If you want it to be interpreted as an arrow function instead, you need to add a trailing comma after the type parameter to disambiguate:"
                                    ),
                                );
                                if let Some(location) = &mut note.location {
                                    location.suggestion = self.bad_arrow_in_tsx_suggestion.clone();
                                }
                                msg.notes = vec![note];
                            } else {
                                msg.notes = vec![MsgData {
                                    text: format!(
                                        "Did you mean to escape it as {} instead?",
                                        strconv::quote_str(replacement)
                                    ),
                                    ..Default::default()
                                }];
                                if let Some(location) = &mut msg.data.location {
                                    location.suggestion = replacement.to_string();
                                }
                                if !self.ts.parse {
                                    // TypeScript treats this as an error but Babel doesn't treat this
                                    // as an error yet, so allow this in JS for now. Babel version 8
                                    // was supposed to be released in 2021 but was never released. If
                                    // it's released in the future, this can be changed to an error too.
                                    //
                                    // More context:
                                    // * TypeScript change: https://github.com/microsoft/TypeScript/issues/36341
                                    // * Babel 8 change: https://github.com/babel/babel/issues/11042
                                    // * Babel 8 release: https://github.com/babel/babel/issues/10746
                                    //
                                    msg.kind = logger::Warning;
                                }
                            }

                            self.log.add_msg(msg);
                            self.step();
                        }

                        _ => {
                            // Non-ASCII strings need the slow path
                            if is_non_ascii(self.code_point) {
                                needs_fixing = true;
                            }
                            self.step();
                        }
                    }
                }

                self.token = TStringLiteral;
                let text = &self.contents[original_start..self.end];

                if needs_fixing {
                    // Slow path
                    self.set_decoded(Some(fix_whitespace_and_decode_jsx_entities(text)));
                } else {
                    // Fast path
                    self.set_decoded(Some(ascii_to_utf16(text)));
                }
            }
        }
    }

    pub fn expect_inside_jsx_element(&mut self, token: T) -> LexResult<()> {
        if self.token != token {
            return Err(self.expected(token));
        }
        self.next_inside_jsx_element()
    }

    pub fn next_inside_jsx_element(&mut self) -> LexResult<()> {
        self.has_newline_before = false;

        loop {
            self.start = self.end;
            self.token = TEndOfFile;

            match self.code_point {
                // This indicates the end of the file
                None => self.token = TEndOfFile,

                Some('\r' | '\n' | '\u{2028}' | '\u{2029}') => {
                    self.step();
                    self.has_newline_before = true;
                    continue;
                }

                Some('\t' | ' ') => {
                    // Fast path: skip runs of ASCII spaces and tabs (e.g. indentation)
                    self.current = skip_ascii_ws(self.contents, self.current);
                    self.step();
                    continue;
                }

                Some('.') => {
                    self.step();
                    self.token = TDot;
                }

                Some(':') => {
                    self.step();
                    self.token = TColon;
                }

                Some('=') => {
                    self.step();
                    self.token = TEquals;
                }

                Some('{') => {
                    self.step();
                    self.token = TOpenBrace;
                }

                Some('}') => {
                    self.step();
                    self.token = TCloseBrace;
                }

                Some('<') => {
                    self.step();
                    self.token = TLessThan;
                }

                Some('>') => {
                    self.step();
                    self.token = TGreaterThan;
                }

                Some('/') => {
                    // '/' or '//' or '/* ... */'
                    self.step();
                    match self.code_point {
                        Some('/') => {
                            loop {
                                self.step();
                                match self.code_point {
                                    // "None" indicates the end of the file
                                    Some('\r' | '\n' | '\u{2028}' | '\u{2029}') | None => break,
                                    _ => {}
                                }
                            }
                            continue;
                        }

                        Some('*') => {
                            self.step();
                            let start_range = self.range();
                            loop {
                                match self.code_point {
                                    Some('*') => {
                                        self.step();
                                        if self.code_point == Some('/') {
                                            self.step();
                                            break;
                                        }
                                    }

                                    Some('\r' | '\n' | '\u{2028}' | '\u{2029}') => {
                                        self.step();
                                        self.has_newline_before = true;
                                    }

                                    None => {
                                        // This indicates the end of the file
                                        self.start = self.end;
                                        let notes = vec![self
                                            .tracker
                                            .msg_data(start_range, "The multi-line comment starts here:")];
                                        self.add_range_error_with_notes(
                                            Range { loc: self.loc(), len: 0 },
                                            "Expected \"*/\" to terminate multi-line comment",
                                            notes,
                                        );
                                        return Err(LexerPanic);
                                    }

                                    _ => self.step(),
                                }
                            }
                            continue;
                        }

                        _ => self.token = TSlash,
                    }
                }

                Some(quote @ ('\'' | '"')) => {
                    let mut backslash = Range::default();
                    let mut needs_decode = false;
                    self.step();

                    loop {
                        match self.code_point {
                            // This indicates the end of the file
                            None => return Err(self.syntax_error()),

                            Some('&') => {
                                needs_decode = true;
                                self.step();
                            }

                            Some('\\') => {
                                backslash = Range { loc: Loc { start: self.end as i32 }, len: 1 };
                                self.step();
                                continue;
                            }

                            Some(c) if c == quote => {
                                if backslash.len > 0 {
                                    backslash.len += 1;
                                    self.previous_backslash_quote_in_jsx = backslash;
                                }
                                self.step();
                                break;
                            }

                            _ => {
                                // Non-ASCII strings need the slow path
                                if is_non_ascii(self.code_point) {
                                    needs_decode = true;
                                }
                                self.step();
                            }
                        }
                        backslash = Range::default();
                    }

                    self.token = TStringLiteral;
                    let text = &self.contents[self.start + 1..self.end - 1];

                    if needs_decode {
                        // Slow path
                        let mut decoded = Vec::new();
                        decode_jsx_entities(&mut decoded, text);
                        self.set_decoded(Some(decoded));
                    } else {
                        // Fast path
                        self.set_decoded(Some(ascii_to_utf16(text)));
                    }
                }

                _ => {
                    // Check for unusual whitespace characters
                    if is_whitespace(self.code_point) {
                        self.step();
                        continue;
                    }

                    if is_identifier_start(self.code_point) {
                        self.step();
                        while is_identifier_continue(self.code_point) || self.code_point == Some('-') {
                            self.step();
                        }

                        self.set_identifier(self.raw_identifier());
                        self.token = TIdentifier;
                    } else {
                        self.end = self.current;
                        self.token = TSyntaxError;
                    }
                }
            }

            return Ok(());
        }
    }

    #[allow(clippy::should_implement_trait)] // This is the name used in the Go code
    pub fn next(&mut self) -> LexResult<()> {
        self.has_newline_before = self.end == 0;
        self.has_comment_before = CommentBefore(0);
        self.prev_token_was_await_keyword = false;
        self.legal_comments_before_token.clear();
        self.comments_before_token.clear();

        loop {
            self.start = self.end;
            self.token = TEndOfFile;

            match self.code_point {
                // This indicates the end of the file
                None => self.token = TEndOfFile,

                Some('#') => {
                    if self.start == 0 && self.contents.starts_with(b"#!") {
                        // "#!/usr/bin/env node"
                        self.token = THashbang;
                        loop {
                            self.step();
                            match self.code_point {
                                // "None" indicates the end of the file
                                Some('\r' | '\n' | '\u{2028}' | '\u{2029}') | None => break,
                                _ => {}
                            }
                        }

                        // Note: A hashbang can contain arbitrary bytes. See the
                        // comment on the "identifier" field.
                        self.set_identifier(MaybeSubstring {
                            string: String::from_utf8_lossy(self.raw()),
                            start: ast::make_index32(self.start as u32),
                        });
                    } else {
                        // "#foo"
                        self.step();
                        if self.code_point == Some('\\') {
                            let (identifier, _) =
                                self.scan_identifier_with_escapes(IdentifierKind::PrivateIdentifier)?;
                            self.set_identifier(identifier);
                        } else {
                            if !is_identifier_start(self.code_point) {
                                return Err(self.syntax_error());
                            }
                            self.step();
                            while is_identifier_continue(self.code_point) {
                                self.step();
                            }
                            if self.code_point == Some('\\') {
                                let (identifier, _) =
                                    self.scan_identifier_with_escapes(IdentifierKind::PrivateIdentifier)?;
                                self.set_identifier(identifier);
                            } else {
                                self.set_identifier(self.raw_identifier());
                            }
                        }
                        self.token = TPrivateIdentifier;
                    }
                }

                Some('\r' | '\n' | '\u{2028}' | '\u{2029}') => {
                    self.step();
                    self.has_newline_before = true;
                    continue;
                }

                Some('\t' | ' ') => {
                    // Fast path: skip runs of ASCII spaces and tabs (e.g. indentation)
                    self.current = skip_ascii_ws(self.contents, self.current);
                    self.step();
                    continue;
                }

                Some('(') => {
                    self.step();
                    self.token = TOpenParen;
                }

                Some(')') => {
                    self.step();
                    self.token = TCloseParen;
                }

                Some('[') => {
                    self.step();
                    self.token = TOpenBracket;
                }

                Some(']') => {
                    self.step();
                    self.token = TCloseBracket;
                }

                Some('{') => {
                    self.step();
                    self.token = TOpenBrace;
                }

                Some('}') => {
                    self.step();
                    self.token = TCloseBrace;
                }

                Some(',') => {
                    self.step();
                    self.token = TComma;
                }

                Some(':') => {
                    self.step();
                    self.token = TColon;
                }

                Some(';') => {
                    self.step();
                    self.token = TSemicolon;
                }

                Some('@') => {
                    self.step();
                    self.token = TAt;
                }

                Some('~') => {
                    self.step();
                    self.token = TTilde;
                }

                Some('?') => {
                    // '?' or '?.' or '??' or '??='
                    self.step();
                    match self.code_point {
                        Some('?') => {
                            self.step();
                            match self.code_point {
                                Some('=') => {
                                    self.step();
                                    self.token = TQuestionQuestionEquals;
                                }
                                _ => self.token = TQuestionQuestion,
                            }
                        }
                        Some('.') => {
                            self.token = TQuestion;
                            let current = self.current;
                            let contents = self.contents;

                            // Lookahead to disambiguate with 'a?.1:b'
                            if current < contents.len() {
                                let c = contents[current];
                                if !c.is_ascii_digit() {
                                    self.step();
                                    self.token = TQuestionDot;
                                }
                            }
                        }
                        _ => self.token = TQuestion,
                    }
                }

                Some('%') => {
                    // '%' or '%='
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TPercentEquals;
                        }
                        _ => self.token = TPercent,
                    }
                }

                Some('&') => {
                    // '&' or '&=' or '&&' or '&&='
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TAmpersandEquals;
                        }
                        Some('&') => {
                            self.step();
                            match self.code_point {
                                Some('=') => {
                                    self.step();
                                    self.token = TAmpersandAmpersandEquals;
                                }
                                _ => self.token = TAmpersandAmpersand,
                            }
                        }
                        _ => self.token = TAmpersand,
                    }
                }

                Some('|') => {
                    // '|' or '|=' or '||' or '||='
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TBarEquals;
                        }
                        Some('|') => {
                            self.step();
                            match self.code_point {
                                Some('=') => {
                                    self.step();
                                    self.token = TBarBarEquals;
                                }
                                _ => self.token = TBarBar,
                            }
                        }
                        _ => self.token = TBar,
                    }
                }

                Some('^') => {
                    // '^' or '^='
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TCaretEquals;
                        }
                        _ => self.token = TCaret,
                    }
                }

                Some('+') => {
                    // '+' or '+=' or '++'
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TPlusEquals;
                        }
                        Some('+') => {
                            self.step();
                            self.token = TPlusPlus;
                        }
                        _ => self.token = TPlus,
                    }
                }

                Some('-') => {
                    // '-' or '-=' or '--' or '-->'
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TMinusEquals;
                        }
                        Some('-') => {
                            self.step();

                            // Handle legacy HTML-style comments
                            if self.code_point == Some('>') && self.has_newline_before {
                                self.step();
                                self.legacy_html_comment_range = self.range();
                                if !cfg!(feature = "wasm-slim") {
                                    self.log.add_id(
                                        logger::MSG_ID_JS_HTML_COMMENT_IN_JS,
                                        logger::Warning,
                                        Some(&mut self.tracker),
                                        self.legacy_html_comment_range,
                                        "Treating \"-->\" as the start of a legacy HTML single-line comment",
                                    );
                                }
                                loop {
                                    match self.code_point {
                                        // "None" indicates the end of the file
                                        Some('\r' | '\n' | '\u{2028}' | '\u{2029}') | None => break,
                                        _ => {}
                                    }
                                    self.step();
                                }
                                continue;
                            }

                            self.token = TMinusMinus;
                        }
                        _ => {
                            self.token = TMinus;
                            if self.json == JSON && self.code_point != Some('.') && !is_digit(self.code_point) {
                                return Err(self.unexpected());
                            }
                        }
                    }
                }

                Some('*') => {
                    // '*' or '*=' or '**' or '**='
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TAsteriskEquals;
                        }

                        Some('*') => {
                            self.step();
                            match self.code_point {
                                Some('=') => {
                                    self.step();
                                    self.token = TAsteriskAsteriskEquals;
                                }

                                _ => self.token = TAsteriskAsterisk,
                            }
                        }

                        _ => self.token = TAsterisk,
                    }
                }

                Some('/') => {
                    // '/' or '/=' or '//' or '/* ... */'
                    self.step();
                    if self.for_global_name {
                        self.token = TSlash;
                    } else {
                        match self.code_point {
                            Some('=') => {
                                self.step();
                                self.token = TSlashEquals;
                            }

                            Some('/') => {
                                loop {
                                    self.step();
                                    match self.code_point {
                                        // "None" indicates the end of the file
                                        Some('\r' | '\n' | '\u{2028}' | '\u{2029}') | None => break,
                                        _ => {}
                                    }
                                }
                                if self.json == JSON {
                                    self.add_range_error(self.range(), "JSON does not support comments");
                                }
                                self.scan_comment_text();
                                continue;
                            }

                            Some('*') => {
                                self.step();
                                let start_range = self.range();
                                loop {
                                    match self.code_point {
                                        Some('*') => {
                                            self.step();
                                            if self.code_point == Some('/') {
                                                self.step();
                                                break;
                                            }
                                        }

                                        Some('\r' | '\n' | '\u{2028}' | '\u{2029}') => {
                                            self.step();
                                            self.has_newline_before = true;
                                        }

                                        None => {
                                            // This indicates the end of the file
                                            self.start = self.end;
                                            let notes = vec![self
                                                .tracker
                                                .msg_data(start_range, "The multi-line comment starts here:")];
                                            self.add_range_error_with_notes(
                                                Range { loc: self.loc(), len: 0 },
                                                "Expected \"*/\" to terminate multi-line comment",
                                                notes,
                                            );
                                            return Err(LexerPanic);
                                        }

                                        _ => self.step(),
                                    }
                                }
                                if self.json == JSON {
                                    self.add_range_error(self.range(), "JSON does not support comments");
                                }
                                self.scan_comment_text();
                                continue;
                            }

                            _ => self.token = TSlash,
                        }
                    }
                }

                Some('=') => {
                    // '=' or '=>' or '==' or '==='
                    self.step();
                    match self.code_point {
                        Some('>') => {
                            self.step();
                            self.token = TEqualsGreaterThan;
                        }
                        Some('=') => {
                            self.step();
                            match self.code_point {
                                Some('=') => {
                                    self.step();
                                    self.token = TEqualsEqualsEquals;
                                }
                                _ => self.token = TEqualsEquals,
                            }
                        }
                        _ => self.token = TEquals,
                    }
                }

                Some('<') => {
                    // '<' or '<<' or '<=' or '<<=' or '<!--'
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TLessThanEquals;
                        }
                        Some('<') => {
                            self.step();
                            match self.code_point {
                                Some('=') => {
                                    self.step();
                                    self.token = TLessThanLessThanEquals;
                                }
                                _ => self.token = TLessThanLessThan,
                            }
                        }

                        // Handle legacy HTML-style comments
                        Some('!') => {
                            if self.contents[self.start..].starts_with(b"<!--") {
                                self.step();
                                self.step();
                                self.step();
                                self.legacy_html_comment_range = self.range();
                                if !cfg!(feature = "wasm-slim") {
                                    self.log.add_id(
                                        logger::MSG_ID_JS_HTML_COMMENT_IN_JS,
                                        logger::Warning,
                                        Some(&mut self.tracker),
                                        self.legacy_html_comment_range,
                                        "Treating \"<!--\" as the start of a legacy HTML single-line comment",
                                    );
                                }
                                loop {
                                    match self.code_point {
                                        // "None" indicates the end of the file
                                        Some('\r' | '\n' | '\u{2028}' | '\u{2029}') | None => break,
                                        _ => {}
                                    }
                                    self.step();
                                }
                                continue;
                            }

                            self.token = TLessThan;
                        }

                        _ => self.token = TLessThan,
                    }
                }

                Some('>') => {
                    // '>' or '>>' or '>>>' or '>=' or '>>=' or '>>>='
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            self.token = TGreaterThanEquals;
                        }
                        Some('>') => {
                            self.step();
                            match self.code_point {
                                Some('=') => {
                                    self.step();
                                    self.token = TGreaterThanGreaterThanEquals;
                                }
                                Some('>') => {
                                    self.step();
                                    match self.code_point {
                                        Some('=') => {
                                            self.step();
                                            self.token = TGreaterThanGreaterThanGreaterThanEquals;
                                        }
                                        _ => self.token = TGreaterThanGreaterThanGreaterThan,
                                    }
                                }
                                _ => self.token = TGreaterThanGreaterThan,
                            }
                        }
                        _ => self.token = TGreaterThan,
                    }
                }

                Some('!') => {
                    // '!' or '!=' or '!=='
                    self.step();
                    match self.code_point {
                        Some('=') => {
                            self.step();
                            match self.code_point {
                                Some('=') => {
                                    self.step();
                                    self.token = TExclamationEqualsEquals;
                                }
                                _ => self.token = TExclamationEquals,
                            }
                        }
                        _ => self.token = TExclamation,
                    }
                }

                Some(quote @ ('\'' | '"' | '`')) => {
                    let mut needs_slow_path = false;
                    let mut suffix_len = 1;

                    if quote != '`' {
                        self.token = TStringLiteral;
                    } else if self.rescan_close_brace_as_template_token {
                        self.token = TTemplateTail;
                    } else {
                        self.token = TNoSubstitutionTemplateLiteral;
                    }
                    self.step();

                    let quote_byte = quote as u8;
                    let min_byte = if self.json == JSON { 0x20u8 } else { 0u8 };
                    loop {
                        if quote != '`' {
                            if let Some(c) = self.code_point {
                                let cu = c as u32;
                                if cu < 0x80
                                    && cu >= min_byte as u32
                                    && cu != quote_byte as u32
                                    && cu != b'\\' as u32
                                    && cu != b'\n' as u32
                                    && cu != b'\r' as u32
                                {
                                    self.current =
                                        skip_ascii_string_bytes(self.contents, self.current, quote_byte, min_byte);
                                    self.step();
                                    continue;
                                }
                            }
                        }
                        match self.code_point {
                            Some('\\') => {
                                needs_slow_path = true;
                                self.step();

                                // Handle Windows CRLF
                                if self.code_point == Some('\r') && self.json != JSON {
                                    self.step();
                                    if self.code_point == Some('\n') {
                                        self.step();
                                    }
                                    continue;
                                }
                            }

                            None => {
                                // This indicates the end of the file
                                self.add_range_error(
                                    Range { loc: Loc { start: self.end as i32 }, len: 0 },
                                    "Unterminated string literal",
                                );
                                return Err(LexerPanic);
                            }

                            Some('\r') => {
                                if quote != '`' {
                                    self.add_range_error(
                                        Range { loc: Loc { start: self.end as i32 }, len: 0 },
                                        "Unterminated string literal",
                                    );
                                    return Err(LexerPanic);
                                }

                                // Template literals require newline normalization
                                needs_slow_path = true;
                            }

                            Some('\n') => {
                                if quote != '`' {
                                    self.add_range_error(
                                        Range { loc: Loc { start: self.end as i32 }, len: 0 },
                                        "Unterminated string literal",
                                    );
                                    return Err(LexerPanic);
                                }
                            }

                            Some('$') => {
                                if quote == '`' {
                                    self.step();
                                    if self.code_point == Some('{') {
                                        suffix_len = 2;
                                        self.step();
                                        if self.rescan_close_brace_as_template_token {
                                            self.token = TTemplateMiddle;
                                        } else {
                                            self.token = TTemplateHead;
                                        }
                                        break;
                                    }
                                    continue;
                                }
                            }

                            Some(c) if c == quote => {
                                self.step();
                                break;
                            }

                            Some(c) => {
                                // Non-ASCII strings need the slow path
                                if c as u32 >= 0x80 {
                                    needs_slow_path = true;
                                } else if self.json == JSON && (c as u32) < 0x20 {
                                    return Err(self.syntax_error());
                                }
                            }
                        }
                        self.step();
                    }

                    let text = &self.contents[self.start + 1..self.end - suffix_len];

                    if needs_slow_path {
                        // Slow path
                        self.set_decoded(None);
                        self.encoded_string_literal_start = self.start + 1;
                        self.encoded_string_literal_text = text;
                    } else {
                        // Fast path
                        self.set_decoded(Some(ascii_to_utf16(text)));
                    }

                    if quote == '\'' && (self.json == JSON || self.json == TSConfigJSON) {
                        self.add_range_error(self.range(), "JSON strings must use double quotes");
                    }
                }

                // Note: This case is hot in profiles
                Some('_' | '$' | 'a'..='z' | 'A'..='Z') => {
                    // This is a fast path for long ASCII identifiers. Doing this in a loop
                    // first instead of doing "step()" and "js_ast::is_identifier_continue()" like we
                    // do after this is noticeably faster in the common case of ASCII-only
                    // text. For example, doing this sped up end-to-end consuming of a large
                    // TypeScript type declaration file from 97ms to 79ms (around 20% faster).
                    let contents = self.contents;
                    let n = contents.len();
                    let mut i = self.current;
                    while i < n && ASCII_IDENT_CONTINUE[contents[i] as usize] {
                        i += 1;
                    }
                    self.current = i;

                    // Now do the slow path for any remaining non-ASCII identifier characters
                    self.step();
                    let mut is_pure_ascii = true;
                    if is_non_ascii(self.code_point) {
                        is_pure_ascii = false;
                        while is_identifier_continue(self.code_point) {
                            self.step();
                        }
                    }

                    // If there's a slash, then we're in the extra-slow (and extra-rare) case
                    // where the identifier has embedded escapes
                    if self.code_point == Some('\\') {
                        let (identifier, token) =
                            self.scan_identifier_with_escapes(IdentifierKind::NormalIdentifier)?;
                        self.set_identifier(identifier);
                        self.token = token;
                    } else if is_pure_ascii {
                        // Fast path: every byte in `self.raw()` is already known to be ASCII.
                        let raw = self.raw();
                        // SAFETY: The first byte was in `_|$|a-z|A-Z` and every subsequent byte
                        // satisfied `ASCII_IDENT_CONTINUE` (< 0x80), so `raw` is valid UTF-8.
                        let text = unsafe { std::str::from_utf8_unchecked(raw) };
                        self.set_identifier(MaybeSubstring {
                            string: Cow::Borrowed(text),
                            start: ast::make_index32(self.start as u32),
                        });
                        self.token = keywords(raw).unwrap_or(TIdentifier);
                    } else {
                        // Otherwise (if there was no escape) we can slice the code verbatim
                        self.set_identifier(self.raw_identifier());
                        self.token = keywords(self.raw()).unwrap_or(TIdentifier);
                    }
                }

                Some('\\') => {
                    let (identifier, token) = self.scan_identifier_with_escapes(IdentifierKind::NormalIdentifier)?;
                    self.set_identifier(identifier);
                    self.token = token;
                }

                Some('.' | '0'..='9') => self.parse_numeric_literal_or_dot()?,

                _ => {
                    // Check for unusual whitespace characters
                    if is_whitespace(self.code_point) {
                        self.step();
                        continue;
                    }

                    if is_identifier_start(self.code_point) {
                        self.step();
                        while is_identifier_continue(self.code_point) {
                            self.step();
                        }
                        if self.code_point == Some('\\') {
                            let (identifier, token) =
                                self.scan_identifier_with_escapes(IdentifierKind::NormalIdentifier)?;
                            self.set_identifier(identifier);
                            self.token = token;
                        } else {
                            self.token = TIdentifier;
                            self.set_identifier(self.raw_identifier());
                        }
                    } else {
                        self.end = self.current;
                        self.token = TSyntaxError;
                    }
                }
            }

            return Ok(());
        }
    }

    // This is an edge case that doesn't really exist in the wild, so it doesn't
    // need to be as fast as possible.
    fn scan_identifier_with_escapes(&mut self, kind: IdentifierKind) -> LexResult<(MaybeSubstring<'a>, T)> {
        // First pass: scan over the identifier to see how long it is
        loop {
            // Scan a unicode escape sequence. There is at least one because that's
            // what caused us to get on this slow path in the first place.
            if self.code_point == Some('\\') {
                self.step();
                if self.code_point != Some('u') {
                    return Err(self.syntax_error());
                }
                self.step();
                if self.code_point == Some('{') {
                    // Variable-length
                    self.step();
                    while self.code_point != Some('}') {
                        match self.code_point {
                            Some('0'..='9' | 'a'..='f' | 'A'..='F') => self.step(),
                            _ => return Err(self.syntax_error()),
                        }
                    }
                    self.step();
                } else {
                    // Fixed-length
                    for _ in 0..4 {
                        match self.code_point {
                            Some('0'..='9' | 'a'..='f' | 'A'..='F') => self.step(),
                            _ => return Err(self.syntax_error()),
                        }
                    }
                }
                continue;
            }

            // Stop when we reach the end of the identifier
            if !is_identifier_continue(self.code_point) {
                break;
            }
            self.step();
        }

        // Second pass: re-use our existing escape sequence parser
        let decoded = match self.try_to_decode_escape_sequences(self.start, self.raw(), true /* report_errors */) {
            Ok(decoded) => decoded,
            Err(DecodeError::SyntaxErrorAt(end)) => {
                self.end = end;
                return Err(self.syntax_error());
            }
            Err(DecodeError::Panic) => return Err(LexerPanic),
        };
        let text = helpers::utf16_to_string(&decoded);

        // Even though it was escaped, it must still be a valid identifier
        let mut identifier = &text[..];
        if kind == IdentifierKind::PrivateIdentifier {
            identifier = &identifier[1..]; // Skip over the "#"
        }
        if !js_ast::is_identifier(identifier) {
            self.add_range_error(
                Range { loc: Loc { start: self.start as i32 }, len: (self.end - self.start) as i32 },
                format!("Invalid identifier: {}", strconv::quote(&text)),
            );
        }

        // Note: An escape can produce a lone surrogate, which makes the text
        // invalid UTF-8. That was just reported as an error above. Identifiers
        // are strings here, so the lone surrogate is replaced with U+FFFD.
        let is_keyword = keywords(&text).is_some();
        let text = match String::from_utf8(text) {
            Ok(text) => text,
            Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
        };

        // Escaped keywords are not allowed to work as actual keywords, but they are
        // allowed wherever we allow identifiers or keywords. For example:
        //
        //   // This is an error (equivalent to "var var;")
        //   var \u0076\u0061\u0072;
        //
        //   // This is an error (equivalent to "var foo;" except for this rule)
        //   \u0076\u0061\u0072 foo;
        //
        //   // This is a fine (equivalent to "foo.var;")
        //   foo.\u0076\u0061\u0072;
        //
        let identifier = MaybeSubstring { string: Cow::Owned(text), start: ast::Index32::default() };
        if is_keyword {
            Ok((identifier, TEscapedKeyword))
        } else {
            Ok((identifier, TIdentifier))
        }
    }

    fn parse_numeric_literal_or_dot(&mut self) -> LexResult<()> {
        // Number or dot
        let first = self.code_point;
        self.step();

        // Dot without a digit after it
        if first == Some('.') && !is_digit(self.code_point) {
            // "..."
            if self.code_point == Some('.') && self.current < self.contents.len() && self.contents[self.current] == b'.'
            {
                self.step();
                self.step();
                self.token = TDotDotDot;
                return Ok(());
            }

            // "."
            self.token = TDot;
            return Ok(());
        }

        let mut underscore_count = 0;
        let mut last_underscore_end = 0;
        let mut has_dot_or_exponent = first == Some('.');
        let mut is_missing_digit_after_dot = false;
        let mut base = 0.0;
        self.is_legacy_octal_literal = false;

        // Assume this is a number, but potentially change to a bigint later
        self.token = TNumericLiteral;

        // Check for binary, octal, or hexadecimal literal
        if first == Some('0') {
            match self.code_point {
                Some('b' | 'B') => base = 2.0,

                Some('o' | 'O') => base = 8.0,

                Some('x' | 'X') => base = 16.0,

                Some('0'..='7' | '_') => {
                    base = 8.0;
                    self.is_legacy_octal_literal = true;
                }

                Some('8' | '9') => self.is_legacy_octal_literal = true,

                _ => {}
            }
        }

        if base != 0.0 {
            // Integer literal
            let mut is_first = true;
            let mut is_invalid_legacy_octal_literal = false;
            self.number = 0.0;
            if !self.is_legacy_octal_literal {
                self.step();
            }

            loop {
                match self.code_point {
                    Some('_') => {
                        // Cannot have multiple underscores in a row
                        if last_underscore_end > 0 && self.end == last_underscore_end + 1 {
                            return Err(self.syntax_error());
                        }

                        // The first digit must exist
                        if is_first || self.is_legacy_octal_literal {
                            return Err(self.syntax_error());
                        }

                        last_underscore_end = self.end;
                        underscore_count += 1;
                    }

                    Some(c @ ('0' | '1')) => {
                        self.number = self.number * base + (c as u32 - '0' as u32) as f64;
                    }

                    Some(c @ '2'..='7') => {
                        if base == 2.0 {
                            return Err(self.syntax_error());
                        }
                        self.number = self.number * base + (c as u32 - '0' as u32) as f64;
                    }

                    Some(c @ ('8' | '9')) => {
                        if self.is_legacy_octal_literal {
                            is_invalid_legacy_octal_literal = true;
                        } else if base < 10.0 {
                            return Err(self.syntax_error());
                        }
                        self.number = self.number * base + (c as u32 - '0' as u32) as f64;
                    }

                    Some(c @ 'A'..='F') => {
                        if base != 16.0 {
                            return Err(self.syntax_error());
                        }
                        self.number = self.number * base + (c as u32 + 10 - 'A' as u32) as f64;
                    }

                    Some(c @ 'a'..='f') => {
                        if base != 16.0 {
                            return Err(self.syntax_error());
                        }
                        self.number = self.number * base + (c as u32 + 10 - 'a' as u32) as f64;
                    }

                    _ => {
                        // The first digit must exist
                        if is_first {
                            return Err(self.syntax_error());
                        }

                        break;
                    }
                }

                self.step();
                is_first = false;
            }

            let is_big_integer_literal = self.code_point == Some('n') && !has_dot_or_exponent;

            // Slow path: do we need to re-scan the input as text?
            if is_big_integer_literal || is_invalid_legacy_octal_literal {
                let mut text = self.raw_identifier();

                // Can't use a leading zero for bigint literals
                if is_big_integer_literal && self.is_legacy_octal_literal {
                    return Err(self.syntax_error());
                }

                // Filter out underscores
                if underscore_count > 0 {
                    text = MaybeSubstring {
                        string: Cow::Owned(text.string.chars().filter(|&c| c != '_').collect()),
                        start: ast::Index32::default(),
                    };
                }

                // Store bigints as text to avoid precision loss
                if is_big_integer_literal {
                    self.set_identifier(text);
                } else if is_invalid_legacy_octal_literal {
                    // Legacy octal literals may turn out to be a base 10 literal after all
                    self.number = parse_float(&text.string);
                }
            }
        } else {
            // Floating-point literal
            let is_invalid_legacy_octal_literal = first == Some('0') && matches!(self.code_point, Some('8' | '9'));

            // Initial digits
            loop {
                if !is_digit(self.code_point) {
                    if self.code_point != Some('_') {
                        break;
                    }

                    // Cannot have multiple underscores in a row
                    if last_underscore_end > 0 && self.end == last_underscore_end + 1 {
                        return Err(self.syntax_error());
                    }

                    // The specification forbids underscores in this case
                    if is_invalid_legacy_octal_literal {
                        return Err(self.syntax_error());
                    }

                    last_underscore_end = self.end;
                    underscore_count += 1;
                }
                self.step();
            }

            // Fractional digits
            if first != Some('.') && self.code_point == Some('.') {
                // An underscore must not come last
                if last_underscore_end > 0 && self.end == last_underscore_end + 1 {
                    self.end -= 1;
                    return Err(self.syntax_error());
                }

                has_dot_or_exponent = true;
                self.step();
                if self.code_point == Some('_') {
                    return Err(self.syntax_error());
                }
                is_missing_digit_after_dot = true;
                loop {
                    if is_digit(self.code_point) {
                        is_missing_digit_after_dot = false;
                    } else {
                        if self.code_point != Some('_') {
                            break;
                        }

                        // Cannot have multiple underscores in a row
                        if last_underscore_end > 0 && self.end == last_underscore_end + 1 {
                            return Err(self.syntax_error());
                        }

                        last_underscore_end = self.end;
                        underscore_count += 1;
                    }
                    self.step();
                }
            }

            // Exponent
            if self.code_point == Some('e') || self.code_point == Some('E') {
                // An underscore must not come last
                if last_underscore_end > 0 && self.end == last_underscore_end + 1 {
                    self.end -= 1;
                    return Err(self.syntax_error());
                }

                has_dot_or_exponent = true;
                self.step();
                if self.code_point == Some('+') || self.code_point == Some('-') {
                    self.step();
                }
                if !is_digit(self.code_point) {
                    return Err(self.syntax_error());
                }
                loop {
                    if !is_digit(self.code_point) {
                        if self.code_point != Some('_') {
                            break;
                        }

                        // Cannot have multiple underscores in a row
                        if last_underscore_end > 0 && self.end == last_underscore_end + 1 {
                            return Err(self.syntax_error());
                        }

                        last_underscore_end = self.end;
                        underscore_count += 1;
                    }
                    self.step();
                }
            }

            // Take a slice of the text to parse
            let mut text = self.raw_identifier();

            // Filter out underscores
            if underscore_count > 0 {
                text = MaybeSubstring {
                    string: Cow::Owned(text.string.chars().filter(|&c| c != '_').collect()),
                    start: ast::Index32::default(),
                };
            }

            if self.code_point == Some('n') && !has_dot_or_exponent {
                // The only bigint literal that can start with 0 is "0n"
                if text.string.len() > 1 && first == Some('0') {
                    return Err(self.syntax_error());
                }

                // Store bigints as text to avoid precision loss
                self.set_identifier(text);
            } else if !has_dot_or_exponent && self.end - self.start < 10 {
                // Parse a 32-bit integer (very fast path)
                let mut number: u32 = 0;
                for c in text.string.bytes() {
                    number = number.wrapping_mul(10).wrapping_add((c as u32).wrapping_sub('0' as u32));
                }
                self.number = number as f64;
            } else {
                // Parse a double-precision floating-point number
                self.number = parse_float(&text.string);
            }
        }

        // An underscore must not come last
        if last_underscore_end > 0 && self.end == last_underscore_end + 1 {
            self.end -= 1;
            return Err(self.syntax_error());
        }

        // Handle bigint literals after the underscore-at-end check above
        if self.code_point == Some('n') && !has_dot_or_exponent {
            self.token = TBigIntegerLiteral;
            self.step();
        }

        // Identifiers can't occur immediately after numbers
        if is_identifier_start(self.code_point) {
            return Err(self.syntax_error());
        }

        // None of these are allowed in JSON
        if self.json == JSON
            && (first == Some('.') || base != 0.0 || underscore_count > 0 || is_missing_digit_after_dot)
        {
            return Err(self.unexpected());
        }
        Ok(())
    }

    // This is the "validateAndStep" closure from "ScanRegExp" in the Go code
    fn scan_reg_exp_validate_and_step(&mut self) -> LexResult<()> {
        if self.code_point == Some('\\') {
            self.step();
        }

        match self.code_point {
            // "None" indicates the end of the file, and newlines aren't allowed in regular expressions
            None | Some('\r' | '\n' | '\u{2028}' | '\u{2029}') => {
                self.add_range_error(
                    Range { loc: Loc { start: self.end as i32 }, len: 0 },
                    "Unterminated regular expression",
                );
                return Err(LexerPanic);
            }

            _ => self.step(),
        }
        Ok(())
    }

    pub fn scan_reg_exp(&mut self) -> LexResult<()> {
        loop {
            match self.code_point {
                Some('/') => {
                    self.step();
                    let mut bits: u32 = 0;
                    while is_identifier_continue(self.code_point) {
                        match self.code_point {
                            Some(c @ ('d' | 'g' | 'i' | 'm' | 's' | 'u' | 'v' | 'y')) => {
                                let bit = 1u32 << (c as u32 - 'a' as u32);
                                if (bit & bits) != 0 {
                                    // Reject duplicate flags
                                    let mut r1 = Range { loc: Loc { start: self.start as i32 }, len: 1 };
                                    let r2 = Range { loc: Loc { start: self.end as i32 }, len: 1 };
                                    while r1.loc.start < r2.loc.start && self.contents[r1.loc.start as usize] != c as u8
                                    {
                                        r1.loc.start += 1;
                                    }
                                    let notes = vec![self.tracker.msg_data(r1, format!("The first \"{c}\" was here:"))];
                                    self.log.add_error_with_notes(
                                        Some(&mut self.tracker),
                                        r2,
                                        format!("Duplicate flag \"{c}\" in regular expression"),
                                        notes,
                                    );
                                } else {
                                    bits |= bit;
                                }
                                self.step();
                            }

                            _ => return Err(self.syntax_error()),
                        }
                    }
                    return Ok(());
                }

                Some('[') => {
                    self.step();
                    while self.code_point != Some(']') {
                        self.scan_reg_exp_validate_and_step()?;
                    }
                    self.step();
                }

                _ => self.scan_reg_exp_validate_and_step()?,
            }
        }
    }

    // See "DecodeError" for how this fails. It only fails with
    // "DecodeError::Panic" when "report_errors" is true.
    fn try_to_decode_escape_sequences(
        &mut self,
        start: usize,
        text: &[u8],
        report_errors: bool,
    ) -> Result<Vec<u16>, DecodeError> {
        let mut decoded: Vec<u16> = Vec::new();
        let mut i = 0;

        // Note: Code points are "i32" in this function because that's what
        // they are in Go, and an escape sequence with too many digits relies
        // on how that overflows.
        while i < text.len() {
            let (c, width) = utf8::decode_rune(&text[i..]);
            let mut c = c as i32;
            i += width;

            match c {
                0x0D /* '\r' */ => {
                    // From the specification:
                    //
                    // 11.8.6.1 Static Semantics: TV and TRV
                    //
                    // TV excludes the code units of LineContinuation while TRV includes
                    // them. <CR><LF> and <CR> LineTerminatorSequences are normalized to
                    // <LF> for both TV and TRV. An explicit EscapeSequence is needed to
                    // include a <CR> or <CR><LF> sequence.

                    // Convert '\r\n' into '\n'
                    if i < text.len() && text[i] == b'\n' {
                        i += 1;
                    }

                    // Convert '\r' into '\n'
                    decoded.push('\n' as u16);
                    continue;
                }

                0x5C /* '\\' */ => {
                    let (c2, width2) = utf8::decode_rune(&text[i..]);
                    i += width2;

                    match c2 {
                        'b' => {
                            decoded.push(0x08);
                            continue;
                        }

                        'f' => {
                            decoded.push(0x0C);
                            continue;
                        }

                        'n' => {
                            decoded.push('\n' as u16);
                            continue;
                        }

                        'r' => {
                            decoded.push('\r' as u16);
                            continue;
                        }

                        't' => {
                            decoded.push('\t' as u16);
                            continue;
                        }

                        'v' => {
                            if self.json == JSON {
                                return Err(DecodeError::SyntaxErrorAt(start + i - width2));
                            }

                            decoded.push(0x0B);
                            continue;
                        }

                        '0'..='7' => {
                            let octal_start = i - 2;
                            if self.json == JSON {
                                return Err(DecodeError::SyntaxErrorAt(start + i - width2));
                            }

                            // 1-3 digit octal
                            let mut is_bad = false;
                            let mut value = c2 as i32 - '0' as i32;
                            let (c3, width3) = utf8::decode_rune(&text[i..]);
                            match c3 {
                                '0'..='7' => {
                                    value = value * 8 + c3 as i32 - '0' as i32;
                                    i += width3;
                                    let (c4, width4) = utf8::decode_rune(&text[i..]);
                                    match c4 {
                                        '0'..='7' => {
                                            let temp = value * 8 + c4 as i32 - '0' as i32;
                                            if temp < 256 {
                                                value = temp;
                                                i += width4;
                                            }
                                        }
                                        '8' | '9' => is_bad = true,
                                        _ => {}
                                    }
                                }
                                '8' | '9' => is_bad = true,
                                _ => {}
                            }
                            c = value;

                            // Forbid the use of octal literals other than "\0"
                            if is_bad || &text[octal_start..i] != b"\\0" {
                                self.legacy_octal_loc = Loc { start: (start + octal_start) as i32 };
                            }
                        }

                        '8' | '9' => {
                            c = c2 as i32;

                            // Forbid the invalid octal literals "\8" and "\9"
                            self.legacy_octal_loc = Loc { start: (start + i - 2) as i32 };
                        }

                        'x' => {
                            if self.json == JSON {
                                return Err(DecodeError::SyntaxErrorAt(start + i - width2));
                            }

                            // 2-digit hexadecimal
                            let mut value: i32 = 0;
                            for _ in 0..2 {
                                let (c3, width3) = utf8::decode_rune(&text[i..]);
                                i += width3;
                                match c3.to_digit(16) {
                                    Some(digit) => value = (value * 16) | digit as i32,
                                    None => return Err(DecodeError::SyntaxErrorAt(start + i - width3)),
                                }
                            }
                            c = value;
                        }

                        'u' => {
                            // Unicode
                            let mut value: i32 = 0;

                            // Check the first character
                            let (mut c3, mut width3) = utf8::decode_rune(&text[i..]);
                            i += width3;

                            if c3 == '{' {
                                if self.json == JSON {
                                    return Err(DecodeError::SyntaxErrorAt(start + i - width2));
                                }

                                // Variable-length
                                let hex_start = i - width - width2 - width3;
                                let mut is_first = true;
                                let mut is_out_of_range = false;
                                loop {
                                    (c3, width3) = utf8::decode_rune(&text[i..]);
                                    i += width3;

                                    match c3 {
                                        '}' => {
                                            if is_first {
                                                return Err(DecodeError::SyntaxErrorAt(start + i - width3));
                                            }
                                            break;
                                        }
                                        _ => match c3.to_digit(16) {
                                            Some(digit) => value = value.wrapping_mul(16) | (digit as i32),
                                            None => return Err(DecodeError::SyntaxErrorAt(start + i - width3)),
                                        },
                                    }

                                    if value > utf8::MAX_RUNE as i32 {
                                        is_out_of_range = true;
                                    }

                                    is_first = false;
                                }

                                if is_out_of_range && report_errors {
                                    self.add_range_error(
                                        Range {
                                            loc: Loc { start: (start + hex_start) as i32 },
                                            len: (i - hex_start) as i32,
                                        },
                                        "Unicode escape sequence is out of range",
                                    );
                                    return Err(DecodeError::Panic);
                                }
                            } else {
                                // Fixed-length
                                for j in 0..4 {
                                    match c3.to_digit(16) {
                                        Some(digit) => value = (value * 16) | digit as i32,
                                        None => return Err(DecodeError::SyntaxErrorAt(start + i - width3)),
                                    }

                                    if j < 3 {
                                        (c3, width3) = utf8::decode_rune(&text[i..]);
                                        i += width3;
                                    }
                                }
                            }
                            c = value;
                        }

                        '\r' => {
                            if self.json == JSON {
                                return Err(DecodeError::SyntaxErrorAt(start + i - width2));
                            }

                            // Ignore line continuations. A line continuation is not an escaped newline.
                            if i < text.len() && text[i] == b'\n' {
                                // Make sure Windows CRLF counts as a single newline
                                i += 1;
                            }
                            continue;
                        }

                        '\n' | '\u{2028}' | '\u{2029}' => {
                            if self.json == JSON {
                                return Err(DecodeError::SyntaxErrorAt(start + i - width2));
                            }

                            // Ignore line continuations. A line continuation is not an escaped newline.
                            continue;
                        }

                        _ => {
                            if self.json == JSON && !matches!(c2, '"' | '\\' | '/') {
                                return Err(DecodeError::SyntaxErrorAt(start + i - width2));
                            }

                            c = c2 as i32;
                        }
                    }
                }

                _ => {}
            }

            if c <= 0xFFFF {
                decoded.push(c as u16);
            } else {
                c -= 0x10000;
                decoded.push((0xD800 + ((c >> 10) & 0x3FF)) as u16);
                decoded.push((0xDC00 + (c & 0x3FF)) as u16);
            }
        }

        Ok(decoded)
    }

    pub fn rescan_close_brace_as_template_token(&mut self) -> LexResult<()> {
        if self.token != TCloseBrace {
            return Err(self.expected(TCloseBrace));
        }

        self.rescan_close_brace_as_template_token = true;
        self.code_point = Some('`');
        self.current = self.end;
        self.end -= 1;
        self.next()?;
        self.rescan_close_brace_as_template_token = false;
        Ok(())
    }

    #[inline(always)]
    fn step(&mut self) {
        if let Some(&b) = self.contents.get(self.current) {
            if b < 0x80 {
                // Track the approximate number of newlines in the file so we can preallocate
                // the line offset table in the printer for source maps.
                if b == b'\n' {
                    self.approximate_newline_count += 1;
                }
                self.code_point = Some(b as char);
                self.end = self.current;
                self.current += 1;
                return;
            }
        }
        self.step_non_ascii_or_eof();
    }

    #[cold]
    fn step_non_ascii_or_eof(&mut self) {
        let (code_point, width) = utf8::decode_rune(&self.contents[self.current..]);

        // Use "None" to indicate the end of the file
        let code_point = if width == 0 { None } else { Some(code_point) };

        if code_point == Some('\n') {
            self.approximate_newline_count += 1;
        }

        self.code_point = code_point;
        self.end = self.current;
        self.current += width;
    }

    fn add_range_error(&mut self, r: Range, text: impl Into<String>) {
        // Don't report multiple errors in the same spot
        if r.loc == self.prev_error_loc {
            return;
        }
        self.prev_error_loc = r.loc;

        if !self.is_log_disabled {
            self.log.add_error(Some(&mut self.tracker), r, text);
        }
    }

    fn add_range_error_with_suggestion(&mut self, r: Range, text: impl Into<String>, suggestion: &str) {
        // Don't report multiple errors in the same spot
        if r.loc == self.prev_error_loc {
            return;
        }
        self.prev_error_loc = r.loc;

        if !self.is_log_disabled {
            let mut data = self.tracker.msg_data(r, text);
            if let Some(location) = &mut data.location {
                location.suggestion = suggestion.to_string();
            }
            self.log.add_msg(logger::Msg { kind: logger::Error, data, ..Default::default() });
        }
    }

    pub fn add_range_error_with_notes(&mut self, r: Range, text: impl Into<String>, notes: Vec<MsgData>) {
        // Don't report multiple errors in the same spot
        if r.loc == self.prev_error_loc {
            return;
        }
        self.prev_error_loc = r.loc;

        if !self.is_log_disabled {
            self.log.add_error_with_notes(Some(&mut self.tracker), r, text, notes);
        }
    }

    fn scan_comment_text(&mut self) {
        let text = &self.contents[self.start..self.end];
        let mut has_legal_annotation = text.len() > 2 && text[2] == b'!';
        let is_multi_line_comment = text[1] == b'*';
        let mut omit_from_general_comment_preservation = false;

        // Save the original comment text so we can subtract comments from the
        // character frequency analysis used by symbol minification
        self.all_comments.push(self.range());

        // Omit the trailing "*/" from the checks below
        let mut end_of_comment_text = text.len();
        if is_multi_line_comment {
            end_of_comment_text -= 2;
        }

        for i in 0..text.len() {
            match text[i] {
                b'#' => {
                    let rest = &text[i + 1..end_of_comment_text];
                    if has_prefix_with_word_boundary(rest, "__PURE__") {
                        omit_from_general_comment_preservation = true;
                        self.has_comment_before |= PURE_COMMENT_BEFORE;
                    } else if has_prefix_with_word_boundary(rest, "__KEY__") {
                        omit_from_general_comment_preservation = true;
                        self.has_comment_before |= KEY_COMMENT_BEFORE;
                    } else if has_prefix_with_word_boundary(rest, "__NO_SIDE_EFFECTS__") {
                        omit_from_general_comment_preservation = true;
                        self.has_comment_before |= NO_SIDE_EFFECTS_COMMENT_BEFORE;
                    } else if i == 2 && rest.starts_with(b" sourceMappingURL=") {
                        if let Some(arg) = scan_for_pragma_arg(
                            PragmaArg::PragmaNoSpaceFirst,
                            self.start + i + 1,
                            " sourceMappingURL=",
                            rest,
                        ) {
                            omit_from_general_comment_preservation = true;
                            self.source_mapping_url = arg;
                        }
                    }
                }

                b'@' => {
                    let rest = &text[i + 1..end_of_comment_text];
                    if has_prefix_with_word_boundary(rest, "__PURE__") {
                        omit_from_general_comment_preservation = true;
                        self.has_comment_before |= PURE_COMMENT_BEFORE;
                    } else if has_prefix_with_word_boundary(rest, "__KEY__") {
                        omit_from_general_comment_preservation = true;
                        self.has_comment_before |= KEY_COMMENT_BEFORE;
                    } else if has_prefix_with_word_boundary(rest, "__NO_SIDE_EFFECTS__") {
                        omit_from_general_comment_preservation = true;
                        self.has_comment_before |= NO_SIDE_EFFECTS_COMMENT_BEFORE;
                    } else if has_prefix_with_word_boundary(rest, "preserve")
                        || has_prefix_with_word_boundary(rest, "license")
                    {
                        has_legal_annotation = true;
                    } else if has_prefix_with_word_boundary(rest, "jsx") {
                        if let Some(arg) =
                            scan_for_pragma_arg(PragmaArg::PragmaSkipSpaceFirst, self.start + i + 1, "jsx", rest)
                        {
                            self.jsx_factory_pragma_comment = arg;
                        }
                    } else if has_prefix_with_word_boundary(rest, "jsxFrag") {
                        if let Some(arg) =
                            scan_for_pragma_arg(PragmaArg::PragmaSkipSpaceFirst, self.start + i + 1, "jsxFrag", rest)
                        {
                            self.jsx_fragment_pragma_comment = arg;
                        }
                    } else if has_prefix_with_word_boundary(rest, "jsxRuntime") {
                        if let Some(arg) =
                            scan_for_pragma_arg(PragmaArg::PragmaSkipSpaceFirst, self.start + i + 1, "jsxRuntime", rest)
                        {
                            self.jsx_runtime_pragma_comment = arg;
                        }
                    } else if has_prefix_with_word_boundary(rest, "jsxImportSource") {
                        if let Some(arg) = scan_for_pragma_arg(
                            PragmaArg::PragmaSkipSpaceFirst,
                            self.start + i + 1,
                            "jsxImportSource",
                            rest,
                        ) {
                            self.jsx_import_source_pragma_comment = arg;
                        }
                    } else if i == 2 && rest.starts_with(b" sourceMappingURL=") {
                        if let Some(arg) = scan_for_pragma_arg(
                            PragmaArg::PragmaNoSpaceFirst,
                            self.start + i + 1,
                            " sourceMappingURL=",
                            rest,
                        ) {
                            omit_from_general_comment_preservation = true;
                            self.source_mapping_url = arg;
                        }
                    }
                }

                _ => {}
            }
        }

        if has_legal_annotation {
            self.push_comment(true);
        }

        if !omit_from_general_comment_preservation {
            self.push_comment(false);
        }
    }
}

pub fn range_of_identifier(source: &Source, loc: Loc) -> Range {
    let text = &source.contents[loc.start as usize..];
    if text.is_empty() {
        return Range { loc, len: 0 };
    }

    let mut i = 0;
    let (mut c, _) = utf8::decode_rune(&text[i..]);

    // Handle private names
    if c == '#' {
        i += 1;
        (c, _) = utf8::decode_rune(&text[i..]);
    }

    if js_ast::is_identifier_start(c) || c == '\\' {
        // Search for the end of the identifier
        while i < text.len() {
            let (c2, width2) = utf8::decode_rune(&text[i..]);
            if c2 == '\\' {
                i += width2;

                // Skip over bracketed unicode escapes such as "\u{10000}"
                if i + 2 < text.len() && text[i] == b'u' && text[i + 1] == b'{' {
                    i += 2;
                    while i < text.len() {
                        if text[i] == b'}' {
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                }
            } else if !js_ast::is_identifier_continue(c2) {
                return Range { loc, len: i as i32 };
            } else {
                i += width2;
            }
        }
    }

    // When minifying, this identifier may have originally been a string
    source.range_of_string(loc)
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum KeyOrValue {
    KeyRange,
    ValueRange,
    KeyAndValueRange,
}

pub fn range_of_import_assert_or_with(
    source: &Source,
    assert_or_with: &ast::AssertOrWithEntry,
    which: KeyOrValue,
) -> Range {
    if which == KeyRange {
        return range_of_identifier(source, assert_or_with.key_loc);
    }
    if which == ValueRange {
        return source.range_of_string(assert_or_with.value_loc);
    }
    let loc = range_of_identifier(source, assert_or_with.key_loc).loc;
    Range { loc, len: source.range_of_string(assert_or_with.value_loc).end() - loc.start }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum IdentifierKind {
    NormalIdentifier,
    PrivateIdentifier,
}

fn decode_jsx_entities(decoded: &mut Vec<u16>, text: &[u8]) {
    let mut i = 0;

    while i < text.len() {
        let (c, width) = utf8::decode_rune(&text[i..]);
        let mut c = c as i32;
        i += width;

        if c == '&' as i32 {
            if let Some(length) = text[i..].iter().position(|&b| b == b';') {
                if length > 0 {
                    let entity = &text[i..i + length];
                    if entity[0] == b'#' {
                        let mut number = &entity[1..];
                        let mut base = 10;
                        if number.len() > 1 && number[0] == b'x' {
                            number = &number[1..];
                            base = 16;
                        }

                        // This is Go's "strconv.ParseInt(number, base, 32)", which
                        // accepts a leading sign. A negative value isn't rejected.
                        if let Some(value) =
                            std::str::from_utf8(number).ok().and_then(|number| i32::from_str_radix(number, base).ok())
                        {
                            c = value;
                            i += length + 1;
                        }
                    } else if let Some(value) = jsx_entity(entity) {
                        c = value as i32;
                        i += length + 1;
                    }
                }
            }
        }

        if c <= 0xFFFF {
            decoded.push(c as u16);
        } else {
            c -= 0x10000;
            decoded.push((0xD800 + ((c >> 10) & 0x3FF)) as u16);
            decoded.push((0xDC00 + (c & 0x3FF)) as u16);
        }
    }
}

fn fix_whitespace_and_decode_jsx_entities(text: &[u8]) -> Vec<u16> {
    let mut after_last_non_whitespace: Option<usize> = None;
    let mut decoded: Vec<u16> = Vec::new();
    let mut i = 0;

    // Trim whitespace off the end of the first line
    let mut first_non_whitespace: Option<usize> = Some(0);

    // Split into lines
    while i < text.len() {
        let (c, width) = utf8::decode_rune(&text[i..]);

        match c {
            '\r' | '\n' | '\u{2028}' | '\u{2029}' => {
                // Newline
                if let (Some(first), Some(after_last)) = (first_non_whitespace, after_last_non_whitespace) {
                    if !decoded.is_empty() {
                        decoded.push(' ' as u16);
                    }

                    // Trim whitespace off the start and end of lines in the middle
                    decode_jsx_entities(&mut decoded, &text[first..after_last]);
                }

                // Reset for the next line
                first_non_whitespace = None;
            }

            '\t' | ' ' => {
                // Whitespace
            }

            _ => {
                // Check for unusual whitespace characters
                if !js_ast::is_whitespace(c) {
                    after_last_non_whitespace = Some(i + width);
                    if first_non_whitespace.is_none() {
                        first_non_whitespace = Some(i);
                    }
                }
            }
        }

        i += width;
    }

    if let Some(first) = first_non_whitespace {
        if !decoded.is_empty() {
            decoded.push(' ' as u16);
        }

        // Trim whitespace off the start of the last line
        decode_jsx_entities(&mut decoded, &text[first..]);
    }

    decoded
}

fn has_prefix_with_word_boundary(text: &[u8], prefix: &str) -> bool {
    let t = text.len();
    let p = prefix.len();
    if t >= p && &text[..p] == prefix.as_bytes() {
        if t == p {
            return true;
        }
        let (c, _) = utf8::decode_rune(&text[p..]);
        if !js_ast::is_identifier_continue(c) {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PragmaArg {
    PragmaNoSpaceFirst,
    PragmaSkipSpaceFirst,
}

fn scan_for_pragma_arg(kind: PragmaArg, start: usize, pragma: &str, text: &[u8]) -> Option<Span> {
    let mut text = &text[pragma.len()..];
    let mut start = start + pragma.len();

    if text.is_empty() {
        return None;
    }

    // One or more whitespace characters
    let (mut c, mut width) = utf8::decode_rune(text);
    if kind == PragmaArg::PragmaSkipSpaceFirst {
        if !js_ast::is_whitespace(c) {
            return None;
        }
        while js_ast::is_whitespace(c) {
            text = &text[width..];
            start += width;
            if text.is_empty() {
                return None;
            }
            (c, width) = utf8::decode_rune(text);
        }
    }

    // One or more non-whitespace characters
    let mut i = 0;
    while !js_ast::is_whitespace(c) {
        i += width;
        if i >= text.len() {
            break;
        }
        (c, width) = utf8::decode_rune(&text[i..]);
        if js_ast::is_whitespace(c) {
            break;
        }
    }

    // Note: Pragma arguments end up being used as names and paths, which are
    // strings here. Invalid UTF-8 is replaced with U+FFFD.
    Some(Span {
        text: String::from_utf8_lossy(&text[..i]).into_owned(),
        range: Range { loc: Loc { start: start as i32 }, len: i as i32 },
    })
}
