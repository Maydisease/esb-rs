// This file implements a polling file watcher for esbuild (i.e. it detects
// when files are changed by repeatedly checking their contents). Polling is
// used instead of more efficient platform-specific file system APIs because:
//
//   * Go's standard library doesn't have built-in APIs for file watching
//   * Using platform-specific APIs means using cgo, which I want to avoid
//   * Polling is cross-platform and esbuild needs to work on 20+ platforms
//   * Platform-specific APIs might be unreliable and could introduce bugs
//
// That said, this polling system is designed to use relatively little CPU vs.
// a more traditional polling system that scans the whole directory tree at
// once. The file system is still scanned regularly but each scan only checks
// a random subset of your files, which means a change to a file will be picked
// up soon after the change is made but not necessarily instantly.
//
// With the current heuristics, large projects should be completely scanned
// around every 2 seconds so in the worst case it could take up to 2 seconds
// for a change to be noticed. However, after a change has been noticed the
// change's path goes on a short list of recently changed paths which are
// checked on every scan, so further changes to recently changed files should
// be noticed almost instantly.

#![allow(dead_code)] // TODO: Wire this into internalContext.Watch in api_impl.go.

use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fs::WatchData;
use go_std::strconv::quote;
use logger::{Colors, OsFile, PathStyle, UseColor};

// The time to wait between watch intervals
const WATCH_INTERVAL_SLEEP: Duration = Duration::from_millis(100);

// The maximum number of recently-edited items to check every interval
const MAX_RECENT_ITEM_COUNT: usize = 16;

// The minimum number of non-recent items to check every interval
const MIN_ITEM_COUNT_PER_ITER: usize = 64;

// The maximum number of intervals before a change is detected
const MAX_INTERVALS_BEFORE_UPDATE: usize = 20;

pub(crate) struct Watcher {
    state: Mutex<WatchState>,
    fs: Arc<dyn fs::FS>,
    rebuild: Box<dyn Fn() -> Arc<WatchData> + Send + Sync>,
    delay_in_ms: isize,
    should_stop: AtomicBool,
    should_log: bool,
    use_color: UseColor,
    path_style: PathStyle,
    #[cfg(not(target_arch = "wasm32"))]
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

#[derive(Default)]
struct WatchState {
    // Note: Go's nil Paths map distinguishes the first build from a completed
    // build with no watched files. The context and watcher can share this map.
    data: Option<Arc<WatchData>>,
    recent_items: Vec<Vec<u8>>,
    // Note: Keep the full allocation and slide the end of the unscanned
    // prefix back so we only have to copy path bytes once per build.
    items_to_scan: Vec<Vec<u8>>,
    remaining_count: usize,
    items_per_iteration: usize,
}

pub(crate) fn new_watcher<T: Into<Arc<WatchData>>>(
    fs: Arc<dyn fs::FS>,
    rebuild: impl Fn() -> T + Send + Sync + 'static,
    delay_in_ms: isize,
    should_log: bool,
    use_color: UseColor,
    path_style: PathStyle,
) -> Arc<Watcher> {
    Arc::new(Watcher {
        state: Mutex::default(),
        fs,
        rebuild: Box::new(move || rebuild().into()),
        delay_in_ms,
        should_stop: AtomicBool::new(false),
        should_log,
        use_color,
        path_style,
        #[cfg(not(target_arch = "wasm32"))]
        worker: Mutex::default(),
    })
}

impl Watcher {
    pub(crate) fn set_watch_data(&self, data: impl Into<Arc<WatchData>>) {
        let mut state = self.state.lock().unwrap();

        // Print something for the end of the first build
        if self.should_log && state.data.is_none() {
            logger::print_text_with_color(OsFile::Stderr, self.use_color, |colors| self.watching_message(colors));
        }

        let data = data.into();
        state.items_to_scan.clear(); // Reuse memory
        state.remaining_count = 0;

        // Remove any recent items that weren't a part of the latest build
        state.recent_items.retain(|path| data.paths.contains_key(path));
        state.data = Some(data);
    }

    fn watching_message(&self, colors: Colors) -> String {
        let mut delay = String::new();
        if self.delay_in_ms > 0 {
            delay = format!(" with a {}ms delay", self.delay_in_ms);
        }
        format!("{}[watch] build finished, watching for changes{delay}...{}\n", colors.dim, colors.reset)
    }

    pub(crate) fn start(self: &Arc<Self>) -> Result<(), crate::Error> {
        // Note: wasm32-unknown-unknown doesn't support spawning a polling thread.
        #[cfg(target_arch = "wasm32")]
        return Err(Arc::new(std::io::Error::other("The \"watch\" API is not supported in WebAssembly")));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut worker = self.worker.lock().unwrap();
            let watcher = Arc::downgrade(self);
            *worker = Some(
                std::thread::Builder::new()
                    .spawn(move || {
                        // Note: Do not change these log messages without a breaking version change.
                        // People want to run regexes over esbuild's stderr stream to look for these
                        // messages instead of using esbuild's API.

                        while let Some(w) = watcher.upgrade() {
                            if w.should_stop.load(Ordering::SeqCst) {
                                break;
                            }

                            // Sleep for the watch interval
                            std::thread::sleep(WATCH_INTERVAL_SLEEP);

                            // Rebuild if we're dirty
                            let abs_path = w.try_to_find_dirty_path();
                            if !abs_path.is_empty() {
                                // Optionally wait before rebuilding
                                if w.delay_in_ms > 0 {
                                    // Note: time.Duration multiplication wraps as signed nanoseconds.
                                    let nanos = (w.delay_in_ms as i64).wrapping_mul(1_000_000);
                                    std::thread::sleep(Duration::from_nanos(nanos.max(0) as u64));
                                }

                                if w.should_log {
                                    logger::print_text_with_color(OsFile::Stderr, w.use_color, |colors| {
                                        w.build_started_message(colors, &abs_path)
                                    });
                                }

                                // Run the build
                                w.set_watch_data((w.rebuild)());

                                if w.should_log {
                                    logger::print_text_with_color(
                                        OsFile::Stderr,
                                        w.use_color,
                                        Self::build_finished_message,
                                    );
                                }
                            }
                        }
                    })
                    .map_err(|err| Arc::new(err) as crate::Error)?,
            );
            Ok(())
        }
    }

    fn build_started_message(&self, colors: Colors, abs_path: &[u8]) -> String {
        // Note: As in resolver.quote_file_path, quote the raw selected path
        // before conversion to PrettyPaths so %q preserves invalid UTF-8.
        let path = match self.path_style {
            logger::AbsPath => quote(abs_path),
            logger::RelPath => {
                let mut rel = self.fs.rel(self.fs.cwd(), abs_path).unwrap_or_else(|| abs_path.to_vec());
                for byte in &mut rel {
                    if *byte == b'\\' {
                        *byte = b'/';
                    }
                }
                quote(&rel)
            }
        };
        format!("{}[watch] build started (change: {path}){}\n", colors.dim, colors.reset)
    }

    fn build_finished_message(colors: Colors) -> String {
        format!("{}[watch] build finished{}\n", colors.dim, colors.reset)
    }

    pub(crate) fn stop(&self) {
        self.should_stop.store(true, Ordering::SeqCst);
        // Note: Joining the polling thread plays the role of stopWaitGroup.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(worker) = self.worker.lock().unwrap().take() {
            worker.join().unwrap();
        }
    }

    pub(crate) fn try_to_find_dirty_path(&self) -> Vec<u8> {
        let mut state = self.state.lock().unwrap();
        let WatchState { data, recent_items, items_to_scan, remaining_count, items_per_iteration } = &mut *state;
        let Some(data) = data else { return Vec::new() };

        // If we ran out of items to scan, fill the items back up in a random order
        if *remaining_count == 0 {
            if items_to_scan.is_empty() {
                items_to_scan.extend(data.paths.keys().cloned());
            }
            // Note: Use randomly seeded standard-library hashes in place of math/rand.
            let random = RandomState::new();
            for i in (1..items_to_scan.len()).rev() {
                // Fisher-Yates shuffle
                let j = ((random.hash_one(i) as u128 * (i + 1) as u128) >> 64) as usize;
                items_to_scan.swap(i, j);
            }
            *remaining_count = items_to_scan.len();

            // Determine how many items to check every iteration, rounded up
            *items_per_iteration =
                items_to_scan.len().div_ceil(MAX_INTERVALS_BEFORE_UPDATE).max(MIN_ITEM_COUNT_PER_ITER);
        }

        // Always check all recent items every iteration
        for (i, path) in recent_items.iter().enumerate() {
            let dirty_path = data.paths[path]();
            if !dirty_path.is_empty() {
                // Move this path to the back of the list (i.e. the "most recent" position)
                recent_items[i..].rotate_left(1);
                return dirty_path;
            }
        }

        // Check a constant number of items every iteration
        let end = *remaining_count;
        *remaining_count = end.saturating_sub(*items_per_iteration);
        let to_check = &items_to_scan[*remaining_count..end];

        // Check if any of the entries in this iteration have been modified
        for path in to_check {
            let dirty_path = data.paths[path]();
            if !dirty_path.is_empty() {
                // Mark this item as recent by adding it to the back of the list
                recent_items.push(path.clone());
                if recent_items.len() > MAX_RECENT_ITEM_COUNT {
                    // Remove items from the front of the list when we hit the limit
                    recent_items.remove(0);
                }
                return dirty_path;
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU8;

    fn mock_fs() -> Arc<dyn fs::FS> {
        fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/project")
    }

    fn watcher() -> Arc<Watcher> {
        new_watcher(mock_fs(), WatchData::default, 0, false, logger::ColorNever, logger::RelPath)
    }

    #[test]
    fn scan_sizes_and_full_coverage() {
        let watcher = watcher();
        assert!(watcher.try_to_find_dirty_path().is_empty());
        for (count, per_iteration) in [
            (0usize, 64),
            (1, 64),
            (63, 64),
            (64, 64),
            (65, 64),
            (1279, 64),
            (1280, 64),
            (1281, 65),
            (1299, 65),
            (1300, 65),
            (1301, 66),
        ] {
            let checked = Arc::new(Mutex::new(Vec::new()));
            let mut data = WatchData::default();
            for i in 0..count {
                let checked = checked.clone();
                data.paths.insert(
                    i.to_le_bytes().to_vec(),
                    Box::new(move || {
                        checked.lock().unwrap().push(i);
                        Vec::new()
                    }),
                );
            }
            watcher.set_watch_data(data);
            // Check two full cycles, including the partial batch at the end.
            for _ in 0..2 {
                let mut remaining = count;
                loop {
                    assert!(watcher.try_to_find_dirty_path().is_empty());
                    let state = watcher.state.lock().unwrap();
                    assert_eq!(state.items_per_iteration, per_iteration, "{count}");
                    remaining = remaining.saturating_sub(per_iteration);
                    assert_eq!(checked.lock().unwrap().len(), count - remaining, "{count}");
                    assert_eq!(state.remaining_count, remaining, "{count}");
                    if remaining == 0 {
                        break;
                    }
                }
                let mut scanned = std::mem::take(&mut *checked.lock().unwrap());
                scanned.sort_unstable();
                assert_eq!(scanned, (0..count).collect::<Vec<_>>());
            }
        }
    }

    #[test]
    fn recent_priority_eviction_and_filtering() {
        let watcher = watcher();
        let dirty = Arc::new(AtomicU8::new(0));
        let checked = Arc::new(Mutex::new(Vec::new()));
        let watch = |ids: &[u8]| {
            let mut data = WatchData::default();
            for &i in ids {
                let dirty = dirty.clone();
                let checked = checked.clone();
                data.paths.insert(
                    vec![i],
                    Box::new(move || {
                        checked.lock().unwrap().push(i);
                        // Directory callbacks may return a different path from the map key.
                        if dirty.load(Ordering::Relaxed) == i {
                            vec![i, 0xff]
                        } else {
                            Vec::new()
                        }
                    }),
                );
            }
            watcher.set_watch_data(data);
        };
        let recent = || watcher.state.lock().unwrap().recent_items.iter().map(|p| p[0]).collect::<Vec<_>>();
        watch(&(0..17).collect::<Vec<_>>());
        for i in 0..17 {
            dirty.store(i, Ordering::Relaxed);
            assert_eq!(watcher.try_to_find_dirty_path(), [i, 0xff]);
            assert_eq!(recent(), (i.saturating_sub(15)..=i).collect::<Vec<_>>());
        }
        checked.lock().unwrap().clear();
        dirty.store(5, Ordering::Relaxed);
        assert_eq!(watcher.try_to_find_dirty_path(), [5, 0xff]);
        assert_eq!(*checked.lock().unwrap(), [1, 2, 3, 4, 5]);
        assert_eq!(recent(), [1, 2, 3, 4, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 5]);
        assert_eq!(watcher.state.lock().unwrap().remaining_count, 17);

        watch(&[0, 2, 5, 6]);
        assert_eq!(recent(), [2, 6, 5]);
        checked.lock().unwrap().clear();
        dirty.store(6, Ordering::Relaxed);
        assert_eq!(watcher.try_to_find_dirty_path(), [6, 0xff]);
        assert_eq!(*checked.lock().unwrap(), [2, 6]);
        assert_eq!(recent(), [2, 5, 6]);
        assert_eq!(watcher.state.lock().unwrap().remaining_count, 4);

        watch(&[]);
        assert!(recent().is_empty());
        assert!(watcher.try_to_find_dirty_path().is_empty());
    }

    #[test]
    fn dirty_path_consumes_the_whole_batch() {
        let watcher = watcher();
        let mut data = WatchData::default();
        let dirty = Arc::new(AtomicBool::new(true));
        let checked = Arc::new(Mutex::new(Vec::new()));
        for i in 0..65u8 {
            let dirty = dirty.clone();
            let checked = checked.clone();
            data.paths.insert(
                vec![i],
                Box::new(move || {
                    checked.lock().unwrap().push(i);
                    if dirty.swap(false, Ordering::Relaxed) {
                        vec![i]
                    } else {
                        Vec::new()
                    }
                }),
            );
        }
        watcher.set_watch_data(data);
        let changed = watcher.try_to_find_dirty_path();
        let last = {
            let state = watcher.state.lock().unwrap();
            assert_eq!(state.remaining_count, 1);
            assert_eq!(changed, state.items_to_scan[1]);
            state.items_to_scan[0][0]
        };
        assert!(watcher.try_to_find_dirty_path().is_empty());
        assert_eq!(*checked.lock().unwrap(), [changed[0], changed[0], last]);
    }

    #[test]
    fn log_messages() {
        let plain = Colors::default();
        let color = logger::TERMINAL_COLORS;
        for delay in [-1, 0, 1, 250] {
            let w = new_watcher(mock_fs(), WatchData::default, delay, true, logger::ColorNever, logger::RelPath);
            let expected = match delay {
                1 => "[watch] build finished, watching for changes with a 1ms delay...\n",
                250 => "[watch] build finished, watching for changes with a 250ms delay...\n",
                _ => "[watch] build finished, watching for changes...\n",
            };
            assert_eq!(w.watching_message(plain), expected);
            assert_eq!(w.watching_message(color), format!("\x1b[37m{}\x1b[0m\n", expected.trim_end()));
        }
        assert_eq!(
            watcher().build_started_message(plain, b"/project/src\\sub/\"\n\xff.js"),
            "[watch] build started (change: \"src/sub/\\\"\\n\\xff.js\")\n"
        );
        let absolute = new_watcher(mock_fs(), WatchData::default, 0, true, logger::ColorAlways, logger::AbsPath);
        assert_eq!(
            absolute.build_started_message(color, "/project/字.js".as_bytes()),
            "\x1b[37m[watch] build started (change: \"/project/字.js\")\x1b[0m\n"
        );
        let windows = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockWindows, br"C:\src");
        let relative = new_watcher(windows, WatchData::default, 0, true, logger::ColorNever, logger::RelPath);
        assert_eq!(
            relative.build_started_message(plain, br"D:\file.js"),
            "[watch] build started (change: \"D:/file.js\")\n"
        );
        assert_eq!(Watcher::build_finished_message(plain), "[watch] build finished\n");
        assert_eq!(Watcher::build_finished_message(color), "\x1b[37m[watch] build finished\x1b[0m\n");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn watcher_stderr_sequence() {
        use std::process::Command;
        use std::sync::mpsc;

        // Run in a child so other tests can write to stderr concurrently.
        const CHILD: &str = "ESBUILD_TEST_WATCHER_STDERR";
        if std::env::var_os(CHILD).is_none() {
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["watcher_stderr_sequence", "--nocapture"])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(
                String::from_utf8(output.stderr).unwrap(),
                concat!(
                    "[watch] build finished, watching for changes with a 1ms delay...\n",
                    "[watch] build started (change: \"src/entry.js\")\n",
                    "[watch] build finished\n"
                )
            );
            return;
        }

        for should_log in [false, true] {
            let (rebuilt, done) = mpsc::channel();
            let watcher = new_watcher(
                mock_fs(),
                move || {
                    rebuilt.send(()).unwrap();
                    WatchData::default()
                },
                1,
                should_log,
                logger::ColorNever,
                logger::RelPath,
            );
            // An empty snapshot still counts as a completed first build.
            watcher.set_watch_data(WatchData::default());
            let mut data = WatchData::default();
            data.paths.insert(b"/project/src".to_vec(), Box::new(|| b"/project/src/entry.js".to_vec()));
            watcher.set_watch_data(data);
            watcher.start().unwrap();
            done.recv_timeout(Duration::from_secs(5)).unwrap();
            watcher.stop();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn stop_waits_for_in_flight_rebuild() {
        use std::sync::mpsc;
        use std::time::Instant;

        assert_eq!(WATCH_INTERVAL_SLEEP, Duration::from_millis(100));
        let (entered, in_rebuild) = mpsc::channel();
        let (release, blocked) = mpsc::channel::<()>();
        let blocked = Mutex::new(blocked);
        let timeout = Duration::from_secs(5);
        let watcher = new_watcher(
            mock_fs(),
            move || {
                entered.send(Instant::now()).unwrap();
                blocked.lock().unwrap().recv_timeout(timeout).unwrap();
                Arc::new(WatchData::default())
            },
            20,
            false,
            logger::ColorNever,
            logger::RelPath,
        );
        let mut data = WatchData::default();
        data.paths.insert(b"dir".to_vec(), Box::new(|| b"dir/file".to_vec()));
        watcher.set_watch_data(data);
        let before = Instant::now();
        watcher.start().unwrap();
        assert!(in_rebuild.recv_timeout(timeout).unwrap().duration_since(before) >= Duration::from_millis(120));

        let stopping = watcher.clone();
        let stop = std::thread::spawn(move || stopping.stop());
        let start = Instant::now();
        while !watcher.should_stop.load(Ordering::SeqCst) {
            assert!(start.elapsed() < timeout);
            std::thread::yield_now();
        }
        assert!(!stop.is_finished());
        release.send(()).unwrap();
        stop.join().unwrap();
        assert!(watcher.try_to_find_dirty_path().is_empty());
        watcher.stop();
    }
}
