# esb-rs

**English** | [简体中文](./README.zh-CN.md)

A 1:1 pure-Rust port of [esbuild](https://github.com/evanw/esbuild) (`v0.28.2`) — drop-in native CLI/bundler + a **772 KiB** browser WebAssembly compiler.

[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](https://www.rust-lang.org/)
[![esbuild 0.28.2](https://img.shields.io/badge/esbuild_parity-0.28.2-brightgreen.svg)](https://github.com/evanw/esbuild)
[![WASM Size](https://img.shields.io/badge/esbuild--js.wasm-772_KiB_(15.1x_smaller)-blue.svg)](pkg/wasm/README.md)
[![Live Playground](https://img.shields.io/badge/Live_Playground-GitHub_Pages-ea580c.svg)](https://maydisease.github.io/esb-rs/)

> **Live Demo**: Try the interactive browser React TSX / CSS Playground powered by the 772 KiB WASM kernel at **[maydisease.github.io/esb-rs](https://maydisease.github.io/esb-rs/)**.

---

## At a Glance

| Metric | Go `esbuild` | `esb-rs` | Delta |
|---|---:|---:|---|
| **Native CLI** (`typescript.js` 9.14 MB, `--minify --sourcemap`) | `434.1 ms` | **`269.8 ms`** | **`1.61×` faster** (SHA-256 identical) |
| **Native Binary Size** (`darwin/arm64`) | `14.0 MB` | **`7.8 MB`** | **`1.79×` smaller** |
| **Browser WASM Size** (Raw / Gzip-9) | `11.36 MiB` / `3.01 MiB` | **`772 KiB`** / **`332 KiB`** | **`15.06×`** / **`9.29×` smaller** |
| **WASM Cold Compile** (`WebAssembly.compile`) | `12.21 ms` | **`1.12 ms`** | **`10.88×` faster** |
| **WASM Transform** (V8, React TSX / CSS / 9.14 MB JS) | `8.78` / `2.73` / `1699 ms` | **`1.21`** / **`0.15`** / **`421 ms`** | **`7.2×`** / **`18.8×`** / **`4.0×` faster** |

### Why `esb-rs`?

- **Pure Rust, 100% ported** — All `29 / 29` Go packages (`96,251` lines), zero Go/Cgo FFI, zero GC pauses, `#![forbid(unsafe_code)]` in bundler/API/CLI.
- **Byte-for-byte compatible** — Raw-byte paths/symbols (preserves lone UTF-16 surrogates & invalid UTF-8), exact Go `regexp/syntax` port, pure-Rust `rustls` HTTPS serve.
- **Modular Browser WASM** — Core JS/TS/JSX/TSX kernel (`772 KiB`) + lazy CSS kernel (`358 KiB`), with `WASM_MODE=tiny|balanced|fast` presets.
- **Chrome 80+ Dual-Track** — SIMD128 build for Chrome 96+, automatic `0 ms` fallback to bytecode-gated compat build for Chrome 80–95.

---

## Quick Start

### Native CLI

```sh
cargo build --release -p esbuild_cmd --features mimalloc
./target/release/esbuild src/index.tsx --bundle --minify --sourcemap --outfile=dist/out.js
```

### Browser WebAssembly

```sh
# Build modular WASM kernels (default: tiny = 772 KiB JS + 358 KiB lazy CSS + Chrome 80+ compat twins)
tools/build_wasm.sh dist/wasm

# Optional presets: balanced | fast (see pkg/wasm/README.md)
WASM_MODE=fast tools/build_wasm.sh dist/wasm
```

```js
import { initialize, transform } from "./dist/wasm/browser.mjs";

await initialize({
  wasmURL: "./dist/wasm/esbuild-js.wasm",
  wasmCompatURL: "./dist/wasm/esbuild-js-compat.wasm",
  cssWasmURL: "./dist/wasm/esbuild-css.wasm",       // lazy-loaded on first CSS call
  cssWasmCompatURL: "./dist/wasm/esbuild-css-compat.wasm",
  worker: true,
  workers: "auto",
  // Optional compile-time AST importMap rewrite → Chrome 61+/80+ native URL-ESM (no runtime importmap/shim)
  importMap: { react: "/vendor/react.mjs", "<runtime>": "/vendor/runtime.mjs" },
});

const { code } = await transform(tsxSource, { loader: "tsx", target: "chrome80", sourcemap: "inline" });
```

---

## Benchmarks

> **Environment**: Apple M2 Max (12 cores, 32 GiB), macOS 26.2, Rust `1.89.0` (`mimalloc`), Go `1.26.1`, Node `v22.22.0` (V8), `wasm-opt 134`. All times are **medians** after warmup.

### 1. Native CLI (`typescript.js`, 9.14 MB, 15 runs)

End-to-end wall-clock time comparing `esb-rs 0.28.2` against upstream Go `esbuild 0.28.2` (same commit `f6058f83`).

| Task | Go `0.28.2` | `esb-rs` `0.28.2` | Speedup | Output Parity |
|---|---:|---:|---:|:---:|
| `transform` | `302.27 ms` | **`214.85 ms`** | **`1.41×`** | ✅ SHA-256 identical |
| `transform --minify` | `282.37 ms` | **`197.57 ms`** | **`1.43×`** | ✅ SHA-256 identical |
| `transform --minify --sourcemap` | `434.14 ms` | **`269.81 ms`** | **`1.61×`** | ✅ JS & 13.5 MiB `.map` identical |
| `transform --target=es2017` | `296.69 ms` | **`210.17 ms`** | **`1.41×`** | ✅ SHA-256 identical |
| `bundle --platform=node --minify` | `284.90 ms` | **`226.88 ms`** | **`1.26×`** | ✅ SHA-256 identical |

### 2. WebAssembly Binary Size & Cold Compile (15 runs)

| Artifact | Raw | Gzip-9 | Brotli-11 | `WebAssembly.compile` | vs Go (Raw) |
|---|---:|---:|---:|---:|---:|
| Go `esbuild.wasm` (`0.24.2`) | `11.36 MiB` | `3.01 MiB` | `2.17 MiB` | `12.21 ms` | `1.00×` |
| **`esbuild-js.wasm`** (Modern SIMD128) | **`772.3 KiB`** | **`332.0 KiB`** | **`270.8 KiB`** | **`1.12 ms`** | **`15.06×` smaller** |
| **`esbuild-js-compat.wasm`** (Chrome 80+) | **`787.4 KiB`** | **`338.3 KiB`** | **`274.5 KiB`** | **`1.11 ms`** | **`14.77×` smaller** |
| **`esbuild-css.wasm`** (Lazy CSS) | **`358.3 KiB`** | **`168.6 KiB`** | **`134.7 KiB`** | **`0.56 ms`** | **`32.46×` smaller** |

### 3. WebAssembly Speed — Same V8 Engine & Real Chrome

| Workload | Runtime | Go `esbuild-wasm` | `esb-rs` (`tiny`) | Speedup |
|---|---|---:|---:|---:|
| React TSX (`14.0 KB`, `chrome80`, inline sourcemap) | Node V8 (50 runs) | `8.78 ms` | **`1.21 ms`** | **`7.24×`** |
| CSS (`1.3 KB`, `chrome80`, SHA-256 identical) | Node V8 (50 runs) | `2.73 ms` | **`0.15 ms`** | **`18.81×`** |
| `typescript.js` (`9.14 MB`, default) | Node V8 (7 runs) | `1,698.8 ms` | **`421.1 ms`** | **`4.03×`** |
| `typescript.js` (`9.14 MB`, `--minify`) | Node V8 (7 runs) | `1,476.9 ms` | **`370.3 ms`** | **`3.99×`** |
| Cold Boot (`fetch no-store` + `compile`) | Chrome Live | `37.9 ms` | **`8.5 ms`** | **`4.46×`** |
| Page Compile (TSX + CSS, 20 runs) | Chrome Live | `10.35 ms` | **`2.40 ms`** | **`4.31×`** |
| 16× Concurrent TSX (4-Worker pool vs 1 Worker) | Chrome Live | `103.7 ms` | **`9.4 ms`** | **`11.03×`** |

> **Size vs. Speed Note**: `WASM_MODE=tiny` optimizes aggressively for size (`-Oz`), trading ~25%–30% peak throughput for a `2.2×` smaller binary and `2.7×` faster cold start compared to `WASM_MODE=fast` (`-O3`, `~310 ms` on 9.14 MB JS). See [`pkg/wasm/README.md`](pkg/wasm/README.md) to tune per crate.

### 4. Low-Power ARM Verification — Raspberry Pi 5 (`aarch64` Linux & Chromium 126)

> **Environment**: Raspberry Pi 5 Model B Rev 1.0 (4× ARM Cortex-A76 @ 2.4 GHz, 8 GiB RAM), Debian 12 `aarch64`, Chromium `126.0.6478.164`. Static Linux ARM64 binaries: `esb-rs` **`6.61 MiB`** (`musl` + `mimalloc` + `bump-nodes`) vs Go `0.28.2` **`9.81 MiB`** (**32.6% smaller**).

#### Native ARM64 CLI (15 interleaved runs, median)

| Workload | Go `0.28.2` | `esb-rs` `0.28.2` | Speedup | Output Parity |
|---|---:|---:|---:|:---:|
| `typescript.js` (9.14 MB) default | `1,361.0 ms` | **`961.4 ms`** | **`1.42×`** | SHA-256 identical |
| `typescript.js` (9.14 MB) `--minify` | `1,121.3 ms` | **`778.4 ms`** | **`1.44×`** | SHA-256 identical |
| `typescript.js` `--minify --sourcemap` | `1,743.4 ms` | **`1,060.8 ms`** | **`1.64×`** | SHA-256 identical |
| 50 files (`40 TSX + 10 CSS`, `2.09 MiB`, `chrome80`) | `185.2 ms` | **`161.2 ms`** | **`1.15×`** | SHA-256 identical |
| 50 files (`40 TSX + 10 CSS`, `2.09 MiB`, `--minify`) | `181.1 ms` | **`145.5 ms`** | **`1.24×`** | SHA-256 identical |

#### Real Chromium 126 Browser WASM on Raspberry Pi 5

| Workload (Chromium 126 V8 · ARM Cortex-A76) | Go `esbuild-wasm` (1W) | `esb-rs` (1W) | `esb-rs` (4W Pool) | vs Go |
|---|---:|---:|---:|---:|
| WASM Cold Init (`initialize()`) | `107.2 ms` | **`31.8 ms`** | — | **`3.37×`** |
| Single TSX (`mod-001.tsx`, `47.9 KiB`, 10-run median) | `168.3 ms` | **`27.4 ms`** | — | **`6.14×`** |
| `typescript.js` (`9.14 MB`, 5-run median) | `7,232.8 ms` | **`1,876.9 ms`** | — | **`3.85×`** |
| **50-File Project (`2.09 MiB`, 40 TSX + 10 CSS, 5-run median)** | `1,998.2 ms` | **`606.7 ms`** (`3.29×`) | **`222.8 ms`** | **`8.97×`** |

> Even on a constrained 4-core ARM SBC, `esb-rs` WASM with a 4-Worker pool compiles 50 real-world TSX/CSS modules (`2.09 MiB`) in **`222.8 ms`** — nearly **`9×` faster** than Go `esbuild-wasm` (`1.99 s`) and within `1.38×` of the native ARM64 CLI (`161.2 ms`).

<details>
<summary><strong>Detailed Stats, Exact Bytes &amp; In-Process Subsystem Microbenchmarks</strong></summary>

#### Exact WASM Byte Counts

- `esbuild.wasm` (Go `0.24.2`): `11,907,565 B` raw | `3,157,795 B` gzip-9 | `2,270,752 B` brotli-11
- `esbuild-js.wasm` (`tiny`): `790,851 B` raw | `339,972 B` gzip-9 | `277,348 B` brotli-11
- `esbuild-js-compat.wasm` (`tiny`): `806,323 B` raw | `346,383 B` gzip-9 | `281,051 B` brotli-11
- `esbuild-css.wasm` (`tiny`): `366,871 B` raw | `172,638 B` gzip-9 | `137,895 B` brotli-11
- `esbuild-css-compat.wasm` (`tiny`): `368,916 B` raw | `174,113 B` gzip-9 | `138,615 B` brotli-11

#### Chrome 80+ Compat vs Modern WASM (Node V8)

Modern and Chrome 80+ Compat builds produce **100% SHA-256 identical outputs** with nearly identical latency (TSX `1.185 ms` vs `1.212 ms`, CSS `0.142 ms` vs `0.145 ms`, `typescript.js` `421.17 ms` vs `421.07 ms`).

#### In-Process Subsystem Benchmarks (`tools/run_bench.sh`, `typescript.js`, 30 runs)

| Subsystem | Go 1.26.1 (Median) | `esb-rs` (Median) | Speedup |
|---|---:|---:|---:|
| `js_lexer` (1.25M tokens, best) | `37–40 ms` | **`29–30 ms`** | **`~1.30×`** |
| `js_parser` default (`bump-nodes` vs Go `--no-gc`) | `168.1 ms` | **`150.5 ms`** | **`1.12×`** |
| `js_parser` `minify_syntax` | `192.3 ms` | **`170.3 ms`** | **`1.13×`** |
| `js_parser` `es2017` | `169.0 ms` | **`156.5 ms`** | **`1.08×`** |
| `js_printer` default (`8.82 MB` out) | `46.0 ms` | **`38.4 ms`** | **`1.20×`** |
| `js_printer` minify + sourcemap | `85.0 ms` | **`73.0 ms`** | **`1.16×`** |
| `go_regexp` 100k inputs (plugin / glob / mangle) | `7.51 / 91.69 / 3.70 ms` | **`2.21 / 4.96 / 1.68 ms`** | **`3.4× / 18.5× / 2.2×`** |

#### Methodology Notes

- **Parity**: Native CLI benchmarks compare against the exact pinned Go `0.28.2` commit (`f6058f8364fe7ab91ca57a83e02577ed74c9cae4`) and achieve 100% SHA-256 identical output on every case. WASM benchmarks compare against npm `esbuild-wasm 0.24.2`; CSS output is 100% SHA-256 identical, while minor JS byte deltas (`8,815,956 B` vs `8,815,952 B`) reflect upstream `0.24.2` → `0.28.2` changes.
- **Reproduce**:
  ```sh
  mkdir -p bench/data
  curl -L -o bench/data/typescript.js https://unpkg.com/typescript@5.4.5/lib/typescript.js
  tools/run_bench.sh js_lexer bench/data/typescript.js
  tools/run_bench.sh js_parser bench/data/typescript.js
  tools/run_bench.sh js_printer bench/data/typescript.js
  ```

</details>

---

## Verification & Testing

- **Upstream Go Tests**: All 14 `bundler_tests` suites (`1,072` tests / `2,140` Unix+Windows MockFS subtests / `954` Go snapshots), `js_parser` (`9,363` assertions), `css_parser` (`2,791` cases), `css_printer` (`289` cases), `runtime` (`62` configs), plus upstream Node end-to-end, plugin, decorator, and JS API suites.
- **Go Differential Oracles**: `123k+` JS parser cases, `10,344` resolver cases (incl. Yarn PnP), `7,657` bundler + `6,286` linker cases, `3,325` API + `1,620` HTTP serve cases, `5,125` CLI cases, and `612k+` `go_regexp` checks.

```sh
cargo test --workspace
cargo test --workspace --features esbuild_arena/bump-nodes
cargo clippy --workspace --all-targets -- -D warnings
```

---

## Docs & License

- [`pkg/wasm/README.md`](pkg/wasm/README.md) — WASM `WASM_MODE` presets, per-crate size/speed tuning, Chrome 80+ bytecode gate.
- [`AGENTS.md`](AGENTS.md) — Architecture decisions, arena memory model, and porting conventions.
- Upstream `esbuild` is MIT-licensed (Copyright Evan Wallace).
