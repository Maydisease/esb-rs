# Task "bench_js_printer": measure the JavaScript printer against Go

`internal/js_printer` is ported and matches Go's output, but its speed has never been measured.
The Rust parser isn't finished, so the tree has to come from Go: `tools/oracle/js_ast_text/dump.go`
writes a whole AST as text and the crate `internal/js_ast_text` loads it.

Build a benchmark like `tools/run_bench.sh js_lexer <file>` (read that script and
`tools/bench/js_lexer`, and "Performance" in `AGENTS.md`): `tools/run_bench.sh js_printer <file>`.

- The Go side parses the file with Go's parser, makes the symbols and the renamer the way
  `js_printer_test.go` does, and prints it 30 times under each of three configurations (default,
  minify whitespace, minify whitespace + source map), timing only the printing; it also writes the
  tree once as text for the Rust side (to a file in `target/`, not into the repository).
- The Rust side loads that text (not timed), prints 30 times under the same configurations, and
  times only the printing. Build it in release mode with the settings of the lexer benchmark.
- Both print the size and a checksum of the output, which have to be identical, and the minimum and
  the median time.

Run it on `bench/data/typescript.js` (download it as `AGENTS.md` says if it's missing). Report the
numbers. If the Rust printer is slower than Go in a configuration, profile it (`cargo flamegraph`
isn't installed; use `sample` on macOS or counters in the code) and report where the time goes, with
the three largest causes. Don't change `internal/js_printer` in this task: describe the fixes you
would make and what each should gain. If loading the text of a tree this big is a problem (memory
or minutes of time), say so and measure on the largest prefix that works.

Files you may touch: `tools/bench/js_printer/**` (new), `tools/run_bench.sh` (add the case, don't
change the lexer one), a `[[bench]]` or `[[example]]` target and dev-dependencies in
`internal/js_printer/Cargo.toml`, `internal/js_printer/benches/**` or `examples/**` (new). Build
directory name: `agent-bench_js_printer`. There is no golden data in this task: accept with
`tools/accept.sh` (no crate) and by running the benchmark.
