//! Full package resolution including the diagnostics that the caller adds at the import site.
mod common;

use common::{hex, messages, unhex};
use esbuild_resolver::{new_resolver, BUILT_IN_NODE_MODULES};
use std::fmt::Write;
use std::sync::Arc;

const DATA: &str = include_str!("golden/resolver.tsv");

fn options_for(profile: &str) -> config::Options<'static> {
    let mut options = config::Options {
        extension_order: vec![".ts".into(), ".tsx".into(), ".js".into(), ".css".into()],
        extension_to_loader: [
            (".ts".into(), config::LoaderTS),
            (".tsx".into(), config::LoaderTSX),
            (".js".into(), config::LoaderJS),
            (".css".into(), config::LoaderCSS),
        ]
        .into(),
        abs_node_paths: vec!["/global".into()],
        ..Default::default()
    };
    logger::set_api(logger::GoAPI);
    match profile {
        "node" | "old-esm" | "old-require" | "converted" | "node-verbose" => {
            options.platform = config::PlatformNode;
            if profile == "old-esm" {
                options.output_format = config::FormatESModule;
                options.unsupported_js_features = compat::NODE_COLON_PREFIX_IMPORT;
            }
            if matches!(profile, "old-require" | "converted") {
                options.unsupported_js_features = compat::NODE_COLON_PREFIX_REQUIRE;
            }
            if profile == "converted" {
                options.output_format = config::FormatCommonJS;
            }
        }
        "neutral" => options.platform = config::PlatformNeutral,
        "external" => options.external_packages = true,
        "custom" => options.conditions = vec!["style".into(), "custom".into()],
        "abs" => options.log_path_style = logger::AbsPath,
        "cli" => logger::set_api(logger::CLIAPI),
        "js" => logger::set_api(logger::JSAPI),
        "browser" | "no-source" | "pnp" | "pnp-verbose" | "browser-verbose" => {}
        _ => panic!("unknown profile {profile}"),
    }
    options
}

#[test]
fn packages_and_suggestions() {
    let mut count = 0;
    let mut files = Vec::new();
    let old_api = logger::api();
    assert!(BUILT_IN_NODE_MODULES.is_sorted());
    let kinds = [
        ast::ImportEntryPoint,
        ast::ImportStmt,
        ast::ImportRequire,
        ast::ImportDynamic,
        ast::ImportRequireResolve,
        ast::ImportAt,
        ast::ImportComposesFrom,
        ast::ImportURL,
    ];
    for (i, line) in DATA.lines().enumerate() {
        if let Some(tree) = line.strip_prefix("pkgtree\t") {
            let (name, contents) = tree.split_once('\t').unwrap();
            files.push((unhex(name), unhex(contents)));
            continue;
        }
        let Some(fields) = line.strip_prefix("pkgresolve\t") else { continue };
        let f: Vec<_> = fields.split('\t').collect();
        let profile = f[0];
        let kind = kinds[f[1].parse::<usize>().unwrap()];
        let spec = unhex(f[2]);
        let case = format!("line {} {profile} {kind:?} {}", i + 1, go_std::strconv::quote(&spec));
        let mut options = options_for(profile);
        let fs = fs::mock_fs(files.iter().map(|(k, v)| (k.as_slice(), v.as_slice())), fs::MockUnix, b"/app");
        let mut log = logger::new_defer_log(logger::DeferLogAll, None);
        if profile.ends_with("-verbose") {
            log.level = logger::LevelVerbose;
        }
        let resolver =
            new_resolver(config::BuildCall, fs, log.clone(), Arc::new(cache::make_cache_set()), &mut options);
        let (result, meta) = resolver.resolve(b"/app/src", &spec, kind);
        let observed = if let Some(res) = result {
            let p = res.path_pair;
            let mut result = format!(
                "{},{},{},{},{},{},{}",
                hex(p.primary.text),
                p.primary.namespace,
                p.primary.flags.0,
                hex(p.primary.ignored_suffix),
                hex(p.secondary.text),
                p.is_external,
                res.primary_side_effects_data.is_some()
            );
            if let Some(diff) = res.different_case {
                write!(result, ",{},{},{}", hex(diff.dir), hex(diff.query), hex(diff.actual)).unwrap();
            }
            result
        } else {
            let src = logger::Source {
                pretty_paths: logger::PrettyPaths { abs: "/app/src/main.js".into(), rel: "src/main.js".into() },
                contents: ["// π\nimport \"".as_bytes(), &spec, b"\""].concat().into(),
                ..Default::default()
            };
            meta.log_error_msg(
                &log,
                (profile != "no-source").then_some(&src),
                logger::Range { loc: logger::Loc { start: 13 }, len: spec.len() as i32 + 2 },
                "resolve failed",
                "replace",
                &[logger::MsgData { text: "caller note".into(), ..Default::default() }],
            );
            "-".to_owned()
        };
        assert_eq!(observed, f[3], "{case}");
        assert_eq!(messages(&log.done()), f[4], "{case}");
        count += 1;
    }
    logger::set_api(old_api);
    assert_eq!(count, 316);
}
