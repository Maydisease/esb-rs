//! Port of internal/css_printer/css_printer_test.go.
//! TestStringQuote exercises the private print_quoted method directly in src/tests.rs.

use arena::Arena;
use esbuild_css_printer::{print, Options};
use logger::{new_defer_log, DeferLogNoVerboseOrDebug, OutputOptions, TerminalInfo};
use test_util::{assert_equal_with_diff, source_for_test};

#[track_caller]
fn expect_printed_common(contents: &str, expected: &str, options: Options) {
    let arena = Arena::new();
    let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let mut tree = css_parser::parse(
        arena.alloc(),
        &log,
        &source_for_test(contents),
        css_parser::options_from_config(
            config::LoaderCSS,
            &config::Options { minify_whitespace: options.minify_whitespace, ..Default::default() },
        ),
    );
    let mut text = String::new();
    for msg in log.done() {
        if msg.kind == logger::Error {
            text.push_str(&msg.string(&OutputOptions::default(), TerminalInfo::default()));
        }
    }
    assert_equal_with_diff(&text, "");
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = std::mem::take(&mut tree.symbols);
    let result = print(&tree, &symbols, options);
    assert_equal_with_diff(std::str::from_utf8(&result.css).unwrap(), expected);
}

#[track_caller]
fn expect_printed(contents: &str, expected: &str) {
    expect_printed_common(contents, expected, Options::default());
}

#[track_caller]
fn expect_printed_minify(contents: &str, expected: &str) {
    expect_printed_common(contents, expected, Options { minify_whitespace: true, ..Default::default() });
}

#[track_caller]
fn expect_printed_ascii(contents: &str, expected: &str) {
    expect_printed_common(contents, expected, Options { ascii_only: true, ..Default::default() });
}

#[test]
fn url_quote() {
    expect_printed("* { background: url('foo') }", "* {\n  background: url(foo);\n}\n");
    expect_printed("* { background: url('f o') }", "* {\n  background: url(f\\ o);\n}\n");
    expect_printed("* { background: url('f  o') }", "* {\n  background: url(\"f  o\");\n}\n");
    expect_printed("* { background: url('foo)') }", "* {\n  background: url(foo\\));\n}\n");
    expect_printed("* { background: url('(foo') }", "* {\n  background: url(\\(foo);\n}\n");
    expect_printed("* { background: url('(foo)') }", "* {\n  background: url(\"(foo)\");\n}\n");
    expect_printed("* { background: url('\"foo\"') }", "* {\n  background: url('\"foo\"');\n}\n");
}

#[test]
fn important() {
    expect_printed("a { b: c!important }", "a {\n  b: c !important;\n}\n");
    expect_printed("a { b: c!important; }", "a {\n  b: c !important;\n}\n");
    expect_printed("a { b: c! important }", "a {\n  b: c !important;\n}\n");
    expect_printed("a { b: c! important; }", "a {\n  b: c !important;\n}\n");
    expect_printed("a { b: c ! important }", "a {\n  b: c !important;\n}\n");
    expect_printed("a { b: c ! important; }", "a {\n  b: c !important;\n}\n");
    expect_printed("a { b: c !IMPORTANT; }", "a {\n  b: c !important;\n}\n");
    expect_printed("a { b: c !ImPoRtAnT; }", "a {\n  b: c !important;\n}\n");
    expect_printed_minify("a { b: c !important }", "a{b:c!important}");
}

#[test]
fn selector() {
    expect_printed_minify("a + b c > d ~ e{}", "a+b c>d~e{}");

    expect_printed(":unknown( x (a+b), 'c' ) {}", ":unknown(x (a+b), \"c\") {\n}\n");
    expect_printed(":unknown( x (a-b), 'c' ) {}", ":unknown(x (a-b), \"c\") {\n}\n");
    expect_printed(":unknown( x (a,b), 'c' ) {}", ":unknown(x (a, b), \"c\") {\n}\n");
    expect_printed(":unknown( x ( a + b ), 'c' ) {}", ":unknown(x (a + b), \"c\") {\n}\n");
    expect_printed(":unknown( x ( a - b ), 'c' ) {}", ":unknown(x (a - b), \"c\") {\n}\n");
    expect_printed(":unknown( x ( a , b ), 'c' ) {}", ":unknown(x (a, b), \"c\") {\n}\n");

    expect_printed_minify(":unknown( x (a+b), 'c' ) {}", ":unknown(x (a+b),\"c\"){}");
    expect_printed_minify(":unknown( x (a-b), 'c' ) {}", ":unknown(x (a-b),\"c\"){}");
    expect_printed_minify(":unknown( x (a,b), 'c' ) {}", ":unknown(x (a,b),\"c\"){}");
    expect_printed_minify(":unknown( x ( a + b ), 'c' ) {}", ":unknown(x (a + b),\"c\"){}");
    expect_printed_minify(":unknown( x ( a - b ), 'c' ) {}", ":unknown(x (a - b),\"c\"){}");
    expect_printed_minify(":unknown( x ( a , b ), 'c' ) {}", ":unknown(x (a,b),\"c\"){}");

    // ":foo()" is a parse error, but should ideally still be preserved so they don't accidentally become valid
    expect_printed(":is {}", ":is {\n}\n");
    expect_printed(":is() {}", ":is() {\n}\n");
    expect_printed(":hover {}", ":hover {\n}\n");
    expect_printed(":hover() {}", ":hover() {\n}\n");
    expect_printed_minify(":is {}", ":is{}");
    expect_printed_minify(":is() {}", ":is(){}");
    expect_printed_minify(":hover {}", ":hover{}");
    expect_printed_minify(":hover() {}", ":hover(){}");
}

#[test]
fn nested_selector() {
    expect_printed_minify("a { &b {} }", "a{&b{}}");
    expect_printed_minify("a { & b {} }", "a{& b{}}");
    expect_printed_minify("a { & :b {} }", "a{& :b{}}");
    expect_printed_minify("& a & b & c {}", "& a & b & c{}");
}

#[test]
fn bad_qualified_rules() {
    expect_printed(";", "; {\n}\n");
    expect_printed("$bad: rule;", "$bad: rule; {\n}\n");
    expect_printed("a {}; b {};", "a {\n}\n; b {\n}\n; {\n}\n");
    expect_printed(
        "a { div.major { color: blue } color: red }",
        "a {\n  div.major {\n    color: blue;\n  }\n  color: red;\n}\n",
    );
    expect_printed(
        "a { div:hover { color: blue } color: red }",
        "a {\n  div:hover {\n    color: blue;\n  }\n  color: red;\n}\n",
    );
    expect_printed(
        "a { div:hover { color: blue }; color: red }",
        "a {\n  div:hover {\n    color: blue;\n  }\n  color: red;\n}\n",
    );

    expect_printed("$bad{ color: red }", "$bad {\n  color: red;\n}\n");
    expect_printed("$bad { color: red }", "$bad {\n  color: red;\n}\n");
    expect_printed("$bad foo{ color: red }", "$bad foo {\n  color: red;\n}\n");
    expect_printed("$bad foo { color: red }", "$bad foo {\n  color: red;\n}\n");

    expect_printed_minify("$bad{ color: red }", "$bad{color:red}");
    expect_printed_minify("$bad { color: red }", "$bad{color:red}");
    expect_printed_minify("$bad foo{ color: red }", "$bad foo{color:red}");
    expect_printed_minify("$bad foo { color: red }", "$bad foo{color:red}");
}

#[test]
fn declaration() {
    expect_printed("* { unknown: x (a+b) }", "* {\n  unknown: x (a+b);\n}\n");
    expect_printed("* { unknown: x (a-b) }", "* {\n  unknown: x (a-b);\n}\n");
    expect_printed("* { unknown: x (a,b) }", "* {\n  unknown: x (a, b);\n}\n");
    expect_printed("* { unknown: x ( a + b ) }", "* {\n  unknown: x (a + b);\n}\n");
    expect_printed("* { unknown: x ( a - b ) }", "* {\n  unknown: x (a - b);\n}\n");
    expect_printed("* { unknown: x ( a , b ) }", "* {\n  unknown: x (a, b);\n}\n");

    expect_printed_minify("* { unknown: x (a+b) }", "*{unknown:x (a+b)}");
    expect_printed_minify("* { unknown: x (a-b) }", "*{unknown:x (a-b)}");
    expect_printed_minify("* { unknown: x (a,b) }", "*{unknown:x (a,b)}");
    expect_printed_minify("* { unknown: x ( a + b ) }", "*{unknown:x (a + b)}");
    expect_printed_minify("* { unknown: x ( a - b ) }", "*{unknown:x (a - b)}");
    expect_printed_minify("* { unknown: x ( a , b ) }", "*{unknown:x (a,b)}");

    // Pretty-print long lists in declarations
    expect_printed("a { b: c, d }", "a {\n  b: c, d;\n}\n");
    expect_printed("a { b: c, (d, e) }", "a {\n  b: c, (d, e);\n}\n");
    expect_printed("a { b: c, d, e }", "a {\n  b:\n    c,\n    d,\n    e;\n}\n");
    expect_printed("a { b: c, (d, e), f }", "a {\n  b:\n    c,\n    (d, e),\n    f;\n}\n");

    expect_printed_minify("a { b: c, d }", "a{b:c,d}");
    expect_printed_minify("a { b: c, (d, e) }", "a{b:c,(d,e)}");
    expect_printed_minify("a { b: c, d, e }", "a{b:c,d,e}");
    expect_printed_minify("a { b: c, (d, e), f }", "a{b:c,(d,e),f}");
}

#[test]
fn verbatim_whitespace() {
    expect_printed("*{--x:}", "* {\n  --x:;\n}\n");
    expect_printed("*{--x: }", "* {\n  --x: ;\n}\n");
    expect_printed("* { --x:; }", "* {\n  --x:;\n}\n");
    expect_printed("* { --x: ; }", "* {\n  --x: ;\n}\n");

    expect_printed_minify("*{--x:}", "*{--x:}");
    expect_printed_minify("*{--x: }", "*{--x: }");
    expect_printed_minify("* { --x:; }", "*{--x:}");
    expect_printed_minify("* { --x: ; }", "*{--x: }");

    expect_printed("*{--x:!important}", "* {\n  --x:!important;\n}\n");
    expect_printed("*{--x: !important}", "* {\n  --x: !important;\n}\n");
    expect_printed("*{ --x:!important }", "* {\n  --x:!important;\n}\n");
    expect_printed("*{ --x: !important }", "* {\n  --x: !important;\n}\n");
    expect_printed("* { --x:!important; }", "* {\n  --x:!important;\n}\n");
    expect_printed("* { --x: !important; }", "* {\n  --x: !important;\n}\n");
    expect_printed("* { --x:! important ; }", "* {\n  --x:!important;\n}\n");
    expect_printed("* { --x: ! important ; }", "* {\n  --x: !important;\n}\n");

    expect_printed_minify("*{--x:!important}", "*{--x:!important}");
    expect_printed_minify("*{--x: !important}", "*{--x: !important}");
    expect_printed_minify("*{ --x:!important }", "*{--x:!important}");
    expect_printed_minify("*{ --x: !important }", "*{--x: !important}");
    expect_printed_minify("* { --x:!important; }", "*{--x:!important}");
    expect_printed_minify("* { --x: !important; }", "*{--x: !important}");
    expect_printed_minify("* { --x:! important ; }", "*{--x:!important}");
    expect_printed_minify("* { --x: ! important ; }", "*{--x: !important}");

    expect_printed("* { --x:y; }", "* {\n  --x:y;\n}\n");
    expect_printed("* { --x: y; }", "* {\n  --x: y;\n}\n");
    expect_printed("* { --x:y ; }", "* {\n  --x:y ;\n}\n");
    expect_printed("* { --x:y, ; }", "* {\n  --x:y, ;\n}\n");
    expect_printed("* { --x: var(y,); }", "* {\n  --x: var(y,);\n}\n");
    expect_printed("* { --x: var(y, ); }", "* {\n  --x: var(y, );\n}\n");

    expect_printed_minify("* { --x:y; }", "*{--x:y}");
    expect_printed_minify("* { --x: y; }", "*{--x: y}");
    expect_printed_minify("* { --x:y ; }", "*{--x:y }");
    expect_printed_minify("* { --x:y, ; }", "*{--x:y, }");
    expect_printed_minify("* { --x: var(y,); }", "*{--x: var(y,)}");
    expect_printed_minify("* { --x: var(y, ); }", "*{--x: var(y, )}");

    expect_printed("* { --x:(y); }", "* {\n  --x:(y);\n}\n");
    expect_printed("* { --x:(y) ; }", "* {\n  --x:(y) ;\n}\n");
    expect_printed("* { --x: (y); }", "* {\n  --x: (y);\n}\n");
    expect_printed("* { --x:(y ); }", "* {\n  --x:(y );\n}\n");
    expect_printed("* { --x:( y); }", "* {\n  --x:( y);\n}\n");

    expect_printed_minify("* { --x:(y); }", "*{--x:(y)}");
    expect_printed_minify("* { --x:(y) ; }", "*{--x:(y) }");
    expect_printed_minify("* { --x: (y); }", "*{--x: (y)}");
    expect_printed_minify("* { --x:(y ); }", "*{--x:(y )}");
    expect_printed_minify("* { --x:( y); }", "*{--x:( y)}");

    expect_printed("* { --x:f(y); }", "* {\n  --x:f(y);\n}\n");
    expect_printed("* { --x:f(y) ; }", "* {\n  --x:f(y) ;\n}\n");
    expect_printed("* { --x: f(y); }", "* {\n  --x: f(y);\n}\n");
    expect_printed("* { --x:f(y ); }", "* {\n  --x:f(y );\n}\n");
    expect_printed("* { --x:f( y); }", "* {\n  --x:f( y);\n}\n");

    expect_printed_minify("* { --x:f(y); }", "*{--x:f(y)}");
    expect_printed_minify("* { --x:f(y) ; }", "*{--x:f(y) }");
    expect_printed_minify("* { --x: f(y); }", "*{--x: f(y)}");
    expect_printed_minify("* { --x:f(y ); }", "*{--x:f(y )}");
    expect_printed_minify("* { --x:f( y); }", "*{--x:f( y)}");

    expect_printed("* { --x:[y]; }", "* {\n  --x:[y];\n}\n");
    expect_printed("* { --x:[y] ; }", "* {\n  --x:[y] ;\n}\n");
    expect_printed("* { --x: [y]; }", "* {\n  --x: [y];\n}\n");
    expect_printed("* { --x:[y ]; }", "* {\n  --x:[y ];\n}\n");
    expect_printed("* { --x:[ y]; }", "* {\n  --x:[ y];\n}\n");

    expect_printed_minify("* { --x:[y]; }", "*{--x:[y]}");
    expect_printed_minify("* { --x:[y] ; }", "*{--x:[y] }");
    expect_printed_minify("* { --x: [y]; }", "*{--x: [y]}");
    expect_printed_minify("* { --x:[y ]; }", "*{--x:[y ]}");
    expect_printed_minify("* { --x:[ y]; }", "*{--x:[ y]}");

    // These cases temporarily behaved like qualified rules, but now they're back to being declarations
    expect_printed("* { --x:{y}; }", "* {\n  --x:{y};\n}\n");
    expect_printed("* { --x:{y} ; }", "* {\n  --x:{y} ;\n}\n");
    expect_printed("* { --x: {y}; }", "* {\n  --x: {y};\n}\n");
    expect_printed("* { --x:{y }; }", "* {\n  --x:{y };\n}\n");
    expect_printed("* { --x:{ y}; }", "* {\n  --x:{ y};\n}\n");

    // These cases temporarily behaved like qualified rules, but now they're back to being declarations
    expect_printed_minify("* { --x:{y}; }", "*{--x:{y}}");
    expect_printed_minify("* { --x:{y} ; }", "*{--x:{y} }");
    expect_printed_minify("* { --x: {y}; }", "*{--x: {y}}");
    expect_printed_minify("* { --x:{y }; }", "*{--x:{y }}");
    expect_printed_minify("* { --x:{ y}; }", "*{--x:{ y}}");

    expect_printed_minify("@supports ( --x : y , z ) { a { color: red; } }", "@supports ( --x : y , z ){a{color:red}}");
    expect_printed_minify("@supports ( --x : ) { a { color: red; } }", "@supports ( --x : ){a{color:red}}");
    expect_printed_minify("@supports (--x: ) { a { color: red; } }", "@supports (--x: ){a{color:red}}");
    expect_printed_minify("@supports ( --x y , z ) { a { color: red; } }", "@supports (--x y,z){a{color:red}}");
    expect_printed_minify("@supports ( --x ) { a { color: red; } }", "@supports (--x){a{color:red}}");
    expect_printed_minify("@supports ( ) { a { color: red; } }", "@supports (){a{color:red}}");
    expect_printed_minify("@supports ( . --x : y , z ) { a { color: red; } }", "@supports (. --x : y,z){a{color:red}}");
}

#[test]
fn at_rule() {
    expect_printed_minify("@unknown;", "@unknown;");
    expect_printed_minify("@unknown x;", "@unknown x;");
    expect_printed_minify("@unknown{}", "@unknown{}");
    expect_printed_minify("@unknown{\na: b;\nc: d;\n}", "@unknown{a: b; c: d;}");

    expect_printed("@unknown x{}", "@unknown x {}\n");
    expect_printed("@unknown x {}", "@unknown x {}\n");
    expect_printed_minify("@unknown x{}", "@unknown x{}");
    expect_printed_minify("@unknown x {}", "@unknown x{}");

    expect_printed("@unknown x ( a + b ) ;", "@unknown x (a + b);\n");
    expect_printed("@unknown x ( a - b ) ;", "@unknown x (a - b);\n");
    expect_printed("@unknown x ( a , b ) ;", "@unknown x (a, b);\n");
    expect_printed_minify("@unknown x ( a + b ) ;", "@unknown x (a + b);");
    expect_printed_minify("@unknown x ( a - b ) ;", "@unknown x (a - b);");
    expect_printed_minify("@unknown x ( a , b ) ;", "@unknown x (a,b);");
}

#[test]
fn at_charset() {
    expect_printed("@charset \"UTF-8\";", "@charset \"UTF-8\";\n");
    expect_printed_minify("@charset \"UTF-8\";", "@charset \"UTF-8\";");
}

#[test]
fn at_import() {
    expect_printed("@import\"foo.css\";", "@import \"foo.css\";\n");
    expect_printed("@import \"foo.css\";", "@import \"foo.css\";\n");
    expect_printed("@import url(foo.css);", "@import \"foo.css\";\n");
    expect_printed("@import url(\"foo.css\");", "@import \"foo.css\";\n");
    expect_printed("@import url(\"foo.css\") (a < 1);", "@import \"foo.css\" (a < 1);\n");
    expect_printed("@import url(\"foo.css\") supports(foo) (a < 1);", "@import \"foo.css\" supports(foo) (a < 1);\n");
    expect_printed("@import url(\"foo.css\") layer;", "@import \"foo.css\" layer;\n");
    expect_printed("@import url(\"foo.css\") layer (a < 1);", "@import \"foo.css\" layer (a < 1);\n");
    expect_printed("@import url(\"foo.css\") layer supports(foo);", "@import \"foo.css\" layer supports(foo);\n");
    expect_printed(
        "@import url(\"foo.css\") layer supports(foo) (a < 1);",
        "@import \"foo.css\" layer supports(foo) (a < 1);\n",
    );

    expect_printed_minify("@import\"foo.css\";", "@import\"foo.css\";");
    expect_printed_minify("@import \"foo.css\";", "@import\"foo.css\";");
    expect_printed_minify("@import url(foo.css);", "@import\"foo.css\";");
    expect_printed_minify("@import url(\"foo.css\");", "@import\"foo.css\";");
    expect_printed_minify("@import url(\"foo.css\") (a < 1);", "@import\"foo.css\"(a<1);");
    expect_printed_minify("@import url(\"foo.css\") supports(foo) (a < 1);", "@import\"foo.css\"supports(foo) (a<1);");
    expect_printed_minify("@import url(\"foo.css\") layer;", "@import\"foo.css\"layer;");
    expect_printed_minify("@import url(\"foo.css\") layer (a < 1);", "@import\"foo.css\"layer (a<1);");
    expect_printed_minify("@import url(\"foo.css\") layer supports(foo);", "@import\"foo.css\"layer supports(foo);");
    expect_printed_minify(
        "@import url(\"foo.css\") layer supports(foo) (a < 1);",
        "@import\"foo.css\"layer supports(foo) (a<1);",
    );
}

#[test]
fn at_keyframes() {
    expect_printed_minify(
        "@keyframes name { 0%, 50% { color: red } 25%, 75% { color: blue } }",
        "@keyframes name{0%,50%{color:red}25%,75%{color:blue}}",
    );
    expect_printed_minify(
        "@keyframes name { from { color: red } to { color: blue } }",
        "@keyframes name{from{color:red}to{color:blue}}",
    );
}

#[test]
fn at_media() {
    expect_printed("@media screen { div { color: red } }", "@media screen {\n  div {\n    color: red;\n  }\n}\n");
    expect_printed("@media screen{div{color:red}}", "@media screen {\n  div {\n    color: red;\n  }\n}\n");
    expect_printed_minify("@media screen { div { color: red } }", "@media screen{div{color:red}}");
    expect_printed_minify("@media screen{div{color:red}}", "@media screen{div{color:red}}");

    expect_printed_minify("@media (a) {div{color:red}}", "@media(a){div{color:red}}");
    expect_printed_minify("@media (a) or (b) {div{color:red}}", "@media(a)or (b){div{color:red}}");
    expect_printed_minify("@media (a) and (b) {div{color:red}}", "@media(a)and (b){div{color:red}}");
    expect_printed_minify("@media not a {div{color:red}}", "@media not a{div{color:red}}");
    expect_printed_minify(
        "@media not a and (b) and (c) {div{color:red}}",
        "@media not a and (b)and (c){div{color:red}}",
    );
    expect_printed_minify("@media not (a) {div{color:red}}", "@media not (a){div{color:red}}");
    expect_printed_minify("@media not ( (a) or (b) ) {div{color:red}}", "@media not ((a)or (b)){div{color:red}}");
    expect_printed_minify("@media not ( (a) and (b) ) {div{color:red}}", "@media not ((a)and (b)){div{color:red}}");

    expect_printed_minify("@media (width < 2px) {div{color:red}}", "@media(width<2px){div{color:red}}");
    expect_printed_minify("@media (1px < width) {div{color:red}}", "@media(1px<width){div{color:red}}");
    expect_printed_minify("@media (1px < width < 2px) {div{color:red}}", "@media(1px<width<2px){div{color:red}}");
    expect_printed_minify("@media junk(1, 2, 3) {div{color:red}}", "@media junk(1,2,3){div{color:red}}");
}

#[test]
fn at_scope() {
    expect_printed("@scope { div { color: red } }", "@scope {\n  div {\n    color: red;\n  }\n}\n");
    expect_printed(
        "@scope (a, .b) to (c > *) { div { color: red } }",
        "@scope (a, .b) to (c > *) {\n  div {\n    color: red;\n  }\n}\n",
    );

    expect_printed_minify("@scope { div { color: red } }", "@scope{div{color:red}}");
    expect_printed_minify("@scope (a, .b) to (c > *) { div { color: red } }", "@scope(a,.b)to (c>*){div{color:red}}");
}

#[test]
fn at_font_face() {
    expect_printed(
        "@font-face { font-family: 'Open Sans'; src: url('OpenSans.woff') format('woff') }",
        "@font-face {\n  font-family: \"Open Sans\";\n  src: url(OpenSans.woff) format(\"woff\");\n}\n",
    );
    expect_printed_minify(
        "@font-face { font-family: 'Open Sans'; src: url('OpenSans.woff') format('woff') }",
        "@font-face{font-family:\"Open Sans\";src:url(OpenSans.woff) format(\"woff\")}",
    );
}

#[test]
fn at_page() {
    expect_printed("@page { margin: 1cm }", "@page {\n  margin: 1cm;\n}\n");
    expect_printed("@page :first { margin: 1cm }", "@page :first {\n  margin: 1cm;\n}\n");
    expect_printed_minify("@page { margin: 1cm }", "@page{margin:1cm}");
    expect_printed_minify("@page :first { margin: 1cm }", "@page :first{margin:1cm}");
}

#[test]
fn ms_grid_columns_whitespace() {
    // Must not insert a space between the "]" and the "("
    expect_printed("div { -ms-grid-columns: (1fr)[3] }", "div {\n  -ms-grid-columns: (1fr)[3];\n}\n");
    expect_printed("div { -ms-grid-columns: 1fr (20px 1fr)[3] }", "div {\n  -ms-grid-columns: 1fr (20px 1fr)[3];\n}\n");
    expect_printed_minify("div { -ms-grid-columns: (1fr)[3] }", "div{-ms-grid-columns:(1fr)[3]}");
    expect_printed_minify("div { -ms-grid-columns: 1fr (20px 1fr)[3] }", "div{-ms-grid-columns:1fr (20px 1fr)[3]}");
}

#[test]
fn ascii() {
    expect_printed_ascii("* { background: url(🐈) }", "* {\n  background: url(\\1f408);\n}\n");
    expect_printed_ascii("* { background: url(🐈6) }", "* {\n  background: url(\\1f408 6);\n}\n");
    expect_printed_ascii("* { background: url('🐈') }", "* {\n  background: url(\\1f408);\n}\n");
    expect_printed_ascii("* { background: url('🐈6') }", "* {\n  background: url(\\1f408 6);\n}\n");
    expect_printed_ascii("* { background: url('(🐈)') }", "* {\n  background: url(\"(\\1f408)\");\n}\n");
    expect_printed_ascii("* { background: url('(🐈6)') }", "* {\n  background: url(\"(\\1f408 6)\");\n}\n");

    expect_printed_ascii("div { 🐈: 🐈('🐈') }", "div {\n  \\1f408: \\1f408(\"\\1f408\");\n}\n");
    expect_printed_ascii("div { 🐈 : 🐈 ('🐈 ') }", "div {\n  \\1f408: \\1f408  (\"\\1f408  \");\n}\n");
    expect_printed_ascii("div { 🐈6: 🐈6('🐈6') }", "div {\n  \\1f408 6: \\1f408 6(\"\\1f408 6\");\n}\n");

    expect_printed_ascii("@🐈;", "@\\1f408;\n");
    expect_printed_ascii("@🐈 {}", "@\\1f408 {}\n");
    expect_printed_ascii("@🐈 x {}", "@\\1f408  x {}\n");

    expect_printed_ascii("#🐈#x {}", "#\\1f408#x {\n}\n");
    expect_printed_ascii("#🐈 #x {}", "#\\1f408  #x {\n}\n");
    expect_printed_ascii("#🐈::x {}", "#\\1f408::x {\n}\n");
    expect_printed_ascii("#🐈 ::x {}", "#\\1f408  ::x {\n}\n");

    expect_printed_ascii(".🐈.x {}", ".\\1f408.x {\n}\n");
    expect_printed_ascii(".🐈 .x {}", ".\\1f408  .x {\n}\n");
    expect_printed_ascii(".🐈::x {}", ".\\1f408::x {\n}\n");
    expect_printed_ascii(".🐈 ::x {}", ".\\1f408  ::x {\n}\n");

    expect_printed_ascii("🐈|🐈.x {}", "\\1f408|\\1f408.x {\n}\n");
    expect_printed_ascii("🐈|🐈 .x {}", "\\1f408|\\1f408  .x {\n}\n");
    expect_printed_ascii("🐈|🐈::x {}", "\\1f408|\\1f408::x {\n}\n");
    expect_printed_ascii("🐈|🐈 ::x {}", "\\1f408|\\1f408  ::x {\n}\n");

    expect_printed_ascii("::🐈:x {}", "::\\1f408:x {\n}\n");
    expect_printed_ascii("::🐈 :x {}", "::\\1f408  :x {\n}\n");

    expect_printed_ascii("[🐈] {}", "[\\1f408] {\n}\n");
    expect_printed_ascii("[🐈=🐈] {}", "[\\1f408=\\1f408] {\n}\n");
    expect_printed_ascii("[🐈|🐈=🐈] {}", "[\\1f408|\\1f408=\\1f408] {\n}\n");

    // A space must be consumed after an escaped code point even with six digits
    expect_printed_ascii(
        ".\\10FFF abc:after { content: '\\10FFF abc' }",
        ".\\10fff abc:after {\n  content: \"\\10fff abc\";\n}\n",
    );
    expect_printed_ascii(
        ".\u{10fff}abc:after { content: '\u{10fff}abc' }",
        ".\\10fff abc:after {\n  content: \"\\10fff abc\";\n}\n",
    );
    expect_printed_ascii(
        ".\\10FFFFabc:after { content: '\\10FFFFabc' }",
        ".\\10ffffabc:after {\n  content: \"\\10ffffabc\";\n}\n",
    );
    expect_printed_ascii(
        ".\\10FFFF abc:after { content: '\\10FFFF abc' }",
        ".\\10ffffabc:after {\n  content: \"\\10ffffabc\";\n}\n",
    );
    expect_printed_ascii(
        ".\u{10ffff}abc:after { content: '\u{10ffff}abc' }",
        ".\\10ffffabc:after {\n  content: \"\\10ffffabc\";\n}\n",
    );

    // This character should always be escaped
    expect_printed(".\\FEFF:after { content: '\u{feff}' }", ".\\feff:after {\n  content: \"\\feff\";\n}\n");
}
