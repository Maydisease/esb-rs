# Task "js_parser_finish": visit-pass tail, `Parse`, `LazyExportAST`, `GlobResolveAST`, and TS closures

The entire parse pass (`js_parser.go:1–8656`, `ts_parser.go:1–1821`) and the statement/class/expression
visit passes (`js_parser.go:8657–16597`) are complete and wired together on `main`. Now the remaining
three pieces of `internal/js_parser` are running in parallel in separate worktrees:
- this task: `js_parser.go:16598–18846` (excluding `newParser`, `ParseDefineExpr`, `whyESModule`
  already in `js_parser.rs`) + `ts_parser.go:1822–2086`
- sibling 1 (`js_parser_lower`): `js_parser_lower.go:254–2152`
- sibling 2 (`js_parser_lower_class`): `js_parser_lower_class.go:1–2600`

## What to port

1. `reference/esbuild/internal/js_parser/js_parser.go` lines **16598–18846** (everything not yet
   ported in `src/js_parser.rs`) into new file(s) in `internal/js_parser/src/` (e.g.
   `js_parser_finish.rs`):
   - `remapExprLocsInJSON`
   - `handleGlobPattern`, `globPatternFromExpr` (use `config::Regexp::compile` or `go_regexp` as Go does)
   - `convertSymbolUseToCall`
   - `warnAboutImportNamespaceCall`
   - `maybeMarkKnownGlobalConstructorAsPure`
   - `handleIdentifier` (including import assignments, namespace aliases, `arguments` capture,
     TS namespace member rewrites, `require` substitution, const inlining, enum inlining, defines)
   - `visitFn` (full version using `visit_args` + `lower_function` + strict-mode checks)
   - `recordExport`, `checkForUnusedTSImportEquals`, `scanForUnusedTSImportEquals`,
     `scanForImportsAndExports`
   - `appendPart`
   - `Parse` (`pub fn parse<'a>(alloc: Alloc<'a>, log: Log, source: &'a Source, options: Options<'a>) -> (js_ast::AST<'a>, bool)`)
   - `LazyExportAST` (`pub fn lazy_export_ast`)
   - `GlobResolveAST` (`pub fn glob_resolve_ast`)
   - `prepareForVisitPass`, `declareCommonJSSymbol`
   - `computeCharacterFrequency`
   - `generateImportStmt`, `sortedKeysOfMapStringLocRef`, `toAST`
2. `reference/esbuild/internal/js_parser/ts_parser.go` lines **1822–2086** into a new file
   `internal/js_parser/src/ts_parser_emit.rs` (submodule of `js_parser`):
   - `generateClosureForTypeScriptNamespaceOrEnum`
   - `generateClosureForTypeScriptEnum`
   - `wrapInlinedEnum`

Note on existing seams & integration:
- Replace the stubs for these functions in `src/seam_visit_stmts.rs` (`prepare_for_visit_pass`,
  `visit_common_js_symbol`, `visit_fn`, `generate_closure_for_type_script_enum`,
  `generate_closure_for_type_script_namespace_or_enum`) and `src/seam_visit_expr.rs`
  (`handle_identifier`, `warn_about_import_namespace_call`, `wrap_inlined_enum`,
  `handle_glob_pattern`, `convert_symbol_use_to_call`, `maybe_mark_known_global_constructor_as_pure`,
  `remap_expr_locs_in_json`).
- Leave lowering stubs (`lower_*`, `should_lower_*`, `maybe_lower_*`, `compute_class_lowering_info`,
  `extract_*`, `capture_this`, `capture_arguments`) untouched in `seam_visit_stmts.rs` /
  `seam_visit_expr.rs` — the two sibling agents are replacing those!
- For `NamespaceImportItems.entries` (currently noted in `seam_visit_expr.rs` as needing byte keys
  for non-UTF-8 namespace import aliases): check if Go uses `string` bytes there; if changing
  `NamespaceImportItems` in `js_parser.rs` is clean and self-contained, fix it (or document if
  `js_ast::NamedImport.alias` needs a follow-up — do NOT touch `internal/js_ast`).
- Export `parse`, `lazy_export_ast`, `glob_resolve_ast`, `HelperCall` (and `Options::equal` if not
  already public) from `internal/js_parser`.
- Keep all existing tests (`visit_stmts_golden`, `visit_expr_golden`, `parse_pass_golden`, etc.)
  passing!

## Testing against Go

Add an independent Go oracle `tools/oracle/js_parser/parse_full_test.go` (using `init()` guarded by
`UPDATE_PARSE_FULL=1` and skipping when other overlay env vars are set, just like
`visit_expr_test.go` and `visit_stmts_test.go`).
- Run Go's real top-level `js_parser.Parse` (targeting `esnext` / non-lowered features so it doesn't
  hit sibling lowering stubs!), `LazyExportAST`, and `GlobResolveAST` across thousands of full JS/TS/JSX
  files from `js_parser_test.go` and `ts_parser_test.go` + generated inputs covering:
  - ESM & CJS detection, `import`/`export`/`export *`/re-exports, `import.meta`, top-level `await`,
    `import()` dynamic imports & glob pattern imports (`import('./dir/' + x + '.js')`, template globs,
    `require('./dir/' + x)`)
  - TypeScript enums & merged namespaces (`generateClosureForTypeScriptEnum`,
    `generateClosureForTypeScriptNamespaceOrEnum`, `wrapInlinedEnum`, `import =` elision,
    `verbatimModuleSyntax`, `importsNotUsedAsValues`, `preserveValueImports`)
  - `handleIdentifier` (import assignment errors, namespace member rewrites, `require` -> `__require`,
    const inlining, enum inlining, defines, `with` scope, `eval`/`arguments`)
  - `scanForImportsAndExports`, part splitting, `top_level_symbol_to_parts_from_parser`,
    `named_imports`, `named_exports`, `import_records`, `runtime_imports`, `char_freq`
  - `jsx` automatic & classic runtime imports, `inject` files, `directives`, `hashbang`,
    `decodeHydrateRuntimeStateYarnPnP` (`options_for_yarn_pnp`)
  - `LazyExportAST` and `GlobResolveAST`
- Compare the ENTIRE `js_ast::AST` via `js_ast_text` AND all log messages byte-for-byte against Go!
- Also verify `runtime::SOURCE` parses cleanly with `js_parser::parse` and matches Go's AST!
- Keep golden file(s) under 3 MB, reproducible, and verified by `tools/accept.sh js_parser`.
- Run boundary mutation checks and verify tests fail on mutated code.

Files you may touch: NEW files `internal/js_parser/src/js_parser_finish*.rs`,
`internal/js_parser/src/ts_parser_emit.rs`, `internal/js_parser/src/parse_full_tests.rs`,
`internal/js_parser/tests/golden/parse_full*.tsv`, `tools/oracle/js_parser/parse_full*_test.go`, plus
removing ONLY the `js_parser.go:16598–18846` and `ts_parser.go:1822–2086` stubs you replace in
`internal/js_parser/src/seam_visit_expr.rs` / `seam_visit_stmts.rs`, and minimal `mod`/`pub use`
lines in `internal/js_parser/src/js_parser.rs` and `src/lib.rs`. Do NOT touch `Cargo.toml`,
`AGENTS.md`, `tools/progress.py`, `seam.rs`, `ts_parser.rs`, `internal/js_ast`, or other oracle files.
Build directory name: `agent-js_parser_finish`. Accept with `tools/accept.sh js_parser`.
