# Task "renamer": port `internal/renamer`

Port `reference/esbuild/internal/renamer/renamer.go` (662 lines) and its Go test to the crate
`internal/renamer` (it exists and is empty; add dependencies to its own `Cargo.toml` with the
workspace names). It uses `ast`, `js_ast` and `js_lexer`, which are ported.

Scopes are not pointers here: read `ScopeTree` / `ScopeId` in `internal/js_ast/src/js_ast.rs` and the
notes about scopes and `HashMap` iteration order in `AGENTS.md`. Go's `sort` and map iteration order
matter for the names that come out, so the oracle has to compare the exact names: build many random
scope trees and symbol tables (nested scopes, labels, top-level and nested symbols, private names,
reserved names, use counts with ties broken the way Go breaks them), run `NoOpRenamer`,
`MinifyRenamer` (including `AccumulateSymbolUseCounts`, `AllocateTopLevelSymbolSlots`,
`AssignNamesByFrequency`), `NumberRenamer` and `ExportRenamer`, `ComputeReservedNames`,
`AssignNestedScopeSlots`, and compare every `NameForSymbol`. Describe the trees as text for both
sides. The Go code uses goroutines and atomics in places: keep it correct under threads
(`ast::Symbol` already has atomic fields) and say in the report what is and isn't parallel.

Files you may touch: `internal/renamer/**`, `tools/oracle/renamer/**`. Build directory name:
`agent-renamer`. Accept with `tools/accept.sh renamer`.
