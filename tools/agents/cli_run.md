# Task "cli_run": finish `pkg/cli` (`Run`, `RunWithPlugins`, `runImpl`, `serveImpl`)

`pkg/api` is now 100% ported (including `build`, `transform`, `context`, `format_messages`,
`analyze_metafile`, plugins, `serve`, and `watch`), and `internal/resolver` is 100% ported!
`pkg/cli` already ports flag parsing (`parse_build_options`, `parse_transform_options`,
`parse_serve_options`, `mangle_cache.rs`, `cli_js_table.rs`). Only the CLI execution entry points
and seam removal remain!

## What to port

1. `reference/esbuild/pkg/cli/cli.go`:
   - `pub fn run(os_args: &[String]) -> i32` (`Run`, lines 25–32) — replaces the temporary lead stub
     currently in `pkg/cli/src/cli.rs`! Keep the exact signature `pub fn run(os_args: &[String]) -> i32`.
   - `pub fn run_with_plugins(os_args: &[String], plugins: Vec<api::Plugin>) -> i32` (`RunWithPlugins`,
     lines 34–38) — replaces the temporary lead stub in `pkg/cli/src/cli.rs`! Keep the exact signature.
2. `reference/esbuild/pkg/cli/cli_impl.go`:
   - `runImpl` (lines 1198–1425):
     - `--serve`, `--serve=...`, `--servedir=...`, `--serve-fallback=...` dispatch to `serve_impl`
       (note: Go's `serveImpl` returns `void` and `runImpl` returns `1` right after `serveImpl(osArgs)`!)
     - `filter_analyze_flags`, `parse_options_impl(..., ParseOptionsKind::KindInternal)`
     - Build path (`build_options` is `Some`):
       - `add_analyze_plugin` when `analyze != AnalyzeDisabled`
       - `metafile` path validation ahead of time (`fs::real_fs`, `abs`, `dir`, exact error
         `"Invalid metafile path: ..."`), writing metafile inside `PostBuildActions` plugin `on_end`
         using `fs::before_file_open()` / `fs::after_file_close()`, `fs::mkdir_all`, and exact error
         messages `"Failed to create output directory: ..."` / `"Failed to write to output file: ..."`
       - `mangleCache` path validation ahead of time (`fs::real_fs`, `abs`, `dir`, exact error
         `"Invalid mangle cache path: ..."`, `parse_mangle_cache`), writing mangle cache inside
         `PostBuildActions` plugin `on_end` with `print_mangle_cache` and exact error messages
       - Watch mode (`extras.watch`): `api::context(build_options)`, `ctx.watch(api::WatchOptions { delay: extras.watch_delay })`, then block forever (`loop { std::thread::park(); }`)
       - Normal build: `api::build(build_options)`, return `1` if `!result.errors.is_empty()`
     - Transform path (`transform_options` is `Some`):
       - Read all bytes from stdin (`std::io::stdin().read_to_end(...)`, exact error
         `"Could not read from stdin: ..."`), call `api::transform(bytes, transform_options)`,
         return `1` if `!result.errors.is_empty()`, write `result.code` raw bytes to stdout
     - Error path: `logger::print_error_with_note_to_stderr(os_args, &err.text, &err.note); return 1;`
     - Otherwise return `0`.
   - `serveImpl` (lines 1497–1556):
     - `parse_serve_options_impl`, `new_build_options` with `log_limit = 5`, `log_level = api::LogLevelInfo`
     - `filter_analyze_flags`, `parse_options_impl(..., KindInternal)`, `add_analyze_plugin`
     - `serve_options.on_request` formatting the exact colored dim/red/green/yellow log line to stderr
       (`"%s%s - %q %s%d%s [%dms]%s\n"` using `go_std::strconv::quote_str` for `method + " " + path`!)
     - `api::context(options)` → `ctx.serve(serve_options)` → optional `ctx.watch(api::WatchOptions::default())` → block forever (`loop { std::thread::park(); }`)
3. **Delete `pkg/cli/src/seam.rs` completely**!
   - Replace `seam::resolver_make_pretty_paths` with `resolver::make_pretty_paths`.
   - Replace `seam::api_analyze_metafile` with `api::analyze_metafile`.
   - Remove `mod seam;` from `pkg/cli/src/lib.rs`, remove `#[allow(dead_code)]` on `add_analyze_plugin`
     and `filter_analyze_flags` (if any), and remove all `TODO:` comments in `pkg/cli/src/`.

## Conventions & Safety

- `#![forbid(unsafe_code)]` in `pkg/cli/src/lib.rs` (zero `unsafe`).
- Arbitrary byte paths and arbitrary byte stdin/stdout contents (use `fs::real_fs` / `std::fs::write`
  with `go_std::path` / `OsStrExt` on Unix as used in `pkg/api/src/build.rs` so non-UTF-8 paths work
  on Unix and still compile cleanly on Windows and `wasm32-unknown-unknown`!).
- Verify `cargo clippy --workspace --all-targets`, Windows, Linux musl, `bump-nodes`, and `wasm32`
  all pass with 0 warnings!

## Testing against Go

1. Keep all existing `pkg/cli` golden tests and `tools/oracle/cli/oracle_test.go` passing and reproducible.
2. Add comprehensive integration/comparison tests (e.g., in `pkg/cli/tests/` and/or extending
   `tools/oracle/cli/oracle_test.go`) testing `cli::run` and `cli::run_with_plugins` against Go's
   `cli.Run` on:
   - building files (`--bundle`, `--outfile`, `--outdir`, `--minify`, `--sourcemap`)
   - `--metafile=...` (valid path, nested dir creation, invalid path, build error doesn't write metafile)
   - `--mangle-cache=...` (existing cache, creating new cache, invalid JSON cache error, invalid path)
   - `--analyze` and `--analyze=verbose`
   - `run_with_plugins` with custom plugins
   - transform via stdin/stdout (factoring an internal `run_impl_with_io` helper so tests don't have
     to mutate process-wide stdin/stdout, while `run`/`run_with_plugins` call it with real stdin/stdout!)
   - error exit codes (invalid flags, missing entry file, syntax error, invalid `--serve=...` port,
     watch/serve build option validation errors)
   - `serve_impl` `on_request` log line formatting (2xx green, 3xx yellow, 4xx/5xx red, quoted method+path)
3. Run boundary mutation checks and verify `tools/accept.sh pkg/cli` passes with exit code 0!

Files you may touch: `pkg/cli/src/**`, `pkg/cli/tests/**`, `tools/oracle/cli/**`.
Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, `cmd/esbuild/**`, or any other crate.
Build directory name: `agent-cli_run`. Accept with `tools/accept.sh pkg/cli`.
