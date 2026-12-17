# Task "go_path": Go's `path` package, and `cache_fs.go`

Two small things:

1. esbuild uses Go's standard `path` package (slash-separated paths, not `path/filepath`) in the
   resolver, the bundler, the linker and the API. Find every function of it that the Go reference
   uses outside of tests (`Clean`, `Join`, `Dir`, `Base`, `Ext`, `IsAbs`, `Split`, `Match` if used)
   and port them from the Go standard library (`$(go env GOROOT)/src/path`, keep the license header)
   into `internal/go_std/src/path.rs`, with the Go tests of that package (`path_test.go`,
   `match_test.go` if needed) and oracle cases in `tools/oracle/go_std`: thousands of generated paths
   (empty, dots, double dots past the root, repeated and trailing slashes, non-ASCII, invalid UTF-8,
   very long). Paths are bytes in Go: take and return bytes, and offer a `&str` form only where it is
   free. Then replace `go_path_clean` in `pkg/api/src/api_impl.rs` with a call to it (the test of it
   in `pkg/api/tests/api_impl_unit/mod.rs` moves to `go_std`).
2. `reference/esbuild/internal/cache/cache_fs.go` (52 lines) and the parts of `cache.go` (115
   lines) that don't need the parsers -> the crate `internal/cache` (it exists and is empty). What
   needs `cache_ast.go` stays out: end `cache.rs` with a `TODO:` that lists it. The oracle uses the
   mock file system and the real one (see `tools/oracle/fs/oracle_test.go`): reading a file twice,
   after a change of contents, after a change of the modification time only, a file that
   disappears, a directory instead of a file.

Files you may touch: `internal/go_std/src/path.rs` (new), the `mod` line in
`internal/go_std/src/lib.rs`, `internal/go_std/tests/**`, `tools/oracle/go_std/**`,
`pkg/api/src/api_impl.rs` and `pkg/api/tests/api_impl_unit/mod.rs` (only for `go_path_clean`),
`internal/cache/**`, `tools/oracle/cache/**`. Build directory name: `agent-go_path`. Accept with
`tools/accept.sh go_std pkg/api cache`.
