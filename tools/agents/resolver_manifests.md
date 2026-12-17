# Task "resolver_manifests": `tsconfig_json.go`, `package_json.go`, and `yarnpnp.go`

All prerequisites for `internal/resolver` are now done:
- `logger::Path.text` is `Vec<u8>` and `internal/fs` operates on arbitrary byte paths;
- `config::Regexp::compile` wraps `internal/go_regexp` directly;
- `go_std::path` ports Go's `path` package (`clean`, `join`, `dir`, `base`, `ext`, `is_abs`, `split`);
- `cache::JSONCache` is implemented using `arena::Frozen<CachedJSON>` (returning `(Arc<Frozen<CachedJSON>>, bool)`);
- `internal/resolver/Cargo.toml` already has all needed workspace dependencies (`arena`, `ast`,
  `cache`, `compat`, `config`, `fs`, `go_regexp`, `go_std`, `go_url`, `helpers`, `js_ast`,
  `js_lexer`, `js_parser`, `logger`, and `test_util` in dev-deps).

## What to port

Port these three Go files completely, top to bottom, into `internal/resolver/src/`:
1. `reference/esbuild/internal/resolver/tsconfig_json.go` (481 lines) -> `src/tsconfig_json.rs`
2. `reference/esbuild/internal/resolver/package_json.go` (1,462 lines) -> `src/package_json.rs`
3. `reference/esbuild/internal/resolver/yarnpnp.go` (684 lines) -> `src/yarnpnp.rs`
(Keep `src/dataurl.rs` intact and passing; you may leave it as-is.)

What these three files call from `resolver.go` (the `resolverQuery` / `dirInfo` / `debugLogs`
types and helper methods like `loadAsFileOrDirectory`, `dirInfoCached`, `fs`, `caches`, `options`,
`log`) goes into `src/seam_resolver.rs` with the exact field/method shapes that `resolver.go` will
provide in the next task, and a `TODO:` naming the Go symbol in `resolver.go`. For
`tryToExtractYarnPnPDataFromJS` (which calls `caches.JSCache.Parse(..., js_parser.OptionsForYarnPnP())`,
awaiting the `js_parser` visit pass), put a clean `TODO:` stand-in in `src/seam_resolver.rs` (and
document it in your report; test `extractYarnPnPDataFromJSON` and `compileYarnPnPData` and
`resolveToUnqualified` fully against Go!).

Important conventions:
- Paths are bytes (`&[u8]` / `Vec<u8>`), matching `internal/fs` and `logger::Path.text`.
- Use `config::Regexp::compile` for `sideEffects` globs (`package_json.go:445`) and Yarn PnP
  ignore patterns (`yarnpnp.go:496`).
- Use `go_std::path` for slash-separated path operations (`yarnpnp.go`, `package_json.go`).
- Use `cache::JSONCache` for JSON parsing.
- Sort map iterations wherever Go sorts or where order is observable.

## Testing against Go

Add Go oracle test(s) in `tools/oracle/resolver/` (keep the existing `dataurl` oracle working!
Look at how `tools/oracle/resolver/` is currently set up — if it has `main.go`, either extend it
or convert/add `oracle_test.go` so `tools/run_oracle.sh resolver` checks `dataurl` PLUS all three
new files and stays reproducible and under 3 MB!):
- `TSConfigJSON`: `ParseTSConfigJSON` and `applyExtendedConfig` across every compiler option
  (`jsx`, `jsxFactory`, `jsxFragmentFactory`, `jsxImportSource`, `jsxDev`, `useDefineForClassFields`,
  `experimentalDecorators`, `verbatimModuleSyntax`, `preserveValueImports`, `importsNotUsedAsValues`,
  `target`, `alwaysStrict`, `strict`, `baseUrl`, `paths`, `${configDir}` substitution, `extends`
  single and array forms, invalid types, syntax errors, warnings, notes, invalid UTF-8);
- `package.json`: `parsePackageJSON` (`name`, `main`, `module`, `browser` string & map, `type`,
  `sideEffects` bool & glob array with `globstarToEscapedRegexp`, `imports`, `exports` with
  conditions, arrays, null targets, pattern `*` expansion & specificity sorting, `checkBrowserMap`,
  `esmPackageImportsResolve`, `esmPackageExportsResolve`, `esmPackageTargetResolve`,
  `esmPackageExportsReverseResolve`, `esmParsePackageName`, `findInvalidSegment`, every warning
  and error);
- `yarnpnp.go`: `parseBareIdentifier`, `compileYarnPnPData`, `extractYarnPnPDataFromJSON`,
  `resolveToUnqualified` (exact matches, dependency remapping, fallback exclusion, ignore pattern
  regexes, zip virtual paths, missing dependencies, peer dependency errors, malformed manifests).
- Also port any relevant unit tests from `reference/esbuild/internal/resolver/resolver_test.go`
  that exercise `TSConfigJSON`, `package.json`, or `yarnpnp` directly.
- Perform boundary mutation checks on every `<`/`<=`/`>`/`>=` and length threshold.

Files you may touch: `internal/resolver/src/**`, `internal/resolver/tests/**`,
`tools/oracle/resolver/**`. Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, or any
other crate.
Build directory name: `agent-resolver_manifests`. Accept with `tools/accept.sh resolver`.
