//! Shared implementation of expectParseErrorCommon and expectPrintedCommon.
//! The two Go packages have different log filters and printer options.

use esbuild_js_parser::{options_from_config, parse};
use logger::{OutputOptions, TerminalInfo};

#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // Each integration test uses a different subset of the Go helpers.
pub enum Flag {
    MinifySyntax,
    MinifyWhitespace,
    AsciiOnly,
    Target(isize),
    Unsupported(compat::JSFeature),
    Ts,
    AssignSemantics,
    ExperimentalDecorators,
    NoAmbiguousLessThan,
    Jsx,
    Preserve,
    AutomaticRuntime,
    Development,
    ImportSource(&'static str),
    SideEffects,
    OmitJsxRuntime,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Check {
    Printed,
    ParseError,
}

fn config<'a>(flags: &[Flag]) -> config::Options<'a> {
    use Flag::*;
    let mut c = config::Options::default();
    for &flag in flags {
        match flag {
            MinifySyntax => c.minify_syntax = true,
            MinifyWhitespace => c.minify_whitespace = true,
            AsciiOnly => c.ascii_only = true,
            Target(version) => {
                let es = compat::Semver { parts: vec![version], ..Default::default() };
                c.unsupported_js_features = compat::unsupported_js_features(&[(compat::ES, es)].into());
            }
            Unsupported(features) => c.unsupported_js_features = features,
            Ts => c.ts.parse = true,
            AssignSemantics => c.ts.config.use_define_for_class_fields = config::False,
            ExperimentalDecorators => c.ts.config.experimental_decorators = config::True,
            NoAmbiguousLessThan => c.ts.no_ambiguous_less_than = true,
            Jsx => c.jsx.parse = true,
            Preserve => c.jsx.preserve = true,
            AutomaticRuntime => c.jsx.automatic_runtime = true,
            Development => c.jsx.development = true,
            ImportSource(name) => c.jsx.import_source = name.into(),
            SideEffects => c.jsx.side_effects = true,
            OmitJsxRuntime => c.omit_jsx_runtime_for_tests = true,
        }
    }
    c
}

pub fn print(tree: &mut js_ast::AST<'_>, options: js_printer::Options<'_>) -> Vec<u8> {
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = std::mem::take(&mut tree.symbols);
    let r = renamer::new_no_op_renamer(&symbols);
    js_printer::print(tree, &symbols, &r, options).js
}

#[track_caller]
pub fn expect(line: u32, check: Check, flags: &[Flag], contents: &str, expected: &str) {
    let context = || format!("{}:{line} {check:?} {flags:?} {contents:?}", super::GO_FILE);
    let mut options = config(flags);
    options.omit_runtime_for_tests = check == Check::Printed && !super::PRINTER;
    let source = test_util::source_for_test(contents);
    let arena = arena::Arena::new();
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let (mut tree, ok) = parse(arena.alloc(), log.clone(), &source, options_from_config(&options));
    let mut text = Vec::new();
    for msg in log.done() {
        let include = match check {
            Check::ParseError => true,
            Check::Printed if super::PRINTER => msg.kind == logger::Error,
            Check::Printed => msg.kind != logger::Warning,
        };
        if include {
            text.extend(msg.to_bytes(&OutputOptions::default(), TerminalInfo::default()));
        }
    }
    if check == Check::ParseError {
        assert_eq!(std::str::from_utf8(&text).unwrap(), expected, "{}", context());
        return;
    }
    assert!(text.is_empty() && ok, "{}\nParse error: {}", context(), String::from_utf8_lossy(&text));
    let js = print(
        &mut tree,
        js_printer::Options {
            ascii_only: options.ascii_only,
            minify_syntax: super::PRINTER && options.minify_syntax,
            minify_whitespace: super::PRINTER && options.minify_whitespace,
            unsupported_features: options.unsupported_js_features,
            ..Default::default()
        },
    );
    assert_eq!(std::str::from_utf8(&js).unwrap(), expected, "{}", context());
}
