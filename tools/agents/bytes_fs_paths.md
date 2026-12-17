# Task "bytes_fs_paths": Make `fs` paths arbitrary bytes (Step 2 of the bytes decision)

Read "Strings that can hold lone surrogates or invalid UTF-8 become bytes" (Step 2) and "Known
behavior differences from Go" in `AGENTS.md`. `logger::Path.text` is already `Vec<u8>`. Before
`internal/resolver` is ported, `internal/fs` paths need to be bytes too so that non-UTF-8 file
names on Unix (and arbitrary byte paths in `MockFS` / zip archives / `FSCache`) round-trip byte
for byte like Go instead of turning into U+FFFD.

## What to change

1. `internal/fs`:
   - Change path parameters and return values on `fs::FS`, `DirEntries`, `Entry`, `WatchData`,
     `RealFSOptions`, `mock_fs`, `real_fs`, `parse_yarn_pnp_virtual_path`, `GoFilepath`, and
     `fs::Error` path formatting to operate on bytes (`&[u8]` / `Vec<u8>` / `Arc<[u8]>` or
     `SharedBytes` where shared). Keep `fs::Error`'s `Display` matching Go's `err.Error()` byte-for-
     byte (or exact string representation where Go prints paths).
   - On Unix (`#[cfg(unix)]`), convert between `&[u8]` and `OsStr`/`Path` via
     `std::os::unix::ffi::{OsStrExt, OsStringExt}` so files whose names aren't valid UTF-8 can be
     BOTH listed AND opened/read/stated without U+FFFD loss! (This removes the known difference in
     `AGENTS.md`.)
   - On non-Unix / Windows (`#[cfg(not(unix))]` / `x86_64-pc-windows-gnu` / `wasm32`), keep full
     compilation and exact Windows path semantics cleanly (convert via UTF-8/lossy only at the
     OS API boundary on non-Unix, while keeping `GoFilepath` and `MockFS` byte-accurate on all
     platforms).
   - Update `tools/oracle/fs/oracle_test.go` and `internal/fs/tests/**` to include non-UTF-8 path
     cases in `MockFS`, `GoFilepath`, zip archives, and (on Unix) `RealFS` (creating, listing,
     reading, and stating a file with invalid UTF-8 bytes in its name where the filesystem allows
     it — note macOS APFS rejects invalid UTF-8 filenames at the kernel level, so guard real-FS
     invalid-UTF-8 creation gracefully if the OS returns EILSEQ/EINVAL, while always testing
     `MockFS`, `GoFilepath`, and zip!).
2. Update callers of `internal/fs` in this task's scope:
   - `internal/cache`: `FSCache::read_file(&self, fs: &dyn FS, path: &[u8])` (and `entries` key
     `Vec<u8>`), update `internal/cache/tests/**` and `tools/oracle/cache/oracle_test.go` (include
     invalid UTF-8 path in MockFS).
   - `internal/helpers/src/path.rs`: `file_path_from_file_url` / `file_path_from_file_url_bytes`
     if affected by `fs.cwd()` returning `&[u8]`.
   - `pkg/api`, `pkg/cli`, `cmd/esbuild`: update all calls to `fs::FS` (`is_abs`, `abs`, `dir`,
     `base`, `ext`, `join`, `cwd`, `rel`, `read_file`, etc.) cleanly (convert `&str` CLI/API
     option strings via `.as_bytes()` where appropriate, and keep `pkg/api` / `pkg/cli` tests and
     oracles passing 100%).

Files you may touch: `internal/fs/**`, `tools/oracle/fs/**`, `internal/cache/**`,
`tools/oracle/cache/**`, `internal/helpers/src/path.rs`, `internal/helpers/tests/**`,
`pkg/api/**`, `tools/oracle/api/**`, `pkg/cli/**`, `tools/oracle/cli/**`, `cmd/esbuild/**`.
Do NOT touch `internal/js_parser`, `internal/css_ast`, `internal/css_parser`, `internal/css_printer`,
`Cargo.toml`, `AGENTS.md`, or `tools/progress.py`.
Build directory name: `agent-bytes_fs_paths`. Accept with `tools/accept.sh fs cache helpers pkg/api pkg/cli`.
