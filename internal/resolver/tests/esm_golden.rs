//! Replay Go ESM package resolution cases, including diagnostics and ordered debug logs.
mod common;
use common::unhex;
use esbuild_resolver::package_json::*;
use esbuild_resolver::seam_resolver::{DebugLogs, ResolverQuery};

const DATA: &str = include_str!("golden/resolver.tsv");

#[test]
fn esm_post_conditions() {
    let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/");
    let caches = cache::make_cache_set();
    let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
    let statuses = [
        PjStatusUndefined,
        PjStatusUndefinedNoConditionsMatch,
        PjStatusNull,
        PjStatusExact,
        PjStatusExactEndsWithStar,
        PjStatusInexact,
        PjStatusPackageResolve,
        PjStatusInvalidModuleSpecifier,
        PjStatusInvalidPackageConfiguration,
        PjStatusInvalidPackageTarget,
        PjStatusPackagePathNotExported,
        PjStatusPackageImportNotDefined,
        PjStatusModuleNotFound,
        PjStatusModuleNotFoundMissingExtension,
        PjStatusUnsupportedDirectoryImport,
        PjStatusUnsupportedDirectoryImportMissingIndex,
    ];
    let mut count = 0;
    for (n, line) in DATA.lines().enumerate() {
        if !line.starts_with("esmpost\t") {
            continue;
        }
        let f: Vec<_> = line.split('\t').collect();
        let logs = DebugLogs::default();
        let options = config::Options::default();
        let r =
            ResolverQuery { fs: fs.as_ref(), caches: &caches, options: &options, log: &log, debug_logs: Some(&logs) };
        let status = statuses[f[1].parse::<usize>().unwrap()];
        assert_eq!(status.is_undefined(), f[3] == "true", "line {}", n + 1);
        let debug = PjDebug { token: logger::Range { len: 17, ..Default::default() }, ..Default::default() };
        let (p, s, d) = r.esm_handle_post_conditions(unhex(f[2]), status, debug);
        assert_eq!(p, unhex(f[4]), "line {}", n + 1);
        assert_eq!(s as u8, f[5].parse::<u8>().unwrap(), "line {}", n + 1);
        assert_eq!(d.token.len, f[6].parse::<i32>().unwrap(), "line {}", n + 1);
        assert_eq!(logs.notes().join("\n").as_bytes(), unhex(f[7]), "line {}", n + 1);
        count += 1;
    }
    assert_eq!(count, 352);
}

fn esm_parse(caches: &cache::CacheSet, text: Vec<u8>) -> (PjEntry, String) {
    let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
    let source = logger::Source { contents: text.into(), ..Default::default() };
    let (expr, ok) = caches.json_cache.parse(&log, &source, Default::default());
    assert!(ok);
    let map = parse_imports_exports_map(&source, &log, expr.get(), "exports", Default::default()).unwrap();
    (map.root, common::messages(&log.done()))
}

fn esm_conditions(keys: &str) -> std::collections::HashMap<Vec<u8>, bool> {
    keys.split_ascii_whitespace()
        .map(|k| (k.trim_start_matches('!').as_bytes().to_vec(), !k.starts_with('!')))
        .collect()
}

#[test]
fn esm_segments() {
    let mut count = 0;
    for (n, line) in DATA.lines().enumerate() {
        if !line.starts_with("esmsegment\t") {
            continue;
        }
        let f: Vec<_> = line.split('\t').collect();
        assert_eq!(find_invalid_segment(&unhex(f[1])), unhex(f[2]), "line {}", n + 1);
        count += 1;
    }
    assert_eq!(count, 432);
}

#[test]
fn esm_maps() {
    use std::fmt::Write;

    let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/");
    let caches = cache::make_cache_set();
    let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
    let options = config::Options::default();
    let mut count = 0;
    for (n, line) in DATA.lines().enumerate() {
        if !line.starts_with("esmmap\t") {
            continue;
        }
        let f: Vec<_> = line.split('\t').collect();
        let (root, msgs) = esm_parse(&caches, unhex(f[2]));
        let logs = DebugLogs::default();
        let subpath = unhex(f[3]);
        let conditions = esm_conditions(f[4]);
        let query = |r: &ResolverQuery<'_, '_>| match f[1] {
            "imports" => r.esm_package_imports_resolve(&subpath, &root, &conditions),
            "exports" => r.esm_package_exports_resolve(b"/pkg", &subpath, &root, &conditions),
            "target" => {
                r.esm_package_target_resolve(b"/pkg", &root, &subpath, f[5] == "true", f[6] == "true", &conditions)
            }
            _ => panic!("line {}", n + 1),
        };
        for debug_logs in [Some(&logs), None] {
            let r = ResolverQuery { fs: fs.as_ref(), caches: &caches, options: &options, log: &log, debug_logs };
            let (p, s, d) = query(&r);
            let mut unmatched = String::new();
            for key in &d.unmatched_conditions {
                write!(unmatched, "|{},{},{}", common::hex(&key.text), key.range.loc.start, key.range.len).unwrap();
            }
            assert_eq!(p, unhex(f[7]), "line {}", n + 1);
            assert_eq!(s as u8, f[8].parse::<u8>().unwrap(), "line {}", n + 1);
            assert_eq!(d.token.loc.start, f[9].parse::<i32>().unwrap(), "line {}", n + 1);
            assert_eq!(d.token.len, f[10].parse::<i32>().unwrap(), "line {}", n + 1);
            assert_eq!(d.is_because_of_null_literal, f[11] == "true", "line {}", n + 1);
            assert_eq!(d.invalid_because.as_bytes(), unhex(f[12]), "line {}", n + 1);
            assert_eq!(unmatched, f[13], "line {}", n + 1);
        }
        assert_eq!(logs.notes().join("\n"), String::from_utf8(unhex(f[14])).unwrap(), "line {}", n + 1);
        assert_eq!(msgs, f[15], "line {}", n + 1);
        count += 1;
    }
    assert_eq!(count, 1194);
}

#[test]
fn esm_package_names() {
    let mut count = 0;
    for (n, line) in DATA.lines().enumerate() {
        if !line.starts_with("esmname\t") {
            continue;
        }
        let f: Vec<_> = line.split('\t').collect();
        assert_eq!(esm_parse_package_name(&unhex(f[1])), (unhex(f[2]), unhex(f[3]), f[4] == "true"), "line {}", n + 1);
        count += 1;
    }
    assert_eq!(count, 235);
}

#[test]
fn esm_reverse() {
    let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/");
    let caches = cache::make_cache_set();
    let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
    let options = config::Options::default();
    let r = ResolverQuery { fs: fs.as_ref(), caches: &caches, options: &options, log: &log, debug_logs: None };
    let mut count = 0;
    for (n, line) in DATA.lines().enumerate() {
        if !line.starts_with("esmreverse\t") {
            continue;
        }
        let f: Vec<_> = line.split('\t').collect();
        let (root, _) = esm_parse(&caches, unhex(f[2]));
        let query = unhex(f[3]);
        let conditions = esm_conditions(f[4]);
        let result = if f[1] == "exports" {
            r.esm_package_exports_reverse_resolve(&query, &root, &conditions)
        } else {
            let kind = [EsmReverseExact, EsmReversePattern, EsmReversePrefix][f[1].parse::<usize>().unwrap()];
            r.esm_package_target_reverse_resolve(&query, b"./key*", &root, kind, &conditions)
        };
        assert_eq!(result.is_some(), f[5] == "true", "line {}", n + 1);
        let (path, token) = result.unwrap_or_default();
        assert_eq!(path, unhex(f[6]), "line {}", n + 1);
        assert_eq!(token.loc.start, f[7].parse::<i32>().unwrap(), "line {}", n + 1);
        assert_eq!(token.len, f[8].parse::<i32>().unwrap(), "line {}", n + 1);
        count += 1;
    }
    assert_eq!(count, 756);
}
