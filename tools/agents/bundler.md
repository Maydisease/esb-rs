# Task "bundler": port `internal/bundler/bundler.go`

All dependencies of `internal/bundler` are now 100% ported and verified:
`arena`, `ast`, `cache` (incl. `CSSCache`, `JSONCache`, `JSCache`), `compat`, `config`, `css_ast`,
`css_parser`, `fs`, `go_std` (incl. `http::detect_content_type` and `base32::std_encode_to_string`),
`go_url`, `graph`, `helpers`, `js_ast`, `js_lexer`, `js_parser`, `logger`, `resolver`, `runtime`,
`sourcemap`, and `xxhash`.
`internal/bundler/Cargo.toml` and `internal/bundler/src/shared.rs` (containing `DataForSourceMap`,
`hash_for_file_name`, `path_relative_to_outbase`, `sanitize_file_path_for_virtual_module_path`) are
already in the workspace.

## What to port

Port all of `reference/esbuild/internal/bundler/bundler.go` (3,573 lines) completely into
`internal/bundler/src/` (keeping `shared.rs` intact and exporting everything cleanly from `lib.rs`;
you may split `bundler.go` into clean submodules like `parse_file.rs`, `scan.rs`, `compile.rs` if
helpful for readability):
- `Bundle`, `EntryPoint`, `Linker` callback trait/fn type, `parseArgs`, `parseResult`, `scanner`
- `parseFile` (all loaders: JS/JSX/TS/TSX, CSS/LocalCSS/GlobalCSS, JSON, Text, Base64, DataURL,
  Binary, File, Copy, Empty, Default; CSS-imported-from-JS stub generation; source map comment
  extraction `extractSourceMapFromComment`; `guessMimeType` using `go_std::http::detect_content_type`;
  `isASCIIOnly`; sideEffects checking; `onLoad` plugin handling)
- `reportExplicitPhaseImport`, `ResolveFailureErrorTextSuggestionNotes`
- `sanitizeLocation`, `logPluginMessages`, `RunOnResolvePlugins`, `runOnLoadPlugins`
- `canonicalFileSystemPathForWindows`, `generateUniqueKeyPrefix`
- `ScanBundle`, `maybeParseFile`, `allocateSourceIndex`, `allocateGlobSourceIndex`,
  `preprocessInjectedFiles`, `addEntryPoints`, `lowestCommonAncestorDirectory`,
  `scanAllDependencies`, `generateResultForGlobResolve`, `processScannedFiles`,
  `iterativelyValidateTLA`, `recursivelyValidateTLA`, `reportInvalidTLA`
- `DefaultExtensionToLoaderMap`, `applyOptionDefaults`, `fixInvalidUnsupportedJSFeatureOverrides`
- `Bundle::compile` (`Compile`), `findReachableFiles`, `computeDataForSourceMapsInParallel`,
  `generateMetadataJSON`, `runtimeCache::parseRuntime`
- Also verify `shared.rs` (`DataForSourceMap`, `hash_for_file_name`, `path_relative_to_outbase`,
  `sanitize_file_path_for_virtual_module_path`) against Go in your oracle!

Important conventions:
- Paths are bytes (`&[u8]` / `Vec<u8>`), matching `internal/fs`, `logger::Path.text`, and
  `graph::OutputFile.abs_path`.
- Use `arena::Frozen` (`cache::CachedJS`, `cache::CachedCSS`, `Frozen::new_with`) for all
  `graph::InputFile` ASTs (zero `unsafe` in `internal/bundler`!).
- Preserve deterministic output ordering (entry point order, reachable files DFS order, metadata
  JSON key order, `mangleCache` deterministic updates).
- `ScanBundle` and `Compile` may run parsing / source-map prep via `std::thread::scope` or clean
  deterministic worker pools while keeping `wasm32-unknown-unknown` compiling cleanly (guard thread
  spawning on `#[cfg(not(target_arch = "wasm32"))]` with sequential fallback on wasm32!).
- Keep `shared.rs` public signatures backward-compatible (`DataForSourceMap`, `hash_for_file_name`,
  `path_relative_to_outbase`, `sanitize_file_path_for_virtual_module_path`) because sibling
  `internal/linker` agents depend on them directly!

## Testing against Go

Add a Go oracle in `tools/oracle/bundler/oracle_test.go` (using `TestZZOracle` + `ORACLE_OUT`) and
Rust golden test(s) in `internal/bundler/tests/golden.rs` reading `internal/bundler/tests/golden/bundler.tsv`:
- Generate >= 1,000 cases exercising real Go `bundler` functions:
  - `ScanBundle` across JS, TS, JSX, CSS, JSON, Text, Base64, DataURL, Binary, File, Copy, Empty
    loaders, multi-entry points, shared dependencies, dynamic imports, glob imports, CSS imported
    from JS (JS stub generation), injected files, plugins (`onResolve` & `onLoad`), inline and
    external source map comments (`//# sourceMappingURL=...`), TLA validation errors (`require`
    importing TLA cycle/chain), `sideEffects` detection, missing file & resolve failure suggestion
    notes
  - `DefaultExtensionToLoaderMap`, `applyOptionDefaults`, `fixInvalidUnsupportedJSFeatureOverrides`,
    `lowestCommonAncestorDirectory`, `PathRelativeToOutbase`, `sanitizeFilePathForVirtualModulePath`,
    `HashForFileName`, `guessMimeType`, `findReachableFiles`, `computeDataForSourceMapsInParallel`,
    `generateMetadataJSON`, `Compile` (with a mock/recording `Linker` callback verifying entry points,
    reachable files, `DataForSourceMap`, and metafile JSON!)
- Compare scanned `InputFile`s (loaders, side effects, import records, source indices, ASTs via
  `js_ast_text`), `EntryPoint`s, `reachableFiles`, `DataForSourceMap`, metafile JSON, and all log
  messages/notes byte-for-byte against Go.
- Keep golden file under 3 MB, reproducible, and verified by `tools/accept.sh bundler`.
- Run boundary mutation checks and verify tests fail.

Files you may touch: `internal/bundler/src/**`, `internal/bundler/tests/**`,
`tools/oracle/bundler/**`. Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, or any
other crate.
Build directory name: `agent-bundler`. Accept with `tools/accept.sh bundler`.
