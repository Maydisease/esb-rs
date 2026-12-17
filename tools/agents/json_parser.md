# Task "json_parser": the three small parsers of `internal/js_parser`

The package `internal/js_parser` is huge. Three of its files stand on their own and other packages
need them early (the resolver reads `package.json` and `tsconfig.json` with them). Port them into the
crate `internal/js_parser` (it exists and is empty; add dependencies to its own `Cargo.toml`):

1. `reference/esbuild/internal/js_parser/json_parser.go` (247 lines) with `json_parser_test.go`
2. `reference/esbuild/internal/js_parser/sourcemap_parser.go` (436 lines)
3. `reference/esbuild/internal/js_parser/global_name_parser.go` (62 lines)

Put each in its own Rust file with the same name. Don't port anything from the other files of the
package; if one of these three needs a helper from them, port just that helper next to its use and
say so in the report. The lexer returns `LexResult` instead of panicking (see `AGENTS.md`), and the
results are `js_ast` expressions in an arena.

The Go tests of the JSON parser print the result with `js_printer`, which isn't ported. Compare the
parsed expression itself instead: write it as text on both sides (see the expression text format in
`tools/oracle/js_ast/helpers.go` and `internal/js_ast/tests/helpers_golden.rs`, and copy what you
need into your own files), including locations, and compare the log messages byte for byte. Port
every case of the Go test, and add generated ones: all JSON flavors and options (comments, trailing
commas, duplicate keys with the warning, `tsconfig.json` rules), numbers at the limits, every string
escape, lone surrogates, invalid UTF-8, deep nesting, and every error path. For the source map
parser: maps with and without `sourcesContent`, `sourceRoot`, `names`, index maps with `sections`,
`null` entries, bad VLQ data, and mappings that are out of order (Go sorts them).

Files you may touch: `internal/js_parser/**`, `tools/oracle/js_parser/**`. Build directory name:
`agent-json_parser`. Accept with `tools/accept.sh js_parser`.
