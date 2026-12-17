# Task "api_types": the public API types of `pkg/api`

Port the declarations of `reference/esbuild/pkg/api/api.go` (749 lines) into the crate `pkg/api` (it
exists and is empty), as `src/api.rs`: every type, constant and documentation comment, in the same
order. This is esbuild's public Go API, and the Rust crate will be the public Rust API, so the names
follow the conventions in `AGENTS.md` exactly. Also port `api_js_table.go` (50 lines) and
`favicon.go` (31 lines).

The functions at the end of `api.go` (`Build`, `Transform`, `Context`, `FormatMessages`,
`AnalyzeMetafile`, ...) call into `api_impl.go`, which is not part of this task. Don't write them
and don't write stand-ins for them: end the file with a `TODO:` comment that lists them.

Things to decide carefully and explain in the report: how Go callbacks (plugin callbacks, `OnEnd`,
watch and serve callbacks) become Rust closure types that are `Send + Sync`; how Go's optional
values and zero values map (`Option` only where Go distinguishes "not set"); and which fields hold
bytes rather than text. `internal/cli_helpers` has its own copy of the `Loader` enum: make yours
identical in values, and say in the report that the copy can be replaced.

The oracle writes the numeric value and the name of every constant of every enum type from Go, and
the result of every method on these types, and the Rust test compares them. Also add a test that
every type that the Go API hands to other goroutines is `Send + Sync`.

Files you may touch: `pkg/api/**`, `tools/oracle/api/**`. Build directory name: `agent-api_types`.
Accept with `tools/accept.sh pkg/api`.
