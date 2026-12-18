# esb-rs

**English** | [简体中文](./README.zh-CN.md)

**A 1:1 pure-Rust port of [esbuild](https://github.com/evanw/esbuild) — byte-for-byte compatible CLI/bundler + a 772 KiB (15.06× smaller) zero-copy browser WebAssembly compiler.**

[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](https://www.rust-lang.org/)
[![esbuild 0.28.2 parity](https://img.shields.io/badge/esbuild_parity-0.28.2_(100%25)-brightgreen.svg)](https://github.com/evanw/esbuild)
[![WASM Size](https://img.shields.io/badge/esbuild--js.wasm-772_KiB_(15.06x_smaller)-blue.svg)](pkg/wasm/README.md)
[![Chrome 80+ Compat](https://img.shields.io/badge/browser-Chrome_80%2B_dual--track-teal.svg)](pkg/wasm/README.md)

`esb-rs` is a complete, from-scratch Rust port of `esbuild` (pinned to upstream commit `f6058f8364fe7ab91ca57a83e02577ed74c9cae4`, v0.28.2) — **not** a Go/Cgo FFI wrapper. Every Go package (`29 / 29`, `96,251 / 96,251` non-test Go lines) is ported with strict byte-for-byte output & diagnostic parity, zero garbage collection pauses, pure-Rust HTTPS serving (`rustls`), and a modular browser WebAssembly kernel engineered for instant cold start and Chrome 80+ progressive enhancement.

---

## Highlights

- **100% Upstream Parity (`0.28.2`)**: All 29 Go packages (`js_lexer`, `js_parser`, `js_printer`, `css_lexer`, `css_parser`, `css_printer`, `resolver`, `graph`, `bundler`, `linker`, `sourcemap`, `renamer`, `pkg/api`, `pkg/cli`, `cmd/esbuild`, etc.) ported with SHA-256-verified identical JS/CSS/sourcemap output.
- **Faster Native CLI (`1.26× – 1.61×` vs Go `0.28.2`)**: Smaller native binary (`7.8 MB` vs `14 MB`), optional `mimalloc` allocator, single-owner bump-allocated AST (`internal/arena` with Miri-verified `Frozen<T>`), zero GC overhead.
- **Ultra-Slim Modular Browser WASM (`15.06×` smaller than Go `esbuild.wasm`)**:
  - Core JS/JSX/TS/TSX kernel `esbuild-js.wasm`: **`790,851 B` (`772.3 KiB`) raw / `339,972 B` (`332.0 KiB`) gzip-9 / `277,348 B` (`270.8 KiB`) brotli-11** vs Go `esbuild.wasm` **`11,907,565 B` (`11.36 MiB`) raw / `3.01 MiB` gzip-9**.
  - Lazy-loaded CSS kernel `esbuild-css.wasm`: **`366,871 B` (`358.3 KiB`) raw / `172,638 B` (`168.6 KiB`) gzip-9** — only fetched when CSS is actually compiled.
  - **`4.0× – 19.2×` faster** than Go `esbuild-wasm` in V8 and **`10.9×` faster** `WebAssembly.compile()` cold start.
- **Chrome 80+ Dual-Track Progressive Enhancement**:
  - Modern browsers (Chrome 96+ / Safari 16.4+ / Firefox 89+): automatically use `+simd128` builds (`esbuild-js.wasm`, `esbuild-css.wasm`).
  - Legacy browsers (Chrome 80–95): synchronous `0 ms` `WebAssembly.validate()` micro-probe automatically falls back to strict bytecode-gated compat builds (`esbuild-js-compat.wasm`, `esbuild-css-compat.wasm`, zero `simd`/`multivalue`/`reference-types` instructions).
- **Exact Go Byte Semantics**: Source contents, file paths, symbol names, CSS identifiers, and mangle caches operate on raw bytes (`&[u8]` / `Vec<u8>`) so lone UTF-16 surrogates and invalid UTF-8 match Go byte-for-byte. Go `regexp/syntax` (Unicode 15.0.0) is ported in `internal/go_regexp` and lowered to `regex-automata`.

---

## Performance Benchmarks

All measurements below were collected on the **same machine** with **identical inputs**, explicit warmups, and **SHA-256 output verification** against Go `esbuild`.

### Test Environment & Methodology

| Item | Specification |
|---|---|
| **Hardware** | Apple M2 Max (12-core CPU, 32 GiB unified memory) |
| **OS** | macOS 26.2 (`darwin/arm64`) |
| **Rust Toolchain** | `rustc 1.89.0 (29483883e 2025-08-04)` / `rustc 1.89.0-nightly (e703dff8f 2025-06-11)` (for WASM `build-std`) |
| **Go Toolchain** | `go 1.26.1 darwin/arm64` |
| **JS / WASM Runtime** | Node.js `v22.22.0` (V8), Binaryen `wasm-opt 134`, Chrome (macOS arm64) |
| **Native Reference** | `reference/esbuild` pinned commit `f6058f8364fe7ab91ca57a83e02577ed74c9cae4` (`v0.28.2`), built with `go build ./cmd/esbuild` |
| **WASM Reference** | Official npm `esbuild-wasm` `v0.24.2` (`esbuild.wasm`, `11,907,565 B`) |
| **Rust Native Build** | `cargo build --release -p esbuild_cmd --features mimalloc` (`7.8 MB` binary vs Go `14 MB`) |
| **Rust WASM Build** | `WASM_MODE=tiny tools/build_wasm.sh` (`bump-nodes,js,slim` + `bump-nodes,css,slim`) |
| **Large Input Corpus** | `typescript@5.4.5/lib/typescript.js` (`9,141,067 B` / `8.72 MiB`, `75,478` symbols, `1.25M` tokens) |
| **Real App Inputs** | Real React TSX page (`13,980 B`, `target: chrome80`, inline sourcemap, `define`) & CSS (`1,269 B`, `target: chrome80`) |

---

### 1. Native CLI End-to-End Benchmarks (`esb-rs` 0.28.2 vs Go `esbuild` 0.28.2)

End-to-end wall-clock process execution time (including process spawn, file I/O, parsing, lowering, printing, and writing output to disk) on `typescript.js` (`9,141,067 B`). **3 warmups + 15 measured runs** per case:

| Benchmark Case | Go `0.28.2` Median (Best) | `esb-rs` `0.28.2` Median (Best) | Speedup (Median) | Output Size | SHA-256 Parity |
|---|---:|---:|---:|---:|:---:|
| `transform` (default) | `302.27 ms` (`294.03 ms`) | **`214.85 ms`** (`208.78 ms`) | **`1.41×`** | `8,815,956 B` | ✅ 100% identical |
| `transform --minify` | `282.37 ms` (`276.99 ms`) | **`197.57 ms`** (`194.70 ms`) | **`1.43×`** | `3,420,198 B` | ✅ 100% identical |
| `transform --minify --sourcemap` | `434.14 ms` (`426.00 ms`) | **`269.81 ms`** (`257.01 ms`) | **`1.61×`** | `3,420,230 B` + `14,152,587 B` `.map` | ✅ 100% identical (JS & `.map`) |
| `transform --target=es2017` | `296.69 ms` (`285.94 ms`) | **`210.17 ms`** (`205.33 ms`) | **`1.41×`** | `8,831,967 B` | ✅ 100% identical |
| `bundle --platform=node --minify` | `284.90 ms` (`270.61 ms`) | **`226.88 ms`** (`211.33 ms`) | **`1.26×`** | `3,392,189 B` | ✅ 100% identical |

> Native binary size (arm64 macOS): Go `esbuild` **`14 MB`** vs `esb-rs` **`7.8 MB`** (**`1.79×` smaller**).

---

### 2. In-Process Subsystem Microbenchmarks (`typescript.js`, 9.14 MB)

Measured via `tools/run_bench.sh` (30 runs, identical token/AST checksums between Go and Rust):

| Subsystem Benchmark | Go 1.26.1 (Best / Median) | `esb-rs` Rust 1.89 (Best / Median) | Speedup (Median) |
|---|---:|---:|---:|
| `js_lexer` (`1.25M` tokens) | `37–40 ms` (best) | **`29–30 ms`** (best) | **`~1.30×`** |
| `js_parser` default (`bump-nodes` vs Go `--no-gc`) | `160.7 / 168.1 ms` | **`145.5 / 150.5 ms`** | **`1.12×`** |
| `js_parser` `minify_syntax` (`bump-nodes` vs Go `--no-gc`) | `177.4 / 192.3 ms` | **`159.6 / 170.3 ms`** | **`1.13×`** |
| `js_parser` `es2017` lowering (`bump-nodes` vs Go `--no-gc`) | `162.2 / 169.0 ms` | **`147.5 / 156.5 ms`** | **`1.08×`** |
| `js_printer` default (`8.82 MB` out) | `41.1 / 46.0 ms` | **`36.9 / 38.4 ms`** | **`1.20×`** |
| `js_printer` minify whitespace (`6.41 MB` out) | `28.3 / 30.8 ms` | **`25.3 / 25.9 ms`** | **`1.19×`** |
| `js_printer` minify + sourcemap (`6.41 MB` + `3.93 MB` map) | `82.0 / 85.0 ms` | **`70.5 / 73.0 ms`** | **`1.16×`** |
| `go_regexp` 100k inputs (plugin / `sideEffects` glob / mangle) | `7.51 / 91.69 / 3.70 ms` | **`2.21 / 4.96 / 1.68 ms`** | **`3.4× / 18.5× / 2.2×`** |

---

### 3. WebAssembly Binary Size & Cold Compilation (`WebAssembly.compile`)

Exact byte counts (Raw, `gzip -9`, `brotli -q 11`) and cold `WebAssembly.compile()` latency (**15 runs**, fresh copied buffer per run in Node v22.22.0 V8):

| WASM Artifact | Raw Size (vs Go) | Gzip-9 Size (vs Go) | Brotli-11 Size (vs Go) | `WebAssembly.compile` Median (Best / p95) | Compile Speedup |
|---|---:|---:|---:|---:|---:|
| Go `esbuild.wasm` (`0.24.2`) | `11,907,565 B` (`11.36 MiB`, `1.00×`) | `3,157,795 B` (`3.01 MiB`, `1.00×`) | `2,270,752 B` (`2.17 MiB`, `1.00×`) | `12.210 ms` (`10.496 / 26.781 ms`) | `1.00×` |
| **`esbuild-js.wasm`** (Modern SIMD128, `tiny`) | **`790,851 B` (`772.3 KiB`, `15.06×`)** | **`339,972 B` (`332.0 KiB`, `9.29×`)** | **`277,348 B` (`270.8 KiB`, `8.19×`)** | **`1.122 ms`** (`0.986 / 2.855 ms`) | **`10.88×`** |
| **`esbuild-js-compat.wasm`** (Chrome 80+, `tiny`) | **`806,323 B` (`787.4 KiB`, `14.77×`)** | **`346,383 B` (`338.3 KiB`, `9.12×`)** | **`281,051 B` (`274.5 KiB`, `8.08×`)** | **`1.111 ms`** (`1.012 / 2.511 ms`) | **`10.99×`** |
| **`esbuild-css.wasm`** (Lazy CSS, `tiny`) | **`366,871 B` (`358.3 KiB`, `32.46×`)** | **`172,638 B` (`168.6 KiB`, `18.29×`)** | **`137,895 B` (`134.7 KiB`, `16.47×`)** | **`0.558 ms`** (`0.514 / 1.983 ms`) | **`21.88×`** |
| **`esbuild-css-compat.wasm`** (Lazy Chrome 80+) | **`368,916 B` (`360.3 KiB`, `32.28×`)** | **`174,113 B` (`170.0 KiB`, `18.14×`)** | **`138,615 B` (`135.4 KiB`, `16.38×`)** | — | — |

---

### 4. WebAssembly Same-V8-Engine Transform Benchmark (Single-Threaded, Direct WASM)

Controlled head-to-head comparison inside the **same Node.js v22.22.0 V8 engine** (`worker: false` to eliminate IPC jitter). Small files: **8 warmups + 50 measured runs**; `typescript.js` (9.14 MB): **1 warmup + 7 measured runs**.

| Workload | Go `esbuild-wasm` `0.24.2` Median (Best / p95) | `esb-rs` Modern `tiny` (`772 KiB`) Median (Best / p95) | `esb-rs` Compat Chrome 80+ (`787 KiB`) Median (Best / p95) | Speedup (Modern / Compat) |
|---|---:|---:|---:|---:|
| **React TSX** (`13,980 B`, `chrome80`, inline sourcemap, `define`) | `8.776 ms` (`5.527 / 14.007 ms`) | **`1.212 ms`** (`1.025 / 2.611 ms`) | **`1.185 ms`** (`1.065 / 2.387 ms`) | **`7.24×`** / **`7.41×`** |
| **CSS** (`1,269 B`, `chrome80`, 100% SHA-256 identical) | `2.727 ms` (`1.290 / 6.095 ms`) | **`0.145 ms`** (`0.117 / 0.203 ms`) | **`0.142 ms`** (`0.117 / 0.214 ms`) | **`18.81×`** / **`19.20×`** |
| **`typescript.js` default** (`9,141,067 B`, `esnext`) | `1,698.81 ms` (`1,646.21 / 1,732.49 ms`) | **`421.07 ms`** (`419.31 / 423.95 ms`) | **`421.17 ms`** (`416.91 / 427.14 ms`) | **`4.03×`** / **`4.03×`** |
| **`typescript.js` `--minify`** (`9,141,067 B`, `esnext`) | `1,476.93 ms` (`1,400.92 / 1,663.90 ms`) | **`370.27 ms`** (`366.95 / 373.93 ms`) | **`370.64 ms`** (`367.65 / 376.99 ms`) | **`3.99×`** / **`3.98×`** |

> **Version & Parity Note**: Modern SIMD128 and Chrome 80+ Compat WASM builds produce **100% byte-for-byte identical outputs** across every single workload (`SHA-256` identical). CSS output (`1,199 B`, SHA-256 `948fe73a941c4838`) is 100% byte-identical to Go `esbuild-wasm 0.24.2`; tiny byte-count deltas on JS/TSX against npm `esbuild-wasm 0.24.2` (`8,815,956 B` vs `8,815,952 B`) reflect upstream esbuild `0.24.2` → `0.28.2` changes (as verified in Section 1, `esb-rs` matches Go `0.28.2` 100% byte-for-byte).

---

### 5. Real Chrome Browser Live A/B Benchmark (Worker Pool + Network + Cold Boot)

Measured live inside real Chrome (`localhost:3000` with `gzip`, `target: chrome80`, 20-round medians + 16× concurrent TSX batch comparing `esb-rs` 4-Worker pool vs Go `esbuild-wasm` single-Worker):

| Metric | Go `esbuild-wasm` (`11.36 MiB`) | `esb-rs` `tiny` (`772.3 KiB` + lazy `358.3 KiB` CSS) | Advantage |
|---|---:|---:|---:|
| **Raw WASM Size (First Load)** | `11.36 MiB` | **`772.3 KiB`** | **`15.06×` smaller** |
| **Gzip Transfer Size (First Load)** | `3.01 MiB` | **`332.0 KiB`** | **`9.29×` smaller** |
| **Cold Boot (`fetch no-store` + `WebAssembly.compile`)** | `37.9 ms` (`7.9 ms` compile) | **`8.5 ms`** (`0.9 ms` compile) | **`4.46×` faster** (`8.8×` compile) |
| **Real Page Compile (TSX 12.9 KB + CSS 1.2 KB, 20-run median)** | `10.35 ms` (`8.35 + 2.00 ms`) | **`2.40 ms`** (`2.05 + 0.35 ms`) | **`4.31×` faster** (`4.07×` TSX / `5.71×` CSS) |
| **16× Concurrent TSX Batch** | `103.7 ms` (1 Worker) | **`9.4 ms`** (4-Worker pool) | **`11.03×` faster** |

> **Size vs. Throughput Trade-Off (`WASM_MODE`)**: `WASM_MODE=tiny` (default) uses global `opt-level="z"` + `wasm-opt -Oz` to cut binary size to `772 KiB` and cold start to `8.5 ms` at the cost of ~25%–30% peak CPU throughput compared to `WASM_MODE=fast` (`opt-level=3` hot crates + `wasm-opt -O3`, ~`1.1–1.7 MiB`, `~310 ms` on 9.14 MB `typescript.js`, `~5.8 ms` 16× batch). You can switch presets with a single environment variable — see [`pkg/wasm/README.md`](pkg/wasm/README.md).

---

## Correctness & Verification

Correctness is enforced through both **ported upstream Go test suites** and **automated Go oracle differential testing** (thousands of generated edge cases including invalid UTF-8, lone UTF-16 surrogates, boundary numbers, and platform path rules):

- **Port Coverage**: `29 / 29` Go packages (`96,251 / 96,251` non-test Go lines, 100.0%).
- **Bundler & Linker**: All 14 upstream `bundler_tests` files (`1,072` Go tests / `2,140` Unix + Windows MockFS subtests / `954` pinned Go snapshots / `1,904` byte-for-byte checks) passing in both heap-node and `bump-nodes` arena modes, plus `7,657` bundler and `6,286` linker Go oracle cases.
- **JS / TS / CSS Parsers & Printers**: `224` upstream `js_parser` tests (`9,363` assertions) + `123k+` Go oracle cases; `2,791` `css_parser_test.go` cases; `289` `css_printer_test.go` cases; `62` `runtime_test.go` feature configs.
- **Resolver, API, CLI & Service**: `10,344` resolver oracle cases (including Yarn PnP `.pnp.cjs`/`.pnp.js`), `3,325` API + `1,620` HTTP serve comparison cases, `5,125` CLI oracle cases, `612,493` `go_regexp` match checks, plus upstream black-box Node `decorator-tests`, `end-to-end-tests`, `plugin-tests`, and `js-api-tests`.
- **Memory Safety & Quality Gates**: `#![forbid(unsafe_code)]` across `bundler`, `pkg/api`, `pkg/cli`, `cmd/esbuild`; Miri-verified `internal/arena::Frozen<T>`; warning-free `cargo clippy --workspace --all-targets -- -D warnings`.

---

## Quick Start

### 1. Build & Run Native CLI

```sh
# Release build (with mimalloc allocator for maximum throughput)
cargo build --release -p esbuild_cmd --features mimalloc

# Drop-in compatible CLI
./target/release/esbuild src/index.tsx --bundle --minify --sourcemap --outfile=dist/out.js
```

### 2. Build Browser WebAssembly Kernels (`pkg/wasm`)

Requires Rust nightly + `rust-src` + `wasm32-unknown-unknown` target + Binaryen `wasm-opt`:

```sh
rustup toolchain install nightly --component rust-src
rustup target add wasm32-unknown-unknown --toolchain nightly

# Default: tiny preset (772 KiB esbuild-js.wasm + 358 KiB lazy esbuild-css.wasm + Chrome 80+ compat twins)
tools/build_wasm.sh dist/wasm

# Optional presets (see pkg/wasm/README.md for full crate-level tuning guide)
WASM_MODE=balanced tools/build_wasm.sh dist/wasm   # esbuild_js_lexer at -O3 + wasm-opt -Os
WASM_MODE=fast tools/build_wasm.sh dist/wasm       # All hot crates at -O3 + wasm-opt -O3
WASM_UNIFIED=1 tools/build_wasm.sh dist/wasm       # Also emit combined esbuild-transform.wasm
```

### 3. Use the Browser SDK (`browser.mjs`)

```js
import { initialize, transform, transformBatch } from "./dist/wasm/browser.mjs";

await initialize({
  wasmURL: "./dist/wasm/esbuild-js.wasm",
  wasmCompatURL: "./dist/wasm/esbuild-js-compat.wasm",           // Auto-selected on Chrome 80–95
  cssWasmURL: "./dist/wasm/esbuild-css.wasm",                    // Lazy-loaded on first CSS transform
  cssWasmCompatURL: "./dist/wasm/esbuild-css-compat.wasm",
  worker: true,
  workers: "auto",                                               // Multi-worker pool for parallel builds
});

const js = await transform(tsxSource, {
  loader: "tsx",
  target: "chrome80",
  format: "esm",
  sourcemap: "inline",
  sourcefile: "/pages/app/index.tsx",
});

const css = await transform(cssSource, {
  loader: "css",
  target: "chrome80",
});
```

---

## Repository Structure

```text
├── cmd/esbuild          # Native CLI & stdio service protocol binary
├── pkg/
│   ├── api              # Public Build/Transform/Context/Watch/Serve API (pure-Rust rustls HTTPS)
│   ├── cli              # CLI flag parser & runner
│   └── wasm             # Zero-copy browser WASM transform kernel, browser.mjs / worker.mjs & tuning docs
├── internal/            # 1:1 Rust crates mirroring upstream esbuild's internal/* packages
│   ├── arena            # Single-owner AST arena (heap or bump-nodes) + Miri-verified Frozen<T>
│   ├── go_std           # Exact Go stdlib semantics (UTF-8, %q, base64, casefold, strconv)
│   ├── go_regexp        # Go 1.26.1 regexp/syntax parser lowered to regex-automata
│   ├── go_url           # Go net/url semantics
│   ├── js_lexer / js_ast / js_parser / js_printer
│   ├── css_lexer / css_ast / css_parser / css_printer
│   ├── fs / cache / resolver / graph / bundler / linker / sourcemap / renamer / compat / ...
├── tools/               # Code generators, Go differential oracles, benchmarks & build_wasm.sh
└── reference/esbuild    # Pinned Go reference checkout (read-only)
```

---

## Testing & Reproducing Benchmarks

```sh
# Workspace tests (default & arena bump-nodes mode)
cargo test --workspace
cargo test --workspace --features esbuild_arena/bump-nodes

# Lint & WASM target checks (must be 0 warnings)
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p esbuild_wasm --target wasm32-unknown-unknown --no-default-features --features bump-nodes,js,slim -- -D warnings
cargo clippy -p esbuild_wasm --target wasm32-unknown-unknown --no-default-features --features bump-nodes,css,slim -- -D warnings

# Download benchmark corpus and run Go vs Rust subsystem benchmarks
mkdir -p bench/data
curl -L -o bench/data/typescript.js https://unpkg.com/typescript@5.4.5/lib/typescript.js
tools/run_bench.sh js_lexer bench/data/typescript.js
tools/run_bench.sh js_parser bench/data/typescript.js
tools/run_bench.sh js_printer bench/data/typescript.js
```

---

## Documentation & License

- **WASM Size / Speed Tuning Guide**: [`pkg/wasm/README.md`](pkg/wasm/README.md)
- **Architecture & Porting Conventions**: [`AGENTS.md`](AGENTS.md)
- Upstream `esbuild` is licensed under the MIT License (Copyright Evan Wallace).
