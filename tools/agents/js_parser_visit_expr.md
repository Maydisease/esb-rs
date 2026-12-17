# Task "js_parser_visit_expr": expression visiting, folding, and defines of `js_parser`

The entire parse pass of `internal/js_parser` (`js_parser.go:1–8656`, `ts_parser.go:1–1821`) is
complete with zero parse-pass seams. Now the visit pass is being ported in two parallel pieces:
a sibling agent ports the statement-visiting half (`js_parser.go:8657–12548`); this task ports the
expression-visiting half (`js_parser.go:12549–16597`) at the same time. Don't touch what isn't
yours.

## What to port

`reference/esbuild/internal/js_parser/js_parser.go` lines **12549–16597**, in order, into new
file(s) in `internal/js_parser/src/` (e.g. `js_parser_visit_expr.rs` and `js_parser_visit_binary.rs`):
- `isSimpleParameterList`, `fnBodyContainsUseStrict`, `visitArgs`, `isDotOrIndexDefineMatch`,
  `instantiateDefineExpr`, `instantiateInjectDotName`, `checkForUnrepresentableIdentifier` (already
  in `seam.rs` — reuse it), `warnAboutTypeofAndString`, `warnAboutEqualityCheck`,
  `maybeRewritePropertyAccess`, `visitExpr`, `valueForThis`, `valueForImportMeta`, `locAfterOp`,
  `isEvalOrArguments`, `reportPrivateNameUsage` (already in `seam.rs` — reuse it),
  `isValidAssignmentTarget`, `containsClosingScriptTag`, `isUnsupportedRegularExpression`,
  `visitExprInOut` (all expression variants: identifiers, literals, arrays, objects, calls, new,
  dot, index, unary, binary, ternary, arrows, functions, classes, templates, await, yield, spread,
  JSX, private identifiers, optional chains, defines, constant folding, syntax minification,
  warnings), `binaryExprVisitor.checkAndPrepare`, and `binaryExprVisitor.visitRightAndFinish`.

Anything in lines 12549–16597 that calls outside this range (e.g., `findSymbol`, `visitStmts`,
`visitStmtsAndPrependTempRefs`, `visitBinding`, `visitClass`, `visitDecorators`, `visitFn`,
`handleIdentifier`, `handleGlobPattern`, `convertSymbolUseToCall`, `warnAboutImportNamespaceCall`,
`maybeMarkKnownGlobalConstructorAsPure`, `lower*`, `captureThis`, `captureArguments`,
`captureValueWithPossibleSideEffects`, `maybeInlineIIFE`, `wrapInlinedEnum`) goes into a **new**
file `internal/js_parser/src/seam_visit_expr.rs` with the exact signature it will have and a `TODO:`
naming the Go function. (Do NOT edit `src/seam.rs` because the sibling agent also uses it.)
Note: `ExprIn` and `BinaryExprVisitor` are currently stubbed in `src/seam.rs` (private); define the
full `ExprIn`, `ExprOut`, `BinaryExprVisitor` (with `pub(super)` visibility) in your new module(s)
so `seam.rs` doesn't need to be edited during this parallel task.

Remember all `AGENTS.md` rules:
- AST memory model: single owner per node, `arena::Alloc<'a>`, `CloneIn` only where Go genuinely
  shares a node (marked with `Note:`), `expr.take()` to move out of `&mut Expr`.
- Names are `&'a [u8]` bytes. Never convert lossily to `&str` except for diagnostics/regex.
- Deep binary/unary/call expression trees must not overflow the stack (keep Go's `binaryExprVisitor`
  iterative pattern and iterate where Go relies on its growing stack).

## Testing against Go

Add an independent Go oracle `tools/oracle/js_parser/visit_expr_test.go` (using `init()` with an
`UPDATE_VISIT_EXPR=1` guard and skipping any child overlay env var, just like `ts_types_test.go`,
so it doesn't collide with `expr_test.go`'s `TestMain` or `parse_pass_test.go`).
- Run Go's real `visitExprInOut` (and `isUnsupportedRegularExpression`, `warnAboutTypeofAndString`,
  `warnAboutEqualityCheck`, `instantiateDefineExpr`, `maybeRewritePropertyAccess`,
  `binaryExprVisitor`, `isValidAssignmentTarget`, `visitArgs`) across thousands of expressions from
  `js_parser_test.go` + generated expressions covering every operator, constant folding, syntax
  minification, boolean/numeric/string simplifications, `typeof`/`delete`/`void`, optional chains
  (non-lowered), defines, property mangling, regex validation & unsupported regex warnings,
  `==`/`!=`/`typeof` warnings, `import.meta`, `this`, templates, JSX, and deep binary chains
  (10,000+ levels). Mark any case that hits an unported seam function cleanly via Go overlay or
  direct scope checks so every unmarked case is verified byte-for-byte against Go (`js_ast_text`,
  `exprOut`, parser flags, and log messages)!
- Golden file(s) must be under 3 MB, reproducible, and verified by `tools/accept.sh js_parser`.

Files you may touch: NEW files `internal/js_parser/src/js_parser_visit_expr.rs` (and optional
submodules like `js_parser_visit_binary.rs`), `internal/js_parser/src/seam_visit_expr.rs`,
`internal/js_parser/src/visit_expr_tests.rs`, `internal/js_parser/tests/visit_expr.rs`,
`internal/js_parser/tests/golden/visit_expr.tsv`, `tools/oracle/js_parser/visit_expr_test.go`
(and helper `visit_expr_*_test.go`), plus ONLY `mod` lines / minimal `pub(super)` field tweaks
in `internal/js_parser/src/js_parser.rs`. Do NOT touch `seam.rs`, `js_parser_expr.rs`,
`ts_parser.rs`, `expr_test.go`, `parse_pass_test.go`, `ts_types_test.go`, `Cargo.toml`, `AGENTS.md`,
or `tools/progress.py`.
Build directory name: `agent-js_parser_visit_expr`. Accept with `tools/accept.sh js_parser`.
