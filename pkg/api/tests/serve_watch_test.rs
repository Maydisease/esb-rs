//! File-system integration tests. The HTTP/SSE tests in src/serve_tests.rs
//! run inside the crate to access the private handler and transport before
//! internalContext is connected to the public BuildContext API.
#![cfg(not(target_arch = "wasm32"))]

use std::sync::{mpsc, Arc};
use std::time::Duration;

// The watcher is crate-private until internalContext is wired up.
#[path = "../src/watcher.rs"]
mod watcher;
use esbuild_api::Error;
use watcher::new_watcher;

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("esbuild-watch-{name}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn file(&self, name: &str) -> Vec<u8> {
        fs::os_bytes(self.0.join(name).into_os_string())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn real_fs() -> Arc<dyn fs::FS> {
    fs::real_fs(fs::RealFSOptions { want_watch_data: true, do_not_cache: true, ..Default::default() }).unwrap()
}

fn watch_file(path: &[u8]) -> fs::WatchData {
    let fs = real_fs();
    let _ = fs.read_file(path);
    fs.watch_data()
}

#[test]
fn real_file_dirty_paths() {
    let dir = TempDir::new("paths");
    let file = dir.file("input.js");
    let other = dir.file("other.js");
    let w = new_watcher(real_fs(), fs::WatchData::default, 0, false, logger::ColorNever, logger::RelPath);
    w.set_watch_data(watch_file(&file));
    assert!(w.try_to_find_dirty_path().is_empty());
    std::fs::write(fs::os_path(&file), "one").unwrap();
    assert_eq!(w.try_to_find_dirty_path(), file);
    w.set_watch_data(watch_file(&file));
    assert!(w.try_to_find_dirty_path().is_empty());
    std::fs::write(fs::os_path(&file), "changed").unwrap();
    assert_eq!(w.try_to_find_dirty_path(), file);
    w.set_watch_data(watch_file(&file));
    std::fs::rename(fs::os_path(&file), fs::os_path(&other)).unwrap();
    assert_eq!(w.try_to_find_dirty_path(), file);
    w.set_watch_data(watch_file(&other));
    std::fs::remove_file(fs::os_path(&other)).unwrap();
    assert_eq!(w.try_to_find_dirty_path(), other);

    // An observed missing directory entry should return the created file
    // as the dirty path instead of the path of the monitored directory.
    let fs = real_fs();
    let entries = fs.read_directory(&dir.file("")).unwrap();
    assert!(entries.get(b"input.js").0.is_none());
    w.set_watch_data(fs.watch_data());
    assert!(w.try_to_find_dirty_path().is_empty());
    std::fs::write(fs::os_path(&file), "created").unwrap();
    assert_eq!(w.try_to_find_dirty_path(), file);
}

#[test]
fn poll_rebuild_and_stop() {
    let dir = TempDir::new("poll");
    let path = dir.file("src.js");
    let input = path.clone();
    let (tx, rx) = mpsc::channel();
    let w = new_watcher(
        real_fs(),
        move || {
            let data = watch_file(&input);
            tx.send(std::fs::read(fs::os_path(&input)).ok()).unwrap();
            data
        },
        0,
        false,
        logger::ColorNever,
        logger::RelPath,
    );
    w.set_watch_data(watch_file(&path));
    w.start().unwrap();
    for contents in ["create", "modify"] {
        std::fs::write(fs::os_path(&path), contents).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap(), contents.as_bytes());
    }
    std::fs::remove_file(fs::os_path(&path)).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), None);
    w.stop();
    std::fs::write(fs::os_path(&path), "after stop").unwrap();
    assert!(rx.recv_timeout(Duration::from_millis(250)).is_err());
    assert_eq!(w.try_to_find_dirty_path(), path);
}
