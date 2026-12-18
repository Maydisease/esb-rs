#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$ROOT/dist/wasm}"
mkdir -p "$OUT_DIR"

# Nightly build-std + panic_immediate_abort + optimize_for_size + global opt-level="z"
# produces a ~772 KiB esbuild-js.wasm (>15x smaller than Go esbuild.wasm) + ~358 KiB lazy esbuild-css.wasm.
CARGO_TINY_ARGS=(
  --profile wasm-release
  --target wasm32-unknown-unknown
  -p esbuild_wasm
  -Z build-std=std,panic_abort
  -Z build-std-features=panic_immediate_abort,optimize_for_size
  --config 'profile.wasm-release.package.esbuild_js_lexer.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_js_parser.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_js_printer.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_sourcemap.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_helpers.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_ast.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_renamer.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_go_std.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_logger.opt-level="z"'
  --config 'profile.wasm-release.package.esbuild_wasm.opt-level="z"'
)

WASM_OPT_MODERN_FLAGS=(
  -Oz --converge --flexible-inline-max-function-size=0 --always-inline-max-function-size=2
  --low-memory-unused --zero-filled-memory --strip-debug --strip-producers
  --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-simd
)

WASM_OPT_COMPAT_FLAGS=(
  -Oz --converge --flexible-inline-max-function-size=0 --always-inline-max-function-size=2
  --low-memory-unused --zero-filled-memory --strip-debug --strip-producers --strip-target-features
  --mvp-features --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals
)

MODERN_RUSTFLAGS="-C link-arg=-zstack-size=8388608 -C target-feature=+simd128 -Z location-detail=none -Z fmt-debug=none -C llvm-args=-enable-merge-functions"
COMPAT_RUSTFLAGS="-C link-arg=-zstack-size=8388608 -C target-cpu=mvp -C target-feature=-simd128,-multivalue,-reference-types,+bulk-memory,+mutable-globals,+nontrapping-fptoint,+sign-ext -Z location-detail=none -Z fmt-debug=none -C llvm-args=-enable-merge-functions"

build_kernel() {
  local features="$1"
  local out_modern="$2"
  local out_compat="$3"

  echo "==> Building $out_modern (Chrome 96+ SIMD128)..."
  RUSTFLAGS="$MODERN_RUSTFLAGS" cargo +nightly build "${CARGO_TINY_ARGS[@]}" \
    --target-dir "$ROOT/target/wasm-tiny" --no-default-features --features "$features"
  wasm-opt "${WASM_OPT_MODERN_FLAGS[@]}" \
    "$ROOT/target/wasm-tiny/wasm32-unknown-unknown/wasm-release/esbuild_wasm.wasm" \
    -o "$OUT_DIR/$out_modern"

  echo "==> Building $out_compat (Chrome 80+ compat, strict bytecode validated)..."
  RUSTFLAGS="$COMPAT_RUSTFLAGS" cargo +nightly build "${CARGO_TINY_ARGS[@]}" \
    --target-dir "$ROOT/target/wasm-tiny-compat" --no-default-features --features "$features"
  wasm-opt "${WASM_OPT_COMPAT_FLAGS[@]}" \
    "$ROOT/target/wasm-tiny-compat/wasm32-unknown-unknown/wasm-release/esbuild_wasm.wasm" \
    -o "$OUT_DIR/$out_compat"
  # Strict bytecode gate: fail build if any Chrome >80 opcode sneaks in
  wasm-opt --mvp-features --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals -O0 \
    "$OUT_DIR/$out_compat" -o /dev/null
}

build_kernel "bump-nodes,js,slim" "esbuild-js.wasm" "esbuild-js-compat.wasm"
build_kernel "bump-nodes,css,slim" "esbuild-css.wasm" "esbuild-css-compat.wasm"

cp "$ROOT/pkg/wasm/js/browser.mjs" "$OUT_DIR/browser.mjs"
cp "$ROOT/pkg/wasm/js/worker.mjs" "$OUT_DIR/worker.mjs"

ls -lh "$OUT_DIR"
