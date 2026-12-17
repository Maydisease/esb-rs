//! Port of esbuild's "internal/cache/cache_fs.go".

use std::collections::HashMap;
use std::sync::Mutex;

use fs::{ModKey, ReadError, FS};
use go_std::SharedBytes;

// This cache uses information from the "stat" syscall to try to avoid re-
// reading files from the file system during subsequent builds if the file
// hasn't changed. The assumption is reading the file metadata is faster than
// reading the file contents.

#[derive(Default, Debug)]
pub struct FSCache {
    entries: Mutex<HashMap<String, FsEntry>>,
}

#[derive(Clone, Debug)]
struct FsEntry {
    contents: SharedBytes,
    mod_key: ModKey,
    is_mod_key_usable: bool,
}

impl FSCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read_file(&self, fs: &dyn FS, path: &str) -> Result<SharedBytes, ReadError> {
        let entry = {
            let entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
            entries.get(path).cloned()
        };

        // If the file's modification key hasn't changed since it was cached, assume
        // the contents of the file are also the same and skip reading the file.
        let mod_key_res = fs.mod_key(path);
        if let (Some(entry), Ok(mod_key)) = (&entry, &mod_key_res) {
            if entry.is_mod_key_usable && entry.mod_key == *mod_key {
                return Ok(entry.contents.clone());
            }
        }

        let contents = fs.read_file(path)?;

        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        entries.insert(
            path.to_owned(),
            FsEntry {
                contents: contents.clone(),
                mod_key: mod_key_res.as_ref().copied().unwrap_or_default(),
                is_mod_key_usable: mod_key_res.is_ok(),
            },
        );
        Ok(contents)
    }
}
