use std::fs::{self as std_fs, FileTimes};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use esbuild_cache::{make_cache_set, FSCache, SourceIndexJSStubForCSS, SourceIndexNormal};
use fs::{
    real_fs, DirEntries, EntryKind, Error, ModKey, OpenedFile, ReadError, RealFSOptions, SharedBytes, WatchData, FS,
};
use logger::Path;

struct CountingFS {
    inner: Arc<dyn FS>,
    read_calls: AtomicUsize,
    mod_key_calls: AtomicUsize,
    fixed_mod_key: Option<ModKey>,
}

impl CountingFS {
    fn new(inner: Arc<dyn FS>) -> Self {
        Self { inner, read_calls: AtomicUsize::new(0), mod_key_calls: AtomicUsize::new(0), fixed_mod_key: None }
    }
}

impl FS for CountingFS {
    fn read_directory(&self, path: &[u8]) -> Result<DirEntries, ReadError> {
        self.inner.read_directory(path)
    }

    fn read_file(&self, path: &[u8]) -> Result<SharedBytes, ReadError> {
        self.read_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.read_file(path)
    }

    fn open_file(&self, path: &[u8]) -> Result<Box<dyn OpenedFile>, ReadError> {
        self.inner.open_file(path)
    }

    fn mod_key(&self, path: &[u8]) -> Result<ModKey, Error> {
        self.mod_key_calls.fetch_add(1, Ordering::SeqCst);
        self.fixed_mod_key.map_or_else(|| self.inner.mod_key(path), Ok)
    }

    fn is_abs(&self, path: &[u8]) -> bool {
        self.inner.is_abs(path)
    }
    fn abs(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.inner.abs(path)
    }
    fn dir(&self, path: &[u8]) -> Vec<u8> {
        self.inner.dir(path)
    }
    fn base(&self, path: &[u8]) -> Vec<u8> {
        self.inner.base(path)
    }
    fn ext(&self, path: &[u8]) -> Vec<u8> {
        self.inner.ext(path)
    }
    fn join(&self, parts: &[&[u8]]) -> Vec<u8> {
        self.inner.join(parts)
    }
    fn cwd(&self) -> &[u8] {
        self.inner.cwd()
    }
    fn rel(&self, base: &[u8], target: &[u8]) -> Option<Vec<u8>> {
        self.inner.rel(base, target)
    }
    fn eval_symlinks(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.inner.eval_symlinks(path)
    }
    fn kind(&self, dir: &[u8], base: &[u8]) -> (Vec<u8>, EntryKind) {
        self.inner.kind(dir, base)
    }
    fn watch_data(&self) -> WatchData {
        self.inner.watch_data()
    }
}

fn set_mtime(path: &std::path::Path, unix_secs: u64) {
    let t = UNIX_EPOCH + Duration::from_secs(unix_secs);
    let file = std_fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_times(FileTimes::new().set_accessed(t).set_modified(t)).unwrap();
}

#[test]
fn fs_cache_hits_and_invalidates_by_mod_key() {
    let unique = format!(
        "esbuild-cache-unit-{}-{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
    );
    let root = std::env::temp_dir().join(unique);
    std_fs::create_dir_all(&root).unwrap();
    let root_bytes = fs::os_bytes(root.clone().into_os_string());
    let rfs = real_fs(RealFSOptions { abs_working_dir: root_bytes, ..Default::default() }).unwrap();
    let fs = CountingFS::new(rfs);
    let cache = FSCache::new();

    let a_path = root.join("a.js");
    let a_bytes = fs::os_bytes(a_path.clone().into_os_string());
    std_fs::write(&a_path, b"first").unwrap();
    set_mtime(&a_path, 1577836800);

    // Initial read populates cache
    assert_eq!(&*cache.read_file(&fs, &a_bytes).unwrap(), b"first");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 1);

    // Second read with identical usable ModKey hits cache without calling fs.read_file
    assert_eq!(&*cache.read_file(&fs, &a_bytes).unwrap(), b"first");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 1);

    // Changing mtime only invalidates cache and re-reads
    set_mtime(&a_path, 1577923200);
    assert_eq!(&*cache.read_file(&fs, &a_bytes).unwrap(), b"first");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 2);

    // Changing contents invalidates cache and reads new contents
    std_fs::write(&a_path, b"second").unwrap();
    set_mtime(&a_path, 1578009600);
    assert_eq!(&*cache.read_file(&fs, &a_bytes).unwrap(), b"second");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 3);

    // Brand-new file (unusable ModKey) never serves stale cache
    let b_path = root.join("b.js");
    let b_bytes = fs::os_bytes(b_path.clone().into_os_string());
    std_fs::write(&b_path, b"v1").unwrap();
    assert_eq!(&*cache.read_file(&fs, &b_bytes).unwrap(), b"v1");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 4);
    std_fs::write(&b_path, b"v2").unwrap();
    assert_eq!(&*cache.read_file(&fs, &b_bytes).unwrap(), b"v2");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 5);

    // File disappearing returns error rather than stale cache
    std_fs::remove_file(&a_path).unwrap();
    assert!(cache.read_file(&fs, &a_bytes).is_err());
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 6);

    let _ = std_fs::remove_dir_all(&root);
}

#[test]
fn fs_cache_distinguishes_non_utf8_paths_with_the_same_mod_key() {
    let files: &[(&[u8], &[u8])] = &[(b"/\xff", b"ff"), (b"/\xfe", b"fe"), ("/\u{fffd}".as_bytes(), b"replacement")];
    let mut fs = CountingFS::new(fs::mock_fs(files.iter().copied(), fs::MockUnix, b"/"));
    // MockFS normally reports an unusable key, so it never hits the cache.
    fs.fixed_mod_key = Some(ModKey::default());
    let cache = FSCache::new();
    for _ in 0..2 {
        for &(path, expected) in files {
            assert_eq!(&*cache.read_file(&fs, path).unwrap(), expected);
        }
        assert_eq!(fs.read_calls.load(Ordering::SeqCst), files.len());
    }
}

#[test]
fn source_index_cache_basics() {
    let cs = make_cache_set();
    assert_eq!(cs.source_index_cache.len_hint(), 17);
    let p = Path { text: b"/a.js".to_vec(), namespace: "file".into(), ..Default::default() };
    let i1 = cs.source_index_cache.get(p.clone(), SourceIndexNormal);
    let i2 = cs.source_index_cache.get(p.clone(), SourceIndexNormal);
    let i3 = cs.source_index_cache.get(p, SourceIndexJSStubForCSS);
    let g1 = cs.source_index_cache.get_glob(i1, 0);
    let g2 = cs.source_index_cache.get_glob(i1, 0);
    let g3 = cs.source_index_cache.get_glob(i1, 1);
    assert_eq!(i1, 1);
    assert_eq!(i2, 1);
    assert_eq!(i3, 2);
    assert_eq!(g1, 3);
    assert_eq!(g2, 3);
    assert_eq!(g3, 4);
    assert_eq!(cs.source_index_cache.len_hint(), 21);
}

#[test]
fn css_cache_and_json_cache_hits_and_msg_replay() {
    let cs = make_cache_set();

    // JSONCache: cache hit reuses the exact Arc and replays diagnostics
    let bad_json = test_util::source_for_test("{ invalid");
    let log1 = logger::new_defer_log(logger::DeferLogAll, None);
    let (expr1, ok1) = cs.json_cache.parse(&log1, &bad_json, js_parser::JSONOptions::default());
    let msgs1 = log1.done();
    assert!(!ok1);
    assert!(!msgs1.is_empty());

    let log2 = logger::new_defer_log(logger::DeferLogAll, None);
    let (expr2, ok2) = cs.json_cache.parse(&log2, &bad_json, js_parser::JSONOptions::default());
    let msgs2 = log2.done();
    assert!(!ok2);
    assert!(Arc::ptr_eq(&expr1, &expr2));
    assert_eq!(msgs1.len(), msgs2.len());
    assert_eq!(msgs1[0].data.text, msgs2[0].data.text);

    // Changing contents invalidates cache
    let good_json = test_util::source_for_test(r#"{"a": 1}"#);
    let log3 = logger::new_defer_log(logger::DeferLogAll, None);
    let (expr3, ok3) = cs.json_cache.parse(&log3, &good_json, js_parser::JSONOptions::default());
    assert!(ok3);
    assert!(log3.done().is_empty());
    assert!(!Arc::ptr_eq(&expr1, &expr3));
    assert!(matches!(expr3.get().data, js_ast::E::EObject(_)));

    // CSSCache: cache hit reuses exact Arc and replays warnings; changing options invalidates
    let css_src = test_util::source_for_test("a { color: #ff0000 } @import 'late.css';");
    let log_c1 = logger::new_defer_log(logger::DeferLogAll, None);
    let css1 = cs.css_cache.parse(&log_c1, &css_src, css_parser::Options::default());
    let cmsgs1 = log_c1.done();
    assert!(!cmsgs1.is_empty());

    let log_c2 = logger::new_defer_log(logger::DeferLogAll, None);
    let css2 = cs.css_cache.parse(&log_c2, &css_src, css_parser::Options::default());
    let cmsgs2 = log_c2.done();
    assert!(Arc::ptr_eq(&css1, &css2));
    assert_eq!(cmsgs1.len(), cmsgs2.len());
    assert_eq!(css1.get().rules.len(), css2.get().rules.len());

    let min_opts = css_parser::options_from_config(
        config::LoaderCSS,
        &config::Options { minify_syntax: true, ..Default::default() },
    );
    let log_c3 = logger::new_defer_log(logger::DeferLogAll, None);
    let css3 = cs.css_cache.parse(&log_c3, &css_src, min_opts);
    let _ = log_c3.done();
    assert!(!Arc::ptr_eq(&css1, &css3));
}

#[test]
fn js_cache_hits_misses_and_msg_replay() {
    let cs = make_cache_set();

    // Cache hit reuses exact Arc and replays syntax errors
    let bad_js = test_util::source_for_test("export const = ;");
    let opts = js_parser::Options::default();
    let log1 = logger::new_defer_log(logger::DeferLogAll, None);
    let (ast1, ok1) = cs.js_cache.parse(&log1, &bad_js, &opts);
    let msgs1 = log1.done();
    assert!(!ok1);
    assert!(!msgs1.is_empty());

    let log2 = logger::new_defer_log(logger::DeferLogAll, None);
    let (ast2, ok2) = cs.js_cache.parse(&log2, &bad_js, &opts);
    let msgs2 = log2.done();
    assert!(!ok2);
    assert!(Arc::ptr_eq(&ast1, &ast2));
    assert_eq!(msgs1.len(), msgs2.len());
    assert_eq!(msgs1[0].data.text, msgs2[0].data.text);

    // Changing contents invalidates cache and parses cleanly
    let good_js = test_util::source_for_test("export const answer = 42;");
    let log3 = logger::new_defer_log(logger::DeferLogAll, None);
    let (ast3, ok3) = cs.js_cache.parse(&log3, &good_js, &opts);
    assert!(ok3);
    assert!(log3.done().is_empty());
    assert!(!Arc::ptr_eq(&ast1, &ast3));
    assert!(ast3.get().named_exports.contains_key("answer"));

    // Changing options invalidates cache
    let min_cfg = config::Options { minify_syntax: true, ..Default::default() };
    let min_opts = js_parser::options_from_config(&min_cfg);
    let log4 = logger::new_defer_log(logger::DeferLogAll, None);
    let (ast4, ok4) = cs.js_cache.parse(&log4, &good_js, &min_opts);
    assert!(ok4);
    assert!(log4.done().is_empty());
    assert!(!Arc::ptr_eq(&ast3, &ast4));
}
