# esb-rs

[English](./README.md) | **简体中文**

**1:1 纯 Rust 移植版 [esbuild](https://github.com/evanw/esbuild) —— 字节级兼容的原生 CLI/打包器 + 仅 772 KiB（比 Go 小 15.06 倍）的零拷贝浏览器 WebAssembly 编译内核。**

[![Rust 1.89+](https://img.shields.io/badge/rust-1.89%2B-orange.svg)](https://www.rust-lang.org/)
[![esbuild 0.28.2 parity](https://img.shields.io/badge/esbuild_parity-0.28.2_(100%25)-brightgreen.svg)](https://github.com/evanw/esbuild)
[![WASM Size](https://img.shields.io/badge/esbuild--js.wasm-772_KiB_(15.06x_smaller)-blue.svg)](pkg/wasm/README.md)
[![Chrome 80+ Compat](https://img.shields.io/badge/browser-Chrome_80%2B_dual--track-teal.svg)](pkg/wasm/README.md)

`esb-rs` 是对上游 `esbuild`（固定于 commit `f6058f8364fe7ab91ca57a83e02577ed74c9cae4`，`v0.28.2`）的**从零纯 Rust 完整移植**，**不是** Go/Cgo FFI 包装壳。全部 29 个 Go 包（`96,251 / 96,251` 非测试 Go 代码行，100.0%）均已完成移植，产物与诊断信息严格按字节对齐，无 GC 停顿，内置纯 Rust `rustls` HTTPS 服务，并提供面向浏览器首屏与 Chrome 80+ 渐进增强设计的模块化 WASM 编译内核。

---

## 核心特性

- **100% 上游行为对齐（`0.28.2`）**：完整移植全部 29 个 Go 包（`js_lexer`、`js_parser`、`js_printer`、`css_lexer`、`css_parser`、`css_printer`、`resolver`、`graph`、`bundler`、`linker`、`sourcemap`、`renamer`、`pkg/api`、`pkg/cli`、`cmd/esbuild` 等），JS/CSS/SourceMap 输出经 SHA-256 验证与原版 Go 100% 字节级一致。
- **更快的原生 CLI（比 Go `0.28.2` 快 `1.26× – 1.61×`）**：原生二进制体积更小（`7.8 MB` vs Go `14 MB`），支持可选 `mimalloc` 全局分配器，单所有权 bump-arena AST（`internal/arena`，`Frozen<T>` 通过 Miri 严格内存模型验证），零 GC 开销。
- **极限轻量模块化浏览器 WASM（比 Go `esbuild.wasm` 小 `15.06×`）**：
  - 核心 JS/JSX/TS/TSX 内核 `esbuild-js.wasm`：**`790,851 B`（`772.3 KiB`）Raw / `339,972 B`（`332.0 KiB`）Gzip-9 / `277,348 B`（`270.8 KiB`）Brotli-11**，对比 Go `esbuild.wasm` **`11,907,565 B`（`11.36 MiB`）Raw / `3.01 MiB` Gzip-9**。
  - 按需懒加载 CSS 内核 `esbuild-css.wasm`：**`366,871 B`（`358.3 KiB`）Raw / `172,638 B`（`168.6 KiB`）Gzip-9** —— 仅在实际编译 CSS 时才加载。
  - 在同 V8 引擎下比 Go `esbuild-wasm` 快 **`4.0× – 19.2×`**，`WebAssembly.compile()` 冷编译快 **`10.9×`**。
- **Chrome 80+ 双轨渐进增强兼容**：
  - 现代浏览器（Chrome 96+ / Safari 16.4+ / Firefox 89+）：自动加载 `+simd128` 现代轨（`esbuild-js.wasm`、`esbuild-css.wasm`）。
  - 老版本浏览器（Chrome 80–95）：运行时通过 0ms 同步 `WebAssembly.validate()` 微探针自动降级至兼容轨（`esbuild-js-compat.wasm`、`esbuild-css-compat.wasm`），构建期经严格字节码门禁校验，不含任何 `simd` / `multivalue` / `reference-types` 指令。
- **精确复现 Go 字节语义**：源码内容、文件路径、符号名、CSS 标识符与属性混淆缓存均以原始字节（`&[u8]` / `Vec<u8>`）处理，完整保留孤立 UTF-16 代理项与非法 UTF-8；`internal/go_regexp` 完整移植 Go `regexp/syntax`（Unicode 15.0.0）并降级至 `regex-automata` 线性时间匹配。

---

## 严谨性能指标测试对比

以下所有数据均在**同一台机器**、**同一份输入语料**下带明确预热轮次实测采集，并对输出产物做了 **SHA-256 字节级一致性校验**。

### 测试环境与方法论

| 项目 | 配置详情 |
|---|---|
| **硬件** | Apple M2 Max（12 核 CPU，32 GiB 统一内存） |
| **操作系统** | macOS 26.2 (`darwin/arm64`) |
| **Rust 工具链** | `rustc 1.89.0 (29483883e 2025-08-04)` / `rustc 1.89.0-nightly (e703dff8f 2025-06-11)`（用于 WASM `build-std`） |
| **Go 工具链** | `go 1.26.1 darwin/arm64` |
| **JS / WASM 运行时** | Node.js `v22.22.0` (V8)、Binaryen `wasm-opt 134`、Chrome (`macOS arm64`) |
| **原生基线** | `reference/esbuild` 固定提交 `f6058f8364fe7ab91ca57a83e02577ed74c9cae4`（`v0.28.2`），`go build ./cmd/esbuild` |
| **WASM 基线** | 官方 npm `esbuild-wasm` `v0.24.2`（`esbuild.wasm`，`11,907,565 B`） |
| **Rust 原生构建** | `cargo build --release -p esbuild_cmd --features mimalloc`（二进制体积 `7.8 MB` vs Go `14 MB`） |
| **Rust WASM 构建** | `WASM_MODE=tiny tools/build_wasm.sh`（`bump-nodes,js,slim` + `bump-nodes,css,slim`） |
| **大文件压测语料** | `typescript@5.4.5/lib/typescript.js`（`9,141,067 B` / `8.72 MiB`，`75,478` 个符号，`1.25M` 个 token） |
| **真实业务语料** | 真实 React TSX 页面（`13,980 B`，`target: chrome80`，内联 sourcemap，`define`）与 CSS（`1,269 B`，`target: chrome80`） |

---

### 1. 原生 CLI 端到端对比（`esb-rs` 0.28.2 vs 原版 Go `esbuild` 0.28.2）

完整进程级端到端耗时（包含进程启动、磁盘读写、解析、降级、打印与写出文件），输入为 `typescript.js`（`9,141,067 B`）。每组 **3 轮预热 + 15 轮实测**：

| 测试场景 | Go `0.28.2` 中位数（最快） | `esb-rs` `0.28.2` 中位数（最快） | 加速比（中位数） | 输出体积 | SHA-256 一致性 |
|---|---:|---:|---:|---:|:---:|
| `transform`（默认） | `302.27 ms` (`294.03 ms`) | **`214.85 ms`** (`208.78 ms`) | **`1.41×`** | `8,815,956 B` | ✅ 100% 字节一致 |
| `transform --minify` | `282.37 ms` (`276.99 ms`) | **`197.57 ms`** (`194.70 ms`) | **`1.43×`** | `3,420,198 B` | ✅ 100% 字节一致 |
| `transform --minify --sourcemap` | `434.14 ms` (`426.00 ms`) | **`269.81 ms`** (`257.01 ms`) | **`1.61×`** | `3,420,230 B` + `14,152,587 B` `.map` | ✅ JS 与 `.map` 均 100% 一致 |
| `transform --target=es2017` | `296.69 ms` (`285.94 ms`) | **`210.17 ms`** (`205.33 ms`) | **`1.41×`** | `8,831,967 B` | ✅ 100% 字节一致 |
| `bundle --platform=node --minify` | `284.90 ms` (`270.61 ms`) | **`226.88 ms`** (`211.33 ms`) | **`1.26×`** | `3,392,189 B` | ✅ 100% 字节一致 |

> 原生可执行文件体积（macOS arm64）：Go `esbuild` **`14 MB`** vs `esb-rs` **`7.8 MB`**（**缩小 `1.79×`**）。

---

### 2. 进程内核心子系统微基准（`typescript.js`，9.14 MB）

通过 `tools/run_bench.sh` 实测（30 轮，Go 与 Rust 输出 token 计数与校验和完全一致）：

| 子系统基准 | Go 1.26.1（最快 / 中位数） | `esb-rs` Rust 1.89（最快 / 中位数） | 加速比（中位数） |
|---|---:|---:|---:|
| `js_lexer`（`1.25M` tokens） | `37–40 ms`（最快） | **`29–30 ms`**（最快） | **`~1.30×`** |
| `js_parser` 默认（`bump-nodes` vs Go `--no-gc`） | `160.7 / 168.1 ms` | **`145.5 / 150.5 ms`** | **`1.12×`** |
| `js_parser` `minify_syntax`（`bump-nodes` vs Go `--no-gc`） | `177.4 / 192.3 ms` | **`159.6 / 170.3 ms`** | **`1.13×`** |
| `js_parser` `es2017` 降级（`bump-nodes` vs Go `--no-gc`） | `162.2 / 169.0 ms` | **`147.5 / 156.5 ms`** | **`1.08×`** |
| `js_printer` 默认（输出 `8.82 MB`） | `41.1 / 46.0 ms` | **`36.9 / 38.4 ms`** | **`1.20×`** |
| `js_printer` 压缩空白（输出 `6.41 MB`） | `28.3 / 30.8 ms` | **`25.3 / 25.9 ms`** | **`1.19×`** |
| `js_printer` 压缩 + SourceMap（`6.41 MB` + `3.93 MB` map） | `82.0 / 85.0 ms` | **`70.5 / 73.0 ms`** | **`1.16×`** |
| `go_regexp` 10 万次匹配（plugin / `sideEffects` glob / mangle） | `7.51 / 91.69 / 3.70 ms` | **`2.21 / 4.96 / 1.68 ms`** | **`3.4× / 18.5× / 2.2×`** |

---

### 3. WebAssembly 二进制体积与冷编译耗时（`WebAssembly.compile`）

精确字节统计（Raw、`gzip -9`、`brotli -q 11`）及 Node v22.22.0 V8 下冷编译耗时（每轮拷贝全新字节数组，**15 轮实测**）：

| WASM 产物 | 原始体积（相对 Go） | Gzip-9 体积（相对 Go） | Brotli-11 体积（相对 Go） | `WebAssembly.compile` 中位数（最快 / p95） | 冷编译加速 |
|---|---:|---:|---:|---:|---:|
| Go `esbuild.wasm` (`0.24.2`) | `11,907,565 B` (`11.36 MiB`, `1.00×`) | `3,157,795 B` (`3.01 MiB`, `1.00×`) | `2,270,752 B` (`2.17 MiB`, `1.00×`) | `12.210 ms` (`10.496 / 26.781 ms`) | `1.00×` |
| **`esbuild-js.wasm`**（现代 SIMD128，`tiny`） | **`790,851 B` (`772.3 KiB`, `15.06×`)** | **`339,972 B` (`332.0 KiB`, `9.29×`)** | **`277,348 B` (`270.8 KiB`, `8.19×`)** | **`1.122 ms`** (`0.986 / 2.855 ms`) | **`10.88×`** |
| **`esbuild-js-compat.wasm`**（Chrome 80+，`tiny`） | **`806,323 B` (`787.4 KiB`, `14.77×`)** | **`346,383 B` (`338.3 KiB`, `9.12×`)** | **`281,051 B` (`274.5 KiB`, `8.08×`)** | **`1.111 ms`** (`1.012 / 2.511 ms`) | **`10.99×`** |
| **`esbuild-css.wasm`**（按需 CSS，`tiny`） | **`366,871 B` (`358.3 KiB`, `32.46×`)** | **`172,638 B` (`168.6 KiB`, `18.29×`)** | **`137,895 B` (`134.7 KiB`, `16.47×`)** | **`0.558 ms`** (`0.514 / 1.983 ms`) | **`21.88×`** |
| **`esbuild-css-compat.wasm`**（按需 Chrome 80+） | **`368,916 B` (`360.3 KiB`, `32.28×`)** | **`174,113 B` (`170.0 KiB`, `18.14×`)** | **`138,615 B` (`135.4 KiB`, `16.38×`)** | — | — |

---

### 4. WebAssembly 同 V8 引擎直接编译对比（单线程零 IPC 噪声）

在**同一个 Node.js v22.22.0 V8 进程**内直接对比（`worker: false` 排除线程通信干扰）。小文件：**8 轮预热 + 50 轮实测**；`typescript.js`（9.14 MB）：**1 轮预热 + 7 轮实测**。

| 测试负载 | Go `esbuild-wasm` `0.24.2` 中位数（最快 / p95） | `esb-rs` 现代轨 `tiny` (`772 KiB`) 中位数（最快 / p95） | `esb-rs` Chrome 80+ 兼容轨 (`787 KiB`) 中位数（最快 / p95） | 加速比（现代 / 兼容） |
|---|---:|---:|---:|---:|
| **React TSX**（`13,980 B`，`chrome80`，内联 sourcemap，`define`） | `8.776 ms` (`5.527 / 14.007 ms`) | **`1.212 ms`** (`1.025 / 2.611 ms`) | **`1.185 ms`** (`1.065 / 2.387 ms`) | **`7.24×`** / **`7.41×`** |
| **CSS**（`1,269 B`，`chrome80`，SHA-256 100% 一致） | `2.727 ms` (`1.290 / 6.095 ms`) | **`0.145 ms`** (`0.117 / 0.203 ms`) | **`0.142 ms`** (`0.117 / 0.214 ms`) | **`18.81×`** / **`19.20×`** |
| **`typescript.js` 默认**（`9,141,067 B`，`esnext`） | `1,698.81 ms` (`1,646.21 / 1,732.49 ms`) | **`421.07 ms`** (`419.31 / 423.95 ms`) | **`421.17 ms`** (`416.91 / 427.14 ms`) | **`4.03×`** / **`4.03×`** |
| **`typescript.js` `--minify`**（`9,141,067 B`，`esnext`） | `1,476.93 ms` (`1,400.92 / 1,663.90 ms`) | **`370.27 ms`** (`366.95 / 373.93 ms`) | **`370.64 ms`** (`367.65 / 376.99 ms`) | **`3.99×`** / **`3.98×`** |

> **版本与一致性说明**：现代 SIMD128 轨与 Chrome 80+ 兼容轨在全部 4 组负载下的输出 **SHA-256 100% 字节级一致**。CSS 输出（`1,199 B`，SHA-256 `948fe73a941c4838`）与 Go `esbuild-wasm 0.24.2` 100% 一致；JS/TSX 相对 npm `esbuild-wasm 0.24.2` 存在极微量字节差异（如 `8,815,956 B` vs `8,815,952 B`）属于上游 esbuild `0.24.2` → `0.28.2` 版本演进（在第 1 节对比同版本 Go `0.28.2` 时已验证 100% 字节级一致）。

---

### 5. 真实 Chrome 浏览器实时 A/B 压测（含网络下载 + Worker 并发池）

在真实 Chrome 页面中端到端实测（`localhost:3000` 开启 `gzip`，`target: chrome80`，单页 20 轮中位数 + 16× 并发压测对比 `esb-rs` 4-Worker 池 vs Go 单 Worker）：

| 指标 | Go `esbuild-wasm` (`11.36 MiB`) | `esb-rs` `tiny`（`772.3 KiB` + 按需 `358.3 KiB` CSS） | 优势对比 |
|---|---:|---:|---:|
| **首屏 WASM 原始体积** | `11.36 MiB` | **`772.3 KiB`** | **缩小 `15.06×`** |
| **首屏 WASM Gzip 传输体积** | `3.01 MiB` | **`332.0 KiB`** | **缩小 `9.29×`** |
| **冷启动（`fetch no-store` + `WebAssembly.compile`）** | `37.9 ms`（纯编译 `7.9 ms`） | **`8.5 ms`**（纯编译 **`0.9 ms`**） | **快 `4.46×`**（编译快 **`8.8×`**） |
| **真实页面编译（TSX 12.9 KB + CSS 1.2 KB，20 轮中位数）** | `10.35 ms`（`8.35 + 2.00 ms`） | **`2.40 ms`**（`2.05 + 0.35 ms`） | **快 `4.31×`**（TSX `4.07×` / CSS `5.71×`） |
| **16× 多文件并发编译** | `103.7 ms`（单 Worker） | **`9.4 ms`**（4-Worker 池） | **快 `11.03×`** |

> **体积与吞吐取舍（`WASM_MODE`）**：默认 `WASM_MODE=tiny` 使用全局 `opt-level="z"` + `wasm-opt -Oz`，将体积压至 `772 KiB`、冷启动压至 `8.5 ms`，代价是峰值纯 CPU 吞吐相比 `WASM_MODE=fast`（热路径 `opt-level=3` + `wasm-opt -O3`，约 `1.1–1.7 MiB`，9.14 MB `typescript.js` 约 `~310 ms`，16× 并发约 `~5.8 ms`）回落约 25%–30%。可通过一个环境变量按业务场景自由切换，详见 [`pkg/wasm/README.md`](pkg/wasm/README.md)。

---

## 正确性保障与测试覆盖

通过**完整移植上游 Go 测试套件** + **自动化 Go Oracle 差分测试**（覆盖非法 UTF-8、孤立 UTF-16 代理项、数值边界与平台路径差异）确保严格对齐：

- **移植覆盖率**：`29 / 29` Go 包（`96,251 / 96,251` 非测试 Go 代码行，100.0%）。
- **Bundler 与 Linker**：全部 14 个上游 `bundler_tests` 文件（`1,072` 个 Go 测试 / `2,140` 个 Unix+Windows MockFS 子测试 / `954` 份 Go 快照 / `1,904` 项字节级校验）在堆节点与 `bump-nodes` 两种模式下全通过；另含 `7,657` 条 bundler 与 `6,286` 条 linker Go Oracle 用例。
- **JS / TS / CSS 解析与打印**：`224` 个上游 `js_parser` 测试（`9,363` 条断言）+ `12.3 万+` 条 Go Oracle 用例；`2,791` 条 `css_parser_test.go` 用例；`289` 条 `css_printer_test.go` 用例；`62` 组 `runtime_test.go` 特性组合。
- **Resolver / API / CLI / Service**：`10,344` 条 resolver Oracle 用例（含 Yarn PnP `.pnp.cjs`/`.pnp.js`）、`3,325` 条 API + `1,620` 条 HTTP Serve 对比用例、`5,125` 条 CLI Oracle 用例、`612,493` 次 `go_regexp` 匹配校验，以及上游黑盒 Node `decorator-tests`、`end-to-end-tests`、`plugin-tests`、`js-api-tests`。
- **内存安全与质量门禁**：`bundler`、`pkg/api`、`pkg/cli`、`cmd/esbuild` 全程 `#![forbid(unsafe_code)]`；`internal/arena::Frozen<T>` 经 Miri 验证；`cargo clippy --workspace --all-targets -- -D warnings` 零警告。

---

## 快速开始

### 1. 构建并运行原生 CLI

```sh
# Release 构建（启用 mimalloc 分配器获取最佳吞吐）
cargo build --release -p esbuild_cmd --features mimalloc

# 与原版 esbuild CLI 参数完全兼容
./target/release/esbuild src/index.tsx --bundle --minify --sourcemap --outfile=dist/out.js
```

### 2. 构建浏览器 WebAssembly 内核（`pkg/wasm`）

需要 Rust nightly + `rust-src` + `wasm32-unknown-unknown` target + Binaryen `wasm-opt`：

```sh
rustup toolchain install nightly --component rust-src
rustup target add wasm32-unknown-unknown --toolchain nightly

# 默认 tiny 档：772 KiB esbuild-js.wasm + 358 KiB 按需 esbuild-css.wasm + Chrome 80+ 兼容轨双包
tools/build_wasm.sh dist/wasm

# 可选预设（完整按 crate 粒度调优方式见 pkg/wasm/README.md）
WASM_MODE=balanced tools/build_wasm.sh dist/wasm   # esbuild_js_lexer 保持 -O3 + wasm-opt -Os
WASM_MODE=fast tools/build_wasm.sh dist/wasm       # 核心热路径全 -O3 + wasm-opt -O3
WASM_UNIFIED=1 tools/build_wasm.sh dist/wasm       # 额外产出 JS+CSS 合并包 esbuild-transform.wasm
```

### 3. 浏览器 SDK 接入（`browser.mjs`）

```js
import { initialize, transform, transformBatch } from "./dist/wasm/browser.mjs";

await initialize({
  wasmURL: "./dist/wasm/esbuild-js.wasm",
  wasmCompatURL: "./dist/wasm/esbuild-js-compat.wasm",           // Chrome 80–95 自动降级
  cssWasmURL: "./dist/wasm/esbuild-css.wasm",                    // 首次编译 CSS 时按需懒加载
  cssWasmCompatURL: "./dist/wasm/esbuild-css-compat.wasm",
  worker: true,
  workers: "auto",                                               // 多核并发 Worker 池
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

## 目录结构

```text
├── cmd/esbuild          # 原生 CLI 与 stdio 协议服务可执行程序
├── pkg/
│   ├── api              # 公共 Build/Transform/Context/Watch/Serve API（纯 Rust rustls HTTPS）
│   ├── cli              # CLI 参数解析与执行器
│   └── wasm             # 零拷贝浏览器 WASM 编译内核、browser.mjs / worker.mjs 与调优文档
├── internal/            # 与上游 esbuild internal/* 一一对应的 Rust crate
│   ├── arena            # 单所有权 AST Arena（堆模式 / bump-nodes）+ Miri 验证的 Frozen<T>
│   ├── go_std           # 精确复现 Go 标准库语义（UTF-8、%q、base64、casefold、strconv）
│   ├── go_regexp        # Go 1.26.1 regexp/syntax 解析器（降级至 regex-automata）
│   ├── go_url           # Go net/url 语义实现
│   ├── js_lexer / js_ast / js_parser / js_printer
│   ├── css_lexer / css_ast / css_parser / css_printer
│   ├── fs / cache / resolver / graph / bundler / linker / sourcemap / renamer / compat / ...
├── tools/               # 代码生成器、Go 差分 Oracle、基准测试脚本与 build_wasm.sh
└── reference/esbuild    # 固定版本的 Go 参考源码（只读）
```

---

## 测试与复现基准

```sh
# 全量 workspace 测试（默认模式 + arena bump-nodes 模式）
cargo test --workspace
cargo test --workspace --features esbuild_arena/bump-nodes

# 静态检查与 WASM 目标门禁（必须 0 警告）
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p esbuild_wasm --target wasm32-unknown-unknown --no-default-features --features bump-nodes,js,slim -- -D warnings
cargo clippy -p esbuild_wasm --target wasm32-unknown-unknown --no-default-features --features bump-nodes,css,slim -- -D warnings

# 下载压测语料并复现 Go vs Rust 子系统基准
mkdir -p bench/data
curl -L -o bench/data/typescript.js https://unpkg.com/typescript@5.4.5/lib/typescript.js
tools/run_bench.sh js_lexer bench/data/typescript.js
tools/run_bench.sh js_parser bench/data/typescript.js
tools/run_bench.sh js_printer bench/data/typescript.js
```

---

## 相关文档与协议

- **WASM 体积 / 性能调优指南**：[`pkg/wasm/README.md`](pkg/wasm/README.md)
- **架构设计与移植规范**：[`AGENTS.md`](AGENTS.md)
- 上游 `esbuild` 采用 MIT License（Copyright Evan Wallace）。
