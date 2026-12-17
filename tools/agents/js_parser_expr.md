# Task "js_parser_expr": the expression half of the parse pass

The parse pass of `internal/js_parser` is being ported in pieces. `src/js_parser.rs` has
`js_parser.go` lines 1–2165 (the parser struct with all fields, options, scopes, symbols, literals),
`newParser` and `ParseDefineExpr`. Read `tools/agents/js_parser_parse.md` first: the decisions and
the test method in it apply to this task too. Then read the ported code.

## What to port

`reference/esbuild/internal/js_parser/js_parser.go` lines 2166–5600, in order, into a new file
`src/js_parser_expr.rs` (more `impl Parser` blocks; lines 2837–2883 are already in `js_parser.rs`):
properties and property bindings, arrow functions, `async`, parenthesized expressions, converting
expressions to bindings, `parsePrefix`, `yield`, `import()`, `parseExprCommon`, `parseSuffix`, call
arguments, JSX elements, and templates.

This range calls code that other agents are porting right now or that comes later. Don't port
those: put each one in `src/seam.rs` with the signature it will have and a `TODO:` that names the
Go function (see "Large tasks" in the rules). A stand-in for a function that parses returns
`Err(self.lexer.syntax_error())`-style failure (it must not panic and must not pretend to succeed):

- From `ts_parser.go` (another agent is porting lines 1–1359 into `src/ts_parser.rs` at this
  moment): every `skipTypeScript...`, `trySkipTypeScript...` and `ts...` function.
- From lines 5601–8656 (the next task): `parseBinding`, `parseFn`, `parseFnBody`, `parseClass`,
  `parseClassExpr`, `parseDecorators`, `parseStmtsUpTo`, `parsePath` and so on.
- From the visit pass and the lowering files: anything else.

## Testing against Go

The oracle is a test inside the Go package (`tools/oracle/js_parser`: add `expr_test.go` next to the
files there, and write the tree with `js_ast_text/dump.go`, which `include.txt` already brings in).
It makes a parser the way the first lines of `Parse` do, calls `p.parseExpr(js_ast.LLowest)` (and
`parseExprOrBindings`, `parseExprWithFlags` with each flag, each precedence level) and writes: the
expression, the token the lexer stopped at, the symbols, the scopes and `scopesInOrder`, the fields
of the parser that this code sets, and the log. The Rust test does the same through a
`#[doc(hidden)] pub` entry point and compares.

Only use inputs that don't reach a stand-in, and check that in the oracle, not by eye: have the Go
side mark a case as out of scope when the input contains a function, a class, a decorator or (in
TypeScript mode) a type, and assert in the Rust test that every case that isn't marked succeeds or
fails exactly like Go. Inputs: the expressions of `js_parser_test.go` (take the inputs that are a
single expression statement, see `tools/oracle/js_ast_text/extract_corpus.py`), and generated ones
for every operator at every precedence level and both associativities, every prefix and suffix
form, optional chains in every combination, templates with every escape, object and array literals
with every property form, destructuring assignment targets, arrow functions with expression bodies,
JSX in every form (elements, fragments, namespaced names, entities, spread, every error), `await`,
`yield` and `import()` in and out of the contexts that allow them, every error message in the
range, and deep nesting (10,000 levels of parentheses, of unary operators and of binary operators
must not overflow the stack: do what Go does, and where Go relies on its growing stack, say so and
make the Rust code iterate). Golden data: hashes, as the rules say.

Names are bytes (see "Strings that can hold lone surrogates" in `AGENTS.md`). No allocation per
token or per node beyond what Go does.

Files you may touch: `internal/js_parser/src/js_parser_expr.rs` (new), `src/seam.rs`, the `mod`
lines in `src/lib.rs`, small changes in `src/js_parser.rs` where the ported part needs them (say
which), `internal/js_parser/Cargo.toml`, new test files in `internal/js_parser/src` and `tests`,
`tools/oracle/js_parser/expr_test.go` and other new files there. Don't touch `src/ts_parser.rs`.
Build directory name: `agent-js_parser_expr`. Accept with `tools/accept.sh js_parser`.
