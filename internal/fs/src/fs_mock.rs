//! Port of esbuild's "internal/fs/fs_mock.go".
//!
//! This is a mock implementation of the "fs" module for use with tests. It does
//! not actually read from the file system. Instead, it reads from a pre-specified
//! map of file paths to files.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use go_std::SharedBytes;

use crate::filepath::GoFilepath;
use crate::{
    lower_key, DirEntries, DirEntry, Entry, EntryKind, Error, FileEntry, InMemoryOpenedFile, ModKey, OpenedFile,
    ReadError, WatchData, ENOENT, FS,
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
    dirs: HashMap<Vec<u8>, DirEntries>,
    files: HashMap<Vec<u8>, SharedBytes>,
    abs_working_dir: Vec<u8>,
    default_volume: Vec<u8>,
    kind: MockKind,
}

// The Go code uses the "path" package from the standard library here, which
// always uses forward slashes. That's the same as the Unix flavor of "filepath".
fn path() -> GoFilepath {
    GoFilepath { cwd: Vec::new(), is_windows: false, path_separator: b'/' }
}

/// The input is the contents of every file in the mock file system, by path.
///
/// Note: If two paths only differ by case, the Go version keeps whichever
/// one it happens to see last (its input is a map, which has a random order).
/// This keeps the one that comes last in the input.
pub fn mock_fs<K, V>(input: impl IntoIterator<Item = (K, V)>, kind: MockKind, abs_working_dir: &[u8]) -> Arc<dyn FS>
where
    K: Into<Vec<u8>>,
    V: Into<SharedBytes>,
{
    let path = path();
    let mut dirs: HashMap<Vec<u8>, HashMap<Vec<u8>, Arc<Entry>>> = HashMap::new();
    let mut files = HashMap::new();
    let no_dir: Arc<[u8]> = Arc::default();

    let mut default_volume = Vec::new();
    if kind == MockWindows {
        (_, default_volume) = win2unix(abs_working_dir);
    }

    for (k, v) in input {
        let mut k: Vec<u8> = k.into();
        let mut volume = Vec::new();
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
            dir.insert(lower_key(&base), Arc::new(Entry::new(no_dir.clone(), base, entry_kind)));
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

    Arc::new(MockFS { dirs, files, abs_working_dir: abs_working_dir.to_vec(), default_volume, kind })
}

fn replace_byte(path: &[u8], from: u8, to: u8) -> Vec<u8> {
    path.iter().map(|&c| if c == from { to } else { c }).collect()
}

fn win2unix(p: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut p = p;
    let mut volume: &[u8] = b"";
    if !p.is_empty() && p[1..].starts_with(b":\\") && p[0].is_ascii_alphabetic() {
        volume = &p[..1];
        p = &p[2..];
    }
    (replace_byte(p, b'\\', b'/'), volume.to_vec())
}

fn unix2win(p: &[u8], volume: &[u8], default_volume: &[u8]) -> Vec<u8> {
    let p = replace_byte(p, b'/', b'\\');
    if p.starts_with(b"\\") {
        let volume = if volume.is_empty() { default_volume } else { volume };
        return [volume, b":", &p].concat();
    }
    p
}

fn split_on_slash(path: &[u8]) -> (&[u8], &[u8]) {
    if let Some(slash) = path.iter().position(|&c| c == b'/') {
        return (&path[..slash], &path[slash + 1..]);
    }
    (path, b"")
}

impl MockFS {
    fn to_native<'a>(&self, path: &'a [u8]) -> Cow<'a, [u8]> {
        if self.kind == MockWindows && path.contains(&b'/') {
            return Cow::Owned(replace_byte(path, b'/', b'\\'));
        }
        Cow::Borrowed(path)
    }
}

impl FS for MockFS {
    fn read_directory(&self, path: &[u8]) -> Result<DirEntries, ReadError> {
        let path = self.to_native(path);
        let mut path = &path[..];

        let slash = if self.kind == MockWindows { b'\\' } else { b'/' };

        // Trim trailing slashes before lookup
        let first_slash = path.iter().position(|&c| c == slash);
        while let Some(i) = path.iter().rposition(|&c| c == slash) {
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

    fn read_file(&self, path: &[u8]) -> Result<SharedBytes, ReadError> {
        if let Some(contents) = self.files.get(self.to_native(path).as_ref()) {
            return Ok(contents.clone());
        }
        Err(ReadError::both(ENOENT))
    }

    fn open_file(&self, path: &[u8]) -> Result<Box<dyn OpenedFile>, ReadError> {
        if let Some(contents) = self.files.get(self.to_native(path).as_ref()) {
            return Ok(Box::new(InMemoryOpenedFile { contents: contents.clone() }));
        }
        Err(ReadError::both(ENOENT))
    }

    fn mod_key(&self, _path: &[u8]) -> Result<ModKey, Error> {
        Err(Error::Other(b"This is not available during tests".to_vec()))
    }

    fn is_abs(&self, p: &[u8]) -> bool {
        if self.kind == MockWindows {
            return path().is_abs(&win2unix(p).0);
        }
        path().is_abs(p)
    }

    fn abs(&self, p: &[u8]) -> Option<Vec<u8>> {
        let mut p = p.to_vec();
        let mut volume = Vec::new();
        if self.kind == MockWindows {
            (p, volume) = win2unix(&p);
        }

        let path = path();
        p = path.clean(&path.join(&[b"/", &p]));

        if self.kind == MockWindows {
            p = unix2win(&p, &volume, &self.default_volume);
        }

        Some(p)
    }

    fn dir(&self, p: &[u8]) -> Vec<u8> {
        let mut p = p.to_vec();
        let mut volume = Vec::new();
        if self.kind == MockWindows {
            (p, volume) = win2unix(&p);
        }

        p = path().dir(&p);

        if self.kind == MockWindows {
            p = unix2win(&p, &volume, &self.default_volume);
        }

        p
    }

    fn base(&self, p: &[u8]) -> Vec<u8> {
        let mut p = p.to_vec();
        let mut volume = Vec::new();
        if self.kind == MockWindows {
            (p, volume) = win2unix(&p);
        }

        p = path().base(&p);

        if self.kind == MockWindows && p == b"/" {
            p = [volume.as_slice(), b":\\"].concat();
        }

        p
    }

    fn ext(&self, p: &[u8]) -> Vec<u8> {
        if self.kind == MockWindows {
            return path().ext(&win2unix(p).0).to_vec();
        }

        path().ext(p).to_vec()
    }

    fn join(&self, parts: &[&[u8]]) -> Vec<u8> {
        let mut volume = Vec::new();
        let mut converted: Vec<Vec<u8>> = Vec::new();
        if self.kind == MockWindows {
            for (i, part) in parts.iter().enumerate() {
                let (part, v) = win2unix(part);
                converted.push(part);
                if i == 0 {
                    volume = v;
                }
            }
        }
        let parts: Vec<&[u8]> =
            if self.kind == MockWindows { converted.iter().map(|part| &part[..]).collect() } else { parts.to_vec() };

        let path = path();
        let mut p = path.clean(&path.join(&parts));

        if self.kind == MockWindows {
            p = unix2win(&p, &volume, &self.default_volume);
        }

        p
    }

    fn cwd(&self) -> &[u8] {
        &self.abs_working_dir
    }

    fn rel(&self, base: &[u8], target: &[u8]) -> Option<Vec<u8>> {
        let mut base = base.to_vec();
        let mut target = target.to_vec();
        let mut volume = Vec::new();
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
            // win2unix only recognizes ASCII drive letters.
            if !v.eq_ignore_ascii_case(&volume) {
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
            return Some(b".".to_vec());
        }
        if base == b"." {
            base = b"";
        }

        // Go's implementation fails when this condition is false. I believe this is
        // because of this part of the contract, from Go's documentation: "An error
        // is returned if targpath can't be made relative to basepath or if knowing
        // the current working directory would be necessary to compute it."
        if base.starts_with(b"/") != target.starts_with(b"/") {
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

        let finish = |target: &[u8]| {
            if self.kind == MockWindows {
                return unix2win(target, &volume, &self.default_volume);
            }
            target.to_vec()
        };

        // Stop now if base is a subpath of target
        if base.is_empty() {
            return Some(finish(target));
        }

        // Traverse up to the common parent
        let mut common_parent = b"../".repeat(base.iter().filter(|&&c| c == b'/').count() + 1);

        // Stop now if target is a subpath of base
        if target.is_empty() {
            return Some(finish(&common_parent[..common_parent.len() - 1]));
        }

        // Otherwise, down to the parent
        common_parent.extend_from_slice(target);
        Some(finish(&common_parent))
    }

    fn eval_symlinks(&self, _path: &[u8]) -> Option<Vec<u8>> {
        None
    }

    fn kind(&self, _dir: &[u8], _base: &[u8]) -> (Vec<u8>, EntryKind) {
        panic!("This should never be called");
    }

    fn watch_data(&self) -> WatchData {
        panic!("This should never be called");
    }
}
