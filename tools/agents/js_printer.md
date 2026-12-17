# Task "js_printer": port `internal/js_printer`

Port `reference/esbuild/internal/js_printer/js_printer.go` (5,025 lines) to the crate
`internal/js_printer` (it exists and is empty; add dependencies to its own `Cargo.toml`). Everything
it imports is ported: `ast`, `compat`, `config`, `helpers`, `js_ast`, `logger`, `renamer`,
`sourcemap`.

Two things to do first:

1. The printer works on a finished tree that it must not change, but it calls helpers in
   `js_ast_helpers.rs` that take an expression apart (see the note at the top of that file and "AST
   memory model" in `AGENTS.md`). So it has to copy what it passes to them. `arena::CloneIn` exists,
   but the `js_ast` types don't implement it yet: add `internal/js_ast/src/clone_in.rs` with
   `CloneIn` for every node type (generate it from the struct definitions with a script,
   `tools/gen_js_ast_clone_in.py`, rather than writing 100 impls by hand), and a test that a copy of
   every tree in the `js_ast_text` golden data writes the same text as the original. That file and
   the `mod` line for it are the only changes you may make in `internal/js_ast`.
2. Where Go's printer builds temporary nodes on the fly, use a scratch arena that the printer owns.

Testing against Go: the Rust parser doesn't exist yet, so the trees come from Go. The crate
`internal/js_ast_text` reads a whole AST from text that `tools/oracle/js_ast_text/dump.go` writes
(use it through `include.txt`). The oracle parses each input with Go, makes the symbol map and the
renamer the way `js_printer_test.go` does, prints with Go, and writes the options, the tree as text
and what was printed (the JavaScript, the source map chunk, and the other fields of the result). The
Rust test loads the tree, prints it and compares the bytes. Inputs: every case of
`js_printer_test.go` with its options (extract them with a script, as
`tools/oracle/js_ast_text/extract_corpus.py` does for the parser tests), the parser test corpus from
that directory, and generated trees for what a parser can't produce. Options: every one that changes
the output, alone and in pairs (minify whitespace, minify syntax, ASCII only, the line limit, each
output format, legal comments, source maps with and without input mappings, unsupported features,
`NeedsMetafile`, mangled properties, each renamer). Also port and compare the exported helpers
(`QuoteIdentifier`, `QuoteForJSON`, `PrintExpr` and so on) with their own cases, including lone
surrogates and invalid UTF-8. Numbers go through `go_std::strconv` (see "Known behavior differences"
in `AGENTS.md`). Golden data: hashes, as the rules say.

Files you may touch: `internal/js_printer/**`, `tools/oracle/js_printer/**`,
`internal/js_ast/src/clone_in.rs` (new), the one `mod` line in `internal/js_ast/src/lib.rs`,
`internal/js_ast/tests/clone_in.rs` (new), `tools/gen_js_ast_clone_in.py` (new). Build directory
name: `agent-js_printer`. Accept with `tools/accept.sh js_printer js_ast`.
