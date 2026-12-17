# Task "api_serve_watch": port `serve_other.go`, `serve_wasm.go`, and `watcher.go` in `pkg/api`

A sibling agent (`api_core`) is finishing `pkg/api/src/api.rs` and `api_impl.rs` in parallel.
This task ports the remaining 3 files of `pkg/api` into NEW, non-overlapping files:
1. `reference/esbuild/pkg/api/watcher.go` (199 lines) -> `pkg/api/src/watcher.rs`
2. `reference/esbuild/pkg/api/serve_other.go` (1,089 lines) + `serve_wasm.go` (21 lines) ->
   `pkg/api/src/serve.rs` (plus submodules like `serve_http.rs` if helpful)

## What to port

1. `pkg/api/src/watcher.rs` (port of `watcher.go:1–199`):
   - `WatchData` (`paths`, `wait_group` / channel), `Watcher` (`start`, `stop`, `set_watch_data`,
     `set_recent_items`, `try_to_find_dirty_path`, polling loop with exact `watchInterval` = 100ms,
     `maxRecentItemCount` = 16, `maxItemCountPerIter` = 64, `fs::FS::mod_key` comparison, exact
     log messages `"Watching ..."` / `"[watch] build started (change: ...)"`).
   - On `wasm32`, keep a clean compiling implementation (`#[cfg(not(target_arch = "wasm32"))]` for
     `std::thread::spawn` so `clippy --target wasm32-unknown-unknown` passes cleanly!).
2. `pkg/api/src/serve.rs` (port of `serve_other.go:1–1089` and `serve_wasm.go:1–21`):
   - On `#[cfg(target_arch = "wasm32")]`: `serve_wasm.go` behavior (returns error `"The \"serve\" API is not supported in WebAssembly"`).
   - On native (`#[cfg(not(target_arch = "wasm32"))]`):
     - Pure `std::net::TcpListener` HTTP/1.1 server (NO new external crates — `Cargo.toml` must NOT
       be modified!):
       - Request line + header parsing, `HEAD` / `GET` / `OPTIONS` / method handling, `Host` /
         `Origin` / CORS (`corsOrigin` exact & `*` matching), `Content-Type` (via
         `go_std::http::detect_content_type` + extension table matching Go's `mime.TypeByExtension`
         / esbuild's `serve_other.go` MIME handling), `Content-Length`, `Cache-Control`, ETag/hash
         diffing for SSE live reload!
       - Virtual output overlay on top of `servedir`, `index.html` serving, `fallback` SPA routing,
         directory listing HTML page (`escapeForHTML`, `escapeForAttribute`, exact HTML structure
         matching `serve_other.go`), `/favicon.ico` (using existing `crate::favicon::FAVICON`),
         keyfile/certfile exclusion from directory listing & serving!
       - Server-Sent Events endpoint `/esbuild` (`text/event-stream`, `added` / `removed` / `updated`
         JSON payload on rebuild, active stream fan-out, clean shutdown on `stop()`).
       - `ServeOptions` (`port`, `host`, `servedir`, `fallback`, `cors`, `keyfile`, `certfile`,
         `on_request`) and `ServeResult` (`port`, `hosts`) + `stop()` handle.
       - Note on TLS (`keyfile` / `certfile`): since we have no TLS crate in the workspace yet, if
         both `keyfile` and `certfile` are provided, validate file existence/readability and return a
         clear `TODO:` error note (or document it in your report) without panicking — and still port
         all of `keyfileToLower`/`certfileToLower` path-hiding and HTTP/SSE/overlay/listing logic
         100% faithfully!
   - Do NOT edit `api.rs`, `api_impl.rs`, or `seam.rs`! Only add `pub(crate) mod serve;` and
     `pub(crate) mod watcher;` in `pkg/api/src/lib.rs` (or keep `#[allow(dead_code)]` on internal
     entry points until `api_core` merges and wires `context.watch()`/`context.serve()` to them!).

## Testing against Go

Add comprehensive unit & integration tests in `pkg/api/tests/serve_watch_test.rs`:
- Test `Watcher` with real temp files (create/modify/delete/rename detection, `recent_items`
  priority, `stop()` clean termination, dirty path reporting).
- Test `serve` against a real ephemeral localhost port (`port: 0`):
  - Virtual build output overlay taking precedence over `servedir`
  - `servedir` static files, `index.html`, directory listing HTML (exact comparison against Go's
    `serve_other.go` HTML/escaping!), `fallback` route, `/favicon.ico`, `404` & `503` on build error
  - `CORS` headers (`Origin` matching, `*`, disallowed origins), `HEAD` vs `GET`, `..` path
    traversal normalization
  - SSE `/esbuild` stream receiving `{added, removed, updated}` events on rebuild and closing cleanly
    on `stop()`
  - `on_request` callback receiving status, method, path, remote address, duration
- Also test HTML escaping, directory listing generation, MIME detection, and SSE diffing directly
  against Go (via a Go comparison test or unit tests verified against `reference/esbuild/pkg/api/serve_other.go`)!
- Run boundary mutation checks and verify `tools/accept.sh pkg/api` passes with exit code 0!

Files you may touch: NEW files `pkg/api/src/serve*.rs`, `pkg/api/src/watcher.rs`,
`pkg/api/tests/serve_watch_test.rs`, plus ONLY `mod serve;` / `mod watcher;` lines in
`pkg/api/src/lib.rs`. Do NOT touch `pkg/api/src/api.rs`, `api_impl.rs`, `seam.rs`, `Cargo.toml`,
`AGENTS.md`, `tools/progress.py`, or any other crate.
Build directory name: `agent-api_serve_watch`. Accept with `tools/accept.sh pkg/api`.
