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
}

impl CountingFS {
    fn new(inner: Arc<dyn FS>) -> Self {
        Self { inner, read_calls: AtomicUsize::new(0), mod_key_calls: AtomicUsize::new(0) }
    }
}

impl FS for CountingFS {
    fn read_directory(&self, path: &str) -> Result<DirEntries, ReadError> {
        self.inner.read_directory(path)
    }

    fn read_file(&self, path: &str) -> Result<SharedBytes, ReadError> {
        self.read_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.read_file(path)
    }

    fn open_file(&self, path: &str) -> Result<Box<dyn OpenedFile>, ReadError> {
        self.inner.open_file(path)
    }

    fn mod_key(&self, path: &str) -> Result<ModKey, Error> {
        self.mod_key_calls.fetch_add(1, Ordering::SeqCst);
        self.inner.mod_key(path)
    }

    fn is_abs(&self, path: &str) -> bool {
        self.inner.is_abs(path)
    }
    fn abs(&self, path: &str) -> Option<String> {
        self.inner.abs(path)
    }
    fn dir(&self, path: &str) -> String {
        self.inner.dir(path)
    }
    fn base(&self, path: &str) -> String {
        self.inner.base(path)
    }
    fn ext(&self, path: &str) -> String {
        self.inner.ext(path)
    }
    fn join(&self, parts: &[&str]) -> String {
        self.inner.join(parts)
    }
    fn cwd(&self) -> &str {
        self.inner.cwd()
    }
    fn rel(&self, base: &str, target: &str) -> Option<String> {
        self.inner.rel(base, target)
    }
    fn eval_symlinks(&self, path: &str) -> Option<String> {
        self.inner.eval_symlinks(path)
    }
    fn kind(&self, dir: &str, base: &str) -> (String, EntryKind) {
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
    let root_str = root.to_string_lossy().into_owned();
    let rfs = real_fs(RealFSOptions { abs_working_dir: root_str, ..Default::default() }).unwrap();
    let fs = CountingFS::new(rfs);
    let cache = FSCache::new();

    let a_path = root.join("a.js");
    let a_str = a_path.to_string_lossy().into_owned();
    std_fs::write(&a_path, b"first").unwrap();
    set_mtime(&a_path, 1577836800);

    // Initial read populates cache
    assert_eq!(&*cache.read_file(&fs, &a_str).unwrap(), b"first");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 1);

    // Second read with identical usable ModKey hits cache without calling fs.read_file
    assert_eq!(&*cache.read_file(&fs, &a_str).unwrap(), b"first");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 1);

    // Changing mtime only invalidates cache and re-reads
    set_mtime(&a_path, 1577923200);
    assert_eq!(&*cache.read_file(&fs, &a_str).unwrap(), b"first");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 2);

    // Changing contents invalidates cache and reads new contents
    std_fs::write(&a_path, b"second").unwrap();
    set_mtime(&a_path, 1578009600);
    assert_eq!(&*cache.read_file(&fs, &a_str).unwrap(), b"second");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 3);

    // Brand-new file (unusable ModKey) never serves stale cache
    let b_path = root.join("b.js");
    let b_str = b_path.to_string_lossy().into_owned();
    std_fs::write(&b_path, b"v1").unwrap();
    assert_eq!(&*cache.read_file(&fs, &b_str).unwrap(), b"v1");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 4);
    std_fs::write(&b_path, b"v2").unwrap();
    assert_eq!(&*cache.read_file(&fs, &b_str).unwrap(), b"v2");
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 5);

    // File disappearing returns error rather than stale cache
    std_fs::remove_file(&a_path).unwrap();
    assert!(cache.read_file(&fs, &a_str).is_err());
    assert_eq!(fs.read_calls.load(Ordering::SeqCst), 6);

    let _ = std_fs::remove_dir_all(&root);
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
