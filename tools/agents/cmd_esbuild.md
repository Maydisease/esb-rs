# Task "cmd_esbuild": port `cmd/esbuild` (`main.go`, `main_other.go`, `main_wasm.go`, `service.go`, `service_test.go`)

`pkg/api` is now 100% ported, and `cmd/esbuild` already has `stdio_protocol.rs`, `version.rs`,
and `Cargo.toml` configured with both `[lib] name = "esbuild_cmd"` (`src/lib.rs`) and
`[[bin]] name = "esbuild"` (`src/main.rs`).
A sibling agent (`cli_run`) is finishing `pkg/cli::run` in parallel; a temporary `cli::run` stub is
already present in `pkg/cli/src/cli.rs` with signature `pub fn run(os_args: &[String]) -> i32` so
`cmd/esbuild` compiles and tests independently right now.

## What to port

1. `reference/esbuild/cmd/esbuild/main.go` (386 lines), `main_other.go` (61 lines), and
   `main_wasm.go` (29 lines):
   - Put the core logic in library modules (e.g., `src/main_impl.rs` + `src/service.rs`) exported from
     `src/lib.rs`, and keep `src/main.rs` a thin entrypoint calling `esbuild_cmd::main_entry()` so
     both unit/integration tests and the `esbuild` binary share the exact same code!
   - Exact `help_text(colors: logger::Colors) -> String` byte-for-byte identical to Go's `helpText`
     (including checking `std::env::var_os("NO_COLOR").is_some()`!).
   - Exact CLI top-level flags:
     - `-h`, `-help`, `--help`, `/?` → `logger::print_text(OsFile::Stdout, LevelSilent, &raw_args, help_text)` and exit 0
     - `--version` → print `"{ESBUILD_VERSION}\n"` to stdout and exit 0
     - `--heap=<file>`, `--trace=<file>`, `--cpuprofile=<file>`:
       - On `#[cfg(target_arch = "wasm32")]`: match `main_wasm.go` verbatim (`"The \"--trace\" flag is not supported when using WebAssembly"`, etc.) and `is_serve_unsupported() -> true`.
       - On `#[cfg(not(target_arch = "wasm32"))]`: port `create_trace_file`, `create_heap_file`, `create_cpuprofile_file` creating the file and reporting the exact Go error messages on failure (`"Failed to create trace file: ..."`, `"Failed to create heap file: ..."`, `"Failed to create cpuprofile file: ..."`). Add a `Note:` comment that Go runtime pprof/trace payloads are not available in Rust. `is_serve_unsupported() -> false`.
       - Keep the `--cpuprofile` 30-second loop behavior when `cpuprofile_file` is set (matching `main.go:299-307`).
     - `--timing` (exact `starts_with("--timing")` match as in Go!) → `api_helpers::set_use_timer(true)`
     - `--service=<host_version>` → validate `host_version == ESBUILD_VERSION`, else exact Go error:
       `Cannot start service: Host version %q does not match binary version %q` (using `go_std::strconv::quote_str`) and exit 1
     - `--ping` (exact `starts_with("--ping")` match as in Go!) → `send_pings = true`
     - `--watch` / `--watch=true` / `--watch=forever` (rewriting `--watch=forever` → `--watch` in forwarded args) / `--serve` / `--serve=` / `--servedir=` / `--serve-fallback=`
     - Empty args + `logger::get_terminal_info(OsFile::Stdin).is_tty` → print help text and exit 0
     - Non-TTY stdin watcher thread for `--watch` / `--serve` (when `!is_stdin_tty && !is_watch_forever && !(is_serve && is_serve_unsupported())`), printing the exact dim `[watch]` / `[serve]` stop messages on stderr and exiting 0 on EOF / 1 on read error.
     - Invoke `cli::run(&os_args)` and exit with its code.
2. `reference/esbuild/cmd/esbuild/service.go` (1,452 lines):
   - Port the ENTIRE stdio binary service protocol (`serviceType`, `activeBuild`, `run_service(send_pings)`,
     plus testable `run_service_with_io` taking `Read` + `Write` streams!):
     - Protocol version handshake first packet (`ESBUILD_VERSION` length-prefixed).
     - Incoming request dispatch (`"build"`, `"transform"`, `"rebuild"`, `"dispose"`, `"cancel"`,
       `"watch"`, `"serve"`, `"serve-stop"`, `"format-msgs"`, `"analyze-metafile"`, `"resolve"`,
       `"ping"`, and unknown command error handling).
     - Outgoing response/request packet framing (4-byte little-endian length prefix), dedicated writer
       thread/channel so concurrent goroutines/threads never interleave packets.
     - `keep_alive_wait_group` (`helpers::make_thread_safe_wait_group()`) + active build lifecycle
       (`create_active_build`, `get_active_build`, `remove_active_build`, `dispose`, `cancel`,
       `within_rebuild_count`, `did_get_cancel`).
     - Bidirectional plugin callbacks over stdio (`onStart`, `onResolve`, `onLoad`, `onEnd`,
       `onDispose`, `resolve` via `build.resolve(...)`), using `config::compile_filter_for_plugin`
       for plugin regex filters!
     - Watch/Serve integration over stdio (`watch`, `serve`, `serve-stop`, `serve-request` callback
       notifications, `on-end` notifications).
     - All packet encoders/decoders (`encode_messages`, `decode_messages`, `encode_location`,
       `decode_location`, `encode_output_files`, `encode_mangle_cache`, `decode_mangle_cache`,
       `decode_string_array`, `decode_bytes_array`, etc.) preserving raw bytes in `PacketValue::String`
       / `PacketValue::Bytes` where Go strings can hold arbitrary bytes!
     - Keep `--ping` keepalive thread (`send_pings`).
3. Port `reference/esbuild/cmd/esbuild/service_test.go` (102 lines) into `cmd/esbuild/tests/` (or unit tests
   in `service.rs`): `test_handle_build_request_releases_active_build_after_error` (both
   `InvalidPluginRegExp` and `InvalidContextOptions` subtests, verifying active build cleanup and
   `keep_alive_wait_group` reaching zero).

## Conventions & Safety

- `#![forbid(unsafe_code)]` in `cmd/esbuild/src/lib.rs` and `cmd/esbuild/src/main.rs` (zero `unsafe`).
- Must compile warning-free on host, `x86_64-pc-windows-gnu`, `x86_64-unknown-linux-musl`,
  `--features esbuild_arena/bump-nodes`, AND `--lib --target wasm32-unknown-unknown`!
  - Note: `wasm32-unknown-unknown` builds only `--lib` (`cargo clippy --workspace --lib --target wasm32-unknown-unknown`), so guard any `std::thread::spawn` / `std::process::exit` / `Instant` only if needed for wasm32 lib compilation (actually `std::thread::spawn` and `std::process::exit` compile on wasm32-unknown-unknown in Rust std, just avoid Unix-only `std::os::unix` without `#[cfg(unix)]`!).
- Do NOT touch `pkg/cli/` (sibling agent `cli_run` owns it). Do NOT expect `cli::run` to actually build
  files yet in this worktree — test `service` (`build`, `transform`, `context`, `rebuild`, `cancel`,
  `dispose`, `watch`, `serve`, `format-msgs`, `analyze-metafile`, plugins, `resolve`, `ping`),
  `--version`, `--help`, and `--service=...` directly (none of which call `cli::run`!).

## Testing against Go

1. Keep existing `tools/oracle/esbuild/oracle_test.go` and `cmd/esbuild/tests/golden.rs` passing and
   reproducible (and extend `tools/oracle/esbuild/oracle_test.go` or add a dedicated Go comparison
   test in `cmd/esbuild/tests/` comparing Rust's `service` responses AND `help_text` / `--version` /
   `--service` mismatch error byte-for-byte against real Go `cmd/esbuild`!).
   - Make sure `tools/oracle/esbuild` stays deterministic, reproducible, < 3 MB, and >= 1000 cases!
   - Test end-to-end stdio service sessions (build, transform, context + rebuild + dispose, plugins
     with `onStart`/`onResolve`/`onLoad`/`onEnd`/`resolve`, `format-msgs`, `analyze-metafile`,
     error handling, invalid plugin regex, cancel, watch/serve request lifecycle) comparing responses
     against Go's `cmd/esbuild --service=0.28.2`!
2. Run boundary mutation checks and verify `tools/accept.sh cmd/esbuild` passes with exit code 0!

Files you may touch: `cmd/esbuild/src/**`, `cmd/esbuild/tests/**`, `tools/oracle/esbuild/**`.
Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, `pkg/cli/**`, or any other crate.
Build directory name: `agent-cmd_esbuild`. Accept with `tools/accept.sh cmd/esbuild`.
