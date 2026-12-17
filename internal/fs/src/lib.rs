//! Port of esbuild's Go package "internal/fs".
//!
//! Most of esbuild's internals use this file system abstraction instead of
//! using native file system APIs. This lets us easily mock the file system
//! for tests and also implement Yarn's virtual ".zip" file system overlay.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

pub use go_std::SharedBytes;

mod error;
mod filepath;
mod fs_mock;
mod fs_real;
mod fs_zip;
mod zip;

#[cfg(unix)]
#[path = "modkey_unix.rs"]
mod modkey;
#[cfg(not(unix))]
#[path = "modkey_other.rs"]
mod modkey;

pub use error::*;
pub use fs_mock::*;
pub use fs_real::*;
pub use fs_zip::parse_yarn_pnp_virtual_path;

// Go constants are package-level names (e.g. "fs.DirEntry"). Enum variants
// keep their Go names and are re-exported here so that they can be referred
// to the same way (e.g. "fs::DirEntry").
pub use EntryKind::*;
pub use MockKind::*;

// This is only public so that it can be tested from outside this crate
#[doc(hidden)]
pub use filepath::GoFilepath;

// Only directory lookup keys are folded. Go's strings.ToLower decodes each
// malformed byte as its own RuneError. Keep the original name on the entry.
fn lower_key(name: &[u8]) -> Vec<u8> {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    go_std::strings::to_lower(&go_std::utf8::to_string_like_go(name)).into_bytes()
}

/// Convert a Go path at the OS boundary. Unix paths are arbitrary bytes.
#[cfg(unix)]
pub fn os_path(path: &[u8]) -> Cow<'_, Path> {
    use std::os::unix::ffi::OsStrExt;
    Cow::Borrowed(Path::new(std::ffi::OsStr::from_bytes(path)))
}

#[cfg(unix)]
pub fn os_bytes(path: OsString) -> Vec<u8> {
    use std::os::unix::ffi::OsStringExt;
    path.into_vec()
}

// Note: Non-Unix platforms have no general raw byte path API. Decode only
// here, using Go's one replacement character per malformed byte.
#[cfg(not(unix))]
pub fn os_path(path: &[u8]) -> Cow<'_, Path> {
    match go_std::utf8::to_string_like_go(path) {
        Cow::Borrowed(text) => Cow::Borrowed(Path::new(text)),
        Cow::Owned(text) => Cow::Owned(text.into()),
    }
}

#[cfg(not(unix))]
pub fn os_bytes(path: OsString) -> Vec<u8> {
    path.into_string().unwrap_or_else(|s| s.to_string_lossy().into_owned()).into_bytes()
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum EntryKind {
    /// The Go code uses the zero value for an entry that couldn't be examined
    /// (for example a symbolic link that doesn't point to anything)
    #[default]
    NoEntry = 0,
    DirEntry = 1,
    FileEntry = 2,
}

#[derive(Debug)]
pub struct Entry {
    dir: Arc<[u8]>,
    base: Vec<u8>,

    // This is the "symlink" and "kind" from the Go struct. They are filled
    // in the first time they are needed (the Go code has a "needStat" flag
    // and a mutex for that).
    stat: OnceLock<(Vec<u8>, EntryKind)>,
}

impl Entry {
    pub(crate) fn new_lazy(dir: Arc<[u8]>, base: Vec<u8>) -> Entry {
        Entry { dir, base, stat: OnceLock::new() }
    }

    pub(crate) fn new(dir: Arc<[u8]>, base: Vec<u8>, kind: EntryKind) -> Entry {
        Entry { dir, base, stat: OnceLock::from((Vec::new(), kind)) }
    }

    fn stat(&self, fs: &dyn FS) -> &(Vec<u8>, EntryKind) {
        self.stat.get_or_init(|| fs.kind(&self.dir, &self.base))
    }

    pub fn kind(&self, fs: &dyn FS) -> EntryKind {
        self.stat(fs).1
    }

    pub fn symlink(&self, fs: &dyn FS) -> &[u8] {
        &self.stat(fs).0
    }

    /// The name of this entry with its original case
    pub fn base(&self) -> &[u8] {
        &self.base
    }
}

#[derive(Default, Debug)]
pub(crate) struct AccessedEntries {
    pub(crate) state: Mutex<AccessedEntriesState>,
}

#[derive(Default, Debug)]
pub(crate) struct AccessedEntriesState {
    pub(crate) was_present: HashMap<Vec<u8>, bool>,

    // If this is nil, "sorted_keys()" was not accessed. This means we should
    // check for whether this directory has changed or not by seeing if any of
    // the entries in the "was_present" map have changed in "present or not"
    // status, since the only access was to individual entries via "get()".
    //
    // If this is non-nil, "sorted_keys()" was accessed. This means we should
    // check for whether this directory has changed or not by checking the
    // "all_entries" array for equality with the existing entries list, since the
    // code asked for all entries and may have used the presence or absence of
    // entries in that list.
    //
    // The goal of having these two checks is to be as narrow as possible to
    // avoid unnecessary rebuilds. If only "get()" is called on a few entries,
    // then we won't invalidate the build if random unrelated entries are added
    // or removed. But if "sorted_keys()" is called, we need to invalidate the
    // build if anything about the set of entries in this directory is changed.
    pub(crate) all_entries: Option<Vec<Vec<u8>>>,
}

/// Like the Go version, this is cheap to copy and all copies share the same
/// immutable map of entries
#[derive(Clone, Default, Debug)]
pub struct DirEntries {
    pub(crate) data: Option<Arc<HashMap<Vec<u8>, Arc<Entry>>>>,
    pub(crate) accessed_entries: Option<Arc<AccessedEntries>>,
    pub(crate) dir: Arc<[u8]>,
}

pub fn make_empty_dir_entries(dir: &[u8]) -> DirEntries {
    DirEntries { dir: Arc::from(dir), data: Some(Arc::new(HashMap::new())), accessed_entries: None }
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct DifferentCase {
    pub dir: Vec<u8>,
    pub query: Vec<u8>,
    pub actual: Vec<u8>,
}

impl DirEntries {
    pub fn get(&self, query: &[u8]) -> (Option<&Arc<Entry>>, Option<DifferentCase>) {
        if let Some(data) = &self.data {
            let key = lower_key(query);
            let entry = data.get(&key);

            // Track whether this specific entry was present or absent for watch mode
            if let Some(accessed) = &self.accessed_entries {
                lock(&accessed.state).was_present.insert(key, entry.is_some());
            }

            if let Some(entry) = entry {
                if entry.base != query {
                    return (
                        Some(entry),
                        Some(DifferentCase {
                            dir: self.dir.to_vec(),
                            query: query.to_vec(),
                            actual: entry.base.clone(),
                        }),
                    );
                }
                return (Some(entry), None);
            }
        }

        (None, None)
    }

    /// This function lets you "peek" at the number of entries without watch mode
    /// considering the number of entries as having been observed. This is used when
    /// generating debug log messages to log the number of entries without causing
    /// watch mode to rebuild when the number of entries has been changed.
    pub fn peek_entry_count(&self) -> usize {
        match &self.data {
            Some(data) => data.len(),
            None => 0,
        }
    }

    pub fn sorted_keys(&self) -> Vec<Vec<u8>> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let mut keys: Vec<Vec<u8>> = data.values().map(|entry| entry.base.clone()).collect();
        keys.sort();

        // Track the exact set of all entries for watch mode
        if let Some(accessed) = &self.accessed_entries {
            lock(&accessed.state).all_entries = Some(keys.clone());
        }

        keys
    }
}

pub trait OpenedFile: Send {
    fn len(&self) -> usize;
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn read(&mut self, start: usize, end: usize) -> Result<Vec<u8>, Error>;
    fn close(&mut self) -> Result<(), Error>;
}

pub struct InMemoryOpenedFile {
    pub contents: SharedBytes,
}

impl OpenedFile for InMemoryOpenedFile {
    fn len(&self) -> usize {
        self.contents.len()
    }

    fn read(&mut self, start: usize, end: usize) -> Result<Vec<u8>, Error> {
        Ok(self.contents[start..end].to_vec())
    }

    fn close(&mut self) -> Result<(), Error> {
        Ok(())
    }
}

/// The Go version of this is an interface, and values of it are passed
/// around as "Arc<dyn FS>" here.
///
/// Where the Go methods return a canonical error and an original error,
/// these return a "ReadError" that has both. Where they return a string and
/// a boolean for success, these return an "Option".
/// Paths, like Go strings, can contain arbitrary bytes.
pub trait FS: Send + Sync {
    /// The returned map is immutable and is cached across invocations. Do not
    /// mutate it.
    fn read_directory(&self, path: &[u8]) -> Result<DirEntries, ReadError>;

    /// Like a Go string, the contents are a sequence of bytes that isn't
    /// necessarily valid UTF-8
    fn read_file(&self, path: &[u8]) -> Result<SharedBytes, ReadError>;
    fn open_file(&self, path: &[u8]) -> Result<Box<dyn OpenedFile>, ReadError>;

    /// This is a key made from the information returned by "stat". It is intended
    /// to be different if the file has been edited, and to otherwise be equal if
    /// the file has not been edited. It should usually work, but no guarantees.
    ///
    /// See https://apenwarr.ca/log/20181113 for more information about why this
    /// can be broken. For example, writing to a file with mmap on WSL on Windows
    /// won't change this key. Hopefully this isn't too much of an issue.
    ///
    /// Additional reading:
    /// - https://github.com/npm/npm/pull/20027
    /// - https://github.com/golang/go/commit/7dea509703eb5ad66a35628b12a678110fbb1f72
    fn mod_key(&self, path: &[u8]) -> Result<ModKey, Error>;

    // This is part of the interface because the mock interface used for tests
    // should not depend on file system behavior (i.e. different slashes for
    // Windows) while the real interface should.
    fn is_abs(&self, path: &[u8]) -> bool;
    fn abs(&self, path: &[u8]) -> Option<Vec<u8>>;
    fn dir(&self, path: &[u8]) -> Vec<u8>;
    fn base(&self, path: &[u8]) -> Vec<u8>;
    fn ext(&self, path: &[u8]) -> Vec<u8>;
    fn join(&self, parts: &[&[u8]]) -> Vec<u8>;
    fn cwd(&self) -> &[u8];
    fn rel(&self, base: &[u8], target: &[u8]) -> Option<Vec<u8>>;
    fn eval_symlinks(&self, path: &[u8]) -> Option<Vec<u8>>;

    /// This is used in the implementation of "Entry". It returns the target
    /// of the symbolic link (if it is one) and the kind of the entry.
    #[doc(hidden)]
    fn kind(&self, dir: &[u8], base: &[u8]) -> (Vec<u8>, EntryKind);

    /// This is a set of all files used and all directories checked. The build
    /// must be invalidated if any of these watched files change.
    fn watch_data(&self) -> WatchData;
}

#[derive(Default)]
pub struct WatchData {
    /// These functions return a non-empty path if the file system
    /// entry has been modified. For files, the returned path is the same as the
    /// file path. For directories, the returned path is either the directory
    /// itself or a file in the directory that was changed.
    pub paths: HashMap<Vec<u8>, Box<dyn Fn() -> Vec<u8> + Send + Sync>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct ModKey {
    // What gets filled in here is OS-dependent
    pub(crate) inode: u64,
    pub(crate) size: i64,
    pub(crate) mtime_sec: i64,
    pub(crate) mtime_nsec: i64,
    pub(crate) mode: u32,
    pub(crate) uid: u32,
}

// Some file systems have a time resolution of only a few seconds. If a mtime
// value is too new, we won't be able to tell if it has been recently modified
// or not. So we only use mtimes for comparison if they are sufficiently old.
// Apparently the FAT file system has a resolution of two seconds according to
// this article: https://en.wikipedia.org/wiki/Stat_(system_call).
pub(crate) const MOD_KEY_SAFETY_GAP: i64 = 3; // In seconds

// Limit the number of files open simultaneously to avoid ulimit issues
const FILE_OPEN_LIMIT: usize = 32;
static FILE_OPEN_COUNT: Mutex<usize> = Mutex::new(0);
static FILE_OPEN_CONDVAR: Condvar = Condvar::new();

pub fn before_file_open() {
    // This will block if the number of open files is already at the limit
    let mut count = lock(&FILE_OPEN_COUNT);
    while *count >= FILE_OPEN_LIMIT {
        count = FILE_OPEN_CONDVAR.wait(count).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    *count += 1;
}

pub fn after_file_close() {
    *lock(&FILE_OPEN_COUNT) -= 1;
    FILE_OPEN_CONDVAR.notify_one();
}

// The equivalent of "BeforeFileOpen()" followed by "defer AfterFileClose()"
pub(crate) struct FileOpenGuard;

impl FileOpenGuard {
    pub(crate) fn new() -> FileOpenGuard {
        before_file_open();
        FileOpenGuard
    }
}

impl Drop for FileOpenGuard {
    fn drop(&mut self) {
        after_file_close();
    }
}

/// Note: The Go version also has a hack for WebAssembly builds, which assume
/// that they are running on Windows if the "C:\\" directory exists (to work
/// around https://github.com/golang/go/issues/43768). There is no WebAssembly
/// build of this port that can access the file system yet, so that's not here.
pub fn check_if_windows() -> bool {
    cfg!(windows)
}

/// This is a fork of Go's "os.MkdirAll". The Go version exists to work around
/// bugs with the WebAssembly build target, and it's kept because it goes
/// through the "FS" abstraction to find the parent directory.
pub fn mkdir_all(fs: &dyn FS, path: &[u8], perm: u32) -> Result<(), Error> {
    // Run "join" once to run "clean" on the path, which removes trailing slashes
    mkdir_all_impl(fs, &fs.join(&[path]), perm)
}

fn mkdir_all_impl(fs: &dyn FS, path: &[u8], perm: u32) -> Result<(), Error> {
    let native = os_path(path);
    // Fast path: if we can tell whether path is a directory or file, stop with success or error.
    if let Ok(dir) = std::fs::metadata(&native) {
        if dir.is_dir() {
            return Ok(());
        }
        return Err(Error::PathError { op: "mkdir", path: path.to_vec(), err: Box::new(Error::Errno(Errno::ENOTDIR)) });
    }

    // Slow path: make sure parent exists and then call Mkdir for path.
    let parent = fs.dir(path);
    if parent != path {
        // Create parent.
        mkdir_all_impl(fs, &parent, perm)?;
    }

    // Parent now exists; invoke Mkdir and use its result.
    #[cfg(unix)]
    let result = {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(perm).create(&native)
    };
    #[cfg(not(unix))]
    let result = {
        // Permission bits don't mean anything here
        let _ = perm;
        std::fs::create_dir(&native)
    };
    if let Err(err) = result {
        // Handle arguments like "foo/." by
        // double-checking that directory doesn't exist.
        if let Ok(dir) = std::fs::symlink_metadata(&native) {
            if dir.is_dir() {
                return Ok(());
            }
        }
        return Err(Error::path_error("mkdir", path, &err));
    }
    Ok(())
}
