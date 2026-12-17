# Task "ts_parser_types": skipping TypeScript types

The parse pass of `internal/js_parser` is being ported in pieces. `src/js_parser.rs` has the parser
struct, options, scopes, symbols and literals. Read `tools/agents/js_parser_parse.md` first: the
decisions in it apply to this task too. Then read the ported code, and
`internal/js_lexer/src/snapshot.rs`, which is how this code backtracks.

## What to port

`reference/esbuild/internal/js_parser/ts_parser.go` lines 1–1359, in order, into a new file
`src/ts_parser.rs` (more `impl Parser` blocks): skipping bindings, function arguments, types with
every flag, object types, type parameters and type arguments, the functions that try something and
backtrack, the `ts...` predicates, and skipping `interface` and `type` statements.

The rest of the file (enums, `import =`, namespaces, closures) comes with the statements in a later
task. This range calls a few functions that another agent is porting right now into
`src/js_parser_expr.rs` (`parseExpr` for computed property names in object types, and others):
put each in `src/seam_types.rs` with the signature it will have and a `TODO:` that names the Go
function (see "Large tasks" in the rules). A stand-in for a function that parses returns a syntax
error; it must not panic and must not pretend to succeed.

## Testing against Go

The oracle is a test inside the Go package (`tools/oracle/js_parser`: add `ts_types_test.go` next to
the files there). It makes a parser in TypeScript mode the way the first lines of `Parse` do, calls
one of the functions of this range, and writes what happened: whether it succeeded, the token and
position where the lexer stopped, the result where there is one (the type parameter flags, the
booleans), the log, and the lexer's state after a backtrack (so that a restore that leaves
something behind is caught). The Rust test does the same through a `#[doc(hidden)] pub` entry point.

Inputs: every type in `ts_parser_test.go` (extract the text after `:`, `as`, `satisfies`, `<` and
in `type X =` with a script, or take whole inputs where the function under test is reached without
a stand-in, and have the Go side mark what is out of scope), and generated ones for every type form
in the range: unions and intersections, conditional types with `infer` and its constraint, mapped
types, template literal types, tuples with names, optional and rest elements, function and
constructor types, `abstract new`, type predicates and `asserts`, `typeof` with type arguments,
`unique symbol`, `readonly`, `keyof`, indexed access, object types with every member form, type
parameters with `in`, `out`, `const`, defaults and constraints, type arguments followed by every
token that `tsCanFollowTypeArgumentsInExpression` looks at, `>>` and `>>>` and `>=` splitting, the
arrow function forms that need backtracking, every error message, and deep nesting (10,000 levels
must not overflow the stack: where Go relies on its growing stack, say so and make the Rust code
iterate or check the depth).

Files you may touch: `internal/js_parser/src/ts_parser.rs` (new), `src/seam_types.rs` (new), the
`mod` lines in `src/lib.rs`, small changes in `src/js_parser.rs` where the ported part needs them
(say which), new test files in `internal/js_parser/src` and `tests`,
`tools/oracle/js_parser/ts_types_test.go` and other new files there. Don't touch
`src/js_parser_expr.rs` or `src/seam.rs`. Build directory name: `agent-ts_parser_types`. Accept with
`tools/accept.sh js_parser`.
