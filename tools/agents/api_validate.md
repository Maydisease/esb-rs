# Task "api_validate": the option validation of `pkg/api`

`pkg/api/src/api.rs` has the public types. Port these parts of
`reference/esbuild/pkg/api/api_impl.go` into `pkg/api/src/api_impl.rs`, in order:

- lines 1–900: all the `validate...` functions, the functions that convert locations and messages
  between the public and the internal form, and `cloneMangleCache`
- lines 1201–1253: `prettyPrintByteCount` and `printSummary`
- lines 2216–2591: `formatMsgsImpl`, the sorting of metafile entries, the `getObjectProperty...`
  helpers, `analyzeMetafileImpl` and `stripDirPrefix`

Everything else in the file (contexts, build, transform, plugins) is not part of this task. What
your code calls from there or from packages that aren't ported goes to `pkg/api/src/seam.rs` (see
"Large tasks" in the rules); `js_parser::ParseDefineExpr` is being ported by another agent, so it
goes there too. `validateRegex` compiles a regular expression: `config::Regexp` wraps a matcher (read
the note there), so take the compiler as a parameter and say so in the report.

These functions turn what the user passed in into internal options and error messages, so the text
of every message matters. The oracle is a test inside the Go package (`tools/oracle/api`, which has
`oracle_test.go` already: add files next to it). For every function: valid values, every invalid
value that has its own message, empty and odd input (non-ASCII, very long, invalid UTF-8), and for
`validateFeatures`, `validateDefines`, `validateLoaders`, `validateAlias`, `validateExternals` and
`validatePathTemplate` many generated combinations. Compare results and log messages byte for byte.
For `analyzeMetafileImpl` generate metafiles (the JSON is simple; see the Go code for what it reads)
with many inputs and outputs, shared and duplicated imports, with and without verbose and color.

Files you may touch: `pkg/api/src/api_impl.rs`, `pkg/api/src/seam.rs`, the `mod` lines in
`pkg/api/src/lib.rs`, `pkg/api/Cargo.toml`, `pkg/api/tests/**`, `tools/oracle/api/**`. Build
directory name: `agent-api_validate`. Accept with `tools/accept.sh pkg/api`.
