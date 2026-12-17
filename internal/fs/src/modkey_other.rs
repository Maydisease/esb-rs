//! Port of esbuild's "internal/fs/modkey_other.go".

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{Error, ModKey, MOD_KEY_SAFETY_GAP};

pub(crate) fn mod_key(path: &[u8]) -> Result<ModKey, Error> {
    let info = std::fs::metadata(crate::os_path(path)).map_err(|err| Error::path_error("stat", path, &err))?;

    // We can't detect changes if the file system zeros out the modification time
    let mtime = info.modified().map_err(|_| Error::ModKeyUnusable)?;
    let Ok(since_epoch) = mtime.duration_since(UNIX_EPOCH) else {
        return Err(Error::ModKeyUnusable);
    };
    if since_epoch.as_secs() == 0 {
        return Err(Error::ModKeyUnusable);
    }

    // Don't generate a modification key if the file is too new
    if mtime + Duration::from_secs(MOD_KEY_SAFETY_GAP as u64) > SystemTime::now() {
        return Err(Error::ModKeyUnusable);
    }

    Ok(ModKey {
        size: info.len() as i64,
        mtime_sec: since_epoch.as_secs() as i64,
        mode: if info.is_dir() { 1 } else { 0 } | if info.permissions().readonly() { 2 } else { 0 },
        ..Default::default()
    })
}
