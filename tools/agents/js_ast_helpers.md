# Task "js_ast_helpers": finish `internal/js_ast/js_ast_helpers.go`

Lines 1–533 of `reference/esbuild/internal/js_ast/js_ast_helpers.go` are ported in
`internal/js_ast/src/js_ast_helpers.rs`. Port the rest: line 534 (`SimplifyUnusedExpr`) to the end
(line 3016), in order.

Read the ported part first. It shows how these functions work with a tree where every node has one
owner (see the note at the top of the file, and "AST memory model" and "Conventions" in `AGENTS.md`):
they take an expression apart instead of sharing its parts, `(Expr, bool)` becomes `Result<Expr, Expr>`
or `Option<Expr>`, and an input that isn't simplified must come back unchanged.

Testing: `tools/oracle/js_ast/helpers.go` generates random expressions and writes them as text, and
`internal/js_ast/tests/helpers_golden.rs` parses that text, runs the function and compares. Extend
both (new node kinds, new kinds of cases) as you go. Every exported function of the Go file needs
cases, and both outcomes of every function that can decline. `HelperContext.isUnbound` needs cases
where it's true and false. Number formatting must go through `go_std::strconv` (see "Known behavior
differences" in `AGENTS.md` about Rust's float formatting); add what you need to `go_std` with tests
against Go in `tools/oracle/go_std`.

Files you may touch: `internal/js_ast/**`, `tools/oracle/js_ast/**`, `internal/go_std/**`,
`tools/oracle/go_std/**`. Build directory name: `agent-js_ast_helpers`. Accept with
`tools/accept.sh js_ast go_std`.
