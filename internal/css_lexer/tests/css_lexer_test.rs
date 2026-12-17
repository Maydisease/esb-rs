//! Port of esbuild's "internal/css_lexer/css_lexer_test.go".

use esbuild_css_lexer::*;

fn lex_token(contents: &str) -> (T, String) {
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let result = tokenize(&log, &test_util::source_for_test(contents), Options::default());
    if let Some(t) = result.tokens.first() {
        return (t.kind, String::from_utf8(t.decoded_text(contents.as_bytes()).into_owned()).unwrap());
    }
    (TEndOfFile, String::new())
}

fn lexer_error(contents: &str) -> String {
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    tokenize(&log, &test_util::source_for_test(contents), Options::default());
    let mut text = String::new();
    for msg in log.done() {
        text.push_str(&msg.string(&logger::OutputOptions::default(), logger::TerminalInfo::default()));
    }
    text
}

#[test]
fn test_tokens() {
    let expected = [
        ("", "end of file", TEndOfFile),
        ("@media", "@-keyword", TAtKeyword),
        ("url(x y", "bad URL token", TBadURL),
        ("-->", "\"-->\"", TCDC),
        ("<!--", "\"<!--\"", TCDO),
        ("}", "\"}\"", TCloseBrace),
        ("]", "\"]\"", TCloseBracket),
        (")", "\")\"", TCloseParen),
        (":", "\":\"", TColon),
        (",", "\",\"", TComma),
        ("?", "delimiter", TDelim),
        ("&", "\"&\"", TDelimAmpersand),
        ("*", "\"*\"", TDelimAsterisk),
        ("|", "\"|\"", TDelimBar),
        ("^", "\"^\"", TDelimCaret),
        ("$", "\"$\"", TDelimDollar),
        (".", "\".\"", TDelimDot),
        ("=", "\"=\"", TDelimEquals),
        ("!", "\"!\"", TDelimExclamation),
        (">", "\">\"", TDelimGreaterThan),
        ("+", "\"+\"", TDelimPlus),
        ("/", "\"/\"", TDelimSlash),
        ("~", "\"~\"", TDelimTilde),
        ("1px", "dimension", TDimension),
        ("max(", "function token", TFunction),
        ("#name", "hash token", THash),
        ("name", "identifier", TIdent),
        ("123", "number", TNumber),
        ("{", "\"{\"", TOpenBrace),
        ("[", "\"[\"", TOpenBracket),
        ("(", "\"(\"", TOpenParen),
        ("50%", "percentage", TPercentage),
        (";", "\";\"", TSemicolon),
        ("'abc'", "string token", TString),
        ("url(test)", "URL token", TURL),
        (" ", "whitespace", TWhitespace),
    ];

    for (contents, text, token) in expected {
        let (kind, _) = lex_token(contents);
        test_util::assert_equal(kind, token);

        // The Go test has this text but never checks it
        test_util::assert_equal(token.string(), text);
    }
}

#[test]
fn test_string_parsing() {
    #[track_caller]
    fn contents_of_string_token(contents: &str) -> String {
        let (kind, text) = lex_token(contents);
        test_util::assert_equal(kind, TString);
        text
    }
    test_util::assert_equal(contents_of_string_token("\"foo\""), "foo");
    test_util::assert_equal(contents_of_string_token("\"f\\oo\""), "foo");
    test_util::assert_equal(contents_of_string_token("\"f\\\"o\""), "f\"o");
    test_util::assert_equal(contents_of_string_token("\"f\\\\o\""), "f\\o");
    test_util::assert_equal(contents_of_string_token("\"f\\\no\""), "fo");
    test_util::assert_equal(contents_of_string_token("\"f\\\ro\""), "fo");
    test_util::assert_equal(contents_of_string_token("\"f\\\r\no\""), "fo");
    test_util::assert_equal(contents_of_string_token("\"f\\\x0Co\""), "fo");
    test_util::assert_equal(contents_of_string_token("\"f\\6fo\""), "foo");
    test_util::assert_equal(contents_of_string_token("\"f\\6f o\""), "foo");
    test_util::assert_equal(contents_of_string_token("\"f\\6f  o\""), "fo o");
    test_util::assert_equal(contents_of_string_token("\"f\\fffffffo\""), "f\u{FFFD}fo");
    test_util::assert_equal(contents_of_string_token("\"f\\10abcdeo\""), "f\u{10ABCD}eo");
}

#[test]
fn test_url_parsing() {
    #[track_caller]
    fn contents_of_url_token(expected: T, contents: &str) -> String {
        let (kind, text) = lex_token(contents);
        test_util::assert_equal(kind, expected);
        text
    }
    test_util::assert_equal(contents_of_url_token(TURL, "url(foo)"), "foo");
    test_util::assert_equal(contents_of_url_token(TURL, "url(  foo\t\t)"), "foo");
    test_util::assert_equal(contents_of_url_token(TURL, "url(f\\oo)"), "foo");
    test_util::assert_equal(contents_of_url_token(TURL, "url(f\\\"o)"), "f\"o");
    test_util::assert_equal(contents_of_url_token(TURL, "url(f\\'o)"), "f'o");
    test_util::assert_equal(contents_of_url_token(TURL, "url(f\\)o)"), "f)o");
    test_util::assert_equal(contents_of_url_token(TURL, "url(f\\6fo)"), "foo");
    test_util::assert_equal(contents_of_url_token(TURL, "url(f\\6f o)"), "foo");
    test_util::assert_equal(contents_of_url_token(TBadURL, "url(f\\6f  o)"), "url(f\\6f  o)");
}

#[test]
fn test_comment() {
    test_util::assert_equal_with_diff(
        &lexer_error("/*"),
        "<stdin>: ERROR: Expected \"*/\" to terminate multi-line comment\n<stdin>: NOTE: The multi-line comment starts here:\n",
    );
    test_util::assert_equal_with_diff(
        &lexer_error("/*/"),
        "<stdin>: ERROR: Expected \"*/\" to terminate multi-line comment\n<stdin>: NOTE: The multi-line comment starts here:\n",
    );
    test_util::assert_equal_with_diff(&lexer_error("/**/"), "");
    test_util::assert_equal_with_diff(
        &lexer_error("//"),
        "<stdin>: WARNING: Comments in CSS use \"/* ... */\" instead of \"//\"\n",
    );
}

#[test]
fn test_string() {
    test_util::assert_equal_with_diff(&lexer_error("'"), "<stdin>: WARNING: Unterminated string token\n");
    test_util::assert_equal_with_diff(&lexer_error("\""), "<stdin>: WARNING: Unterminated string token\n");
    test_util::assert_equal_with_diff(&lexer_error("'\\'"), "<stdin>: WARNING: Unterminated string token\n");
    test_util::assert_equal_with_diff(&lexer_error("\"\\\""), "<stdin>: WARNING: Unterminated string token\n");
    test_util::assert_equal_with_diff(&lexer_error("''"), "");
    test_util::assert_equal_with_diff(&lexer_error("\"\""), "");
}

#[test]
fn test_bom() {
    // A byte order mark should not be parsed as an identifier
    let (kind, _) = lex_token("\u{FEFF}.");
    test_util::assert_equal(kind, TDelimDot);
}
