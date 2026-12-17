//! Port of esbuild's "internal/fs/modkey_unix.go".
//!
//! Note: The Go version of this file is only used on macOS, FreeBSD, and
//! Linux. This is used on every Unix because the standard library exposes
//! the same information on all of them.

use std::os::unix::fs::MetadataExt;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Error, ModKey, MOD_KEY_SAFETY_GAP};

pub(crate) fn mod_key(path: &[u8]) -> Result<ModKey, Error> {
    let stat = std::fs::metadata(crate::os_path(path)).map_err(|err| Error::from_io(&err))?;

    // We can't detect changes if the file system zeros out the modification time
    if stat.mtime() == 0 && stat.mtime_nsec() == 0 {
        return Err(Error::ModKeyUnusable);
    }

    // Don't generate a modification key if the file is too new
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|err| Error::Other(err.to_string().into_bytes()))?;
    let (now_sec, now_nsec) = (now.as_secs() as i64, now.subsec_nanos() as i64);
    let mtime_sec = stat.mtime() + MOD_KEY_SAFETY_GAP;
    if mtime_sec > now_sec || (mtime_sec == now_sec && stat.mtime_nsec() > now_nsec) {
        return Err(Error::ModKeyUnusable);
    }

    Ok(ModKey {
        inode: stat.ino(),
        size: stat.size() as i64,
        mtime_sec: stat.mtime(),
        mtime_nsec: stat.mtime_nsec(),
        mode: stat.mode(),
        uid: stat.uid(),
    })
}
