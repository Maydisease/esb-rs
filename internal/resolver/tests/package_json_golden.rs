mod common;
use common::{hex, messages, unhex};
use esbuild_resolver::*;
use std::fmt::Write;

const DATA: &str = include_str!("golden/resolver.tsv");

fn map_text(map: Option<&PjMap>) -> String {
    let Some(map) = map else { return "-".into() };
    let mut out = format!("{}@{}", map.property_key, map.property_key_loc.start);
    fn visit(out: &mut String, e: &PjEntry) {
        write!(out, "({}:{}:{}:{}", e.kind as u8, e.first_token.loc.start, e.first_token.len, hex(&e.str_data))
            .unwrap();
        for item in &e.arr_data {
            visit(out, item);
        }
        for p in &e.map_data {
            write!(out, "={}:{}:{}", hex(&p.key), p.key_range.loc.start, p.key_range.len).unwrap();
            visit(out, &p.value);
        }
        for &k in &e.expansion_keys {
            write!(out, "*{}", e.map_data[k].key_range.loc.start).unwrap();
        }
        out.push(')');
    }
    visit(&mut out, &map.root);
    out
}

#[test]
fn imports_exports_maps() {
    let mut count = 0;
    let cache = cache::JSONCache::new();
    for (i, line) in DATA.lines().enumerate() {
        let Some(line) = line.strip_prefix("pkgmap\t") else { continue };
        let f: Vec<_> = line.split('\t').collect();
        let src = logger::Source { contents: unhex(f[0]).into(), ..Default::default() };
        let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        let (json, ok) = cache.parse(&log, &src, Default::default());
        let map = if ok {
            parse_imports_exports_map(&src, &log, json.get(), "exports", logger::Loc { start: 7 })
        } else {
            None
        };
        assert_eq!(map_text(map.as_ref()), f[1], "line {}", i + 1);
        assert_eq!(messages(&log.done()), f[2], "line {}", i + 1);
        count += 1;
    }
    assert_eq!(count, 112);
}

#[test]
fn browser_map() {
    use std::sync::Arc;
    let caches = cache::make_cache_set();
    let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
    let mut count = 0;
    for (i, line) in DATA.lines().enumerate() {
        let Some(line) = line.strip_prefix("pkgbrowser\t") else { continue };
        let f: Vec<_> = line.split('\t').collect();
        let mode = f[0];
        let (root, kind): (&[u8], _) =
            if mode == "win" { (b"C:\\pkg", fs::MockWindows) } else { (b"/pkg", fs::MockUnix) };
        let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), kind, root);
        let options = config::Options {
            platform: if mode == "node" { config::PlatformNode } else { config::PlatformBrowser },
            extension_order: vec![".js".into(), ".ts".into()],
            ..Default::default()
        };
        let mut browser_map = std::collections::HashMap::new();
        for &key in &[
            b"a" as &[u8],
            b"b.js",
            b"c/index",
            b"d/index.ts",
            b"./e",
            b"./f.js",
            b"./g/index",
            b"./h/index.ts",
            b"./sub/i",
            b"./node_modules/sub/i",
            b"./\xff",
            b"./disabled",
            b"./empty",
            b"../outside",
            b"./pkg/index.js",
        ] {
            let value = match key {
                b"./disabled" => None,
                b"./empty" => Some(Vec::new()),
                _ => Some([b"redirect/", key].concat()),
            };
            browser_map.insert(key.to_vec(), value);
        }
        let source = logger::Source {
            key_path: logger::Path { text: fs.join(&[root, b"package.json"]), ..Default::default() },
            ..Default::default()
        };
        let pkg = PackageJSON { browser_map: Some(browser_map), source: Arc::new(source), ..Default::default() };
        let scope =
            Arc::new(DirInfo { abs_path: root.to_vec(), package_json: Some(Arc::new(pkg)), ..Default::default() });
        let dir = match mode {
            "child" | "nested" => {
                let parent = if mode == "nested" {
                    Arc::new(DirInfo {
                        parent: Some(scope.clone()),
                        abs_path: b"/pkg/node_modules".to_vec(),
                        is_node_modules: true,
                        ..Default::default()
                    })
                } else {
                    scope.clone()
                };
                Arc::new(DirInfo {
                    abs_path: fs.join(&[&parent.abs_path, b"sub"]),
                    parent: Some(parent),
                    enclosing_browser_scope: Some(scope),
                    ..Default::default()
                })
            }
            "missing" => Arc::new(DirInfo { abs_path: root.to_vec(), ..Default::default() }),
            _ => scope,
        };
        let logs = DebugLogs::default();
        let r =
            ResolverQuery { fs: fs.as_ref(), options: &options, caches: &caches, log: &log, debug_logs: Some(&logs) };
        let path_kind = if f[1] == "0" { AbsolutePathKind } else { PackagePathKind };
        let result = r.check_browser_map(&dir, &unhex(f[2]), path_kind);
        assert_eq!(result.is_some(), f[3] == "true", "line {}", i + 1);
        assert_eq!(result.flatten().map(hex).unwrap_or_else(|| "-".into()), f[4], "line {}", i + 1);
        assert_eq!(logs.notes().join("\n").as_bytes(), unhex(f[5]), "line {}", i + 1);
        count += 1;
    }
    assert_eq!(count, 240);
}

fn pkg_text(pkg: Option<&PackageJSON>) -> String {
    let Some(pkg) = pkg else { return "-".into() };
    let src = &pkg.source;
    let t = &pkg.module_type_data;
    let mut out = format!(
        "{},{},{},{},{},{}:{}:{}:{}",
        hex(&src.key_path.text),
        hex(&src.pretty_paths.abs),
        hex(&src.pretty_paths.rel),
        hex(&pkg.name),
        hex(&pkg.tsconfig),
        t.r#type as u8,
        t.range.loc.start,
        t.range.len,
        t.source.is_some()
    );
    if let Some(source) = &t.source {
        assert_eq!(source, src);
    }
    let mut main: Vec<_> = pkg.main_fields.iter().collect();
    main.sort_by_key(|&(k, _)| k);
    for (key, value) in main {
        write!(out, ";{}={}@{}", hex(key), hex(&value.rel_path), value.key_loc.start).unwrap();
    }
    if let Some(map) = &pkg.browser_map {
        out.push_str("|b");
        let mut entries: Vec<_> = map.iter().collect();
        entries.sort_by_key(|&(k, _)| k);
        for (key, value) in entries {
            write!(out, ";{}={}", hex(key), value.as_ref().map(hex).unwrap_or_else(|| "-".into())).unwrap();
        }
    }
    if let Some(map) = &pkg.side_effects_map {
        out.push_str("|s");
        let mut entries: Vec<_> = map.iter().collect();
        entries.sort_by_key(|&(k, _)| k);
        for (key, value) in entries {
            write!(out, ";{}={value}", hex(key)).unwrap();
        }
    }
    if let Some(d) = &pkg.side_effects_data {
        write!(
            out,
            "|d{}:{}:{}:{}",
            d.is_side_effects_array_in_json,
            d.range.loc.start,
            d.range.len,
            hex(&d.source.as_ref().unwrap().key_path.text)
        )
        .unwrap();
    }
    for re in &pkg.side_effects_regexps {
        write!(out, "|r{}:", hex(re.string())).unwrap();
        for &path in &[
            b"/pkg/x.js" as &[u8],
            b"/pkg/a/b/x.js",
            b"/pkg/a.css",
            b"/pkg/.css",
            b"/pkg/dir/index.js",
            "/pkg/dir/é.ts".as_bytes(),
            b"/pkg/dir/.ts",
            b"/pkg/\xff.js",
            b"C:/pkg/a.css",
            b"C:/pkg/dir/x.js",
        ] {
            out.push(if re.match_bytes(path) { '1' } else { '0' });
        }
    }
    write!(out, "|i{}|e{}", map_text(pkg.imports_map.as_ref()), map_text(pkg.exports_map.as_ref())).unwrap();
    out
}

#[test]
fn parse_package_json_files() {
    let mut count = 0;
    for (i, line) in DATA.lines().enumerate() {
        let Some(line) = line.strip_prefix("pkgfile\t") else { continue };
        let f: Vec<_> = line.split('\t').collect();
        let mut root: &[u8] = b"/pkg";
        let mut kind = fs::MockUnix;
        let mut options = config::Options::default();
        match f[0] {
            "node" => options.platform = config::PlatformNode,
            "neutral" => options.platform = config::PlatformNeutral,
            "custom" => options.main_fields = vec!["custom".into(), "custom".into(), "missing".into()],
            "published" => {
                root = b"/node_modules/pkg";
                options.log_path_style = logger::AbsPath;
            }
            "win" => {
                root = b"C:\\pkg";
                kind = fs::MockWindows;
            }
            "raw-abs" | "raw-rel" => {
                root = b"/pkg/\xff";
                if f[0] == "raw-abs" {
                    options.log_path_style = logger::AbsPath;
                }
            }
            "empty" | "browser" => {}
            _ => panic!("unknown platform"),
        }
        let contents = unhex(f[1]);
        let mut files = Vec::new();
        if contents != b"missing" {
            let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), kind, root);
            files.push((fs.join(&[root, b"package.json"]), contents));
        }
        let cwd = if f[0].starts_with("raw-") { b"/pkg".as_slice() } else { root };
        let fs = fs::mock_fs(files, kind, cwd);
        let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        let caches = cache::make_cache_set();
        let logs = DebugLogs::default();
        let r =
            ResolverQuery { fs: fs.as_ref(), options: &options, caches: &caches, log: &log, debug_logs: Some(&logs) };
        let parsed = if f[0] == "empty" {
            r.parse_package_json_with_main_fields(root, Some(&[]))
        } else {
            r.parse_package_json(root)
        };
        assert_eq!(pkg_text(parsed.as_ref()), f[2], "line {}", i + 1);
        assert_eq!(messages(&log.done()), f[3], "line {}", i + 1);
        assert_eq!(logs.notes().join("\n").as_bytes(), unhex(f[4]), "line {}", i + 1);
        count += 1;
    }
    assert_eq!(count, 254);
}

#[test]
fn globs() {
    let mut count = 0;
    for (i, line) in DATA.lines().enumerate() {
        let Some(line) = line.strip_prefix("pkgglob\t") else { continue };
        let f: Vec<_> = line.split('\t').collect();
        let (re, wildcard) = globstar_to_escaped_regexp(&unhex(f[0]));
        assert_eq!(re, unhex(f[1]), "line {}", i + 1);
        assert_eq!(wildcard, f[2] == "true", "line {}", i + 1);
        count += 1;
    }
    assert_eq!(count, 1050);
}

#[test]
fn expansion_key_ordering() {
    let mut count = 0;
    for line in DATA.lines() {
        let Some(line) = line.strip_prefix("pkgcmp\t") else { continue };
        let f: Vec<_> = line.split('\t').collect();
        // The stable sort may only ask about one direction of a comparison.
        // Check both to distinguish equality from a neighboring base length.
        let order = compare_expansion_keys(f[0].as_bytes(), f[1].as_bytes());
        assert_eq!(order.is_lt(), f[2] == "true", "{line}");
        assert_eq!(order.is_gt(), f[3] == "true", "{line}");
        count += 1;
    }
    assert_eq!(count, 100);
}
