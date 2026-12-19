#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$ROOT/dist/wasm}"
# Build preset:
#   tiny     (default) - Smallest binary (~772 KiB esbuild-js.wasm, 15.1x smaller than Go),
#                        fastest cold start & network transfer; recommended for browser micro-pages.
#   balanced           - Keeps size-optimized codegen overall, promotes hot `esbuild_js_lexer`
#                        to opt-level=3 and relaxes wasm-opt inlining for higher hot throughput.
#   fast               - Max hot-compile throughput (uses Cargo.toml [profile.wasm-release]
#                        opt-level=3 hot-crate overrides + wasm-opt -O3); best for Web IDEs / MB-scale files.
WASM_MODE="${WASM_MODE:-tiny}"
# Set WASM_UNIFIED=1 to additionally build a single combined JS+CSS binary (esbuild-transform.wasm).
WASM_UNIFIED="${WASM_UNIFIED:-0}"

mkdir -p "$OUT_DIR"

CARGO_BASE_ARGS=(
  --profile wasm-release
  --target wasm32-unknown-unknown
  -p esbuild_wasm
  -Z build-std=std,panic_abort
  -Z build-std-features=panic_immediate_abort,optimize_for_size
)

case "$WASM_MODE" in
  tiny)
    CARGO_MODE_ARGS=(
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
    WASM_OPT_OPT_FLAGS=(-Oz --converge --flexible-inline-max-function-size=0 --always-inline-max-function-size=2)
    EXTRA_RUSTFLAGS="-C llvm-args=-enable-merge-functions"
    TARGET_SUFFIX="wasm-tiny"
    ;;
  balanced)
    # Keep esbuild_js_lexer at opt-level=3 (from root Cargo.toml) while shrinking all other crates to "z".
    CARGO_MODE_ARGS=(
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
    WASM_OPT_OPT_FLAGS=(-Os --converge)
    EXTRA_RUSTFLAGS=""
    TARGET_SUFFIX="wasm-balanced"
    ;;
  fast)
    # Keep all hot-crate opt-level=3 overrides from root Cargo.toml [profile.wasm-release].
    CARGO_MODE_ARGS=()
    WASM_OPT_OPT_FLAGS=(-O3 --converge)
    EXTRA_RUSTFLAGS=""
    TARGET_SUFFIX="wasm-fast"
    ;;
  *)
    echo "Unknown WASM_MODE='$WASM_MODE' (expected: tiny | balanced | fast)" >&2
    exit 1
    ;;
esac

WASM_OPT_MODERN_FLAGS=(
  "${WASM_OPT_OPT_FLAGS[@]}"
  --low-memory-unused --zero-filled-memory --strip-debug --strip-producers
  --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals --enable-simd
)

WASM_OPT_COMPAT_FLAGS=(
  "${WASM_OPT_OPT_FLAGS[@]}"
  --low-memory-unused --zero-filled-memory --strip-debug --strip-producers --strip-target-features
  --mvp-features --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals
)

MODERN_RUSTFLAGS="-C link-arg=-zstack-size=8388608 -C target-feature=+simd128 -Z location-detail=none -Z fmt-debug=none ${EXTRA_RUSTFLAGS}"
COMPAT_RUSTFLAGS="-C link-arg=-zstack-size=8388608 -C target-cpu=mvp -C target-feature=-simd128,-multivalue,-reference-types,+bulk-memory,+mutable-globals,+nontrapping-fptoint,+sign-ext -Z location-detail=none -Z fmt-debug=none ${EXTRA_RUSTFLAGS}"

build_kernel() {
  local features="$1"
  local out_modern="$2"
  local out_compat="$3"

  echo "==> [$WASM_MODE] Building $out_modern (Chrome 96+ SIMD128)..."
  RUSTFLAGS="$MODERN_RUSTFLAGS" cargo +nightly build "${CARGO_BASE_ARGS[@]}" "${CARGO_MODE_ARGS[@]}" \
    --target-dir "$ROOT/target/${TARGET_SUFFIX}" --no-default-features --features "$features"
  wasm-opt "${WASM_OPT_MODERN_FLAGS[@]}" \
    "$ROOT/target/${TARGET_SUFFIX}/wasm32-unknown-unknown/wasm-release/esbuild_wasm.wasm" \
    -o "$OUT_DIR/$out_modern"

  echo "==> [$WASM_MODE] Building $out_compat (Chrome 80+ compat, strict bytecode validated)..."
  RUSTFLAGS="$COMPAT_RUSTFLAGS" cargo +nightly build "${CARGO_BASE_ARGS[@]}" "${CARGO_MODE_ARGS[@]}" \
    --target-dir "$ROOT/target/${TARGET_SUFFIX}-compat" --no-default-features --features "$features"
  wasm-opt "${WASM_OPT_COMPAT_FLAGS[@]}" \
    "$ROOT/target/${TARGET_SUFFIX}-compat/wasm32-unknown-unknown/wasm-release/esbuild_wasm.wasm" \
    -o "$OUT_DIR/$out_compat"
  # Strict bytecode gate: fail build if any Chrome >80 opcode sneaks in
  wasm-opt --mvp-features --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals -O0 \
    "$OUT_DIR/$out_compat" -o /dev/null
}

build_kernel "bump-nodes,js,slim" "esbuild-js.wasm" "esbuild-js-compat.wasm"
build_kernel "bump-nodes,css,slim" "esbuild-css.wasm" "esbuild-css-compat.wasm"

if [[ "$WASM_UNIFIED" == "1" ]]; then
  build_kernel "bump-nodes,js,css,slim" "esbuild-transform.wasm" "esbuild-transform-compat.wasm"
fi

cp "$ROOT/pkg/wasm/js/browser.mjs" "$OUT_DIR/browser.mjs"
cp "$ROOT/pkg/wasm/js/worker.mjs" "$OUT_DIR/worker.mjs"
cp "$ROOT/pkg/wasm/js/compat-audit.mjs" "$OUT_DIR/compat-audit.mjs"
cp "$ROOT/pkg/wasm/js/bcd-chrome-data.mjs" "$OUT_DIR/bcd-chrome-data.mjs"

ls -lh "$OUT_DIR"
