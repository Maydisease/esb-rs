# Task "api_core": finish `pkg/api/api.go` and `pkg/api/api_impl.go`

All internal packages (`bundler`, `linker`, `resolver`, `cache`, `graph`, `js_parser`, `css_parser`,
etc.) are now 100% ported and wired in `pkg/api/Cargo.toml`!
`pkg/api` already has all public types (`api.rs`, `api_js_table.rs`, `favicon.rs`) and option
validation, message conversion, message formatting, and metafile analysis (`api_impl.rs`, porting
lines 1–900, 1201–1253, 2216–2591 of `api_impl.go`).

A sibling agent (`api_serve_watch`) is porting `serve_other.go`, `serve_wasm.go`, and `watcher.go`
in parallel into NEW files `pkg/api/src/serve.rs` and `pkg/api/src/watcher.rs`.

## What to port

1. `reference/esbuild/pkg/api/api.go` remaining entry-point functions (into `pkg/api/src/api.rs`
   and re-exported from `src/lib.rs`):
   - `pub fn build(options: BuildOptions) -> BuildResult` (`Build`)
   - `pub fn context(options: BuildOptions) -> (Option<BuildContext>, Vec<Message>)` (`Context`)
     (check how `BuildContext` is currently defined in `api.rs` — match Go's `BuildContext` methods:
     `rebuild`, `watch`, `serve`, `cancel`, `dispose`)
   - `pub fn transform(code: impl Into<Vec<u8>>, options: TransformOptions) -> TransformResult`
     (or `code: &[u8]` / `&str` — check existing `api.rs` & `pkg/cli` conventions! Wait: Go's
     `Transform(code string, options TransformOptions)` accepts arbitrary bytes — check what
     `TransformResult.code` uses in `pkg/api/src/api.rs` and match it cleanly!)
   - `pub fn format_messages(messages: &[Message], options: FormatMessagesOptions) -> Vec<String>`
   - `pub fn analyze_metafile(metafile: &str, options: AnalyzeMetafileOptions) -> String`
2. `reference/esbuild/pkg/api/api_impl.go` lines **901–1200** and **1254–2215** (into `pkg/api/src/api_impl.rs`
   or submodules like `context.rs`, `plugins.rs`, `transform.rs` for readability):
   - `contextImpl`, `internalContext` (`rebuild`, `activeBuild`, `cancel`, `dispose`, `watch`, `serve`)
   - `buildImpl` (file writing with `writeFileWithCreateDir`, metafile writing, `allowOverwrite`
     checks, `mangleCache` read/update, `onEnd` callbacks, `OutputFile` hash computation via `xxhash`,
     `bundler::scan_bundle` + `bundle.compile(..., &mut linker::link_bundle)`)
   - `transformImpl` (JS/TS/JSX/CSS/JSON/text/base64/dataurl/binary/empty/copy transform via
     `bundler::scan_bundle` + `linker::link_bundle`, source map, mangle cache, legal comments)
   - `loadPlugins` (`PluginBuild` with `on_start`, `on_end`, `on_dispose`, `on_resolve`, `on_load`,
     `resolve`, `initial_options`, `esbuild` version)
   - `writeFileWithCreateDir` (atomic-safe dir creation + executable bit on Unix, Windows-compatible)
   - `formatMessagesImpl` & `analyzeMetafileImpl` entry wiring
3. **Remove `pkg/api/src/seam.rs` completely**! Replace its two stand-ins with real
   `resolver::is_package_path` and `bundler::default_extension_to_loader_map`.
4. For `serve` and `watch` (owned by sibling `api_serve_watch`), put tiny `TODO:` stubs in a NEW
   file `pkg/api/src/seam_serve_watch.rs` (`new_watcher`, `Watcher`, `serve_impl`, `ServeResult`)
   matching Go's `watcher.go` / `serve_other.go` signatures so merging `api_serve_watch` is trivial!
5. Port `reference/esbuild/pkg/api/api_test.go` (338 lines) and `api_impl_test.go` (57 lines) into
   `pkg/api/tests/api_test.rs`! (Skip ONLY any serve/watch subtest that hits `seam_serve_watch`, or
   put a clear `// TODO: enabled after api_serve_watch merges` note — do NOT use `#[ignore]`, since
   `accept.sh` forbids `#[ignore]`!)

Important conventions:
- Zero `unsafe`!
- Guard Unix-only executable permission bits (`std::os::unix::fs::PermissionsExt`) with `#[cfg(unix)]`
  so Windows and `wasm32-unknown-unknown` clippy passes cleanly!
- Keep all existing `pkg/api` tests and golden oracle passing!

## Testing against Go

Extend `tools/oracle/api/` (and `pkg/api/tests/golden.rs`) OR add a dedicated end-to-end oracle test
in `pkg/api/tests/` verifying `Build`, `Transform`, `Context`/`Rebuild`, `FormatMessages`,
`AnalyzeMetafile`, and plugins (`onResolve`, `onLoad`, `onStart`, `onEnd`, `onDispose`) byte-for-byte
against Go! Keep `tools/run_oracle.sh pkg/api` passing, reproducible, and < 3 MB.
Run boundary mutation checks and verify `tools/accept.sh pkg/api` passes with exit code 0.

Files you may touch: `pkg/api/src/**` (EXCEPT do NOT create `src/serve.rs` or `src/watcher.rs`),
`pkg/api/tests/**`, `tools/oracle/api/**`. Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`,
or any other crate.
Build directory name: `agent-api_core`. Accept with `tools/accept.sh pkg/api`.
