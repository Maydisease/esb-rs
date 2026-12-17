# Task "js_ast_text": a text form of the whole JavaScript AST

The JavaScript parser and printer can't be tested against Go separately yet: Go's tests parse and
then print. This task builds what separates them: a text form of a complete `js_ast.AST` that Go
writes and Rust both reads and writes. With it, the parser can be checked by comparing dumps, and
the printer can be checked by loading a tree that Go parsed.

1. In `tools/oracle/js_ast_text/` write the Go side: `dump.go` with a function that writes a whole
   AST as text, covering every `E*`, `S*` and `B*` type and every field of every node and helper
   struct in `reference/esbuild/internal/js_ast/js_ast.go` (flags, locations, optional fields,
   strings as UTF-16, raw text as bytes), plus the parts, the symbol table (`ast.Symbol`, all
   fields), the scope tree, import records, named imports and exports, and the other fields of
   `js_ast.AST`. Sort every Go map. The format must be line-oriented and easy to diff, and must not
   lose anything: two different trees never have the same text. `main.go` runs Go's real parser
   (`js_parser.Parse` with the options from a small header) over many inputs and writes the source,
   the options and the dump: every syntax feature of JavaScript, TypeScript and JSX (use the inputs
   of `reference/esbuild/internal/js_parser/js_parser_test.go` and `ts_parser_test.go` as the corpus,
   extracted by a script, and add your own), with and without minification and lowering.
2. In the crate `internal/js_ast_text` (it exists and is empty) write the Rust side on the types in
   `internal/js_ast/src/js_ast.rs`: `dump(&AST) -> String` that produces exactly the same text, and
   `load(&str, Alloc) -> AST` that builds the tree from the text. Read "AST memory model" in
   `AGENTS.md` first: scopes are a `ScopeTree`, nodes live in an arena.
3. The test: for every golden case, `dump(load(text)) == text`. Also prove that nothing is lost:
   for every field of every node type, a test that changes just that field in a loaded tree and
   checks that the dump changes (generate these tests, don't hand-pick fields).

If the Rust `js_ast` types can't represent something that Go's AST has, don't change them: describe
it in the report. Files you may touch: `internal/js_ast_text/**`, `tools/oracle/js_ast_text/**`.
Build directory name: `agent-js_ast_text`. Accept with `tools/accept.sh js_ast_text`.
