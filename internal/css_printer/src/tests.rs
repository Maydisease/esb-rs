//! The parser-independent test from css_printer_test.go.
use super::*;

#[test]
fn string_quote() {
    let symbols = ast::new_symbol_map(0);
    for (value, expected) in [
        ("", "\"\""),
        ("foo", "\"foo\""),
        ("f\"o", "'f\"o'"),
        ("f'\"'o", "\"f'\\\"'o\""),
        ("f\"'\"o", "'f\"\\'\"o'"),
        ("f\\o", "\"f\\\\o\""),
        ("f\ro", "\"f\\do\""),
        ("f\no", "\"f\\ao\""),
        ("f\x0co", "\"f\\co\""),
        ("f\r\no", "\"f\\d\\ao\""),
        ("f\r0", "\"f\\d 0\""),
        ("f\n0", "\"f\\a 0\""),
        ("f\n ", "\"f\\a  \""),
        ("f\n\t", "\"f\\a \t\""),
        ("f\nf", "\"f\\a f\""),
        ("f\nF", "\"f\\a F\""),
        ("f\ng", "\"f\\ag\""),
        ("f\nG", "\"f\\aG\""),
        ("f\x01o", "\"f\x01o\""),
        ("f\to", "\"f\to\""),
        ("</script>", "\"</script>\""),
        ("</style>", "\"<\\/style>\""),
        ("</style", "\"<\\/style\""),
        ("</STYLE", "\"<\\/STYLE\""),
        ("</StYlE", "\"<\\/StYlE\""),
        (">/style", "\">/style\""),
        (">/STYLE", "\">/STYLE\""),
        (">/StYlE", "\">/StYlE\""),
    ] {
        let mut p = Printer::new(&symbols, &[], Options::default());
        p.print_quoted(value.as_bytes(), PrintQuotedFlags(0));
        assert_eq!(p.css, expected.as_bytes(), "{value:?}");
    }
}

#[test]
fn malformed_utf8_in_names_and_strings() {
    let symbols = ast::new_symbol_map(0);
    let mut printer = Printer::new(&symbols, &[], Options::default());
    // Go ranges over the identifier one rune at a time, but copies unescaped
    // runs of a quoted string directly from the original bytes.
    printer.print_ident(b"a\xe2\x82", IdentNormal, CanDiscardWhitespaceAfter);
    printer.print_quoted(b"a\xe2\x82", PrintQuotedFlags(0));
    assert_eq!(printer.css, b"a\xef\xbf\xbd\xef\xbf\xbd\"a\xe2\x82\"");
}
