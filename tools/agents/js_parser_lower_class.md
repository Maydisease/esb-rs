# Task "js_parser_lower_class": class, private member, decorator, and super lowering (`js_parser_lower_class.go`)

The entire parse pass (`js_parser.go:1–8656`, `ts_parser.go:1–1821`) and the statement/class/expression
visit passes (`js_parser.go:8657–16597`) are complete and wired together on `main`. Now the remaining
three pieces of `internal/js_parser` are running in parallel in separate worktrees:
- this task: `js_parser_lower_class.go:1–2600`
- sibling 1 (`js_parser_lower`): `js_parser_lower.go:254–2152`
- sibling 2 (`js_parser_finish`): `js_parser.go:16598–18846` + `ts_parser.go:1822–2086`

## What to port

`reference/esbuild/internal/js_parser/js_parser_lower_class.go` lines **1–2600**, completely, into
new file(s) in `internal/js_parser/src/` (e.g. `js_parser_lower_class.rs`, plus submodules if helpful):
- `privateSymbolNeedsToBeLowered`
- `lowerPrivateGet`, `lowerPrivateSet`, `lowerPrivateBrandCheck`, `lowerPrivateSetUnOp`,
  `lowerPrivateSetBinOp`
- `extractPrivateIndex`, `extractSuperProperty`, `lowerSuperPropertyOrPrivateInAssign`
- `shouldLowerSuperPropertyAccess`, `callSuperPropertyWrapper`, `lowerSuperPropertyGet`,
  `lowerSuperPropertySet`, `lowerSuperPropertySetBinOp`, `maybeLowerSuperPropertyGetInsideCall`
- `classLoweringInfo`, `computeClassLoweringInfo`
- `lowerClass` and the entire `lowerClassContext` implementation:
  - `enableNameCapture`, `lowerField`, `lowerPrivateMethod`, `lowerMethod`, `analyzeProperty`,
    `propertyNameHint`, `hoistComputedProperties`, `fieldOrAccessorOrder`, `processProperties`,
    `lowerStaticBlock`, `rewriteAutoAccessorToGetSet`, `insertInitializersIntoConstructor`,
    `finishAndGenerateCode`
- `cloneKeyForLowerClass`, `insertStmtsAfterSuperCall`, `findFirstTopLevelSuperCall`

Note on existing signatures and seams:
- `VisitClassResult`, `CaptureValueMode`, `CapturedValue`, and `visit_class` are already ported in
  `src/js_parser_visit_class.rs`!
- Replace the class-lowering stubs in `src/seam_visit_stmts.rs` (`ClassLoweringInfo`,
  `compute_class_lowering_info`, `lower_class`) and `src/seam_visit_expr.rs`
  (`private_symbol_needs_to_be_lowered`, `extract_private_index`, `should_lower_super_property_access`,
  `extract_super_property`, `lower_private_get`, `lower_private_set`, `lower_private_brand_check`,
  `lower_private_set_un_op`, `lower_super_property_get`, `lower_super_property_set`,
  `call_super_property_wrapper`, `maybe_lower_super_property_get_inside_call`).
- Also wire `maybe_lower_set_bin_op` / `lower_assign` in your tests (or call
  `lower_super_property_or_private_in_assign` / `lower_private_set_bin_op` /
  `lower_super_property_set_bin_op` directly in the oracle) without duplicating `js_parser_lower.go`.
  Keep all existing tests (`visit_stmts_golden`, `visit_expr_golden`, `parse_pass_golden`, etc.)
  passing!
- Remember all `AGENTS.md` rules:
  - Single owner per AST node (`arena::Alloc<'a>`, `expr.take()`, `CloneIn` where Go clones or
    shares keys/nodes, marked with `Note:`).
  - Names are `&'a [u8]` bytes. Never convert lossily to `&str` except for diagnostics/regex.
  - Check `insertStmtsAfterSuperCall` and `findFirstTopLevelSuperCall` carefully on complex control
    flow (`try`/`catch`, `if`/`else`, `switch`, nested `super(...)` in expressions/comma/ternary,
    derived classes without constructors, TS parameter properties, `useDefineForClassFields: true/false`,
    static blocks, auto-accessors `accessor x`, TC39 decorators & legacy experimental decorators).

## Testing against Go

Add an independent Go oracle `tools/oracle/js_parser/lower_class_test.go` (using `init()` guarded by
`UPDATE_LOWER_CLASS=1` and skipping when other overlay env vars are set, just like
`visit_expr_test.go` and `visit_stmts_test.go`).
- Run Go's real class lowering across thousands of generated and real cases from `js_parser_test.go`,
  `js_parser_lower_test.go`, and `ts_parser_test.go` covering:
  - public & static class fields (`useDefineForClassFields` true vs false, `es2020`/`es2022`/`esnext`)
  - private fields, private methods, private getters/setters, private static fields/methods/accessors,
    private brand checks (`#x in obj`), private unary/compound assignments (`++this.#x`, `this.#x += 1`)
  - `super.prop`, `super[key]`, `super.method()`, `super.prop = v`, `super.prop += v`,
    `super()` placement in derived constructors with `if`/`try`/`for`/parameter properties/fields
  - computed property keys with side effects & hoisting order (fields, methods, accessors, static vs
    instance, lone-surrogate names)
  - class static blocks (`static { ... }`)
  - `accessor` auto-accessor properties (public, private, static, computed, decorated)
  - TC39 standard decorators (class, field, method, getter, setter, auto-accessor, static/private,
    metadata, class expressions, `export default class`)
  - TypeScript `experimentalDecorators` (class, method, parameter, field, accessor)
  - `--keep-names` class expressions and statements, `export default class`
- Compare full lowered ASTs (`js_ast_text`), runtime imports, temp refs, symbol flags, and log
  messages byte-for-byte against Go.
- Keep golden file(s) under 3 MB, reproducible, and verified by `tools/accept.sh js_parser`.
- Run boundary mutation checks and verify tests fail on mutated code.

Files you may touch: NEW files `internal/js_parser/src/js_parser_lower_class*.rs`,
`internal/js_parser/src/lower_class_tests.rs`, `internal/js_parser/tests/golden/lower_class*.tsv`,
`tools/oracle/js_parser/lower_class*_test.go`, plus removing ONLY the `js_parser_lower_class.go` stubs
you replace in `internal/js_parser/src/seam_visit_expr.rs` / `seam_visit_stmts.rs` and minimal `mod`
lines in `internal/js_parser/src/js_parser.rs`. Do NOT touch `Cargo.toml`, `AGENTS.md`,
`tools/progress.py`, `seam.rs`, `ts_parser.rs`, or other oracle files.
Build directory name: `agent-js_parser_lower_class`. Accept with `tools/accept.sh js_parser`.
