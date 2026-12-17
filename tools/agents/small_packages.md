# Task "small_packages": port `internal/xxhash`, `internal/runtime` and `internal/cli_helpers`

Three small packages, each into its own crate (the crates exist and are empty; add dependencies to
each crate's own `Cargo.toml` using the workspace names, e.g. `logger.workspace = true`):

1. `reference/esbuild/internal/xxhash` (309 lines) -> `internal/xxhash`. The oracle has to compare
   hashes of inputs of every length from 0 to 300 bytes and of large random inputs, written in one
   call and in many small writes of random sizes, and `Reset`.
2. `reference/esbuild/internal/runtime/runtime.go` (633 lines) -> `internal/runtime`, with
   `runtime_test.go`. Most of it is JavaScript source text that must be byte for byte identical: have
   the oracle write out the generated source for every combination of options and compare.
3. `reference/esbuild/internal/cli_helpers/cli_helpers.go` (64 lines) -> `internal/cli_helpers`.

Files you may touch: `internal/xxhash/**`, `internal/runtime/**`, `internal/cli_helpers/**`,
`tools/oracle/xxhash/**`, `tools/oracle/runtime/**`, `tools/oracle/cli_helpers/**`. Build directory
name: `agent-small_packages`. Accept with `tools/accept.sh xxhash runtime cli_helpers`.
