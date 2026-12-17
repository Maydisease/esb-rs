# Task "js_parser_lower": statement and expression lowering (`js_parser_lower.go`)

The entire parse pass (`js_parser.go:1–8656`, `ts_parser.go:1–1821`) and the statement/class/expression
visit passes (`js_parser.go:8657–16597`) are complete and wired together on `main`. Now the remaining
three pieces of `internal/js_parser` are running in parallel in separate worktrees:
- this task: `js_parser_lower.go:254–2152` (lines 1–253 are already in `src/seam.rs`)
- sibling 1 (`js_parser_lower_class`): `js_parser_lower_class.go:1–2600`
- sibling 2 (`js_parser_finish`): `js_parser.go:16598–18846` + `ts_parser.go:1822–2086`

## What to port

`reference/esbuild/internal/js_parser/js_parser_lower.go` lines **254–2152**, completely, into new
file(s) in `internal/js_parser/src/` (e.g. `js_parser_lower.rs`, plus submodules if helpful for size):
- `captureThis`, `captureArguments`
- `lowerFunction`
- `lowerOptionalChain`, `lowerParenthesizedOptionalChain`
- `lowerAssignmentOperator`, `lowerExponentiationAssignmentOperator`,
  `lowerNullishCoalescingAssignmentOperator`, `lowerLogicalAssignmentOperator`,
  `lowerNullishCoalescing`
- `lowerObjectSpread`
- `maybeLowerAwait`, `lowerForAwaitLoop`
- `bindingHasObjectRest`, `exprHasObjectRest`, `lowerObjectRestInDecls`,
  `lowerObjectRestInForLoopInit`, `lowerObjectRestInCatchBinding`, `lowerAssign`,
  `lowerObjectRestToDecls`, `lowerObjectRestHelper`, `captureKeyForObjectRest`
- `lowerTemplateLiteral`
- `couldPotentiallyThrow`, `maybeLowerSetBinOp`
- `shouldLowerUsingDeclarations`, `lowerUsingDeclarationContext` (`LowerUsingDeclarationContext`
  with `scan_stmts`, `finalize`, and all helpers), `lowerUsingDeclarationInForOf`

Note on existing signatures and seams:
- Lines 1–253 of `js_parser_lower.go` (`markSyntaxFeature`, `isStrictMode`,
  `isStrictModeOutputFormat`, `markStrictModeFeature`, `whyStrictMode`, `markAsyncFn`) are already
  ported in `src/seam.rs` — reuse them directly; do NOT edit `src/seam.rs`.
- `capture_value_with_possible_side_effects` is already ported in `src/js_parser_visit_class.rs`
  (returning `CapturedValue<'a>` with `.value(p)` and `.wrap(p.alloc, Some(...))`).
- `ExprIn<'a>`, `ExprOut<'a>`, `ThisArgFunc<'a>`, `ThisArgWrapFunc<'a>` are in
  `src/js_parser_visit_expr.rs`. Keep `lower_optional_chain`, `lower_parenthesized_optional_chain`,
  `lower_template_literal`, `lower_function`, `lower_assign`, `lower_object_rest_*`, `lower_using_*`,
  `lower_for_await_loop`, `lower_nullish_*`, `lower_logical_*`, `lower_exponentiation_*`,
  `lower_object_spread`, `maybe_lower_await`, `maybe_lower_set_bin_op` wired into the existing visit
  pass by replacing their stub methods in `src/seam_visit_stmts.rs` and `src/seam_visit_expr.rs`
  (and updating any call sites if a signature needs adjustment to own/move AST nodes cleanly).
- For the few methods from `js_parser_lower_class.go` that `js_parser_lower.go` calls
  (`lowerSuperPropertyOrPrivateInAssign`, `lowerPrivateSetBinOp`, `lowerSuperPropertySetBinOp`, plus
  the ones already stubbed in `src/seam_visit_expr.rs`), put any missing class-lowering stubs into a
  NEW file `src/seam_lower_class.rs` with `TODO:` comments naming the Go function in
  `js_parser_lower_class.go`, so merging with `js_parser_lower_class` is trivial.
- Remember all `AGENTS.md` rules:
  - Single owner per AST node (`arena::Alloc<'a>`, `expr.take()`, `CloneIn` only where Go genuinely
    shares a node, marked with `Note:`).
  - Names are `&'a [u8]` bytes. Never convert lossily to `&str` except for diagnostics/regex.
  - Guard against stack overflow on deep optional chains, nullish coalescing chains, object rest
    destructuring, and nested `using` blocks.
  - Keep all existing tests (`visit_stmts_golden`, `visit_expr_golden`, `parse_pass_golden`, etc.)
    passing!

## Testing against Go

Add an independent Go oracle `tools/oracle/js_parser/lower_test.go` (using `init()` guarded by
`UPDATE_LOWER=1` and skipping when other overlay env vars are set, just like `visit_expr_test.go`
and `visit_stmts_test.go`).
- Test Go's real lowering across thousands of generated and real cases from `js_parser_lower_test.go`
  and `js_parser_test.go` covering:
  - async / async-generator function lowering (`--target=es2016`, `es2017`, `es2018`), `this` and
    `arguments` capture, arrow async lowering, default/rest parameters in lowered async functions
  - optional chaining (`?.`, `?.[]`, `?.()`, `delete a?.b`, parenthesized `(a?.b)()`, nested chains,
    private-field-free chains, short-circuiting with side effects)
  - `??`, `**=`, `??=`, `&&=`, `||=` (member, index, identifier, computed keys with side effects)
  - object spread (`{...a, b, ...c}` with computed keys, getters/setters, `__proto__`, TS targets)
  - object rest destructuring in `var`/`let`/`const`, assignments, `for`/`for-in`/`for-of`, `catch`,
    function parameters, nested arrays/objects, computed keys, lone-surrogate keys
  - `for await (... of ...)` lowering (`es2017`, inside async generators, with destructuring/rest)
  - tagged & untagged template literal lowering (`es5` / `TEMPLATE_LITERAL`, raw vs cooked strings,
    lone surrogates, tagged `obj.fn` preserving `this`)
  - `using` and `await using` lowering (block, `for`, `for-of`, `switch`, `try`/`catch`/`finally`,
    top-level, `return`/`throw`/`break`/`continue`, destructuring, sync vs async disposal)
- Compare full lowered ASTs (`js_ast_text`), runtime imports, temp refs, symbol flags, and log
  messages byte-for-byte against Go.
- Keep golden file(s) under 3 MB, reproducible, and verified by `tools/accept.sh js_parser`.
- Run boundary mutation checks and verify tests fail on mutated code.

Files you may touch: NEW files `internal/js_parser/src/js_parser_lower*.rs`,
`internal/js_parser/src/seam_lower_class.rs`, `internal/js_parser/src/lower_tests.rs`,
`internal/js_parser/tests/golden/lower*.tsv`, `tools/oracle/js_parser/lower*_test.go`, plus removing
ONLY the `js_parser_lower.go` stubs you replace in `internal/js_parser/src/seam_visit_expr.rs` /
`seam_visit_stmts.rs`, minimal `mod` lines in `internal/js_parser/src/js_parser.rs`, and any tiny
signature fixes at existing call sites in `js_parser_visit_*.rs`. Do NOT touch `Cargo.toml`,
`AGENTS.md`, `tools/progress.py`, `seam.rs`, `ts_parser.rs`, or other oracle files.
Build directory name: `agent-js_parser_lower`. Accept with `tools/accept.sh js_parser`.
