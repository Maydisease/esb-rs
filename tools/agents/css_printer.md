# Task "css_printer": port `internal/css_printer`

Port `reference/esbuild/internal/css_printer/css_printer.go` (1,323 lines) to the crate
`internal/css_printer` (it exists and is empty; add dependencies to its own `Cargo.toml`). Everything
it uses is ported: `ast`, `compat`, `config`, `css_ast`, `css_lexer`, `helpers`, `logger`, `sourcemap`.

The Go tests of this package parse CSS with `css_parser`, which isn't ported yet, so they can't be
ported now (say so in the report; they will be added with the parser). Test against Go like this
instead: `tools/oracle/css_ast` and `internal/css_ast/tests` already describe CSS trees as text that
both sides can build. Reuse that format (copy what you need into your own files) and extend it to
every rule, selector, token and media query type. The oracle generates many random trees, prints each
with Go under every combination of the printer options (minify whitespace, ASCII only, line limit,
source maps with input mappings, legal comments, unsupported features that change output), and the
Rust test builds the same tree, prints it and compares the bytes, the source map chunk, and the
import records that were marked. Cover string and URL quoting, identifier escaping, number and
dimension printing, and non-ASCII and invalid UTF-8 text.

Files you may touch: `internal/css_printer/**`, `tools/oracle/css_printer/**`. Build directory name:
`agent-css_printer`. Accept with `tools/accept.sh css_printer`.
