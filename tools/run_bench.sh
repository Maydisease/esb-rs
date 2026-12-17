#!/bin/bash
# Runs the same benchmark against the Go reference implementation and the
# Rust port. Each benchmark is a Go program in tools/bench/<name>/ and a Rust
# example with the name "bench" in the corresponding crate.
#
# Usage: tools/run_bench.sh js_parser bench/data/typescript.js
set -euo pipefail
name="$1"
file="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
target="${CARGO_TARGET_DIR:-target}"
mkdir -p "$target"
tmp="$(mktemp -d "$target/bench_$name.XXXXXXXX")"
trap 'rm -r "$tmp"' EXIT

# Go only allows imports of internal packages from within the same module.
# Build in a temporary module with the pinned sources, leaving the checkout alone.
cp reference/esbuild/go.{mod,sum} "$tmp/"
ln -s "$root/reference/esbuild/internal" "$tmp/internal"
cp "tools/bench/$name"/*.go "$tmp/"
if [ "$name" = js_printer ] || [ "$name" = js_parser ]; then
  cp tools/oracle/js_ast_text/dump.go "$tmp/"
fi
(cd "$tmp" && go build -o bench .)
cargo build --release -q -p "esbuild_$name" --example bench
rust="$target/release/examples/bench"

# Only the printer takes its input AST from Go.
go_args=("$file")
rust_args=("$file")
if [ "$name" = js_printer ]; then
  go_args+=(--dump "$tmp/ast.txt")
  rust_args+=("$tmp/ast.txt")
fi

# For the parser, fail on any difference in configuration, counts or AST hash.
run_bench() {
  local mode="$1"; shift
  if [ "$name" = js_parser ]; then
    "$@" | tee "$tmp/$mode.out"
    sed 's/ min=.*//' "$tmp/$mode.out" > "$tmp/$mode.results"
    if [ "$mode" != go ]; then
      diff -u "$tmp/go.results" "$tmp/$mode.results"
    fi
  else
    "$@"
  fi
}

echo "== Go ($(go version | awk '{print $3}'))"
run_bench go "$tmp/bench" "${go_args[@]}"
echo "== Go, GC disabled (what the esbuild CLI does for a single build)"
run_bench go_no_gc "$tmp/bench" "$file" --no-gc
echo "== Rust ($(rustc --version | awk '{print $2}'))"
run_bench rust "$rust" "${rust_args[@]}"
if [ "$name" = js_parser ]; then
  cargo build --release -q -p esbuild_js_parser --example bench --features arena/bump-nodes
  echo "== Rust, nodes in the arena"
  run_bench rust_bump "$rust" "$file"
fi
