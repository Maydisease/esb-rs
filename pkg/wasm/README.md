# `pkg/wasm` — 浏览器端零拷贝 WASM 编译器与体积/性能调优指南

`pkg/wasm` 将 `esbuild-2-rust` 的 JS/JSX/TS/TSX/CSS 单文件编译（`transform`）能力封装为极简零拷贝 WebAssembly 内核，提供：

- **模块化拆核**：首屏仅加载 `esbuild-js.wasm`（**772.8 KiB Raw / ~332 KiB Gzip**，相比 Go `esbuild.wasm` 11.36 MiB 缩小 **15.05x**），CSS 内核 `esbuild-css.wasm`（**359.0 KiB Raw / ~169 KiB Gzip**）仅在编译 CSS 时按需懒加载。
- **Chrome 80+ 渐进增强双轨兼容**：自动通过 0ms `WebAssembly.validate()` 微探针在 Chrome 96+ 走 SIMD128 现代轨，在 Chrome 80–95 自动降级至 `*-compat.wasm`（通过严格字节码门禁，不含 `simd` / `multivalue` / `reference-types`）。
- **编译期 AST `importMap` 重写**：支持在 `initialize({ importMap })` 或单次 `transform(src, { importMap })` 中传入标准映射表（兼容精确匹配与最长 `/` 前缀匹配），直接在 Rust `ast.import_records` 层改写静态 `import`、`export ... from`、动态 `import()`、`<runtime>` 辅助模块与 CSS `@import`，让编译产物直接成为 **Chrome 61+/80+ 原生可执行的标准 URL-ESM**（无需运行时 `<script type="importmap">` 或 `es-module-shims`，内网纯 HTTP 也可稳定运行，微秒级零额外开销）。
- **开发态独立异步 MDN BCD 兼容检测**（[compat-audit.mjs](./js/compat-audit.mjs) + [bcd-chrome-data.mjs](./js/bcd-chrome-data.mjs)）：基于官方 `@mdn/browser-compat-data` 离线预提取 513 项 Chrome 特性（Gzip 仅 **5.7 KiB**），**生产默认不加载（0 字节、0 耗时）**；开发期传 `compatAudit: true` 后在编译完成后异步懒加载并审计**编译产物**（天然排除已被 `esb-rs` 降级的 `inset` / CSS 嵌套 / `??=`），命中目标版本不支持的特性时自动在 DevTools 折叠打印 `console.table`（刷新数据命令：`node tools/gen_compat_audit_db.mjs`）。
- **零拷贝 + 多 Worker 池**：通过 `pkg/wasm/js/browser.mjs` 与 `worker.mjs` 直接写入 WASM 线性内存并支持多核并行。

---

## 一、一键构建与三档预设（`WASM_MODE`）

构建依赖：Rust nightly + `rust-src` 组件 + `wasm32-unknown-unknown` target + Binaryen `wasm-opt`。

```sh
# 1. 默认：极限体积档（推荐用于浏览器微页面 / CDN 首屏场景）
#    esbuild-js.wasm ~772 KB raw (15.06x smaller than Go), ~332 KB gzip
tools/build_wasm.sh dist/wasm

# 2. 均衡档：仅给词法扫描器 esbuild_js_lexer 开启 opt-level=3，其余保持 "z" + wasm-opt -Os
#    体积小幅增加，热态吞吐明显回升
WASM_MODE=balanced tools/build_wasm.sh dist/wasm

# 3. 极限吞吐档：核心 lexer/parser/printer 全部 opt-level=3 + wasm-opt -O3
#    适合浏览器在线 IDE、频繁编译 MB 级大文件的场景
WASM_MODE=fast tools/build_wasm.sh dist/wasm

# 可选：同时产出单体 JS+CSS 合并包（esbuild-transform.wasm / esbuild-transform-compat.wasm）
WASM_UNIFIED=1 tools/build_wasm.sh dist/wasm
```

### 预设定位对比

| 预设 | 编译器策略 | 体积特点 | 性能特点 | 推荐场景 |
|---|---|---|---|---|
| `tiny`（默认） | 全量 `opt-level="z"` + `wasm-opt -Oz --converge --flexible-inline-max-function-size=0` + `-C llvm-args=-enable-merge-functions` | **最小**：`772 KB` raw / `332 KB` gzip（**15.06x** vs Go） | 冷启动最快（`8.5 ms`）；热态比 Go 快 **4–11x**，比 `fast` 约慢 25%–30% | 浏览器运行时、微前端按需编译、弱网首屏敏感业务 |
| `balanced` | `esbuild_js_lexer` 保持 `opt-level=3`，其余 `"z"` + `wasm-opt -Os --converge` | 适中（略大于 `tiny`） | 兼顾冷启动与单文件解析速度 | 中大型页面、中等频次实时编译 |
| `fast` | 复用根 `Cargo.toml` `[profile.wasm-release]` 全部热路径 `opt-level=3` + `wasm-opt -O3 --converge` | 较大（~`1.1–1.7 MB` 级别） | **最高热态吞吐**（单页 TSX ~`1.0 ms`、16× 并发 ~`5.8 ms`、9MB 大文件 ~`310 ms`） | 浏览器在线 IDE、无缓存高频 HMR、超大文件转译 |

---

## 二、细粒度可调旋钮（手动微调参考）

若三档预设仍不够精细，可按需调整以下 5 类参数：

### 1. 按 Crate 粒度调整 `opt-level`（影响最大）

根 [`Cargo.toml`](../../Cargo.toml) 的 `[profile.wasm-release]` 默认将核心热路径 crate 设为 `opt-level = 3`，[`tools/build_wasm.sh`](../../tools/build_wasm.sh) 在 `tiny` 模式下通过 `--config` 将其覆盖为 `"z"`。

热路径性价比从高到低排序（**每增加 1 KB 换取最多吞吐的顺序**）：

1. `esbuild_js_lexer`：体积占比最小、CPU 占比高，优先升到 `opt-level = 3` 或 `"s"`。
2. `esbuild_js_printer`：代码生成与 sourcemap 写入热循环，次优先升级。
3. `esbuild_js_parser`：代码量最大（占 WASM 主体），设为 `3` 吞吐最高但体积增幅也最大；折中可选 `"s"`。
4. 其余辅助 crate（`esbuild_sourcemap`、`esbuild_helpers`、`esbuild_ast`、`esbuild_renamer`、`esbuild_go_std`、`esbuild_logger`、`esbuild_wasm`）：建议保持 `"z"`。

示例：在 `tools/build_wasm.sh` 中删掉某 crate 的 `--config '...opt-level="z"'` 行，即恢复其在根 `Cargo.toml` 中的 `opt-level = 3`；或改成 `opt-level="s"`。

### 2. `wasm-opt` 优化级别与内联阈值

在 [`tools/build_wasm.sh`](../../tools/build_wasm.sh) 中修改 `WASM_OPT_OPT_FLAGS`：

- **极限体积**：`-Oz --converge --flexible-inline-max-function-size=0 --always-inline-max-function-size=2`
- **体积与速度折中**：`-Os --converge`（或 `-Oz --converge` 去掉 `--flexible-inline-max-function-size=0`，可立刻换回部分热态速度）
- **极限速度**：`-O3 --converge`
- **注意**：不要开启 `--outlining`，实测在本项目上反而会让 `esbuild-js.wasm` 增大约 10 KB。

### 3. LLVM 函数合并与 Nightly `build-std`

- `-Z build-std=std,panic_abort -Z build-std-features=panic_immediate_abort,optimize_for_size`：裁掉 Rust 标准库 panic 格式化与 unwind 逻辑（节省数百 KB，且不影响正常逻辑）。
- `-Z location-detail=none -Z fmt-debug=none`：移除源码路径/行号与 `Debug` 字符串。
- `-C llvm-args=-enable-merge-functions`：合并等价指令序列函数，对体积有益，若追求极限单核吞吐可移除（`balanced` / `fast` 模式已移除）。

### 4. Cargo Feature 开关（`pkg/wasm/Cargo.toml`）

| Feature | 作用 | 说明 |
|---|---|---|
| `bump-nodes` | 启用 arena bump 分配 AST 节点 | 强烈建议始终开启，同时提升速度并减少释放代码 |
| `js` | 编译 JS/JSX/TS/TSX 解析、降级与打印 | 构建 `esbuild-js.wasm` 时启用 |
| `css` | 编译 CSS 解析、降级与打印 | 构建 `esbuild-css.wasm` 时启用 |
| `slim` | 开启各 crate 的 `wasm-slim` 死代码裁剪 | 仅裁掉单文件 `transform` 不可达的 `ModeBundle`、非错误 warning、Yarn PnP JSON、属性混淆、metafile 统计、`memmem` SIMD 子串搜索与轻量错误格式化；**默认关闭，完全不影响原生 CLI 和 workspace 测试**。若未来需要在浏览器中保留完整 warning 输出或 `input_source_map` 级联映射，去掉 `slim` 即可。 |

### 5. Chrome 80+ 兼容轨门禁（不可破坏）

无论如何调优体积或速度，必须遵守仓库根目录 [`AGENTS.md`](../../AGENTS.md) 中的 Chrome 80+ 渐进增强规范：

- 现代轨（`esbuild-js.wasm` / `esbuild-css.wasm`）：开启 `+simd128`。
- 兼容轨（`esbuild-js-compat.wasm` / `esbuild-css-compat.wasm`）：必须保留 `COMPAT_RUSTFLAGS` 中的 `-C target-cpu=mvp -C target-feature=-simd128,-multivalue,-reference-types,+bulk-memory,+mutable-globals,+nontrapping-fptoint,+sign-ext`，并通过 `tools/build_wasm.sh` 末尾的 `wasm-opt ... -O0 ... -o /dev/null` 严格字节码校验门禁。

---

## 三、浏览器 SDK 接入示例

```js
import { initialize, transform } from "/platform/vendor/esbuild-rust-wasm/browser.mjs";

await initialize({
  wasmURL: "/platform/vendor/esbuild-rust-wasm/esbuild-js.wasm",
  wasmCompatURL: "/platform/vendor/esbuild-rust-wasm/esbuild-js-compat.wasm",
  cssWasmURL: "/platform/vendor/esbuild-rust-wasm/esbuild-css.wasm",             // 按需懒加载
  cssWasmCompatURL: "/platform/vendor/esbuild-rust-wasm/esbuild-css-compat.wasm",
  worker: true,
  workers: 1, // 或 "auto" 开启多核 Worker 池
  // 编译期 AST 级 importMap 重写：直接产出 Chrome 61+/80+ 原生 URL-ESM（零运行时 importmap / shim）
  importMap: {
    react: "/vendor/react.mjs",
    "react-dom/client": "/vendor/react.mjs",
    "<runtime>": "/vendor/runtime.mjs",
  },
});

const jsRes = await transform(tsxSource, { loader: "tsx", target: "chrome80", sourcemap: "inline" });
const cssRes = await transform(cssSource, { loader: "css", target: "chrome80" }); // 首次调用自动加载 esbuild-css.wasm
```

---

## 四、调优后的验证命令

每次调整参数后，建议跑以下 3 项校验（确保零警告、无回归、兼容轨安全）：

```sh
# 1. 重新构建并自动通过 Chrome 80+ 字节码门禁
tools/build_wasm.sh dist/wasm

# 2. Rust WASM 端 Clippy 0 警告校验
cargo clippy -p esbuild_wasm --target wasm32-unknown-unknown --no-default-features --features bump-nodes,js,slim -- -D warnings
cargo clippy -p esbuild_wasm --target wasm32-unknown-unknown --no-default-features --features bump-nodes,css,slim -- -D warnings

# 3. 确认原生 workspace 未受影响
cargo test -p esbuild_wasm
cargo clippy --workspace --all-targets -- -D warnings
```
