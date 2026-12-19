# esb-rs

[English](./README.md) | **简体中文**

1:1 纯 Rust 移植版 [esbuild](https://github.com/evanw/esbuild)（`v0.28.2`）—— 字节级兼容的原生 CLI/打包器 + 仅 **772 KiB** 的浏览器 WebAssembly 编译内核。

[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](https://www.rust-lang.org/)
[![esbuild 0.28.2](https://img.shields.io/badge/esbuild_parity-0.28.2-brightgreen.svg)](https://github.com/evanw/esbuild)
[![WASM Size](https://img.shields.io/badge/esbuild--js.wasm-772_KiB_(15.1x_smaller)-blue.svg)](pkg/wasm/README.md)
[![在线演练场](https://img.shields.io/badge/%E5%9C%A8%E7%BA%BF%E6%BC%94%E7%BB%83%E5%9C%BA-GitHub_Pages-ea580c.svg)](https://maydisease.github.io/esb-rs/)

> **在线体验**：访问 **[maydisease.github.io/esb-rs](https://maydisease.github.io/esb-rs/)** 体验基于 772 KiB Rust WASM 驱动的浏览器端 React TSX / CSS 实时演练场与官网。

---

## 核心指标速览

| 指标 | 原版 Go `esbuild` | `esb-rs` | 对比提升 |
|---|---:|---:|---|
| **原生 CLI**（`typescript.js` 9.14 MB，`--minify --sourcemap`） | `434.1 ms` | **`269.8 ms`** | **快 `1.61×`**（SHA-256 一致） |
| **原生二进制体积**（`darwin/arm64`） | `14.0 MB` | **`7.8 MB`** | **缩小 `1.79×`** |
| **浏览器 WASM 体积**（Raw / Gzip-9） | `11.36 MiB` / `3.01 MiB` | **`772 KiB`** / **`332 KiB`** | **缩小 `15.06×`** / **`9.29×`** |
| **WASM 冷编译**（`WebAssembly.compile`） | `12.21 ms` | **`1.12 ms`** | **快 `10.88×`** |
| **WASM 编译耗时**（V8：React TSX / CSS / 9.14 MB JS） | `8.78` / `2.73` / `1699 ms` | **`1.21`** / **`0.15`** / **`421 ms`** | **快 `7.2×`** / **`18.8×`** / **`4.0×`** |

### 核心亮点

- **100% 纯 Rust 移植** —— 全部 `29 / 29` 个 Go 包（`96,251` 行代码），非 Go/Cgo 包装壳，无 GC 停顿，核心打包/API/CLI 均开启 `#![forbid(unsafe_code)]`。
- **字节级行为对齐** —— 原始字节路径与符号名（完整保留孤立 UTF-16 代理项与非法 UTF-8）、完整移植 Go `regexp/syntax`、内置纯 Rust `rustls` HTTPS 服务。
- **模块化超轻 WASM** —— 首屏仅加载 JS/TS 内核（`772 KiB`），CSS 内核（`358 KiB`）按需懒加载，内置 `WASM_MODE=tiny|balanced|fast` 三档预设。
- **Chrome 80+ 双轨兼容** —— Chrome 96+ 走 SIMD128 现代轨，Chrome 80–95 通过 0ms 微探针自动降级至严格字节码校验的兼容轨。

---

## 快速上手

### 原生 CLI

```sh
cargo build --release -p esbuild_cmd --features mimalloc
./target/release/esbuild src/index.tsx --bundle --minify --sourcemap --outfile=dist/out.js
```

### 浏览器 WebAssembly

```sh
# 构建模块化 WASM（默认 tiny 档：772 KiB JS + 358 KiB 按需 CSS + Chrome 80+ 兼容双包）
tools/build_wasm.sh dist/wasm

# 可选预设：balanced | fast（完整调优说明见 pkg/wasm/README.md）
WASM_MODE=fast tools/build_wasm.sh dist/wasm
```

```js
import { initialize, transform } from "./dist/wasm/browser.mjs";

await initialize({
  wasmURL: "./dist/wasm/esbuild-js.wasm",
  wasmCompatURL: "./dist/wasm/esbuild-js-compat.wasm",
  cssWasmURL: "./dist/wasm/esbuild-css.wasm",       // 首次编译 CSS 时按需加载
  cssWasmCompatURL: "./dist/wasm/esbuild-css-compat.wasm",
  worker: true,
  workers: "auto",
  // 可选编译期 AST importMap 重写：直接产出 Chrome 61+/80+ 原生 URL-ESM（无需运行时 importmap / shim）
  importMap: { react: "/vendor/react.mjs", "<runtime>": "/vendor/runtime.mjs" },
});

const { code } = await transform(tsxSource, { loader: "tsx", target: "chrome80", sourcemap: "inline" });
```

---

## 性能对比测试

> **测试环境**：Apple M2 Max（12 核，32 GiB）、macOS 26.2、Rust `1.89.0`（`mimalloc`）、Go `1.26.1`、Node `v22.22.0` (V8)、`wasm-opt 134`。以下时间均为预热后的**中位数**。

### 1. 原生 CLI 端到端对比（`typescript.js`，9.14 MB，15 轮）

对比同提交（`f6058f83`）构建的 `esb-rs 0.28.2` 与原版 Go `esbuild 0.28.2` 完整进程耗时：

| 测试项 | Go `0.28.2` | `esb-rs` `0.28.2` | 加速比 | 产物一致性 |
|---|---:|---:|---:|:---:|
| `transform` | `302.27 ms` | **`214.85 ms`** | **`1.41×`** | ✅ SHA-256 一致 |
| `transform --minify` | `282.37 ms` | **`197.57 ms`** | **`1.43×`** | ✅ SHA-256 一致 |
| `transform --minify --sourcemap` | `434.14 ms` | **`269.81 ms`** | **`1.61×`** | ✅ JS 与 13.5 MiB `.map` 一致 |
| `transform --target=es2017` | `296.69 ms` | **`210.17 ms`** | **`1.41×`** | ✅ SHA-256 一致 |
| `bundle --platform=node --minify` | `284.90 ms` | **`226.88 ms`** | **`1.26×`** | ✅ SHA-256 一致 |

### 2. WebAssembly 体积与冷编译（15 轮）

| 产物 | Raw 体积 | Gzip-9 | Brotli-11 | `WebAssembly.compile` | 相对 Go（Raw） |
|---|---:|---:|---:|---:|---:|
| Go `esbuild.wasm` (`0.24.2`) | `11.36 MiB` | `3.01 MiB` | `2.17 MiB` | `12.21 ms` | `1.00×` |
| **`esbuild-js.wasm`**（现代 SIMD128） | **`772.3 KiB`** | **`332.0 KiB`** | **`270.8 KiB`** | **`1.12 ms`** | **缩小 `15.06×`** |
| **`esbuild-js-compat.wasm`**（Chrome 80+） | **`787.4 KiB`** | **`338.3 KiB`** | **`274.5 KiB`** | **`1.11 ms`** | **缩小 `14.77×`** |
| **`esbuild-css.wasm`**（按需 CSS） | **`358.3 KiB`** | **`168.6 KiB`** | **`134.7 KiB`** | **`0.56 ms`** | **缩小 `32.46×`** |

### 3. WebAssembly 编译速度（同 V8 引擎 & 真实 Chrome）

| 测试场景 | 运行环境 | Go `esbuild-wasm` | `esb-rs` (`tiny`) | 加速比 |
|---|---|---:|---:|---:|
| React TSX（`14.0 KB`，`chrome80`，内联 sourcemap） | Node V8（50 轮） | `8.78 ms` | **`1.21 ms`** | **`7.24×`** |
| CSS（`1.3 KB`，`chrome80`，SHA-256 一致） | Node V8（50 轮） | `2.73 ms` | **`0.15 ms`** | **`18.81×`** |
| `typescript.js`（`9.14 MB`，默认） | Node V8（7 轮） | `1,698.8 ms` | **`421.1 ms`** | **`4.03×`** |
| `typescript.js`（`9.14 MB`，`--minify`） | Node V8（7 轮） | `1,476.9 ms` | **`370.3 ms`** | **`3.99×`** |
| 冷启动（`fetch no-store` + `compile`） | Chrome 实测 | `37.9 ms` | **`8.5 ms`** | **`4.46×`** |
| 单页真实编译（TSX + CSS，20 轮） | Chrome 实测 | `10.35 ms` | **`2.40 ms`** | **`4.31×`** |
| 16× 多文件并发（4 Worker 池 vs 单 Worker） | Chrome 实测 | `103.7 ms` | **`9.4 ms`** | **`11.03×`** |

> **体积与吞吐权衡**：默认 `WASM_MODE=tiny` 以 `-Oz` 极致压缩体积（体积缩小 `2.2×`、冷启动快 `2.7×`），相比 `WASM_MODE=fast`（`-O3`，9.14 MB JS 约 `~310 ms`）热态吞吐回落约 25%–30%。按需调整方式详见 [`pkg/wasm/README.md`](pkg/wasm/README.md)。

### 4. 低算力 ARM 实测 — 树莓派 5（`aarch64` Linux & Chromium 126）

> **测试环境**：Raspberry Pi 5 Model B Rev 1.0（4 核 ARM Cortex-A76 @ 2.4 GHz，8 GiB 内存）、Debian 12 `aarch64`、Chromium `126.0.6478.164`。Linux ARM64 静态二进制体积：`esb-rs` **`6.61 MiB`**（`musl` + `mimalloc` + `bump-nodes`） vs Go `0.28.2` **`9.81 MiB`**（**缩小 32.6%**）。

#### 原生 ARM64 CLI（15 轮交叉压测中位数）

| 测试场景 | Go `0.28.2` | `esb-rs` `0.28.2` | 加速比 | 产物一致性 |
|---|---:|---:|---:|:---:|
| `typescript.js`（9.14 MB）默认 | `1,361.0 ms` | **`961.4 ms`** | **`1.42×`** | SHA-256 一致 |
| `typescript.js`（9.14 MB）`--minify` | `1,121.3 ms` | **`778.4 ms`** | **`1.44×`** | SHA-256 一致 |
| `typescript.js` `--minify --sourcemap` | `1,743.4 ms` | **`1,060.8 ms`** | **`1.64×`** | SHA-256 一致 |
| 50 文件（`40 TSX + 10 CSS`，`2.09 MiB`，`chrome80`） | `185.2 ms` | **`161.2 ms`** | **`1.15×`** | SHA-256 一致 |
| 50 文件（`40 TSX + 10 CSS`，`2.09 MiB`，`--minify`） | `181.1 ms` | **`145.5 ms`** | **`1.24×`** | SHA-256 一致 |

#### 树莓派 5 真实 Chromium 126 浏览器 WASM 对比

| 测试场景（Chromium 126 V8 · ARM Cortex-A76） | Go `esbuild-wasm` (1W) | `esb-rs` (1W) | `esb-rs` (4W 池) | 相对 Go 加速比 |
|---|---:|---:|---:|---:|
| WASM 冷启动（`initialize()`） | `107.2 ms` | **`31.8 ms`** | — | **`3.37×`** |
| 单文件 TSX（`mod-001.tsx`，`47.9 KiB`，10 轮中位数） | `168.3 ms` | **`27.4 ms`** | — | **`6.14×`** |
| `typescript.js`（`9.14 MB`，5 轮中位数） | `7,232.8 ms` | **`1,876.9 ms`** | — | **`3.85×`** |
| **50 文件工程（`2.09 MiB`，40 TSX + 10 CSS，5 轮中位数）** | `1,998.2 ms` | **`606.7 ms`**（`3.29×`） | **`222.8 ms`** | **`8.97×`** |

> 即使在树莓派 5 这类 4 核低算力 ARM 设备浏览器中，`esb-rs` WASM 通过 4 Worker 并发池编译 50 个真实 TSX/CSS 模块（`2.09 MiB`）仅需 **`222.8 ms`**——比 Go `esbuild-wasm`（`1.99 s`）快近 **`9×`**，已非常接近同机原生 ARM64 CLI 耗时（`161.2 ms`）。

<details>
<summary><strong>展开查看：精确字节数、子系统微基准与方法论细节</strong></summary>

#### 精确 WASM 字节统计

- `esbuild.wasm`（Go `0.24.2`）：`11,907,565 B` Raw | `3,157,795 B` Gzip-9 | `2,270,752 B` Brotli-11
- `esbuild-js.wasm`（`tiny`）：`790,851 B` Raw | `339,972 B` Gzip-9 | `277,348 B` Brotli-11
- `esbuild-js-compat.wasm`（`tiny`）：`806,323 B` Raw | `346,383 B` Gzip-9 | `281,051 B` Brotli-11
- `esbuild-css.wasm`（`tiny`）：`366,871 B` Raw | `172,638 B` Gzip-9 | `137,895 B` Brotli-11
- `esbuild-css-compat.wasm`（`tiny`）：`368,916 B` Raw | `174,113 B` Gzip-9 | `138,615 B` Brotli-11

#### Chrome 80+ 兼容轨 vs 现代轨（Node V8）

现代轨与兼容轨在全部测试项上产出 **SHA-256 100% 字节级一致**，耗时基本持平（TSX `1.185 ms` vs `1.212 ms`、CSS `0.142 ms` vs `0.145 ms`、`typescript.js` `421.17 ms` vs `421.07 ms`）。

#### 进程内子系统微基准（`tools/run_bench.sh`，`typescript.js`，30 轮）

| 子系统 | Go 1.26.1（中位数） | `esb-rs`（中位数） | 加速比 |
|---|---:|---:|---:|
| `js_lexer`（125 万 token，最快） | `37–40 ms` | **`29–30 ms`** | **`~1.30×`** |
| `js_parser` 默认（`bump-nodes` vs Go `--no-gc`） | `168.1 ms` | **`150.5 ms`** | **`1.12×`** |
| `js_parser` `minify_syntax` | `192.3 ms` | **`170.3 ms`** | **`1.13×`** |
| `js_parser` `es2017` | `169.0 ms` | **`156.5 ms`** | **`1.08×`** |
| `js_printer` 默认（输出 `8.82 MB`） | `46.0 ms` | **`38.4 ms`** | **`1.20×`** |
| `js_printer` 压缩 + SourceMap | `85.0 ms` | **`73.0 ms`** | **`1.16×`** |
| `go_regexp` 10 万次匹配（plugin / glob / mangle） | `7.51 / 91.69 / 3.70 ms` | **`2.21 / 4.96 / 1.68 ms`** | **`3.4× / 18.5× / 2.2×`** |

#### 口径与复现命令

- **一致性口径**：原生 CLI 对比同版本 Go `0.28.2`（`f6058f83`），全部用例 SHA-256 100% 一致；WASM 对比 npm `esbuild-wasm 0.24.2`，CSS 输出 100% 一致，JS 微量字节差异（`8,815,956 B` vs `8,815,952 B`）来自上游 `0.24.2` → `0.28.2` 演进。
- **复现命令**：
  ```sh
  mkdir -p bench/data
  curl -L -o bench/data/typescript.js https://unpkg.com/typescript@5.4.5/lib/typescript.js
  tools/run_bench.sh js_lexer bench/data/typescript.js
  tools/run_bench.sh js_parser bench/data/typescript.js
  tools/run_bench.sh js_printer bench/data/typescript.js
  ```

</details>

---

## 测试与质量保障

- **上游 Go 测试全量移植**：14 个 `bundler_tests` 套件（`1,072` 测试 / `2,140` Unix+Windows MockFS 子测试 / `954` Go 快照）、`js_parser`（`9,363` 断言）、`css_parser`（`2,791` 用例）、`css_printer`（`289` 用例）、`runtime`（`62` 配置），以及上游 Node 端到端/插件/装饰器/JS API 套件。
- **Go Oracle 差分验证**：`12.3 万+` JS parser、`10,344` resolver（含 Yarn PnP）、`7,657` bundler + `6,286` linker、`3,325` API + `1,620` HTTP Serve、`5,125` CLI 与 `61.2 万+` `go_regexp` 校验。

```sh
cargo test --workspace
cargo test --workspace --features esbuild_arena/bump-nodes
cargo clippy --workspace --all-targets -- -D warnings
```

---

## 文档与协议

- [`pkg/wasm/README.md`](pkg/wasm/README.md) — WASM 三档预设、按 Crate 体积/速度调优与 Chrome 80+ 兼容门禁。
- [`AGENTS.md`](AGENTS.md) — 架构设计、Arena 内存模型与移植规范。
- 上游 `esbuild` 采用 MIT License（Copyright Evan Wallace）。
