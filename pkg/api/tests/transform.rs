//! Replay the public Transform calls in tools/oracle/api/transform_test.go.

use esbuild_api::*;
use std::collections::HashMap;

mod common;
use common::*;

fn options(fields: &[&str]) -> TransformOptions {
    let mut opts = TransformOptions {
        loader: [
            LoaderNone,
            LoaderBase64,
            LoaderBinary,
            LoaderCopy,
            LoaderCSS,
            LoaderDataURL,
            LoaderDefault,
            LoaderEmpty,
            LoaderFile,
            LoaderGlobalCSS,
            LoaderJS,
            LoaderJSON,
            LoaderJSX,
            LoaderLocalCSS,
            LoaderText,
            LoaderTS,
            LoaderTSX,
        ][fields[2].parse::<usize>().unwrap()],
        format: [FormatDefault, FormatIIFE, FormatCommonJS, FormatESModule][fields[3].parse::<usize>().unwrap()],
        sourcemap: [SourceMapNone, SourceMapInline, SourceMapLinked, SourceMapExternal, SourceMapInlineAndExternal]
            [fields[4].parse::<usize>().unwrap()],
        legal_comments: [
            LegalCommentsDefault,
            LegalCommentsNone,
            LegalCommentsInline,
            LegalCommentsEndOfFile,
            LegalCommentsLinked,
            LegalCommentsExternal,
        ][fields[5].parse::<usize>().unwrap()],
        sourcefile: String::from_utf8(unhex(fields[6])).unwrap(),
        ..Default::default()
    };
    match fields[1] {
        "plain" | "cli" | "timer" => {}
        "minify" => {
            opts.minify_identifiers = true;
            opts.minify_whitespace = true;
            opts.minify_syntax = true;
            opts.target = ES2017;
            opts.charset = CharsetUTF8;
            opts.source_root = "https://example.test/".into();
            opts.sources_content = SourcesContentExclude;
            opts.banner = "/* banner */".into();
            opts.footer = "/* footer */".into();
        }
        "mangle" => {
            opts.mangle_props = "_$".into();
            opts.reserve_props = "^reserved".into();
            opts.mangle_quoted = MangleQuotedTrue;
            opts.mangle_cache =
                Some(HashMap::from([(b"keep_".to_vec(), None), (b"used_".to_vec(), Some(b"z".to_vec()))]));
        }
        "cache-error" => {
            opts.mangle_cache = Some(HashMap::from([(b"invalid_".to_vec(), Some(b"__proto__".to_vec()))]));
        }
        "parse-error" => opts.mangle_cache = Some(HashMap::new()),
        "keep" => {
            opts.keep_names = true;
            opts.target = ES5;
        }
        "jsx" => {
            opts.jsx_factory = "h".into();
            opts.jsx_fragment = "null".into();
        }
        "jsx-auto" => {
            opts.jsx = JSXAutomatic;
            opts.jsx_dev = true;
            opts.jsx_import_source = "lib".into();
            opts.jsx_side_effects = true;
        }
        "jsx-preserve" => opts.jsx = JSXPreserve,
        "tsconfig" => opts.tsconfig_raw = r#"{"compilerOptions":{"useDefineForClassFields":false}}"#.into(),
        "define" => {
            opts.define = HashMap::from([("OBJ".into(), r#"{"x":2}"#.into()), ("X".into(), "3".into())]);
            opts.pure = vec!["pure".into()];
            opts.drop = DROP_CONSOLE | DROP_DEBUGGER;
            opts.drop_labels = vec!["debug".into()];
            opts.tree_shaking = TreeShakingTrue;
            opts.minify_syntax = true;
        }
        "global" => {
            opts.global_name = "window.app".into();
            opts.platform = PlatformNeutral;
            opts.line_limit = 16;
            opts.supported.insert("nullish-coalescing".into(), false);
        }
        "override" => {
            opts.log_override.insert("duplicate-object-key".into(), LogLevelError);
        }
        "invalid" => {
            opts.global_name = "1".into();
            opts.mangle_props = "(".into();
            opts.jsx_factory = "-".into();
            opts.supported.insert("invalid".into(), true);
        }
        profile => panic!("unknown transform profile {profile}"),
    }
    opts
}

#[test]
fn transform_against_go() {
    let mut count = 0;
    for (i, line) in include_str!("golden/api.tsv").lines().enumerate() {
        if !line.starts_with("transformCore\t") {
            continue;
        }
        count += 1;
        let f = line.split('\t').collect::<Vec<_>>();
        let opts = options(&f);
        let case = format!(
            "line {} ({} {:?} {:?} {:?} {:?})",
            i + 1,
            f[1],
            opts.loader,
            opts.format,
            opts.sourcemap,
            opts.legal_comments
        );
        logger::set_api(if f[1] == "cli" { logger::CLIAPI } else { logger::GoAPI });
        api_helpers::set_use_timer(f[1] == "timer");
        let result = transform(unhex(f[7]), opts);
        api_helpers::set_use_timer(false);
        logger::set_api(logger::GoAPI);
        assert_eq!(messages(&result.errors), f[11], "{case} errors: {:?}", result.errors);
        assert_eq!(messages(&result.warnings), f[12], "{case} warnings: {:?}", result.warnings);
        assert_eq!(result.code, unhex(f[8]), "{case} code");
        assert_eq!(result.map, unhex(f[9]), "{case} source map");
        assert_eq!(result.legal_comments, unhex(f[10]), "{case} legal comments");
        assert_eq!(cache(result.mangle_cache.as_ref()), f[13], "{case} cache");
    }
    assert!(count >= 237, "only {count} transform cases");
}
