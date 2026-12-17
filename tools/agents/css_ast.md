# Task "css_ast": finish `internal/css_ast`

`reference/esbuild/internal/css_ast/css_decl_table.go` is ported (generated into
`internal/css_ast/src/css_decl_table.rs` by `tools/gen_tables.py`; don't edit that file by hand, and
keep its public names, because the `compat` crate uses them). Port the other file,
`reference/esbuild/internal/css_ast/css_ast.go` (1,580 lines), completely, into the same crate.

The CSS AST follows the same memory model as the JavaScript one. Read "AST memory model" and
"Conventions" in `AGENTS.md` and then `internal/js_ast/src/js_ast.rs` and
`internal/js_ast/src/js_ast_helpers.rs`, and do it the same way: nodes and lists that are part of the
tree are `arena::Box<'a, T>` / `arena::Vec<'a, T>` made through an `arena::Alloc<'a>`, one owner per
node, interface types become enums with variants named after the Go types, text is `&'a str` (or
`&'a [u8]` where it is copied from the source as-is), every node type has a `Default`, no `Clone` on
nodes (the Go functions that clone tokens take the `Alloc`). Where the Go code shares a node or a
slice between two places, decide between moving and copying and mark it with a `Note:`.

The oracle has to cover every function: equality and hashing of rules and tokens (compare the exact
hash values with Go, for many random trees, including pairs that differ in exactly one field), the
token cloning functions, `IsNumeric`/`TurnPercentageIntoNumberIfShorter`-style token helpers,
`ComplexSelector`/`CompoundSelector` helpers and everything else that is exported. Write trees as
text for both sides, like `tools/oracle/js_ast/helpers.go` and `internal/js_ast/tests/helpers_golden.rs`
do for expressions. Run the tests with nodes on the heap and in the arena.

Files you may touch: `internal/css_ast/**` (except the generated file), `tools/oracle/css_ast/**`.
Build directory name: `agent-css_ast`. Accept with `tools/accept.sh css_ast`.
