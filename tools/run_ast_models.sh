#!/bin/bash
# Runs the AST memory model experiment: the same workload in Go and in each
# candidate Rust representation. See prototypes/ast_models/src/main.rs.
#
# Usage: tools/run_ast_models.sh bench/data/typescript.js
set -euo pipefail
file="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$root/reference/esbuild/cmd/zz_bench_ast_models"
rm -rf "$tmp"
mkdir -p "$tmp"
trap 'rm -rf "$tmp"' EXIT
cp "$root/tools/bench/ast_models"/*.go "$tmp/"
(cd "$root/reference/esbuild" && go build -o "$tmp/bench" "./cmd/zz_bench_ast_models")
cd "$root"
cargo build --release -q -p ast_models
cp target/release/ast_models "$tmp/rust_system"
cargo build --release -q -p ast_models --features mimalloc
cp target/release/ast_models "$tmp/rust_mimalloc"

cargo build --release -q -p ast_models --features mimalloc,bump-nodes
cp target/release/ast_models "$tmp/rust_mimalloc_bump"

"$tmp/bench" "$file"
"$tmp/rust_system" "$file"
"$tmp/rust_mimalloc" "$file"
"$tmp/rust_mimalloc_bump" "$file" | grep -A1 '^port'

