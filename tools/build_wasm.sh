#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$ROOT/dist/wasm}"
mkdir -p "$OUT_DIR"

WASM_OPT_FLAGS=(
  -O3
  --strip-debug
  --strip-producers
  --enable-bulk-memory
  --enable-nontrapping-float-to-int
  --enable-sign-ext
  --enable-mutable-globals
  --enable-simd
)

echo "==> Building browser zero-copy transform kernel (pkg/wasm -> wasm32-unknown-unknown)..."
cargo build --profile wasm-release --target wasm32-unknown-unknown -p esbuild_wasm
RAW_TRANSFORM="$ROOT/target/wasm32-unknown-unknown/wasm-release/esbuild_wasm.wasm"
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt "${WASM_OPT_FLAGS[@]}" "$RAW_TRANSFORM" -o "$OUT_DIR/esbuild-transform.wasm"
else
  cp "$RAW_TRANSFORM" "$OUT_DIR/esbuild-transform.wasm"
fi
cp "$ROOT/pkg/wasm/js/browser.mjs" "$OUT_DIR/browser.mjs"
cp "$ROOT/pkg/wasm/js/worker.mjs" "$OUT_DIR/worker.mjs"

echo "==> Building full WASI CLI/bundler binary (cmd/esbuild -> wasm32-wasip1)..."
cargo build --profile wasm-release --target wasm32-wasip1 --bin esbuild --features esbuild_arena/bump-nodes
RAW_FULL="$ROOT/target/wasm32-wasip1/wasm-release/esbuild.wasm"
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt "${WASM_OPT_FLAGS[@]}" "$RAW_FULL" -o "$OUT_DIR/esbuild-full.wasm"
else
  cp "$RAW_FULL" "$OUT_DIR/esbuild-full.wasm"
fi

ls -lh "$OUT_DIR"
