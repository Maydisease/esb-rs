//! Tests for namespace import property accesses whose keys contain lone surrogates
//! (non-UTF-8 bytes after UTF-16 to Go-string conversion).

use fs::MockKind::MockUnix;
use std::sync::Arc;

fn bundle_and_log(
    files: &[(&str, &[u8])],
    entry: &str,
    mut options: config::Options<'static>,
) -> (String, String, String) {
    if options.extension_order.is_empty() {
        options.extension_order = [".tsx", ".ts", ".jsx", ".js", ".css", ".json"].map(String::from).into();
    }
    if options.mode == config::ModeBundle {
        options.tree_shaking = true;
        if options.output_format == config::FormatPreserve {
            options.output_format = config::FormatESModule;
        }
    }
    options.abs_output_file = "/out.js".into();
    options.abs_output_dir = "/".into();
    options.omit_runtime_for_tests = true;

    let entry_points = vec![bundler::EntryPoint { input_path: entry.as_bytes().to_vec(), ..Default::default() }];
    let caches = Arc::new(cache::make_cache_set());
    let mock_fs = fs::mock_fs(files.iter().copied(), MockUnix, b"/");
    let mut timer = helpers::Timer::default();

    let scan_log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, Default::default());
    let bundle =
        bundler::scan_bundle(config::BuildCall, scan_log.clone(), mock_fs, caches, &entry_points, options, &mut timer);
    let scan_msgs: String = scan_log
        .done()
        .iter()
        .map(|m| m.string(&logger::OutputOptions::default(), logger::TerminalInfo::default()))
        .collect();

    let compile_log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, Default::default());
    let (results, _) = bundle.compile(compile_log.clone(), &mut timer, None, &mut linker::link_bundle);
    let compile_msgs: String = compile_log
        .done()
        .iter()
        .map(|m| m.string(&logger::OutputOptions::default(), logger::TerminalInfo::default()))
        .collect();

    assert_eq!(results.len(), 1);
    let code = String::from_utf8(results[0].contents.clone()).unwrap();
    (code, scan_msgs, compile_msgs)
}

#[test]
fn non_utf8_namespace_import_pass_through() {
    let files = [("/entry.js", br#"import * as ns from "./x.js"; console.log(ns["\uD800"]);"#.as_slice())];
    let opts = config::Options { mode: config::ModePassThrough, ..Default::default() };
    let (code, scan, compile) = bundle_and_log(&files, "/entry.js", opts);
    assert_eq!(scan, "");
    assert_eq!(compile, "");
    assert_eq!(code, "import * as ns from \"./x.js\";\nconsole.log(ns[\"\\uD800\"]);\n");
}

#[test]
fn non_utf8_namespace_import_bundle_commonjs() {
    let files = [
        ("/entry.js", br#"import * as ns from "./cjs.js"; console.log(ns["\uD800"]);"#.as_slice()),
        ("/cjs.js", br#"module.exports = { "\uD800": 1 };"#.as_slice()),
    ];
    let opts = config::Options {
        mode: config::ModeBundle,
        output_format: config::FormatESModule,
        ascii_only: true,
        ..Default::default()
    };
    let (code, scan, compile) = bundle_and_log(&files, "/entry.js", opts);
    assert_eq!(scan, "");
    assert_eq!(compile, "");
    assert_eq!(
        code,
        "// cjs.js\n\
         var require_cjs = __commonJS({\n\
         \x20 \"cjs.js\"(exports, module) {\n\
         \x20   module.exports = { \"\\uD800\": 1 };\n\
         \x20 }\n\
         });\n\
         \n\
         // entry.js\n\
         var ns = __toESM(require_cjs());\n\
         console.log(ns[\"\\uFFFD\\uFFFD\\uFFFD\"]);\n"
    );

    let opts = config::Options {
        mode: config::ModeBundle,
        output_format: config::FormatESModule,
        ascii_only: false,
        ..Default::default()
    };
    let (code, scan, compile) = bundle_and_log(&files, "/entry.js", opts);
    assert_eq!(scan, "");
    assert_eq!(compile, "");
    assert_eq!(
        code,
        "// cjs.js\n\
         var require_cjs = __commonJS({\n\
         \x20 \"cjs.js\"(exports, module) {\n\
         \x20   module.exports = { \"\\uD800\": 1 };\n\
         \x20 }\n\
         });\n\
         \n\
         // entry.js\n\
         var ns = __toESM(require_cjs());\n\
         console.log(ns[\"\u{FFFD}\u{FFFD}\u{FFFD}\"]);\n"
    );
}

#[test]
fn non_utf8_namespace_import_bundle_external_cjs() {
    let files = [("/entry.js", br#"import * as ns from "./x.js"; console.log(ns["\uD800"]);"#.as_slice())];
    let mut opts = config::Options {
        mode: config::ModeBundle,
        output_format: config::FormatCommonJS,
        ascii_only: true,
        ..Default::default()
    };
    opts.external_settings.pre_resolve.exact.insert("./x.js".into(), true);
    let (code, scan, compile) = bundle_and_log(&files, "/entry.js", opts);
    assert_eq!(scan, "");
    assert_eq!(compile, "");
    assert_eq!(
        code,
        "// entry.js\n\
         var ns = __toESM(require(\"./x.js\"));\n\
         console.log(ns[\"\\uFFFD\\uFFFD\\uFFFD\"]);\n"
    );
}

#[test]
fn non_utf8_namespace_import_json_assertion_warning() {
    let files = [
        (
            "/entry.js",
            br#"import * as ns from "./data.json" assert { type: "json" };
console.log(ns["\uD800"]);
"#
            .as_slice(),
        ),
        ("/data.json", br#"{"a": 1}"#.as_slice()),
    ];
    let opts =
        config::Options { mode: config::ModeBundle, output_format: config::FormatESModule, ..Default::default() };
    let (code, scan, compile) = bundle_and_log(&files, "/entry.js", opts);
    assert_eq!(
        scan,
        "entry.js: WARNING: Non-default import \"\\xed\\xa0\\x80\" is undefined with a JSON import assertion\n\
         entry.js: NOTE: The JSON import assertion is here:\n\
         NOTE: You can either keep the import assertion and only use the \"default\" import, \
         or you can remove the import assertion and use the \"\\xed\\xa0\\x80\" import.\n"
    );
    assert_eq!(compile, "");
    assert_eq!(code, "// entry.js\nconsole.log(void 0);\n");
}

#[test]
fn non_utf8_namespace_import_bundle_esm_missing_and_typo() {
    // Missing lone-surrogate export from ESM must not panic (even where Go's typos.go:32 panics)
    let files = [
        ("/entry.js", br#"import * as ns from "./x.js"; console.log(ns["\uD800"]);"#.as_slice()),
        ("/x.js", br#"export let a = 1;"#.as_slice()),
    ];
    let opts =
        config::Options { mode: config::ModeBundle, output_format: config::FormatESModule, ..Default::default() };
    let (code, scan, compile) = bundle_and_log(&files, "/entry.js", opts);
    assert_eq!(scan, "");
    assert_eq!(
        compile,
        "entry.js: WARNING: Import \"\\xed\\xa0\\x80\" will always be undefined because there is no matching export in \"x.js\"\n"
    );
    assert_eq!(code, "// entry.js\nconsole.log(void 0);\n");

    // Prefix lone surrogate triggers typo suggestion matching Go's helpers/typos.go:31-33
    let files_typo = [
        ("/entry.js", br#"import * as ns from "./x.js"; console.log(ns["\uD800abcd"]);"#.as_slice()),
        ("/x.js", br#"export let abcde = 1;"#.as_slice()),
    ];
    let opts =
        config::Options { mode: config::ModeBundle, output_format: config::FormatESModule, ..Default::default() };
    let (code, scan, compile) = bundle_and_log(&files_typo, "/entry.js", opts);
    assert_eq!(scan, "");
    assert_eq!(
        compile,
        "entry.js: WARNING: Import \"\\xed\\xa0\\x80abcd\" will always be undefined because there is no matching export in \"x.js\"\n\
         x.js: NOTE: Did you mean to import \"abcde\" instead?\n"
    );
    assert_eq!(code, "// entry.js\nconsole.log(void 0);\n");
}
