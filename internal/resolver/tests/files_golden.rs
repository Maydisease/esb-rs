//! Differential coverage of extension order, package entry points, and TypeScript paths.
mod common;

use common::{hex, messages, unhex};
use esbuild_resolver::new_resolver_with_main_fields;
use std::fmt::Write;
use std::sync::Arc;

fn describe(path: &logger::Path) -> String {
    format!("{},{},{},{}", hex(&path.text), path.namespace, hex(&path.ignored_suffix), path.flags.0)
}

fn list(text: &str) -> Vec<String> {
    if text.is_empty() || text == "~" {
        Vec::new()
    } else {
        text.split(',').map(String::from).collect()
    }
}

#[test]
fn resolve_files() {
    let mut tree = None;
    let mut count = 0;
    for line in include_str!("golden/resolver.tsv").lines().filter(|line| line.starts_with("files-")) {
        let f: Vec<_> = line.split('\t').collect();
        if f[0] == "files-tree" {
            let files = f[1..].iter().map(|file| {
                let (name, contents) = file.split_once('=').unwrap();
                (unhex(name), unhex(contents))
            });
            tree = Some(fs::mock_fs(files, fs::MockUnix, b"/app"));
            continue;
        }

        assert_eq!(f[0], "files-case");
        count += 1;
        assert_eq!(f[1], count.to_string());
        let kind = match f[3] {
            "1" => ast::ImportStmt,
            "2" => ast::ImportRequire,
            "4" => ast::ImportRequireResolve,
            "5" => ast::ImportAt,
            "6" => ast::ImportComposesFrom,
            "7" => ast::ImportURL,
            _ => panic!("{line}"),
        };
        let platform = match f[4] {
            "0" => config::PlatformBrowser,
            "1" => config::PlatformNode,
            "2" => config::PlatformNeutral,
            _ => panic!("{line}"),
        };
        let mut options = config::Options {
            platform,
            extension_order: list(f[5]),
            main_fields: list(f[6]),
            extension_to_loader: [
                (".tsx".into(), config::LoaderTSX),
                (".ts".into(), config::LoaderTS),
                (".js".into(), config::LoaderJS),
                (".jsx".into(), config::LoaderJSX),
                (".css".into(), config::LoaderCSS),
                (".json".into(), config::LoaderJSON),
                (".module.css".into(), config::LoaderLocalCSS),
            ]
            .into(),
            ..Default::default()
        };
        let mut log = logger::new_defer_log(logger::DeferLogAll, None);
        log.level = logger::LevelVerbose;
        let resolver = new_resolver_with_main_fields(
            config::BuildCall,
            Arc::clone(tree.as_ref().unwrap()),
            log.clone(),
            Arc::new(cache::make_cache_set()),
            &mut options,
            f[6] != "~",
        );
        let (result, meta) = resolver.resolve(b"/app", &unhex(f[2]), kind);
        let mut pair = "-".to_owned();
        if let Some(result) = result {
            pair = format!("{}|{}", describe(&result.path_pair.primary), describe(&result.path_pair.secondary));
            if let Some(d) = result.different_case {
                write!(pair, "|{},{},{}", hex(&d.dir), hex(&d.query), hex(&d.actual)).unwrap();
            }
        }
        assert_eq!(pair, f[7], "{line}");
        let mut msgs = log.done();
        msgs.push(logger::Msg { kind: logger::Error, notes: meta.notes, ..Default::default() });
        let transcript = messages(&msgs);
        let hash = transcript
            .bytes()
            .fold(0xcbf29ce484222325u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3));
        assert_eq!(
            format!("{hash:x}"),
            f[8],
            "{line}\nORACLE_TRANSCRIPT=files:{count} ORACLE_TRANSCRIPT_OUT=<file>\n{msgs:#?}"
        );
    }
    assert_eq!(count, 534);
}
