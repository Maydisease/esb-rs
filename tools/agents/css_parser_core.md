# Task "css_parser_core": the core of `internal/css_parser`

Port these four files of `reference/esbuild/internal/css_parser` into the crate
`internal/css_parser` (it exists and is empty), each into a Rust file of the same name:
`css_parser.go` (2,529 lines), `css_parser_selector.go` (1,030), `css_parser_media.go` (412) and
`css_nesting.go` (511). Everything they import is ported (`ast`, `compat`, `config`, `css_ast`,
`css_lexer`, `helpers`, `logger`). Read "AST memory model" in `AGENTS.md`, `internal/css_ast/src`
and how `internal/css_ast/tests` writes CSS trees as text.

The other files of the package (`css_decls*.go`, `css_color_spaces.go`, `css_reduce_calc.go`) are a
later task, and these four call into them. That is the one place where this task may leave
something unfinished: put every function that you need from those files into `src/decls_seam.rs`,
with the right signature, a `TODO:` comment that names the Go function and file, and a body that
does what the Go function does when it has nothing to change (usually: return the input). Nothing
else may be unfinished. List in the report exactly which parser options reach the seam.

Testing: the Go tests of this package print the result with `css_printer`, which another agent is
porting right now, so compare trees instead. The oracle parses many CSS inputs with Go (use the
inputs of `css_parser_test.go` as the corpus, extracted by a script, plus generated ones: every
at-rule, nesting in every form, every selector and media query syntax, CSS modules with local and
global names, comments, `@import` conditions, bad input and every warning and error) under the
options that don't reach the seam, and writes the tree as text (the `css_ast` text form, extended
where needed), the import records, the symbols and the log messages. The Rust test parses the same
input and compares all of it byte for byte.

Files you may touch: `internal/css_parser/**`, `tools/oracle/css_parser/**`. Build directory name:
`agent-css_parser_core`. Accept with `tools/accept.sh css_parser`.
