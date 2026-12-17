//! Port of esbuild's "internal/fs/fs_mock.go".
//!
//! This is a mock implementation of the "fs" module for use with tests. It does
//! not actually read from the file system. Instead, it reads from a pre-specified
//! map of file paths to files.

use std::collections::HashMap;
use std::sync::Arc;

use go_std::strings::{to_lower, to_upper};
use go_std::SharedBytes;

use crate::filepath::GoFilepath;
use crate::{
    DirEntries, DirEntry, Entry, EntryKind, Error, FileEntry, InMemoryOpenedFile, ModKey, OpenedFile, ReadError,
    WatchData, ENOENT, FS,
};

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum MockKind {
    #[default]
    MockUnix,
    MockWindows,
}

use MockKind::*;

struct MockFS {
    dirs: HashMap<String, DirEntries>,
    files: HashMap<String, SharedBytes>,
    abs_working_dir: String,
    default_volume: String,
    kind: MockKind,
}

// The Go code uses the "path" package from the standard library here, which
// always uses forward slashes. That's the same as the Unix flavor of "filepath".
fn path() -> GoFilepath {
    GoFilepath { cwd: String::new(), is_windows: false, path_separator: b'/' }
}

/// The input is the contents of every file in the mock file system, by path.
///
/// Note: If two paths only differ by case, the Go version keeps whichever
/// one it happens to see last (its input is a map, which has a random order).
/// This keeps the one that comes last in the input.
pub fn mock_fs<K, V>(input: impl IntoIterator<Item = (K, V)>, kind: MockKind, abs_working_dir: &str) -> Arc<dyn FS>
where
    K: Into<String>,
    V: Into<SharedBytes>,
{
    let path = path();
    let mut dirs: HashMap<String, HashMap<String, Arc<Entry>>> = HashMap::new();
    let mut files = HashMap::new();
    let no_dir: Arc<str> = Arc::from("");

    let mut default_volume = String::new();
    if kind == MockWindows {
        (_, default_volume) = win2unix(abs_working_dir);
    }

    for (k, v) in input {
        let mut k: String = k.into();
        let mut volume = String::new();
        files.insert(k.clone(), v.into());
        if kind == MockWindows {
            (k, volume) = win2unix(&k);
        }
        let original = k.clone();

        // Build the directory map
        loop {
            let k_dir = path.dir(&k);
            let mut key = k_dir.clone();
            if kind == MockWindows {
                key = unix2win(&key, &volume, &default_volume);
            }
            let dir = dirs.entry(key).or_default();
            if k_dir == k {
                break;
            }
            let base = path.base(&k);
            let entry_kind = if k == original { FileEntry } else { DirEntry };
            dir.insert(to_lower(&base), Arc::new(Entry::new(no_dir.clone(), base, entry_kind)));
            k = k_dir;
        }
    }

    let dirs = dirs
        .into_iter()
        .map(|(key, data)| {
            let entries = DirEntries { dir: Arc::from(&key[..]), data: Some(Arc::new(data)), accessed_entries: None };
            (key, entries)
        })
        .collect();

    Arc::new(MockFS { dirs, files, abs_working_dir: abs_working_dir.to_string(), default_volume, kind })
}

fn win2unix(p: &str) -> (String, String) {
    let mut p = p;
    let mut volume = "";
    if !p.is_empty() && p.is_char_boundary(1) && p[1..].starts_with(":\\") && p.as_bytes()[0].is_ascii_alphabetic() {
        volume = &p[..1];
        p = &p[2..];
    }
    (p.replace('\\', "/"), volume.to_string())
}

fn unix2win(p: &str, volume: &str, default_volume: &str) -> String {
    let p = p.replace('/', "\\");
    if p.starts_with('\\') {
        let volume = if volume.is_empty() { default_volume } else { volume };
        return format!("{volume}:{p}");
    }
    p
}

fn split_on_slash(path: &str) -> (&str, &str) {
    if let Some(slash) = path.find('/') {
        return (&path[..slash], &path[slash + 1..]);
    }
    (path, "")
}

impl MockFS {
    fn to_native(&self, path: &str) -> String {
        if self.kind == MockWindows {
            return path.replace('/', "\\");
        }
        path.to_string()
    }
}

impl FS for MockFS {
    fn read_directory(&self, path: &str) -> Result<DirEntries, ReadError> {
        let path = self.to_native(path);
        let mut path = &path[..];

        let slash = if self.kind == MockWindows { '\\' } else { '/' };

        // Trim trailing slashes before lookup
        let first_slash = path.find(slash);
        while let Some(i) = path.rfind(slash) {
            if i != path.len() - 1 || Some(i) <= first_slash {
                break;
            }
            path = &path[..i];
        }

        if let Some(dir) = self.dirs.get(path) {
            return Ok(dir.clone());
        }
        Err(ReadError::both(ENOENT))
    }

    fn read_file(&self, path: &str) -> Result<SharedBytes, ReadError> {
        if let Some(contents) = self.files.get(&self.to_native(path)) {
            return Ok(contents.clone());
        }
        Err(ReadError::both(ENOENT))
    }

    fn open_file(&self, path: &str) -> Result<Box<dyn OpenedFile>, ReadError> {
        if let Some(contents) = self.files.get(&self.to_native(path)) {
            return Ok(Box::new(InMemoryOpenedFile { contents: contents.clone() }));
        }
        Err(ReadError::both(ENOENT))
    }

    fn mod_key(&self, _path: &str) -> Result<ModKey, Error> {
        Err(Error::Other("This is not available during tests".to_string()))
    }

    fn is_abs(&self, p: &str) -> bool {
        if self.kind == MockWindows {
            return path().is_abs(&win2unix(p).0);
        }
        path().is_abs(p)
    }

    fn abs(&self, p: &str) -> Option<String> {
        let mut p = p.to_string();
        let mut volume = String::new();
        if self.kind == MockWindows {
            (p, volume) = win2unix(&p);
        }

        let path = path();
        p = path.clean(&path.join(&["/", &p]));

        if self.kind == MockWindows {
            p = unix2win(&p, &volume, &self.default_volume);
        }

        Some(p)
    }

    fn dir(&self, p: &str) -> String {
        let mut p = p.to_string();
        let mut volume = String::new();
        if self.kind == MockWindows {
            (p, volume) = win2unix(&p);
        }

        p = path().dir(&p);

        if self.kind == MockWindows {
            p = unix2win(&p, &volume, &self.default_volume);
        }

        p
    }

    fn base(&self, p: &str) -> String {
        let mut p = p.to_string();
        let mut volume = String::new();
        if self.kind == MockWindows {
            (p, volume) = win2unix(&p);
        }

        p = path().base(&p);

        if self.kind == MockWindows && p == "/" {
            p = format!("{volume}:\\");
        }

        p
    }

    fn ext(&self, p: &str) -> String {
        if self.kind == MockWindows {
            return path().ext(&win2unix(p).0).to_string();
        }

        path().ext(p).to_string()
    }

    fn join(&self, parts: &[&str]) -> String {
        let mut volume = String::new();
        let mut converted: Vec<String> = Vec::new();
        if self.kind == MockWindows {
            for (i, part) in parts.iter().enumerate() {
                let (part, v) = win2unix(part);
                converted.push(part);
                if i == 0 {
                    volume = v;
                }
            }
        }
        let parts: Vec<&str> =
            if self.kind == MockWindows { converted.iter().map(|part| &part[..]).collect() } else { parts.to_vec() };

        let path = path();
        let mut p = path.clean(&path.join(&parts));

        if self.kind == MockWindows {
            p = unix2win(&p, &volume, &self.default_volume);
        }

        p
    }

    fn cwd(&self) -> &str {
        &self.abs_working_dir
    }

    fn rel(&self, base: &str, target: &str) -> Option<String> {
        let mut base = base.to_string();
        let mut target = target.to_string();
        let mut volume = String::new();
        if self.kind == MockWindows {
            let mut v;
            (base, volume) = win2unix(&base);
            (target, v) = win2unix(&target);
            if volume.is_empty() {
                volume = self.default_volume.clone();
            }
            if v.is_empty() {
                v = self.default_volume.clone();
            }
            if to_upper(&v) != to_upper(&volume) {
                return None;
            }
        }

        let path = path();
        let base = path.clean(&base);
        let target = path.clean(&target);
        let mut base = &base[..];
        let mut target = &target[..];

        // Go's implementation does these checks
        if base == target {
            return Some(".".to_string());
        }
        if base == "." {
            base = "";
        }

        // Go's implementation fails when this condition is false. I believe this is
        // because of this part of the contract, from Go's documentation: "An error
        // is returned if targpath can't be made relative to basepath or if knowing
        // the current working directory would be necessary to compute it."
        if base.starts_with('/') != target.starts_with('/') {
            return None;
        }

        // Find the common parent directory
        loop {
            let (b_head, b_tail) = split_on_slash(base);
            let (t_head, t_tail) = split_on_slash(target);
            if b_head != t_head {
                break;
            }
            base = b_tail;
            target = t_tail;
        }

        let finish = |target: &str| {
            if self.kind == MockWindows {
                return unix2win(target, &volume, &self.default_volume);
            }
            target.to_string()
        };

        // Stop now if base is a subpath of target
        if base.is_empty() {
            return Some(finish(target));
        }

        // Traverse up to the common parent
        let common_parent = "../".repeat(base.matches('/').count() + 1);

        // Stop now if target is a subpath of base
        if target.is_empty() {
            return Some(finish(&common_parent[..common_parent.len() - 1]));
        }

        // Otherwise, down to the parent
        Some(finish(&format!("{common_parent}{target}")))
    }

    fn eval_symlinks(&self, _path: &str) -> Option<String> {
        None
    }

    fn kind(&self, _dir: &str, _base: &str) -> (String, EntryKind) {
        panic!("This should never be called");
    }

    fn watch_data(&self) -> WatchData {
        panic!("This should never be called");
    }
}
