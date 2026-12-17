//! Differential tests for resolver.go.
mod common;
use common::{hex, messages, unhex};
use esbuild_resolver::*;
use std::fmt::Write;
use std::sync::Arc;

const DATA: &str = include_str!("golden/resolver.tsv");

#[test]
fn pretty_paths_and_package_paths() {
    let mut count = 0;
    for line in DATA.lines().filter(|l| l.starts_with("pretty\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let cwd = unhex(f[1]);
        let kind = if cwd.starts_with(b"C") { fs::MockWindows } else { fs::MockUnix };
        let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), kind, &cwd);
        let path = logger::Path {
            text: unhex(f[2]),
            namespace: f[3].to_owned(),
            flags: if f[4] == "true" { logger::PATH_DISABLED } else { Default::default() },
            ignored_suffix: "?q#i".into(),
            import_attributes: if f[4] == "true" {
                logger::encode_import_attributes(
                    &[("type".into(), "json".into()), ("mode".into(), "test".into())].into(),
                )
            } else {
                Default::default()
            },
        };
        assert_eq!(is_package_path(&path.text), f[5] == "true", "{line}");
        let paths = make_pretty_paths(fs.as_ref(), &path);
        assert_eq!((hex(paths.abs), hex(paths.rel)), (f[6].to_owned(), f[7].to_owned()), "{line}");
        count += 1;
    }
    assert_eq!(count, 228);
}

fn core_result(res: &Resolver, result: Option<&ResolveResult>) -> String {
    let Some(r) = result else { return "-".into() };
    let p = &r.path_pair;
    let mut s = format!("{},{}", p.is_external, r.plugin_data.is_some());
    for path in [&p.primary, &p.secondary] {
        write!(
            s,
            "|{},{},{},{},{}",
            hex(&path.text),
            path.namespace,
            hex(&path.ignored_suffix),
            path.flags.0,
            path.import_attributes.decode_into_array().len()
        )
        .unwrap();
        if std::str::from_utf8(&path.text).is_ok() {
            let pp = res.pretty_paths(path);
            write!(s, ",{},{}", hex(pp.abs), hex(pp.rel)).unwrap();
        }
    }
    if let Some(d) = &r.different_case {
        write!(s, "|C{},{},{}", hex(&d.dir), hex(&d.query), hex(&d.actual)).unwrap();
    }
    fn location(s: &mut String, source: Option<&logger::Source>, span: logger::Range) {
        write!(s, ",{},{}", span.loc.start, span.len).unwrap();
        if let Some(src) = source {
            write!(
                s,
                ",{},{},{},{},{}",
                hex(&src.key_path.text),
                hex(&src.key_path.namespace),
                hex(&src.pretty_paths.abs),
                hex(&src.pretty_paths.rel),
                hex(&src.contents)
            )
            .unwrap();
        }
    }
    if let Some(a) = &r.primary_side_effects_data {
        write!(s, "|S{},{}", a.is_side_effects_array_in_json, hex(&a.plugin_name)).unwrap();
        location(&mut s, a.source.as_deref(), a.range);
    }
    write!(s, "|M{}", r.module_type_data.r#type as u8).unwrap();
    location(&mut s, r.module_type_data.source.as_deref(), r.module_type_data.range);
    if let Some(t) = &r.ts_config {
        write!(
            s,
            "|T{},{},{},{},{},{}",
            t.experimental_decorators as u8,
            t.imports_not_used_as_values as u8,
            t.preserve_value_imports as u8,
            t.target as u8,
            t.use_define_for_class_fields as u8,
            t.verbatim_module_syntax as u8
        )
        .unwrap();
    }
    let jsx = &r.ts_config_jsx;
    let join = |v: &Option<Vec<String>>| hex(v.as_deref().unwrap_or_default().join("."));
    write!(s, "|J{},{},{}", jsx.jsx as u8, join(&jsx.jsx_factory), join(&jsx.jsx_fragment_factory)).unwrap();
    if let Some(import) = &jsx.jsx_import_source {
        write!(s, ",{}", hex(import)).unwrap();
    }
    if let Some(a) = &r.ts_always_strict {
        write!(s, "|A{},{}", a.value, hex(&a.name)).unwrap();
        location(&mut s, Some(&a.source), a.range);
    }
    s
}

fn core_script(fs: Arc<dyn fs::FS>, profile: &str) -> (Resolver, logger::Log) {
    let mut options = config::Options {
        extension_order: [".ts", ".js", ".css", ".json"].map(String::from).into(),
        extension_to_loader: [
            (".ts".into(), config::LoaderTS),
            (".js".into(), config::LoaderJS),
            (".css".into(), config::LoaderCSS),
            (".json".into(), config::LoaderJSON),
        ]
        .into(),
        ..Default::default()
    };
    let mut log = logger::new_defer_log(logger::DeferLogAll, None);
    log.level = logger::LevelVerbose;
    match profile {
        "alias" => {
            options.package_aliases = [
                ("", ""),
                ("a", "pkg"),
                ("ab", "./x"),
                ("a/sub", "./src/keep.js"),
                ("a/sub/z", "./xy"),
                ("remote", "https://example.org"),
                ("home", "./src"),
                ("sub", "./src/sub"),
            ]
            .map(|(k, v)| (k.into(), v.into()))
            .into()
        }
        "external" => {
            let pattern =
                |prefix: &str, suffix: &str| config::WildcardPattern { prefix: prefix.into(), suffix: suffix.into() };
            let cwd = std::str::from_utf8(fs.cwd()).unwrap();
            let src = String::from_utf8(fs.join(&[fs.cwd(), b"src"])).unwrap();
            options.external_settings.pre_resolve = config::ExternalMatchers {
                exact: [("exact".into(), false), ("./keep.js".into(), true)].into(),
                patterns: vec![pattern("ab", "bc"), pattern("x", "y"), pattern("./deep/", ".js")],
            };
            options.external_settings.post_resolve = config::ExternalMatchers {
                exact: [(String::from_utf8(fs.join(&[fs.cwd(), b"src", b"absent"])).unwrap(), true)].into(),
                patterns: vec![pattern(&src, "post.js"), pattern(cwd, "m.js")],
            };
        }
        "debug" => log.level = logger::LevelDebug,
        "none" => log.level = logger::LevelNone,
        "ts-debug" => {
            log.level = logger::LevelDebug;
            options.ts_config_path = String::from_utf8(fs.join(&[fs.cwd(), b"bad", b"config.json"])).unwrap();
        }
        "info" | "huge" => log.level = logger::LevelInfo,
        "plain" => {}
        _ => panic!("unknown profile"),
    }
    (new_resolver(config::BuildCall, fs, log.clone(), Arc::new(cache::make_cache_set()), &mut options), log)
}

#[test]
fn resolve_and_glob() {
    let mut count = 0;
    let mut fs = None;
    let mut script = None;
    let mut previous = 0;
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
    for line in DATA.lines().filter(|l| l.starts_with("core")) {
        let f: Vec<_> = line.split('\t').collect();
        match f[0] {
            "core-tree" => {
                let cwd = unhex(f[1]);
                let files = f[2..].iter().map(|item| {
                    let (k, v) = item.split_once('=').unwrap();
                    (unhex(k), unhex(v))
                });
                let kind = if cwd.starts_with(b"C:") { fs::MockWindows } else { fs::MockUnix };
                fs = Some(fs::mock_fs(files, kind, &cwd));
                continue;
            }
            "core-script" => {
                script = Some(core_script(fs.as_ref().unwrap().clone(), f[1]));
                previous = 0;
                continue;
            }
            "core" => {}
            _ => panic!("{line}"),
        }
        count += 1;
        let (res, log) = script.as_ref().unwrap();
        let dir = unhex(f[3]);
        let spec = unhex(f[4]);
        let kind = kinds[f[5].parse::<usize>().unwrap()];
        let mut warning = None;
        let mut meta = DebugMeta::default();
        let mut text = match f[2] {
            "glob" | "empty" | "literal" => {
                let spec = std::str::from_utf8(&spec).unwrap();
                let pattern = match f[2] {
                    "empty" => Vec::new(),
                    "literal" => vec![helpers::GlobPart { prefix: spec.into(), ..Default::default() }],
                    _ => helpers::parse_glob_pattern(spec),
                };
                let (matches, msg) = res.resolve_glob(&dir, &pattern, kind, spec);
                warning = msg;
                if let Some(matches) = matches {
                    let mut text = "glob".to_string();
                    let mut paths: Vec<_> = matches.keys().collect();
                    paths.sort();
                    for key in paths {
                        write!(text, "\n{}={}", hex(key), core_result(res, matches.get(key))).unwrap();
                    }
                    text
                } else {
                    "-".into()
                }
            }
            op => {
                let (result, debug) = match op {
                    "probe" => res.probe_resolve_package_as_relative(&dir, &spec, kind),
                    "abs" => res.resolve_abs_file(&spec, kind),
                    "resolve" => res.resolve(&dir, &spec, kind),
                    _ => panic!("{op}"),
                };
                meta = debug;
                core_result(res, result.as_ref())
            }
        };
        let mut msgs = log.peek();
        let mut added = msgs.split_off(previous);
        previous += added.len();
        added.extend(warning);
        write!(
            text,
            "\n{},{},{},{}\n{}\n{}",
            hex(meta.modified_import_path),
            hex(meta.suggestion_text),
            hex(meta.suggestion_message),
            meta.suggestion_range as u8,
            messages(&[logger::Msg { notes: meta.notes, ..Default::default() }]),
            messages(&added)
        )
        .unwrap();
        let hash = text.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
        assert_eq!(
            format!("{hash:016x}"),
            f[6],
            "ORACLE_TRANSCRIPT=core:{} {line} {}\n{text}",
            f[1],
            go_std::strconv::quote(&spec)
        );
    }
    assert_eq!(count, 522);
}

#[test]
fn shared_cache() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Resolver>();
    let fs = fs::mock_fs([(b"/p/src/a.ts".as_slice(), b"".as_slice())], fs::MockUnix, b"/p");
    let (resolver, log) = core_script(fs, "plain");
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..12 {
                    let (r, _) = resolver.resolve(b"/p/src", b"./a", ast::ImportStmt);
                    assert_eq!(r.unwrap().path_pair.primary.text, b"/p/src/a.ts");
                    assert!(resolver.resolve(b"/p/src", b"./missing", ast::ImportStmt).0.is_none());
                }
            });
        }
    });
    let cold = log.peek()[0].notes.clone();
    resolver.flush_cache();
    assert!(resolver.resolve(b"/p/src", b"./a", ast::ImportStmt).0.is_some());
    assert_eq!(
        log.peek().last().unwrap().notes.iter().map(|n| &n.text).collect::<Vec<_>>(),
        cold.iter().map(|n| &n.text).collect::<Vec<_>>()
    );
}

#[cfg(unix)]
struct TempDir(std::path::PathBuf);

#[cfg(unix)]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
#[cfg(unix)]
fn temp_dir(name: &str) -> TempDir {
    let path = std::env::temp_dir().join(format!(
        "esbuild-resolver-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    TempDir(path.canonicalize().unwrap())
}

#[cfg(unix)]
#[test]
fn real_symlinks() {
    use std::os::unix::{ffi::OsStrExt, fs::symlink};
    let temp = temp_dir("links");
    let root = &temp.0;
    std::fs::create_dir_all(root.join("real/dir")).unwrap();
    std::fs::write(root.join("real/dir/a.js"), "").unwrap();
    std::fs::write(root.join("real/package.json"), r#"{"type":"module","sideEffects":false}"#).unwrap();
    std::fs::write(root.join("package.json"), r#"{"type":"commonjs"}"#).unwrap();
    symlink("real", root.join("link")).unwrap();
    symlink("real/dir/a.js", root.join("file.js")).unwrap();
    symlink("../..", root.join("real/dir/loop")).unwrap();
    symlink("missing", root.join("broken.js")).unwrap();
    let mut count = 0;
    let root = root.as_os_str().as_bytes();
    for preserve in [false, true] {
        let fs = fs::real_fs(fs::RealFSOptions { abs_working_dir: root.to_vec(), ..Default::default() }).unwrap();
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let mut options =
            config::Options { preserve_symlinks: preserve, extension_order: vec![".js".into()], ..Default::default() };
        let res = new_resolver(config::BuildCall, fs, log.clone(), Arc::new(cache::make_cache_set()), &mut options);
        let describe = |r: &ResolveResult| {
            format!(
                "{},{},{}",
                res.pretty_paths(&r.path_pair.primary).rel,
                r.module_type_data.r#type as u8,
                r.primary_side_effects_data.is_some()
            )
        };
        for line in DATA.lines().filter(|l| l.starts_with("real-links\tunix\t")) {
            let f: Vec<_> = line.split('\t').collect();
            if (f[2] == "true") != preserve {
                continue;
            }
            let spec = f[3];
            let text = if spec.contains('*') {
                let (matches, warning) =
                    res.resolve_glob(root, &helpers::parse_glob_pattern(spec), ast::ImportDynamic, spec);
                assert!(warning.is_none());
                let mut entries: Vec<_> = matches
                    .unwrap()
                    .into_iter()
                    .map(|(k, v)| format!("{}={}", std::str::from_utf8(&k).unwrap(), describe(&v)))
                    .collect();
                entries.sort();
                entries.join("|")
            } else {
                let (result, _) = res.resolve(root, spec.as_bytes(), ast::ImportStmt);
                result.as_ref().map_or_else(|| "-".to_owned(), describe)
            };
            assert_eq!(text, f[4], "{line}");
            count += 1;
        }
        assert!(log.done().is_empty());
    }
    assert_eq!(count, 10);
}

#[cfg(unix)]
#[test]
fn real_yarn_zip() {
    use std::os::unix::ffi::OsStrExt;
    let temp = temp_dir("zip");
    let root = &temp.0;
    let fixture = DATA.lines().find(|l| l.starts_with("pnp-zip\tunix\t")).unwrap();
    let f: Vec<_> = fixture.split('\t').collect();
    std::fs::create_dir_all(root.join(".yarn/cache")).unwrap();
    std::fs::create_dir_all(root.join(".yarn/__virtual__/dep-virtual-42")).unwrap();
    std::fs::write(root.join(".pnp.data.json"), unhex(f[2])).unwrap();
    std::fs::write(root.join(".yarn/cache/dep.zip"), unhex(f[3])).unwrap();
    let cwd = root.as_os_str().as_bytes();
    let fs = fs::real_fs(fs::RealFSOptions { abs_working_dir: cwd.to_vec(), ..Default::default() }).unwrap();
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let res = new_resolver(
        config::BuildCall,
        fs.clone(),
        log.clone(),
        Arc::new(cache::make_cache_set()),
        &mut config::Options::default(),
    );
    let mut count = 0;
    for line in DATA.lines().filter(|l| l.starts_with("pnp-zip-result\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let (r, _) = res.resolve(cwd, f[1].as_bytes(), ast::ImportStmt);
        let r = r.unwrap();
        let path = &r.path_pair.primary;
        assert_eq!(res.pretty_paths(path).rel, f[2]);
        assert_eq!(r.module_type_data.r#type as u8, f[3].parse::<u8>().unwrap());
        assert_eq!(r.primary_side_effects_data.is_some(), f[4] == "true");
        assert_eq!(fs.read_file(&path.text).unwrap().as_ref(), unhex(f[5]));
        count += 1;
    }
    assert_eq!(count, 3);
    assert!(log.done().is_empty());
}
