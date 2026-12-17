//! Port of internal/bundler_tests/bundler_test.go.
//!
//! Bundling test results are stored in snapshot files in the "snapshots"
//! directory. Note: The reference is read-only. Only the upstream Go project
//! updates these files. We always compare, even if UPDATE_SNAPSHOTS is set.

use fs::MockKind::{self, MockUnix, MockWindows};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

mod upstream;

fn es(version: isize) -> compat::JSFeature {
    let target = compat::Semver { parts: vec![version], ..Default::default() };
    compat::unsupported_js_features(&[(compat::ES, target)].into())
}

fn assert_log(msgs: &[logger::Msg], expected: &str, stage: &str, name: &str, kind: MockKind) {
    let mut text = String::new();
    for msg in msgs {
        text.push_str(&msg.string(&logger::OutputOptions::default(), logger::TerminalInfo::default()));
    }
    if text != expected {
        panic!("{name}/{kind:?} {stage} log\n{}", test_util::diff(expected, &text, false));
    }
}

fn has_errors(msgs: &[logger::Msg]) -> bool {
    msgs.iter().any(|msg| msg.kind == logger::MsgKind::Error)
}

#[derive(Default)]
struct Bundled {
    files: &'static [(&'static str, &'static [u8])],
    entry_paths: &'static [&'static str],
    entry_paths_advanced: Vec<bundler::EntryPoint>,
    expected_scan_log: &'static str,
    expected_compile_log: &'static str,
    options: config::Options<'static>,
    debug_logs: bool,
    abs_working_dir: &'static str,
}

fn options(init: impl FnOnce(&mut config::Options<'static>)) -> config::Options<'static> {
    let mut options = config::Options::default();
    init(&mut options);
    options
}

struct Suite {
    contents: &'static str,
    expected_snapshots: OnceLock<BTreeMap<String, String>>,
}

impl Suite {
    const fn new(contents: &'static str) -> Self {
        Self { contents, expected_snapshots: OnceLock::new() }
    }

    // Note: Make fresh options for each platform. Go passes options by value,
    // but the Rust ASTs inside the options aren't Clone.
    fn expect_bundled(&self, name: &str, args: fn() -> Bundled) {
        self.expect_bundled_impl(name, args(), MockUnix, false);
        self.expect_bundled_impl(name, args(), MockWindows, true);
    }

    fn expect_bundled_unix(&self, name: &str, args: fn() -> Bundled) {
        self.expect_bundled_impl(name, args(), MockUnix, false);
    }

    fn expect_bundled_windows(&self, name: &str, args: fn() -> Bundled) {
        self.expect_bundled_impl(name, args(), MockWindows, false);
    }

    // Don't call this directly. Call the helpers above instead.
    fn expect_bundled_impl(&self, name: &str, args: Bundled, kind: MockKind, convert: bool) {
        // Handle conversion to Windows-style paths
        let path = |p: &str| if convert { unix2win(p) } else { p.to_owned() };
        let files = args.files.iter().map(|&(k, v)| (path(k), v));
        let mut cwd = path(args.abs_working_dir);
        let mut options = args.options;
        if convert {
            for p in &mut options.inject_paths {
                *p = unix2win(p);
            }
            for v in options.package_aliases.values_mut() {
                if v.starts_with('/') {
                    *v = unix2win(v);
                }
            }
            let exact = &mut options.external_settings.post_resolve.exact;
            *exact = exact.drain().map(|(k, v)| (unix2win(&k), v)).collect();
            options.abs_output_file = unix2win(&options.abs_output_file);
            options.abs_output_base = unix2win(&options.abs_output_base);
            options.abs_output_dir = unix2win(&options.abs_output_dir);
            options.ts_config_path = unix2win(&options.ts_config_path);
        }

        // Prepare the options
        if options.extension_order.is_empty() {
            options.extension_order = [".tsx", ".ts", ".jsx", ".js", ".css", ".json"].map(String::from).into();
        }
        if !options.abs_output_file.is_empty() {
            let dir = |p: &str| String::from_utf8(go_std::path::dir(p.as_bytes()).into_owned()).unwrap();
            options.abs_output_dir = if kind == MockWindows {
                unix2win(&dir(&win2unix(&options.abs_output_file)))
            } else {
                dir(&options.abs_output_file)
            };
        }
        if options.mode == config::ModeBundle
            || (options.mode == config::ModeConvertFormat && options.output_format == config::FormatIIFE)
        {
            // Apply this default to all tests since it was not configurable when the tests were written
            options.tree_shaking = true;
        }
        if options.mode == config::ModeBundle && options.output_format == config::FormatPreserve {
            // The format can't be "preserve" while bundling
            options.output_format = config::FormatESModule;
        }
        let log_kind = if args.debug_logs { logger::DeferLogAll } else { logger::DeferLogNoVerboseOrDebug };
        let mut entry_points = Vec::with_capacity(args.entry_paths.len() + args.entry_paths_advanced.len());
        for entry in args.entry_paths {
            entry_points.push(bundler::EntryPoint { input_path: path(entry).into_bytes(), ..Default::default() });
        }
        entry_points.extend(args.entry_paths_advanced);
        if cwd.is_empty() {
            cwd = if kind == MockWindows { "C:\\" } else { "/" }.into();
        }
        if options.abs_output_dir.is_empty() {
            options.abs_output_dir.clone_from(&cwd); // Match the behavior of the API in this case
        }

        // Run the bundler
        let log = logger::new_defer_log(log_kind, Default::default());
        let caches = Arc::new(cache::make_cache_set());
        let mock_fs = fs::mock_fs(files, kind, cwd.as_bytes());
        options.omit_runtime_for_tests = true;
        let mut timer = helpers::Timer::default();
        let bundle =
            bundler::scan_bundle(config::BuildCall, log.clone(), mock_fs, caches, &entry_points, options, &mut timer);
        let msgs = log.done();
        assert_log(&msgs, args.expected_scan_log, "scan", name, kind);

        // Stop now if there were any errors during the scan
        if has_errors(&msgs) {
            return;
        }

        let log = logger::new_defer_log(log_kind, Default::default());
        let (results, metafile_json) = bundle.compile(log.clone(), &mut timer, None, &mut linker::link_bundle);
        let msgs = log.done();
        assert_log(&msgs, args.expected_compile_log, "compile", name, kind);

        // Stop now if there were any errors during the compile
        if has_errors(&msgs) {
            return;
        }

        // Don't include source maps in results since they are just noise. Source
        // map validity is tested separately in a test that uses Mozilla's source
        // map parsing library.
        let mut generated = Vec::new();
        for result in results {
            if !generated.is_empty() {
                generated.push(b'\n');
            }
            let mut path = String::from_utf8(result.abs_path).unwrap();
            if kind == MockWindows {
                path = win2unix(&path);
            }
            generated.extend_from_slice(format!("---------- {path} ----------\n").as_bytes());
            generated.extend_from_slice(&result.contents);
        }
        if !metafile_json.is_empty() {
            generated.extend_from_slice(b"---------- metafile.json ----------\n");
            generated.extend_from_slice(metafile_json.as_bytes());
        }
        self.compare_snapshot(name, kind, &generated);
    }

    fn snapshots(&self) -> &BTreeMap<String, String> {
        const SPLITTER: &str = "\n================================================================================\n";
        // Initialize the test suite during the first test
        self.expected_snapshots.get_or_init(|| {
            let mut snapshots = BTreeMap::new();
            // Replacing CRLF with LF is necessary to fix tests in GitHub actions,
            // which for some reason check out the source code in CRLF mode.
            for part in self.contents.replace("\r\n", "\n").split(SPLITTER) {
                let (key, value) = part.split_once('\n').unwrap_or((part, ""));
                assert!(snapshots.insert(key.to_owned(), value.to_owned()).is_none(), "duplicate snapshot {key}");
            }
            snapshots
        })
    }

    fn compare_snapshot(&self, name: &str, kind: MockKind, generated: &[u8]) {
        let expected = self.snapshots().get(name).unwrap_or_else(|| panic!("No snapshot saved for {name}"));
        if generated != expected.as_bytes() {
            let observed = std::str::from_utf8(generated).unwrap_or_else(|e| panic!("{name}/{kind:?}: {e}"));
            panic!("{name}/{kind:?}\n{}", test_util::diff(expected, observed, false));
        }
    }

    // Note: Rust's test runner has no TestMain and supports filtering tests.
    // Compare against the keys reached by the full Go run at generation time.
    fn validate_snapshots(&self, names: &[&str]) {
        assert_eq!(self.snapshots().keys().collect::<Vec<_>>(), names);
    }
}

fn win2unix(p: &str) -> String {
    let p = if p.starts_with("C:\\") { &p[2..] } else { p };
    p.replace('\\', "/")
}

fn unix2win(p: &str) -> String {
    let p = p.replace('/', "\\");
    if p.starts_with('\\') {
        format!("C:{p}")
    } else {
        p
    }
}

// The onResolve callback in TestWarningsInsideNodeModules.
fn node_modules_plugin(filter: &str) -> config::Plugin {
    config::Plugin {
        on_resolve: vec![config::OnResolve {
            filter: config::Regexp::compile(filter).unwrap(),
            callback: Arc::new(|args| config::OnResolveResult {
                path: logger::Path {
                    text: args.path.replacen("@plugin/", "/plugin-dir/node_modules/", 1).into_bytes(),
                    namespace: "file".into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
            name: String::new(),
            namespace: String::new(),
        }],
        ..Default::default()
    }
}
