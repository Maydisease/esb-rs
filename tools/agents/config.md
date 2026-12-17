# Task "config": finish `internal/config`

`internal/config/src/lib.rs` has only the TypeScript settings so far. Port both Go files completely:
`reference/esbuild/internal/config/config.go` (901 lines) and
`reference/esbuild/internal/config/globals.go` (1,064 lines), keeping what is already there (the
`js_lexer` crate uses it). Split the crate into `config.rs` and `globals.rs` like the Go package.
Add the dependencies you need to the crate's own `Cargo.toml` (`ast`, `compat`, `css_ast`, `helpers`,
`js_ast`, `logger`, `arena` are all in the workspace).

Things to get right:

- The tables in `globals.go` (known globals, pure functions and so on) must have exactly the entries
  that Go has. Don't type them by hand: generate the Rust from the Go source with a script next to
  the others (put it in `tools/gen_config_tables.py`, which is yours), and have the oracle dump the
  processed tables from Go so that the test compares every entry.
- `ProcessDefines` and `DefineData` merging: cover them with many random inputs, including defines
  that override the built-in ones and dotted names that share prefixes.
- Everything that is a function of plain values (loader and format helpers, the extension-to-loader
  matching by longest suffix, `TSConfig`/`TSConfigJSX` merging with `ApplyExtendedConfig` and
  `ApplyTo`, `PathTemplate` substitution and the placeholder helpers, `ShouldCallRuntimeRequire`,
  `CancelFlag`, ...) needs oracle cases over all values or many random ones.
- Go's `*regexp.Regexp` fields: don't add a dependency. Define a small `Regexp` type in this crate
  that wraps a matcher (`Arc<dyn Fn(&str) -> bool + Send + Sync>`) with a `match_string` method,
  mark it with a `Note:`, and list in your report every place in this package that uses anything
  else of Go's regexp API.
- Options that hold JavaScript expressions use the `js_ast` types, which live in an arena (`'a`).
  Read "AST memory model" in `AGENTS.md` and `internal/js_ast/src/js_ast.rs` first.
- `sync.Mutex` / atomics become their standard library equivalents; `Options` must be `Send + Sync`
  where the Go code shares it between goroutines (say in the report if that can't be done).

Files you may touch: `internal/config/**`, `tools/oracle/config/**`, `tools/gen_config_tables.py`.
Build directory name: `agent-config`. Accept with `tools/accept.sh config`.
