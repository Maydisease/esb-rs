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
