//! Differential tests for yarnpnp.go.
mod common;

use common::{hex, messages, unhex};
use esbuild_resolver::*;

const CASES: &str = include_str!("golden/resolver.tsv");

#[test]
fn yarn_bare_identifiers_and_status() {
    let mut count = 0;
    for line in CASES.lines().filter(|line| line.starts_with("yarn-bare\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let input = unhex(f[1]);
        let ident = unhex(f[3]);
        let subpath = unhex(f[4]);
        assert_eq!(parse_bare_identifier(&input), (f[2] == "true").then_some((&ident[..], &subpath[..])), "{line}");
        count += 1;
    }
    assert_eq!(count, 791);

    let statuses =
        [PnpErrorGeneric, PnpErrorDependencyNotFound, PnpErrorUnfulfilledPeerDependency, PnpSuccess, PnpSkipped];
    let lines: Vec<_> = CASES.lines().filter(|line| line.starts_with("yarn-status\t")).collect();
    assert_eq!(lines.len(), statuses.len());
    for (line, status) in lines.into_iter().zip(statuses) {
        assert_eq!(line, format!("yarn-status\t{}\t{}", status as u8, status.is_error()));
    }
}

fn raw_manifest() -> PnpData {
    // Exercise byte paths that can't be expressed in JSON and a dangling locator.
    let mut m = PnpData { abs_path: b"/a/\xff".to_vec(), abs_dir_path: b"/a".to_vec(), ..Default::default() };
    for (location, ident) in [(b"./".as_slice(), b"".as_slice()), (b"./bad/", b"bad")] {
        m.package_locators_by_locations.insert(
            location.to_vec(),
            PnpPackageLocatorByLocation {
                locator: PnpIdentAndReference { ident: ident.to_vec(), ..Default::default() },
                discard_from_lookup: false,
            },
        );
    }
    for (ident, reference, location) in
        [(b"".as_slice(), b"".as_slice(), b"./".as_slice()), (b"\xff", b"\xfe", b"./\xfd/")]
    {
        let mut pkg = PnpPackage {
            package_location: location.to_vec(),
            package_dependencies: Default::default(),
            package_dependencies_range: Default::default(),
            discard_from_lookup: false,
        };
        if ident.is_empty() {
            pkg.package_dependencies
                .insert(b"\xff".to_vec(), PnpIdentAndReference { reference: b"\xfe".to_vec(), ..Default::default() });
        }
        m.package_registry_data.entry(ident.to_vec()).or_default().insert(reference.to_vec(), pkg);
    }
    m
}

#[test]
fn yarn_manifests() {
    let caches = cache::make_cache_set();
    let mut fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/");
    let mut manifest = None;
    let mut count = 0;
    let mut upstream = 0;
    let mut manifests = 0;
    for (i, line) in CASES.lines().enumerate().filter(|(_, line)| line.starts_with("yarn-")) {
        let n = i + 1;
        let f: Vec<_> = line.split('\t').collect();
        let logs = DebugLogs::default();
        let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        let options = config::Options {
            log_path_style: if f[0] == "yarn-manifest" && f[6] == "1" { logger::AbsPath } else { logger::RelPath },
            ..Default::default()
        };
        match f[0] {
            "yarn-raw" => manifest = Some(raw_manifest()),
            "yarn-manifest" => {
                let dir = unhex(f[1]);
                let file = unhex(f[2]);
                let contents = unhex(f[3]);
                let missing = f[4] == "true";
                let mode =
                    if f[5] == "1" { PnpReportErrorsAboutMissingFiles } else { PnpIgnoreErrorsAboutMissingFiles };
                let files = (!missing).then_some((file.clone(), contents.clone()));
                fs = if dir.starts_with(b"/") {
                    fs::mock_fs(files, fs::MockUnix, b"/")
                } else {
                    fs::mock_fs(files, fs::MockWindows, b"D:\\")
                };
                let r = ResolverQuery {
                    fs: fs.as_ref(),
                    caches: &caches,
                    options: &options,
                    debug_logs: Some(&logs),
                    log: &log,
                };
                let extracted = r.extract_yarn_pnp_data_from_json(&file, mode);
                assert_eq!(extracted.is_none(), missing, "line {n}");
                let empty_expr = js_ast::Expr::default();
                let empty_source = logger::Source::default();
                let (expr, source) = extracted.as_ref().map_or((&empty_expr, &empty_source), |(e, s)| (e.get(), s));
                assert_eq!(source.key_path.text, unhex(f[7]), "line {n}");
                assert_eq!(source.key_path.namespace, if missing { "" } else { "file" }, "line {n}");
                assert_eq!(source.contents.as_ref(), contents.as_slice(), "line {n}");
                assert_eq!(source.pretty_paths.abs.as_bytes(), unhex(f[8]), "line {n}");
                assert_eq!(source.pretty_paths.rel.as_bytes(), unhex(f[9]), "line {n}");
                assert_eq!(!matches!(expr.data, js_ast::E::EMissing(_)), f[10] == "true", "line {n}");
                assert_eq!(messages(&log.done()), f[11], "line {n}");
                assert_eq!(logs.notes().join("\n").as_bytes(), unhex(f[12]), "line {n}");
                let m = compile_yarn_pnp_data(&file, &dir, expr, source);
                assert_eq!(dump(&m), f[13], "line {n}");
                manifest = Some(m);
                manifests += 1;
            }
            "yarn-upstream" => {
                // Port of yarnpnp_test.go: TestYarnPnP. The Go oracle reads
                // testExpectations.json and re-marshals each manifest for us.
                let resolver = new_resolver(
                    config::BuildCall,
                    fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/"),
                    logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None),
                    std::sync::Arc::new(cache::make_cache_set()),
                    &mut config::Options::default(),
                );
                let r = resolver.manifest_query();
                let imported = unhex(f[2]);
                let result = r.resolve_to_unqualified(&imported, &unhex(f[3]), manifest.as_ref().unwrap());
                let mut observed = match result.status {
                    PnpSuccess => r.fs.join(&[&result.pkg_dir_path, &result.pkg_subpath]),
                    PnpSkipped => imported.clone(),
                    _ => b"error!".to_vec(),
                };
                // If a we aren't going through PnP, then we should just run the
                // normal node module resolution rules instead of throwing an error.
                // However, this test requires us to throw an error, which seems
                // incorrect. So we change the expected value of the test instead.
                let mut expected = unhex(f[4]);
                if f[1] == "shouldn't go through PnP when trying to resolve dependencies from packages covered by ignorePatternData" {
                    expected = imported;
                } else if observed != b"error!" && !observed.ends_with(b"/") {
                    // This is important for matching Yarn PnP's expectations in tests,
                    // but it's important for esbuild that the slash isn't present.
                    // Otherwise esbuild's implementation of node module resolution
                    // (which runs after Yarn PnP resolution) will fail. Specifically
                    // "foo/" will look for "foo/foo.js" instead of "foo/index.js".
                    observed.push(b'/');
                }
                assert_eq!(observed, expected, "{}", f[1]);
                upstream += 1;
            }
            "yarn-resolve" => {
                let r = ResolverQuery {
                    fs: fs.as_ref(),
                    caches: &caches,
                    options: &options,
                    debug_logs: Some(&logs),
                    log: &log,
                };
                let result = r.resolve_to_unqualified(&unhex(f[1]), &unhex(f[2]), manifest.as_ref().unwrap());
                assert_eq!(result.status as u8, f[3].parse::<u8>().unwrap(), "line {n}");
                assert_eq!(result.pkg_dir_path, unhex(f[4]), "line {n}");
                assert_eq!(result.pkg_ident, unhex(f[5]), "line {n}");
                assert_eq!(result.pkg_subpath, unhex(f[6]), "line {n}");
                assert_eq!(result.error_ident, unhex(f[7]), "line {n}");
                assert_eq!(result.error_range.loc.start, f[8].parse::<i32>().unwrap(), "line {n}");
                assert_eq!(result.error_range.len, f[9].parse::<i32>().unwrap(), "line {n}");
                assert_eq!(logs.notes().join("\n"), String::from_utf8(unhex(f[10])).unwrap(), "line {n}");
                count += 1;
            }
            _ => {}
        }
    }
    assert_eq!((manifests, count, upstream), (56, 253, 15));
}

fn dump(m: &PnpData) -> String {
    fn target(t: &PnpIdentAndReference) -> String {
        format!("{}:{}:{}:{}", hex(&t.ident), hex(&t.reference), t.span.loc.start, t.span.len)
    }
    let mut records = vec![format!("H:{}:{}", m.enable_top_level_fallback, hex(&m.invalid_ignore_pattern_data))];
    if let Some(regexp) = &m.ignore_pattern_data {
        records.push(format!("I:{}", hex(regexp.string())));
    }
    for (ident, refs) in &m.fallback_exclusion_list {
        records.push(format!("X:{}", hex(ident)));
        for reference in refs {
            records.push(format!("E:{}:{}", hex(ident), hex(reference)));
        }
    }
    for (ident, t) in &m.fallback_pool {
        records.push(format!("F:{}:{}", hex(ident), target(t)));
    }
    for (ident, refs) in &m.package_registry_data {
        records.push(format!("R:{}", hex(ident)));
        for (reference, p) in refs {
            records.push(format!(
                "P:{}:{}:{}:{}:{}:{}",
                hex(ident),
                hex(reference),
                hex(&p.package_location),
                p.discard_from_lookup,
                p.package_dependencies_range.loc.start,
                p.package_dependencies_range.len
            ));
            for (name, t) in &p.package_dependencies {
                records.push(format!("D:{}:{}:{}:{}", hex(ident), hex(reference), hex(name), target(t)));
            }
        }
    }
    for (loc, entry) in &m.package_locators_by_locations {
        records.push(format!("L:{}:{}:{}", hex(loc), entry.discard_from_lookup, target(&entry.locator)));
    }
    records.sort();
    records.join("|")
}

// Override MockFS's ReadFile to force a failure other than ENOENT. Use
// different original and canonical errors for the debug and user messages.
struct FailFS(std::sync::Arc<dyn fs::FS>);

impl fs::FS for FailFS {
    fn read_file(&self, path: &[u8]) -> Result<fs::SharedBytes, fs::ReadError> {
        Err(fs::ReadError {
            canonical_error: fs::Error::Other(b"permission denied".to_vec()),
            original_error: fs::Error::Other([b"open ".as_slice(), path, b": permission denied"].concat()),
        })
    }
    fn read_directory(&self, path: &[u8]) -> Result<fs::DirEntries, fs::ReadError> {
        self.0.read_directory(path)
    }
    fn open_file(&self, path: &[u8]) -> Result<Box<dyn fs::OpenedFile>, fs::ReadError> {
        self.0.open_file(path)
    }
    fn mod_key(&self, path: &[u8]) -> Result<fs::ModKey, fs::Error> {
        self.0.mod_key(path)
    }
    fn is_abs(&self, path: &[u8]) -> bool {
        self.0.is_abs(path)
    }
    fn abs(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.0.abs(path)
    }
    fn dir(&self, path: &[u8]) -> Vec<u8> {
        self.0.dir(path)
    }
    fn base(&self, path: &[u8]) -> Vec<u8> {
        self.0.base(path)
    }
    fn ext(&self, path: &[u8]) -> Vec<u8> {
        self.0.ext(path)
    }
    fn join(&self, parts: &[&[u8]]) -> Vec<u8> {
        self.0.join(parts)
    }
    fn cwd(&self) -> &[u8] {
        self.0.cwd()
    }
    fn rel(&self, base: &[u8], target: &[u8]) -> Option<Vec<u8>> {
        self.0.rel(base, target)
    }
    fn eval_symlinks(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.0.eval_symlinks(path)
    }
    fn kind(&self, dir: &[u8], base: &[u8]) -> (Vec<u8>, fs::EntryKind) {
        self.0.kind(dir, base)
    }
    fn watch_data(&self) -> fs::WatchData {
        self.0.watch_data()
    }
}

#[test]
fn yarn_read_error() {
    let fs = FailFS(fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/app"));
    let caches = cache::make_cache_set();
    let options = config::Options::default();
    let mut count = 0;
    for line in CASES.lines().filter(|line| line.starts_with("yarn-read-error\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let logs = DebugLogs::default();
        let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        let r = ResolverQuery { fs: &fs, log: &log, options: &options, caches: &caches, debug_logs: Some(&logs) };
        let mode = if f[2] == "1" { PnpReportErrorsAboutMissingFiles } else { PnpIgnoreErrorsAboutMissingFiles };
        let extracted = r.extract_yarn_pnp_data_from_json(&unhex(f[1]), mode);
        assert!(extracted.is_none() && f[3].is_empty());
        assert_eq!(messages(&log.done()), f[4]);
        assert_eq!(logs.notes().join("\n").as_bytes(), unhex(f[5]));
        count += 1;
    }
    assert_eq!(count, 2);
}

#[test]
fn yarn_pnp_extract_from_js() {
    let manifest_json = r#"{"packageRegistryData":[[null,[[null,{"packageLocation":"./","packageDependencies":[["foo","1.0.0"]]}]]],["foo",[["1.0.0",{"packageLocation":"./pkgs/foo/","packageDependencies":[["foo","1.0.0"]]}]]]]}"#;
    let pnp_cjs = format!(
        "const RAW_RUNTIME_STATE = {};\nfunction $$SETUP_STATE(hydrateRuntimeState) {{ return hydrateRuntimeState(JSON.parse(RAW_RUNTIME_STATE), {{}}); }}\n",
        go_std::strconv::quote(manifest_json.as_bytes()),
    );
    let mock = fs::mock_fs(
        [
            (&b"/app/.pnp.cjs"[..], pnp_cjs.as_bytes()),
            (&b"/app/src/index.js"[..], &b"import 'foo';"[..]),
            (&b"/app/pkgs/foo/index.js"[..], &b"export const x = 1;"[..]),
        ],
        fs::MockUnix,
        b"/app",
    );
    let mut log = logger::new_defer_log(logger::DeferLogAll, None);
    log.level = logger::LevelVerbose;
    let caches = std::sync::Arc::new(cache::make_cache_set());
    let mut opts = config::Options { extension_order: vec![".js".into()], ..Default::default() };
    let r = new_resolver(config::BuildCall, mock, log.clone(), caches, &mut opts);
    let (res, _meta) = r.resolve(b"/app/src", b"foo", ast::ImportStmt);
    let res = res.expect("resolved via .pnp.cjs");
    assert_eq!(res.path_pair.primary.text, b"/app/pkgs/foo/index.js");
    let msgs = log.done();
    let notes_text: Vec<String> = msgs.iter().flat_map(|m| m.notes.iter().map(|n| n.text.clone())).collect();
    assert!(
        notes_text.iter().any(|n| n.contains("Extracted JSON data from \"/app/.pnp.cjs\"")),
        "expected extraction debug note, got: {notes_text:?}"
    );
}
