# Task "resolver_core": `resolver.go` and `yarnpnp_test.go`

`dataurl.go`, `tsconfig_json.go`, `package_json.go`, and `yarnpnp.go` are already ported and passing
in `internal/resolver` (8,546 oracle cases against Go). Now port the main module resolver
`resolver.go` and remove `src/seam_resolver.rs`!

## What to port

1. `reference/esbuild/internal/resolver/resolver.go` (all 2,972 lines) -> `internal/resolver/src/resolver.rs`
   (plus submodules if helpful for readability):
   - `Resolver` (`NewResolver`, `FlushCache`, `Resolve`, `ResolveGlob`, `ResolveAbsFile`,
     `PrettyPaths`, `MakePrettyPaths`, `ProbeResolvePackageAsRelative`, `IsPackagePath`)
   - `ResolveResult`, `SideEffectsData`, `DebugLogs`, `DirInfo`, `TsConfigJSON` caching,
     `package.json` caching, Yarn PnP manifest caching, `dirInfoCached`, `dirInfoUncached`
   - All resolution algorithms:
     - `resolveWithoutRemapping`, `resolveWithoutSymlinks`
     - `loadAsFileOrDirectory`, `loadAsFile`, `loadAsIndex`, `loadAsFileOrDirectoryWithTSConfig`
     - `loadNodeModules`, `loadFromYarnPnP`, `checkBrowserMap`, `remapField`
     - `resolveGlob`, `resolveGlobHelper` (using `config::Regexp::compile` for `resolver.go:684`)
     - `matchTSConfigPaths`, `parseTSConfigExtends`, `tsconfig` inheritance chain resolution
     - `finalizeResolve`, symlink resolution, case-sensitivity warnings, `sideEffects` checking,
       `moduleType` (`cjs`/`esm`) determination, `importAttributes`, `external` / `alias` matching,
       `mainFields`, `conditions`, `extensionOrder`, `preserveSymlinks`, `nodePaths`,
       `defaultMainFields`, `mainFieldsForFailure`, `prettyPaths`
   - Remove `src/seam_resolver.rs` completely (move the temporary `try_to_extract_yarn_pnp_data_from_js`
     placeholder into `src/yarnpnp.rs` with its `TODO:` until `cache::JSCache::parse` is wired).
   - Also check `package_json.rs` / `tsconfig_json.rs` / `yarnpnp.rs` for any minor cleanups needed
     when switching from `seam_resolver` to the real `Resolver` / `ResolverQuery` / `DirInfo`!
2. Port `reference/esbuild/internal/resolver/yarnpnp_test.go` (using `reference/esbuild/internal/resolver/testExpectations.json`
   or a test fixture copy in `internal/resolver/tests/`) so every Yarn PnP specification test case
   passes against the real `NewResolver`!

Important conventions:
- Paths are bytes (`&[u8]` / `Vec<u8>`), matching `internal/fs` and `logger::Path.text`.
- Use `config::Regexp::compile` (`internal/go_regexp`) for glob regexes (`resolver.go:684`).
- Use `go_std::path` for slash-separated paths and `fs::FS` methods for OS paths.
- Keep `Resolver` thread-safe (`Send + Sync`, using `Mutex` / `Arc` just like Go's `sync.Mutex`).
- Sort map iterations wherever Go sorts or where order is observable.
- Check if `config::Options.main_fields` needs nil-vs-empty handling; keep `internal/config` untouched
  and document any follow-up if needed.
- Keep all existing resolver tests (`golden.rs`, `esm_golden.rs`, `package_json_golden.rs`,
  `tsconfig_golden.rs`, `yarnpnp_golden.rs`) passing!

## Testing against Go

Extend the Go oracle in `tools/oracle/resolver/` (adding e.g. `resolver_test.go` wired into
`oracle_test.go` so `tools/run_oracle.sh resolver` stays reproducible and under 3 MB, OR adding a
dedicated `resolver_golden.tsv` + test in `internal/resolver/tests/`):
- Run Go's real `NewResolver` + `Resolve` + `ResolveGlob` + `ResolveAbsFile` + `MakePrettyPaths` +
  `ProbeResolvePackageAsRelative` + `IsPackagePath` on a rich set of `MockFS` (Unix & Windows) trees
  covering:
  - relative, absolute, and bare package paths, `node_modules` traversal, `nodePaths`, scoped
    packages, subpath imports (`#foo`), `exports` conditions (`import`/`require`/`browser`/`node`/custom),
    `browser` map remapping & disabling (`false`), `mainFields` (`browser`/`module`/`main`)
  - `tsconfig.json` `baseUrl`, `paths` wildcards, `extends` chains (relative, package, array,
    `${configDir}`, cycle detection), `jsx` / `target` / `verbatimModuleSyntax` inheritance
  - extension order (`.tsx`, `.ts`, `.jsx`, `.js`, `.css`, `.json`), `.js` -> `.ts`/`.tsx` TS
    extension mapping, `index` files, directory vs file disambiguation
  - `sideEffects: false` and `sideEffects: [...]` glob matching, `type: "module"` / `"commonjs"`
  - `alias`, `external` packages/wildcards, `preserveSymlinks` true/false + real symlink targets,
    case-mismatch warnings on case-insensitive FS
  - `ResolveGlob` (relative globs, nested directories, excluded `node_modules`, sorting, extension
    stripping, invalid patterns)
  - `data:` URLs, Yarn PnP `.pnp.data.json` + zip virtual paths, debug logs (`Verbose` / `Debug`)
- Compare `ResolveResult`, `SideEffectsData`, `TSConfigRaw`, `ModuleTypeData`, `PrettyPaths`,
  and all log messages/notes byte-for-byte against Go.
- Run boundary mutation checks and verify tests fail on mutated code.

Files you may touch: `internal/resolver/src/**`, `internal/resolver/tests/**`,
`tools/oracle/resolver/**`. Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, or any
other crate.
Build directory name: `agent-resolver_core`. Accept with `tools/accept.sh resolver`.
