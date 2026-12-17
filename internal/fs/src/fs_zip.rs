//! Port of esbuild's "internal/fs/fs_zip.go".
//!
//! The Yarn package manager (https://yarnpkg.com/) has a custom installation
//! strategy called "Plug'n'Play" where they install packages as zip files
//! instead of directory trees, and then modify node to treat zip files like
//! directories. This reduces package installation time because Yarn now only
//! has to copy a single file per package instead of a whole directory tree.
//! However, it introduces overhead at run-time because the virtual file system
//! is written in JavaScript.
//!
//! This file contains esbuild's implementation of the behavior that treats zip
//! files like directories. It implements the "FS" interface and wraps an inner
//! "FS" interface that treats zip files like files. That way it can run both on
//! a real file system and a mock file system.
//!
//! This file also implements another Yarn-specific behavior where certain paths
//! containing the special path segments "__virtual__" or "$$virtual" have some
//! unusual behavior. See the code below for details.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use go_std::SharedBytes;

use crate::zip::{open_reader, ZipReader};
use crate::{
    lock, lower_key, DirEntries, DirEntry, Entry, EntryKind, Error, FileEntry, ModKey, OpenedFile, ReadError,
    WatchData, EINVAL, ENOENT, ENOTDIR, FS,
};

type CachedZip = Arc<OnceLock<Option<ZipFile>>>;
type DirContents = (Vec<u8>, BTreeMap<Vec<u8>, EntryKind>);

pub(crate) struct ZipFS {
    inner: Arc<dyn FS>,

    // Each archive is only read once. Other threads that ask for the same
    // archive while it's being read wait for the one that's reading it (the
    // Go code uses a "sync.WaitGroup" for this). An archive that couldn't be
    // read is "None".
    zip_files: Mutex<HashMap<Vec<u8>, CachedZip>>,
}

struct ZipFile {
    reader: ZipReader,

    dirs: HashMap<Vec<u8>, Arc<CompressedDir>>,
    files: HashMap<Vec<u8>, CompressedFile>,
}

struct CompressedDir {
    // Note: The Go code uses a map here and then iterates over it, so the
    // order isn't defined. It only matters when two names in a directory
    // differ only by case, in which case the last one wins here.
    entries: BTreeMap<Vec<u8>, EntryKind>,

    // The Go code never reads this either
    #[allow(dead_code)]
    path: Vec<u8>,

    // Compatible entries are decoded lazily
    dir_entries: Mutex<Option<DirEntries>>,
}

struct CompressedFile {
    // This is an index into the files of the reader
    compressed: usize,

    // The file is decompressed lazily
    contents: Mutex<Option<Result<SharedBytes, Error>>>,
}

impl ZipFS {
    pub(crate) fn new(inner: Arc<dyn FS>) -> ZipFS {
        ZipFS { inner, zip_files: Mutex::new(HashMap::new()) }
    }

    fn check_for_zip(&self, path: &[u8], kind: EntryKind) -> Option<(CachedZip, Vec<u8>)> {
        let zip_path;
        let mut path_tail: &[u8] = b"";

        // Do a quick check for a ".zip" in the path at all
        let mut path = Cow::Borrowed(path);
        if path.contains(&b'\\') {
            for byte in path.to_mut() {
                if *byte == b'\\' {
                    *byte = b'/';
                }
            }
        }
        if let Some(i) = path.windows(b".zip/".len()).position(|part| part == b".zip/") {
            zip_path = &path[..i + b".zip".len()];
            path_tail = &path[i + b".zip/".len()..];
        } else if kind == DirEntry && path.ends_with(b".zip") {
            zip_path = &path[..];
        } else {
            return None;
        }

        // If there is one, then check whether it's a file on the file system or not
        let archive = lock(&self.zip_files).entry(zip_path.to_vec()).or_default().clone();

        // Try reading the zip archive if it's not in the cache
        archive.get_or_init(|| try_to_read_zip_archive(zip_path));

        if archive.get().is_some_and(|archive| archive.is_none()) {
            return None;
        }
        Some((archive, path_tail.to_vec()))
    }
}

fn try_to_read_zip_archive(zip_path: &[u8]) -> Option<ZipFile> {
    let reader = open_reader(zip_path).ok()?;

    // The Go code has two map entries that point to the same directory (one
    // with and one without a trailing slash), so directories are built up in
    // a list here and the maps refer to them by index until they are done
    let mut dir_list: Vec<DirContents> = Vec::new();
    let mut dirs: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut files = HashMap::new();
    let mut seeds: Vec<Vec<u8>> = Vec::new();

    fn get_or_add_dir(
        dir_list: &mut Vec<DirContents>,
        dirs: &mut HashMap<Vec<u8>, usize>,
        lower_dir: &[u8],
        dir_path: &[u8],
    ) -> (usize, bool) {
        if let Some(&index) = dirs.get(lower_dir) {
            return (index, false);
        }
        let index = dir_list.len();
        dir_list.push((dir_path.to_vec(), BTreeMap::new()));

        // List the same directory both with and without the slash
        dirs.insert(lower_dir.to_vec(), index);
        dirs.insert([lower_dir, b"/"].concat(), index);
        (index, true)
    }

    // Build an index of all files in the archive
    for (index, file) in reader.files.iter().enumerate() {
        let mut base_name = file.name.strip_suffix(b"/").unwrap_or(&file.name);
        let mut dir_path: &[u8] = b"";
        if let Some(slash) = base_name.iter().rposition(|&b| b == b'/') {
            dir_path = &base_name[..slash];
            base_name = &base_name[slash + 1..];
        }
        if file.is_dir {
            // Handle a directory
            let lower_dir = lower_key(dir_path);
            let (_, added) = get_or_add_dir(&mut dir_list, &mut dirs, &lower_dir, dir_path);
            if added {
                seeds.push(lower_dir);
            }
        } else {
            // Handle a file
            files.insert(lower_key(&file.name), CompressedFile { compressed: index, contents: Mutex::new(None) });
            let lower_dir = lower_key(dir_path);
            let (dir, added) = get_or_add_dir(&mut dir_list, &mut dirs, &lower_dir, dir_path);
            if added {
                seeds.push(lower_dir);
            }
            dir_list[dir].1.insert(base_name.to_vec(), FileEntry);
        }
    }

    // Populate child directories
    for seed in &seeds {
        let mut base_name = &seed[..];
        while !base_name.is_empty() {
            let mut dir_path: &[u8] = b"";
            if let Some(slash) = base_name.iter().rposition(|&b| b == b'/') {
                dir_path = &base_name[..slash];
                base_name = &base_name[slash + 1..];
            }
            let lower_dir = lower_key(dir_path);
            let (dir, _) = get_or_add_dir(&mut dir_list, &mut dirs, &lower_dir, dir_path);
            dir_list[dir].1.insert(base_name.to_vec(), DirEntry);
            base_name = dir_path;
        }
    }

    let dir_list: Vec<Arc<CompressedDir>> = dir_list
        .into_iter()
        .map(|(path, entries)| Arc::new(CompressedDir { entries, path, dir_entries: Mutex::new(None) }))
        .collect();
    let dirs = dirs.into_iter().map(|(key, index)| (key, dir_list[index].clone())).collect();

    Some(ZipFile { reader, dirs, files })
}

impl FS for ZipFS {
    fn read_directory(&self, path: &[u8]) -> Result<DirEntries, ReadError> {
        let path = mangle_yarn_pnp_virtual_path(path);

        let result = self.inner.read_directory(&path);

        // Only continue if reading this path as a directory caused an error that's
        // consistent with trying to read a zip file as a directory. Note that EINVAL
        // is produced by the file system in Go's WebAssembly implementation.
        match &result {
            Err(err)
                if err.canonical_error == ENOENT || err.canonical_error == ENOTDIR || err.canonical_error == EINVAL => {
            }
            _ => return result,
        }

        // If the directory doesn't exist, try reading from an enclosing zip archive
        let Some((archive, path_tail)) = self.check_for_zip(&path, DirEntry) else {
            return result;
        };
        let Some(Some(zip)) = archive.get() else {
            return result;
        };

        // Does the zip archive have this directory?
        let Some(dir) = zip.dirs.get(&lower_key(&path_tail)) else {
            return Err(ReadError::both(ENOENT));
        };

        // Check whether it has already been converted
        let mut dir_entries = lock(&dir.dir_entries);
        if let Some(dir_entries) = &*dir_entries {
            return Ok(dir_entries.clone());
        }

        // Otherwise, fill in the entries
        let dir_name: Arc<[u8]> = Arc::from(&path[..]);
        let mut data = HashMap::with_capacity(dir.entries.len());
        for (name, &kind) in &dir.entries {
            data.insert(lower_key(name), Arc::new(Entry::new(dir_name.clone(), name.clone(), kind)));
        }
        let entries = DirEntries { dir: dir_name, data: Some(Arc::new(data)), accessed_entries: None };
        *dir_entries = Some(entries.clone());

        Ok(entries)
    }

    fn read_file(&self, path: &[u8]) -> Result<SharedBytes, ReadError> {
        let path = mangle_yarn_pnp_virtual_path(path);

        let result = self.inner.read_file(&path);
        match &result {
            Err(err) if err.canonical_error == ENOENT => {}
            _ => return result,
        }

        // If the file doesn't exist, try reading from an enclosing zip archive
        let Some((archive, path_tail)) = self.check_for_zip(&path, FileEntry) else {
            return result;
        };
        let Some(Some(zip)) = archive.get() else {
            return result;
        };

        // Does the zip archive have this file?
        let Some(file) = zip.files.get(&lower_key(&path_tail)) else {
            return Err(ReadError::both(ENOENT));
        };

        // Check whether it has already been read
        let mut contents = lock(&file.contents);
        if let Some(contents) = &*contents {
            return contents.clone().map_err(ReadError::both);
        }

        // If not, try to open it and then try to read it
        let result = zip.reader.read(&zip.reader.files[file.compressed]).map(SharedBytes::from);
        *contents = Some(result.clone());
        result.map_err(ReadError::both)
    }

    fn open_file(&self, path: &[u8]) -> Result<Box<dyn OpenedFile>, ReadError> {
        let path = mangle_yarn_pnp_virtual_path(path);

        self.inner.open_file(&path)
    }

    fn mod_key(&self, path: &[u8]) -> Result<ModKey, Error> {
        let path = mangle_yarn_pnp_virtual_path(path);

        self.inner.mod_key(&path)
    }

    fn is_abs(&self, path: &[u8]) -> bool {
        self.inner.is_abs(path)
    }

    fn abs(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.inner.abs(path)
    }

    fn dir(&self, path: &[u8]) -> Vec<u8> {
        if let Some((prefix, suffix)) = parse_yarn_pnp_virtual_path(path) {
            if suffix.is_empty() {
                return prefix.to_vec();
            }
        }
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

fn index_any_slash(text: &[u8]) -> Option<usize> {
    text.iter().position(|&b| matches!(b, b'/' | b'\\'))
}

fn last_index_any_slash(text: &[u8]) -> Option<usize> {
    text.iter().rposition(|&b| matches!(b, b'/' | b'\\'))
}

/// Returns the prefix and the suffix of the path if it's a virtual path
pub fn parse_yarn_pnp_virtual_path(path: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut i = 0;

    loop {
        let start = i;
        let slash = index_any_slash(&path[i..])?;
        i += slash + 1;

        // Replace the segments "__virtual__/<segment>/<n>" with N times the ".."
        // operation. Note: The "__virtual__" folder name appeared with Yarn 3.0.
        // Earlier releases used "$$virtual", but it was changed after discovering
        // that this pattern triggered bugs in software where paths were used as
        // either regexps or replacement. For example, "$$" found in the second
        // parameter of "String.prototype.replace" silently turned into "$".
        let segment = &path[start..i - 1];
        if segment == b"__virtual__" || segment == b"$$virtual" {
            if let Some(slash) = index_any_slash(&path[i..]) {
                let count;
                let mut suffix: &[u8] = b"";
                let j = i + slash + 1;

                // Find the range of the count
                if let Some(slash) = index_any_slash(&path[j..]) {
                    count = &path[j..j + slash];
                    suffix = &path[j + slash..];
                } else {
                    count = &path[j..];
                }

                // Parse the count
                if let Some(mut n) = std::str::from_utf8(count).ok().and_then(|count| count.parse::<i64>().ok()) {
                    let mut prefix = &path[..start];

                    // Apply N times the ".." operator
                    while n > 0 && (prefix.ends_with(b"/") || prefix.ends_with(b"\\")) {
                        let Some(slash) = last_index_any_slash(&prefix[..prefix.len() - 1]) else {
                            break;
                        };
                        prefix = &prefix[..slash + 1];
                        n -= 1;
                    }

                    // Make sure the prefix and suffix work well when joined together
                    if suffix.is_empty() && index_any_slash(prefix) != last_index_any_slash(prefix) {
                        prefix = &prefix[..prefix.len() - 1];
                    } else if prefix.is_empty() {
                        prefix = b".";
                    } else if suffix.starts_with(b"/") || suffix.starts_with(b"\\") {
                        suffix = &suffix[1..];
                    }

                    return Some((prefix, suffix));
                }
            }
        }
    }
}

fn mangle_yarn_pnp_virtual_path(path: &[u8]) -> Cow<'_, [u8]> {
    if let Some((prefix, suffix)) = parse_yarn_pnp_virtual_path(path) {
        return Cow::Owned([prefix, suffix].concat());
    }
    Cow::Borrowed(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mock_fs, os_bytes, MockUnix};

    // Only the .zip file itself is opened by the OS. In particular, don't
    // let a platform rejecting non-UTF-8 paths short-circuit these checks.
    #[test]
    fn byte_zip_matches_go() {
        fn unhex(text: &str) -> Vec<u8> {
            (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
        }
        let archive = std::env::temp_dir().join(format!("esbuild-raw-{}.zip", std::process::id()));
        let path = os_bytes(archive.clone().into_os_string());
        let fs = ZipFS::new(mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), MockUnix, b"/"));
        let mut counts = (0, 0);
        for line in include_str!("../tests/golden/fs.tsv").lines().filter_map(|s| s.strip_prefix("byte-zip\t")) {
            let fields = line.split('\t').collect::<Vec<_>>();
            let arg = unhex(fields[1]);
            let member = [path.as_slice(), b"/", &arg].concat();
            match fields[0] {
                "archive" => std::fs::write(&archive, arg).unwrap(),
                "dir" => {
                    let entries = fs.read_directory(&member).unwrap();
                    let expected = fields[2..].chunks_exact(2).map(|pair| unhex(pair[0])).collect::<Vec<_>>();
                    assert_eq!(entries.sorted_keys(), expected, "{line}");
                    for (key, pair) in expected.iter().zip(fields[2..].chunks_exact(2)) {
                        let (entry, diff) = entries.get(key);
                        assert!(diff.is_none());
                        assert_eq!(entry.unwrap().kind(&fs) as u8, pair[1].parse::<u8>().unwrap());
                    }
                    counts.0 += 1;
                }
                "file" => {
                    for _ in 0..2 {
                        let result = fs.read_file(&member);
                        if fields[3] == "ok" {
                            assert_eq!(&*result.unwrap(), unhex(fields[2]), "{line}");
                        } else {
                            assert_eq!(result.unwrap_err(), ReadError::both(ENOENT), "{line}");
                        }
                    }
                    counts.1 += 1;
                }
                op => panic!("unexpected zip operation {op}"),
            }
        }
        drop(fs);
        std::fs::remove_file(archive).unwrap();
        assert!(counts.0 >= 4 && counts.1 >= 9);
    }
}
