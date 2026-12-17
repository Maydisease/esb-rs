//! Port of internal/css_parser/css_parser_test.go.

use arena::Arena;
use compat::{css_prefix_data, CSSFeature, Chrome, Edge, Firefox, Opera, Safari, Semver, IE, IOS};
use config::{Loader, LoaderCSS, LoaderLocalCSS, Options};
use esbuild_css_parser::{options_from_config, parse};
use logger::{new_defer_log, DeferLogNoVerboseOrDebug, OutputOptions, TerminalInfo};
use test_util::{assert_equal_with_diff, source_for_test};

#[track_caller]
fn expect_printed_common(contents: &str, expected: &str, expected_log: &str, loader: Loader, options: Options<'_>) {
    let arena = Arena::new();
    let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let mut tree = parse(arena.alloc(), &log, &source_for_test(contents), options_from_config(loader, &options));
    let msgs = log.done();
    let mut text = String::new();
    for msg in msgs {
        text.push_str(&msg.string(&OutputOptions::default(), TerminalInfo::default()));
    }
    assert_equal_with_diff(&text, expected_log);
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = std::mem::take(&mut tree.symbols);
    let result = css_printer::print(
        &tree,
        &symbols,
        css_printer::Options { minify_whitespace: options.minify_whitespace, ..Default::default() },
    );
    assert_equal_with_diff(std::str::from_utf8(&result.css).unwrap(), expected);
}

#[track_caller]
fn expect_printed(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(contents, expected, expected_log, LoaderCSS, Options::default());
}

#[track_caller]
fn expect_printed_local(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(contents, expected, expected_log, LoaderLocalCSS, Options::default());
}

#[track_caller]
fn expect_printed_lower(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(
        contents,
        expected,
        expected_log,
        LoaderCSS,
        Options { unsupported_css_features: !CSSFeature(0), ..Default::default() },
    );
}

#[track_caller]
fn expect_printed_lower_unsupported(
    unsupported_css_features: CSSFeature,
    contents: &str,
    expected: &str,
    expected_log: &str,
) {
    expect_printed_common(
        contents,
        expected,
        expected_log,
        LoaderCSS,
        Options { unsupported_css_features, ..Default::default() },
    );
}

#[track_caller]
fn expect_printed_with_all_prefixes(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(
        contents,
        expected,
        expected_log,
        LoaderCSS,
        Options {
            css_prefix_data: css_prefix_data(
                &[Chrome, Edge, Firefox, IE, IOS, Opera, Safari]
                    .into_iter()
                    .map(|e| (e, Semver { parts: vec![0], ..Default::default() }))
                    .collect(),
            ),
            ..Default::default()
        },
    );
}

#[track_caller]
fn expect_printed_minify(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(
        contents,
        expected,
        expected_log,
        LoaderCSS,
        Options { minify_whitespace: true, ..Default::default() },
    );
}

#[track_caller]
fn expect_printed_mangle(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(
        contents,
        expected,
        expected_log,
        LoaderCSS,
        Options { minify_syntax: true, ..Default::default() },
    );
}

#[track_caller]
fn expect_printed_lower_mangle(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(
        contents,
        expected,
        expected_log,
        LoaderCSS,
        Options { unsupported_css_features: !CSSFeature(0), minify_syntax: true, ..Default::default() },
    );
}

#[track_caller]
fn expect_printed_mangle_minify(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(
        contents,
        expected,
        expected_log,
        LoaderCSS,
        Options { minify_syntax: true, minify_whitespace: true, ..Default::default() },
    );
}

#[track_caller]
fn expect_printed_lower_minify(contents: &str, expected: &str, expected_log: &str) {
    expect_printed_common(
        contents,
        expected,
        expected_log,
        LoaderCSS,
        Options { unsupported_css_features: !CSSFeature(0), minify_whitespace: true, ..Default::default() },
    );
}

#[test]
fn single_line_comment() {
    expect_printed(
        "a, // a\nb // b\n{}",
        "a, // a b // b {\n}\n",
        concat!(
            "<stdin>: WARNING: Comments in CSS use \"/* ... */\" instead of \"//\"\n",
            "<stdin>: WARNING: Comments in CSS use \"/* ... */\" instead of \"//\"\n",
        ),
    );
    expect_printed(
        "a, ///// a /////\n{}",
        "a, ///// a ///// {\n}\n",
        "<stdin>: WARNING: Comments in CSS use \"/* ... */\" instead of \"//\"\n",
    );
}

#[test]
fn escapes() {
    // TIdent
    expect_printed("a { value: id\\65nt }", "a {\n  value: ident;\n}\n", "");
    expect_printed("a { value: \\69 dent }", "a {\n  value: ident;\n}\n", "");
    expect_printed("a { value: \\69dent }", "a {\n  value: \u{69DE}nt;\n}\n", "");
    expect_printed("a { value: \\2cx }", "a {\n  value: \\,x;\n}\n", "");
    expect_printed("a { value: \\,x }", "a {\n  value: \\,x;\n}\n", "");
    expect_printed("a { value: x\\2c }", "a {\n  value: x\\,;\n}\n", "");
    expect_printed("a { value: x\\, }", "a {\n  value: x\\,;\n}\n", "");
    expect_printed("a { value: x\\0 }", "a {\n  value: x\u{FFFD};\n}\n", "");
    expect_printed("a { value: x\\1 }", "a {\n  value: x\\\x01;\n}\n", "");
    expect_printed("a { value: x\x00 }", "a {\n  value: x\u{FFFD};\n}\n", "");
    expect_printed("a { value: x\x01 }", "a {\n  value: x\x01;\n}\n", "");

    // THash
    expect_printed("a { value: #0h\\61sh }", "a {\n  value: #0hash;\n}\n", "");
    expect_printed("a { value: #\\30hash }", "a {\n  value: #0hash;\n}\n", "");
    expect_printed("a { value: #\\2cx }", "a {\n  value: #\\,x;\n}\n", "");
    expect_printed("a { value: #\\,x }", "a {\n  value: #\\,x;\n}\n", "");

    // THashID
    expect_printed("a { value: #h\\61sh }", "a {\n  value: #hash;\n}\n", "");
    expect_printed("a { value: #\\68 ash }", "a {\n  value: #hash;\n}\n", "");
    expect_printed("a { value: #\\68ash }", "a {\n  value: #\u{068A}sh;\n}\n", "");
    expect_printed("a { value: #x\\2c }", "a {\n  value: #x\\,;\n}\n", "");
    expect_printed("a { value: #x\\, }", "a {\n  value: #x\\,;\n}\n", "");

    // TFunction
    expect_printed("a { value: f\\6e() }", "a {\n  value: fn();\n}\n", "");
    expect_printed("a { value: \\66n() }", "a {\n  value: fn();\n}\n", "");
    expect_printed("a { value: \\2cx() }", "a {\n  value: \\,x();\n}\n", "");
    expect_printed("a { value: \\,x() }", "a {\n  value: \\,x();\n}\n", "");
    expect_printed("a { value: x\\2c() }", "a {\n  value: x\\,();\n}\n", "");
    expect_printed("a { value: x\\,() }", "a {\n  value: x\\,();\n}\n", "");

    // TString
    expect_printed("a { value: 'a\\62 c' }", "a {\n  value: \"abc\";\n}\n", "");
    expect_printed("a { value: 'a\\62c' }", "a {\n  value: \"a\u{062C}\";\n}\n", "");
    expect_printed("a { value: '\\61 bc' }", "a {\n  value: \"abc\";\n}\n", "");
    expect_printed("a { value: '\\61bc' }", "a {\n  value: \"\u{61BC}\";\n}\n", "");
    expect_printed("a { value: '\\2c' }", "a {\n  value: \",\";\n}\n", "");
    expect_printed("a { value: '\\,' }", "a {\n  value: \",\";\n}\n", "");
    expect_printed("a { value: '\\0' }", "a {\n  value: \"\u{FFFD}\";\n}\n", "");
    expect_printed("a { value: '\\1' }", "a {\n  value: \"\x01\";\n}\n", "");
    expect_printed("a { value: '\x00' }", "a {\n  value: \"\u{FFFD}\";\n}\n", "");
    expect_printed("a { value: '\x01' }", "a {\n  value: \"\x01\";\n}\n", "");

    // TURL
    expect_printed("a { value: url(a\\62 c) }", "a {\n  value: url(abc);\n}\n", "");
    expect_printed("a { value: url(a\\62c) }", "a {\n  value: url(a\u{062C});\n}\n", "");
    expect_printed("a { value: url(\\61 bc) }", "a {\n  value: url(abc);\n}\n", "");
    expect_printed("a { value: url(\\61bc) }", "a {\n  value: url(\u{61BC});\n}\n", "");
    expect_printed("a { value: url(\\2c) }", "a {\n  value: url(,);\n}\n", "");
    expect_printed("a { value: url(\\,) }", "a {\n  value: url(,);\n}\n", "");

    // TAtKeyword
    expect_printed("a { value: @k\\65yword }", "a {\n  value: @keyword;\n}\n", "");
    expect_printed("a { value: @\\6b eyword }", "a {\n  value: @keyword;\n}\n", "");
    expect_printed("a { value: @\\6beyword }", "a {\n  value: @\u{06BE}yword;\n}\n", "");
    expect_printed("a { value: @\\2cx }", "a {\n  value: @\\,x;\n}\n", "");
    expect_printed("a { value: @\\,x }", "a {\n  value: @\\,x;\n}\n", "");
    expect_printed("a { value: @x\\2c }", "a {\n  value: @x\\,;\n}\n", "");
    expect_printed("a { value: @x\\, }", "a {\n  value: @x\\,;\n}\n", "");

    // TDimension
    expect_printed("a { value: 10\\65m }", "a {\n  value: 10em;\n}\n", "");
    expect_printed("a { value: 10p\\32x }", "a {\n  value: 10p2x;\n}\n", "");
    expect_printed("a { value: 10e\\32x }", "a {\n  value: 10\\65 2x;\n}\n", "");
    expect_printed("a { value: 10e-\\32x }", "a {\n  value: 10\\65-2x;\n}\n", "");
    expect_printed("a { value: 10E\\32x }", "a {\n  value: 10\\45 2x;\n}\n", "");
    expect_printed("a { value: 10E-\\32x }", "a {\n  value: 10\\45-2x;\n}\n", "");
    expect_printed("a { value: 10e1e\\32x }", "a {\n  value: 10e1e2x;\n}\n", "");
    expect_printed("a { value: 10e1e-\\32x }", "a {\n  value: 10e1e-2x;\n}\n", "");
    expect_printed("a { value: 10e1E\\32x }", "a {\n  value: 10e1E2x;\n}\n", "");
    expect_printed("a { value: 10e1E-\\32x }", "a {\n  value: 10e1E-2x;\n}\n", "");
    expect_printed("a { value: 10E1e\\32x }", "a {\n  value: 10E1e2x;\n}\n", "");
    expect_printed("a { value: 10E1e-\\32x }", "a {\n  value: 10E1e-2x;\n}\n", "");
    expect_printed("a { value: 10E1E\\32x }", "a {\n  value: 10E1E2x;\n}\n", "");
    expect_printed("a { value: 10E1E-\\32x }", "a {\n  value: 10E1E-2x;\n}\n", "");
    expect_printed("a { value: 10\\32x }", "a {\n  value: 10\\32x;\n}\n", "");
    expect_printed("a { value: 10\\2cx }", "a {\n  value: 10\\,x;\n}\n", "");
    expect_printed("a { value: 10\\,x }", "a {\n  value: 10\\,x;\n}\n", "");
    expect_printed("a { value: 10x\\2c }", "a {\n  value: 10x\\,;\n}\n", "");
    expect_printed("a { value: 10x\\, }", "a {\n  value: 10x\\,;\n}\n", "");

    // This must remain unescaped. See https://github.com/evanw/esbuild/issues/2677
    expect_printed("@font-face { unicode-range: U+0e2e-0e2f }", "@font-face {\n  unicode-range: U+0e2e-0e2f;\n}\n", "");

    // RDeclaration
    let color_warning =
        "<stdin>: WARNING: \",olor\" is not a known CSS property\nNOTE: Did you mean \"color\" instead?\n";
    expect_printed_mangle("a { c\\6flor: #f00 }", "a {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { \\63olor: #f00 }", "a {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { \\2color: #f00 }", "a {\n  \\,olor: #f00;\n}\n", color_warning);
    expect_printed_mangle("a { \\,olor: #f00 }", "a {\n  \\,olor: #f00;\n}\n", color_warning);

    // RUnknownAt
    expect_printed("@unknown;", "@unknown;\n", "");
    expect_printed("@u\\6eknown;", "@unknown;\n", "");
    expect_printed("@\\75nknown;", "@unknown;\n", "");
    expect_printed("@u\\2cnknown;", "@u\\,nknown;\n", "");
    expect_printed("@u\\,nknown;", "@u\\,nknown;\n", "");
    expect_printed("@\\2cunknown;", "@\\,unknown;\n", "");
    expect_printed("@\\,unknown;", "@\\,unknown;\n", "");

    // RAtKeyframes
    expect_printed("@k\\65yframes abc { from {} }", "@keyframes abc {\n  from {\n  }\n}\n", "");
    expect_printed("@keyframes \\61 bc { from {} }", "@keyframes abc {\n  from {\n  }\n}\n", "");
    expect_printed("@keyframes a\\62 c { from {} }", "@keyframes abc {\n  from {\n  }\n}\n", "");
    expect_printed("@keyframes abc { \\66rom {} }", "@keyframes abc {\n  from {\n  }\n}\n", "");
    expect_printed("@keyframes a\\2c c { \\66rom {} }", "@keyframes a\\,c {\n  from {\n  }\n}\n", "");
    expect_printed("@keyframes a\\,c { \\66rom {} }", "@keyframes a\\,c {\n  from {\n  }\n}\n", "");

    // RAtNamespace
    let namespace_warning = "<stdin>: WARNING: \"@namespace\" rules are not supported\n";
    expect_printed("@n\\61mespace ns 'path';", "@namespace ns \"path\";\n", namespace_warning);
    expect_printed("@namespace \\6es 'path';", "@namespace ns \"path\";\n", namespace_warning);
    expect_printed("@namespace ns 'p\\61th';", "@namespace ns \"path\";\n", namespace_warning);
    expect_printed("@namespace \\2cs 'p\\61th';", "@namespace \\,s \"path\";\n", namespace_warning);
    expect_printed("@namespace \\,s 'p\\61th';", "@namespace \\,s \"path\";\n", namespace_warning);

    // CompoundSelector
    expect_printed("* {}", "* {\n}\n", "");
    expect_printed("*|div {}", "*|div {\n}\n", "");
    expect_printed("\\2a {}", "\\* {\n}\n", "");
    expect_printed("\\2a|div {}", "\\*|div {\n}\n", "");
    expect_printed("\\2d {}", "\\- {\n}\n", "");
    expect_printed("\\2d- {}", "-- {\n}\n", "");
    expect_printed("-\\2d {}", "-- {\n}\n", "");
    expect_printed("\\2d 123 {}", "\\-123 {\n}\n", "");

    // SSHash
    expect_printed("#h\\61sh {}", "#hash {\n}\n", "");
    expect_printed("#\\2chash {}", "#\\,hash {\n}\n", "");
    expect_printed("#\\,hash {}", "#\\,hash {\n}\n", "");
    expect_printed("#\\2d {}", "#\\- {\n}\n", "");
    expect_printed("#\\2d- {}", "#-- {\n}\n", "");
    expect_printed("#-\\2d {}", "#-- {\n}\n", "");
    expect_printed("#\\2d 123 {}", "#\\-123 {\n}\n", "");
    expect_printed("#\\61hash {}", "#ahash {\n}\n", "");
    expect_printed("#\\30hash {}", "#\\30hash {\n}\n", "");
    expect_printed("#0\\2chash {}", "#0\\,hash {\n}\n", "<stdin>: WARNING: Unexpected \"#0\\\\2chash\"\n");
    expect_printed("#0\\,hash {}", "#0\\,hash {\n}\n", "<stdin>: WARNING: Unexpected \"#0\\\\,hash\"\n");

    // SSClass
    expect_printed(".cl\\61ss {}", ".class {\n}\n", "");
    expect_printed(".\\2c class {}", ".\\,class {\n}\n", "");
    expect_printed(".\\,class {}", ".\\,class {\n}\n", "");

    // SSPseudoClass
    expect_printed(":pseudocl\\61ss {}", ":pseudoclass {\n}\n", "");
    expect_printed(":pseudo\\2c class {}", ":pseudo\\,class {\n}\n", "");
    expect_printed(":pseudo\\,class {}", ":pseudo\\,class {\n}\n", "");
    expect_printed(":pseudo(cl\\61ss) {}", ":pseudo(class) {\n}\n", "");
    expect_printed(":pseudo(cl\\2css) {}", ":pseudo(cl\\,ss) {\n}\n", "");
    expect_printed(":pseudo(cl\\,ss) {}", ":pseudo(cl\\,ss) {\n}\n", "");

    // SSAttribute
    expect_printed("[\\61ttr] {}", "[attr] {\n}\n", "");
    expect_printed("[\\2c attr] {}", "[\\,attr] {\n}\n", "");
    expect_printed("[\\,attr] {}", "[\\,attr] {\n}\n", "");
    expect_printed("[attr\\7e=x] {}", "[attr\\~=x] {\n}\n", "");
    expect_printed("[attr\\~=x] {}", "[attr\\~=x] {\n}\n", "");
    expect_printed("[attr=\\2c] {}", "[attr=\",\"] {\n}\n", "");
    expect_printed("[attr=\\,] {}", "[attr=\",\"] {\n}\n", "");
    expect_printed("[attr=\"-\"] {}", "[attr=\"-\"] {\n}\n", "");
    expect_printed("[attr=\"--\"] {}", "[attr=--] {\n}\n", "");
    expect_printed("[attr=\"-a\"] {}", "[attr=-a] {\n}\n", "");
    expect_printed("[\\6es|attr] {}", "[ns|attr] {\n}\n", "");
    expect_printed("[ns|\\61ttr] {}", "[ns|attr] {\n}\n", "");
    expect_printed("[\\2cns|attr] {}", "[\\,ns|attr] {\n}\n", "");
    expect_printed("[ns|\\2c attr] {}", "[ns|\\,attr] {\n}\n", "");
    expect_printed("[*|attr] {}", "[*|attr] {\n}\n", "");
    expect_printed("[\\2a|attr] {}", "[\\*|attr] {\n}\n", "");
}

#[test]
fn string() {
    expect_printed("a:after { content: 'a\\\rb' }", "a:after {\n  content: \"ab\";\n}\n", "");
    expect_printed("a:after { content: 'a\\\nb' }", "a:after {\n  content: \"ab\";\n}\n", "");
    expect_printed("a:after { content: 'a\\\x0cb' }", "a:after {\n  content: \"ab\";\n}\n", "");
    expect_printed("a:after { content: 'a\\\r\nb' }", "a:after {\n  content: \"ab\";\n}\n", "");
    expect_printed("a:after { content: 'a\\62 c' }", "a:after {\n  content: \"abc\";\n}\n", "");

    expect_printed(
        "a:after { content: '\r' }",
        "a:after {\n  content: '\n  ' }\n  ;\n}\n",
        r#"<stdin>: WARNING: Unterminated string token
<stdin>: WARNING: Expected "}" to go with "{"
<stdin>: NOTE: The unbalanced "{" is here:
<stdin>: WARNING: Unterminated string token
"#,
    );
    expect_printed(
        "a:after { content: '\n' }",
        "a:after {\n  content: '\n  ' }\n  ;\n}\n",
        r#"<stdin>: WARNING: Unterminated string token
<stdin>: WARNING: Expected "}" to go with "{"
<stdin>: NOTE: The unbalanced "{" is here:
<stdin>: WARNING: Unterminated string token
"#,
    );
    expect_printed(
        "a:after { content: '\x0c' }",
        "a:after {\n  content: '\n  ' }\n  ;\n}\n",
        r#"<stdin>: WARNING: Unterminated string token
<stdin>: WARNING: Expected "}" to go with "{"
<stdin>: NOTE: The unbalanced "{" is here:
<stdin>: WARNING: Unterminated string token
"#,
    );
    expect_printed(
        "a:after { content: '\r\n' }",
        "a:after {\n  content: '\n  ' }\n  ;\n}\n",
        r#"<stdin>: WARNING: Unterminated string token
<stdin>: WARNING: Expected "}" to go with "{"
<stdin>: NOTE: The unbalanced "{" is here:
<stdin>: WARNING: Unterminated string token
"#,
    );

    expect_printed("a:after { content: '\\1010101' }", "a:after {\n  content: \"\u{101010}1\";\n}\n", "");
    expect_printed("a:after { content: '\\invalid' }", "a:after {\n  content: \"invalid\";\n}\n", "");
}

#[test]
fn number() {
    for ext in ["", "%", "px+"] {
        expect_printed(&format!("a {{ width: .0{ext}; }}"), &format!("a {{\n  width: .0{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: .00{ext}; }}"), &format!("a {{\n  width: .00{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: .10{ext}; }}"), &format!("a {{\n  width: .10{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: 0.{ext}; }}"), &format!("a {{\n  width: 0.{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: 0.0{ext}; }}"), &format!("a {{\n  width: 0.0{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: 0.1{ext}; }}"), &format!("a {{\n  width: 0.1{ext};\n}}\n"), "");

        expect_printed(&format!("a {{ width: +.0{ext}; }}"), &format!("a {{\n  width: +.0{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: +.00{ext}; }}"), &format!("a {{\n  width: +.00{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: +.10{ext}; }}"), &format!("a {{\n  width: +.10{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: +0.{ext}; }}"), &format!("a {{\n  width: +0.{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: +0.0{ext}; }}"), &format!("a {{\n  width: +0.0{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: +0.1{ext}; }}"), &format!("a {{\n  width: +0.1{ext};\n}}\n"), "");

        expect_printed(&format!("a {{ width: -.0{ext}; }}"), &format!("a {{\n  width: -.0{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: -.00{ext}; }}"), &format!("a {{\n  width: -.00{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: -.10{ext}; }}"), &format!("a {{\n  width: -.10{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: -0.{ext}; }}"), &format!("a {{\n  width: -0.{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: -0.0{ext}; }}"), &format!("a {{\n  width: -0.0{ext};\n}}\n"), "");
        expect_printed(&format!("a {{ width: -0.1{ext}; }}"), &format!("a {{\n  width: -0.1{ext};\n}}\n"), "");

        expect_printed_mangle(&format!("a {{ width: .0{ext}; }}"), &format!("a {{\n  width: 0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: .00{ext}; }}"), &format!("a {{\n  width: 0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: .10{ext}; }}"), &format!("a {{\n  width: .1{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: 0.{ext}; }}"), &format!("a {{\n  width: 0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: 0.0{ext}; }}"), &format!("a {{\n  width: 0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: 0.1{ext}; }}"), &format!("a {{\n  width: .1{ext};\n}}\n"), "");

        expect_printed_mangle(&format!("a {{ width: +.0{ext}; }}"), &format!("a {{\n  width: +0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: +.00{ext}; }}"), &format!("a {{\n  width: +0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: +.10{ext}; }}"), &format!("a {{\n  width: +.1{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: +0.{ext}; }}"), &format!("a {{\n  width: +0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: +0.0{ext}; }}"), &format!("a {{\n  width: +0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: +0.1{ext}; }}"), &format!("a {{\n  width: +.1{ext};\n}}\n"), "");

        expect_printed_mangle(&format!("a {{ width: -.0{ext}; }}"), &format!("a {{\n  width: -0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: -.00{ext}; }}"), &format!("a {{\n  width: -0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: -.10{ext}; }}"), &format!("a {{\n  width: -.1{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: -0.{ext}; }}"), &format!("a {{\n  width: -0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: -0.0{ext}; }}"), &format!("a {{\n  width: -0{ext};\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ width: -0.1{ext}; }}"), &format!("a {{\n  width: -.1{ext};\n}}\n"), "");
    }
}

#[test]
fn url() {
    expect_printed("a { background: url(foo.png) }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url('foo.png') }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\"foo.png\") }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\"foo.png\" ) }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\"foo.png\"\t) }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\"foo.png\"\r) }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\"foo.png\"\n) }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\"foo.png\"\x0c) }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\"foo.png\"\r\n) }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url( \"foo.png\") }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\t\"foo.png\") }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\r\"foo.png\") }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\n\"foo.png\") }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\x0c\"foo.png\") }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url(\r\n\"foo.png\") }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed("a { background: url( \"foo.png\" ) }", "a {\n  background: url(foo.png);\n}\n", "");
    expect_printed(
        "a { background: url(\"foo.png\" extra-stuff) }",
        "a {\n  background: url(\"foo.png\" extra-stuff);\n}\n",
        "",
    );
    expect_printed(
        "a { background: url( \"foo.png\" extra-stuff ) }",
        "a {\n  background: url(\"foo.png\" extra-stuff);\n}\n",
        "",
    );
}

#[test]
fn hex_color() {
    // "#RGBA"

    expect_printed("a { color: #1234 }", "a {\n  color: #1234;\n}\n", "");
    expect_printed("a { color: #123f }", "a {\n  color: #123f;\n}\n", "");
    expect_printed("a { color: #abcd }", "a {\n  color: #abcd;\n}\n", "");
    expect_printed("a { color: #abcf }", "a {\n  color: #abcf;\n}\n", "");
    expect_printed("a { color: #ABCD }", "a {\n  color: #ABCD;\n}\n", "");
    expect_printed("a { color: #ABCF }", "a {\n  color: #ABCF;\n}\n", "");

    expect_printed_mangle("a { color: #1234 }", "a {\n  color: #1234;\n}\n", "");
    expect_printed_mangle("a { color: #123f }", "a {\n  color: #123;\n}\n", "");
    expect_printed_mangle("a { color: #abcd }", "a {\n  color: #abcd;\n}\n", "");
    expect_printed_mangle("a { color: #abcf }", "a {\n  color: #abc;\n}\n", "");
    expect_printed_mangle("a { color: #ABCD }", "a {\n  color: #abcd;\n}\n", "");
    expect_printed_mangle("a { color: #ABCF }", "a {\n  color: #abc;\n}\n", "");

    // "#RRGGBB"

    expect_printed("a { color: #112233 }", "a {\n  color: #112233;\n}\n", "");
    expect_printed("a { color: #122233 }", "a {\n  color: #122233;\n}\n", "");
    expect_printed("a { color: #112333 }", "a {\n  color: #112333;\n}\n", "");
    expect_printed("a { color: #112234 }", "a {\n  color: #112234;\n}\n", "");

    expect_printed_mangle("a { color: #112233 }", "a {\n  color: #123;\n}\n", "");
    expect_printed_mangle("a { color: #122233 }", "a {\n  color: #122233;\n}\n", "");
    expect_printed_mangle("a { color: #112333 }", "a {\n  color: #112333;\n}\n", "");
    expect_printed_mangle("a { color: #112234 }", "a {\n  color: #112234;\n}\n", "");

    expect_printed("a { color: #aabbcc }", "a {\n  color: #aabbcc;\n}\n", "");
    expect_printed("a { color: #abbbcc }", "a {\n  color: #abbbcc;\n}\n", "");
    expect_printed("a { color: #aabccc }", "a {\n  color: #aabccc;\n}\n", "");
    expect_printed("a { color: #aabbcd }", "a {\n  color: #aabbcd;\n}\n", "");

    expect_printed_mangle("a { color: #aabbcc }", "a {\n  color: #abc;\n}\n", "");
    expect_printed_mangle("a { color: #abbbcc }", "a {\n  color: #abbbcc;\n}\n", "");
    expect_printed_mangle("a { color: #aabccc }", "a {\n  color: #aabccc;\n}\n", "");
    expect_printed_mangle("a { color: #aabbcd }", "a {\n  color: #aabbcd;\n}\n", "");

    expect_printed("a { color: #AABBCC }", "a {\n  color: #AABBCC;\n}\n", "");
    expect_printed("a { color: #ABBBCC }", "a {\n  color: #ABBBCC;\n}\n", "");
    expect_printed("a { color: #AABCCC }", "a {\n  color: #AABCCC;\n}\n", "");
    expect_printed("a { color: #AABBCD }", "a {\n  color: #AABBCD;\n}\n", "");

    expect_printed_mangle("a { color: #AABBCC }", "a {\n  color: #abc;\n}\n", "");
    expect_printed_mangle("a { color: #ABBBCC }", "a {\n  color: #abbbcc;\n}\n", "");
    expect_printed_mangle("a { color: #AABCCC }", "a {\n  color: #aabccc;\n}\n", "");
    expect_printed_mangle("a { color: #AABBCD }", "a {\n  color: #aabbcd;\n}\n", "");

    // "#RRGGBBAA"

    expect_printed("a { color: #11223344 }", "a {\n  color: #11223344;\n}\n", "");
    expect_printed("a { color: #12223344 }", "a {\n  color: #12223344;\n}\n", "");
    expect_printed("a { color: #11233344 }", "a {\n  color: #11233344;\n}\n", "");
    expect_printed("a { color: #11223444 }", "a {\n  color: #11223444;\n}\n", "");
    expect_printed("a { color: #11223345 }", "a {\n  color: #11223345;\n}\n", "");

    expect_printed_mangle("a { color: #11223344 }", "a {\n  color: #1234;\n}\n", "");
    expect_printed_mangle("a { color: #12223344 }", "a {\n  color: #12223344;\n}\n", "");
    expect_printed_mangle("a { color: #11233344 }", "a {\n  color: #11233344;\n}\n", "");
    expect_printed_mangle("a { color: #11223444 }", "a {\n  color: #11223444;\n}\n", "");
    expect_printed_mangle("a { color: #11223345 }", "a {\n  color: #11223345;\n}\n", "");

    expect_printed("a { color: #aabbccdd }", "a {\n  color: #aabbccdd;\n}\n", "");
    expect_printed("a { color: #abbbccdd }", "a {\n  color: #abbbccdd;\n}\n", "");
    expect_printed("a { color: #aabcccdd }", "a {\n  color: #aabcccdd;\n}\n", "");
    expect_printed("a { color: #aabbcddd }", "a {\n  color: #aabbcddd;\n}\n", "");
    expect_printed("a { color: #aabbccde }", "a {\n  color: #aabbccde;\n}\n", "");

    expect_printed_mangle("a { color: #aabbccdd }", "a {\n  color: #abcd;\n}\n", "");
    expect_printed_mangle("a { color: #abbbccdd }", "a {\n  color: #abbbccdd;\n}\n", "");
    expect_printed_mangle("a { color: #aabcccdd }", "a {\n  color: #aabcccdd;\n}\n", "");
    expect_printed_mangle("a { color: #aabbcddd }", "a {\n  color: #aabbcddd;\n}\n", "");
    expect_printed_mangle("a { color: #aabbccde }", "a {\n  color: #aabbccde;\n}\n", "");

    expect_printed("a { color: #AABBCCDD }", "a {\n  color: #AABBCCDD;\n}\n", "");
    expect_printed("a { color: #ABBBCCDD }", "a {\n  color: #ABBBCCDD;\n}\n", "");
    expect_printed("a { color: #AABCCCDD }", "a {\n  color: #AABCCCDD;\n}\n", "");
    expect_printed("a { color: #AABBCDDD }", "a {\n  color: #AABBCDDD;\n}\n", "");
    expect_printed("a { color: #AABBCCDE }", "a {\n  color: #AABBCCDE;\n}\n", "");

    expect_printed_mangle("a { color: #AABBCCDD }", "a {\n  color: #abcd;\n}\n", "");
    expect_printed_mangle("a { color: #ABBBCCDD }", "a {\n  color: #abbbccdd;\n}\n", "");
    expect_printed_mangle("a { color: #AABCCCDD }", "a {\n  color: #aabcccdd;\n}\n", "");
    expect_printed_mangle("a { color: #AABBCDDD }", "a {\n  color: #aabbcddd;\n}\n", "");
    expect_printed_mangle("a { color: #AABBCCDE }", "a {\n  color: #aabbccde;\n}\n", "");

    // "#RRGGBBFF"

    expect_printed("a { color: #112233ff }", "a {\n  color: #112233ff;\n}\n", "");
    expect_printed("a { color: #122233ff }", "a {\n  color: #122233ff;\n}\n", "");
    expect_printed("a { color: #112333ff }", "a {\n  color: #112333ff;\n}\n", "");
    expect_printed("a { color: #112234ff }", "a {\n  color: #112234ff;\n}\n", "");
    expect_printed("a { color: #112233ef }", "a {\n  color: #112233ef;\n}\n", "");

    expect_printed_mangle("a { color: #112233ff }", "a {\n  color: #123;\n}\n", "");
    expect_printed_mangle("a { color: #122233ff }", "a {\n  color: #122233;\n}\n", "");
    expect_printed_mangle("a { color: #112333ff }", "a {\n  color: #112333;\n}\n", "");
    expect_printed_mangle("a { color: #112234ff }", "a {\n  color: #112234;\n}\n", "");
    expect_printed_mangle("a { color: #112233ef }", "a {\n  color: #112233ef;\n}\n", "");

    expect_printed("a { color: #aabbccff }", "a {\n  color: #aabbccff;\n}\n", "");
    expect_printed("a { color: #abbbccff }", "a {\n  color: #abbbccff;\n}\n", "");
    expect_printed("a { color: #aabcccff }", "a {\n  color: #aabcccff;\n}\n", "");
    expect_printed("a { color: #aabbcdff }", "a {\n  color: #aabbcdff;\n}\n", "");
    expect_printed("a { color: #aabbccef }", "a {\n  color: #aabbccef;\n}\n", "");

    expect_printed_mangle("a { color: #aabbccff }", "a {\n  color: #abc;\n}\n", "");
    expect_printed_mangle("a { color: #abbbccff }", "a {\n  color: #abbbcc;\n}\n", "");
    expect_printed_mangle("a { color: #aabcccff }", "a {\n  color: #aabccc;\n}\n", "");
    expect_printed_mangle("a { color: #aabbcdff }", "a {\n  color: #aabbcd;\n}\n", "");
    expect_printed_mangle("a { color: #aabbccef }", "a {\n  color: #aabbccef;\n}\n", "");

    expect_printed("a { color: #AABBCCFF }", "a {\n  color: #AABBCCFF;\n}\n", "");
    expect_printed("a { color: #ABBBCCFF }", "a {\n  color: #ABBBCCFF;\n}\n", "");
    expect_printed("a { color: #AABCCCFF }", "a {\n  color: #AABCCCFF;\n}\n", "");
    expect_printed("a { color: #AABBCDFF }", "a {\n  color: #AABBCDFF;\n}\n", "");
    expect_printed("a { color: #AABBCCEF }", "a {\n  color: #AABBCCEF;\n}\n", "");

    expect_printed_mangle("a { color: #AABBCCFF }", "a {\n  color: #abc;\n}\n", "");
    expect_printed_mangle("a { color: #ABBBCCFF }", "a {\n  color: #abbbcc;\n}\n", "");
    expect_printed_mangle("a { color: #AABCCCFF }", "a {\n  color: #aabccc;\n}\n", "");
    expect_printed_mangle("a { color: #AABBCDFF }", "a {\n  color: #aabbcd;\n}\n", "");
    expect_printed_mangle("a { color: #AABBCCEF }", "a {\n  color: #aabbccef;\n}\n", "");
}

#[test]
fn color_functions() {
    expect_printed(
        "a { color: color(display-p3 0.5 0.0 0.0%) }",
        "a {\n  color: color(display-p3 0.5 0.0 0.0%);\n}\n",
        "",
    );
    expect_printed(
        "a { color: color(display-p3 0.5 0.0 0.0% / 0.5) }",
        "a {\n  color: color(display-p3 0.5 0.0 0.0% / 0.5);\n}\n",
        "",
    );

    // Check minification of tokens
    expect_printed_mangle(
        "a { color: color(display-p3 0.5 0.0 0.0%) }",
        "a {\n  color: color(display-p3 .5 0 0%);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { color: color(display-p3 0.5 0.0 0.0% / 0.5) }",
        "a {\n  color: color(display-p3 .5 0 0% / .5);\n}\n",
        "",
    );

    // Check out-of-range colors
    expect_printed_lower(
        "a { before: 0; color: color(display-p3 1 0 0); after: 1 }",
        "a {\n  before: 0;\n  color: #ff0f0e;\n  color: color(display-p3 1 0 0);\n  after: 1;\n}\n",
        "",
    );
    expect_printed_lower_mangle(
        "a { before: 0; color: color(display-p3 1 0 0); after: 1 }",
        "a {\n  before: 0;\n  color: #ff0f0e;\n  color: color(display-p3 1 0 0);\n  after: 1;\n}\n",
        "",
    );
    expect_printed_lower(
        "a { before: 0; color: color(display-p3 1 0 0 / 0.5); after: 1 }",
        "a {\n  before: 0;\n  color: rgba(255, 15, 14, .5);\n  color: color(display-p3 1 0 0 / 0.5);\n  after: 1;\n}\n",
        "",
    );
    expect_printed_lower_mangle(
        "a { before: 0; color: color(display-p3 1 0 0 / 0.5); after: 1 }",
        "a {\n  before: 0;\n  color: rgba(255, 15, 14, .5);\n  color: color(display-p3 1 0 0 / .5);\n  after: 1;\n}\n",
        "",
    );
    expect_printed_lower(
        "a { before: 0; background: color(display-p3 1 0 0); after: 1 }",
        "a {\n  before: 0;\n  background: #ff0f0e;\n  background: color(display-p3 1 0 0);\n  after: 1;\n}\n",
        "",
    );
    expect_printed_lower_mangle(
        "a { before: 0; background: color(display-p3 1 0 0); after: 1 }",
        "a {\n  before: 0;\n  background: #ff0f0e;\n  background: color(display-p3 1 0 0);\n  after: 1;\n}\n",
        "",
    );
    expect_printed_lower(
"a { before: 0; background: color(display-p3 1 0 0 / 0.5); after: 1 }",
"a {\n  before: 0;\n  background: rgba(255, 15, 14, .5);\n  background: color(display-p3 1 0 0 / 0.5);\n  after: 1;\n}\n",
"",
);
    expect_printed_lower_mangle(
"a { before: 0; background: color(display-p3 1 0 0 / 0.5); after: 1 }",
"a {\n  before: 0;\n  background: rgba(255, 15, 14, .5);\n  background: color(display-p3 1 0 0 / .5);\n  after: 1;\n}\n",
"",
);
    expect_printed_lower(
        "a { before: 0; box-shadow: 1px color(display-p3 1 0 0); after: 1 }",
        "a {\n  before: 0;\n  box-shadow: 1px #ff0f0e;\n  box-shadow: 1px color(display-p3 1 0 0);\n  after: 1;\n}\n",
        "",
    );
    expect_printed_lower_mangle(
        "a { before: 0; box-shadow: 1px color(display-p3 1 0 0); after: 1 }",
        "a {\n  before: 0;\n  box-shadow: 1px #ff0f0e;\n  box-shadow: 1px color(display-p3 1 0 0);\n  after: 1;\n}\n",
        "",
    );
    expect_printed_lower(
"a { before: 0; box-shadow: 1px color(display-p3 1 0 0 / 0.5); after: 1 }",
"a {\n  before: 0;\n  box-shadow: 1px rgba(255, 15, 14, .5);\n  box-shadow: 1px color(display-p3 1 0 0 / 0.5);\n  after: 1;\n}\n",
"",
);
    expect_printed_lower_mangle(
"a { before: 0; box-shadow: 1px color(display-p3 1 0 0 / 0.5); after: 1 }",
"a {\n  before: 0;\n  box-shadow: 1px rgba(255, 15, 14, .5);\n  box-shadow: 1px color(display-p3 1 0 0 / .5);\n  after: 1;\n}\n",
"",
);

    // Don't insert a fallback after a previous instance of the same property
    expect_printed_lower(
        "a { color: red; color: color(display-p3 1 0 0) }",
        "a {\n  color: red;\n  color: color(display-p3 1 0 0);\n}\n",
        "",
    );
    expect_printed_lower(
        "a { color: color(display-p3 1 0 0); color: color(display-p3 0 1 0) }",
        "a {\n  color: #ff0f0e;\n  color: color(display-p3 1 0 0);\n  color: color(display-p3 0 1 0);\n}\n",
        "",
    );

    // Check case sensitivity
    expect_printed_lower("a { color: color(srgb 0.87 0.98 0.807) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("A { Color: Color(Srgb 0.87 0.98 0.807) }", "A {\n  Color: #deface;\n}\n", "");
    expect_printed_lower("A { COLOR: COLOR(SRGB 0.87 0.98 0.807) }", "A {\n  COLOR: #deface;\n}\n", "");

    // Check in-range colors in various color spaces
    expect_printed_lower("a { color: color(a98-rgb 0.9 0.98 0.81) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(a98-rgb 90% 98% 81%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(display-p3 0.89 0.977 0.823) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(display-p3 89% 97.7% 82.3%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(prophoto-rgb 0.877 0.959 0.793) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(prophoto-rgb 87.7% 95.9% 79.3%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(rec2020 0.895 0.968 0.805) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(rec2020 89.5% 96.8% 80.5%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(srgb 0.87 0.98 0.807) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(srgb 87% 98% 80.7%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(srgb-linear 0.73 0.96 0.62) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(srgb-linear 73% 96% 62%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(xyz 0.754 0.883 0.715) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(xyz 75.4% 88.3% 71.5%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(xyz-d50 0.773 0.883 0.545) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(xyz-d50 77.3% 88.3% 54.5%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(xyz-d65 0.754 0.883 0.715) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: color(xyz-d65 75.4% 88.3% 71.5%) }", "a {\n  color: #deface;\n}\n", "");

    // Check color functions with unusual percent reference ranges
    expect_printed_lower("a { color: lab(95.38 -15 18) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: lab(95.38% -15 18) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: lab(95.38 -12% 18) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: lab(95.38% -15 14.4%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: lch(95.38 23.57 130.22) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: lch(95.38% 23.57 130.22) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: lch(95.38 19% 130.22) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: lch(95.38 23.57 0.362turn) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: oklab(0.953 -0.045 0.046) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: oklab(95.3% -0.045 0.046) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: oklab(0.953 -11.2% 0.046) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: oklab(0.953 -0.045 11.5%) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: oklch(0.953 0.064 134) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: oklch(95.3% 0.064 134) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: oklch(0.953 16% 134) }", "a {\n  color: #deface;\n}\n", "");
    expect_printed_lower("a { color: oklch(0.953 0.064 0.372turn) }", "a {\n  color: #deface;\n}\n", "");

    // Check gamut mapping for out-of-gamut colors with distinct g/b channels.
    // This exercises the binary-search clipping path in "gamut_mapping_xyz_to_srgb",
    // which previously called "srgb_to_oklab" with the green and blue arguments
    // swapped. That bug was masked by every other test case above because they
    // either stay in-gamut or happen to have green ≈ blue, so the swap was a
    // no-op. These colors have green and blue far enough apart for the bug to
    // produce a visibly different (and less accurate) clipped color.
    expect_printed_lower(
        "a { color: oklch(0.65 0.3 50) }",
        "a {\n  color: #e56300;\n  color: oklch(0.65 0.3 50);\n}\n",
        "",
    );
    expect_printed_lower(
        "a { color: oklch(0.8 0.3 200) }",
        "a {\n  color: #00dae4;\n  color: oklch(0.8 0.3 200);\n}\n",
        "",
    );

    // Test alpha
    expect_printed_lower(
        "a { color: color(srgb 0.87 0.98 0.807 / 0.5) }",
        "a {\n  color: rgba(222, 250, 206, .5);\n}\n",
        "",
    );
    expect_printed_lower("a { color: lab(95.38 -15 18 / 0.5) }", "a {\n  color: rgba(222, 250, 206, .5);\n}\n", "");
    expect_printed_lower(
        "a { color: lch(95.38 23.57 130.22 / 0.5) }",
        "a {\n  color: rgba(222, 250, 206, .5);\n}\n",
        "",
    );
    expect_printed_lower(
        "a { color: oklab(0.953 -0.045 0.046 / 0.5) }",
        "a {\n  color: rgba(222, 250, 206, .5);\n}\n",
        "",
    );
    expect_printed_lower(
        "a { color: oklch(0.953 0.064 134 / 0.5) }",
        "a {\n  color: rgba(222, 250, 206, .5);\n}\n",
        "",
    );
}

#[test]
fn color_names() {
    expect_printed("a { color: #f00 }", "a {\n  color: #f00;\n}\n", "");
    expect_printed("a { color: #f00f }", "a {\n  color: #f00f;\n}\n", "");
    expect_printed("a { color: #ff0000 }", "a {\n  color: #ff0000;\n}\n", "");
    expect_printed("a { color: #ff0000ff }", "a {\n  color: #ff0000ff;\n}\n", "");

    expect_printed_mangle("a { color: #f00 }", "a {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: #f00e }", "a {\n  color: #f00e;\n}\n", "");
    expect_printed_mangle("a { color: #f00f }", "a {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: #ff0000 }", "a {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: #ff0000ef }", "a {\n  color: #ff0000ef;\n}\n", "");
    expect_printed_mangle("a { color: #ff0000ff }", "a {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: #ffc0cb }", "a {\n  color: pink;\n}\n", "");
    expect_printed_mangle("a { color: #ffc0cbef }", "a {\n  color: #ffc0cbef;\n}\n", "");
    expect_printed_mangle("a { color: #ffc0cbff }", "a {\n  color: pink;\n}\n", "");

    expect_printed("a { color: white }", "a {\n  color: white;\n}\n", "");
    expect_printed("a { color: tUrQuOiSe }", "a {\n  color: tUrQuOiSe;\n}\n", "");

    expect_printed_mangle("a { color: white }", "a {\n  color: #fff;\n}\n", "");
    expect_printed_mangle("a { color: tUrQuOiSe }", "a {\n  color: #40e0d0;\n}\n", "");
}

#[test]
fn color_rgba() {
    expect_printed_mangle("a { color: rgba(1 2 3 / 0.5) }", "a {\n  color: #01020380;\n}\n", "");
    expect_printed_mangle("a { color: rgba(1 2 3 / 50%) }", "a {\n  color: #0102037f;\n}\n", "");
    expect_printed_mangle("a { color: rgba(1, 2, 3, 0.5) }", "a {\n  color: #01020380;\n}\n", "");
    expect_printed_mangle("a { color: rgba(1, 2, 3, 50%) }", "a {\n  color: #0102037f;\n}\n", "");
    expect_printed_mangle("a { color: rgba(1% 2% 3% / 0.5) }", "a {\n  color: #03050880;\n}\n", "");
    expect_printed_mangle("a { color: rgba(1% 2% 3% / 50%) }", "a {\n  color: #0305087f;\n}\n", "");
    expect_printed_mangle("a { color: rgba(1%, 2%, 3%, 0.5) }", "a {\n  color: #03050880;\n}\n", "");
    expect_printed_mangle("a { color: rgba(1%, 2%, 3%, 50%) }", "a {\n  color: #0305087f;\n}\n", "");

    expect_printed_lower_mangle("a { color: rgb(1, 2, 3, 0.4) }", "a {\n  color: rgba(1, 2, 3, .4);\n}\n", "");
    expect_printed_lower_mangle("a { color: rgba(1, 2, 3, 40%) }", "a {\n  color: rgba(1, 2, 3, .4);\n}\n", "");

    expect_printed_lower_mangle(
        "a { color: rgb(var(--x) var(--y) var(--z)) }",
        "a {\n  color: rgb(var(--x) var(--y) var(--z));\n}\n",
        "",
    );
}

#[test]
fn color_hsla() {
    expect_printed_mangle(".red { color: hsl(0, 100%, 50%) }", ".red {\n  color: red;\n}\n", "");
    expect_printed_mangle(".orange { color: hsl(30deg, 100%, 50%) }", ".orange {\n  color: #ff8000;\n}\n", "");
    expect_printed_mangle(".yellow { color: hsl(60 100% 50%) }", ".yellow {\n  color: #ff0;\n}\n", "");
    expect_printed_mangle(".green { color: hsl(120, 100%, 50%) }", ".green {\n  color: #0f0;\n}\n", "");
    expect_printed_mangle(".cyan { color: hsl(200grad, 100%, 50%) }", ".cyan {\n  color: #0ff;\n}\n", "");
    expect_printed_mangle(".blue { color: hsl(240, 100%, 50%) }", ".blue {\n  color: #00f;\n}\n", "");
    expect_printed_mangle(".purple { color: hsl(0.75turn 100% 50%) }", ".purple {\n  color: #7f00ff;\n}\n", "");
    expect_printed_mangle(".magenta { color: hsl(300, 100%, 50%) }", ".magenta {\n  color: #f0f;\n}\n", "");

    expect_printed_mangle("a { color: hsl(30 25% 50% / 50%) }", "a {\n  color: #9f80607f;\n}\n", "");
    expect_printed_mangle("a { color: hsla(30 25% 50% / 50%) }", "a {\n  color: #9f80607f;\n}\n", "");

    expect_printed_lower_mangle("a { color: hsl(1, 2%, 3%, 0.4) }", "a {\n  color: rgba(8, 8, 7, .4);\n}\n", "");
    expect_printed_lower_mangle("a { color: hsla(1, 2%, 3%, 40%) }", "a {\n  color: rgba(8, 8, 7, .4);\n}\n", "");

    expect_printed_lower_mangle(
        "a { color: hsl(var(--x) var(--y) var(--z)) }",
        "a {\n  color: hsl(var(--x) var(--y) var(--z));\n}\n",
        "",
    );
}

#[test]
fn lower_color() {
    expect_printed_lower("a { color: rebeccapurple }", "a {\n  color: #663399;\n}\n", "");
    expect_printed_lower("a { color: ReBeCcApUrPlE }", "a {\n  color: #663399;\n}\n", "");

    expect_printed_lower("a { color: #0123 }", "a {\n  color: rgba(0, 17, 34, .2);\n}\n", "");
    expect_printed_lower("a { color: #1230 }", "a {\n  color: rgba(17, 34, 51, 0);\n}\n", "");
    expect_printed_lower("a { color: #1234 }", "a {\n  color: rgba(17, 34, 51, .267);\n}\n", "");
    expect_printed_lower("a { color: #123f }", "a {\n  color: #112233;\n}\n", "");
    expect_printed_lower("a { color: #12345678 }", "a {\n  color: rgba(18, 52, 86, .47);\n}\n", "");
    expect_printed_lower("a { color: #ff00007f }", "a {\n  color: rgba(255, 0, 0, .498);\n}\n", "");

    expect_printed_lower("a { color: rgb(1 2 3) }", "a {\n  color: rgb(1, 2, 3);\n}\n", "");
    expect_printed_lower("a { color: hsl(1 2% 3%) }", "a {\n  color: hsl(1, 2%, 3%);\n}\n", "");
    expect_printed_lower("a { color: rgba(1% 2% 3%) }", "a {\n  color: rgb(1%, 2%, 3%);\n}\n", "");
    expect_printed_lower("a { color: hsla(1deg 2% 3%) }", "a {\n  color: hsl(1, 2%, 3%);\n}\n", "");

    expect_printed_lower("a { color: hsla(200grad 2% 3%) }", "a {\n  color: hsl(180, 2%, 3%);\n}\n", "");
    expect_printed_lower("a { color: hsla(6.28319rad 2% 3%) }", "a {\n  color: hsl(360, 2%, 3%);\n}\n", "");
    expect_printed_lower("a { color: hsla(0.5turn 2% 3%) }", "a {\n  color: hsl(180, 2%, 3%);\n}\n", "");
    expect_printed_lower("a { color: hsla(+200grad 2% 3%) }", "a {\n  color: hsl(180, 2%, 3%);\n}\n", "");
    expect_printed_lower("a { color: hsla(-200grad 2% 3%) }", "a {\n  color: hsl(-180, 2%, 3%);\n}\n", "");

    expect_printed_lower("a { color: rgb(1 2 3 / 4) }", "a {\n  color: rgba(1, 2, 3, 4);\n}\n", "");
    expect_printed_lower("a { color: RGB(1 2 3 / 4) }", "a {\n  color: rgba(1, 2, 3, 4);\n}\n", "");
    expect_printed_lower("a { color: rgba(1% 2% 3% / 4%) }", "a {\n  color: rgba(1%, 2%, 3%, 0.04);\n}\n", "");
    expect_printed_lower("a { color: RGBA(1% 2% 3% / 4%) }", "a {\n  color: RGBA(1%, 2%, 3%, 0.04);\n}\n", "");
    expect_printed_lower("a { color: hsl(1 2% 3% / 4) }", "a {\n  color: hsla(1, 2%, 3%, 4);\n}\n", "");
    expect_printed_lower("a { color: HSL(1 2% 3% / 4) }", "a {\n  color: hsla(1, 2%, 3%, 4);\n}\n", "");
    expect_printed_lower("a { color: hsla(1 2% 3% / 4%) }", "a {\n  color: hsla(1, 2%, 3%, 0.04);\n}\n", "");
    expect_printed_lower("a { color: HSLA(1 2% 3% / 4%) }", "a {\n  color: HSLA(1, 2%, 3%, 0.04);\n}\n", "");

    expect_printed_lower("a { color: rgb(1, 2, 3, 4) }", "a {\n  color: rgba(1, 2, 3, 4);\n}\n", "");
    expect_printed_lower("a { color: rgba(1%, 2%, 3%, 4%) }", "a {\n  color: rgba(1%, 2%, 3%, 0.04);\n}\n", "");
    expect_printed_lower("a { color: rgb(1%, 2%, 3%, 0.4%) }", "a {\n  color: rgba(1%, 2%, 3%, 0.004);\n}\n", "");

    expect_printed_lower("a { color: hsl(1, 2%, 3%, 4) }", "a {\n  color: hsla(1, 2%, 3%, 4);\n}\n", "");
    expect_printed_lower("a { color: hsla(1deg, 2%, 3%, 4%) }", "a {\n  color: hsla(1, 2%, 3%, 0.04);\n}\n", "");
    expect_printed_lower("a { color: hsl(1deg, 2%, 3%, 0.4%) }", "a {\n  color: hsla(1, 2%, 3%, 0.004);\n}\n", "");

    expect_printed_lower("a { color: hwb(90deg 20% 40%) }", "a {\n  color: #669933;\n}\n", "");
    expect_printed_lower("a { color: HWB(90deg 20% 40%) }", "a {\n  color: #669933;\n}\n", "");
    expect_printed_lower("a { color: hwb(90deg 20% 40% / 0.2) }", "a {\n  color: rgba(102, 153, 51, .2);\n}\n", "");
    expect_printed_lower("a { color: hwb(1deg 40% 80%) }", "a {\n  color: #555555;\n}\n", "");
    expect_printed_lower("a { color: hwb(1deg 9000% 50%) }", "a {\n  color: #aaaaaa;\n}\n", "");
    expect_printed_lower("a { color: hwb(1deg 9000% 50% / 0.6) }", "a {\n  color: rgba(170, 170, 170, .6);\n}\n", "");
    expect_printed_lower("a { color: hwb(90deg, 20%, 40%) }", "a {\n  color: hwb(90deg, 20%, 40%);\n}\n", ""); // This is invalid
    expect_printed_lower("a { color: hwb(none 20% 40%) }", "a {\n  color: hwb(none 20% 40%);\n}\n", ""); // Interpolation
    expect_printed_lower("a { color: hwb(90deg none 40%) }", "a {\n  color: hwb(90deg none 40%);\n}\n", ""); // Interpolation
    expect_printed_lower("a { color: hwb(90deg 20% none) }", "a {\n  color: hwb(90deg 20% none);\n}\n", ""); // Interpolation

    expect_printed_mangle("a { color: hwb(90deg 20% 40%) }", "a {\n  color: #693;\n}\n", "");
    expect_printed_mangle("a { color: hwb(0.75turn 20% 40% / 0.75) }", "a {\n  color: #663399bf;\n}\n", "");
    expect_printed_lower_mangle("a { color: hwb(90deg 20% 40%) }", "a {\n  color: #693;\n}\n", "");
    expect_printed_lower_mangle(
        "a { color: hwb(0.75turn 20% 40% / 0.75) }",
        "a {\n  color: rgba(102, 51, 153, .75);\n}\n",
        "",
    );
}

#[test]
fn background() {
    expect_printed("a { background: #11223344 }", "a {\n  background: #11223344;\n}\n", "");
    expect_printed_mangle("a { background: #11223344 }", "a {\n  background: #1234;\n}\n", "");
    expect_printed_lower("a { background: #11223344 }", "a {\n  background: rgba(17, 34, 51, .267);\n}\n", "");

    expect_printed("a { background: border-box #11223344 }", "a {\n  background: border-box #11223344;\n}\n", "");
    expect_printed_mangle("a { background: border-box #11223344 }", "a {\n  background: border-box #1234;\n}\n", "");
    expect_printed_lower(
        "a { background: border-box #11223344 }",
        "a {\n  background: border-box rgba(17, 34, 51, .267);\n}\n",
        "",
    );
}

#[test]
fn gradient() {
    let gradient_kinds = [
        "linear-gradient",
        "radial-gradient",
        "conic-gradient",
        "repeating-linear-gradient",
        "repeating-radial-gradient",
        "repeating-conic-gradient",
    ];

    for gradient in gradient_kinds {
        // Different properties
        expect_printed(
            &format!("a {{ background: {gradient}(red, blue) }}"),
            &format!("a {{\n  background: {gradient}(red, blue);\n}}\n"),
            "",
        );
        expect_printed(
            &format!("a {{ background-image: {gradient}(red, blue) }}"),
            &format!("a {{\n  background-image: {gradient}(red, blue);\n}}\n"),
            "",
        );
        expect_printed(
            &format!("a {{ border-image: {gradient}(red, blue) }}"),
            &format!("a {{\n  border-image: {gradient}(red, blue);\n}}\n"),
            "",
        );
        expect_printed(
            &format!("a {{ mask-image: {gradient}(red, blue) }}"),
            &format!("a {{\n  mask-image: {gradient}(red, blue);\n}}\n"),
            "",
        );

        // Basic
        let code = &format!("a {{ background: {gradient}(yellow, #11223344) }}");
        expect_printed(code, &format!("a {{\n  background: {gradient}(yellow, #11223344);\n}}\n"), "");
        expect_printed_mangle(code, &format!("a {{\n  background: {gradient}(#ff0, #1234);\n}}\n"), "");
        expect_printed_minify(code, &format!("a{{background:{gradient}(yellow,#11223344)}}"), "");
        expect_printed_lower_unsupported(
            compat::HEX_RGBA,
            code,
            &format!("a {{\n  background: {gradient}(yellow, rgba(17, 34, 51, .267));\n}}\n"),
            "",
        );

        // Basic with positions
        let code = &format!("a {{ background: {gradient}(yellow 10%, #11223344 90%) }}");
        expect_printed(code, &format!("a {{\n  background: {gradient}(yellow 10%, #11223344 90%);\n}}\n"), "");
        expect_printed_mangle(code, &format!("a {{\n  background: {gradient}(#ff0 10%, #1234 90%);\n}}\n"), "");
        expect_printed_minify(code, &format!("a{{background:{gradient}(yellow 10%,#11223344 90%)}}"), "");
        expect_printed_lower_unsupported(
            compat::HEX_RGBA,
            code,
            &format!("a {{\n  background: {gradient}(yellow 10%, rgba(17, 34, 51, .267) 90%);\n}}\n"),
            "",
        );

        // Basic with hints
        let code = &format!("a {{ background: {gradient}(yellow, 25%, #11223344) }}");
        expect_printed(
            code,
            &format!("a {{\n  background:\n    {gradient}(\n      yellow,\n      25%,\n      #11223344);\n}}\n"),
            "",
        );
        expect_printed_mangle(
            code,
            &format!("a {{\n  background:\n    {gradient}(\n      #ff0,\n      25%,\n      #1234);\n}}\n"),
            "",
        );
        expect_printed_minify(code, &format!("a{{background:{gradient}(yellow,25%,#11223344)}}"), "");
        expect_printed_lower_unsupported(
            compat::HEX_RGBA,
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      yellow,
      25%,
      rgba(17, 34, 51, .267));
}}
"#
            ),
            "",
        );
        expect_printed_lower_unsupported(
            compat::GRADIENT_MIDPOINTS,
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      #ffff00,
      #f2f303de,
      #eced04d0 6.25%,
      #e1e306bd 12.5%,
      #cdd00ba2 25%,
      #a2a8147b,
      #6873205d,
      #11223344);
}}
"#
            ),
            "",
        );

        // Double positions
        let code = &format!("a {{ background: {gradient}(green, red 10%, red 20%, yellow 70% 80%, black) }}");
        expect_printed(
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10%,
      red 20%,
      yellow 70% 80%,
      black);
}}
"#
            ),
            "",
        );
        expect_printed_mangle(
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10% 20%,
      #ff0 70% 80%,
      #000);
}}
"#
            ),
            "",
        );
        expect_printed_minify(
            code,
            &format!("a{{background:{gradient}(green,red 10%,red 20%,yellow 70% 80%,black)}}"),
            "",
        );
        expect_printed_lower_unsupported(
            compat::GRADIENT_DOUBLE_POSITION,
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10%,
      red 20%,
      yellow 70%,
      yellow 80%,
      black);
}}
"#
            ),
            "",
        );

        // Double positions with hints
        let code = &format!("a {{ background: {gradient}(green, red 10%, red 20%, 30%, yellow 70% 80%, 85%, black) }}");
        expect_printed(
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10%,
      red 20%,
      30%,
      yellow 70% 80%,
      85%,
      black);
}}
"#
            ),
            "",
        );
        expect_printed_mangle(
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10% 20%,
      30%,
      #ff0 70% 80%,
      85%,
      #000);
}}
"#
            ),
            "",
        );
        expect_printed_minify(
            code,
            &format!("a{{background:{gradient}(green,red 10%,red 20%,30%,yellow 70% 80%,85%,black)}}"),
            "",
        );
        expect_printed_lower_unsupported(
            compat::GRADIENT_DOUBLE_POSITION,
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10%,
      red 20%,
      30%,
      yellow 70%,
      yellow 80%,
      85%,
      black);
}}
"#
            ),
            "",
        );

        // Non-double positions with hints
        let code = &format!("a {{ background: {gradient}(green, red 10%, 1%, red 20%, black) }}");
        expect_printed(
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10%,
      1%,
      red 20%,
      black);
}}
"#
            ),
            "",
        );
        expect_printed_mangle(
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10%,
      1%,
      red 20%,
      #000);
}}
"#
            ),
            "",
        );
        expect_printed_minify(code, &format!("a{{background:{gradient}(green,red 10%,1%,red 20%,black)}}"), "");
        expect_printed_lower_unsupported(
            compat::GRADIENT_DOUBLE_POSITION,
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      green,
      red 10%,
      1%,
      red 20%,
      black);
}}
"#
            ),
            "",
        );

        // Out-of-gamut colors
        let code = &format!("a {{ background: {gradient}(yellow, color(display-p3 1 0 0)) }}");
        expect_printed(code, &format!("a {{\n  background: {gradient}(yellow, color(display-p3 1 0 0));\n}}\n"), "");
        expect_printed_mangle(
            code,
            &format!("a {{\n  background: {gradient}(#ff0, color(display-p3 1 0 0));\n}}\n"),
            "",
        );
        expect_printed_minify(code, &format!("a{{background:{gradient}(yellow,color(display-p3 1 0 0))}}"), "");
        expect_printed_lower_unsupported(
            compat::COLOR_FUNCTIONS,
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      #ffff00,
      #ffe96c,
      #ffd363 25%,
      #ffa852,
      #ff7a42 75%,
      #ff562c 87.5%,
      #ff4e29,
      #ff4528,
      #ff3a26,
      #ff0e0e);
  background:
    {gradient}(
      #ffff00,
      color(xyz 0.734 0.805 0.111),
      color(xyz 0.699 0.693 0.087) 25%,
      color(xyz 0.627 0.501 0.048),
      color(xyz 0.556 0.348 0.019) 75%,
      color(xyz 0.521 0.284 0.009) 87.5%,
      color(xyz 0.512 0.27 0.006),
      color(xyz 0.504 0.256 0.004),
      color(xyz 0.495 0.242 0.002),
      color(xyz 0.487 0.229 0));
}}
"#
            ),
            "",
        );

        // Whitespace
        let code = &format!("a {{ background: {gradient}(color-mix(in lab,red,green)calc(1px)calc(2px),color-mix(in lab,blue,red)calc(98%)calc(99%)) }}");
        expect_printed(
code,
&format!("a {{\n  background: {gradient}(color-mix(in lab, red, green)calc(1px)calc(2px), color-mix(in lab, blue, red)calc(98%)calc(99%));\n}}\n"),
"",
);
        expect_printed_mangle(
code,
&format!("a {{\n  background: {gradient}(color-mix(in lab, red, green) 1px 2px, color-mix(in lab, blue, red) 98% 99%);\n}}\n"),
"",
);
        expect_printed_minify(
code,
&format!("a{{background:{gradient}(color-mix(in lab,red,green)calc(1px)calc(2px),color-mix(in lab,blue,red)calc(98%)calc(99%))}}"),
"",
);
        expect_printed_lower_unsupported(
            compat::GRADIENT_DOUBLE_POSITION,
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      color-mix(in lab, red, green) calc(1px),
      color-mix(in lab, red, green) calc(2px),
      color-mix(in lab, blue, red) calc(98%),
      color-mix(in lab, blue, red) calc(99%));
}}
"#
            ),
            "",
        );
        expect_printed_lower_mangle(
            code,
            &format!(
                r#"a {{
  background:
    {gradient}(
      color-mix(in lab, red, green) 1px,
      color-mix(in lab, red, green) 2px,
      color-mix(in lab, blue, red) 98%,
      color-mix(in lab, blue, red) 99%);
}}
"#
            ),
            "",
        );

        // Color space interpolation
        expect_printed_lower_unsupported(
            compat::GRADIENT_INTERPOLATION,
            &format!("a {{ background: {gradient}(in srgb, red, green) }}"),
            &format!("a {{\n  background: {gradient}(#ff0000, #008000);\n}}\n"),
            "",
        );
        expect_printed_lower_unsupported(
            compat::GRADIENT_INTERPOLATION,
            &format!("a {{ background: {gradient}(in srgb-linear, red, green) }}"),
            &format!(
                r#"a {{
  background:
    {gradient}(
      #ff0000,
      #fb1300,
      #f81f00 6.25%,
      #f02e00 12.5%,
      #e14200 25%,
      #bc5c00,
      #897000 75%,
      #637800 87.5%,
      #477c00 93.75%,
      #317e00,
      #008000);
}}
"#
            ),
            "",
        );
        expect_printed_lower_unsupported(
            compat::GRADIENT_INTERPOLATION,
            &format!("a {{ background: {gradient}(in lab, red, green) }}"),
            &format!(
                r#"a {{
  background:
    {gradient}(
      #ff0000,
      color(xyz 0.396 0.211 0.019),
      color(xyz 0.38 0.209 0.02) 6.25%,
      color(xyz 0.35 0.205 0.02) 12.5%,
      color(xyz 0.294 0.198 0.02) 25%,
      color(xyz 0.2 0.183 0.022),
      color(xyz 0.129 0.168 0.024) 75%,
      color(xyz 0.101 0.161 0.025) 87.5%,
      color(xyz 0.089 0.158 0.025) 93.75%,
      color(xyz 0.083 0.156 0.025),
      #008000);
}}
"#
            ),
            "",
        );

        // Hue interpolation
        expect_printed_lower_unsupported(
            compat::GRADIENT_INTERPOLATION,
            &format!("a {{ background: {gradient}(in hsl shorter hue, red, green) }}"),
            &format!(
                r#"a {{
  background:
    {gradient}(
      #ff0000,
      #df7000,
      #bfbf00,
      #50a000,
      #008000);
}}
"#
            ),
            "",
        );
        expect_printed_lower_unsupported(
            compat::GRADIENT_INTERPOLATION,
            &format!("a {{ background: {gradient}(in hsl longer hue, red, green) }}"),
            &format!(
                r#"a {{
  background:
    {gradient}(
      #ff0000,
      #ef0078,
      #df00df,
      #6800cf,
      #0000c0,
      #0058b0,
      #00a0a0,
      #009048,
      #008000);
}}
"#
            ),
            "",
        );
    }
}

#[test]
fn declaration() {
    expect_printed(".decl {}", ".decl {\n}\n", "");
    expect_printed(".decl { a: b }", ".decl {\n  a: b;\n}\n", "");
    expect_printed(".decl { a: b; }", ".decl {\n  a: b;\n}\n", "");
    expect_printed(".decl { a: b; c: d }", ".decl {\n  a: b;\n  c: d;\n}\n", "");
    expect_printed(".decl { a: b; c: d; }", ".decl {\n  a: b;\n  c: d;\n}\n", "");
    expect_printed(".decl { a { b: c; } }", ".decl {\n  a {\n    b: c;\n  }\n}\n", "");
    expect_printed(".decl { & a { b: c; } }", ".decl {\n  & a {\n    b: c;\n  }\n}\n", "");

    // See http://browserhacks.com/
    expect_printed(
        ".selector { (;property: value;); }",
        ".selector {\n  (;property: value;);\n}\n",
        "<stdin>: WARNING: Expected identifier but found \"(\"\n",
    );
    expect_printed(
        ".selector { [;property: value;]; }",
        ".selector {\n  [;property: value;];\n}\n",
        "<stdin>: WARNING: Expected identifier but found \"[\"\n",
    );
    expect_printed(".selector, {}", ".selector, {\n}\n", "<stdin>: WARNING: Unexpected \"{\"\n");
    expect_printed(".selector\\ {}", ".selector\\  {\n}\n", "");
    expect_printed(".selector { property: value\\9; }", ".selector {\n  property: value\\\t;\n}\n", "");
    expect_printed("@media \\0screen\\,screen\\9 {}", "@media \u{FFFD}screen\\,screen\\\t {\n}\n", "");
}

#[test]
fn selector() {
    expect_printed("a{}", "a {\n}\n", "");
    expect_printed("a {}", "a {\n}\n", "");
    expect_printed("a b {}", "a b {\n}\n", "");

    expect_printed("a/**/b {}", "ab {\n}\n", "<stdin>: WARNING: Unexpected \"b\"\n");
    expect_printed("a/**/.b {}", "a.b {\n}\n", "");
    expect_printed("a/**/:b {}", "a:b {\n}\n", "");
    expect_printed("a/**/[b] {}", "a[b] {\n}\n", "");
    expect_printed("a>/**/b {}", "a > b {\n}\n", "");
    expect_printed("a+/**/b {}", "a + b {\n}\n", "");
    expect_printed("a~/**/b {}", "a ~ b {\n}\n", "");

    expect_printed("[b]{}", "[b] {\n}\n", "");
    expect_printed("[b] {}", "[b] {\n}\n", "");
    expect_printed("a[b] {}", "a[b] {\n}\n", "");
    expect_printed("a [b] {}", "a [b] {\n}\n", "");
    expect_printed("[] {}", "[] {\n}\n", "<stdin>: WARNING: Expected identifier but found \"]\"\n");
    expect_printed(
        "[b {}",
        "[b] {\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );
    expect_printed("[b]] {}", "[b]] {\n}\n", "<stdin>: WARNING: Unexpected \"]\"\n");
    expect_printed(
        "a[b {}",
        "a[b] {\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );
    expect_printed("a[b]] {}", "a[b]] {\n}\n", "<stdin>: WARNING: Unexpected \"]\"\n");
    expect_printed("[b]a {}", "[b]a {\n}\n", "<stdin>: WARNING: Unexpected \"a\"\n");

    expect_printed("[|b]{}", "[b] {\n}\n", ""); // "[|b]" is equivalent to "[b]"
    expect_printed("[*|b]{}", "[*|b] {\n}\n", "");
    expect_printed("[a|b]{}", "[a|b] {\n}\n", "");
    expect_printed("[a|b|=\"c\"]{}", "[a|b|=c] {\n}\n", "");
    expect_printed("[a|b |= \"c\"]{}", "[a|b|=c] {\n}\n", "");
    expect_printed("[a||b] {}", "[a||b] {\n}\n", "<stdin>: WARNING: Expected identifier but found \"|\"\n");
    expect_printed("[* | b] {}", "[* | b] {\n}\n", "<stdin>: WARNING: Expected \"|\" but found whitespace\n");
    expect_printed("[a | b] {}", "[a | b] {\n}\n", "<stdin>: WARNING: Expected \"=\" but found whitespace\n");

    expect_printed("[b=\"c\"] {}", "[b=c] {\n}\n", "");
    expect_printed("[b=\"c d\"] {}", "[b=\"c d\"] {\n}\n", "");
    expect_printed("[b=\"0c\"] {}", "[b=\"0c\"] {\n}\n", "");
    expect_printed("[b~=\"c\"] {}", "[b~=c] {\n}\n", "");
    expect_printed("[b^=\"c\"] {}", "[b^=c] {\n}\n", "");
    expect_printed("[b$=\"c\"] {}", "[b$=c] {\n}\n", "");
    expect_printed("[b*=\"c\"] {}", "[b*=c] {\n}\n", "");
    expect_printed("[b|=\"c\"] {}", "[b|=c] {\n}\n", "");
    expect_printed(
        "[b?=\"c\"] {}",
        "[b?=\"c\"] {\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );

    expect_printed("[b = \"c\"] {}", "[b=c] {\n}\n", "");
    expect_printed("[b ~= \"c\"] {}", "[b~=c] {\n}\n", "");
    expect_printed("[b ^= \"c\"] {}", "[b^=c] {\n}\n", "");
    expect_printed("[b $= \"c\"] {}", "[b$=c] {\n}\n", "");
    expect_printed("[b *= \"c\"] {}", "[b*=c] {\n}\n", "");
    expect_printed("[b |= \"c\"] {}", "[b|=c] {\n}\n", "");
    expect_printed(
        "[b ?= \"c\"] {}",
        "[b ?= \"c\"] {\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );

    expect_printed("[b = \"c\" i] {}", "[b=c i] {\n}\n", "");
    expect_printed("[b = \"c\" I] {}", "[b=c I] {\n}\n", "");
    expect_printed("[b = \"c\" s] {}", "[b=c s] {\n}\n", "");
    expect_printed("[b = \"c\" S] {}", "[b=c S] {\n}\n", "");
    expect_printed(
        "[b i] {}",
        "[b i] {\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );
    expect_printed(
        "[b I] {}",
        "[b I] {\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );
    expect_printed(
        "[b s] {}",
        "[b s] {\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );
    expect_printed(
        "[b S] {}",
        "[b S] {\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );

    expect_printed("|b {}", "|b {\n}\n", "");
    expect_printed("|* {}", "|* {\n}\n", "");
    expect_printed("a|b {}", "a|b {\n}\n", "");
    expect_printed("a|* {}", "a|* {\n}\n", "");
    expect_printed("*|b {}", "*|b {\n}\n", "");
    expect_printed("*|* {}", "*|* {\n}\n", "");
    expect_printed("a||b {}", "a||b {\n}\n", "<stdin>: WARNING: Expected identifier but found \"|\"\n");

    expect_printed("a+b {}", "a + b {\n}\n", "");
    expect_printed("a>b {}", "a > b {\n}\n", "");
    expect_printed("a+b {}", "a + b {\n}\n", "");
    expect_printed("a~b {}", "a ~ b {\n}\n", "");

    expect_printed("a + b {}", "a + b {\n}\n", "");
    expect_printed("a > b {}", "a > b {\n}\n", "");
    expect_printed("a + b {}", "a + b {\n}\n", "");
    expect_printed("a ~ b {}", "a ~ b {\n}\n", "");

    expect_printed("::b {}", "::b {\n}\n", "");
    expect_printed("*::b {}", "*::b {\n}\n", "");
    expect_printed("a::b {}", "a::b {\n}\n", "");
    expect_printed("::b(c) {}", "::b(c) {\n}\n", "");
    expect_printed("*::b(c) {}", "*::b(c) {\n}\n", "");
    expect_printed("a::b(c) {}", "a::b(c) {\n}\n", "");
    expect_printed("a:b:c {}", "a:b:c {\n}\n", "");
    expect_printed("a:b(:c) {}", "a:b(:c) {\n}\n", "");
    expect_printed("a: b {}", "a: b {\n}\n", "<stdin>: WARNING: Expected identifier but found whitespace\n");
    expect_printed(":is(a)b {}", ":is(a)b {\n}\n", "<stdin>: WARNING: Unexpected \"b\"\n");
    expect_printed("a:b( c ) {}", "a:b(c) {\n}\n", "");
    expect_printed("a:b( c , d ) {}", "a:b(c, d) {\n}\n", "");
    expect_printed("a:is( c ) {}", "a:is(c) {\n}\n", "");
    expect_printed("a:is( c , d ) {}", "a:is(c, d) {\n}\n", "");

    // Check an empty <forgiving-selector-list> (see https://github.com/evanw/esbuild/issues/4232)
    expect_printed(":is() {}", ":is() {\n}\n", "");
    expect_printed(":where() {}", ":where() {\n}\n", "");
    expect_printed(":not(:is()) {}", ":not(:is()) {\n}\n", "");
    expect_printed(":not(:where()) {}", ":not(:where()) {\n}\n", "");
    expect_printed(":not() {}", ":not() {\n}\n", "<stdin>: WARNING: Unexpected \")\"\n");

    // These test cases previously caused a hang (see https://github.com/evanw/esbuild/issues/2276)
    expect_printed(":x(", ":x() {\n}\n", "<stdin>: WARNING: Unexpected end of file\n");
    expect_printed(
        ":x( {}",
        ":x({}) {\n}\n",
        "<stdin>: WARNING: Expected \")\" to go with \"(\"\n<stdin>: NOTE: The unbalanced \"(\" is here:\n",
    );
    expect_printed(
        ":x(, :y() {}",
        ":x(, :y() {}) {\n}\n",
        "<stdin>: WARNING: Expected \")\" to go with \"(\"\n<stdin>: NOTE: The unbalanced \"(\" is here:\n",
    );

    expect_printed("#id {}", "#id {\n}\n", "");
    expect_printed("#--0 {}", "#--0 {\n}\n", "");
    expect_printed("#\\-0 {}", "#\\-0 {\n}\n", "");
    expect_printed("#\\30 {}", "#\\30  {\n}\n", "");
    expect_printed("div#id {}", "div#id {\n}\n", "");
    expect_printed("div#--0 {}", "div#--0 {\n}\n", "");
    expect_printed("div#\\-0 {}", "div#\\-0 {\n}\n", "");
    expect_printed("div#\\30 {}", "div#\\30  {\n}\n", "");
    expect_printed("#0 {}", "#0 {\n}\n", "<stdin>: WARNING: Unexpected \"#0\"\n");
    expect_printed("#-0 {}", "#-0 {\n}\n", "<stdin>: WARNING: Unexpected \"#-0\"\n");
    expect_printed("div#0 {}", "div#0 {\n}\n", "<stdin>: WARNING: Unexpected \"#0\"\n");
    expect_printed("div#-0 {}", "div#-0 {\n}\n", "<stdin>: WARNING: Unexpected \"#-0\"\n");

    expect_printed(
        "div::before::after::selection::first-line::first-letter {color:red}",
        "div::before::after::selection::first-line::first-letter {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "div::before::after::selection::first-line::first-letter {color:red}",
        "div:before:after::selection:first-line:first-letter {\n  color: red;\n}\n",
        "",
    );

    // Make sure '-' and '\\' consume an ident-like token instead of a name
    expect_printed("_:-ms-lang(x) {}", "_:-ms-lang(x) {\n}\n", "");
    expect_printed("_:\\ms-lang(x) {}", "_:ms-lang(x) {\n}\n", "");

    expect_printed(
        ":local(a, b) {}",
        ":local(a, b) {\n}\n",
        concat!(
            "<stdin>: WARNING: Unexpected \",\" inside \":local(...)\"\n",
            "NOTE: Different CSS tools behave differently in this case, so esbuild doesn't allow it. Either remove ",
            "this comma or split this selector up into multiple comma-separated \":local(...)\" selectors instead.\n",
        ),
    );
    expect_printed(
        ":global(a, b) {}",
        ":global(a, b) {\n}\n",
        concat!(
            "<stdin>: WARNING: Unexpected \",\" inside \":global(...)\"\n",
            "NOTE: Different CSS tools behave differently in this case, so esbuild doesn't allow it. Either remove ",
            "this comma or split this selector up into multiple comma-separated \":global(...)\" selectors instead.\n",
        ),
    );
}

#[test]
fn nested_selector() {
    let sass_warning_wrap = concat!(
"NOTE: CSS nesting syntax does not allow the \"&\" selector to come before ",
"a type selector. You can wrap this selector in \":is(...)\" as a workaround. ",
"This restriction exists to avoid problems with SASS nesting, where the same syntax ",
"means something very different that has no equivalent in real CSS (appending a suffix to the parent selector).\n",
);
    let sass_warning_move = concat!(
"NOTE: CSS nesting syntax does not allow the \"&\" selector to come before ",
"a type selector. You can move the \"&\" to the end of this selector as a workaround. ",
"This restriction exists to avoid problems with SASS nesting, where the same syntax ",
"means something very different that has no equivalent in real CSS (appending a suffix to the parent selector).\n",
);

    expect_printed("& {}", "& {\n}\n", "");
    expect_printed("& b {}", "& b {\n}\n", "");
    expect_printed("&:b {}", "&:b {\n}\n", "");
    expect_printed(
"&* {}",
"&* {\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"*\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed(
"&|b {}",
"&|b {\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"|b\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed(
"&*|b {}",
"&*|b {\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"*|b\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed(
"&a|b {}",
"&a|b {\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"a|b\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed("&[a] {}", "&[a] {\n}\n", "");

    expect_printed("a { & {} }", "a {\n  & {\n  }\n}\n", "");
    expect_printed("a { & b {} }", "a {\n  & b {\n  }\n}\n", "");
    expect_printed("a { &:b {} }", "a {\n  &:b {\n  }\n}\n", "");
    expect_printed(
"a { &* {} }",
"a {\n  &* {\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"*\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed(
"a { &|b {} }",
"a {\n  &|b {\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"|b\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed(
"a { &*|b {} }",
"a {\n  &*|b {\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"*|b\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed(
"a { &a|b {} }",
"a {\n  &a|b {\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"a|b\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed("a { &[b] {} }", "a {\n  &[b] {\n  }\n}\n", "");

    expect_printed("a { && {} }", "a {\n  && {\n  }\n}\n", "");
    expect_printed("a { & + & {} }", "a {\n  & + & {\n  }\n}\n", "");
    expect_printed("a { & > & {} }", "a {\n  & > & {\n  }\n}\n", "");
    expect_printed("a { & ~ & {} }", "a {\n  & ~ & {\n  }\n}\n", "");
    expect_printed("a { & + c& {} }", "a {\n  & + c& {\n  }\n}\n", "");
    expect_printed("a { .b& + & {} }", "a {\n  &.b + & {\n  }\n}\n", "");
    expect_printed("a { .b& + c& {} }", "a {\n  &.b + c& {\n  }\n}\n", "");
    expect_printed("a { & + & > & ~ & {} }", "a {\n  & + & > & ~ & {\n  }\n}\n", "");

    // CSS nesting works for all tokens except identifiers and functions
    expect_printed("a { .b {} }", "a {\n  .b {\n  }\n}\n", "");
    expect_printed("a { #b {} }", "a {\n  #b {\n  }\n}\n", "");
    expect_printed("a { :b {} }", "a {\n  :b {\n  }\n}\n", "");
    expect_printed("a { [b] {} }", "a {\n  [b] {\n  }\n}\n", "");
    expect_printed("a { * {} }", "a {\n  * {\n  }\n}\n", "");
    expect_printed("a { |b {} }", "a {\n  |b {\n  }\n}\n", "");
    expect_printed("a { >b {} }", "a {\n  > b {\n  }\n}\n", "");
    expect_printed("a { +b {} }", "a {\n  + b {\n  }\n}\n", "");
    expect_printed("a { ~b {} }", "a {\n  ~ b {\n  }\n}\n", "");
    expect_printed("a { b {} }", "a {\n  b {\n  }\n}\n", "");
    expect_printed("a { b() {} }", "a {\n  b() {\n  }\n}\n", "<stdin>: WARNING: Unexpected \"b(\"\n");

    // Note: CSS nesting no longer requires each complex selector to contain "&"
    expect_printed("a { & b, c {} }", "a {\n  & b,\n  c {\n  }\n}\n", "");
    expect_printed("a { & b, & c {} }", "a {\n  & b,\n  & c {\n  }\n}\n", "");

    // Note: CSS nesting no longer requires the rule to be nested inside a parent
    // (instead un-nested CSS nesting refers to ":scope" or to ":root")
    expect_printed("& b, c {}", "& b,\nc {\n}\n", "");
    expect_printed("& b, & c {}", "& b,\n& c {\n}\n", "");
    expect_printed("b & {}", "b & {\n}\n", "");
    expect_printed("b &, c {}", "b &,\nc {\n}\n", "");

    expect_printed("a { .b & { color: red } }", "a {\n  .b & {\n    color: red;\n  }\n}\n", "");
    expect_printed("a { .b& { color: red } }", "a {\n  &.b {\n    color: red;\n  }\n}\n", "");
    expect_printed("a { .b&[c] { color: red } }", "a {\n  &.b[c] {\n    color: red;\n  }\n}\n", "");
    expect_printed("a { &[c] { color: red } }", "a {\n  &[c] {\n    color: red;\n  }\n}\n", "");
    expect_printed("a { [c]& { color: red } }", "a {\n  &[c] {\n    color: red;\n  }\n}\n", "");
    expect_printed_minify("a { .b & { color: red } }", "a{.b &{color:red}}", "");
    expect_printed_minify("a { .b& { color: red } }", "a{&.b{color:red}}", "");

    // Nested at-rules
    expect_printed("a { @media screen { color: red } }", "a {\n  @media screen {\n    color: red;\n  }\n}\n", "");
    expect_printed(
        "a { @media screen { .b { color: green } color: red } }",
        "a {\n  @media screen {\n    .b {\n      color: green;\n    }\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed(
        "a { @media screen { color: red; .b { color: green } } }",
        "a {\n  @media screen {\n    color: red;\n    .b {\n      color: green;\n    }\n  }\n}\n",
        "",
    );
    expect_printed(
"html { @layer base { block-size: 100%; @layer support { & body { min-block-size: 100%; } } } }",
"html {\n  @layer base {\n    block-size: 100%;\n    @layer support {\n      & body {\n        min-block-size: 100%;\n      }\n    }\n  }\n}\n",
"",
);
    expect_printed(
        ".card { aspect-ratio: 3/4; @scope (&) { :scope { border: 1px solid white } } }",
        ".card {\n  aspect-ratio: 3/4;\n  @scope (&) {\n    :scope {\n      border: 1px solid white;\n    }\n  }\n}\n",
        "",
    );

    // Minify an implicit leading "&"
    expect_printed_mangle("& { color: red }", "& {\n  color: red;\n}\n", "");
    expect_printed_mangle("& a { color: red }", "a {\n  color: red;\n}\n", "");
    expect_printed_mangle("& a, & b { color: red }", "a,\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle("& a, b { color: red }", "a,\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle("a, & b { color: red }", "a,\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle(
"& &a { color: red }",
"& &a {\n  color: red;\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"a\" directly after nesting selector \"&\"\n{sass_warning_move}"),
);
    expect_printed_mangle("& .x { color: red }", ".x {\n  color: red;\n}\n", "");
    expect_printed_mangle("& &.x { color: red }", "& &.x {\n  color: red;\n}\n", "");
    expect_printed_mangle("& + a { color: red }", "+ a {\n  color: red;\n}\n", "");
    expect_printed_mangle("& + a& { color: red }", "+ a& {\n  color: red;\n}\n", "");
    expect_printed_mangle("&.x { color: red }", "&.x {\n  color: red;\n}\n", "");
    expect_printed_mangle("a & { color: red }", "a & {\n  color: red;\n}\n", "");
    expect_printed_mangle(".x & { color: red }", ".x & {\n  color: red;\n}\n", "");
    expect_printed_mangle("div { & a { color: red } }", "div {\n  & a {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { & .x { color: red } }", "div {\n  .x {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { & .x, & a { color: red } }", "div {\n  .x,\n  a {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { .x, & a { color: red } }", "div {\n  .x,\n  a {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { & a& { color: red } }", "div {\n  & a& {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { & .x { color: red } }", "div {\n  .x {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { & &.x { color: red } }", "div {\n  & &.x {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { & + a { color: red } }", "div {\n  + a {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { & + a& { color: red } }", "div {\n  + a& {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { .x & { color: red } }", "div {\n  .x & {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle(
        "@media screen { & div { color: red } }",
        "@media screen {\n  div {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { @media screen { & div { color: red } } }",
        "a {\n  @media screen {\n    & div {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle("a { :has(& b) { color: red } }", "a {\n  :has(& b) {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("a { :has(& + b) { color: red } }", "a {\n  :has(& + b) {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle(
        "a { & .b:not(& .c) { color: red } }",
        "a {\n  & .b:not(& .c) {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { & .b:is(.c &) { color: red } }",
        "a {\n  & .b:is(.c &) {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { & + .b:not(& .c) { color: red } }",
        "a {\n  + .b:not(& .c) {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { & + .b:is(& .c) { color: red } }",
        "a {\n  + .b:is(& .c) {\n    color: red;\n  }\n}\n",
        "",
    );

    // Reorder selectors to enable removing "&"
    expect_printed_mangle(
        "reorder { & first, .second { color: red } }",
        "reorder {\n  .second,\n  first {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "reorder { & first, & .second { color: red } }",
        "reorder {\n  .second,\n  first {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "reorder { & first, #second { color: red } }",
        "reorder {\n  #second,\n  first {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "reorder { & first, [second] { color: red } }",
        "reorder {\n  [second],\n  first {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "reorder { & first, :second { color: red } }",
        "reorder {\n  :second,\n  first {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "reorder { & first, + second { color: red } }",
        "reorder {\n  + second,\n  first {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "reorder { & first, ~ second { color: red } }",
        "reorder {\n  ~ second,\n  first {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "reorder { & first, > second { color: red } }",
        "reorder {\n  > second,\n  first {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "reorder { & first, second, .third { color: red } }",
        "reorder {\n  .third,\n  second,\n  first {\n    color: red;\n  }\n}\n",
        "",
    );

    // Inline no-op nesting
    expect_printed_mangle("div { & { color: red } }", "div {\n  color: red;\n}\n", "");
    expect_printed_mangle("div { && { color: red } }", "div {\n  && {\n    color: red;\n  }\n}\n", "");
    expect_printed_mangle("div { zoom: 2; & { color: red } }", "div {\n  zoom: 2;\n  color: red;\n}\n", "");
    expect_printed_mangle(
        "div { zoom: 2; && { color: red } }",
        "div {\n  zoom: 2;\n  && {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle("div { &, & { color: red } zoom: 2 }", "div {\n  zoom: 2;\n  color: red;\n}\n", "");
    expect_printed_mangle(
        "div { &, && { color: red } zoom: 2 }",
        "div {\n  &,\n  && {\n    color: red;\n  }\n  zoom: 2;\n}\n",
        "",
    );
    expect_printed_mangle(
        "div { &&, & { color: red } zoom: 2 }",
        "div {\n  &&,\n  & {\n    color: red;\n  }\n  zoom: 2;\n}\n",
        "",
    );
    expect_printed_mangle(
        "div { a: 1; & { b: 4 } b: 2; && { c: 5 } c: 3 }",
        "div {\n  a: 1;\n  b: 2;\n  && {\n    c: 5;\n  }\n  c: 3;\n  b: 4;\n}\n",
        "",
    );
    expect_printed_mangle("div { .b { x: 1 } & { x: 2 } }", "div {\n  .b {\n    x: 1;\n  }\n  x: 2;\n}\n", "");
    expect_printed_mangle(
        "div { & { & { & { color: red } } & { & { zoom: 2 } } } }",
        "div {\n  color: red;\n  zoom: 2;\n}\n",
        "",
    );

    // Cannot inline no-op nesting with pseudo-elements (https://github.com/w3c/csswg-drafts/issues/7433)
    expect_printed_mangle("div, span:hover { & { color: red } }", "div,\nspan:hover {\n  color: red;\n}\n", "");
    expect_printed_mangle(
        "div, span::before { & { color: red } }",
        "div,\nspan:before {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span:before { & { color: red } }",
        "div,\nspan:before {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span::after { & { color: red } }",
        "div,\nspan:after {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span:after { & { color: red } }",
        "div,\nspan:after {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span::first-line { & { color: red } }",
        "div,\nspan:first-line {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span:first-line { & { color: red } }",
        "div,\nspan:first-line {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span::first-letter { & { color: red } }",
        "div,\nspan:first-letter {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span:first-letter { & { color: red } }",
        "div,\nspan:first-letter {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span::pseudo { & { color: red } }",
        "div,\nspan::pseudo {\n  & {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span:hover { @layer foo { & { color: red } } }",
        "div,\nspan:hover {\n  @layer foo {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span:hover { @media screen { & { color: red } } }",
        "div,\nspan:hover {\n  @media screen {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span::pseudo { @layer foo { & { color: red } } }",
        "div,\nspan::pseudo {\n  @layer foo {\n    & {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "div, span::pseudo { @media screen { & { color: red } } }",
        "div,\nspan::pseudo {\n  @media screen {\n    & {\n      color: red;\n    }\n  }\n}\n",
        "",
    );

    // Lowering tests for nesting
    let nesting_warning_is = concat!(
"<stdin>: WARNING: Transforming this CSS nesting syntax is not supported in the configured target environment\n",
"NOTE: The nesting transform for this case must generate an \":is(...)\" but the configured target environment does not support the \":is\" pseudo-class.\n",
);
    let nesting = compat::NESTING;
    let everything = !CSSFeature(0);
    expect_printed_lower_unsupported(nesting, ".foo { .bar { color: red } }", ".foo .bar {\n  color: red;\n}\n", "");
    expect_printed_lower_unsupported(nesting, ".foo { &.bar { color: red } }", ".foo.bar {\n  color: red;\n}\n", "");
    expect_printed_lower_unsupported(nesting, ".foo { & .bar { color: red } }", ".foo .bar {\n  color: red;\n}\n", "");
    expect_printed_lower_unsupported(
        nesting,
        ".foo .bar { .baz { color: red } }",
        ".foo .bar .baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo .bar { &.baz { color: red } }",
        ".foo .bar.baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo .bar { & .baz { color: red } }",
        ".foo .bar .baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo .bar { & > .baz { color: red } }",
        ".foo .bar > .baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo .bar { .baz & { color: red } }",
        ".baz :is(.foo .bar) {\n  color: red;\n}\n",
        "",
    ); // NOT the same as ".baz .foo .bar
    expect_printed_lower_unsupported(
        nesting,
        ".foo .bar { & .baz & { color: red } }",
        ".foo .bar .baz :is(.foo .bar) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo, .bar { .baz & { color: red } }",
        ".baz :is(.foo, .bar) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".foo, .bar { .baz & { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo, [bar~='abc'] { .baz { color: red } }",
        ":is(.foo, [bar~=abc]) .baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".foo, [bar~='abc'] { .baz { color: red } }",
        ".foo .baz,\n[bar~=abc] .baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo, [bar~='a b c'] { .baz { color: red } }",
        ":is(.foo, [bar~=\"a b c\"]) .baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".foo, [bar~='a b c'] { .baz { color: red } }",
        ".foo .baz,\n[bar~=\"a b c\"] .baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".baz { .foo, .bar { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".baz { .foo, .bar { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".baz { .foo, & .bar { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".baz { .foo, & .bar { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".baz { & .foo, .bar { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".baz { & .foo, .bar { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".baz { & .foo, & .bar { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".baz { & .foo, & .bar { color: red } }",
        ".baz .foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".baz { .foo, &.bar { color: red } }",
        ".baz .foo,\n.baz.bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".baz { &.foo, .bar { color: red } }",
        ".baz.foo,\n.baz .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".baz { &.foo, &.bar { color: red } }",
        ".baz.foo,\n.baz.bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".baz { &.foo, &.bar { color: red } }",
        ".baz.foo,\n.baz.bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { color: blue; & .bar { color: red } }",
        ".foo {\n  color: blue;\n}\n.foo .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { & .bar { color: red } color: blue }",
        ".foo {\n  color: blue;\n}\n.foo .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { color: blue; & .bar { color: red } zoom: 2 }",
        ".foo {\n  color: blue;\n  zoom: 2;\n}\n.foo .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".a, .b { .c, .d { color: red } }",
        ":is(.a, .b) .c,\n:is(.a, .b) .d {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".a, .b { .c, .d { color: red } }",
        ".a .c,\n.a .d,\n.b .c,\n.b .d {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".a, .b { & > & { color: red } }",
        ":is(.a, .b) > :is(.a, .b) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".a, .b { & > & { color: red } }",
        ".a > .a,\n.a > .b,\n.b > .a,\n.b > .b {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".a { color: red; > .b { color: green; > .c { color: blue } } }",
        ".a {\n  color: red;\n}\n.a > .b {\n  color: green;\n}\n.a > .b > .c {\n  color: blue;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "> .a { color: red; > .b { color: green; > .c { color: blue } } }",
        "> .a {\n  color: red;\n}\n> .a > .b {\n  color: green;\n}\n> .a > .b > .c {\n  color: blue;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo, .bar, .foo:before, .bar:after { &:hover { color: red } }",
        ":is(.foo, .bar):hover {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".foo, .bar, .foo:before, .bar:after { &:hover { color: red } }",
        ".foo:hover,\n.bar:hover {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo, .bar:before { &:hover { color: red } }",
        ".foo:hover {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo, .bar:before { :hover & { color: red } }",
        ":hover .foo {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".bar:before { &:hover { color: red } }",
        ":is():hover {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".bar:before { :hover & { color: red } }",
        ":hover :is() {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { &:after, & .bar { color: red } }",
        ".foo:after,\n.foo .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { & .bar, &:after { color: red } }",
        ".foo .bar,\n.foo:after {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".xy { :where(&.foo) { color: red } }",
        ":where(.xy.foo) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "div { :where(&.foo) { color: red } }",
        ":where(div.foo) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".xy { :where(.foo&) { color: red } }",
        ":where(.xy.foo) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "div { :where(.foo&) { color: red } }",
        ":where(div.foo) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".xy { :where([href]&) { color: red } }",
        ":where(.xy[href]) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "div { :where([href]&) { color: red } }",
        ":where(div[href]) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".xy { :where(:hover&) { color: red } }",
        ":where(.xy:hover) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "div { :where(:hover&) { color: red } }",
        ":where(div:hover) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".xy { :where(:is(.foo)&) { color: red } }",
        ":where(.xy:is(.foo)) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "div { :where(:is(.foo)&) { color: red } }",
        ":where(div:is(.foo)) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".xy { :where(.foo + &) { color: red } }",
        ":where(.foo + .xy) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "div { :where(.foo + &) { color: red } }",
        ":where(.foo + div) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".xy { :where(&, span:is(.foo &)) { color: red } }",
        ":where(.xy, span:is(.foo .xy)) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "div { :where(&, span:is(.foo &)) { color: red } }",
        ":where(div, span:is(.foo div)) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(nesting, "&, a { color: red }", ":scope,\na {\n  color: red;\n}\n", "");
    expect_printed_lower_unsupported(
        nesting,
        "&, a { .b { color: red } }",
        ":is(:scope, a) .b {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        "&, a { .b { color: red } }",
        ":scope .b,\na .b {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "&, a { .b { .c { color: red } } }",
        ":is(:scope, a) .b .c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        "&, a { .b { .c { color: red } } }",
        ":scope .b .c,\na .b .c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { > b, > c { color: red } }",
        "a > b,\na > c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        "a { > b, > c { color: red } }",
        "a > b,\na > c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { > b, + c { color: red } }",
        "a > b,\na + c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { & > b, & > c { color: red } }",
        "a > b,\na > c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        "a { & > b, & > c { color: red } }",
        "a > b,\na > c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { & > b, & + c { color: red } }",
        "a > b,\na + c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { > b&, > c& { color: red } }",
        "a > a:is(b),\na > a:is(c) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        "a { > b&, > c& { color: red } }",
        "a > a:is(b),\na > a:is(c) {\n  color: red;\n}\n",
        &format!("{nesting_warning_is}{nesting_warning_is}"),
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { > b&, + c& { color: red } }",
        "a > a:is(b),\na + a:is(c) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { > &.b, > &.c { color: red } }",
        "a > a.b,\na > a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        "a { > &.b, > &.c { color: red } }",
        "a > a.b,\na > a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { > &.b, + &.c { color: red } }",
        "a > a.b,\na + a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".a { > b&, > c& { color: red } }",
        ".a > b.a,\n.a > c.a {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".a { > b&, > c& { color: red } }",
        ".a > b.a,\n.a > c.a {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".a { > b&, + c& { color: red } }",
        ".a > b.a,\n.a + c.a {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".a { > &.b, > &.c { color: red } }",
        ".a > .a.b,\n.a > .a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".a { > &.b, > &.c { color: red } }",
        ".a > .a.b,\n.a > .a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".a { > &.b, + &.c { color: red } }",
        ".a > .a.b,\n.a + .a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "~ .a { > &.b, > &.c { color: red } }",
        "~ .a > .a.b,\n~ .a > .a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        "~ .a { > &.b, > &.c { color: red } }",
        "~ .a > .a.b,\n~ .a > .a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "~ .a { > &.b, + &.c { color: red } }",
        "~ .a > .a.b,\n~ .a + .a.c {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo .bar { > &.a, > &.b { color: red } }",
        ".foo .bar > :is(.foo .bar).a,\n.foo .bar > :is(.foo .bar).b {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        everything,
        ".foo .bar { > &.a, > &.b { color: red } }",
        ".foo .bar > :is(.foo .bar).a,\n.foo .bar > :is(.foo .bar).b {\n  color: red;\n}\n",
        &format!("{nesting_warning_is}{nesting_warning_is}"),
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo .bar { > &.a, + &.b { color: red } }",
        ".foo .bar > :is(.foo .bar).a,\n.foo .bar + :is(.foo .bar).b {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".demo { .lg { &.triangle, &.circle { color: red } } }",
        ".demo .lg.triangle,\n.demo .lg.circle {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".demo { .lg { .triangle, .circle { color: red } } }",
        ".demo .lg .triangle,\n.demo .lg .circle {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".card { .featured & & & { color: red } }",
        ".featured .card .card .card {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".a :has(> .c) { .b & { color: red } }",
        ".b :is(.a :has(> .c)) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(nesting, "a { :has(&) { color: red } }", ":has(a) {\n  color: red;\n}\n", "");
    expect_printed_lower_unsupported(nesting, "a { :has(> &) { color: red } }", ":has(> a) {\n  color: red;\n}\n", "");

    // Duplicate "&" may be used to increase specificity
    expect_printed_lower_unsupported(
        nesting,
        ".foo { &&&.bar { color: red } }",
        ".foo.foo.foo.bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { &&& .bar { color: red } }",
        ".foo.foo.foo .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { .bar&&& { color: red } }",
        ".foo.foo.foo.bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { .bar &&& { color: red } }",
        ".bar .foo.foo.foo {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { &.bar&.baz& { color: red } }",
        ".foo.foo.foo.bar.baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { &&&.bar { color: red } }",
        "a:is(a):is(a).bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { &&& .bar { color: red } }",
        "a:is(a):is(a) .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { .bar&&& { color: red } }",
        "a:is(a):is(a).bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { .bar &&& { color: red } }",
        ".bar a:is(a):is(a) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a { &.bar&.baz& { color: red } }",
        "a:is(a):is(a).bar.baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a, b { &&&.bar { color: red } }",
        ":is(a, b):is(a, b):is(a, b).bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a, b { &&& .bar { color: red } }",
        ":is(a, b):is(a, b):is(a, b) .bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a, b { .bar&&& { color: red } }",
        ":is(a, b):is(a, b):is(a, b).bar {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a, b { .bar &&& { color: red } }",
        ".bar :is(a, b):is(a, b):is(a, b) {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        "a, b { &.bar&.baz& { color: red } }",
        ":is(a, b):is(a, b):is(a, b).bar.baz {\n  color: red;\n}\n",
        "",
    );
    expect_printed_lower_unsupported(
        nesting,
        ".foo { &, &&.bar, &&& .baz { color: red } }",
        ".foo,\n.foo.foo.bar,\n.foo.foo.foo .baz {\n  color: red;\n}\n",
        "",
    );

    // These are invalid SASS-style nested suffixes
    expect_printed_lower(
".card { &--header { color: red } }",
".card {\n  &--header {\n    color: red;\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"--header\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed_lower(
".card { &__header { color: red } }",
".card {\n  &__header {\n    color: red;\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"__header\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed_lower(
".card { .nav &--header { color: red } }",
".card {\n  .nav &--header {\n    color: red;\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"--header\" directly after nesting selector \"&\"\n{sass_warning_move}"),
);
    expect_printed_lower(
".card { .nav &__header { color: red } }",
".card {\n  .nav &__header {\n    color: red;\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"__header\" directly after nesting selector \"&\"\n{sass_warning_move}"),
);
    expect_printed(
".card { &__header { color: red } }",
".card {\n  &__header {\n    color: red;\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"__header\" directly after nesting selector \"&\"\n{sass_warning_wrap}"),
);
    expect_printed(
".card { .nav &__header { color: red } }",
".card {\n  .nav &__header {\n    color: red;\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"__header\" directly after nesting selector \"&\"\n{sass_warning_move}"),
);
    expect_printed(
".card { .nav, &__header { color: red } }",
".card {\n  .nav, &__header {\n    color: red;\n  }\n}\n",
&format!("<stdin>: WARNING: Cannot use type selector \"__header\" directly after nesting selector \"&\"\n{sass_warning_move}"),
);

    // Check pseudo-elements (those coming through "&" must be dropped)
    expect_printed_lower("a, b::before { &.foo { color: red } }", "a.foo {\n  color: red;\n}\n", "");
    expect_printed_lower("a, b::before { & .foo { color: red } }", "a .foo {\n  color: red;\n}\n", "");
    expect_printed_lower("a { &.foo, &::before { color: red } }", "a.foo,\na::before {\n  color: red;\n}\n", "");
    expect_printed_lower("a { & .foo, & ::before { color: red } }", "a .foo,\na ::before {\n  color: red;\n}\n", "");
    expect_printed_lower(
        "a, b::before { color: blue; &.foo, &::after { color: red } }",
        "a,\nb::before {\n  color: blue;\n}\na.foo,\na::after {\n  color: red;\n}\n",
        "",
    );

    // Test at-rules
    expect_printed_lower(".foo { @media screen {} }", "", "");
    expect_printed_lower(
        ".foo { @media screen { color: red } }",
        "@media screen {\n  .foo {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo { @media screen { &:hover { color: red } } }",
        "@media screen {\n  .foo:hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo { @media screen { :hover { color: red } } }",
        "@media screen {\n  .foo :hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo, .bar { @media screen { color: red } }",
        "@media screen {\n  .foo,\n  .bar {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo, .bar { @media screen { &:hover { color: red } } }",
        "@media screen {\n  .foo:hover,\n  .bar:hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo, .bar { @media screen { :hover { color: red } } }",
        "@media screen {\n  .foo :hover,\n  .bar :hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(".foo { @layer xyz {} }", "@layer xyz;\n", "");
    expect_printed_lower(".foo { @layer xyz { color: red } }", "@layer xyz {\n  .foo {\n    color: red;\n  }\n}\n", "");
    expect_printed_lower(
        ".foo { @layer xyz { &:hover { color: red } } }",
        "@layer xyz {\n  .foo:hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo { @layer xyz { :hover { color: red } } }",
        "@layer xyz {\n  .foo :hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo, .bar { @layer xyz { color: red } }",
        "@layer xyz {\n  .foo,\n  .bar {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo, .bar { @layer xyz { &:hover { color: red } } }",
        "@layer xyz {\n  .foo:hover,\n  .bar:hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".foo, .bar { @layer xyz { :hover { color: red } } }",
        "@layer xyz {\n  .foo :hover,\n  .bar :hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
"@media screen { @media (min-width: 900px) { a, b { &:hover { color: red } } } }",
"@media screen {\n  @media (min-width: 900px) {\n    a:hover,\n    b:hover {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_lower(
"@supports (display: flex) { @supports selector(h2 > p) { a, b { &:hover { color: red } } } }",
"@supports (display: flex) {\n  @supports selector(h2 > p) {\n    a:hover,\n    b:hover {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_lower(
        "@layer foo { @layer bar { a, b { &:hover { color: red } } } }",
        "@layer foo {\n  @layer bar {\n    a:hover,\n    b:hover {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        ".card { @supports (selector(&)) { &:hover { color: red } } }",
        "@supports (selector(&)) {\n  .card:hover {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
"html { @layer base { color: blue; @layer support { & body { color: red } } } }",
"@layer base {\n  html {\n    color: blue;\n  }\n  @layer support {\n    html body {\n      color: red;\n    }\n  }\n}\n",
"",
);

    // https://github.com/w3c/csswg-drafts/issues/7961#issuecomment-1549874958
    expect_printed(
        "@media screen { a { x: y } x: y; b { x: y } }",
        "@media screen {\n  a {\n    x: y;\n  }\n  x: y;\n  b {\n    x: y;\n  }\n}\n",
        "",
    );
    expect_printed(
        ":root { @media screen { a { x: y } x: y; b { x: y } } }",
        ":root {\n  @media screen {\n    a {\n      x: y;\n    }\n    x: y;\n    b {\n      x: y;\n    }\n  }\n}\n",
        "",
    );

    // Nested at-rules work with pseudo-elements while nested "&" rules do not
    // See: https://github.com/evanw/esbuild/issues/4265
    expect_printed_lower(
        "::placeholder { color: red; body & { color: green } }",
        "::placeholder {\n  color: red;\n}\nbody :is() {\n  color: green;\n}\n",
        "",
    );
    expect_printed_lower(
        "::placeholder { color: red; @supports (color: green) { color: green } }",
        "::placeholder {\n  color: red;\n}\n@supports (color: green) {\n  ::placeholder {\n    color: green;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "::placeholder { opacity: 0.5; @layer base { color: green } }",
        "::placeholder {\n  opacity: 0.5;\n}\n@layer base {\n  ::placeholder {\n    color: green;\n  }\n}\n",
        "",
    );
}

#[test]
fn custom_property_containing_braces() {
    // CSS custom properties must be able to store JSON-like values
    // See: https://github.com/w3c/csswg-drafts/issues/7961
    expect_printed("div { --foo:hover{color:red}zoom:2; }", "div {\n  --foo:hover{color:red}zoom:2;\n}\n", "");
    expect_printed(
        "div { --foo:hover { color: red } zoom: 2; }",
        "div {\n  --foo:hover { color: red } zoom: 2;\n}\n",
        "",
    );
    expect_printed(
        "div { --foo : hover { color : red } zoom : 2 ; }",
        "div {\n  --foo: hover { color : red } zoom : 2 ;\n}\n",
        "",
    );
    expect_printed(
        "div { --foo + hover { color : red } zoom : 2 ; }",
        "div {\n  --foo + hover {\n    color: red;\n  }\n  zoom: 2;\n}\n",
        "",
    );
}

#[test]
fn bad_qualified_rules() {
    expect_printed("$bad: rule;", "$bad: rule; {\n}\n", "<stdin>: WARNING: Unexpected \"$\"\n");
    expect_printed(
        "$bad: rule; div { color: red }",
        "$bad: rule; div {\n  color: red;\n}\n",
        "<stdin>: WARNING: Unexpected \"$\"\n",
    );
    expect_printed("$bad { color: red }", "$bad {\n  color: red;\n}\n", "<stdin>: WARNING: Unexpected \"$\"\n");
    expect_printed(
        "a { div.major { color: blue } color: red }",
        "a {\n  div.major {\n    color: blue;\n  }\n  color: red;\n}\n",
        "",
    );
    expect_printed(
        "a { div:hover { color: blue } color: red }",
        "a {\n  div:hover {\n    color: blue;\n  }\n  color: red;\n}\n",
        "",
    );
    expect_printed(
        "a { div:hover { color: blue }; color: red }",
        "a {\n  div:hover {\n    color: blue;\n  }\n  color: red;\n}\n",
        "",
    );
    expect_printed(
        "a { div:hover { color: blue } ; color: red }",
        "a {\n  div:hover {\n    color: blue;\n  }\n  color: red;\n}\n",
        "",
    );
    expect_printed("! { x: y; }", "! {\n  x: y;\n}\n", "<stdin>: WARNING: Unexpected \"!\"\n");
    expect_printed(
        "! { x: {} }",
        "! {\n  x: {\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"!\"\n<stdin>: WARNING: Expected identifier but found whitespace\n",
    );
    expect_printed(
        "a { *width: 100%; height: 1px }",
        "a {\n  *width: 100%;\n  height: 1px;\n}\n",
        "<stdin>: WARNING: Expected identifier but found \"*\"\n",
    );
    expect_printed(
        "a { garbage; height: 1px }",
        "a {\n  garbage;\n  height: 1px;\n}\n",
        "<stdin>: WARNING: Expected \":\"\n",
    );
    expect_printed(
        "a { !; height: 1px }",
        "a {\n  !;\n  height: 1px;\n}\n",
        "<stdin>: WARNING: Expected identifier but found \"!\"\n",
    );
}

#[test]
fn at_rule() {
    expect_printed("@unknown", "@unknown;\n", "<stdin>: WARNING: Expected \"{\" but found end of file\n");
    expect_printed("@unknown;", "@unknown;\n", "");
    expect_printed("@unknown{}", "@unknown {}\n", "");
    expect_printed("@unknown x;", "@unknown x;\n", "");
    expect_printed("@unknown{\na: b;\nc: d;\n}", "@unknown { a: b; c: d; }\n", "");

    expect_printed("@unknown", "@unknown;\n", "<stdin>: WARNING: Expected \"{\" but found end of file\n");
    expect_printed("@", "@ {\n}\n", "<stdin>: WARNING: Unexpected \"@\"\n");
    expect_printed("@;", "@; {\n}\n", "<stdin>: WARNING: Unexpected \"@\"\n");
    expect_printed("@{}", "@ {\n}\n", "<stdin>: WARNING: Unexpected \"@\"\n");

    expect_printed("@viewport { width: 100vw }", "@viewport {\n  width: 100vw;\n}\n", "");
    expect_printed("@-ms-viewport { width: 100vw }", "@-ms-viewport {\n  width: 100vw;\n}\n", "");

    expect_printed(
        "@document url(\"https://www.example.com/\") { h1 { color: green } }",
        "@document url(https://www.example.com/) {\n  h1 {\n    color: green;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@-moz-document url-prefix() { h1 { color: green } }",
        "@-moz-document url-prefix() {\n  h1 {\n    color: green;\n  }\n}\n",
        "",
    );

    expect_printed("@media foo { bar }", "@media foo {\n  bar {\n  }\n}\n", "<stdin>: WARNING: Unexpected \"}\"\n");
    expect_printed(
        "@media foo { bar {}",
        "@media foo {\n  bar {\n  }\n}\n",
        "<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
    );
    expect_printed(
        "@media foo {",
        "@media foo {\n}\n",
        "<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
    );
    expect_printed("@media foo", "@media foo {\n}\n", "<stdin>: WARNING: Expected \"{\" but found end of file\n");
    expect_printed("@media", "@media {\n}\n", "<stdin>: WARNING: Expected \"{\" but found end of file\n");

    // https://www.w3.org/TR/css-page-3/#syntax-page-selector
    expect_printed(
        r#"
		@page :first { margin: 0 }
		@page {
			@top-left-corner { content: 'tlc' }
			@top-left { content: 'tl' }
			@top-center { content: 'tc' }
			@top-right { content: 'tr' }
			@top-right-corner { content: 'trc' }
			@bottom-left-corner { content: 'blc' }
			@bottom-left { content: 'bl' }
			@bottom-center { content: 'bc' }
			@bottom-right { content: 'br' }
			@bottom-right-corner { content: 'brc' }
			@left-top { content: 'lt' }
			@left-middle { content: 'lm' }
			@left-bottom { content: 'lb' }
			@right-top { content: 'rt' }
			@right-middle { content: 'rm' }
			@right-bottom { content: 'rb' }
		}
	"#,
        r#"@page :first {
  margin: 0;
}
@page {
  @top-left-corner {
    content: "tlc";
  }
  @top-left {
    content: "tl";
  }
  @top-center {
    content: "tc";
  }
  @top-right {
    content: "tr";
  }
  @top-right-corner {
    content: "trc";
  }
  @bottom-left-corner {
    content: "blc";
  }
  @bottom-left {
    content: "bl";
  }
  @bottom-center {
    content: "bc";
  }
  @bottom-right {
    content: "br";
  }
  @bottom-right-corner {
    content: "brc";
  }
  @left-top {
    content: "lt";
  }
  @left-middle {
    content: "lm";
  }
  @left-bottom {
    content: "lb";
  }
  @right-top {
    content: "rt";
  }
  @right-middle {
    content: "rm";
  }
  @right-bottom {
    content: "rb";
  }
}
"#,
        "",
    );

    // https://drafts.csswg.org/css-fonts-4/#font-palette-values
    expect_printed(
        r#"
		@font-palette-values --Augusta {
			font-family: Handover Sans;
			base-palette: 3;
			override-colors: 1 rgb(43, 12, 9), 2 #000, 3 var(--highlight)
		}
	"#,
        r#"@font-palette-values --Augusta {
  font-family: Handover Sans;
  base-palette: 3;
  override-colors:
    1 rgb(43, 12, 9),
    2 #000,
    3 var(--highlight);
}
"#,
        "",
    );

    // https://drafts.csswg.org/css-contain-3/#container-rule
    expect_printed(
        r#"
		@container my-layout (inline-size > 45em) {
			.foo {
				color: skyblue;
			}
		}
	"#,
        r#"@container my-layout (inline-size > 45em) {
  .foo {
    color: skyblue;
  }
}
"#,
        "",
    );
    expect_printed_minify(
        r#"@container card ( inline-size > 30em ) and style( --responsive = true ) {
	.foo {
		color: skyblue;
	}
}"#,
        "@container card (inline-size > 30em) and style(--responsive = true){.foo{color:skyblue}}",
        "",
    );
    expect_printed_mangle_minify(
        r#"@supports ( container-type: size ) {
	@container ( width <= 150px ) {
		#inner {
			background-color: skyblue;
		}
	}
}"#,
        "@supports (container-type: size){@container (width <= 150px){#inner{background-color:#87ceeb}}}",
        "",
    );

    // https://drafts.csswg.org/css-view-transitions-2/#view-transition-rule
    expect_printed(
        "@view-transition { navigation: auto; types: check; }",
        r#"@view-transition {
  navigation: auto;
  types: check;
}
"#,
        "",
    );
    expect_printed_minify(
        r#"@view-transition {
	navigation: auto;
	types: check;
}"#,
        "@view-transition{navigation:auto;types:check}",
        "",
    );

    // https://drafts.csswg.org/css-transitions-2/#defining-before-change-style-the-starting-style-rule
    expect_printed(
        r#"
		@starting-style {
			h1 {
				background-color: transparent;
			}
			@layer foo {
				div {
					height: 100px;
				}
			}
		}
	"#,
        r#"@starting-style {
  h1 {
    background-color: transparent;
  }
  @layer foo {
    div {
      height: 100px;
    }
  }
}
"#,
        "",
    );

    expect_printed_minify(
        r#"@starting-style {
	h1 {
		background-color: transparent;
	}
}"#,
        "@starting-style{h1{background-color:transparent}}",
        "",
    );

    // https://drafts.csswg.org/css-counter-styles/#the-counter-style-rule
    expect_printed(
        r#"
		@counter-style box-corner {
			system: fixed;
			symbols: ◰ ◳ ◲ ◱;
			suffix: ': '
		}
	"#,
        r#"@counter-style box-corner {
  system: fixed;
  symbols: ◰ ◳ ◲ ◱;
  suffix: ": ";
}
"#,
        "",
    );

    // https://drafts.csswg.org/css-fonts/#font-feature-values
    expect_printed(
        r#"
		@font-feature-values Roboto {
			font-display: swap;
		}
	"#,
        r#"@font-feature-values Roboto {
  font-display: swap;
}
"#,
        "",
    );
    expect_printed(
        r#"
		@font-feature-values Bongo {
			@swash { ornate: 1 }
		}
	"#,
        r#"@font-feature-values Bongo {
  @swash {
    ornate: 1;
  }
}
"#,
        "",
    );

    // https://drafts.csswg.org/css-anchor-position-1/#at-ruledef-position-try
    expect_printed(
        r#"@position-try --foo { top: 0 }"#,
        r#"@position-try --foo {
  top: 0;
}
"#,
        "",
    );
    expect_printed_minify(r#"@position-try --foo { top: 0; }"#, r#"@position-try --foo{top:0}"#, "");
}

#[test]
fn at_charset() {
    expect_printed("@charset \"UTF-8\";", "@charset \"UTF-8\";\n", "");
    expect_printed("@charset 'UTF-8';", "@charset \"UTF-8\";\n", "");
    expect_printed("@charset \"utf-8\";", "@charset \"utf-8\";\n", "");
    expect_printed("@charset \"Utf-8\";", "@charset \"Utf-8\";\n", "");
    expect_printed(
        "@charset \"US-ASCII\";",
        "@charset \"US-ASCII\";\n",
        "<stdin>: WARNING: \"UTF-8\" will be used instead of unsupported charset \"US-ASCII\"\n",
    );
    expect_printed("@charset;", "@charset;\n", "<stdin>: WARNING: Expected whitespace but found \";\"\n");
    expect_printed("@charset ;", "@charset;\n", "<stdin>: WARNING: Expected string token but found \";\"\n");
    expect_printed(
        "@charset\"UTF-8\";",
        "@charset \"UTF-8\";\n",
        "<stdin>: WARNING: Expected whitespace but found \"\\\"UTF-8\\\"\"\n",
    );
    expect_printed(
        "@charset \"UTF-8\"",
        "@charset \"UTF-8\";\n",
        "<stdin>: WARNING: Expected \";\" but found end of file\n",
    );
    expect_printed(
        "@charset url(UTF-8);",
        "@charset url(UTF-8);\n",
        "<stdin>: WARNING: Expected string token but found \"url(UTF-8)\"\n",
    );
    expect_printed(
        "@charset url(\"UTF-8\");",
        "@charset url(UTF-8);\n",
        "<stdin>: WARNING: Expected string token but found \"url(\"\n",
    );
    expect_printed(
        "@charset \"UTF-8\" ",
        "@charset \"UTF-8\";\n",
        "<stdin>: WARNING: Expected \";\" but found whitespace\n",
    );
    expect_printed(
        "@charset \"UTF-8\"{}",
        "@charset \"UTF-8\";\n {\n}\n",
        "<stdin>: WARNING: Expected \";\" but found \"{\"\n",
    );
}

#[test]
fn at_import() {
    expect_printed("@import\"foo.css\";", "@import \"foo.css\";\n", "");
    expect_printed("@import \"foo.css\";", "@import \"foo.css\";\n", "");
    expect_printed("@import \"foo.css\" ;", "@import \"foo.css\";\n", "");
    expect_printed("@import url();", "@import \"\";\n", "");
    expect_printed("@import url(foo.css);", "@import \"foo.css\";\n", "");
    expect_printed("@import url(foo.css) ;", "@import \"foo.css\";\n", "");
    expect_printed("@import url( foo.css );", "@import \"foo.css\";\n", "");
    expect_printed("@import url(\"foo.css\");", "@import \"foo.css\";\n", "");
    expect_printed("@import url(\"foo.css\") ;", "@import \"foo.css\";\n", "");
    expect_printed("@import url( \"foo.css\" );", "@import \"foo.css\";\n", "");
    expect_printed("@import url(\"foo.css\") print;", "@import \"foo.css\" print;\n", "");
    expect_printed(
        "@import url(\"foo.css\") screen and (orientation:landscape);",
        "@import \"foo.css\" screen and (orientation: landscape);\n",
        "",
    );

    expect_printed("@import;", "@import;\n", "<stdin>: WARNING: Expected URL token but found \";\"\n");
    expect_printed("@import ;", "@import;\n", "<stdin>: WARNING: Expected URL token but found \";\"\n");
    expect_printed(
        "@import \"foo.css\"",
        "@import \"foo.css\";\n",
        "<stdin>: WARNING: Expected \";\" but found end of file\n",
    );
    expect_printed(
        "@import url(\"foo.css\" extra-stuff);",
        "@import url(\"foo.css\" extra-stuff);\n",
        "<stdin>: WARNING: Expected URL token but found \"url(\"\n",
    );
    expect_printed(
"@import url(\"foo.css\";",
"@import url(\"foo.css\";);\n",
"<stdin>: WARNING: Expected URL token but found \"url(\"\n<stdin>: WARNING: Expected \")\" to go with \"(\"\n<stdin>: NOTE: The unbalanced \"(\" is here:\n",
);
    expect_printed(
        "@import noturl(\"foo.css\");",
        "@import noturl(\"foo.css\");\n",
        "<stdin>: WARNING: Expected URL token but found \"noturl(\"\n",
    );
    expect_printed(
        "@import url(foo.css",
        "@import \"foo.css\";\n",
        r#"<stdin>: WARNING: Expected ")" to end URL token
<stdin>: NOTE: The unbalanced "(" is here:
<stdin>: WARNING: Expected ";" but found end of file
"#,
    );

    expect_printed("@import \"foo.css\" {}", "@import \"foo.css\" {}\n", "<stdin>: WARNING: Expected \";\"\n");
    expect_printed(
        "@import \"foo\"\na { color: red }\nb { color: blue }",
        "@import \"foo\" a { color: red }\nb {\n  color: blue;\n}\n",
        "<stdin>: WARNING: Expected \";\"\n",
    );

    expect_printed(
        "a { @import \"foo.css\" }",
        "a {\n  @import \"foo.css\";\n}\n",
        "<stdin>: WARNING: \"@import\" is only valid at the top level\n<stdin>: WARNING: Expected \";\"\n",
    );
}

#[test]
fn lower_at_import_media_range() {
    expect_printed("@import \"foo.css\" (1px<=width<=2px);", "@import \"foo.css\" (1px <= width <= 2px);\n", "");
    expect_printed_lower(
        "@import \"foo.css\" (1px<=width<=2px);",
        "@import \"foo.css\" (min-width: 1px) and (max-width: 2px);\n",
        "",
    );
}

#[test]
fn legal_comment() {
    expect_printed("/*!*/@import \"x\";", "/*!*/\n@import \"x\";\n", "");
    expect_printed("/*!*/@charset \"UTF-8\";", "/*!*/\n@charset \"UTF-8\";\n", "");
    expect_printed("/*!*/ @import \"x\";", "/*!*/\n@import \"x\";\n", "");
    expect_printed("/*!*/ @charset \"UTF-8\";", "/*!*/\n@charset \"UTF-8\";\n", "");
    expect_printed("/*!*/ @charset \"UTF-8\"; @import \"x\";", "/*!*/\n@charset \"UTF-8\";\n@import \"x\";\n", "");
    expect_printed(
        "/*!*/ @import \"x\"; @charset \"UTF-8\";",
        "/*!*/\n@import \"x\";\n@charset \"UTF-8\";\n",
        concat!(
            "<stdin>: WARNING: \"@charset\" must be the first rule in the file\n",
            "<stdin>: NOTE: This rule cannot come before a \"@charset\" rule\n",
        ),
    );

    expect_printed("@import \"x\";/*!*/", "@import \"x\";\n/*!*/\n", "");
    expect_printed("@charset \"UTF-8\";/*!*/", "@charset \"UTF-8\";\n/*!*/\n", "");
    expect_printed("@import \"x\"; /*!*/", "@import \"x\";\n/*!*/\n", "");
    expect_printed("@charset \"UTF-8\"; /*!*/", "@charset \"UTF-8\";\n/*!*/\n", "");

    expect_printed(
        "/*! before */ a { --b: var(--c, /*!*/ /*!*/); } /*! after */\n",
        "/*! before */\na {\n  --b: var(--c, );\n}\n/*! after */\n",
        "",
    );
}

#[test]
fn at_keyframes() {
    expect_printed("@keyframes {}", "@keyframes {}\n", "<stdin>: WARNING: Expected identifier but found \"{\"\n");
    expect_printed("@keyframes name{}", "@keyframes name {\n}\n", "");
    expect_printed("@keyframes name {}", "@keyframes name {\n}\n", "");
    expect_printed(
        "@keyframes name{0%,50%{color:red}25%,75%{color:blue}}",
        "@keyframes name {\n  0%, 50% {\n    color: red;\n  }\n  25%, 75% {\n    color: blue;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@keyframes name { 0%, 50% { color: red } 25%, 75% { color: blue } }",
        "@keyframes name {\n  0%, 50% {\n    color: red;\n  }\n  25%, 75% {\n    color: blue;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@keyframes name{from{color:red}to{color:blue}}",
        "@keyframes name {\n  from {\n    color: red;\n  }\n  to {\n    color: blue;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@keyframes name { from { color: red } to { color: blue } }",
        "@keyframes name {\n  from {\n    color: red;\n  }\n  to {\n    color: blue;\n  }\n}\n",
        "",
    );

    // Note: Strings as names is allowed in the CSS specification and works in
    // Firefox and Safari but Chrome has strangely decided to deliberately not
    // support this. We always turn all string names into identifiers to avoid
    // them silently breaking in Chrome.
    expect_printed("@keyframes 'name' {}", "@keyframes name {\n}\n", "");
    expect_printed("@keyframes 'name 2' {}", "@keyframes name\\ 2 {\n}\n", "");
    expect_printed("@keyframes 'none' {}", "@keyframes \"none\" {}\n", "");
    expect_printed("@keyframes 'None' {}", "@keyframes \"None\" {}\n", "");
    expect_printed("@keyframes 'unset' {}", "@keyframes \"unset\" {}\n", "");
    expect_printed("@keyframes 'revert' {}", "@keyframes \"revert\" {}\n", "");
    expect_printed(
        "@keyframes None {}",
        "@keyframes None {}\n",
        concat!(
            "<stdin>: WARNING: Cannot use \"None\" as a name for \"@keyframes\" without quotes\n",
            "NOTE: You can put \"None\" in quotes to prevent it from becoming a CSS keyword.\n",
        ),
    );
    expect_printed(
        "@keyframes REVERT {}",
        "@keyframes REVERT {}\n",
        concat!(
            "<stdin>: WARNING: Cannot use \"REVERT\" as a name for \"@keyframes\" without quotes\n",
            "NOTE: You can put \"REVERT\" in quotes to prevent it from becoming a CSS keyword.\n",
        ),
    );

    expect_printed(
        "@keyframes name { from { color: red } }",
        "@keyframes name {\n  from {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@keyframes name { 100% { color: red } }",
        "@keyframes name {\n  100% {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@keyframes name { from { color: red } }",
        "@keyframes name {\n  0% {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@keyframes name { 100% { color: red } }",
        "@keyframes name {\n  to {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed("@-webkit-keyframes name {}", "@-webkit-keyframes name {\n}\n", "");
    expect_printed("@-moz-keyframes name {}", "@-moz-keyframes name {\n}\n", "");
    expect_printed("@-ms-keyframes name {}", "@-ms-keyframes name {\n}\n", "");
    expect_printed("@-o-keyframes name {}", "@-o-keyframes name {\n}\n", "");

    expect_printed("@keyframes {}", "@keyframes {}\n", "<stdin>: WARNING: Expected identifier but found \"{\"\n");
    expect_printed(
        "@keyframes name { 0% 100% {} }",
        "@keyframes name { 0% 100% {} }\n",
        "<stdin>: WARNING: Expected \",\" but found \"100%\"\n",
    );
    expect_printed(
        "@keyframes name { {} 0% {} }",
        "@keyframes name { {} 0% {} }\n",
        "<stdin>: WARNING: Expected percentage but found \"{\"\n",
    );
    expect_printed(
        "@keyframes name { 100 {} }",
        "@keyframes name { 100 {} }\n",
        "<stdin>: WARNING: Expected percentage but found \"100\"\n",
    );
    expect_printed(
        "@keyframes name { into {} }",
        "@keyframes name {\n  into {\n  }\n}\n",
        "<stdin>: WARNING: Expected percentage but found \"into\"\n",
    );
    expect_printed(
        "@keyframes name { 1,2 {} }",
        "@keyframes name { 1, 2 {} }\n",
        "<stdin>: WARNING: Expected percentage but found \"1\"\n",
    );
    expect_printed(
        "@keyframes name { 1, 2 {} }",
        "@keyframes name { 1, 2 {} }\n",
        "<stdin>: WARNING: Expected percentage but found \"1\"\n",
    );
    expect_printed(
        "@keyframes name { 1 ,2 {} }",
        "@keyframes name { 1, 2 {} }\n",
        "<stdin>: WARNING: Expected percentage but found \"1\"\n",
    );
    expect_printed(
        "@keyframes name { 1%, {} }",
        "@keyframes name { 1%, {} }\n",
        "<stdin>: WARNING: Expected percentage but found \"{\"\n",
    );
    expect_printed(
        "@keyframes name { 1%, x {} }",
        "@keyframes name {\n  1%, x {\n  }\n}\n",
        "<stdin>: WARNING: Expected percentage but found \"x\"\n",
    );
    expect_printed(
        "@keyframes name { 1%, ! {} }",
        "@keyframes name { 1%, ! {} }\n",
        "<stdin>: WARNING: Expected percentage but found \"!\"\n",
    );
    expect_printed(
        "@keyframes name { .x {} }",
        "@keyframes name { .x {} }\n",
        "<stdin>: WARNING: Expected percentage but found \".\"\n",
    );
    expect_printed(
        "@keyframes name { {} }",
        "@keyframes name { {} }\n",
        "<stdin>: WARNING: Expected percentage but found \"{\"\n",
    );
    expect_printed(
        "@keyframes name { 1% }",
        "@keyframes name { 1% }\n",
        "<stdin>: WARNING: Expected \"{\" but found \"}\"\n",
    );
    expect_printed(
        "@keyframes name { 1%",
        "@keyframes name { 1% }\n",
        "<stdin>: WARNING: Expected \"{\" but found end of file\n",
    );
    expect_printed(
        "@keyframes name { 1%,,2% {} }",
        "@keyframes name { 1%,, 2% {} }\n",
        "<stdin>: WARNING: Expected percentage but found \",\"\n",
    );
    expect_printed(
        "@keyframes name {",
        "@keyframes name {}\n",
        "<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
    );

    expect_printed(
        "@keyframes x { 1%, {} } @keyframes z { 1% {} }",
        "@keyframes x { 1%, {} }\n@keyframes z {\n  1% {\n  }\n}\n",
        "<stdin>: WARNING: Expected percentage but found \"{\"\n",
    );
    expect_printed(
        "@keyframes x { .y {} } @keyframes z { 1% {} }",
        "@keyframes x { .y {} }\n@keyframes z {\n  1% {\n  }\n}\n",
        "<stdin>: WARNING: Expected percentage but found \".\"\n",
    );
    expect_printed(
        "@keyframes x { x {} } @keyframes z { 1% {} }",
        "@keyframes x {\n  x {\n  }\n}\n@keyframes z {\n  1% {\n  }\n}\n",
        "<stdin>: WARNING: Expected percentage but found \"x\"\n",
    );
    expect_printed(
        "@keyframes x { {} } @keyframes z { 1% {} }",
        "@keyframes x { {} }\n@keyframes z {\n  1% {\n  }\n}\n",
        "<stdin>: WARNING: Expected percentage but found \"{\"\n",
    );
    expect_printed(
        "@keyframes x { 1% {}",
        "@keyframes x { 1% {} }\n",
        "<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
    );
    expect_printed(
        "@keyframes x { 1% {",
        "@keyframes x { 1% {} }\n",
        "<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
    );
    expect_printed(
        "@keyframes x { 1%",
        "@keyframes x { 1% }\n",
        "<stdin>: WARNING: Expected \"{\" but found end of file\n",
    );
    expect_printed(
        "@keyframes x {",
        "@keyframes x {}\n",
        "<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
    );
}

#[test]
fn animation_name() {
    // Note: Strings as names is allowed in the CSS specification and works in
    // Firefox and Safari but Chrome has strangely decided to deliberately not
    // support this. We always turn all string names into identifiers to avoid
    // them silently breaking in Chrome.
    expect_printed("div { animation-name: 'name' }", "div {\n  animation-name: name;\n}\n", "");
    expect_printed("div { animation-name: 'name 2' }", "div {\n  animation-name: name\\ 2;\n}\n", "");
    expect_printed("div { animation-name: 'none' }", "div {\n  animation-name: \"none\";\n}\n", "");
    expect_printed("div { animation-name: 'None' }", "div {\n  animation-name: \"None\";\n}\n", "");
    expect_printed("div { animation-name: 'unset' }", "div {\n  animation-name: \"unset\";\n}\n", "");
    expect_printed("div { animation-name: 'revert' }", "div {\n  animation-name: \"revert\";\n}\n", "");
    expect_printed("div { animation-name: none }", "div {\n  animation-name: none;\n}\n", "");
    expect_printed("div { animation-name: unset }", "div {\n  animation-name: unset;\n}\n", "");
    expect_printed(
        "div { animation: 2s linear 'name 2', 3s infinite 'name 3' }",
        "div {\n  animation: 2s linear name\\ 2, 3s infinite name\\ 3;\n}\n",
        "",
    );
}

#[test]
fn at_rule_validation() {
    expect_printed(
        "a {} b {} c {} @charset \"UTF-8\";",
        "a {\n}\nb {\n}\nc {\n}\n@charset \"UTF-8\";\n",
        concat!(
            "<stdin>: WARNING: \"@charset\" must be the first rule in the file\n",
            "<stdin>: NOTE: This rule cannot come before a \"@charset\" rule\n",
        ),
    );

    expect_printed(
        "a {} b {} c {} @import \"foo\";",
        "a {\n}\nb {\n}\nc {\n}\n@import \"foo\";\n",
        concat!(
            "<stdin>: WARNING: All \"@import\" rules must come first\n",
            "<stdin>: NOTE: This rule cannot come before an \"@import\" rule\n",
        ),
    );
}

#[test]
fn at_layer() {
    expect_printed("@layer a, b;", "@layer a, b;\n", "");
    expect_printed("@layer a {}", "@layer a {\n}\n", "");
    expect_printed("@layer {}", "@layer {\n}\n", "");
    expect_printed("@layer a, b {}", "@layer a, b {\n}\n", "<stdin>: WARNING: Expected \";\"\n");
    expect_printed("@layer;", "@layer;\n", "<stdin>: WARNING: Unexpected \";\"\n");
    expect_printed("@layer , b {}", "@layer , b {\n}\n", "<stdin>: WARNING: Unexpected \",\"\n");
    expect_printed("@layer a", "@layer a;\n", "<stdin>: WARNING: Expected \";\" but found end of file\n");
    expect_printed("@layer a { @layer b }", "@layer a {\n  @layer b;\n}\n", "<stdin>: WARNING: Expected \";\"\n");
    expect_printed(
        "@layer a b",
        "@layer a b;\n",
        "<stdin>: WARNING: Unexpected \"b\"\n<stdin>: WARNING: Expected \";\" but found end of file\n",
    );
    expect_printed("@layer a b ;", "@layer a b;\n", "<stdin>: WARNING: Unexpected \"b\"\n");
    expect_printed("@layer a b {}", "@layer a b {\n}\n", "<stdin>: WARNING: Unexpected \"b\"\n");

    expect_printed("@layer a, b;", "@layer a, b;\n", "");
    expect_printed("@layer a {}", "@layer a {\n}\n", "");
    expect_printed("@layer {}", "@layer {\n}\n", "");
    expect_printed("@layer foo { div { color: red } }", "@layer foo {\n  div {\n    color: red;\n  }\n}\n", "");

    // Check semicolon error recovery
    expect_printed("@layer", "@layer;\n", "<stdin>: WARNING: Expected \";\" but found end of file\n");
    expect_printed("@layer a", "@layer a;\n", "<stdin>: WARNING: Expected \";\" but found end of file\n");
    expect_printed("@layer a { @layer }", "@layer a {\n  @layer;\n}\n", "<stdin>: WARNING: Expected \";\"\n");
    expect_printed("@layer a { @layer b }", "@layer a {\n  @layer b;\n}\n", "<stdin>: WARNING: Expected \";\"\n");
    expect_printed_mangle("@layer", "@layer;\n", "<stdin>: WARNING: Expected \";\" but found end of file\n");
    expect_printed_mangle("@layer a", "@layer a;\n", "<stdin>: WARNING: Expected \";\" but found end of file\n");
    expect_printed_mangle("@layer a { @layer }", "@layer a {\n  @layer;\n}\n", "<stdin>: WARNING: Expected \";\"\n");
    expect_printed_mangle("@layer a { @layer b }", "@layer a.b;\n", "<stdin>: WARNING: Expected \";\"\n");

    // Check mangling
    expect_printed_mangle("@layer foo { div {} }", "@layer foo;\n", "");
    expect_printed_mangle(
        "@layer foo { div { color: yellow } }",
        "@layer foo {\n  div {\n    color: #ff0;\n  }\n}\n",
        "",
    );
    expect_printed_mangle("@layer a { @layer b {} }", "@layer a.b;\n", "");
    expect_printed_mangle("@layer a { @layer {} }", "@layer a {\n  @layer {\n  }\n}\n", "");
    expect_printed_mangle("@layer { @layer a {} }", "@layer {\n  @layer a;\n}\n", "");
    expect_printed_mangle("@layer a.b { @layer c.d {} }", "@layer a.b.c.d;\n", "");
    expect_printed_mangle(
        "@layer a.b { @layer c.d {} @layer e.f {} }",
        "@layer a.b {\n  @layer c.d;\n  @layer e.f;\n}\n",
        "",
    );
    expect_printed_mangle(
        "@layer a.b { @layer c.d { e { f: g } } }",
        "@layer a.b.c.d {\n  e {\n    f: g;\n  }\n}\n",
        "",
    );

    // Invalid layer names should not be merged, since that causes the rule to
    // become invalid. It would be a change in semantics if we merged an invalid
    // rule with a valid rule since then the other valid rule would be invalid.
    let initial = "<stdin>: WARNING: \"initial\" cannot be used as a layer name\n";
    let inherit = "<stdin>: WARNING: \"inherit\" cannot be used as a layer name\n";
    let unset = "<stdin>: WARNING: \"unset\" cannot be used as a layer name\n";
    expect_printed("@layer foo { @layer initial; }", "@layer foo {\n  @layer initial;\n}\n", initial);
    expect_printed("@layer foo { @layer inherit; }", "@layer foo {\n  @layer inherit;\n}\n", inherit);
    expect_printed("@layer foo { @layer unset; }", "@layer foo {\n  @layer unset;\n}\n", unset);
    expect_printed("@layer initial { @layer foo; }", "@layer initial {\n  @layer foo;\n}\n", initial);
    expect_printed("@layer inherit { @layer foo; }", "@layer inherit {\n  @layer foo;\n}\n", inherit);
    expect_printed("@layer unset { @layer foo; }", "@layer unset {\n  @layer foo;\n}\n", unset);
    expect_printed_mangle(
        "@layer foo { @layer initial { a { b: c } } }",
        "@layer foo {\n  @layer initial {\n    a {\n      b: c;\n    }\n  }\n}\n",
        initial,
    );
    expect_printed_mangle(
        "@layer initial { @layer foo { a { b: c } } }",
        "@layer initial {\n  @layer foo {\n    a {\n      b: c;\n    }\n  }\n}\n",
        initial,
    );

    // Order matters here. Do not drop the first "@layer a;" or the order will be changed.
    expect_printed_mangle("@layer a; @layer b; @layer a;", "@layer a;\n@layer b;\n@layer a;\n", "");

    // Validate ordering with "@layer" and "@import"
    expect_printed("@layer a; @import url(b);", "@layer a;\n@import \"b\";\n", "");
    expect_printed("@layer a; @layer b; @import url(c);", "@layer a;\n@layer b;\n@import \"c\";\n", "");
    expect_printed(
"@layer a {} @import url(b);",
"@layer a {\n}\n@import url(b);\n",
"<stdin>: WARNING: All \"@import\" rules must come first\n<stdin>: NOTE: This rule cannot come before an \"@import\" rule\n",
);
    expect_printed(
"@import url(a); @layer b; @import url(c);",
"@import \"a\";\n@layer b;\n@import url(c);\n",
"<stdin>: WARNING: All \"@import\" rules must come first\n<stdin>: NOTE: This rule cannot come before an \"@import\" rule\n",
);
    expect_printed(
"@layer a; @charset \"UTF-8\";",
"@layer a;\n@charset \"UTF-8\";\n",
"<stdin>: WARNING: \"@charset\" must be the first rule in the file\n<stdin>: NOTE: This rule cannot come before a \"@charset\" rule\n",
);
}

#[test]
fn empty_rule() {
    expect_printed("div {}", "div {\n}\n", "");
    expect_printed("@media screen {}", "@media screen {\n}\n", "");
    expect_printed("@page { @top-left {} }", "@page {\n  @top-left {\n  }\n}\n", "");
    expect_printed("@keyframes test { from {} to {} }", "@keyframes test {\n  from {\n  }\n  to {\n  }\n}\n", "");

    expect_printed_mangle("div {}", "", "");
    expect_printed_mangle("@media screen {}", "", "");
    expect_printed_mangle("@page { @top-left {} }", "", "");
    expect_printed_mangle("@keyframes test { from {} to {} }", "@keyframes test {\n}\n", "");

    expect_printed("$invalid {}", "$invalid {\n}\n", "<stdin>: WARNING: Unexpected \"$\"\n");
    expect_printed("@page { color: red; @top-left {} }", "@page {\n  color: red;\n  @top-left {\n  }\n}\n", "");
    expect_printed(
        "@keyframes test { from {} to { color: red } }",
        "@keyframes test {\n  from {\n  }\n  to {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@keyframes test { from { color: red } to {} }",
        "@keyframes test {\n  from {\n    color: red;\n  }\n  to {\n  }\n}\n",
        "",
    );

    expect_printed_mangle("$invalid {}", "$invalid {\n}\n", "<stdin>: WARNING: Unexpected \"$\"\n");
    expect_printed_mangle("@page { color: red; @top-left {} }", "@page {\n  color: red;\n}\n", "");
    expect_printed_mangle(
        "@keyframes test { from {} to { color: red } }",
        "@keyframes test {\n  to {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@keyframes test { from { color: red } to {} }",
        "@keyframes test {\n  0% {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle_minify("$invalid {}", "$invalid{}", "<stdin>: WARNING: Unexpected \"$\"\n");
    expect_printed_mangle_minify("@page { color: red; @top-left {} }", "@page{color:red}", "");
    expect_printed_mangle_minify("@keyframes test { from {} to { color: red } }", "@keyframes test{to{color:red}}", "");
    expect_printed_mangle_minify("@keyframes test { from { color: red } to {} }", "@keyframes test{0%{color:red}}", "");

    expect_printed("invalid", "invalid {\n}\n", "<stdin>: WARNING: Expected \"{\" but found end of file\n");
    expect_printed("invalid }", "invalid } {\n}\n", "<stdin>: WARNING: Unexpected \"}\"\n");
}

#[test]
fn margin_and_padding_and_inset() {
    for x in ["margin", "padding", "inset"] {
        let [x_top, x_right, x_bottom, x_left] =
            ["top", "right", "bottom", "left"]
                .map(|side| if x == "inset" { side.to_owned() } else { format!("{x}-{side}") });

        expect_printed(&format!("a {{ {x}: 0 1px 0 1px }}"), &format!("a {{\n  {x}: 0 1px 0 1px;\n}}\n"), "");
        expect_printed(&format!("a {{ {x}: 0 1px 0px 1px }}"), &format!("a {{\n  {x}: 0 1px 0px 1px;\n}}\n"), "");

        expect_printed_mangle(&format!("a {{ {x_top}: 0px }}"), &format!("a {{\n  {x_top}: 0;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x_right}: 0px }}"), &format!("a {{\n  {x_right}: 0;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x_bottom}: 0px }}"), &format!("a {{\n  {x_bottom}: 0;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x_left}: 0px }}"), &format!("a {{\n  {x_left}: 0;\n}}\n"), "");

        expect_printed_mangle(&format!("a {{ {x_top}: 1px }}"), &format!("a {{\n  {x_top}: 1px;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x_right}: 1px }}"), &format!("a {{\n  {x_right}: 1px;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x_bottom}: 1px }}"), &format!("a {{\n  {x_bottom}: 1px;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x_left}: 1px }}"), &format!("a {{\n  {x_left}: 1px;\n}}\n"), "");

        expect_printed_mangle(&format!("a {{ {x}: 0 1px 0 0 }}"), &format!("a {{\n  {x}: 0 1px 0 0;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x}: 0 1px 2px 1px }}"), &format!("a {{\n  {x}: 0 1px 2px;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x}: 0 1px 0 1px }}"), &format!("a {{\n  {x}: 0 1px;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x}: 0 0 0 0 }}"), &format!("a {{\n  {x}: 0;\n}}\n"), "");
        expect_printed_mangle(
            &format!("a {{ {x}: 0 0 0 0 !important }}"),
            &format!("a {{\n  {x}: 0 !important;\n}}\n"),
            "",
        );
        expect_printed_mangle(&format!("a {{ {x}: 0 1px 0px 1px }}"), &format!("a {{\n  {x}: 0 1px;\n}}\n"), "");
        expect_printed_mangle(&format!("a {{ {x}: 0 1 0px 1px }}"), &format!("a {{\n  {x}: 0 1 0px 1px;\n}}\n"), "");

        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px 3px 4px; {x_top}: 5px }}"),
            &format!("a {{\n  {x}: 5px 2px 3px 4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px 3px 4px; {x_right}: 5px }}"),
            &format!("a {{\n  {x}: 1px 5px 3px 4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px 3px 4px; {x_bottom}: 5px }}"),
            &format!("a {{\n  {x}: 1px 2px 5px 4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px 3px 4px; {x_left}: 5px }}"),
            &format!("a {{\n  {x}: 1px 2px 3px 5px;\n}}\n"),
            "",
        );

        expect_printed_mangle(
            &format!("a {{ {x_top}: 5px; {x}: 1px 2px 3px 4px }}"),
            &format!("a {{\n  {x}: 1px 2px 3px 4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_right}: 5px; {x}: 1px 2px 3px 4px }}"),
            &format!("a {{\n  {x}: 1px 2px 3px 4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_bottom}: 5px; {x}: 1px 2px 3px 4px }}"),
            &format!("a {{\n  {x}: 1px 2px 3px 4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_left}: 5px; {x}: 1px 2px 3px 4px }}"),
            &format!("a {{\n  {x}: 1px 2px 3px 4px;\n}}\n"),
            "",
        );

        expect_printed_mangle(
            &format!("a {{ {x_top}: 1px; {x_top}: 2px }}"),
            &format!("a {{\n  {x_top}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_right}: 1px; {x_right}: 2px }}"),
            &format!("a {{\n  {x_right}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_bottom}: 1px; {x_bottom}: 2px }}"),
            &format!("a {{\n  {x_bottom}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_left}: 1px; {x_left}: 2px }}"),
            &format!("a {{\n  {x_left}: 2px;\n}}\n"),
            "",
        );

        expect_printed_mangle(
            &format!("a {{ {x}: 1px; {x}: 2px !important }}"),
            &format!("a {{\n  {x}: 1px;\n  {x}: 2px !important;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_top}: 1px; {x_top}: 2px !important }}"),
            &format!("a {{\n  {x_top}: 1px;\n  {x_top}: 2px !important;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_right}: 1px; {x_right}: 2px !important }}"),
            &format!("a {{\n  {x_right}: 1px;\n  {x_right}: 2px !important;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_bottom}: 1px; {x_bottom}: 2px !important }}"),
            &format!("a {{\n  {x_bottom}: 1px;\n  {x_bottom}: 2px !important;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_left}: 1px; {x_left}: 2px !important }}"),
            &format!("a {{\n  {x_left}: 1px;\n  {x_left}: 2px !important;\n}}\n"),
            "",
        );

        expect_printed_mangle(
            &format!("a {{ {x}: 1px !important; {x}: 2px }}"),
            &format!("a {{\n  {x}: 1px !important;\n  {x}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_top}: 1px !important; {x_top}: 2px }}"),
            &format!("a {{\n  {x_top}: 1px !important;\n  {x_top}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_right}: 1px !important; {x_right}: 2px }}"),
            &format!("a {{\n  {x_right}: 1px !important;\n  {x_right}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_bottom}: 1px !important; {x_bottom}: 2px }}"),
            &format!("a {{\n  {x_bottom}: 1px !important;\n  {x_bottom}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_left}: 1px !important; {x_left}: 2px }}"),
            &format!("a {{\n  {x_left}: 1px !important;\n  {x_left}: 2px;\n}}\n"),
            "",
        );

        expect_printed_mangle(
            &format!("a {{ {x_top}: 1px; {x_top}: }}"),
            &format!("a {{\n  {x_top}: 1px;\n  {x_top}:;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_top}: 1px; {x_top}: 2px 3px }}"),
            &format!("a {{\n  {x_top}: 1px;\n  {x_top}: 2px 3px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px 3px 4px; {x_left}: -4px; {x_right}: -2px }}"),
            &format!("a {{\n  {x}: 1px -2px 3px -4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px; {x_top}: 5px }}"),
            &format!("a {{\n  {x}: 5px 2px 1px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 1px; {x_top}: 5px }}"),
            &format!("a {{\n  {x}: 5px 1px 1px;\n}}\n"),
            "",
        );

        // This doesn't collapse because if the "calc" has an error it
        // will be ignored and the original rule will show through
        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px 3px 4px; {x_right}: calc(1px + var(--x)) }}"),
            &format!("a {{\n  {x}: 1px 2px 3px 4px;\n  {x_right}: calc(1px + var(--x));\n}}\n"),
            "",
        );

        expect_printed_mangle(
            &format!("a {{ {x_left}: 1px; {x_right}: 2px; {x_top}: 3px; {x_bottom}: 4px }}"),
            &format!("a {{\n  {x}: 3px 2px 4px 1px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px 3px 4px; {x_right}: 5px !important }}"),
            &format!("a {{\n  {x}: 1px 2px 3px 4px;\n  {x_right}: 5px !important;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 1px 2px 3px 4px !important; {x_right}: 5px }}"),
            &format!("a {{\n  {x}: 1px 2px 3px 4px !important;\n  {x_right}: 5px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
&format!("a {{ {x_left}: 1px !important; {x_right}: 2px; {x_top}: 3px !important; {x_bottom}: 4px }}"),
&format!("a {{\n  {x_left}: 1px !important;\n  {x_right}: 2px;\n  {x_top}: 3px !important;\n  {x_bottom}: 4px;\n}}\n"),
"",
);

        // This should not be changed because "--x" and "--z" could be empty
        expect_printed_mangle(
            &format!("a {{ {x}: var(--x) var(--y) var(--z) var(--y) }}"),
            &format!("a {{\n  {x}: var(--x) var(--y) var(--z) var(--y);\n}}\n"),
            "",
        );

        // Don't merge different units
        expect_printed_mangle(&format!("a {{ {x}: 1px; {x}: 2px; }}"), &format!("a {{\n  {x}: 2px;\n}}\n"), "");
        expect_printed_mangle(
            &format!("a {{ {x}: 1px; {x}: 2vw; }}"),
            &format!("a {{\n  {x}: 1px;\n  {x}: 2vw;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_left}: 1px; {x_left}: 2px; }}"),
            &format!("a {{\n  {x_left}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_left}: 1px; {x_left}: 2vw; }}"),
            &format!("a {{\n  {x_left}: 1px;\n  {x_left}: 2vw;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 0 1px 2cm 3%; {x}: 4px; }}"),
            &format!("a {{\n  {x}: 4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 0 1px 2cm 3%; {x}: 4vw; }}"),
            &format!("a {{\n  {x}: 0 1px 2cm 3%;\n  {x}: 4vw;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 0 1px 2cm 3%; {x_left}: 4px; }}"),
            &format!("a {{\n  {x}: 0 1px 2cm 4px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x}: 0 1px 2cm 3%; {x_left}: 4vw; }}"),
            &format!("a {{\n  {x}: 0 1px 2cm 3%;\n  {x_left}: 4vw;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_left}: 1Q; {x_right}: 2Q; {x_top}: 3Q; {x_bottom}: 4Q; }}"),
            &format!("a {{\n  {x}: 3Q 2Q 4Q 1Q;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {x_left}: 1Q; {x_right}: 2Q; {x_top}: 3Q; {x_bottom}: 0; }}"),
            &format!("a {{\n  {x_left}: 1Q;\n  {x_right}: 2Q;\n  {x_top}: 3Q;\n  {x_bottom}: 0;\n}}\n"),
            "",
        );
    }

    // "auto" is the only keyword allowed in a quad, and only for "margin" and "inset" not for "padding"
    expect_printed_mangle("a { margin: 1px auto 3px 4px; margin-left: auto }", "a {\n  margin: 1px auto 3px;\n}\n", "");
    expect_printed_mangle("a { inset: 1px auto 3px 4px; left: auto }", "a {\n  inset: 1px auto 3px;\n}\n", "");
    expect_printed_mangle(
        "a { padding: 1px auto 3px 4px; padding-left: auto }",
        "a {\n  padding: 1px auto 3px 4px;\n  padding-left: auto;\n}\n",
        "",
    );
    expect_printed_mangle("a { margin: auto; margin-left: 1px }", "a {\n  margin: auto auto auto 1px;\n}\n", "");
    expect_printed_mangle("a { inset: auto; left: 1px }", "a {\n  inset: auto auto auto 1px;\n}\n", "");
    expect_printed_mangle(
        "a { padding: auto; padding-left: 1px }",
        "a {\n  padding: auto;\n  padding-left: 1px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { margin: inherit; margin-left: 1px }",
        "a {\n  margin: inherit;\n  margin-left: 1px;\n}\n",
        "",
    );
    expect_printed_mangle("a { inset: inherit; left: 1px }", "a {\n  inset: inherit;\n  left: 1px;\n}\n", "");
    expect_printed_mangle(
        "a { padding: inherit; padding-left: 1px }",
        "a {\n  padding: inherit;\n  padding-left: 1px;\n}\n",
        "",
    );

    expect_printed_lower_mangle(
        "a { top: 0; right: 0; bottom: 0; left: 0; }",
        "a {\n  top: 0;\n  right: 0;\n  bottom: 0;\n  left: 0;\n}\n",
        "",
    );

    // "inset" should be expanded when not supported
    expect_printed_lower("a { inset: 0; }", "a {\n  top: 0;\n  right: 0;\n  bottom: 0;\n  left: 0;\n}\n", "");
    expect_printed_lower("a { inset: 0px; }", "a {\n  top: 0px;\n  right: 0px;\n  bottom: 0px;\n  left: 0px;\n}\n", "");
    expect_printed_lower(
        "a { inset: 1px 2px; }",
        "a {\n  top: 1px;\n  right: 2px;\n  bottom: 1px;\n  left: 2px;\n}\n",
        "",
    );
    expect_printed_lower(
        "a { inset: 1px 2px 3px; }",
        "a {\n  top: 1px;\n  right: 2px;\n  bottom: 3px;\n  left: 2px;\n}\n",
        "",
    );
    expect_printed_lower(
        "a { inset: 1px 2px 3px 4px; }",
        "a {\n  top: 1px;\n  right: 2px;\n  bottom: 3px;\n  left: 4px;\n}\n",
        "",
    );

    // When "inset" isn't supported, other mangling should still work
    expect_printed_lower_mangle("a { top: 0px; }", "a {\n  top: 0;\n}\n", "");
    expect_printed_lower_mangle("a { right: 0px; }", "a {\n  right: 0;\n}\n", "");
    expect_printed_lower_mangle("a { bottom: 0px; }", "a {\n  bottom: 0;\n}\n", "");
    expect_printed_lower_mangle("a { left: 0px; }", "a {\n  left: 0;\n}\n", "");
    expect_printed_lower_mangle("a { inset: 0px; }", "a {\n  top: 0;\n  right: 0;\n  bottom: 0;\n  left: 0;\n}\n", "");

    // When "inset" isn't supported, whitespace minifying should still work
    expect_printed_lower_minify("a { top: 0px; }", "a{top:0px}", "");
    expect_printed_lower_minify("a { right: 0px; }", "a{right:0px}", "");
    expect_printed_lower_minify("a { bottom: 0px; }", "a{bottom:0px}", "");
    expect_printed_lower_minify("a { left: 0px; }", "a{left:0px}", "");
    expect_printed_lower_minify("a { inset: 0px; }", "a{top:0px;right:0px;bottom:0px;left:0px}", "");
    expect_printed_lower_minify("a { inset: 1px 2px; }", "a{top:1px;right:2px;bottom:1px;left:2px}", "");
    expect_printed_lower_minify("a { inset: 1px 2px 3px; }", "a{top:1px;right:2px;bottom:3px;left:2px}", "");
    expect_printed_lower_minify("a { inset: 1px 2px 3px 4px; }", "a{top:1px;right:2px;bottom:3px;left:4px}", "");
}

#[test]
fn border_radius() {
    expect_printed("a { border-top-left-radius: 0 0 }", "a {\n  border-top-left-radius: 0 0;\n}\n", "");
    expect_printed_mangle("a { border-top-left-radius: 0 0 }", "a {\n  border-top-left-radius: 0;\n}\n", "");
    expect_printed_mangle("a { border-top-left-radius: 0 0px }", "a {\n  border-top-left-radius: 0;\n}\n", "");
    expect_printed_mangle("a { border-top-left-radius: 0 1px }", "a {\n  border-top-left-radius: 0 1px;\n}\n", "");

    expect_printed_mangle("a { border-top-left-radius: 0; border-radius: 1px }", "a {\n  border-radius: 1px;\n}\n", "");

    expect_printed_mangle("a { border-radius: 1px 2px 3px 4px }", "a {\n  border-radius: 1px 2px 3px 4px;\n}\n", "");
    expect_printed_mangle("a { border-radius: 1px 2px 1px 3px }", "a {\n  border-radius: 1px 2px 1px 3px;\n}\n", "");
    expect_printed_mangle("a { border-radius: 1px 2px 3px 2px }", "a {\n  border-radius: 1px 2px 3px;\n}\n", "");
    expect_printed_mangle("a { border-radius: 1px 2px 1px 2px }", "a {\n  border-radius: 1px 2px;\n}\n", "");
    expect_printed_mangle("a { border-radius: 1px 1px 1px 1px }", "a {\n  border-radius: 1px;\n}\n", "");

    expect_printed_mangle(
        "a { border-radius: 0/1px 2px 3px 4px }",
        "a {\n  border-radius: 0 / 1px 2px 3px 4px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 0/1px 2px 1px 3px }",
        "a {\n  border-radius: 0 / 1px 2px 1px 3px;\n}\n",
        "",
    );
    expect_printed_mangle("a { border-radius: 0/1px 2px 3px 2px }", "a {\n  border-radius: 0 / 1px 2px 3px;\n}\n", "");
    expect_printed_mangle("a { border-radius: 0/1px 2px 1px 2px }", "a {\n  border-radius: 0 / 1px 2px;\n}\n", "");
    expect_printed_mangle("a { border-radius: 0/1px 1px 1px 1px }", "a {\n  border-radius: 0 / 1px;\n}\n", "");

    expect_printed_mangle(
        "a { border-radius: 1px 2px; border-top-left-radius: 3px; }",
        "a {\n  border-radius: 3px 2px 1px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 1px; border-top-left-radius: 3px; }",
        "a {\n  border-radius: 3px 1px 1px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 0/1px; border-top-left-radius: 3px; }",
        "a {\n  border-radius: 3px 0 0 / 3px 1px 1px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 0/1px 2px; border-top-left-radius: 3px; }",
        "a {\n  border-radius: 3px 0 0 / 3px 2px 1px;\n}\n",
        "",
    );

    for x in ["", "-top-left", "-top-right", "-bottom-left", "-bottom-right"] {
        let y = &format!("border{x}-radius");
        expect_printed_mangle(&format!("a {{ {y}: 1px; {y}: 2px }}"), &format!("a {{\n  {y}: 2px;\n}}\n"), "");
        expect_printed_mangle(
            &format!("a {{ {y}: 1px !important; {y}: 2px }}"),
            &format!("a {{\n  {y}: 1px !important;\n  {y}: 2px;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {y}: 1px; {y}: 2px !important }}"),
            &format!("a {{\n  {y}: 1px;\n  {y}: 2px !important;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ {y}: 1px !important; {y}: 2px !important }}"),
            &format!("a {{\n  {y}: 2px !important;\n}}\n"),
            "",
        );

        expect_printed_mangle(
            &format!("a {{ border-radius: 1px; {y}: 2px !important; }}"),
            &format!("a {{\n  border-radius: 1px;\n  {y}: 2px !important;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!("a {{ border-radius: 1px !important; {y}: 2px; }}"),
            &format!("a {{\n  border-radius: 1px !important;\n  {y}: 2px;\n}}\n"),
            "",
        );
    }

    expect_printed_mangle(
        "a { border-top-left-radius: ; border-radius: 1px }",
        "a {\n  border-top-left-radius:;\n  border-radius: 1px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-top-left-radius: 1px; border-radius: / }",
        "a {\n  border-top-left-radius: 1px;\n  border-radius: /;\n}\n",
        "",
    );

    expect_printed_mangle_minify(
        "a { border-radius: 1px 2px 3px 4px; border-top-right-radius: 5px; }",
        "a{border-radius:1px 5px 3px 4px}",
        "",
    );
    expect_printed_mangle_minify(
        "a { border-radius: 1px 2px 3px 4px; border-top-right-radius: 5px 6px; }",
        "a{border-radius:1px 5px 3px 4px/1px 6px 3px 4px}",
        "",
    );

    // These should not be changed because "--x" and "--z" could be empty
    expect_printed_mangle(
        "a { border-radius: var(--x) var(--y) var(--z) var(--y) }",
        "a {\n  border-radius: var(--x) var(--y) var(--z) var(--y);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 0 / var(--x) var(--y) var(--z) var(--y) }",
        "a {\n  border-radius: 0 / var(--x) var(--y) var(--z) var(--y);\n}\n",
        "",
    );

    // "inherit" should not be merged
    expect_printed_mangle(
        "a { border-radius: 1px; border-top-left-radius: 0 }",
        "a {\n  border-radius: 0 1px 1px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: inherit; border-top-left-radius: 0 }",
        "a {\n  border-radius: inherit;\n  border-top-left-radius: 0;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 0; border-top-left-radius: inherit }",
        "a {\n  border-radius: 0;\n  border-top-left-radius: inherit;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-top-left-radius: 0; border-radius: inherit }",
        "a {\n  border-top-left-radius: 0;\n  border-radius: inherit;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-top-left-radius: inherit; border-radius: 0 }",
        "a {\n  border-top-left-radius: inherit;\n  border-radius: 0;\n}\n",
        "",
    );

    // Don't merge different units
    expect_printed_mangle("a { border-radius: 1px; border-radius: 2px; }", "a {\n  border-radius: 2px;\n}\n", "");
    expect_printed_mangle(
        "a { border-radius: 1px; border-top-left-radius: 2px; }",
        "a {\n  border-radius: 2px 1px 1px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-top-left-radius: 1px; border-radius: 2px; }",
        "a {\n  border-radius: 2px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-top-left-radius: 1px; border-top-left-radius: 2px; }",
        "a {\n  border-top-left-radius: 2px;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 1rem; border-radius: 1vw; }",
        "a {\n  border-radius: 1rem;\n  border-radius: 1vw;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 1rem; border-top-left-radius: 1vw; }",
        "a {\n  border-radius: 1rem;\n  border-top-left-radius: 1vw;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-top-left-radius: 1rem; border-radius: 1vw; }",
        "a {\n  border-top-left-radius: 1rem;\n  border-radius: 1vw;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-top-left-radius: 1rem; border-top-left-radius: 1vw; }",
        "a {\n  border-top-left-radius: 1rem;\n  border-top-left-radius: 1vw;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 0; border-top-left-radius: 2px; }",
        "a {\n  border-radius: 2px 0 0;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { border-radius: 0; border-top-left-radius: 2rem; }",
        "a {\n  border-radius: 0;\n  border-top-left-radius: 2rem;\n}\n",
        "",
    );
}

#[test]
fn box_shadow() {
    expect_printed(
        "a { box-shadow: inset 0px 0px 0px 0px black }",
        "a {\n  box-shadow: inset 0px 0px 0px 0px black;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: 0px 0px 0px 0px inset black }",
        "a {\n  box-shadow: 0 0 inset #000;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: 0px 0px 0px 0px black inset }",
        "a {\n  box-shadow: 0 0 #000 inset;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: black 0px 0px 0px 0px inset }",
        "a {\n  box-shadow: #000 0 0 inset;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: inset 0px 0px 0px 0px black }",
        "a {\n  box-shadow: inset 0 0 #000;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: inset black 0px 0px 0px 0px }",
        "a {\n  box-shadow: inset #000 0 0;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: black inset 0px 0px 0px 0px }",
        "a {\n  box-shadow: #000 inset 0 0;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: yellow 1px 0px 0px 1px inset }",
        "a {\n  box-shadow: #ff0 1px 0 0 1px inset;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: yellow 1px 0px 1px 0px inset }",
        "a {\n  box-shadow: #ff0 1px 0 1px inset;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: rebeccapurple, yellow, black }",
        "a {\n  box-shadow:\n    #639,\n    #ff0,\n    #000;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: 0px 0px 0px var(--foo) black }",
        "a {\n  box-shadow: 0 0 0 var(--foo) #000;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: 0px 0px 0px 0px var(--foo) black }",
        "a {\n  box-shadow: 0 0 0 0 var(--foo) #000;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: calc(1px + var(--foo)) 0px 0px 0px black }",
        "a {\n  box-shadow: calc(1px + var(--foo)) 0 0 0 #000;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { box-shadow: inset 0px 0px 0px 0px 0px magenta; }",
        "a {\n  box-shadow: inset 0 0 0 0 0 #f0f;\n}\n",
        "",
    );
    expect_printed_mangle_minify(
        "a { box-shadow: rebeccapurple , yellow , black }",
        "a{box-shadow:#639,#ff0,#000}",
        "",
    );
    expect_printed_mangle_minify("a { box-shadow: rgb(255, 0, 17) 0 0 1 inset }", "a{box-shadow:#f01 0 0 1 inset}", "");
}

#[test]
fn mangle_time() {
    expect_printed_mangle("a { animation: b 1s }", "a {\n  animation: b 1s;\n}\n", "");
    expect_printed_mangle("a { animation: b 1.s }", "a {\n  animation: b 1s;\n}\n", "");
    expect_printed_mangle("a { animation: b 1.0s }", "a {\n  animation: b 1s;\n}\n", "");
    expect_printed_mangle("a { animation: b 1.02s }", "a {\n  animation: b 1.02s;\n}\n", "");
    expect_printed_mangle("a { animation: b .1s }", "a {\n  animation: b .1s;\n}\n", "");
    expect_printed_mangle("a { animation: b .01s }", "a {\n  animation: b .01s;\n}\n", "");
    expect_printed_mangle("a { animation: b .001s }", "a {\n  animation: b 1ms;\n}\n", "");
    expect_printed_mangle("a { animation: b .0012s }", "a {\n  animation: b 1.2ms;\n}\n", "");
    expect_printed_mangle("a { animation: b -.001s }", "a {\n  animation: b -1ms;\n}\n", "");
    expect_printed_mangle("a { animation: b -.0012s }", "a {\n  animation: b -1.2ms;\n}\n", "");
    expect_printed_mangle("a { animation: b .0001s }", "a {\n  animation: b .1ms;\n}\n", "");
    expect_printed_mangle("a { animation: b .00012s }", "a {\n  animation: b .12ms;\n}\n", "");
    expect_printed_mangle("a { animation: b .000123s }", "a {\n  animation: b .123ms;\n}\n", "");
    expect_printed_mangle("a { animation: b .01S }", "a {\n  animation: b .01S;\n}\n", "");
    expect_printed_mangle("a { animation: b .001S }", "a {\n  animation: b 1ms;\n}\n", "");

    expect_printed_mangle("a { animation: b 1ms }", "a {\n  animation: b 1ms;\n}\n", "");
    expect_printed_mangle("a { animation: b 10ms }", "a {\n  animation: b 10ms;\n}\n", "");
    expect_printed_mangle("a { animation: b 100ms }", "a {\n  animation: b .1s;\n}\n", "");
    expect_printed_mangle("a { animation: b 120ms }", "a {\n  animation: b .12s;\n}\n", "");
    expect_printed_mangle("a { animation: b 123ms }", "a {\n  animation: b 123ms;\n}\n", "");
    expect_printed_mangle("a { animation: b 1000ms }", "a {\n  animation: b 1s;\n}\n", "");
    expect_printed_mangle("a { animation: b 1200ms }", "a {\n  animation: b 1.2s;\n}\n", "");
    expect_printed_mangle("a { animation: b 1230ms }", "a {\n  animation: b 1.23s;\n}\n", "");
    expect_printed_mangle("a { animation: b 1234ms }", "a {\n  animation: b 1234ms;\n}\n", "");
    expect_printed_mangle("a { animation: b -100ms }", "a {\n  animation: b -.1s;\n}\n", "");
    expect_printed_mangle("a { animation: b -120ms }", "a {\n  animation: b -.12s;\n}\n", "");
    expect_printed_mangle("a { animation: b 120mS }", "a {\n  animation: b .12s;\n}\n", "");
    expect_printed_mangle("a { animation: b 120Ms }", "a {\n  animation: b .12s;\n}\n", "");
    expect_printed_mangle("a { animation: b 123mS }", "a {\n  animation: b 123mS;\n}\n", "");
    expect_printed_mangle("a { animation: b 123Ms }", "a {\n  animation: b 123Ms;\n}\n", "");

    // Mangling times with exponents is not currently supported
    expect_printed_mangle("a { animation: b 1e3ms }", "a {\n  animation: b 1e3ms;\n}\n", "");
    expect_printed_mangle("a { animation: b 1E3ms }", "a {\n  animation: b 1E3ms;\n}\n", "");
}

#[test]
fn calc() {
    expect_printed(
        "a { b: calc(+(2)) }",
        "a {\n  b: calc(+(2));\n}\n",
        "<stdin>: WARNING: \"+\" can only be used as an infix operator, not a prefix operator\n",
    );
    expect_printed(
        "a { b: calc(-(2)) }",
        "a {\n  b: calc(-(2));\n}\n",
        "<stdin>: WARNING: \"-\" can only be used as an infix operator, not a prefix operator\n",
    );
    expect_printed("a { b: calc(*(2)) }", "a {\n  b: calc(*(2));\n}\n", "");
    expect_printed("a { b: calc(/(2)) }", "a {\n  b: calc(/(2));\n}\n", "");

    expect_printed("a { b: calc(1 + 2) }", "a {\n  b: calc(1 + 2);\n}\n", "");
    expect_printed("a { b: calc(1 - 2) }", "a {\n  b: calc(1 - 2);\n}\n", "");
    expect_printed("a { b: calc(1 * 2) }", "a {\n  b: calc(1 * 2);\n}\n", "");
    expect_printed("a { b: calc(1 / 2) }", "a {\n  b: calc(1 / 2);\n}\n", "");

    expect_printed(
        "a { b: calc(1+ 2) }",
        "a {\n  b: calc(1+ 2);\n}\n",
        "<stdin>: WARNING: The \"+\" operator only works if there is whitespace on both sides\n",
    );
    expect_printed(
        "a { b: calc(1- 2) }",
        "a {\n  b: calc(1- 2);\n}\n",
        "<stdin>: WARNING: The \"-\" operator only works if there is whitespace on both sides\n",
    );
    expect_printed("a { b: calc(1* 2) }", "a {\n  b: calc(1* 2);\n}\n", "");
    expect_printed("a { b: calc(1/ 2) }", "a {\n  b: calc(1/ 2);\n}\n", "");

    expect_printed(
        "a { b: calc(1 +2) }",
        "a {\n  b: calc(1 +2);\n}\n",
        "<stdin>: WARNING: The \"+\" operator only works if there is whitespace on both sides\n",
    );
    expect_printed(
        "a { b: calc(1 -2) }",
        "a {\n  b: calc(1 -2);\n}\n",
        "<stdin>: WARNING: The \"-\" operator only works if there is whitespace on both sides\n",
    );
    expect_printed("a { b: calc(1 *2) }", "a {\n  b: calc(1 *2);\n}\n", "");
    expect_printed("a { b: calc(1 /2) }", "a {\n  b: calc(1 /2);\n}\n", "");

    expect_printed(
        "a { b: calc(1 +(2)) }",
        "a {\n  b: calc(1 +(2));\n}\n",
        "<stdin>: WARNING: The \"+\" operator only works if there is whitespace on both sides\n",
    );
    expect_printed(
        "a { b: calc(1 -(2)) }",
        "a {\n  b: calc(1 -(2));\n}\n",
        "<stdin>: WARNING: The \"-\" operator only works if there is whitespace on both sides\n",
    );
    expect_printed("a { b: calc(1 *(2)) }", "a {\n  b: calc(1 *(2));\n}\n", "");
    expect_printed("a { b: calc(1 /(2)) }", "a {\n  b: calc(1 /(2));\n}\n", "");
}

#[test]
fn minify_calc() {
    expect_printed_mangle_minify("a { b: calc(x + y) }", "a{b:calc(x + y)}", "");
    expect_printed_mangle_minify("a { b: calc(x - y) }", "a{b:calc(x - y)}", "");
    expect_printed_mangle_minify("a { b: calc(x * y) }", "a{b:calc(x*y)}", "");
    expect_printed_mangle_minify("a { b: calc(x / y) }", "a{b:calc(x/y)}", "");
}

#[test]
fn mangle_calc() {
    expect_printed_mangle("a { b: calc(1) }", "a {\n  b: 1;\n}\n", "");
    expect_printed_mangle("a { b: calc((1)) }", "a {\n  b: 1;\n}\n", "");
    expect_printed_mangle("a { b: calc(calc(1)) }", "a {\n  b: 1;\n}\n", "");
    expect_printed_mangle("a { b: calc(x + y * z) }", "a {\n  b: calc(x + y * z);\n}\n", "");
    expect_printed_mangle("a { b: calc(x * y + z) }", "a {\n  b: calc(x * y + z);\n}\n", "");

    // Test sum
    expect_printed_mangle("a { b: calc(2 + 3) }", "a {\n  b: 5;\n}\n", "");
    expect_printed_mangle("a { b: calc(6 - 2) }", "a {\n  b: 4;\n}\n", "");

    // Test product
    expect_printed_mangle("a { b: calc(2 * 3) }", "a {\n  b: 6;\n}\n", "");
    expect_printed_mangle("a { b: calc(6 / 2) }", "a {\n  b: 3;\n}\n", "");
    expect_printed_mangle("a { b: calc(2px * 3 + 4px * 5) }", "a {\n  b: 26px;\n}\n", "");
    expect_printed_mangle("a { b: calc(2 * 3px + 4 * 5px) }", "a {\n  b: 26px;\n}\n", "");
    expect_printed_mangle("a { b: calc(2px * 3 - 4px * 5) }", "a {\n  b: -14px;\n}\n", "");
    expect_printed_mangle("a { b: calc(2 * 3px - 4 * 5px) }", "a {\n  b: -14px;\n}\n", "");

    // Test negation
    expect_printed_mangle("a { b: calc(x + 1) }", "a {\n  b: calc(x + 1);\n}\n", "");
    expect_printed_mangle("a { b: calc(x - 1) }", "a {\n  b: calc(x - 1);\n}\n", "");
    expect_printed_mangle("a { b: calc(x + -1) }", "a {\n  b: calc(x - 1);\n}\n", "");
    expect_printed_mangle("a { b: calc(x - -1) }", "a {\n  b: calc(x + 1);\n}\n", "");
    expect_printed_mangle("a { b: calc(1 + x) }", "a {\n  b: calc(1 + x);\n}\n", "");
    expect_printed_mangle("a { b: calc(1 - x) }", "a {\n  b: calc(1 - x);\n}\n", "");
    expect_printed_mangle("a { b: calc(-1 + x) }", "a {\n  b: calc(-1 + x);\n}\n", "");
    expect_printed_mangle("a { b: calc(-1 - x) }", "a {\n  b: calc(-1 - x);\n}\n", "");

    // Test inversion
    expect_printed_mangle("a { b: calc(x * 4) }", "a {\n  b: calc(x * 4);\n}\n", "");
    expect_printed_mangle("a { b: calc(x / 4) }", "a {\n  b: calc(x / 4);\n}\n", "");
    expect_printed_mangle("a { b: calc(x * 0.25) }", "a {\n  b: calc(x / 4);\n}\n", "");
    expect_printed_mangle("a { b: calc(x / 0.25) }", "a {\n  b: calc(x * 4);\n}\n", "");

    // Test operator precedence
    expect_printed_mangle("a { b: calc((a + b) + c) }", "a {\n  b: calc(a + b + c);\n}\n", "");
    expect_printed_mangle("a { b: calc(a + (b + c)) }", "a {\n  b: calc(a + b + c);\n}\n", "");
    expect_printed_mangle("a { b: calc((a - b) - c) }", "a {\n  b: calc(a - b - c);\n}\n", "");
    expect_printed_mangle("a { b: calc(a - (b - c)) }", "a {\n  b: calc(a - (b - c));\n}\n", "");
    expect_printed_mangle("a { b: calc((a * b) * c) }", "a {\n  b: calc(a * b * c);\n}\n", "");
    expect_printed_mangle("a { b: calc(a * (b * c)) }", "a {\n  b: calc(a * b * c);\n}\n", "");
    expect_printed_mangle("a { b: calc((a / b) / c) }", "a {\n  b: calc(a / b / c);\n}\n", "");
    expect_printed_mangle("a { b: calc(a / (b / c)) }", "a {\n  b: calc(a / (b / c));\n}\n", "");
    expect_printed_mangle("a { b: calc(a + b * c / d - e) }", "a {\n  b: calc(a + b * c / d - e);\n}\n", "");
    expect_printed_mangle("a { b: calc((a + ((b * c) / d)) - e) }", "a {\n  b: calc(a + b * c / d - e);\n}\n", "");
    expect_printed_mangle("a { b: calc((a + b) * c / (d - e)) }", "a {\n  b: calc((a + b) * c / (d - e));\n}\n", "");

    // Using "var()" should bail because it can expand to any number of tokens
    expect_printed_mangle("a { b: calc(1px - x + 2px) }", "a {\n  b: calc(3px - x);\n}\n", "");
    expect_printed_mangle("a { b: calc(1px - var(x) + 2px) }", "a {\n  b: calc(1px - var(x) + 2px);\n}\n", "");

    // Test values that can't be accurately represented as decimals
    expect_printed_mangle("a { b: calc(100% / 1) }", "a {\n  b: 100%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 2) }", "a {\n  b: 50%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 3) }", "a {\n  b: calc(100% / 3);\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 4) }", "a {\n  b: 25%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 5) }", "a {\n  b: 20%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 6) }", "a {\n  b: calc(100% / 6);\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 7) }", "a {\n  b: calc(100% / 7);\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 8) }", "a {\n  b: 12.5%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 9) }", "a {\n  b: calc(100% / 9);\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 10) }", "a {\n  b: 10%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 100) }", "a {\n  b: 1%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 1000) }", "a {\n  b: .1%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 10000) }", "a {\n  b: .01%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 100000) }", "a {\n  b: .001%;\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / 1000000) }", "a {\n  b: calc(100% / 1000000);\n}\n", ""); // This actually ends up as "100% * (1 / 1000000)" which is less precise
    expect_printed_mangle("a { b: calc(100% / -1000000) }", "a {\n  b: calc(100% / -1000000);\n}\n", "");
    expect_printed_mangle("a { b: calc(100% / -100000) }", "a {\n  b: -.001%;\n}\n", "");
    expect_printed_mangle("a { b: calc(3 * (2px + 1em / 7)) }", "a {\n  b: calc(3 * (2px + 1em / 7));\n}\n", "");
    expect_printed_mangle("a { b: calc(3 * (2px + 1em / 8)) }", "a {\n  b: calc(3 * (2px + .125em));\n}\n", "");

    // Non-finite numbers
    expect_printed_mangle("a { b: calc(0px / 0) }", "a {\n  b: calc(0px / 0);\n}\n", "");
    expect_printed_mangle("a { b: calc(1px / 0) }", "a {\n  b: calc(1px / 0);\n}\n", "");
    expect_printed_mangle("a { b: calc(-1px / 0) }", "a {\n  b: calc(-1px / 0);\n}\n", "");
    expect_printed_mangle("a { b: calc(nan) }", "a {\n  b: calc(nan);\n}\n", "");
    expect_printed_mangle("a { b: calc(infinity) }", "a {\n  b: calc(infinity);\n}\n", "");
    expect_printed_mangle("a { b: calc(-infinity) }", "a {\n  b: calc(-infinity);\n}\n", "");
    expect_printed_mangle("a { b: calc(1px / nan) }", "a {\n  b: calc(1px / nan);\n}\n", "");
    expect_printed_mangle("a { b: calc(1px / infinity) }", "a {\n  b: 0px;\n}\n", "");
    expect_printed_mangle("a { b: calc(1px / -infinity) }", "a {\n  b: -0px;\n}\n", "");
}

#[test]
fn transform() {
    expect_printed_mangle("a { transform: matrix(1, 0, 0, 1, 0, 0) }", "a {\n  transform: scale(1);\n}\n", "");
    expect_printed_mangle("a { transform: matrix(2, 0, 0, 1, 0, 0) }", "a {\n  transform: scaleX(2);\n}\n", "");
    expect_printed_mangle("a { transform: matrix(1, 0, 0, 2, 0, 0) }", "a {\n  transform: scaleY(2);\n}\n", "");
    expect_printed_mangle("a { transform: matrix(2, 0, 0, 3, 0, 0) }", "a {\n  transform: scale(2, 3);\n}\n", "");
    expect_printed_mangle("a { transform: matrix(2, 0, 0, 2, 0, 0) }", "a {\n  transform: scale(2);\n}\n", "");
    expect_printed_mangle(
        "a { transform: matrix(1, 0, 0, 1, 1, 2) }",
        "a {\n  transform:\n    matrix(\n      1, 0,\n      0, 1,\n      1, 2);\n}\n",
        "",
    );

    expect_printed_mangle("a { transform: translate(0, 0) }", "a {\n  transform: translate(0);\n}\n", "");
    expect_printed_mangle("a { transform: translate(0px, 0px) }", "a {\n  transform: translate(0);\n}\n", "");
    expect_printed_mangle("a { transform: translate(0%, 0%) }", "a {\n  transform: translate(0);\n}\n", "");
    expect_printed_mangle("a { transform: translate(1px, 0) }", "a {\n  transform: translate(1px);\n}\n", "");
    expect_printed_mangle("a { transform: translate(1px, 0px) }", "a {\n  transform: translate(1px);\n}\n", "");
    expect_printed_mangle("a { transform: translate(1px, 0%) }", "a {\n  transform: translate(1px);\n}\n", "");
    expect_printed_mangle("a { transform: translate(0, 1px) }", "a {\n  transform: translateY(1px);\n}\n", "");
    expect_printed_mangle("a { transform: translate(0px, 1px) }", "a {\n  transform: translateY(1px);\n}\n", "");
    expect_printed_mangle("a { transform: translate(0%, 1px) }", "a {\n  transform: translateY(1px);\n}\n", "");
    expect_printed_mangle("a { transform: translate(1px, 2px) }", "a {\n  transform: translate(1px, 2px);\n}\n", "");
    expect_printed_mangle("a { transform: translate(40%, 60%) }", "a {\n  transform: translate(40%, 60%);\n}\n", "");

    expect_printed_mangle("a { transform: translateX(0) }", "a {\n  transform: translate(0);\n}\n", "");
    expect_printed_mangle("a { transform: translateX(0px) }", "a {\n  transform: translate(0);\n}\n", "");
    expect_printed_mangle("a { transform: translateX(0%) }", "a {\n  transform: translate(0);\n}\n", "");
    expect_printed_mangle("a { transform: translateX(1px) }", "a {\n  transform: translate(1px);\n}\n", "");
    expect_printed_mangle("a { transform: translateX(50%) }", "a {\n  transform: translate(50%);\n}\n", "");

    expect_printed_mangle("a { transform: translateY(0) }", "a {\n  transform: translateY(0);\n}\n", "");
    expect_printed_mangle("a { transform: translateY(0px) }", "a {\n  transform: translateY(0);\n}\n", "");
    expect_printed_mangle("a { transform: translateY(0%) }", "a {\n  transform: translateY(0);\n}\n", "");
    expect_printed_mangle("a { transform: translateY(1px) }", "a {\n  transform: translateY(1px);\n}\n", "");
    expect_printed_mangle("a { transform: translateY(50%) }", "a {\n  transform: translateY(50%);\n}\n", "");

    expect_printed_mangle("a { transform: scale(1) }", "a {\n  transform: scale(1);\n}\n", "");
    expect_printed_mangle("a { transform: scale(100%) }", "a {\n  transform: scale(1);\n}\n", "");
    expect_printed_mangle("a { transform: scale(10%) }", "a {\n  transform: scale(.1);\n}\n", "");
    expect_printed_mangle("a { transform: scale(99%) }", "a {\n  transform: scale(99%);\n}\n", "");
    expect_printed_mangle("a { transform: scale(1, 1) }", "a {\n  transform: scale(1);\n}\n", "");
    expect_printed_mangle("a { transform: scale(100%, 1) }", "a {\n  transform: scale(1);\n}\n", "");
    expect_printed_mangle("a { transform: scale(10%, 0.1) }", "a {\n  transform: scale(.1);\n}\n", "");
    expect_printed_mangle("a { transform: scale(99%, 0.99) }", "a {\n  transform: scale(99%, .99);\n}\n", "");
    expect_printed_mangle("a { transform: scale(60%, 40%) }", "a {\n  transform: scale(.6, .4);\n}\n", "");
    expect_printed_mangle("a { transform: scale(3, 1) }", "a {\n  transform: scaleX(3);\n}\n", "");
    expect_printed_mangle("a { transform: scale(300%, 1) }", "a {\n  transform: scaleX(3);\n}\n", "");
    expect_printed_mangle("a { transform: scale(1, 3) }", "a {\n  transform: scaleY(3);\n}\n", "");
    expect_printed_mangle("a { transform: scale(1, 300%) }", "a {\n  transform: scaleY(3);\n}\n", "");

    expect_printed_mangle("a { transform: scaleX(1) }", "a {\n  transform: scaleX(1);\n}\n", "");
    expect_printed_mangle("a { transform: scaleX(2) }", "a {\n  transform: scaleX(2);\n}\n", "");
    expect_printed_mangle("a { transform: scaleX(300%) }", "a {\n  transform: scaleX(3);\n}\n", "");
    expect_printed_mangle("a { transform: scaleX(99%) }", "a {\n  transform: scaleX(99%);\n}\n", "");

    expect_printed_mangle("a { transform: scaleY(1) }", "a {\n  transform: scaleY(1);\n}\n", "");
    expect_printed_mangle("a { transform: scaleY(2) }", "a {\n  transform: scaleY(2);\n}\n", "");
    expect_printed_mangle("a { transform: scaleY(300%) }", "a {\n  transform: scaleY(3);\n}\n", "");
    expect_printed_mangle("a { transform: scaleY(99%) }", "a {\n  transform: scaleY(99%);\n}\n", "");

    expect_printed_mangle("a { transform: rotate(0) }", "a {\n  transform: rotate(0);\n}\n", "");
    expect_printed_mangle("a { transform: rotate(0deg) }", "a {\n  transform: rotate(0);\n}\n", "");
    expect_printed_mangle("a { transform: rotate(1deg) }", "a {\n  transform: rotate(1deg);\n}\n", "");

    expect_printed_mangle("a { transform: skew(0) }", "a {\n  transform: skew(0);\n}\n", "");
    expect_printed_mangle("a { transform: skew(0deg) }", "a {\n  transform: skew(0);\n}\n", "");
    expect_printed_mangle("a { transform: skew(1deg) }", "a {\n  transform: skew(1deg);\n}\n", "");
    expect_printed_mangle("a { transform: skew(1deg, 0) }", "a {\n  transform: skew(1deg);\n}\n", "");
    expect_printed_mangle("a { transform: skew(1deg, 0deg) }", "a {\n  transform: skew(1deg);\n}\n", "");
    expect_printed_mangle("a { transform: skew(0, 1deg) }", "a {\n  transform: skew(0, 1deg);\n}\n", "");
    expect_printed_mangle("a { transform: skew(0deg, 1deg) }", "a {\n  transform: skew(0, 1deg);\n}\n", "");
    expect_printed_mangle("a { transform: skew(1deg, 2deg) }", "a {\n  transform: skew(1deg, 2deg);\n}\n", "");

    expect_printed_mangle("a { transform: skewX(0) }", "a {\n  transform: skew(0);\n}\n", "");
    expect_printed_mangle("a { transform: skewX(0deg) }", "a {\n  transform: skew(0);\n}\n", "");
    expect_printed_mangle("a { transform: skewX(1deg) }", "a {\n  transform: skew(1deg);\n}\n", "");

    expect_printed_mangle("a { transform: skewY(0) }", "a {\n  transform: skewY(0);\n}\n", "");
    expect_printed_mangle("a { transform: skewY(0deg) }", "a {\n  transform: skewY(0);\n}\n", "");
    expect_printed_mangle("a { transform: skewY(1deg) }", "a {\n  transform: skewY(1deg);\n}\n", "");

    expect_printed_mangle(
"a { transform: matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2) }",
"a {\n  transform:\n    matrix3d(\n      1, 0, 0, 0,\n      0, 1, 0, 0,\n      0, 0, 1, 0,\n      0, 0, 0, 2);\n}\n",
"",
);
    expect_printed_mangle(
"a { transform: matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 2, 3, 4, 1) }",
"a {\n  transform:\n    matrix3d(\n      1, 0, 0, 0,\n      0, 1, 0, 0,\n      0, 0, 1, 0,\n      2, 3, 4, 1);\n}\n",
"",
);
    expect_printed_mangle(
"a { transform: matrix3d(1, 0, 1, 0, 0, 1, 0, 0, 1, 0, 1, 0, 0, 0, 0, 1) }",
"a {\n  transform:\n    matrix3d(\n      1, 0, 1, 0,\n      0, 1, 0, 0,\n      1, 0, 1, 0,\n      0, 0, 0, 1);\n}\n",
"",
);
    expect_printed_mangle(
        "a { transform: matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1) }",
        "a {\n  transform: scaleZ(1);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: matrix3d(2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1) }",
        "a {\n  transform: scale3d(2, 1, 1);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: matrix3d(1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1) }",
        "a {\n  transform: scale3d(1, 2, 1);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: matrix3d(2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1) }",
        "a {\n  transform: scale3d(2, 2, 1);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: matrix3d(2, 0, 0, 0, 0, 3, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1) }",
        "a {\n  transform: scale3d(2, 3, 1);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: matrix3d(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 1) }",
        "a {\n  transform: scaleZ(2);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: matrix3d(1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 3, 0, 0, 0, 0, 1) }",
        "a {\n  transform: scale3d(1, 2, 3);\n}\n",
        "",
    );
    expect_printed_mangle(
"a { transform: matrix3d(2, 3, 0, 0, 4, 5, 0, 0, 0, 0, 1, 0, 6, 7, 0, 1) }",
"a {\n  transform:\n    matrix3d(\n      2, 3, 0, 0,\n      4, 5, 0, 0,\n      0, 0, 1, 0,\n      6, 7, 0, 1);\n}\n",
"",
);

    expect_printed_mangle("a { transform: translate3d(0, 0, 0) }", "a {\n  transform: translateZ(0);\n}\n", "");
    expect_printed_mangle("a { transform: translate3d(0%, 0%, 0) }", "a {\n  transform: translateZ(0);\n}\n", "");
    expect_printed_mangle("a { transform: translate3d(0px, 0px, 0px) }", "a {\n  transform: translateZ(0);\n}\n", "");
    expect_printed_mangle(
        "a { transform: translate3d(1px, 0px, 0px) }",
        "a {\n  transform: translate3d(1px, 0, 0);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: translate3d(0px, 1px, 0px) }",
        "a {\n  transform: translate3d(0, 1px, 0);\n}\n",
        "",
    );
    expect_printed_mangle("a { transform: translate3d(0px, 0px, 1px) }", "a {\n  transform: translateZ(1px);\n}\n", "");
    expect_printed_mangle(
        "a { transform: translate3d(1px, 2px, 3px) }",
        "a {\n  transform: translate3d(1px, 2px, 3px);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: translate3d(1px, 0, 3px) }",
        "a {\n  transform: translate3d(1px, 0, 3px);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: translate3d(0, 2px, 3px) }",
        "a {\n  transform: translate3d(0, 2px, 3px);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: translate3d(1px, 2px, 0px) }",
        "a {\n  transform: translate3d(1px, 2px, 0);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: translate3d(40%, 60%, 0px) }",
        "a {\n  transform: translate3d(40%, 60%, 0);\n}\n",
        "",
    );

    expect_printed_mangle("a { transform: translateZ(0) }", "a {\n  transform: translateZ(0);\n}\n", "");
    expect_printed_mangle("a { transform: translateZ(0px) }", "a {\n  transform: translateZ(0);\n}\n", "");
    expect_printed_mangle("a { transform: translateZ(1px) }", "a {\n  transform: translateZ(1px);\n}\n", "");

    expect_printed_mangle("a { transform: scale3d(1, 1, 1) }", "a {\n  transform: scaleZ(1);\n}\n", "");
    expect_printed_mangle("a { transform: scale3d(2, 1, 1) }", "a {\n  transform: scale3d(2, 1, 1);\n}\n", "");
    expect_printed_mangle("a { transform: scale3d(1, 2, 1) }", "a {\n  transform: scale3d(1, 2, 1);\n}\n", "");
    expect_printed_mangle("a { transform: scale3d(1, 1, 2) }", "a {\n  transform: scaleZ(2);\n}\n", "");
    expect_printed_mangle("a { transform: scale3d(1, 2, 3) }", "a {\n  transform: scale3d(1, 2, 3);\n}\n", "");
    expect_printed_mangle("a { transform: scale3d(2, 3, 1) }", "a {\n  transform: scale3d(2, 3, 1);\n}\n", "");
    expect_printed_mangle("a { transform: scale3d(2, 2, 1) }", "a {\n  transform: scale3d(2, 2, 1);\n}\n", "");
    expect_printed_mangle("a { transform: scale3d(3, 300%, 100.00%) }", "a {\n  transform: scale3d(3, 3, 1);\n}\n", "");
    expect_printed_mangle("a { transform: scale3d(1%, 2%, 3%) }", "a {\n  transform: scale3d(1%, 2%, 3%);\n}\n", "");

    expect_printed_mangle("a { transform: scaleZ(1) }", "a {\n  transform: scaleZ(1);\n}\n", "");
    expect_printed_mangle("a { transform: scaleZ(100%) }", "a {\n  transform: scaleZ(1);\n}\n", "");
    expect_printed_mangle("a { transform: scaleZ(2) }", "a {\n  transform: scaleZ(2);\n}\n", "");
    expect_printed_mangle("a { transform: scaleZ(200%) }", "a {\n  transform: scaleZ(2);\n}\n", "");
    expect_printed_mangle("a { transform: scaleZ(99%) }", "a {\n  transform: scaleZ(99%);\n}\n", "");

    expect_printed_mangle("a { transform: rotate3d(0, 0, 0, 0) }", "a {\n  transform: rotate3d(0, 0, 0, 0);\n}\n", "");
    expect_printed_mangle(
        "a { transform: rotate3d(0, 0, 0, 0deg) }",
        "a {\n  transform: rotate3d(0, 0, 0, 0);\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { transform: rotate3d(0, 0, 0, 45deg) }",
        "a {\n  transform: rotate3d(0, 0, 0, 45deg);\n}\n",
        "",
    );
    expect_printed_mangle("a { transform: rotate3d(1, 0, 0, 45deg) }", "a {\n  transform: rotateX(45deg);\n}\n", "");
    expect_printed_mangle("a { transform: rotate3d(0, 1, 0, 45deg) }", "a {\n  transform: rotateY(45deg);\n}\n", "");
    expect_printed_mangle(
        "a { transform: rotate3d(0, 0, 1, 45deg) }",
        "a {\n  transform: rotate3d(0, 0, 1, 45deg);\n}\n",
        "",
    );

    expect_printed_mangle("a { transform: rotateX(0) }", "a {\n  transform: rotateX(0);\n}\n", "");
    expect_printed_mangle("a { transform: rotateX(0deg) }", "a {\n  transform: rotateX(0);\n}\n", "");
    expect_printed_mangle("a { transform: rotateX(1deg) }", "a {\n  transform: rotateX(1deg);\n}\n", "");

    expect_printed_mangle("a { transform: rotateY(0) }", "a {\n  transform: rotateY(0);\n}\n", "");
    expect_printed_mangle("a { transform: rotateY(0deg) }", "a {\n  transform: rotateY(0);\n}\n", "");
    expect_printed_mangle("a { transform: rotateY(1deg) }", "a {\n  transform: rotateY(1deg);\n}\n", "");

    expect_printed_mangle("a { transform: rotateZ(0) }", "a {\n  transform: rotate(0);\n}\n", "");
    expect_printed_mangle("a { transform: rotateZ(0deg) }", "a {\n  transform: rotate(0);\n}\n", "");
    expect_printed_mangle("a { transform: rotateZ(1deg) }", "a {\n  transform: rotate(1deg);\n}\n", "");

    expect_printed_mangle("a { transform: perspective(0) }", "a {\n  transform: perspective(0);\n}\n", "");
    expect_printed_mangle("a { transform: perspective(0px) }", "a {\n  transform: perspective(0);\n}\n", "");
    expect_printed_mangle("a { transform: perspective(1px) }", "a {\n  transform: perspective(1px);\n}\n", "");
}

#[test]
fn mangle_alpha() {
    let alphas = [
        "0", ".004", ".008", ".01", ".016", ".02", ".024", ".027", ".03", ".035", ".04", ".043", ".047", ".05", ".055",
        ".06", ".063", ".067", ".07", ".075", ".08", ".082", ".086", ".09", ".094", ".098", ".1", ".106", ".11",
        ".114", ".118", ".12", ".125", ".13", ".133", ".137", ".14", ".145", ".15", ".153", ".157", ".16", ".165",
        ".17", ".173", ".176", ".18", ".184", ".19", ".192", ".196", ".2", ".204", ".208", ".21", ".216", ".22",
        ".224", ".227", ".23", ".235", ".24", ".243", ".247", ".25", ".255", ".26", ".263", ".267", ".27", ".275",
        ".28", ".282", ".286", ".29", ".294", ".298", ".3", ".306", ".31", ".314", ".318", ".32", ".325", ".33",
        ".333", ".337", ".34", ".345", ".35", ".353", ".357", ".36", ".365", ".37", ".373", ".376", ".38", ".384",
        ".39", ".392", ".396", ".4", ".404", ".408", ".41", ".416", ".42", ".424", ".427", ".43", ".435", ".44",
        ".443", ".447", ".45", ".455", ".46", ".463", ".467", ".47", ".475", ".48", ".482", ".486", ".49", ".494",
        ".498", ".5", ".506", ".51", ".514", ".518", ".52", ".525", ".53", ".533", ".537", ".54", ".545", ".55",
        ".553", ".557", ".56", ".565", ".57", ".573", ".576", ".58", ".584", ".59", ".592", ".596", ".6", ".604",
        ".608", ".61", ".616", ".62", ".624", ".627", ".63", ".635", ".64", ".643", ".647", ".65", ".655", ".66",
        ".663", ".667", ".67", ".675", ".68", ".682", ".686", ".69", ".694", ".698", ".7", ".706", ".71", ".714",
        ".718", ".72", ".725", ".73", ".733", ".737", ".74", ".745", ".75", ".753", ".757", ".76", ".765", ".77",
        ".773", ".776", ".78", ".784", ".79", ".792", ".796", ".8", ".804", ".808", ".81", ".816", ".82", ".824",
        ".827", ".83", ".835", ".84", ".843", ".847", ".85", ".855", ".86", ".863", ".867", ".87", ".875", ".88",
        ".882", ".886", ".89", ".894", ".898", ".9", ".906", ".91", ".914", ".918", ".92", ".925", ".93", ".933",
        ".937", ".94", ".945", ".95", ".953", ".957", ".96", ".965", ".97", ".973", ".976", ".98", ".984", ".99",
        ".992", ".996",
    ];

    for (i, alpha) in alphas.into_iter().enumerate() {
        expect_printed_lower_mangle(
            &format!("a {{ color: #{i:08X} }}"),
            &format!("a {{\n  color: rgba(0, 0, 0, {alpha});\n}}\n"),
            "",
        );
    }

    // An alpha value of 100% does not use "rgba(...)"
    expect_printed_lower_mangle("a { color: #000000FF }", "a {\n  color: #000;\n}\n", "");
}

#[test]
fn mangle_dead_selectors() {
    expect_printed("a { b { color: red } }", "a {\n  b {\n    color: red;\n  }\n}\n", "");
    expect_printed("a { :is() { color: red } }", "a {\n  :is() {\n    color: red;\n  }\n}\n", "");
    expect_printed("a { :where() { color: red } }", "a {\n  :where() {\n    color: red;\n  }\n}\n", "");

    // Trimming away ":is()" can be relevant for automatically-generated style
    // rules that are the result of a CSS nesting transform. For more info see
    // https://github.com/evanw/esbuild/issues/4265
    expect_printed_mangle("a { color: green; :is() { color: red } }", "a {\n  color: green;\n}\n", "");
    expect_printed_mangle("a { color: green; :where() { color: red } }", "a {\n  color: green;\n}\n", "");
    expect_printed_mangle("a { color: green; div + :is() { color: red } }", "a {\n  color: green;\n}\n", "");
    expect_printed_mangle("a { color: green; div + :where() { color: red } }", "a {\n  color: green;\n}\n", "");

    // Note: Style rules use an unforgiving selector list, so we can't trivially
    // trim away known dead selectors from the list to keep the remaining
    // selectors ("b" in the case below). Other parts of the known dead selector
    // may be invalid, which would then render the whole style rule invalid.
    expect_printed_mangle(
        "a { color: green; b, :foo :is() { color: red } }",
        "a {\n  color: green;\n  b,\n  :foo :is() {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { color: green; b, :foo :where() { color: red } }",
        "a {\n  color: green;\n  b,\n  :foo :where() {\n    color: red;\n  }\n}\n",
        "",
    );
}

#[test]
fn mangle_duplicate_selectors() {
    expect_printed("a, a { color: red }", "a,\na {\n  color: red;\n}\n", "");
    expect_printed_mangle("a, a { color: red }", "a {\n  color: red;\n}\n", "");
    expect_printed_mangle("a, b { color: red }", "a,\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle("a, a.foo, a.foo, a.bar, a { color: red }", "a,\na.foo,\na.bar {\n  color: red;\n}\n", "");

    expect_printed_mangle(
        "@media screen { a, a { color: red } }",
        "@media screen {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { a, b { color: red } }",
        "@media screen {\n  a,\n  b {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { a, a.foo, a.foo, a.bar, a { color: red } }",
        "@media screen {\n  a,\n  a.foo,\n  a.bar {\n    color: red;\n  }\n}\n",
        "",
    );
}

#[test]
fn mangle_duplicate_selector_rules() {
    expect_printed("a { color: red } b { color: red }", "a {\n  color: red;\n}\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: red } b { color: red }", "a,\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: red } div {} b { color: red }", "a,\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle(
        "a { color: red } div { color: red } b { color: red }",
        "a,\ndiv,\nb {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle("a { color: red } div { color: red } a { color: red }", "a,\ndiv {\n  color: red;\n}\n", "");
    expect_printed_mangle(
        "a { color: red } div { color: blue } b { color: red }",
        "a {\n  color: red;\n}\ndiv {\n  color: #00f;\n}\nb {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { color: red } div { color: blue } a { color: red }",
        "a {\n  color: red;\n}\ndiv {\n  color: #00f;\n}\na {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle("a { color: red; color: red } b { color: red }", "a,\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: red } b { color: red; color: red }", "a,\nb {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: red } b { color: blue }", "a {\n  color: red;\n}\nb {\n  color: #00f;\n}\n", "");

    // Do not merge duplicates if they are "unsafe"
    expect_printed_mangle(
        "a { color: red } unknown { color: red }",
        "a {\n  color: red;\n}\nunknown {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "unknown { color: red } a { color: red }",
        "unknown {\n  color: red;\n}\na {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { color: red } video { color: red }",
        "a {\n  color: red;\n}\nvideo {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "video { color: red } a { color: red }",
        "video {\n  color: red;\n}\na {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { color: red } a:last-child { color: red }",
        "a {\n  color: red;\n}\na:last-child {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { color: red } a[b=c i] { color: red }",
        "a {\n  color: red;\n}\na[b=c i] {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle("a { color: red } & { color: red }", "a {\n  color: red;\n}\n& {\n  color: red;\n}\n", "");
    expect_printed_mangle(
        "a { color: red } a + b { color: red }",
        "a {\n  color: red;\n}\na + b {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { color: red } a|b { color: red }",
        "a {\n  color: red;\n}\na|b {\n  color: red;\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { color: red } a::hover { color: red }",
        "a {\n  color: red;\n}\na::hover {\n  color: red;\n}\n",
        "",
    );

    // Still merge duplicates if they are "safe"
    expect_printed_mangle("a { color: red } a:hover { color: red }", "a,\na:hover {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: red } a[b=c] { color: red }", "a,\na[b=c] {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: red } a#id { color: red }", "a,\na#id {\n  color: red;\n}\n", "");
    expect_printed_mangle("a { color: red } a.cls { color: red }", "a,\na.cls {\n  color: red;\n}\n", "");

    // Skip over comments
    expect_printed_mangle(
        "c { color: green } a { color: red } /*!x*/ /*!y*/ b { color: blue }",
        "c {\n  color: green;\n}\na {\n  color: red;\n}\n/*!x*/\n/*!y*/\nb {\n  color: #00f;\n}\n",
        "",
    );
    expect_printed_mangle(
        "c { color: green } a { color: red } /*!x*/ /*!y*/ b { color: red }",
        "c {\n  color: green;\n}\na,\nb {\n  color: red;\n}\n/*!x*/\n/*!y*/\n",
        "",
    );
    expect_printed_mangle(
        "c { color: green } a { color: red } /*!x*/ /*!y*/ a { color: red }",
        "c {\n  color: green;\n}\na {\n  color: red;\n}\n/*!x*/\n/*!y*/\n",
        "",
    );
}

#[test]
fn at_media() {
    expect_printed("@media screen{}", "@media screen {\n}\n", "");
    expect_printed("@media not screen{}", "@media not screen {\n}\n", "");
    expect_printed("@media only screen{}", "@media only screen {\n}\n", "");
    expect_printed("@media (color) {}", "@media (color) {\n}\n", "");
    expect_printed("@media (((color))) {}", "@media (color) {\n}\n", "");
    expect_printed("@media screen and (color) {}", "@media screen and (color) {\n}\n", "");
    expect_printed(
        "@media not screen and (color) and (opacity) {}",
        "@media not screen and (color) and (opacity) {\n}\n",
        "",
    );
    expect_printed("@media( color )and ( opacity ){}", "@media (color) and (opacity) {\n}\n", "");
    expect_printed("@media test( general , enclosed ) {}", "@media test(general, enclosed) {\n}\n", "");
    expect_printed("@media (width:1px) {}", "@media (width: 1px) {\n}\n", "");
    expect_printed("@media ( width: 1px ) {}", "@media (width: 1px) {\n}\n", "");
    expect_printed("@media ( width :1px ) {}", "@media (width: 1px) {\n}\n", "");

    expect_printed("@media not (color) {}", "@media not (color) {\n}\n", "");
    expect_printed("@media not (not (not (color))) {}", "@media not (not (not (color))) {\n}\n", "");

    expect_printed(
        "@media (resolution >= calc(3x - 1x)) { a { color: red } }",
        "@media (resolution >= calc(3x - 1x)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media (resolution >= calc(3x - 1x)) { a { color: red } }",
        "@media (resolution >= 2x) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed("@media (width=1px) {}", "@media (width = 1px) {\n}\n", "");
    expect_printed("@media (width<1px) {}", "@media (width < 1px) {\n}\n", "");
    expect_printed("@media (width<=1px) {}", "@media (width <= 1px) {\n}\n", "");
    expect_printed("@media (width>1px) {}", "@media (width > 1px) {\n}\n", "");
    expect_printed("@media (width>=1px) {}", "@media (width >= 1px) {\n}\n", "");

    expect_printed("@media (1px=width) {}", "@media (1px = width) {\n}\n", "");
    expect_printed("@media (1px<width) {}", "@media (1px < width) {\n}\n", "");
    expect_printed("@media (1px<=width) {}", "@media (1px <= width) {\n}\n", "");
    expect_printed("@media (1px>width) {}", "@media (1px > width) {\n}\n", "");
    expect_printed("@media (1px>=width) {}", "@media (1px >= width) {\n}\n", "");

    // No whitespace is allowed between the "<" or ">" <delim-token>s and the following "=" <delim-token>, if it's present.
    expect_printed("@media (width <=1px) {}", "@media (width <= 1px) {\n}\n", "");
    expect_printed("@media (width<= 1px) {}", "@media (width <= 1px) {\n}\n", "");
    expect_printed("@media (width< =1px) {}", "@media (width< =1px) {\n}\n", "");
    expect_printed("@media (width >=1px) {}", "@media (width >= 1px) {\n}\n", "");
    expect_printed("@media (width>= 1px) {}", "@media (width >= 1px) {\n}\n", "");
    expect_printed("@media (width> =1px) {}", "@media (width> =1px) {\n}\n", "");

    // Valid three-part ranges
    expect_printed("@media (1px<width<2px) {}", "@media (1px < width < 2px) {\n}\n", "");
    expect_printed("@media (1px<width<=2px) {}", "@media (1px < width <= 2px) {\n}\n", "");
    expect_printed("@media (1px<=width<2px) {}", "@media (1px <= width < 2px) {\n}\n", "");
    expect_printed("@media (1px<=width<=2px) {}", "@media (1px <= width <= 2px) {\n}\n", "");
    expect_printed("@media (1px>width>2px) {}", "@media (1px > width > 2px) {\n}\n", "");
    expect_printed("@media (1px>width>=2px) {}", "@media (1px > width >= 2px) {\n}\n", "");
    expect_printed("@media (1px>=width>2px) {}", "@media (1px >= width > 2px) {\n}\n", "");
    expect_printed("@media (1px>=width>=2px) {}", "@media (1px >= width >= 2px) {\n}\n", "");

    // Invalid three-part ranges
    expect_printed("@media (1px=width=2px) {}", "@media (1px=width=2px) {\n}\n", "");
    expect_printed("@media (1px<width>2px) {}", "@media (1px<width>2px) {\n}\n", "");
    expect_printed("@media (1px>width<2px) {}", "@media (1px>width<2px) {\n}\n", "");
    expect_printed("@media (1px<=width>=2px) {}", "@media (1px<=width>=2px) {\n}\n", "");
    expect_printed("@media (1px>=width<=2px) {}", "@media (1px>=width<=2px) {\n}\n", "");

    // Preserve invalid syntax and valid syntax in the same rule
    expect_printed("@media junk(a<b),(a<b),junk(a<b) {}", "@media junk(a<b), (a < b), junk(a<b) {\n}\n", "");

    // Whitespace is required between a "not", "and", or "or" keyword and the following "(" character, because without it that would instead parse as a <function-token>.
    expect_printed("@media not(color) {}", "@media not(color) {\n}\n", "");
    expect_printed(
        "@media( color )or( opacity ){}",
        "@media (color)or(opacity) {\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"or(\"\n",
    );
    expect_printed(
        "@media( color )and( opacity ){}",
        "@media (color)and(opacity) {\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"and(\"\n",
    );

    // Tests from https://drafts.csswg.org/mediaqueries-4/#error-handling
    expect_printed("@media (example, all,), speech {}", "@media (example, all, ), speech {\n}\n", "");
    expect_printed(
        "@media &test, speech {}",
        "@media &test, speech {\n}\n",
        "<stdin>: WARNING: Expected identifier but found \"&\"\n",
    );
    expect_printed(
        "@media (example, speech {}",
        "@media (example, speech {}) {\n}\n",
        "<stdin>: WARNING: Expected \")\" but found end of file\n",
    );
    expect_printed(
        "@media test;,all { body { background: lime } }",
        "@media test;\n, all {\n  body {\n    background: lime;\n  }\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \";\"\n<stdin>: WARNING: Unexpected \",\"\n",
    );
    expect_printed(
        "@media and { div { color: red } }",
        "@media and {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"and\"\n",
    );
    expect_printed(
        "@media or { div { color: red } }",
        "@media or {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"or\"\n",
    );
    expect_printed(
        "@media not { div { color: red } }",
        "@media not {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Expected identifier but found \"{\"\n",
    );
    expect_printed(
        "@media only { div { color: red } }",
        "@media only {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Expected identifier but found \"{\"\n",
    );
    expect_printed(
        "@media not and { div { color: red } }",
        "@media not and {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"and\"\n",
    );
    expect_printed(
        "@media not or { div { color: red } }",
        "@media not or {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"or\"\n",
    );
    expect_printed(
        "@media not not { div { color: red } }",
        "@media not not {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"not\"\n",
    );
    expect_printed(
        "@media not only { div { color: red } }",
        "@media not only {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"only\"\n",
    );
    expect_printed(
        "@media screen and (min-width: 480px) screen and (device-width: 768px) {}",
        "@media screen and (min-width: 480px) screen and (device-width: 768px) {\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"screen\"\n",
    );
    expect_printed(
        "@media layer { div { color: red } }",
        "@media layer {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"layer\"\n",
    );
    expect_printed(
        "@media not layer { div { color: red } }",
        "@media not layer {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Unexpected \"layer\"\n",
    );

    expect_printed(
        "@media screen or (color) {}",
        "@media screen or (color) {\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"or\"\n",
    );
    expect_printed(
        "@media screen and (color) or (opacity) {}",
        "@media screen and (color) or (opacity) {\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"or\"\n",
    );
    expect_printed(
        "@media (color) and (opacity) or (width) {}",
        "@media (color) and (opacity) or (width) {\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"or\"\n",
    );
    expect_printed(
        "@media (color) or (opacity) and (width) {}",
        "@media (color) or (opacity) and (width) {\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"and\"\n",
    );
    expect_printed(
        "@media not (color) and (opacity) {}",
        "@media not (color) and (opacity) {\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"and\"\n",
    );
    expect_printed(
        "@media not (not (color) and (opacity)) {}",
        "@media not (not (color) and (opacity)) {\n}\n",
        "<stdin>: WARNING: Expected \")\" but found \"and\"\n",
    );
}

#[test]
fn mangle_at_media() {
    expect_printed(
        "@media screen { @media screen { a { color: red } } }",
        "@media screen {\n  @media screen {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { @media screen { a { color: red } } }",
        "@media screen {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { @media not print { a { color: red } } }",
        "@media screen {\n  @media not print {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { @media not print { @media screen { a { color: red } } } }",
        "@media screen {\n  @media not print {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { a { color: red } @media screen { a { color: red } } }",
        "@media screen {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { a { color: red } @media screen { a { color: blue } } }",
        "@media screen {\n  a {\n    color: red;\n  }\n  a {\n    color: #00f;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { .a { color: red; @media screen { .b { color: blue } } } }",
        "@media screen {\n  .a {\n    color: red;\n    .b {\n      color: #00f;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen { a { color: red } } @media screen { b { color: red } }",
        "@media screen {\n  a {\n    color: red;\n  }\n}\n@media screen {\n  b {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed(
        "@media ((a) and (b)) and (c) { a { color: red } }",
        "@media ((a) and (b)) and (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@media ((a) or (b)) or (c) { a { color: red } }",
        "@media ((a) or (b)) or (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@media (a) and ((b) and (c)) { a { color: red } }",
        "@media (a) and ((b) and (c)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@media (a) or ((b) or (c)) { a { color: red } }",
        "@media (a) or ((b) or (c)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media ((a) and (b)) and (c) { a { color: red } }",
        "@media (a) and (b) and (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media ((a) or (b)) or (c) { a { color: red } }",
        "@media (a) or (b) or (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media (a) and ((b) and (c)) { a { color: red } }",
        "@media (a) and (b) and (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media (a) or ((b) or (c)) { a { color: red } }",
        "@media (a) or (b) or (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media ((a) and (b)) or (c) { a { color: red } }",
        "@media ((a) and (b)) or (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media ((a) or (b)) and (c) { a { color: red } }",
        "@media ((a) or (b)) and (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media (a) and ((b) or (c)) { a { color: red } }",
        "@media (a) and ((b) or (c)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media (a) or ((b) and (c)) { a { color: red } }",
        "@media (a) or ((b) and (c)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media screen and (((a) and (b)) and (c)) { a { color: red } }",
        "@media screen and (a) and (b) and (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen and (((a) or (b)) or (c)) { a { color: red } }",
        "@media screen and ((a) or (b) or (c)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen and ((a) and ((b) and (c))) { a { color: red } }",
        "@media screen and (a) and (b) and (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen and ((a) or ((b) or (c))) { a { color: red } }",
        "@media screen and ((a) or (b) or (c)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media screen and (((a) and (b)) or (c)) { a { color: red } }",
        "@media screen and (((a) and (b)) or (c)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen and (((a) or (b)) and (c)) { a { color: red } }",
        "@media screen and ((a) or (b)) and (c) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen and ((a) and ((b) or (c))) { a { color: red } }",
        "@media screen and (a) and ((b) or (c)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media screen and ((a) or ((b) and (c))) { a { color: red } }",
        "@media screen and ((a) or ((b) and (c))) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media not (not (color)) { a { color: red } }",
        "@media (color) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (not (not (color))) { a { color: red } }",
        "@media not (color) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (not (not (not (color)))) { a { color: red } }",
        "@media (color) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media not ((a) and (not (b))) { a { color: red } }",
        "@media not ((a) and (not (b))) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not ((a) or (not (b))) { a { color: red } }",
        "@media not ((a) or (not (b))) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not ((not (a)) and (b)) { a { color: red } }",
        "@media not ((not (a)) and (b)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not ((not (a)) or (b)) { a { color: red } }",
        "@media not ((not (a)) or (b)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not ((not (a)) and (not (b))) { a { color: red } }",
        "@media (a) or (b) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not ((not (a)) or (not (b))) { a { color: red } }",
        "@media (a) and (b) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media not (width = 1px) { a { color: red } }",
        "@media not (width = 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (1px < width < 2px) { a { color: red } }",
        "@media not (1px < width < 2px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (2px > width > 1px) { a { color: red } }",
        "@media not (2px > width > 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media not (width < 1px) { a { color: red } }",
        "@media (width >= 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (width <= 1px) { a { color: red } }",
        "@media (width > 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (width > 1px) { a { color: red } }",
        "@media (width <= 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (width >= 1px) { a { color: red } }",
        "@media (width < 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_mangle(
        "@media not (1px < width) { a { color: red } }",
        "@media (1px >= width) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (1px <= width) { a { color: red } }",
        "@media (1px > width) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (1px > width) { a { color: red } }",
        "@media (1px <= width) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "@media not (1px >= width) { a { color: red } }",
        "@media (1px < width) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    // Merge
    expect_printed_mangle(
        "b { @media (x) { a { color: red } } @media (x) { a { color: red } } }",
        "b {\n  @media (x) {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "b { @media (x: y) { a { color: red } } @media (x: y) { a { color: red } } }",
        "b {\n  @media (x: y) {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "b { @media (x < y > z) { a { color: red } } @media (x < y > z) { a { color: red } } }",
        "b {\n  @media (x < y > z) {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "b { @media (x) or (y) { a { color: red } } @media (x) or (y) { a { color: red } } }",
        "b {\n  @media (x) or (y) {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "b { @media (x) and (y) { a { color: red } } @media (x) and (y) { a { color: red } } }",
        "b {\n  @media (x) and (y) {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "b { @media not (x) { a { color: red } } @media not (x) { a { color: red } } }",
        "b {\n  @media not (x) {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "b { @media screen and (x) { a { color: red } } @media screen and (x) { a { color: red } } }",
        "b {\n  @media screen and (x) {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );
    expect_printed_mangle(
        "b { @media screen and (x ? y) { a { color: red } } @media screen and (x ? y) { a { color: red } } }",
        "b {\n  @media screen and (x ? y) {\n    a {\n      color: red;\n    }\n  }\n}\n",
        "",
    );

    // Don't merge
    expect_printed_mangle(
"b { @media (x) { a { color: red } } @media (y) { a { color: red } } }",
"b {\n  @media (x) {\n    a {\n      color: red;\n    }\n  }\n  @media (y) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media (x: y) { a { color: red } } @media (x: z) { a { color: red } } }",
"b {\n  @media (x: y) {\n    a {\n      color: red;\n    }\n  }\n  @media (x: z) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media (x < y > z) { a { color: red } } @media (x < y < z) { a { color: red } } }",
"b {\n  @media (x < y > z) {\n    a {\n      color: red;\n    }\n  }\n  @media (x < y < z) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media (x < y > z) { a { color: red } } @media (x > y > z) { a { color: red } } }",
"b {\n  @media (x < y > z) {\n    a {\n      color: red;\n    }\n  }\n  @media (x > y > z) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media (x) or (y) { a { color: red } } @media (x) and (y) { a { color: red } } }",
"b {\n  @media (x) or (y) {\n    a {\n      color: red;\n    }\n  }\n  @media (x) and (y) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media (x) { a { color: red } } @media not (x) { a { color: red } } }",
"b {\n  @media (x) {\n    a {\n      color: red;\n    }\n  }\n  @media not (x) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media (x) { a { color: red } } @media screen and (x) { a { color: red } } }",
"b {\n  @media (x) {\n    a {\n      color: red;\n    }\n  }\n  @media screen and (x) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media screen and (x) { a { color: red } } @media print and (x) { a { color: red } } }",
"b {\n  @media screen and (x) {\n    a {\n      color: red;\n    }\n  }\n  @media print and (x) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media screen and (x) { a { color: red } } @media not screen and (x) { a { color: red } } }",
"b {\n  @media screen and (x) {\n    a {\n      color: red;\n    }\n  }\n  @media not screen and (x) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media screen and (x) { a { color: red } } @media screen and (y) { a { color: red } } }",
"b {\n  @media screen and (x) {\n    a {\n      color: red;\n    }\n  }\n  @media screen and (y) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
    expect_printed_mangle(
"b { @media screen and (x) { a { color: red } } @media screen and (x) and (x) { a { color: red } } }",
"b {\n  @media screen and (x) {\n    a {\n      color: red;\n    }\n  }\n  @media screen and (x) and (x) {\n    a {\n      color: red;\n    }\n  }\n}\n",
"",
);
}

#[test]
fn lower_at_media_range() {
    expect_printed_lower(
        "@media (width = 1px) { a { color: red } }",
        "@media (width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_lower(
        "@media (width < 1px) { a { color: red } }",
        "@media not (min-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (width <= 1px) { a { color: red } }",
        "@media (max-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (width > 1px) { a { color: red } }",
        "@media not (max-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (width >= 1px) { a { color: red } }",
        "@media (min-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_lower(
        "@media (1px > width) { a { color: red } }",
        "@media not (min-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (1px >= width) { a { color: red } }",
        "@media (max-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (1px < width) { a { color: red } }",
        "@media not (max-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (1px <= width) { a { color: red } }",
        "@media (min-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_lower(
        "@media (1px < width < 2px) { a { color: red } }",
        "@media (not (max-width: 1px)) and (not (min-width: 2px)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (2px > width > 1px) { a { color: red } }",
        "@media (not (min-width: 2px)) and (not (max-width: 1px)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (1px <= width <= 2px) { a { color: red } }",
        "@media (min-width: 1px) and (max-width: 2px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (2px >= width >= 1px) { a { color: red } }",
        "@media (max-width: 2px) and (min-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_lower(
        "@media (1px < width <= 2px) { a { color: red } }",
        "@media (not (max-width: 1px)) and (max-width: 2px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (2px > width >= 1px) { a { color: red } }",
        "@media (not (min-width: 2px)) and (min-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (1px <= width < 2px) { a { color: red } }",
        "@media (min-width: 1px) and (not (min-width: 2px)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media (2px >= width > 1px) { a { color: red } }",
        "@media (max-width: 2px) and (not (max-width: 1px)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_lower(
        "@media not (1px < width < 2px) { a { color: red } }",
        "@media not ((not (max-width: 1px)) and (not (min-width: 2px))) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media not (2px > width > 1px) { a { color: red } }",
        "@media not ((not (min-width: 2px)) and (not (max-width: 1px))) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media not (1px <= width <= 2px) { a { color: red } }",
        "@media not ((min-width: 1px) and (max-width: 2px)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower(
        "@media not (2px >= width >= 1px) { a { color: red } }",
        "@media not ((max-width: 2px) and (min-width: 1px)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed_lower_mangle(
        "@media not (1px < width < 2px) { a { color: red } }",
        "@media (max-width: 1px) or (min-width: 2px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower_mangle(
        "@media not (2px > width > 1px) { a { color: red } }",
        "@media (min-width: 2px) or (max-width: 1px) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower_mangle(
        "@media not (1px <= width <= 2px) { a { color: red } }",
        "@media not ((min-width: 1px) and (max-width: 2px)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed_lower_mangle(
        "@media not (2px >= width >= 1px) { a { color: red } }",
        "@media not ((max-width: 2px) and (min-width: 1px)) {\n  a {\n    color: red;\n  }\n}\n",
        "",
    );
}

#[test]
fn at_scope() {
    expect_printed("@scope { div { color: red } }", "@scope {\n  div {\n    color: red;\n  }\n}\n", "");
    expect_printed("@scope (a) { div { color: red } }", "@scope (a) {\n  div {\n    color: red;\n  }\n}\n", "");
    expect_printed("@scope to (a) { div { color: red } }", "@scope to (a) {\n  div {\n    color: red;\n  }\n}\n", "");
    expect_printed(
        "@scope(a)to (b){ div { color: red } }",
        "@scope (a) to (b) {\n  div {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@scope (a>*) to (~b) { div { color: red } }",
        "@scope (a > *) to (~ b) {\n  div {\n    color: red;\n  }\n}\n",
        "",
    );
    expect_printed(
        "@scope (a,b) to (c,d) { div { color: red } }",
        "@scope (a, b) to (c, d) {\n  div {\n    color: red;\n  }\n}\n",
        "",
    );

    expect_printed(
        "@scope a { div { color: red } }",
        "@scope a {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Expected \"{\" but found \"a\"\n",
    );
    expect_printed(
        "@scope to a { div { color: red } }",
        "@scope to a {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Expected \"(\" but found \"a\"\n",
    );
    expect_printed(
        "@scope (a) to b { div { color: red } }",
        "@scope (a) to b {\n  div {\n    color: red;\n  }\n}\n",
        "<stdin>: WARNING: Expected \"(\" but found \"b\"\n",
    );

    let warning = "<stdin>: WARNING: Unexpected \"{\"\n<stdin>: WARNING: Expected \")\" to go with \"(\"\n<stdin>: NOTE: The unbalanced \"(\" is here:\n";
    expect_printed("@scope (a { div { color: red } }", "@scope (a { div { color: red } }) {\n}\n", warning);
    expect_printed("@scope to (a { div { color: red } }", "@scope to (a { div { color: red } }) {\n}\n", warning);
}

#[test]
fn font_weight() {
    expect_printed_mangle("a { font-weight: normal }", "a {\n  font-weight: 400;\n}\n", "");
    expect_printed_mangle("a { font-weight: bold }", "a {\n  font-weight: 700;\n}\n", "");
    expect_printed_mangle("a { font-weight: 400 }", "a {\n  font-weight: 400;\n}\n", "");
    expect_printed_mangle("a { font-weight: bolder }", "a {\n  font-weight: bolder;\n}\n", "");
    expect_printed_mangle("a { font-weight: var(--var) }", "a {\n  font-weight: var(--var);\n}\n", "");

    expect_printed_mangle_minify("a { font-weight: normal }", "a{font-weight:400}", "");
}

#[test]
fn font_family() {
    expect_printed_mangle("a {font-family: aaa }", "a {\n  font-family: aaa;\n}\n", "");
    expect_printed_mangle("a {font-family: serif }", "a {\n  font-family: serif;\n}\n", "");
    expect_printed_mangle("a {font-family: 'serif' }", "a {\n  font-family: \"serif\";\n}\n", "");
    expect_printed_mangle("a {font-family: aaa bbb, serif }", "a {\n  font-family: aaa bbb, serif;\n}\n", "");
    expect_printed_mangle("a {font-family: 'aaa', serif }", "a {\n  font-family: aaa, serif;\n}\n", "");
    expect_printed_mangle("a {font-family: '\"', serif }", "a {\n  font-family: '\"', serif;\n}\n", "");
    expect_printed_mangle("a {font-family: 'aaa ', serif }", "a {\n  font-family: \"aaa \", serif;\n}\n", "");
    expect_printed_mangle("a {font-family: 'aaa bbb', serif }", "a {\n  font-family: aaa bbb, serif;\n}\n", "");
    expect_printed_mangle("a {font-family: 'aaa bbb', 'ccc ddd' }", "a {\n  font-family: aaa bbb, ccc ddd;\n}\n", "");
    expect_printed_mangle("a {font-family: 'aaa  bbb', serif }", "a {\n  font-family: \"aaa  bbb\", serif;\n}\n", "");
    expect_printed_mangle("a {font-family: 'aaa serif' }", "a {\n  font-family: \"aaa serif\";\n}\n", "");
    expect_printed_mangle(
        "a {font-family: 'aaa bbb', var(--var) }",
        "a {\n  font-family: \"aaa bbb\", var(--var);\n}\n",
        "",
    );
    expect_printed_mangle("a {font-family: 'aaa bbb', }", "a {\n  font-family: \"aaa bbb\", ;\n}\n", "");
    expect_printed_mangle("a {font-family: , 'aaa bbb' }", "a {\n  font-family: , \"aaa bbb\";\n}\n", "");
    expect_printed_mangle(
        "a {font-family: 'aaa',, 'bbb' }",
        "a {\n  font-family:\n    \"aaa\",,\n    \"bbb\";\n}\n",
        "",
    );
    expect_printed_mangle("a {font-family: 'aaa bbb', x serif }", "a {\n  font-family: \"aaa bbb\", x serif;\n}\n", "");

    expect_printed_mangle_minify("a {font-family: 'aaa bbb', serif }", "a{font-family:aaa bbb,serif}", "");
    expect_printed_mangle_minify("a {font-family: 'aaa bbb', 'ccc ddd' }", "a{font-family:aaa bbb,ccc ddd}", "");
    expect_printed_mangle_minify("a {font-family: 'initial', serif;}", "a{font-family:\"initial\",serif}", "");
    expect_printed_mangle_minify("a {font-family: 'inherit', serif;}", "a{font-family:\"inherit\",serif}", "");
    expect_printed_mangle_minify("a {font-family: 'unset', serif;}", "a{font-family:\"unset\",serif}", "");
    expect_printed_mangle_minify("a {font-family: 'revert', serif;}", "a{font-family:\"revert\",serif}", "");
    expect_printed_mangle_minify(
        "a {font-family: 'revert-layer', 'Segoe UI', serif;}",
        "a{font-family:\"revert-layer\",Segoe UI,serif}",
        "",
    );
    expect_printed_mangle_minify("a {font-family: 'default', serif;}", "a{font-family:\"default\",serif}", "");
}

#[test]
fn font() {
    expect_printed_mangle("a { font: caption }", "a {\n  font: caption;\n}\n", "");
    expect_printed_mangle("a { font: normal 1px }", "a {\n  font: normal 1px;\n}\n", "");
    expect_printed_mangle("a { font: normal bold }", "a {\n  font: normal bold;\n}\n", "");
    expect_printed_mangle("a { font: 1rem 'aaa bbb' }", "a {\n  font: 1rem aaa bbb;\n}\n", "");
    expect_printed_mangle("a { font: 1rem/1.2 'aaa bbb' }", "a {\n  font: 1rem/1.2 aaa bbb;\n}\n", "");
    expect_printed_mangle("a { font: normal 1rem 'aaa bbb' }", "a {\n  font: 1rem aaa bbb;\n}\n", "");
    expect_printed_mangle("a { font: normal 1rem 'aaa bbb', serif }", "a {\n  font: 1rem aaa bbb, serif;\n}\n", "");
    expect_printed_mangle(
        "a { font: italic small-caps bold ultra-condensed 1rem/1.2 'aaa bbb' }",
        "a {\n  font: italic small-caps 700 ultra-condensed 1rem/1.2 aaa bbb;\n}\n",
        "",
    );
    expect_printed_mangle("a { font: oblique 1px 'aaa bbb' }", "a {\n  font: oblique 1px aaa bbb;\n}\n", "");
    expect_printed_mangle(
        "a { font: oblique 45deg 1px 'aaa bbb' }",
        "a {\n  font: oblique 45deg 1px aaa bbb;\n}\n",
        "",
    );

    expect_printed_mangle("a { font: var(--var) 'aaa bbb' }", "a {\n  font: var(--var) \"aaa bbb\";\n}\n", "");
    expect_printed_mangle(
        "a { font: normal var(--var) 'aaa bbb' }",
        "a {\n  font: normal var(--var) \"aaa bbb\";\n}\n",
        "",
    );
    expect_printed_mangle(
        "a { font: normal 1rem var(--var), 'aaa bbb' }",
        "a {\n  font: normal 1rem var(--var), \"aaa bbb\";\n}\n",
        "",
    );

    expect_printed_mangle_minify(
        "a { font: italic small-caps bold ultra-condensed 1rem/1.2 'aaa bbb' }",
        "a{font:italic small-caps 700 ultra-condensed 1rem/1.2 aaa bbb}",
        "",
    );
    expect_printed_mangle_minify(
        "a { font: italic small-caps bold ultra-condensed 1rem / 1.2 'aaa bbb' }",
        "a{font:italic small-caps 700 ultra-condensed 1rem/1.2 aaa bbb}",
        "",
    );

    // See: https://github.com/evanw/esbuild/issues/3452
    expect_printed("a { font: 10px'foo' }", "a {\n  font: 10px\"foo\";\n}\n", "");
    expect_printed("a { font: 10px'123' }", "a {\n  font: 10px\"123\";\n}\n", "");
    expect_printed_mangle("a { font: 10px'foo' }", "a {\n  font: 10px foo;\n}\n", "");
    expect_printed_mangle("a { font: 10px'123' }", "a {\n  font: 10px\"123\";\n}\n", "");
    expect_printed_mangle_minify("a { font: 10px'foo' }", "a{font:10px foo}", "");
    expect_printed_mangle_minify("a { font: 10px'123' }", "a{font:10px\"123\"}", "");
}

#[test]
fn warning_unexpected_close_brace() {
    expect_printed(
        ".red {\n  color: red;\n}\n}\n.blue {\n  color: blue;\n}\n.green {\n color: green;\n}\n",
        r#".red {
  color: red;
}
} .blue {
  color: blue;
}
.green {
  color: green;
}
"#,
        r#"<stdin>: WARNING: Unexpected "}"
"#,
    );
}

#[test]
fn property_typo_warning() {
    expect_printed(
        "a { z-idnex: 0 }",
        "a {\n  z-idnex: 0;\n}\n",
        "<stdin>: WARNING: \"z-idnex\" is not a known CSS property\nNOTE: Did you mean \"z-index\" instead?\n",
    );
    expect_printed(
        "a { x-index: 0 }",
        "a {\n  x-index: 0;\n}\n",
        "<stdin>: WARNING: \"x-index\" is not a known CSS property\nNOTE: Did you mean \"z-index\" instead?\n",
    );

    // CSS variables should not be corrected
    expect_printed("a { --index: 0 }", "a {\n  --index: 0 ;\n}\n", "");

    // Short names should not be corrected ("alt" is actually valid in WebKit, and should not become "all")
    expect_printed("a { alt: \"\" }", "a {\n  alt: \"\";\n}\n", "");
}

#[test]
fn parse_error_recovery() {
    expect_printed(
        "x { y: z",
        "x {\n  y: z;\n}\n",
        "<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
    );
    expect_printed(
        "x { y: (",
        "x {\n  y: ();\n}\n",
        "<stdin>: WARNING: Expected \")\" to go with \"(\"\n<stdin>: NOTE: The unbalanced \"(\" is here:\n",
    );
    expect_printed(
        "x { y: [",
        "x {\n  y: [];\n}\n",
        "<stdin>: WARNING: Expected \"]\" to go with \"[\"\n<stdin>: NOTE: The unbalanced \"[\" is here:\n",
    );
    expect_printed(
"x { y: {",
"x {\n  y: {\n  }\n}\n",
"<stdin>: WARNING: Expected identifier but found whitespace\n<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
);
    expect_printed(
        "x { y: z(",
        "x {\n  y: z();\n}\n",
        "<stdin>: WARNING: Expected \")\" to go with \"(\"\n<stdin>: NOTE: The unbalanced \"(\" is here:\n",
    );
    expect_printed(
        "x { y: z(abc",
        "x {\n  y: z(abc);\n}\n",
        "<stdin>: WARNING: Expected \")\" to go with \"(\"\n<stdin>: NOTE: The unbalanced \"(\" is here:\n",
    );
    expect_printed(
"x { y: url(",
"x {\n  y: url();\n}\n",
"<stdin>: WARNING: Expected \")\" to end URL token\n<stdin>: NOTE: The unbalanced \"(\" is here:\n<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
);
    expect_printed(
"x { y: url(abc",
"x {\n  y: url(abc);\n}\n",
"<stdin>: WARNING: Expected \")\" to end URL token\n<stdin>: NOTE: The unbalanced \"(\" is here:\n<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
);
    expect_printed(
"x { y: url(; }",
"x {\n  y: url(; };\n}\n",
"<stdin>: WARNING: Expected \")\" to end URL token\n<stdin>: NOTE: The unbalanced \"(\" is here:\n<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
);
    expect_printed(
"x { y: url(abc;",
"x {\n  y: url(abc;);\n}\n",
"<stdin>: WARNING: Expected \")\" to end URL token\n<stdin>: NOTE: The unbalanced \"(\" is here:\n<stdin>: WARNING: Expected \"}\" to go with \"{\"\n<stdin>: NOTE: The unbalanced \"{\" is here:\n",
);
    expect_printed(
"/* @license */ x {} /* @preserve",
"/* @license */\nx {\n}\n",
"<stdin>: ERROR: Expected \"*/\" to terminate multi-line comment\n<stdin>: NOTE: The multi-line comment starts here:\n",
);
    expect_printed(
        "a { b: c; d: 'e\n f: g; h: i }",
        "a {\n  b: c;\n  d: 'e\n  f: g;\n  h: i;\n}\n",
        "<stdin>: WARNING: Unterminated string token\n",
    );
    expect_printed_minify(
        "a { b: c; d: 'e\n f: g; h: i }",
        "a{b:c;d:'e\nf: g;h:i}",
        "<stdin>: WARNING: Unterminated string token\n",
    );
}

#[test]
fn prefix_insertion() {
    // General "-webkit-" tests
    for key in [
        "backdrop-filter",
        "box-decoration-break",
        "clip-path",
        "font-kerning",
        "initial-letter",
        "mask",
        "mask-image",
        "mask-origin",
        "mask-position",
        "mask-repeat",
        "mask-size",
        "print-color-adjust",
        "text-decoration-skip",
        "text-emphasis-color",
        "text-emphasis-position",
        "text-emphasis-style",
        "text-orientation",
    ] {
        expect_printed_with_all_prefixes(
            &format!("a {{ {key}: url(x.png) }}"),
            &format!("a {{\n  -webkit-{key}: url(x.png);\n  {key}: url(x.png);\n}}\n"),
            "",
        );

        expect_printed_with_all_prefixes(
            &format!("a {{ before: value; {key}: url(x.png) }}"),
            &format!("a {{\n  before: value;\n  -webkit-{key}: url(x.png);\n  {key}: url(x.png);\n}}\n"),
            "",
        );

        expect_printed_with_all_prefixes(
            &format!("a {{ {key}: url(x.png); after: value }}"),
            &format!("a {{\n  -webkit-{key}: url(x.png);\n  {key}: url(x.png);\n  after: value;\n}}\n"),
            "",
        );

        expect_printed_with_all_prefixes(
            &format!("a {{ before: value; {key}: url(x.png); after: value }}"),
            &format!(
                "a {{\n  before: value;\n  -webkit-{key}: url(x.png);\n  {key}: url(x.png);\n  after: value;\n}}\n"
            ),
            "",
        );

        expect_printed_with_all_prefixes(
            &format!("a {{\n  -webkit-{key}: url(x.png);\n  {key}: url(y.png);\n}}\n"),
            &format!("a {{\n  -webkit-{key}: url(x.png);\n  {key}: url(y.png);\n}}\n"),
            "",
        );

        expect_printed_with_all_prefixes(
            &format!("a {{\n  {key}: url(y.png);\n  -webkit-{key}: url(x.png);\n}}\n"),
            &format!("a {{\n  {key}: url(y.png);\n  -webkit-{key}: url(x.png);\n}}\n"),
            "",
        );

        expect_printed_with_all_prefixes(
&format!("a {{ {key}: url(x.png); {key}: url(y.png) }}"),
&format!("a {{\n  -webkit-{key}: url(x.png);\n  {key}: url(x.png);\n  -webkit-{key}: url(y.png);\n  {key}: url(y.png);\n}}\n"),
"",
);
    }

    // Special-case tests
    expect_printed_with_all_prefixes(
        "a { appearance: none }",
        "a {\n  -webkit-appearance: none;\n  -moz-appearance: none;\n  appearance: none;\n}\n",
        "",
    );
    expect_printed_with_all_prefixes("a { background-clip: not-text }", "a {\n  background-clip: not-text;\n}\n", "");
    expect_printed_with_all_prefixes(
"a { background-clip: text !important }",
"a {\n  -webkit-background-clip: text !important;\n  -ms-background-clip: text !important;\n  background-clip: text !important;\n}\n",
"",
);
    expect_printed_with_all_prefixes(
        "a { background-clip: text }",
        "a {\n  -webkit-background-clip: text;\n  -ms-background-clip: text;\n  background-clip: text;\n}\n",
        "",
    );
    expect_printed_with_all_prefixes(
        "a { hyphens: auto }",
        "a {\n  -webkit-hyphens: auto;\n  -moz-hyphens: auto;\n  -ms-hyphens: auto;\n  hyphens: auto;\n}\n",
        "",
    );
    expect_printed_with_all_prefixes("a { position: absolute }", "a {\n  position: absolute;\n}\n", "");
    expect_printed_with_all_prefixes(
        "a { position: sticky !important }",
        "a {\n  position: -webkit-sticky !important;\n  position: sticky !important;\n}\n",
        "",
    );
    expect_printed_with_all_prefixes(
        "a { position: sticky }",
        "a {\n  position: -webkit-sticky;\n  position: sticky;\n}\n",
        "",
    );
    expect_printed_with_all_prefixes(
        "a { tab-size: 2 }",
        "a {\n  -moz-tab-size: 2;\n  -o-tab-size: 2;\n  tab-size: 2;\n}\n",
        "",
    );
    expect_printed_with_all_prefixes(
"a { text-decoration-color: none }",
"a {\n  -webkit-text-decoration-color: none;\n  -moz-text-decoration-color: none;\n  text-decoration-color: none;\n}\n",
"",
);
    expect_printed_with_all_prefixes(
"a { text-decoration-line: none }",
"a {\n  -webkit-text-decoration-line: none;\n  -moz-text-decoration-line: none;\n  text-decoration-line: none;\n}\n",
"",
);
    expect_printed_with_all_prefixes(
        "a { text-size-adjust: none }",
        "a {\n  -webkit-text-size-adjust: none;\n  -ms-text-size-adjust: none;\n  text-size-adjust: none;\n}\n",
        "",
    );
    expect_printed_with_all_prefixes(
"a { user-select: none }",
"a {\n  -webkit-user-select: none;\n  -khtml-user-select: none;\n  -moz-user-select: -moz-none;\n  -ms-user-select: none;\n  user-select: none;\n}\n",
"",
);
    expect_printed_with_all_prefixes(
"a { mask-composite: add, subtract, intersect, exclude }",
"a {\n  -webkit-mask-composite:\n    source-over,\n    source-out,\n    source-in,\n    xor;\n  mask-composite:\n    add,\n    subtract,\n    intersect,\n    exclude;\n}\n",
"",
);
    expect_printed_with_all_prefixes(
        "a { width: stretch }",
        "a {\n  width: -webkit-fill-available;\n  width: stretch;\n}\n",
        "",
    );

    // Check that we insert prefixed rules each time an unprefixed rule is
    // encountered. This matches the behavior of the popular "autoprefixer" tool.
    expect_printed_with_all_prefixes(
"a { before: value; mask-image: a; middle: value; mask-image: b; after: value }",
"a {\n  before: value;\n  -webkit-mask-image: a;\n  mask-image: a;\n  middle: value;\n  -webkit-mask-image: b;\n  mask-image: b;\n  after: value;\n}\n",
"",
);

    // Test that we don't insert duplicated rules when source code is processed
    // twice. This matches the behavior of the popular "autoprefixer" tool.
    expect_printed_with_all_prefixes(
"a { before: value; -webkit-text-size-adjust: 1; -ms-text-size-adjust: 2; text-size-adjust: 3; after: value }",
"a {\n  before: value;\n  -webkit-text-size-adjust: 1;\n  -ms-text-size-adjust: 2;\n  text-size-adjust: 3;\n  after: value;\n}\n",
"",
);
    expect_printed_with_all_prefixes(
"a { before: value; -webkit-text-size-adjust: 1; text-size-adjust: 3; after: value }",
"a {\n  before: value;\n  -webkit-text-size-adjust: 1;\n  -ms-text-size-adjust: 3;\n  text-size-adjust: 3;\n  after: value;\n}\n",
"",
);
    expect_printed_with_all_prefixes(
"a { before: value; -ms-text-size-adjust: 2; text-size-adjust: 3; after: value }",
"a {\n  before: value;\n  -ms-text-size-adjust: 2;\n  -webkit-text-size-adjust: 3;\n  text-size-adjust: 3;\n  after: value;\n}\n",
"",
);
    expect_printed_with_all_prefixes(
        "a { width: -webkit-fill-available; width: stretch }",
        "a {\n  width: -webkit-fill-available;\n  width: stretch;\n}\n",
        "",
    );
}

#[test]
fn nth_child() {
    for nth in ["nth-child", "nth-last-child"] {
        expect_printed(
            &format!(":{nth}(x) {{}}"),
            &format!(":{nth}(x) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"x\"\n",
        );
        expect_printed(
            &format!(":{nth}(1e2) {{}}"),
            &format!(":{nth}(1e2) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"1e2\"\n",
        );
        expect_printed(
            &format!(":{nth}(-n-) {{}}"),
            &format!(":{nth}(-n-) {{\n}}\n"),
            "<stdin>: WARNING: Expected number but found \")\"\n",
        );
        expect_printed(
            &format!(":{nth}(-nn) {{}}"),
            &format!(":{nth}(-nn) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"-nn\"\n",
        );
        expect_printed(
            &format!(":{nth}(-n-n) {{}}"),
            &format!(":{nth}(-n-n) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"-n-n\"\n",
        );
        expect_printed(
            &format!(":{nth}(-2n-) {{}}"),
            &format!(":{nth}(-2n-) {{\n}}\n"),
            "<stdin>: WARNING: Expected number but found \")\"\n",
        );
        expect_printed(
            &format!(":{nth}(-2n-2n) {{}}"),
            &format!(":{nth}(-2n-2n) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"-2n-2n\"\n",
        );
        expect_printed(
            &format!(":{nth}(+) {{}}"),
            &format!(":{nth}(+) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \")\"\n",
        );
        expect_printed(
            &format!(":{nth}(-) {{}}"),
            &format!(":{nth}(-) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"-\"\n",
        );
        expect_printed(
            &format!(":{nth}(+ 2) {{}}"),
            &format!(":{nth}(+ 2) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected whitespace\n",
        );
        expect_printed(
            &format!(":{nth}(- 2) {{}}"),
            &format!(":{nth}(- 2) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"-\"\n",
        );

        expect_printed(&format!(":{nth}(0) {{}}"), &format!(":{nth}(0) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(0 ) {{}}"), &format!(":{nth}(0) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( 0) {{}}"), &format!(":{nth}(0) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(00) {{}}"), &format!(":{nth}(0) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(01) {{}}"), &format!(":{nth}(1) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(0n) {{}}"), &format!(":{nth}(0n) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(n) {{}}"), &format!(":{nth}(n) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(-n) {{}}"), &format!(":{nth}(-n) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(1n) {{}}"), &format!(":{nth}(n) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(-1n) {{}}"), &format!(":{nth}(-n) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n) {{}}"), &format!(":{nth}(2n) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(-2n) {{}}"), &format!(":{nth}(-2n) {{\n}}\n"), "");

        expect_printed(&format!(":{nth}(odd) {{}}"), &format!(":{nth}(odd) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(odd ) {{}}"), &format!(":{nth}(odd) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( odd) {{}}"), &format!(":{nth}(odd) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(even) {{}}"), &format!(":{nth}(even) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(even ) {{}}"), &format!(":{nth}(even) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( even) {{}}"), &format!(":{nth}(even) {{\n}}\n"), "");

        expect_printed(&format!(":{nth}(n+3) {{}}"), &format!(":{nth}(n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(n-3) {{}}"), &format!(":{nth}(n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(n +3) {{}}"), &format!(":{nth}(n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(n -3) {{}}"), &format!(":{nth}(n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(n+ 3) {{}}"), &format!(":{nth}(n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(n- 3) {{}}"), &format!(":{nth}(n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( n + 3 ) {{}}"), &format!(":{nth}(n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( n - 3 ) {{}}"), &format!(":{nth}(n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(+n+3) {{}}"), &format!(":{nth}(n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(+n-3) {{}}"), &format!(":{nth}(n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(-n+3) {{}}"), &format!(":{nth}(-n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(-n-3) {{}}"), &format!(":{nth}(-n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( +n + 3 ) {{}}"), &format!(":{nth}(n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( +n - 3 ) {{}}"), &format!(":{nth}(n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( -n + 3 ) {{}}"), &format!(":{nth}(-n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( -n - 3 ) {{}}"), &format!(":{nth}(-n-3) {{\n}}\n"), "");

        expect_printed(&format!(":{nth}(2n+3) {{}}"), &format!(":{nth}(2n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n-3) {{}}"), &format!(":{nth}(2n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n +3) {{}}"), &format!(":{nth}(2n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n -3) {{}}"), &format!(":{nth}(2n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n+ 3) {{}}"), &format!(":{nth}(2n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n- 3) {{}}"), &format!(":{nth}(2n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( 2n + 3 ) {{}}"), &format!(":{nth}(2n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( 2n - 3 ) {{}}"), &format!(":{nth}(2n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(+2n+3) {{}}"), &format!(":{nth}(2n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(+2n-3) {{}}"), &format!(":{nth}(2n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(-2n+3) {{}}"), &format!(":{nth}(-2n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(-2n-3) {{}}"), &format!(":{nth}(-2n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( +2n + 3 ) {{}}"), &format!(":{nth}(2n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( +2n - 3 ) {{}}"), &format!(":{nth}(2n-3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( -2n + 3 ) {{}}"), &format!(":{nth}(-2n+3) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}( -2n - 3 ) {{}}"), &format!(":{nth}(-2n-3) {{\n}}\n"), "");

        expect_printed(
            &format!(":{nth}(2n of + .foo) {{}}"),
            &format!(":{nth}(2n of + .foo) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"+\"\n",
        );
        expect_printed(
            &format!(":{nth}(2n of .foo, ~.bar) {{}}"),
            &format!(":{nth}(2n of .foo, ~.bar) {{\n}}\n"),
            "<stdin>: WARNING: Unexpected \"~\"\n",
        );
        expect_printed(&format!(":{nth}(2n of .foo) {{}}"), &format!(":{nth}(2n of .foo) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n of.foo+.bar) {{}}"), &format!(":{nth}(2n of .foo + .bar) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n of[href]) {{}}"), &format!(":{nth}(2n of [href]) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n of.foo,.bar) {{}}"), &format!(":{nth}(2n of .foo, .bar) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n of .foo, .bar) {{}}"), &format!(":{nth}(2n of .foo, .bar) {{\n}}\n"), "");
        expect_printed(&format!(":{nth}(2n of .foo , .bar ) {{}}"), &format!(":{nth}(2n of .foo, .bar) {{\n}}\n"), "");

        expect_printed_minify(
            &format!(":{nth}(2n of [foo] , [bar] ) {{}}"),
            &format!(":{nth}(2n of[foo],[bar]){{}}"),
            "",
        );
        expect_printed_minify(&format!(":{nth}(2n of .foo , .bar ) {{}}"), &format!(":{nth}(2n of.foo,.bar){{}}"), "");
        expect_printed_minify(&format!(":{nth}(2n of #foo , #bar ) {{}}"), &format!(":{nth}(2n of#foo,#bar){{}}"), "");
        expect_printed_minify(&format!(":{nth}(2n of :foo , :bar ) {{}}"), &format!(":{nth}(2n of:foo,:bar){{}}"), "");
        expect_printed_minify(&format!(":{nth}(2n of div , span ) {{}}"), &format!(":{nth}(2n of div,span){{}}"), "");

        expect_printed_mangle(
            &format!(":{nth}(even) {{ color: red }}"),
            &format!(":{nth}(2n) {{\n  color: red;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!(":{nth}(2n+1) {{ color: red }}"),
            &format!(":{nth}(odd) {{\n  color: red;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!(":{nth}(0n) {{ color: red }}"),
            &format!(":{nth}(0) {{\n  color: red;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!(":{nth}(0n+0) {{ color: red }}"),
            &format!(":{nth}(0) {{\n  color: red;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!(":{nth}(1n+0) {{ color: red }}"),
            &format!(":{nth}(n) {{\n  color: red;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!(":{nth}(0n-2) {{ color: red }}"),
            &format!(":{nth}(-2) {{\n  color: red;\n}}\n"),
            "",
        );
        expect_printed_mangle(
            &format!(":{nth}(0n+2) {{ color: red }}"),
            &format!(":{nth}(2) {{\n  color: red;\n}}\n"),
            "",
        );
    }

    for nth in ["nth-of-type", "nth-last-of-type"] {
        expect_printed(
            &format!(":{nth}(2n of .foo) {{}}"),
            &format!(":{nth}(2n of .foo) {{\n}}\n"),
            "<stdin>: WARNING: Expected \")\" to go with \"(\"\n<stdin>: NOTE: The unbalanced \"(\" is here:\n",
        );
        expect_printed(&format!(":{nth}(+2n + 1) {{}}"), &format!(":{nth}(2n+1) {{\n}}\n"), "");
    }
}

#[test]
fn composes() {
    expect_printed(".foo { composes: bar; color: red }", ".foo {\n  composes: bar;\n  color: red;\n}\n", "");
    expect_printed(".foo .bar { composes: bar; color: red }", ".foo .bar {\n  composes: bar;\n  color: red;\n}\n", "");
    expect_printed(
        ".foo, .bar { composes: bar; color: red }",
        ".foo,\n.bar {\n  composes: bar;\n  color: red;\n}\n",
        "",
    );
    expect_printed_local(".foo { composes: bar; color: red }", ".foo {\n  color: red;\n}\n", "");
    expect_printed_local(".foo { composes: bar baz; color: red }", ".foo {\n  color: red;\n}\n", "");
    expect_printed_local(".foo { composes: bar from global; color: red }", ".foo {\n  color: red;\n}\n", "");
    expect_printed_local(".foo { composes: bar from \"file.css\"; color: red }", ".foo {\n  color: red;\n}\n", "");
    expect_printed_local(".foo { composes: bar from url(file.css); color: red }", ".foo {\n  color: red;\n}\n", "");
    expect_printed_local(".foo { & { composes: bar; color: red } }", ".foo {\n  & {\n    color: red;\n  }\n}\n", "");
    expect_printed_local(".foo { :local { composes: bar; color: red } }", ".foo {\n  color: red;\n}\n", "");
    expect_printed_local(".foo { :global { composes: bar; color: red } }", ".foo {\n  color: red;\n}\n", "");

    expect_printed(".foo, .bar { composes: bar from github }", ".foo,\n.bar {\n  composes: bar from github;\n}\n", "");
    expect_printed_local(
        ".foo { composes: bar from github }",
        ".foo {\n}\n",
        "<stdin>: WARNING: \"composes\" declaration uses invalid location \"github\"\n",
    );

    let bad_composes = concat!(
        "<stdin>: WARNING: \"composes\" only works inside single class selectors\n",
        "<stdin>: NOTE: The parent selector is not a single class selector because of the syntax here:\n",
    );
    expect_printed_local("& { composes: bar; color: red }", "& {\n  color: red;\n}\n", bad_composes);
    expect_printed_local(".foo& { composes: bar; color: red }", "&.foo {\n  color: red;\n}\n", bad_composes);
    expect_printed_local(".foo.bar { composes: bar; color: red }", ".foo.bar {\n  color: red;\n}\n", bad_composes);
    expect_printed_local(".foo:hover { composes: bar; color: red }", ".foo:hover {\n  color: red;\n}\n", bad_composes);
    expect_printed_local(".foo[href] { composes: bar; color: red }", ".foo[href] {\n  color: red;\n}\n", bad_composes);
    expect_printed_local(".foo .bar { composes: bar; color: red }", ".foo .bar {\n  color: red;\n}\n", bad_composes);
    expect_printed_local(".foo, div { composes: bar; color: red }", ".foo,\ndiv {\n  color: red;\n}\n", bad_composes);
    expect_printed_local(
        ".foo { .bar { composes: foo; color: red } }",
        ".foo {\n  .bar {\n    color: red;\n  }\n}\n",
        bad_composes,
    );
}
