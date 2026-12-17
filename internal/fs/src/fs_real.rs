//! Port of esbuild's "internal/fs/fs_real.go".

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

use go_std::strconv;
use go_std::SharedBytes;

use crate::filepath::GoFilepath;
use crate::fs_zip::ZipFS;
use crate::{
    check_if_windows, lock, lower_key, modkey, os_bytes, os_path, AccessedEntries, DirEntries, DirEntry, Entry,
    EntryKind, Error, FileEntry, FileOpenGuard, ModKey, NoEntry, OpenedFile, ReadError, WatchData, EINVAL, ENOENT,
    ENOTDIR, FS,
};

struct RealFS {
    // Stores the file entries for directories we've listed before
    entries: Mutex<HashMap<Vec<u8>, Result<DirEntries, ReadError>>>,

    // This stores data that will end up being returned by "watch_data()"
    watch_data: Option<Mutex<HashMap<Vec<u8>, PrivateWatchData>>>,

    // The Go code compiles support for both Unix and Windows paths into all
    // executables and switches between them at run-time (to work around bugs
    // in Go's WebAssembly support). That's kept because it also means that
    // both kinds of paths can be tested on any platform.
    fp: GoFilepath,

    // If true, do not use the "entries" cache
    do_not_cache_entries: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
#[allow(clippy::enum_variant_names)] // These are the names used in the Go code
enum WatchState {
    #[default]
    StateNone,
    StateDirHasAccessedEntries, // Compare "accessed_entries"
    StateDirUnreadable,         // Compare directory readability
    StateFileHasModKey,         // Compare "mod_key"
    StateFileNeedModKey, // Need to transition to "StateFileHasModKey" or "StateFileUnusableModKey" before "watch_data()" returns
    StateFileMissing,    // Compare file presence
    StateFileUnusableModKey, // Compare "file_contents"
}

use WatchState::*;

#[derive(Clone, Default)]
struct PrivateWatchData {
    accessed_entries: Option<Arc<AccessedEntries>>,
    file_contents: SharedBytes,
    mod_key: ModKey,
    state: WatchState,
}

#[derive(Clone, Default, Debug)]
pub struct RealFSOptions {
    pub abs_working_dir: Vec<u8>,
    pub want_watch_data: bool,
    pub do_not_cache: bool,
}

pub fn real_fs(options: RealFSOptions) -> Result<Arc<dyn FS>, Error> {
    let mut fp = GoFilepath::default();
    if check_if_windows() {
        fp.is_windows = true;
        fp.path_separator = b'\\';
    } else {
        fp.is_windows = false;
        fp.path_separator = b'/';
    }

    // Come up with a default working directory if one was not specified
    fp.cwd = options.abs_working_dir;
    if fp.cwd.is_empty() {
        // Note: When the working directory was reached through a symbolic
        // link, Go's "os.Getwd" can return the path with the link in it. This
        // returns the path without the link. Symbolic links are resolved just
        // below, so the result is the same either way.
        if let Ok(cwd) = std::env::current_dir() {
            fp.cwd = os_bytes(cwd.into_os_string());
        } else if fp.is_windows {
            fp.cwd = b"C:\\".to_vec();
        } else {
            fp.cwd = b"/".to_vec();
        }
    } else if !fp.is_abs(&fp.cwd) {
        return Err(Error::Other(
            format!("The working directory {} is not an absolute path", strconv::quote(&fp.cwd)).into_bytes(),
        ));
    }

    // Resolve symlinks in the current working directory. Symlinks are resolved
    // when input file paths are converted to absolute paths because we need to
    // recognize an input file as unique even if it has multiple symlinks
    // pointing to it. The build will generate relative paths from the current
    // working directory to the absolute input file paths for error messages,
    // so the current working directory should be processed the same way. Not
    // doing this causes test failures with esbuild when run from inside a
    // symlinked directory.
    //
    // This deliberately ignores errors due to e.g. infinite loops. If there is
    // an error, we will just use the original working directory and likely
    // encounter an error later anyway. And if we don't encounter an error
    // later, then the current working directory didn't even matter and the
    // error is unimportant.
    if let Ok(path) = fp.eval_symlinks(&fp.cwd) {
        fp.cwd = path;
    }

    // Only allocate memory for watch data if necessary
    let watch_data = if options.want_watch_data { Some(Mutex::new(HashMap::new())) } else { None };

    let result: Arc<dyn FS> = Arc::new(RealFS {
        entries: Mutex::new(HashMap::new()),
        fp,
        watch_data,
        do_not_cache_entries: options.do_not_cache,
    });

    // Add a wrapper that lets us traverse into ".zip" files. This is what yarn
    // uses as a package format when in yarn is in its "PnP" mode.
    Ok(Arc::new(ZipFS::new(result)))
}

fn is_error_invalid_name(err: &Error) -> bool {
    // This has been copied from golang.org/x/sys/windows
    const ERROR_INVALID_NAME: i32 = 123;

    cfg!(windows) && *err == Error::Errno(crate::Errno(ERROR_INVALID_NAME))
}

fn canonicalize_error(fp: &GoFilepath, err: Error) -> Error {
    // Unwrap to get the underlying error
    let mut err = err.unwrap_path_error();

    // Windows is much more restrictive than Unix about file names. If a file name
    // is invalid, it will return ERROR_INVALID_NAME. Treat this as ENOENT (i.e.
    // "the file does not exist") so that the resolver continues trying to resolve
    // the path on this failure instead of aborting with an error.
    if fp.is_windows && is_error_invalid_name(&err) {
        err = ENOENT;
    }

    // Windows returns ENOTDIR here even though nothing we've done yet has asked
    // for a directory. This really means ENOENT on Windows. Return ENOENT here
    // so callers that check for ENOENT will successfully detect this file as
    // missing.
    if err == ENOTDIR {
        err = ENOENT;
    }

    err
}

// The Go code opens the directory and then reads the names out of it, which
// are two steps that fail in different ways. The standard library here only
// has one function that does both, so the first step is done separately to
// be able to tell which one failed.
fn readdir(fp: &GoFilepath, dirname: &[u8]) -> Result<Vec<Vec<u8>>, ReadError> {
    let _guard = FileOpenGuard::new();

    let native = os_path(dirname);
    // Stop now if there was an error
    #[cfg(unix)]
    let opened = File::open(&native).map(|_| ());
    #[cfg(not(unix))]
    let opened = std::fs::metadata(&native).map(|_| ());
    if let Err(err) = opened {
        let original_error = Error::path_error("open", dirname, &err);
        return Err(ReadError { canonical_error: canonicalize_error(fp, original_error.clone()), original_error });
    }

    // This is the name of the system call that Go uses to do this
    let op = if cfg!(target_os = "macos") { "fdopendir" } else { "readdirent" };
    let read_error = |err: &std::io::Error| {
        let original_error = Error::path_error(op, dirname, err);

        // Unwrap to get the underlying error
        let mut canonical_error = original_error.clone().unwrap_path_error().unwrap_syscall_error();

        // Don't convert ENOTDIR to ENOENT here. ENOTDIR is a legitimate error
        // condition for reading the names in a directory on non-Windows platforms.

        // Go's WebAssembly implementation returns EINVAL instead of ENOTDIR if we
        // call "readdir" on a file. Canonicalize this to ENOTDIR so esbuild's path
        // resolution code continues traversing instead of failing with an error.
        if canonical_error == EINVAL {
            canonical_error = ENOTDIR;
        }

        // On Windows, the error for trying to list something that isn't a
        // directory isn't the one that Go reports as ENOTDIR
        if cfg!(windows) && std::fs::metadata(&native).is_ok_and(|info| !info.is_dir()) {
            canonical_error = ENOTDIR;
        }

        ReadError { canonical_error, original_error }
    };

    let mut entries = Vec::new();
    for entry in std::fs::read_dir(&native).map_err(|err| read_error(&err))? {
        let entry = entry.map_err(|err| read_error(&err))?;
        entries.push(os_bytes(entry.file_name()));
    }
    Ok(entries)
}

fn read_whole_file(path: &[u8]) -> Result<Vec<u8>, Error> {
    let mut file = File::open(os_path(path)).map_err(|err| Error::path_error("open", path, &err))?;
    let mut buffer = Vec::new();
    if let Ok(info) = file.metadata() {
        buffer.reserve_exact(info.len() as usize + 1);
    }
    file.read_to_end(&mut buffer).map_err(|err| Error::path_error("read", path, &err))?;
    Ok(buffer)
}

struct RealOpenedFile {
    handle: Option<File>,
    len: usize,
}

impl OpenedFile for RealOpenedFile {
    fn len(&self) -> usize {
        self.len
    }

    fn read(&mut self, start: usize, end: usize) -> Result<Vec<u8>, Error> {
        let Some(handle) = &mut self.handle else {
            return Err(Error::Other(b"file already closed".to_vec()));
        };
        let mut bytes = vec![0u8; end - start];
        let mut remaining = &mut bytes[..];

        handle.seek(SeekFrom::Start(start as u64)).map_err(|err| Error::from_io(&err))?;

        while !remaining.is_empty() {
            match handle.read(remaining) {
                // This is what Go's "io.EOF" error looks like
                Ok(0) => return Err(Error::Other(b"EOF".to_vec())),
                Ok(n) => remaining = &mut remaining[n..],
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(err) => return Err(Error::from_io(&err)),
            }
        }

        Ok(bytes)
    }

    fn close(&mut self) -> Result<(), Error> {
        self.handle = None;
        Ok(())
    }
}

impl FS for RealFS {
    fn read_directory(&self, dir: &[u8]) -> Result<DirEntries, ReadError> {
        if !self.do_not_cache_entries {
            // First, check the cache
            if let Some(cached) = lock(&self.entries).get(dir) {
                // Cache hit: stop now
                return cached.clone();
            }
        }

        // Cache miss: read the directory entries
        let dir_name: Arc<[u8]> = Arc::from(dir);
        let mut accessed_entries = None;
        let names = readdir(&self.fp, dir).map_err(|mut err| {
            // Unwrap to get the underlying error
            err.canonical_error = err.canonical_error.unwrap_path_error();
            err
        });

        // Store data for watch mode
        if let Some(watch_data) = &self.watch_data {
            let mut watch_data = lock(watch_data);
            let state = if names.is_err() { StateDirUnreadable } else { StateDirHasAccessedEntries };
            let accessed = Arc::new(AccessedEntries::default());
            accessed_entries = Some(accessed.clone());
            watch_data.insert(
                dir.to_vec(),
                PrivateWatchData { accessed_entries: Some(accessed), state, ..Default::default() },
            );
        }

        let result = names.map(|names| {
            let mut data = HashMap::with_capacity(names.len());
            for name in names {
                // Call "stat" lazily for performance. The "@material-ui/icons" package
                // contains a directory with over 11,000 entries in it and running "stat"
                // for each entry was a big performance issue for that package.
                data.insert(lower_key(&name), Arc::new(Entry::new_lazy(dir_name.clone(), name)));
            }
            DirEntries { dir: dir_name, data: Some(Arc::new(data)), accessed_entries }
        });

        // Update the cache unconditionally. Even if the read failed, we don't want to
        // retry again later. The directory is inaccessible so trying again is wasted.
        if !self.do_not_cache_entries {
            lock(&self.entries).insert(dir.to_vec(), result.clone());
        }
        result
    }

    fn read_file(&self, path: &[u8]) -> Result<SharedBytes, ReadError> {
        let _guard = FileOpenGuard::new();
        let result = read_whole_file(path).map(SharedBytes::from).map_err(|original_error| ReadError {
            canonical_error: canonicalize_error(&self.fp, original_error.clone()),
            original_error,
        });

        // Store data for watch mode
        if let Some(watch_data) = &self.watch_data {
            let mut watch_data = lock(watch_data);
            let existing = watch_data.get(path).cloned();
            let ok = existing.is_some();
            let mut data = existing.unwrap_or_default();
            if result.is_err() {
                data.state = StateFileMissing;
            } else if !ok || data.state == StateDirUnreadable {
                // Note: If "read_directory" is called before "read_file" with this same
                // path, then "data.state" will be "StateDirUnreadable". In that case
                // we want to transition to "StateFileNeedModKey" because it's a file.
                data.state = StateFileNeedModKey;
            }
            data.file_contents = result.clone().unwrap_or_default();
            watch_data.insert(path.to_vec(), data);
        }

        result
    }

    fn open_file(&self, path: &[u8]) -> Result<Box<dyn OpenedFile>, ReadError> {
        let _guard = FileOpenGuard::new();
        let to_read_error = |original_error: Error| ReadError {
            canonical_error: canonicalize_error(&self.fp, original_error.clone()),
            original_error,
        };

        let f = File::open(os_path(path)).map_err(|err| to_read_error(Error::path_error("open", path, &err)))?;
        let info = f.metadata().map_err(|err| to_read_error(Error::path_error("stat", path, &err)))?;

        Ok(Box::new(RealOpenedFile { handle: Some(f), len: info.len() as usize }))
    }

    fn mod_key(&self, path: &[u8]) -> Result<ModKey, Error> {
        let _guard = FileOpenGuard::new();
        let result = modkey::mod_key(path);

        // Store data for watch mode
        if let Some(watch_data) = &self.watch_data {
            let mut watch_data = lock(watch_data);
            let existing = watch_data.get(path).cloned();
            let ok = existing.is_some();
            let mut data = existing.unwrap_or_default();
            if !ok {
                data.state = match &result {
                    Err(Error::ModKeyUnusable) => StateFileUnusableModKey,
                    Err(_) => StateFileMissing,
                    Ok(_) => StateFileHasModKey,
                };
            } else if data.state == StateFileNeedModKey {
                data.state = StateFileHasModKey;
            }
            data.mod_key = result.clone().unwrap_or_default();
            watch_data.insert(path.to_vec(), data);
        }

        result
    }

    fn is_abs(&self, p: &[u8]) -> bool {
        self.fp.is_abs(p)
    }

    fn abs(&self, p: &[u8]) -> Option<Vec<u8>> {
        Some(self.fp.abs(p))
    }

    fn dir(&self, p: &[u8]) -> Vec<u8> {
        self.fp.dir(p)
    }

    fn base(&self, p: &[u8]) -> Vec<u8> {
        self.fp.base(p)
    }

    fn ext(&self, p: &[u8]) -> Vec<u8> {
        self.fp.ext(p).to_vec()
    }

    fn join(&self, parts: &[&[u8]]) -> Vec<u8> {
        self.fp.clean(&self.fp.join(parts))
    }

    fn cwd(&self) -> &[u8] {
        &self.fp.cwd
    }

    fn rel(&self, base: &[u8], target: &[u8]) -> Option<Vec<u8>> {
        self.fp.rel(base, target).ok()
    }

    fn eval_symlinks(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.fp.eval_symlinks(path).ok()
    }

    fn kind(&self, dir: &[u8], base: &[u8]) -> (Vec<u8>, EntryKind) {
        let entry_path = self.fp.join(&[dir, base]);
        let mut symlink = Vec::new();

        // Use "lstat" since we want information about symbolic links
        let _guard = FileOpenGuard::new();
        let Ok(stat) = std::fs::symlink_metadata(os_path(&entry_path)) else {
            return (symlink, NoEntry);
        };
        let mut file_type = stat.file_type();

        // Follow symlinks now so the cache contains the translation
        if file_type.is_symlink() {
            let Ok(link) = self.fp.eval_symlinks(&entry_path) else {
                return (symlink, NoEntry); // Skip over this entry
            };

            // Re-run "lstat" on the symlink target to see if it's a file or not
            let Ok(stat2) = std::fs::symlink_metadata(os_path(&link)) else {
                return (symlink, NoEntry); // Skip over this entry
            };
            file_type = stat2.file_type();
            if file_type.is_symlink() {
                return (symlink, NoEntry); // This should no longer be a symlink, so this is unexpected
            }
            symlink = link;
        }

        // We consider the entry either a directory or a file
        if file_type.is_dir() {
            (symlink, DirEntry)
        } else {
            (symlink, FileEntry)
        }
    }

    fn watch_data(&self) -> WatchData {
        let WatchData { mut paths } = WatchData::default();
        let Some(watch_data) = &self.watch_data else {
            return WatchData { paths };
        };

        for (path, data) in lock(watch_data).iter() {
            // Each closure below needs its own copy of these loop variables
            let path = path.clone();
            let mut data = data.clone();
            let fp = self.fp.clone();

            // Each function should return true if the state has been changed
            if data.state == StateFileNeedModKey {
                match modkey::mod_key(&path) {
                    Err(Error::ModKeyUnusable) => data.state = StateFileUnusableModKey,
                    Err(_) => data.state = StateFileMissing,
                    Ok(key) => {
                        data.state = StateFileHasModKey;
                        data.mod_key = key;
                    }
                }
            }

            let key = path.clone();
            match data.state {
                StateDirUnreadable => {
                    paths.insert(
                        key,
                        Box::new(move || {
                            if readdir(&fp, &path).is_ok() {
                                return path.clone();
                            }
                            Vec::new()
                        }),
                    );
                }

                StateDirHasAccessedEntries => {
                    paths.insert(
                        key,
                        Box::new(move || {
                            let Ok(mut names) = readdir(&fp, &path) else {
                                return path.clone();
                            };
                            let Some(accessed_entries) = &data.accessed_entries else {
                                return Vec::new();
                            };
                            let accessed_entries = lock(&accessed_entries.state);
                            if let Some(all_entries) = &accessed_entries.all_entries {
                                // Check all entries
                                if names.len() != all_entries.len() {
                                    return path.clone();
                                }
                                names.sort();
                                if names != *all_entries {
                                    return path.clone();
                                }
                            } else {
                                // Check individual entries
                                let mut lookup: HashMap<Vec<u8>, &[u8]> = HashMap::with_capacity(names.len());
                                for name in &names {
                                    lookup.insert(lower_key(name), name);
                                }
                                for (name, &was_present) in &accessed_entries.was_present {
                                    let original_name = lookup.get(name).copied();
                                    if was_present != original_name.is_some() {
                                        return fp.clean(&fp.join(&[&path, original_name.unwrap_or(b"")]));
                                    }
                                }
                            }
                            Vec::new()
                        }),
                    );
                }

                StateFileMissing => {
                    paths.insert(
                        key,
                        Box::new(move || {
                            if std::fs::metadata(os_path(&path)).is_ok_and(|info| !info.is_dir()) {
                                return path.clone();
                            }
                            Vec::new()
                        }),
                    );
                }

                StateFileHasModKey => {
                    paths.insert(
                        key,
                        Box::new(move || {
                            if modkey::mod_key(&path) != Ok(data.mod_key) {
                                return path.clone();
                            }
                            Vec::new()
                        }),
                    );
                }

                StateFileUnusableModKey => {
                    paths.insert(
                        key,
                        Box::new(move || {
                            if !std::fs::read(os_path(&path)).is_ok_and(|buffer| buffer == data.file_contents[..]) {
                                return path.clone();
                            }
                            Vec::new()
                        }),
                    );
                }

                StateNone | StateFileNeedModKey => {}
            }
        }

        WatchData { paths }
    }
}
