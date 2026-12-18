#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$ROOT/dist/wasm}"
mkdir -p "$OUT_DIR"

WASM_OPT_MODERN_FLAGS=(
  -O3
  --strip-debug
  --strip-producers
  --enable-bulk-memory
  --enable-nontrapping-float-to-int
  --enable-sign-ext
  --enable-mutable-globals
  --enable-simd
)

WASM_OPT_COMPAT_FLAGS=(
  -O3
  --strip-debug
  --strip-producers
  --strip-target-features
  --mvp-features
  --enable-bulk-memory
  --enable-nontrapping-float-to-int
  --enable-sign-ext
  --enable-mutable-globals
)

echo "==> Building modern SIMD128 browser transform kernel (Chrome 96+ / Safari 16.4+ / Firefox 89+)..."
cargo build --profile wasm-release --target wasm32-unknown-unknown -p esbuild_wasm
RAW_TRANSFORM="$ROOT/target/wasm32-unknown-unknown/wasm-release/esbuild_wasm.wasm"
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt "${WASM_OPT_MODERN_FLAGS[@]}" "$RAW_TRANSFORM" -o "$OUT_DIR/esbuild-transform.wasm"
else
  cp "$RAW_TRANSFORM" "$OUT_DIR/esbuild-transform.wasm"
fi

echo "==> Building Chrome 80+ compat browser transform kernel (no SIMD128 / multivalue / reference-types)..."
RUSTFLAGS="-C link-arg=-zstack-size=8388608 -C target-cpu=mvp -C target-feature=-simd128,-multivalue,-reference-types,+bulk-memory,+mutable-globals,+nontrapping-fptoint,+sign-ext" \
  cargo build --profile wasm-release --target wasm32-unknown-unknown -p esbuild_wasm --target-dir "$ROOT/target/wasm-compat"
RAW_COMPAT="$ROOT/target/wasm-compat/wasm32-unknown-unknown/wasm-release/esbuild_wasm.wasm"
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt "${WASM_OPT_COMPAT_FLAGS[@]}" "$RAW_COMPAT" -o "$OUT_DIR/esbuild-transform-compat.wasm"
  # Strict bytecode validation gate: fail build if any Chrome >80 opcode sneaks in
  wasm-opt --mvp-features --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals -O0 \
    "$OUT_DIR/esbuild-transform-compat.wasm" -o /dev/null
else
  cp "$RAW_COMPAT" "$OUT_DIR/esbuild-transform-compat.wasm"
fi

cp "$ROOT/pkg/wasm/js/browser.mjs" "$OUT_DIR/browser.mjs"
cp "$ROOT/pkg/wasm/js/worker.mjs" "$OUT_DIR/worker.mjs"

echo "==> Building full WASI CLI/bundler binary (cmd/esbuild -> wasm32-wasip1)..."
cargo build --profile wasm-release --target wasm32-wasip1 --bin esbuild --features esbuild_arena/bump-nodes
RAW_FULL="$ROOT/target/wasm32-wasip1/wasm-release/esbuild.wasm"
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt "${WASM_OPT_MODERN_FLAGS[@]}" "$RAW_FULL" -o "$OUT_DIR/esbuild-full.wasm"
else
  cp "$RAW_FULL" "$OUT_DIR/esbuild-full.wasm"
fi

ls -lh "$OUT_DIR"
