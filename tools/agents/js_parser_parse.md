# Task "js_parser_parse": the parse pass of the JavaScript parser

`internal/js_parser` is the biggest package (26,000 lines). Go's parser makes two passes over a
file: the parse pass builds the tree and the scopes, and the visit pass binds and transforms it.
This task is the parse pass only. The crate exists and has the three small parsers
(`json_parser.rs` and so on); don't change those.

## What to port

- `reference/esbuild/internal/js_parser/js_parser.go` lines 1–8656 (everything before
  `pushScopeForVisitPass`), in order, into `src/js_parser.rs`: the `parser` struct with all of its
  fields (also the ones that only the visit pass uses), `Options` and `OptionsFromConfig`, scopes and
  symbols, and all the `parse...` functions. Also `newParser` (line 17737) and `ParseDefineExpr`
  (line 18224) with what it needs.
- `reference/esbuild/internal/js_parser/ts_parser.go` into `src/ts_parser.rs`: everything that the
  parse pass calls (skipping types, enums, namespaces, decorators, backtracking). What only the
  visit pass calls is part of the next task; say which functions you left out.
- Anything in this range that calls into the visit pass or the lowering files goes to `src/seam.rs`
  (see "Large tasks" in the rules).

## Decisions that are already made (don't make different ones)

- Read "AST memory model" and "Porting conventions" in `AGENTS.md` first, then
  `internal/js_ast/src/js_ast.rs` and `internal/js_parser/src/json_parser.rs` (a small parser written
  the way this one has to be).
- The parser is `Parser<'a, ...>` with an `arena::Alloc<'a>`. Every node comes from it.
- Syntax errors: everything that can fail returns `LexResult<T>` and is called with `?`. No panics,
  no unwinding. Where Go uses `defer` and `recover` to catch a `LexerPanic`, return the `Result`.
- Scopes are a `js_ast::ScopeTree` owned by the parser and referred to by `ScopeId`:
  `p.currentScope` is a `ScopeId`, `scopesInOrder` holds `ScopeId`s, a parent is `tree[id].parent`.
- Symbols are a `Vec<ast::Symbol<'a>>` and are referred to by `ast::Ref`, as in Go.
- Backtracking: Go saves the lexer by copying the struct (`oldLexer := p.lexer`) and puts it back.
  The Rust `Lexer` owns lists, so cloning it is too slow for this (TypeScript files backtrack all the
  time). Add a cheap way to save and restore the lexer's position to `internal/js_lexer` (a small
  `Copy` snapshot; think about what has to be in it: comments and pragmas collected so far, the
  token, the string value), with tests there. Don't change what the lexer does otherwise: all of its
  existing tests must pass unchanged.
- A name is bytes (`&'a [u8]`): the names of symbols, the keys of `Scope.members`, mangled and
  reserved properties, enum members. Read "Strings that can hold lone surrogates" in `AGENTS.md` and
  how the ported part of `js_parser.rs` does it. Where Go calls `helpers.UTF16ToString`, call
  `helpers::utf16_to_string` and keep the bytes; never go through a lossy conversion to `&str`.
- Don't change `internal/js_ast` or `internal/ast`. If a type there can't represent something, stop
  and say so. (Another agent is adding `CloneIn` for the `js_ast` types; the parse pass doesn't share
  nodes, so you shouldn't need it.)
- Performance matters here more than anywhere else: no allocation per token or per node beyond what
  Go does, no `String` formatting on paths that aren't errors, and names are slices of the source.

## Testing against Go

Go's `Parse` always runs both passes, so the oracle has to be a test inside the Go package
(`tools/oracle/js_parser`, which already has `oracle_test.go` for the small parsers: add files next
to it). It does what the first half of `Parse` does, stops before `prepareForVisitPass`, and writes
the state of the parser: the statements, the symbols, the whole scope tree, the import records,
`scopesInOrder`, the fields of the parser that the parse pass sets (which features and keywords it
saw, and so on), and the log messages. Use `js_ast_text/dump.go` for the tree through `include.txt`
and extend what it can't write yet in your own files. The Rust test parses the same source with
`#[doc(hidden)] pub fn parse_pass_for_test`, writes the same text with the `js_ast_text` crate, and
compares.

Inputs: every input of `js_parser_test.go` and `ts_parser_test.go` (see how
`tools/oracle/js_ast_text/extract_corpus.py` gets them; use it through `include.txt` or call it),
under every combination of options that changes the parse pass (TypeScript on and off, each JSX
mode, the TypeScript settings such as experimental decorators, the unsupported feature sets that
make the parser complain), plus generated inputs for every statement and expression form, every
error message in the range, every place that backtracks, and deep nesting. Golden data: hashes, as
the rules say.

Milestones, each one tested before the next: (1) the struct, scopes, symbols and the lexer
snapshot; (2) expressions; (3) bindings, functions and classes; (4) statements, imports and
exports; (5) TypeScript; (6) JSX. Files you may touch: `internal/js_parser/**` (not the three
existing parsers and their tests, except to add to `tests/golden.rs`), `tools/oracle/js_parser/**`,
`internal/js_lexer/**`, `tools/oracle/js_lexer/**`. Build directory name: `agent-js_parser_parse`.
Accept with `tools/accept.sh js_parser js_lexer`.
