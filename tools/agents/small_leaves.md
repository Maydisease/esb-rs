# Task "small_leaves": three small files that stand on their own

Each goes into a crate that exists and is empty (add dependencies to the crate's own `Cargo.toml`):

1. `reference/esbuild/cmd/esbuild/stdio_protocol.go` (205 lines) and `version.go` -> `cmd/esbuild`,
   as `src/stdio_protocol.rs` and `src/version.rs`. This is the binary protocol between esbuild and
   its JavaScript API, so every byte matters: the oracle (a test inside the Go package, see
   `tools/oracle/fs/oracle_test.go` for how that works) encodes and decodes many random packets with
   every value type, nested to several levels, with empty and large values, and the Rust test
   compares the bytes both ways and checks that bad input is rejected the way Go rejects it.
2. `reference/esbuild/internal/resolver/dataurl.go` (76 lines) -> `internal/resolver`, as
   `src/dataurl.rs`. Oracle: many data URLs (base64 and percent-encoded, with and without a MIME type
   and parameters, bad escapes, bad base64, non-ASCII), comparing the parsed parts and the decoded
   data and errors.
3. `reference/esbuild/internal/api_helpers/use_timer.go` -> `internal/api_helpers`.

The gate takes crates outside of `internal` by path. Files you may touch: `cmd/esbuild/**`,
`internal/resolver/**`, `internal/api_helpers/**`, `tools/oracle/esbuild/**`,
`tools/oracle/resolver/**`, `tools/oracle/api_helpers/**`. Build directory name:
`agent-small_leaves`. Accept with `tools/accept.sh cmd/esbuild resolver api_helpers`.
