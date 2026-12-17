# Task "linker_codegen_pass": second half of `internal/linker` (`linker.go:3875–7298` + `debug.go`)

`internal/graph` and the shared types of `internal/linker` (`src/types.rs`) and `internal/bundler`
(`src/shared.rs`) are already on `main`. Now `internal/linker` (7,446 lines of Go) is being ported
in two parallel worktrees:
- sibling task (`linker_graph_pass`): `linker.go:201–3874`
- this task: `reference/esbuild/internal/linker/linker.go` lines **3875–7298** plus
  `reference/esbuild/internal/linker/debug.go` (lines **1–148**) — chunk computation, statement
  conversion, JS & CSS chunk code generation, symbol renaming, hashing, legal comments, source maps,
  and parallel chunk output assembly!

## What to port

Port completely into new file(s) in `internal/linker/src/` (e.g. `linker_codegen.rs`, plus
submodules like `chunks.rs`, `convert_stmts.rs`, `emit_js.rs`, `emit_css.rs`, `sourcemap.rs`,
`debug.rs` if helpful):
1. `reference/esbuild/internal/linker/linker.go` lines **560–912** (output assembly helpers called
   by `generateChunksInParallel` — note: do NOT duplicate `enforceNoCyclicChunkImports` lines
   560–602 which belongs to `linker_graph_pass`; port lines **603–912**:
   `generateChunksInParallel`, `substituteFinalPaths`, `accurateFinalByteCount`, `pathBetweenChunks`!)
2. `reference/esbuild/internal/linker/linker.go` lines **3875–7298**:
   - `computeChunks`, `chunkOrderArray`, `appendOrExtendPartRange`, `shouldIncludePart`,
     `findImportedPartsInJSOrder`
   - `shouldRemoveImportExportStmt`, `convertStmtsForChunk`, `mergeAdjacentLocalStmts`
   - `requireOrImportMetaForSource`, `generateCodeForFileInChunkJS`, `generateEntryPointTailJS`
   - `renameSymbolsInChunk`, `generateChunkJS`, `generateGlobalNamePrefix`
   - `generateChunkCSS`, `wrapRulesWithConditions`
   - `maybeAppendLegalComments`
   - `appendIsolatedHashesForImportedChunks`, `breakJoinerIntoPieces`, `breakOutputIntoPieces`,
     `generateIsolatedHashInParallel`, `generateIsolatedHash`, `hashWriteUint32`,
     `hashWriteLengthPrefixed`
   - `preventExportsFromBeingRenamed`
   - `generateSourceMapForChunk`, `recoverInternalError` (note: Rust uses Result / no panic recovery
     in wasm), `joinWithPublicPath`
3. `reference/esbuild/internal/linker/debug.go` lines **1–148**:
   - `generateExtraDataForFileJS` (`DEBUG_VERBOSE_METAFILE = false`)

Note on existing crates & seams:
- `js_printer::print` takes `&js_ast::AST`! Notice in `linker.go:4980`, Go builds a temporary
  shallow `tree := repr.AST; tree.Parts = []js_ast.Part{{Stmts: stmts}}` to print converted stmts.
  In Rust, you can construct a temporary `js_ast::AST<'a>` using a per-chunk scratch `arena::Arena`
  (or `CloneIn` the converted statements into a `Part` when printing) without modifying
  `internal/js_printer`! Check `internal/js_printer/src/lib.rs` and `internal/css_printer/src/lib.rs`
  for their exact `print(...)` and `Options` signatures.
- For the few graph-pass methods called by `computeChunks` (`findImportedCSSFilesInJSOrder`,
  `findImportedFilesInCSSOrder`, `computeCrossChunkDependencies`, `enforceNoCyclicChunkImports`),
  put tiny `TODO:` stubs in a NEW file `src/seam_graph_pass.rs` so merging with `linker_graph_pass`
  is trivial.
- Guard any thread spawning (`generateChunksInParallel`, `generateIsolatedHashInParallel`) with
  `#[cfg(not(target_arch = "wasm32"))]` + sequential fallback on wasm32 so `clippy --target wasm32-unknown-unknown`
  passes cleanly!
- Zero `unsafe`! Byte paths `Vec<u8>`, byte symbol names `&[u8]`.
- Do NOT edit `src/types.rs` (add any helper types in your own modules so merging with
  `linker_graph_pass` has zero conflicts!).

## Testing against Go

Add a Go oracle in `tools/oracle/linker/codegen_pass_test.go` (using `TestZZOracle` + `ORACLE_OUT`
guarded cleanly so it won't collide with sibling `graph_pass_test.go` on merge — put the entry point
in `tools/oracle/linker/codegen_oracle_test.go` using `init()` + `UPDATE_LINKER_CODEGEN=1` OR
standard `TestZZOracle` writing `internal/linker/tests/golden/linker_codegen.tsv` and a golden test
in `internal/linker/tests/codegen_golden.rs`!):
- Test `computeChunks`, `convertStmtsForChunk`, `mergeAdjacentLocalStmts`, `renameSymbolsInChunk`,
  `generateCodeForFileInChunkJS`, `generateEntryPointTailJS`, `generateChunkJS`, `generateChunkCSS`,
  `wrapRulesWithConditions`, `maybeAppendLegalComments`, `generateIsolatedHash`, `breakOutputIntoPieces`,
  `substituteFinalPaths`, `pathBetweenChunks`, `generateSourceMapForChunk`, `joinWithPublicPath`, and
  `generateChunksInParallel` across >= 1,000 cases covering:
  - Formats: `iife`, `cjs`, `esm`, `preserve` (`globalName`, banners, footers, shebang/hashbang,
    `isExecutable`)
  - Minify whitespace/identifiers/syntax, keepNames, mangled props, char frequency renaming
  - Wrapped ESM (`__esm` / `__export`), wrapped CJS (`__commonJS`), unwrapped entry points,
    top-level await, dynamic `import()`, external imports, `require()` of ESM/CJS
  - Code splitting chunks, cross-chunk imports/exports, content hashes (`[hash]`, `[dir]`, `[name]`),
    cyclic chunk hash merging, `publicPath`, `entryNames`, `chunkNames`
  - CSS bundling, `@import` condition wrapping (`@media`, `@supports`, `@layer`), CSS source maps
  - Legal comments (`none`, `inline`, `eof`, `linked`, `external`), source maps (`linked`, `inline`,
    `external`, `both`, `sourcesContent: false`, `sourceRoot`, chained input source maps)
  - Metafile JSON chunk generation (`accurateFinalByteCount`)
- Compare generated JS/CSS bytes, source maps, legal comments files, output paths, and hashes
  byte-for-byte against Go!
- Keep golden file under 3 MB, reproducible, and verified by `tools/accept.sh linker`.
- Run boundary mutation checks and verify tests fail.

Files you may touch: NEW files `internal/linker/src/linker_codegen*.rs`,
`internal/linker/src/debug.rs`, `internal/linker/src/seam_graph_pass.rs`,
`internal/linker/tests/codegen_golden.rs`, `internal/linker/tests/golden/linker_codegen.tsv`,
`tools/oracle/linker/codegen*_test.go`, plus minimal `mod` lines in `internal/linker/src/lib.rs`.
Do NOT touch `src/types.rs`, `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, or any other crate.
Build directory name: `agent-linker_codegen_pass`. Accept with `tools/accept.sh linker`.
