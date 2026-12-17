# Task "linker_graph_pass": first half of `internal/linker` (`linker.go:201–3874`)

`internal/graph` and the shared types of `internal/linker` (`src/types.rs`) and `internal/bundler`
(`src/shared.rs`) are already on `main`. Now `internal/linker` (7,446 lines of Go) is being ported
in two parallel worktrees:
- this task: `reference/esbuild/internal/linker/linker.go` lines **201–3874** (graph analysis,
  import/export matching, property/CSS mangling, cross-chunk dependencies, tree shaking, code
  splitting, CSS import ordering)
- sibling task (`linker_codegen_pass`): `linker.go:3875–7298` + `debug.go:1–148` (chunk computation,
  statement conversion, JS/CSS codegen, symbol renaming, hashing, source maps, parallel output)

## What to port

Port `reference/esbuild/internal/linker/linker.go` lines **201–3874** into new file(s) in
`internal/linker/src/` (e.g. `linker_graph.rs`, plus submodules like `mangle.rs`, `imports.rs`,
`tree_shake.rs`, `css_order.rs` if helpful):
- `wrappedLog`
- `Link` (lines 227–351 — wire the full pipeline; for the 2nd-half functions `computeChunks`,
  `generateChunksInParallel`, put tiny `TODO:` stubs in a NEW file `src/seam_codegen.rs` so the
  sibling task replaces them cleanly on merge!)
- `mangleProps`, `mangleLocalCSS`
- `enforceNoCyclicChunkImports`
- `computeCrossChunkDependencies`, `sortedCrossChunkImports`, `sortedCrossChunkExportItems`
  (with stable deterministic sorting matching Go!)
- `scanImportsAndExports` (including JS + CSS import/export scanning, `validateComposesFromProperties`,
  `generateCodeForLazyExport`, `createExportsForFile`, `createWrapperForFile`,
  `matchImportsWithExportsForFile`, `matchImportWithExport`,
  `maybeForbidArbitraryModuleNamespaceIdentifier`, `maybeCorrectObviousTypo`,
  `recursivelyWrapDependencies`, `hasDynamicExportsDueToExportStar`, `addExportsForExportStar`,
  `advanceImportTracker`)
- `treeShakingAndCodeSplitting`, `markFileReachableForCodeSplitting`, `markFileLiveForTreeShaking`,
  `isExternalDynamicImport`, `markPartLiveForTreeShaking`
- `findImportedCSSFilesInJSOrder`, `findImportedFilesInCSSOrder`, `importConditionsAreEqual`,
  `isConditionalImportRedundant`

Note on Rust AST & `graph::LinkerGraph<'g>` ownership:
- `LinkerContext<'g>` holds `alloc: arena::Alloc<'g>` and `graph: graph::LinkerGraph<'g>`.
- Whenever Go synthesizes new statements (e.g. `generateCodeForLazyExport`, `createExportsForFile`,
  `createWrapperForFile`), allocate the new `Stmt<'g>` slice in `self.alloc` (`alloc.slice_from_iter`
  or `alloc.new_vec` -> `into_bump_slice`? Note: `arena::Vec<'g, Stmt<'g>>` can't leak in bump mode,
  or store generated `Stmt<'g>` lists in a `Vec<arena::Vec<'g, js_ast::Stmt<'g>>>` or borrow from
  arena — check `internal/arena/src/lib.rs` and `internal/graph/tests/golden.rs::linker_statements_and_names`
  to see the exact zero-`unsafe` pattern already tested for `LinkerPart.stmts`!).
- Remember `AGENTS.md` rules:
  - Byte names `&'g [u8]` for symbols, mangled props, CSS local names (`mangled_props: HashMap<ast::Ref, &'g [u8]>`).
  - Byte paths `Vec<u8>` for output/relative paths.
  - Zero `unsafe`!
  - Deterministic map iteration (sort keys wherever Go sorts or where order can affect diagnostics,
    symbol indices, dependencies, or output).
  - Do NOT edit `src/types.rs` unless adding strictly private helper types in your own modules (keep
    `types.rs` untouched so merging with `linker_codegen_pass` is conflict-free!).

## Testing against Go

Add an independent Go oracle `tools/oracle/linker/graph_pass_test.go` (using `TestZZOracle` +
`ORACLE_OUT` or `init()` guard so `tools/run_oracle.sh linker` works cleanly) and Rust golden
test(s) in `internal/linker/tests/graph_pass_golden.rs` reading `internal/linker/tests/golden/linker.tsv`
(or `graph_pass.tsv` + `linker.tsv` — make sure `tools/accept.sh linker` passes with >= 1,000 cases
and < 3 MB golden!):
- Build real multi-file `graph::InputFile` graphs (parsed with `js_parser::parse` / `css_parser::parse`
  matching Go!) and compare the state produced by `scanImportsAndExports`, `treeShakingAndCodeSplitting`,
  `mangleProps`, `mangleLocalCSS`, `computeCrossChunkDependencies`, `enforceNoCyclicChunkImports`,
  `findImportedCSSFilesInJSOrder`, `findImportedFilesInCSSOrder` byte-for-byte against Go:
  - ESM imports, named/default/namespace/star re-exports, ambiguous `export *`, diamond re-exports,
    circular ESM/CJS dependencies, CJS wrapping (`WrapCJS` / `WrapESM`), lazy exports (JSON/data),
    TS type-only re-export elision (`IsProbablyTypeScriptType`), typo suggestions
  - Tree shaking (`IsLive`, `sideEffects: false`, `/* @__PURE__ */`, live parts, dynamic imports,
    external dynamic imports), code splitting (`EntryBits`, `DistanceFromEntryPoint`, cross-chunk
    imports & exports, cyclic chunk import breaking)
  - Property mangling (with mangle cache + reserved props + lone surrogates) and CSS local name
    mangling + CSS `composes` validation + CSS `@import` ordering & redundant condition deduplication
- Run boundary mutation checks and verify tests fail.

Files you may touch: NEW files `internal/linker/src/linker_graph*.rs`,
`internal/linker/src/seam_codegen.rs`, `internal/linker/tests/graph_pass*.rs`,
`internal/linker/tests/golden/linker.tsv`, `tools/oracle/linker/graph_pass*_test.go`, plus minimal
`mod` / `pub use` lines in `internal/linker/src/lib.rs`. Do NOT touch `src/types.rs`, `Cargo.toml`,
`AGENTS.md`, `tools/progress.py`, or any other crate.
Build directory name: `agent-linker_graph_pass`. Accept with `tools/accept.sh linker`.
