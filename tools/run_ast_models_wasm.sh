#!/bin/bash
# The WebAssembly version of tools/run_ast_models.sh: the same workload, with
# Go built the way "esbuild-wasm" is (GOOS=js GOARCH=wasm) and Rust built for
# wasm32-unknown-unknown, both run by the same Node.
#
# Usage: tools/run_ast_models_wasm.sh bench/data/typescript.js
set -euo pipefail
file="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$root/reference/esbuild/cmd/zz_bench_ast_models"
rm -rf "$tmp"
mkdir -p "$tmp"
trap 'rm -rf "$tmp"' EXIT
cp "$root/tools/bench/ast_models"/*.go "$tmp/"
(cd "$root/reference/esbuild" && GOOS=js GOARCH=wasm go build -o "$tmp/bench.wasm" "./cmd/zz_bench_ast_models")
cd "$root"
cargo rustc --release -q -p ast_models --lib --target wasm32-unknown-unknown --crate-type cdylib
rust_wasm="$root/target/wasm32-unknown-unknown/release/ast_models.wasm"

echo "node $(node --version), go.wasm $(($(wc -c < "$tmp/bench.wasm") / 1024))KB, rust.wasm $(($(wc -c < "$rust_wasm") / 1024))KB"
node "$(go env GOROOT)/lib/wasm/wasm_exec_node.js" "$tmp/bench.wasm" "$file"
node "$root/tools/bench/ast_models/run_wasm.mjs" "$rust_wasm" "$file"
cargo rustc --release -q -p ast_models --lib --target wasm32-unknown-unknown --crate-type cdylib --features bump-nodes
node "$root/tools/bench/ast_models/run_wasm.mjs" "$rust_wasm" "$file" | grep -A1 '^port'
