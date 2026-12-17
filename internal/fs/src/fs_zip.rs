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

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use go_std::strings::to_lower;
use go_std::SharedBytes;

use crate::zip::{open_reader, ZipReader};
use crate::{
    lock, DirEntries, DirEntry, Entry, EntryKind, Error, FileEntry, ModKey, OpenedFile, ReadError, WatchData, EINVAL,
    ENOENT, ENOTDIR, FS,
};

pub(crate) struct ZipFS {
    inner: Arc<dyn FS>,

    // Each archive is only read once. Other threads that ask for the same
    // archive while it's being read wait for the one that's reading it (the
    // Go code uses a "sync.WaitGroup" for this). An archive that couldn't be
    // read is "None".
    zip_files: Mutex<HashMap<String, Arc<OnceLock<Option<ZipFile>>>>>,
}

struct ZipFile {
    reader: ZipReader,

    dirs: HashMap<String, Arc<CompressedDir>>,
    files: HashMap<String, CompressedFile>,
}

struct CompressedDir {
    // Note: The Go code uses a map here and then iterates over it, so the
    // order isn't defined. It only matters when two names in a directory
    // differ only by case, in which case the last one wins here.
    entries: BTreeMap<String, EntryKind>,

    // The Go code never reads this either
    #[allow(dead_code)]
    path: String,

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

    fn check_for_zip(&self, path: &str, kind: EntryKind) -> Option<(Arc<OnceLock<Option<ZipFile>>>, String)> {
        let zip_path;
        let mut path_tail = "";

        // Do a quick check for a ".zip" in the path at all
        let path = path.replace('\\', "/");
        if let Some(i) = path.find(".zip/") {
            zip_path = &path[..i + ".zip".len()];
            path_tail = &path[i + ".zip/".len()..];
        } else if kind == DirEntry && path.ends_with(".zip") {
            zip_path = &path[..];
        } else {
            return None;
        }

        // If there is one, then check whether it's a file on the file system or not
        let archive = lock(&self.zip_files).entry(zip_path.to_string()).or_default().clone();

        // Try reading the zip archive if it's not in the cache
        archive.get_or_init(|| try_to_read_zip_archive(zip_path));

        if archive.get().is_some_and(|archive| archive.is_none()) {
            return None;
        }
        Some((archive, path_tail.to_string()))
    }
}

fn try_to_read_zip_archive(zip_path: &str) -> Option<ZipFile> {
    let reader = open_reader(zip_path).ok()?;

    // The Go code has two map entries that point to the same directory (one
    // with and one without a trailing slash), so directories are built up in
    // a list here and the maps refer to them by index until they are done
    let mut dir_list: Vec<(String, BTreeMap<String, EntryKind>)> = Vec::new();
    let mut dirs: HashMap<String, usize> = HashMap::new();
    let mut files = HashMap::new();
    let mut seeds: Vec<String> = Vec::new();

    fn get_or_add_dir(
        dir_list: &mut Vec<(String, BTreeMap<String, EntryKind>)>,
        dirs: &mut HashMap<String, usize>,
        lower_dir: &str,
        dir_path: &str,
    ) -> (usize, bool) {
        if let Some(&index) = dirs.get(lower_dir) {
            return (index, false);
        }
        let index = dir_list.len();
        dir_list.push((dir_path.to_string(), BTreeMap::new()));

        // List the same directory both with and without the slash
        dirs.insert(lower_dir.to_string(), index);
        dirs.insert(format!("{lower_dir}/"), index);
        (index, true)
    }

    // Build an index of all files in the archive
    for (index, file) in reader.files.iter().enumerate() {
        let mut base_name = file.name.strip_suffix('/').unwrap_or(&file.name);
        let mut dir_path = "";
        if let Some(slash) = base_name.rfind('/') {
            dir_path = &base_name[..slash];
            base_name = &base_name[slash + 1..];
        }
        if file.is_dir {
            // Handle a directory
            let lower_dir = to_lower(dir_path);
            let (_, added) = get_or_add_dir(&mut dir_list, &mut dirs, &lower_dir, dir_path);
            if added {
                seeds.push(lower_dir);
            }
        } else {
            // Handle a file
            files.insert(to_lower(&file.name), CompressedFile { compressed: index, contents: Mutex::new(None) });
            let lower_dir = to_lower(dir_path);
            let (dir, added) = get_or_add_dir(&mut dir_list, &mut dirs, &lower_dir, dir_path);
            if added {
                seeds.push(lower_dir);
            }
            dir_list[dir].1.insert(base_name.to_string(), FileEntry);
        }
    }

    // Populate child directories
    for seed in &seeds {
        let mut base_name = &seed[..];
        while !base_name.is_empty() {
            let mut dir_path = "";
            if let Some(slash) = base_name.rfind('/') {
                dir_path = &base_name[..slash];
                base_name = &base_name[slash + 1..];
            }
            let lower_dir = to_lower(dir_path);
            let (dir, _) = get_or_add_dir(&mut dir_list, &mut dirs, &lower_dir, dir_path);
            dir_list[dir].1.insert(base_name.to_string(), DirEntry);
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
    fn read_directory(&self, path: &str) -> Result<DirEntries, ReadError> {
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
        let Some(dir) = zip.dirs.get(&to_lower(&path_tail)) else {
            return Err(ReadError::both(ENOENT));
        };

        // Check whether it has already been converted
        let mut dir_entries = lock(&dir.dir_entries);
        if let Some(dir_entries) = &*dir_entries {
            return Ok(dir_entries.clone());
        }

        // Otherwise, fill in the entries
        let dir_name: Arc<str> = Arc::from(&path[..]);
        let mut data = HashMap::with_capacity(dir.entries.len());
        for (name, &kind) in &dir.entries {
            data.insert(to_lower(name), Arc::new(Entry::new(dir_name.clone(), name.clone(), kind)));
        }
        let entries = DirEntries { dir: dir_name, data: Some(Arc::new(data)), accessed_entries: None };
        *dir_entries = Some(entries.clone());

        Ok(entries)
    }

    fn read_file(&self, path: &str) -> Result<SharedBytes, ReadError> {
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
        let Some(file) = zip.files.get(&to_lower(&path_tail)) else {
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

    fn open_file(&self, path: &str) -> Result<Box<dyn OpenedFile>, ReadError> {
        let path = mangle_yarn_pnp_virtual_path(path);

        self.inner.open_file(&path)
    }

    fn mod_key(&self, path: &str) -> Result<ModKey, Error> {
        let path = mangle_yarn_pnp_virtual_path(path);

        self.inner.mod_key(&path)
    }

    fn is_abs(&self, path: &str) -> bool {
        self.inner.is_abs(path)
    }

    fn abs(&self, path: &str) -> Option<String> {
        self.inner.abs(path)
    }

    fn dir(&self, path: &str) -> String {
        if let Some((prefix, suffix)) = parse_yarn_pnp_virtual_path(path) {
            if suffix.is_empty() {
                return prefix.to_string();
            }
        }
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

fn index_any_slash(text: &str) -> Option<usize> {
    text.find(['/', '\\'])
}

fn last_index_any_slash(text: &str) -> Option<usize> {
    text.rfind(['/', '\\'])
}

/// Returns the prefix and the suffix of the path if it's a virtual path
pub fn parse_yarn_pnp_virtual_path(path: &str) -> Option<(&str, &str)> {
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
        if segment == "__virtual__" || segment == "$$virtual" {
            if let Some(slash) = index_any_slash(&path[i..]) {
                let count;
                let mut suffix = "";
                let j = i + slash + 1;

                // Find the range of the count
                if let Some(slash) = index_any_slash(&path[j..]) {
                    count = &path[j..j + slash];
                    suffix = &path[j + slash..];
                } else {
                    count = &path[j..];
                }

                // Parse the count
                if let Ok(mut n) = count.parse::<i64>() {
                    let mut prefix = &path[..start];

                    // Apply N times the ".." operator
                    while n > 0 && (prefix.ends_with('/') || prefix.ends_with('\\')) {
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
                        prefix = ".";
                    } else if suffix.starts_with('/') || suffix.starts_with('\\') {
                        suffix = &suffix[1..];
                    }

                    return Some((prefix, suffix));
                }
            }
        }
    }
}

fn mangle_yarn_pnp_virtual_path(path: &str) -> String {
    if let Some((prefix, suffix)) = parse_yarn_pnp_virtual_path(path) {
        return format!("{prefix}{suffix}");
    }
    path.to_string()
}
