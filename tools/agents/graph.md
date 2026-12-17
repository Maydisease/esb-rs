# Task "graph": port `internal/graph` (`graph.go`, `input.go`, `meta.go`)

`internal/graph` is a small (764 lines of Go), clean package that connects `bundler` (scan phase)
to `linker` (link/compile phase). The crate scaffold `internal/graph/Cargo.toml` is already in the
workspace with all needed dependencies (`arena`, `ast`, `cache`, `config`, `css_ast`, `helpers`,
`js_ast`, `logger`, `resolver`, `runtime`, `sourcemap`, plus dev-deps `css_parser`, `js_ast_text`,
`js_parser`, `test_util`).

## What to port

Port all three Go files completely into `internal/graph/src/`:
1. `reference/esbuild/internal/graph/input.go` (128 lines) -> `src/input.rs`
2. `reference/esbuild/internal/graph/meta.go` (205 lines) -> `src/meta.rs`
3. `reference/esbuild/internal/graph/graph.go` (431 lines) -> `src/graph.rs`
Re-export public items from `src/lib.rs`.

## Rust AST memory model design (read carefully!)

In Go, `InputFile.Repr` holds an immutable `js_ast.AST` / `css_ast.AST` (which may live in
`cache::JSCache` / `cache::CSSCache` and be shared concurrently across multiple `CloneLinkerGraph`
invocations), and `CloneLinkerGraph` shallow-copies the AST structs while pre-cloning ONLY the
fields the linker mutates:
- `Symbols` -> copied into `LinkerGraph.Symbols`
- `ImportRecords` -> cloned `Vec<ast::ImportRecord>`
- `Parts` -> cloned slice of parts (each `Part`'s `SymbolUses` map cloned; `Part.Stmts` stays
  immutable/shared except when `AddPartToFile` adds a new linker-synthesized part or `linker`
  replaces `part.Stmts` for lazy exports!)
- `NamedImports` -> cloned `HashMap<ast::Ref, js_ast::NamedImport<'a>>`
- `ModuleScope.Generated` -> cloned `Vec<ast::Ref>`
- `ExportsKind`, `UsesExportsRef`, `UsesModuleRef` -> mutable scalar fields

In Rust, our AST nodes have a single owner and live inside an `arena::Arena` (stored in caches as
`Arc<arena::Frozen<cache::CachedJS>>` and `Arc<arena::Frozen<cache::CachedCSS>>`). Design
`internal/graph` cleanly with ZERO `unsafe` and ZERO deep-cloning of parsed AST statements:
- `InputFile` (the immutable scan-phase file, `Send + Sync`):
  - `repr: InputFileRepr` enum:
    - `JS(InputJSRepr)` holding `ast: Arc<arena::Frozen<cache::CachedJS>>`,
      `css_source_index: ast::Index32`
    - `CSS(InputCSSRepr)` holding `ast: Arc<arena::Frozen<cache::CachedCSS>>`,
      `js_source_index: ast::Index32`
    - `Copy(CopyRepr)` holding `url_for_code: Vec<u8>` (or `String` — match byte-path conventions!)
    - `None` (for empty/unused slots, just like Go's nil `InputFileRepr` interface)
  - `input_source_map: Option<Arc<sourcemap::SourceMap>>`
  - `additional_files: Vec<OutputFile>`
  - `unique_key_for_additional_file: String`
  - `side_effects: SideEffects` (`data: Option<Arc<resolver::SideEffectsData>>`, `kind: SideEffectsKind`)
  - `source: Arc<logger::Source>` (or `logger::Source`)
  - `loader: config::Loader`
  - `omit_from_source_maps_and_metafile: bool`
- `LinkerGraph<'g>` (lives for one linking invocation, borrowing `&'g [InputFile]` and backed by a
  linker `arena::Alloc<'g>` for any newly generated linker parts/statements/symbol names):
  - `files: Vec<LinkerFile<'g>>` (each `LinkerFile<'g>` holds `input_file: &'g InputFile` plus its
    mutable `repr: LinkerRepr<'g>` — `JS(Box<LinkerJSRepr<'g>>)`, `CSS(Box<LinkerCSSRepr<'g>>)`,
    `Copy(CopyRepr)`, or `None`)
  - `LinkerJSRepr<'g>` holds:
    - `ast: &'g js_ast::AST<'g>` (immutable borrow from `InputJSRepr.ast.get()`!)
    - `meta: JSReprMeta`
    - `css_source_index: ast::Index32`
    - mutable linker-cloned overlays matching `graph.go:166–231`:
      - `parts: Vec<LinkerPart<'g>>` where each `LinkerPart<'g>` has `stmts: &'g [js_ast::Stmt<'g>]`
        (zero-copy slice into either the parsed `ast.parts[i].stmts` OR a linker-arena slice
        allocated when `add_part_to_file` / lazy-export conversion creates new stmts!) plus cloned
        `scopes`, `import_record_indices`, `declared_symbols`, `symbol_uses`, `symbol_call_uses`,
        `import_symbol_property_uses`, `dependencies`, `can_be_removed_if_unused`,
        `force_tree_shaking`, `is_live`
      - `import_records: Vec<ast::ImportRecord>`
      - `named_imports: HashMap<ast::Ref, js_ast::NamedImport<'g>>`
      - `module_scope_generated: Vec<ast::Ref>`
      - `exports_kind: js_ast::ExportsKind`, `uses_exports_ref: bool`, `uses_module_ref: bool`
    - helper `top_level_symbol_to_parts(&self, r: ast::Ref) -> &[u32]` checking
      `meta.top_level_symbol_to_parts_overlay` first, then `self.ast.top_level_symbol_to_parts_from_parser`!
  - `LinkerCSSRepr<'g>` holds `ast: &'g css_ast::AST<'g>`, `js_source_index: ast::Index32`, and
    cloned `import_records: Vec<ast::ImportRecord>`.
  - `LinkerGraph<'g>` has:
    - `files`, `entry_points()` getter, `symbols: ast::SymbolMap<'g>`,
      `ts_enums: HashMap<ast::Ref, &'g HashMap<&'g [u8], js_ast::TSEnumValue<'g>>>` (or owned
      cloned inner maps — note byte keys `&'g [u8]`, matching `js_ast::AST.ts_enums`!),
      `const_values: HashMap<ast::Ref, js_ast::ConstValue<'g>>`,
      `reachable_files: Vec<u32>`, `stable_source_indices: Vec<u32>`
    - `clone_linker_graph<'g>(input_files: &'g [InputFile], reachable_files: Vec<u32>, original_entry_points: &[EntryPoint], code_splitting: bool) -> LinkerGraph<'g>`
      (note: parallelizable or deterministic; keep `entry_points` deterministic sort matching Go!)
    - `add_part_to_file(&mut self, source_index: u32, part: LinkerPart<'g>) -> u32`
    - `generate_new_symbol(&mut self, source_index: u32, kind: ast::SymbolKind, original_name: &'g [u8]) -> ast::Ref`
    - `generate_symbol_import_and_use(...)`
    - `generate_runtime_symbol_import_and_use(...)`
    - `LinkerFile::is_entry_point`, `is_user_specified_entry_point`, `line_column_tracker`
- Note: check `ast::SymbolMap<'a>` and `helpers::BitSet` and `helpers::TypoDetector` in the workspace
  so every type matches existing crate APIs cleanly. Notice `OutputFile.abs_path` should be `Vec<u8>`
  (byte path, matching `fs` and `logger::Path.text`).

## Testing against Go

Add a Go oracle in `tools/oracle/graph/oracle_test.go` (using `TestZZOracle` + `ORACLE_OUT`, just
like `tools/oracle/fs/oracle_test.go` or `tools/oracle/resolver/oracle_test.go`) and Rust golden
test `internal/graph/tests/golden.rs` reading `internal/graph/tests/golden/graph.tsv`:
- Generate >= 1,000 graph scenarios covering:
  - `CloneLinkerGraph` with code splitting on/off, multiple user entry points, dynamic `import()`
    entry points (including deduplication when a dynamically imported file is already a user entry
    point, deterministic ordering by `stableSourceIndices`, clearing `AssertOrWith` on dynamic
    imports under code splitting)
  - `JSRepr` + `CSSRepr` + `CopyRepr` mixed graphs, `TSEnums` and `ConstValues` merging (including
    lone-surrogate enum keys), `EntryBits` sizing, `DistanceFromEntryPoint = u32::MAX`,
    `ResolvedExports` cloning, `ModuleScope.Generated` cloning
  - `AddPartToFile` (top-level vs non-top-level declared symbols, overlay initialization from
    `TopLevelSymbolToPartsFromParser`, multiple parts for the same symbol)
  - `GenerateNewSymbol` (ref allocation, `ModuleScope.Generated` append, `Link = InvalidRef`)
  - `GenerateSymbolImportAndUse` (same-file vs cross-file `ImportsToBind`, `useCount == 0` no-op,
    `ExportsRef` / `ModuleRef` flags, dependency pulling from both parser map and overlay)
  - `GenerateRuntimeSymbolImportAndUse`
  - Verify `InputFile` / `Frozen` immutability: running two `clone_linker_graph` calls on the same
    `&[InputFile]` (even on separate threads!) must not interfere with each other!
- Keep golden file under 3 MB, reproducible, and verified by `tools/accept.sh graph`.
- Run boundary mutation checks and verify tests fail on mutated code.

Files you may touch: `internal/graph/src/**`, `internal/graph/tests/**`, `tools/oracle/graph/**`.
Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, or any other crate.
Build directory name: `agent-graph`. Accept with `tools/accept.sh graph`.
