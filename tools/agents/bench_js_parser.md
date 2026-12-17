# Task "bench_js_parser": benchmark Rust `js_parser` vs Go 1.26.1 on `typescript.js`

`internal/js_parser` is now 100% ported (both parse pass and visit/lowering passes). Now fulfill
`AGENTS.md` item 4: measure `js_parser` against Go 1.26.1 on `bench/data/typescript.js` (9.1 MB)
using the exact same driver and checksum!

## What to build

Follow the exact pattern of `tools/bench/js_lexer/main.go` + `internal/js_lexer/examples/bench.rs`
and `tools/bench/js_printer/main.go` + `internal/js_printer/examples/bench.rs`:
1. `tools/bench/js_parser/main.go`:
   - Reads the input JS file (`bench/data/typescript.js`), parses it with `js_parser.Parse` across
     relevant configurations (e.g. default ESNext, `--minify-syntax`, and `--target=es2017`
     lowering — or default + minify_syntax + es2017, matching `js_printer`'s 3-config style!),
     prints best / median of 30 runs (and with `--no-gc` for Go's CLI mode), plus a deterministic
     checksum over the resulting AST (e.g. symbol count, part count, stmt count, import record count,
     plus FNV-64a of `js_printer.Print` output — OR hash of `js_ast_text` / key AST counts so both
     Go and Rust prove they produced the exact same tree!).
2. `internal/js_parser/examples/bench.rs`:
   - Runs the EXACT same configurations on the same input file in release mode (both default heap
     allocator and report `--features esbuild_arena/bump-nodes` in your report!) and prints the
     EXACT same counts and checksum!
3. Extend `tools/run_bench.sh` to support `js_parser` cleanly (keeping `js_lexer` and `js_printer`
   working!).
4. Run `tools/run_bench.sh js_parser bench/data/typescript.js` (if `bench/data/typescript.js` is
   already present, use it; do NOT check it into git!).
   - Compare Go vs Rust best & median times.
   - Verify the counts and checksums match Go **100% identically**!
   - If Rust is slower than Go in any configuration, profile/identify the top hot spot(s) and report
     them clearly (and if there is a clean, safe, behavior-preserving speedup inside
     `internal/js_parser/src/` that doesn't conflict with anything, apply it ONLY if verified against
     all `js_parser` tests — otherwise focus on clean, accurate benchmarking and clear hotspot
     analysis so we don't conflict with `js_parser_upstream_tests`!).
   - Note: a sibling agent (`js_parser_upstream_tests`) is running in parallel on
     `internal/js_parser/tests/`. Do NOT touch `internal/js_parser/tests/` or `internal/js_parser/src/`
     unless strictly necessary — keep this task focused on `tools/bench/js_parser/`,
     `internal/js_parser/examples/bench.rs`, and `tools/run_bench.sh`!

Files you may touch: NEW files `tools/bench/js_parser/main.go`,
`internal/js_parser/examples/bench.rs`, and `tools/run_bench.sh`. Do NOT touch `Cargo.toml`,
`AGENTS.md`, `tools/progress.py`, `internal/js_parser/src/**`, or `internal/js_parser/tests/**`.
Build directory name: `agent-bench_js_parser`. Accept with `tools/accept.sh js_parser`.
