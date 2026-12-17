# Task "cli_parse": the command-line parser of `pkg/cli`

Port into the crate `pkg/cli` (it exists and is empty; add dependencies to its own `Cargo.toml`;
`api` is the crate with the public API types, `pkg/api`):

- `reference/esbuild/pkg/cli/cli.go` (100 lines) -> `src/cli.rs`: the documentation and the
  signatures. `ParseBuildOptions`, `ParseTransformOptions` and `ParseServeOptions` are part of this
  task. `Run` and `RunWithPlugins` are not (they need the build API): end the file with a `TODO:`
  that lists them, and don't write stand-ins.
- `reference/esbuild/pkg/cli/cli_impl.go` -> `src/cli_impl.rs`: lines 1–1197 (the option structs,
  `parseOptionsImpl`, `parseTargets`, `parseOptionsForRun`, the analyze flags) and lines 1427–1496
  and 1558–1594 (`parseServeOptionsImpl`, `parseLogLevel`, `parseLogStyle`). `runImpl` and
  `serveImpl` are not part of this task. What your code calls from them goes to `src/seam.rs` (see
  "Large tasks" in the rules).
- `reference/esbuild/pkg/cli/mangle_cache.go` (154 lines) -> `src/mangle_cache.rs`
- `reference/esbuild/pkg/cli/cli_js_table.go` (19 lines) -> `src/cli_js_table.rs`

This is how every flag of esbuild turns into options, and the error messages with their notes are
what users see, so they have to match byte for byte. The oracle is a test inside the Go package
(`tools/oracle/cli/oracle_test.go`, see `tools/oracle/fs/oracle_test.go` for how that works). For
every flag in `parseOptionsImpl`: each valid form, each invalid form that has its own message, the
flag given twice, the flag in the wrong mode (build, transform, serve), abbreviations and typos that
get a "did you mean" note. Then thousands of generated argument lists that mix flags. Write the
resulting options field by field as text on both sides and compare, with the messages. For the
mangle cache: parse and print many JSON files, valid and invalid.

Files you may touch: `pkg/cli/**`, `tools/oracle/cli/**`. Build directory name: `agent-cli_parse`.
Accept with `tools/accept.sh pkg/cli`.
