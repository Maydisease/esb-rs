#!/bin/bash
# Runs the same benchmark against the Go reference implementation and the
# Rust port. Each benchmark is a Go program in tools/bench/<name>/ and a Rust
# example with the name "bench" in the corresponding crate.
#
# Usage: tools/run_bench.sh js_lexer bench/data/typescript.js
set -euo pipefail
name="$1"
file="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
root="$(cd "$(dirname "$0")/.." && pwd)"
tmp="$root/reference/esbuild/cmd/zz_bench_$name"
rm -rf "$tmp"
mkdir -p "$tmp"
ast_dump=""
trap 'rm -rf "$tmp" ${ast_dump:+"$ast_dump"}' EXIT
cp "$root/tools/bench/$name"/*.go "$tmp/"
if [ "$name" = "js_printer" ]; then
  cp "$root/tools/oracle/js_ast_text/dump.go" "$tmp/"
  ast_dump="$root/target/bench_js_printer_ast.txt"
fi
(cd "$root/reference/esbuild" && go build -o "$tmp/bench" "./cmd/zz_bench_$name")
(cd "$root" && cargo build --release -q -p "esbuild_$name" --example bench 2>/dev/null)

if [ "$name" = "js_printer" ]; then
  echo "== Go ($(go version | awk '{print $3}'))"
  "$tmp/bench" "$file" --dump "$ast_dump"
  echo "== Go, GC disabled (what the esbuild CLI does for a single build)"
  "$tmp/bench" "$file" --no-gc
  echo "== Rust ($(rustc --version | awk '{print $2}'))"
  "$root/target/release/examples/bench" "$file" "$ast_dump"
else
  echo "== Go ($(go version | awk '{print $3}'))"
  "$tmp/bench" "$file"
  echo "== Go, GC disabled (what the esbuild CLI does for a single build)"
  "$tmp/bench" "$file" --no-gc
  echo "== Rust ($(rustc --version | awk '{print $2}'))"
  "$root/target/release/examples/bench" "$file"
fi
