# Task "bundler_upstream_tests": port & pass the entire upstream `internal/bundler_tests` snapshot suite

Both `internal/bundler` (3,573 lines) and `internal/linker` (7,446 lines) are now 100% ported!
The new workspace crate `internal/bundler_tests` is already scaffolded in `Cargo.toml` with all
needed dependencies (`bundler`, `linker`, `cache`, `compat`, `config`, `fs`, `graph`, `helpers`,
`js_ast`, `js_parser`, `logger`, `resolver`, `test_util`).

Now port and run ALL 14 upstream test files in `reference/esbuild/internal/bundler_tests/` (35,625
lines of Go!) against the EXACT pinned snapshot files in
`reference/esbuild/internal/bundler_tests/snapshots/` (byte-for-byte identical output files AND
scan/compile logs, across BOTH `MockUnix` and `MockWindows`!):
- `bundler_test.go` (harness: `expectBundled`, `expectBundledUnix`, `unix2win`, snapshot parser &
  diffing, metafile/output formatting)
- `bundler_default_test.go`
- `bundler_dce_test.go`
- `bundler_css_test.go`
- `bundler_splitting_test.go`
- `bundler_glob_test.go`
- `bundler_importphase_test.go`
- `bundler_importstar_test.go`
- `bundler_importstar_ts_test.go`
- `bundler_loader_test.go`
- `bundler_lower_test.go`
- `bundler_packagejson_test.go`
- `bundler_ts_test.go`
- `bundler_tsconfig_test.go`
- `bundler_yarnpnp_test.go`

## How to do it

- Write a clean Python generator `tools/port_bundler_tests.py` (following the exact pattern of
  `tools/port_js_parser_tests.py`!) that reads the 14 `*_test.go` files from
  `reference/esbuild/internal/bundler_tests/` and generates clean Rust test files in
  `internal/bundler_tests/tests/`, reading expected snapshots directly from
  `reference/esbuild/internal/bundler_tests/snapshots/snapshots_*.txt`!
- **CRITICAL**: This is our ultimate end-to-end correctness hammer for `bundler` + `linker` +
  `resolver` + `js_parser` + `css_parser` + `js_printer` + `css_printer`!
  - Whenever an upstream snapshot test fails, investigate carefully!
  - If the failure is a REAL bug in `internal/bundler/src/`, `internal/linker/src/`,
    `internal/resolver/src/`, `internal/graph/src/`, `internal/js_parser/src/`,
    `internal/css_parser/src/`, `internal/js_printer/src/`, or `internal/css_printer/src/`,
    **FIX THE REAL BUG** cleanly and verify all existing crate tests & oracles still pass!
  - Do NOT alter snapshots or skip/ignore tests (`#[ignore]` is forbidden by `accept.sh`)!
  - Document EVERY real bug you find and fix (with the test name and root cause) in your report!
- Run `cargo fmt --all` and verify `tools/accept.sh bundler linker` AND
  `cargo test -p esbuild_bundler_tests` AND
  `cargo test -p esbuild_bundler_tests --features esbuild_arena/bump-nodes` (Wait: use
  `cargo test --workspace` and `cargo test --workspace --features esbuild_arena/bump-nodes`) ALL PASS
  with ZERO warnings and ZERO failures!

Files you may touch: `internal/bundler_tests/**`, NEW script `tools/port_bundler_tests.py`, and
targeted bug fixes in `internal/bundler/src/**`, `internal/linker/src/**` (or other `internal/*`
crates ONLY if a real upstream `bundler_tests` failure exposes a verified divergence from Go).
Do NOT touch `pkg/api`, `pkg/cli`, `cmd/esbuild`, `Cargo.toml`, `AGENTS.md`, `tools/progress.py`,
or `reference/esbuild`.
Build directory name: `agent-bundler_upstream_tests`. Accept with `tools/accept.sh bundler linker`.
