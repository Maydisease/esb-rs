# Task "js_parser_upstream_tests": port all upstream JS/TS parser & printer test suites

Both `internal/js_parser` (26,429 lines) and `internal/js_printer` (5,025 lines) are now 100% ported!
`internal/js_parser/Cargo.toml` already has `js_printer`, `renamer`, `js_ast_text`, and `test_util`
in `[dev-dependencies]`.

Now port ALL FOUR upstream Go test files so every single upstream test runs end-to-end through
Rust's `js_parser::parse` + `js_printer::print` and compares byte-for-byte against Go's expected
output and diagnostics:
1. `reference/esbuild/internal/js_printer/js_printer_test.go` (1,173 lines) -> `internal/js_parser/tests/js_printer_test.rs`
   (Wait: keep it in `internal/js_parser/tests/` because `js_printer` doesn't depend on `js_parser`,
   whereas `js_parser` already has `js_printer` and `renamer` in `[dev-dependencies]`!)
2. `reference/esbuild/internal/js_parser/js_parser_lower_test.go` (960 lines) -> `internal/js_parser/tests/js_parser_lower_test.rs`
3. `reference/esbuild/internal/js_parser/ts_parser_test.go` (3,357 lines) -> `internal/js_parser/tests/ts_parser_test.rs`
4. `reference/esbuild/internal/js_parser/js_parser_test.go` (6,982 lines) -> `internal/js_parser/tests/js_parser_test.rs`

## How to do it

- Write a clean Python generator or port script (or port directly — look at how
  `tools/port_js_lexer_test.py` and `css_parser_test.rs` / `css_printer_test.rs` did it!) so EVERY
  single test function and `expectPrinted*` / `expectParseError*` assertion from those 4 Go files is
  faithfully translated and executed — zero skipped or `#[ignore]` tests!
- **CRITICAL**: When any upstream test fails, investigate carefully!
  - If the failure reveals a REAL bug in `internal/js_parser` or `internal/js_printer` (where Rust
    differs from Go!), **FIX THE BUG** cleanly in `internal/js_parser/src/` or `internal/js_printer/src/`
    (and check that all existing oracles still pass!).
  - Do NOT alter expected outputs to hide bugs! Expected outputs and error messages must match
    `reference/esbuild` byte-for-byte.
  - Document every real bug you discovered and fixed in your report!
- Also verify `runtime::SOURCE` parses and prints cleanly in a test (matching `reference/esbuild/internal/runtime/runtime_test.go`).
- Verify `tools/accept.sh js_parser js_printer` passes completely (both default and `bump-nodes`,
  all 5 clippy targets, zero warnings, zero `#[ignore]`).

Files you may touch: NEW test files `internal/js_parser/tests/js_parser_test.rs`,
`internal/js_parser/tests/js_parser_lower_test.rs`, `internal/js_parser/tests/ts_parser_test.rs`,
`internal/js_parser/tests/js_printer_test.rs` (plus helper test module under `internal/js_parser/tests/`),
optional generator script `tools/port_js_parser_tests.py`, and bug fixes in `internal/js_parser/src/**`
or `internal/js_printer/src/**` ONLY if a real upstream test catches a genuine discrepancy against Go.
Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, or any golden oracle files unless a bug
fix changes an oracle.
Build directory name: `agent-js_parser_upstream_tests`. Accept with `tools/accept.sh js_parser js_printer`.
