# Task "js_parser_visit_stmts": statement visiting, mangling, and class visiting of `js_parser`

The entire parse pass of `internal/js_parser` (`js_parser.go:1–8656`, `ts_parser.go:1–1821`) is
complete with zero parse-pass seams. Now the visit pass is being ported in two parallel pieces:
this task ports the statement-visiting half (`js_parser.go:8657–12548`); a sibling agent ports the
expression-visiting half (`js_parser.go:12549–16597`) at the same time. Don't touch what isn't
yours.

## What to port

`reference/esbuild/internal/js_parser/js_parser.go` lines **8657–12548**, in order, into new
file(s) in `internal/js_parser/src/` (e.g. `js_parser_visit_stmts.rs`, or split cleanly into
`js_parser_visit_stmts.rs` and `js_parser_visit_class.rs`):
- Scope & symbol lookup in the visit pass: `pushScopeForVisitPass`, `findSymbol`, `findLabelSymbol`,
  `findIdentifiers`, `shouldKeepStmtsInDeadControlFlow`, `shouldKeepStmtInDeadControlFlow`;
- Statement visiting & mangling: `visitStmtsAndPrependTempRefs`, `visitStmts`, `mangleStmts`,
  `substituteSingleUseSymbolInStmt`, `substituteSingleUseSymbolInExpr`, `visitLoopBody`,
  `visitSingleStmt`, `stmtsToSingleStmt`, `visitForLoopInit`, `recordDeclaredSymbol`,
  `visitBinding`, `stmtCaresAboutScope`, `stmtsCareAboutScope`, `dropFirstStatement`, `mangleFor`,
  `appendIfOrLabelBodyPreservingScope`, `mangleIf`, `keepExprSymbolName`, `keepClassOrFnSymbolName`,
  `visitAndAppendStmt`, `minifySwitchStmt`, `tryToInlineCaseBody`, `isUnsightlyPrimitive`,
  `isSafeForConstLocalPrefix`, `maybeRelocateVarsToTopLevel`, `markExprAsParenthesized`,
  `maybeTransposeIfExprChain`, `maybeInlineIIFE`, `iifeCanBeRemovedIfUnused`,
  `captureValueWithPossibleSideEffects`, `visitDecorators`, `visitClass`.
  (Note: `stmtCaresAboutScope`, `stmtsCareAboutScope`, `markExprAsParenthesized` already exist in
  `src/seam.rs`; keep them in `seam.rs` untouched so you don't conflict with the sibling agent, or
  call them from `seam.rs`.)

Anything in lines 8657–12548 that calls outside this range (e.g., `visitExpr`, `visitExprInOut`,
`visitFn`, `visitArgs`, `handleIdentifier`, `recordExport`, `lower*`, `generateClosureForTypeScript*`,
`prepareForVisitPass`) goes into a **new** file `internal/js_parser/src/seam_visit_stmts.rs` with
the exact signature it will have and a `TODO:` naming the Go function. (Do NOT edit `src/seam.rs`
because the sibling agent may also reference it.) For stand-in helpers like `visit_expr`, return
a minimal safe pass-through or `seam` marker/panic-free behavior appropriate for the oracle (and
have the Go oracle mark cases that cross into unported functions so only verified in-scope paths
are asserted, OR provide an overlay-instrumented Go oracle just like `expr_test.go`!).

Remember all `AGENTS.md` rules:
- AST memory model: single owner per node, `arena::Alloc<'a>`, `CloneIn` only where Go genuinely
  shares a node (marked with `Note:`), `expr.take()` to move out of `&mut Expr`.
- Names are `&'a [u8]` bytes. Never convert lossily to `&str` except for diagnostics/regex.
- Deep nesting must not overflow the stack.

## Testing against Go

Add an independent Go oracle `tools/oracle/js_parser/visit_stmts_test.go` (using `init()` with an
`UPDATE_VISIT_STMTS=1` guard and skipping any child overlay env var, just like `ts_types_test.go`,
so it doesn't collide with `expr_test.go`'s `TestMain` or `parse_pass_test.go`).
- Run Go's real functions in lines 8657–12548 (with an overlay or targeted harness that runs the
  parse pass + `prepareForVisitPass` + the visit-stmts functions on inputs that stay inside lines
  8657–12548, e.g. with trivial/identity expressions or marking cases that hit unported lowering/
  complex-expr functions) and compare the resulting AST (`js_ast_text/dump.go`), symbols, scopes,
  `is_live` / `use_count_estimate` / parser flags, and log messages byte for byte!
- Cover dead control flow, `mangleStmts` (var/const merging, return/throw merging, single-use
  temp substitution, if/else/ternary mangling, `mangleFor`, `minifySwitchStmt`, `tryToInlineCaseBody`,
  `maybeRelocateVarsToTopLevel`, `maybeInlineIIFE`), `visitBinding`, `visitDecorators`, `visitClass`
  (fields, static blocks, private names, TS parameter properties, non-lowered class paths), labels,
  strict-mode diagnostics, and boundary mutations on every threshold/comparison!
- Golden file(s) must be under 3 MB, reproducible, and verified by `tools/accept.sh js_parser`.

Files you may touch: NEW files `internal/js_parser/src/js_parser_visit_stmts.rs` (and optional
submodules like `js_parser_visit_class.rs`), `internal/js_parser/src/seam_visit_stmts.rs`,
`internal/js_parser/src/visit_stmts_tests.rs`, `internal/js_parser/tests/visit_stmts.rs`,
`internal/js_parser/tests/golden/visit_stmts.tsv`, `tools/oracle/js_parser/visit_stmts_test.go`
(and helper `visit_stmts_*_test.go`), plus ONLY `mod` lines / minimal `pub(super)` field tweaks
in `internal/js_parser/src/js_parser.rs`. Do NOT touch `seam.rs`, `js_parser_expr.rs`,
`ts_parser.rs`, `expr_test.go`, `parse_pass_test.go`, `ts_types_test.go`, `Cargo.toml`, `AGENTS.md`,
or `tools/progress.py`.
Build directory name: `agent-js_parser_visit_stmts`. Accept with `tools/accept.sh js_parser`.
