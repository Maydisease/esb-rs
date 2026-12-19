import { initialize, transform, supportsModernWasm } from "./wasm/browser.mjs";
import { EXAMPLES } from "./examples.js";
import { STRESS_PRESETS, generateStressPayload } from "./stress.js";
import {
  MULTI_STRESS_PRESETS,
  getDefaultPoolSize,
  runMultiFileStress,
  buildMultiStressPreviewBundle,
} from "./multi-stress.js";
import { mountMonacoEditor, MONACO_LARGE_FILE_BYTES } from "./editor.js";
import { ICONS } from "./icons.js";

const STRESS_TEMPLATE_ID = "stress-bench";
const MULTI_STRESS_TEMPLATE_ID = "multi-stress";
// Only used for fallback native <textarea> if Monaco is unavailable
const FALLBACK_TEXTAREA_TRUNCATE_BYTES = 160 * 1024;
const COMPILED_TRUNCATE_CHARS = 120 * 1024;

const I18N = {
  zh: {
    navPlayground: "在线演练场",
    navOverview: "官网 & 性能",
    autoRun: "自动运行",
    btnReset: "重置",
    btnRun: "运行",
    btnRunning: "编译中...",
    btnRanOk: "已运行",
    sidebarExamples: "示例模板",
    sidebarOptions: "编译选项",
    optMinify: "开启 Minify 压缩",
    optCompatAudit: "开发态兼容检测",
    sidebarKernel: "WASM 内核状态",
    kernelTrack: "运行轨",
    compileErrorTitle: "编译错误",
    tabPreview: "实时渲染",
    tabCompiled: "编译产物",
    tabConsole: "控制台",
    btnCopy: "复制 JS",
    btnCopyCss: "复制 CSS",
    copied: "已复制",
    consoleHint: "捕获右侧预览页的 console.log / 报错信息",
    btnClear: "清空",
    consoleEmpty: "暂无日志输出（在 TodoList 中添加任务试试）",
    heroTitle: "纯 Rust 重写的 esbuild 与 772 KiB 浏览器编译内核",
    heroDesc:
      "全部 29 个 Go 包 100% 移植，原生 CLI 产物与 Go 0.28.2 字节级一致且提速 1.26×–1.61×；浏览器端模块化 WASM 仅 772 KiB（比 Go 缩小 15.06×），支持 Chrome 80+ 双轨渐进增强与零拷贝多核编译。",
    heroBtnPlay: "打开在线演练场",
    heroBtnGithub: "查看 GitHub 源码",
    kpiSizeTitle: "WASM 体积缩减",
    kpiCliTitle: "原生 CLI 提速",
    kpiColdTitle: "WASM 冷编译加速",
    kpiTsxTitle: "V8 TSX 编译加速",
    benchTitle: "严谨性能对比（Apple M2 Max · Rust 1.89 vs Go 1.26.1）",
    benchWasmSub: "浏览器 WASM（同 V8 引擎 / Chrome 实测）",
    benchCliSub: "原生 CLI（typescript.js 9.14 MB，15 轮中位数，SHA-256 100% 一致）",
    quickStartTitle: "快速集成",
    trackModern: "SIMD128 现代轨",
    trackCompat: "Chrome 80 兼容轨",
    cssLazy: "358 KiB (按需)",
    cssReady: "358 KiB 就绪",
    wasmLoading: "WASM 初始化中...",
    compileDone: "编译",
    compileErr: "编译出错",
    lines: "行",
    stressTitle: "大文件压测",
    stressDesc: "100 KB ~ 20 MB 实时压测",
    btnStressBench: "多轮吞吐压测",
    stressRunning: "压测中...",
    multiStressTitle: "多文件并发压测",
    multiStressDesc: "20 ~ 500 真实 HTTP · 多核池",
    btnRunMultiStress: "重新拉取并压测",
    multiStressRunning: "压测中...",
  },
  en: {
    navPlayground: "Playground",
    navOverview: "Overview & Benchmarks",
    autoRun: "Auto-run",
    btnReset: "Reset",
    btnRun: "Run",
    btnRunning: "Compiling...",
    btnRanOk: "Ran",
    sidebarExamples: "Examples",
    sidebarOptions: "Compiler Options",
    optMinify: "Minify Output",
    optCompatAudit: "Dev Compat Audit",
    sidebarKernel: "WASM Kernel",
    kernelTrack: "Track",
    compileErrorTitle: "Compile Error",
    tabPreview: "Preview",
    tabCompiled: "Compiled",
    tabConsole: "Console",
    btnCopy: "Copy JS",
    btnCopyCss: "Copy CSS",
    copied: "Copied",
    consoleHint: "Captures console.log & runtime errors from the preview",
    btnClear: "Clear",
    consoleEmpty: "No logs yet — try adding a task in TodoList",
    heroTitle: "Pure-Rust esbuild & 772 KiB Browser WASM Kernel",
    heroDesc:
      "All 29 Go packages ported 1:1 with byte-for-byte native parity (1.26×–1.61× faster CLI) and a modular 772 KiB browser WASM compiler (15.06× smaller than Go) with Chrome 80+ dual-track fallback.",
    heroBtnPlay: "Launch Live Playground",
    heroBtnGithub: "View on GitHub",
    kpiSizeTitle: "Smaller WASM",
    kpiCliTitle: "Faster Native CLI",
    kpiColdTitle: "Faster WASM Compile",
    kpiTsxTitle: "Faster V8 TSX",
    benchTitle: "Verified Benchmarks (Apple M2 Max · Rust 1.89 vs Go 1.26.1)",
    benchWasmSub: "Browser WebAssembly (Same V8 Engine & Live Chrome)",
    benchCliSub: "Native CLI (typescript.js 9.14 MB, 15-run median, SHA-256 identical)",
    quickStartTitle: "Quick Start",
    trackModern: "SIMD128 Modern",
    trackCompat: "Chrome 80 Compat",
    cssLazy: "358 KiB (Lazy)",
    cssReady: "358 KiB Ready",
    wasmLoading: "Booting WASM...",
    compileDone: "Compiled",
    compileErr: "Compile error",
    lines: "Ln",
    stressTitle: "Large File Stress",
    stressDesc: "100 KB – 20 MB Benchmark",
    btnStressBench: "Multi-Round Bench",
    stressRunning: "Benchmarking...",
    multiStressTitle: "Multi-File Stress",
    multiStressDesc: "20–500 Real HTTP · Pool",
    btnRunMultiStress: "Fetch & Re-Run",
    multiStressRunning: "Running...",
  },
};

const state = {
  lang: "zh",
  view: "playground",
  exampleId: EXAMPLES[0].id,
  stressPresetId: "1mb",
  multiStressCount: 50,
  multiStressReport: null,
  multiStressRunning: false,
  editorTruncated: false,
  editorLargeMode: false,
  stressMeta: null,
  activeFile: "tsx",
  activeOutTab: "preview",
  files: {
    tsx: EXAMPLES[0].tsx,
    css: EXAMPLES[0].css,
  },
  target: "chrome80",
  minify: false,
  compatAudit: true,
  autoRun: true,
  wasmReady: false,
  cssLoaded: false,
  previewReady: false,
  pendingRender: null,
  lastCompiledJs: "",
  lastCompiledCss: "",
  consoleCount: 0,
  compatIssues: [],
};

// DOM references
const elExampleList = document.getElementById("example-list");
const elMonacoHost = document.getElementById("monaco-host");
const elEditorLoader = document.getElementById("editor-loader");
const elPreviewLoader = document.getElementById("preview-loader");
const elEditor = document.getElementById("code-editor");
const elLineNumbers = document.getElementById("line-numbers");
var monacoEditor = null;
const elEditorMeta = document.getElementById("editor-meta");
const elErrorBar = document.getElementById("compile-error-bar");
const elErrorText = document.getElementById("compile-error-text");
const elPreviewFrame = document.getElementById("preview-frame");
const elPreviewMeta = document.getElementById("preview-meta");
const elCompiledJs = document.getElementById("compiled-js");
const elCompiledCss = document.getElementById("compiled-css");
const elStatJs = document.getElementById("stat-js");
const elStatCss = document.getElementById("stat-css");
const elTelemetryText = document.getElementById("telemetry-text");
const elWasmDot = document.getElementById("wasm-dot");
const elKernelTrack = document.getElementById("kernel-track");
const elKernelJsStatus = document.getElementById("kernel-js-status");
const elKernelCssStatus = document.getElementById("kernel-css-status");
const elConsoleList = document.getElementById("console-list");
const elConsoleBadge = document.getElementById("console-badge");
const elCompatAuditBox = document.getElementById("compat-audit-box");
const elSelectTarget = document.getElementById("select-target");
const elCheckMinify = document.getElementById("check-minify");
const elCheckCompatAudit = document.getElementById("check-compat-audit");
const elAutoRun = document.getElementById("autorun-checkbox");
const elBtnRun = document.getElementById("btn-run");
const elBtnReset = document.getElementById("btn-reset");
const elBtnLang = document.getElementById("btn-lang");
const elPlaygroundActions = document.getElementById("playground-actions");
const elViewPlayground = document.getElementById("view-playground");
const elViewOverview = document.getElementById("view-overview");
const elEditorPane = document.getElementById("editor-pane");
const elSplitHandle = document.getElementById("split-handle");
const elStressBar = document.getElementById("stress-bar");
const elStressSizes = document.getElementById("stress-sizes");
const elStressNote = document.getElementById("stress-note");
const elStressBenchResult = document.getElementById("stress-bench-result");
const elBtnStressBench = document.getElementById("btn-stress-bench");
const elMultiStressBar = document.getElementById("multi-stress-bar");
const elMultiStressSizes = document.getElementById("multi-stress-sizes");
const elMultiStressNote = document.getElementById("multi-stress-note");
const elMultiStressResult = document.getElementById("multi-stress-result");
const elBtnRunMultiStress = document.getElementById("btn-run-multi-stress");

var runtimeImportMap = null;
var runtimeReactVendorUrl = "";

function t(key) {
  var dict = I18N[state.lang] || I18N.zh;
  return dict[key] || key;
}

function nowMs() {
  return typeof performance !== "undefined" && typeof performance.now === "function"
    ? performance.now()
    : Date.now();
}

function roundMs(ms) {
  return Math.round(ms * 100) / 100;
}

function formatClockNow() {
  var d = new Date();
  var hh = String(d.getHours()).padStart(2, "0");
  var mm = String(d.getMinutes()).padStart(2, "0");
  var ss = String(d.getSeconds()).padStart(2, "0");
  return hh + ":" + mm + ":" + ss;
}

function applyI18n() {
  var nodes = document.querySelectorAll("[data-i18n]");
  for (var i = 0; i < nodes.length; i++) {
    var k = nodes[i].getAttribute("data-i18n");
    if (k) nodes[i].textContent = t(k);
  }
  elBtnLang.textContent = state.lang === "zh" ? "EN" : "中文";
  elKernelTrack.textContent = supportsModernWasm() ? t("trackModern") : t("trackCompat");
  elKernelCssStatus.textContent = state.cssLoaded ? t("cssReady") : t("cssLazy");
  renderExampleList();
  updateEditorMeta();
}

function formatSize(bytes) {
  if (bytes >= 1024 * 1024) return (bytes / (1024 * 1024)).toFixed(2) + " MiB";
  if (bytes >= 1024) return (bytes / 1024).toFixed(1) + " KiB";
  return bytes + " B";
}

function renderStressBar() {
  var isStress = state.exampleId === STRESS_TEMPLATE_ID;
  elStressBar.classList.toggle("hidden", !isStress);
  renderMultiStressBar();
  if (!isStress) return;

  elStressSizes.innerHTML = "";
  for (var i = 0; i < STRESS_PRESETS.length; i++) {
    var p = STRESS_PRESETS[i];
    var btn = document.createElement("button");
    btn.type = "button";
    btn.className = "stress-size-btn" + (p.id === state.stressPresetId ? " active" : "");
    btn.textContent = p.label;
    btn.addEventListener("click", (function (presetId) {
      return function () {
        selectStressPreset(presetId);
      };
    })(p.id));
    elStressSizes.appendChild(btn);
  }

  if (state.stressMeta) {
    var m = state.stressMeta;
    var modeHintZh = state.editorLargeMode
      ? " · 大文件极速模式（全量可滚动，WASM 全量编译）"
      : state.editorTruncated
        ? " · 降级预览前 200 行，WASM 全量编译"
        : "";
    var modeHintEn = state.editorLargeMode
      ? " · Large File Mode (full scroll, full WASM compile)"
      : state.editorTruncated
        ? " · Fallback 200-line preview, full WASM compile"
        : "";
    var noteText =
      state.lang === "zh"
        ? formatSize(m.tsxBytes) +
          " TSX（" +
          m.tsxLines.toLocaleString() +
          " 行 / " +
          m.moduleCount.toLocaleString() +
          " 模块）+ " +
          formatSize(m.cssBytes) +
          " CSS" +
          modeHintZh
        : formatSize(m.tsxBytes) +
          " TSX (" +
          m.tsxLines.toLocaleString() +
          " lines / " +
          m.moduleCount.toLocaleString() +
          " modules) + " +
          formatSize(m.cssBytes) +
          " CSS" +
          modeHintEn;
    elStressNote.textContent = noteText;
    elStressNote.title = noteText;
  }
}

function selectStressPreset(presetId) {
  multiStressSeq++;
  state.multiStressRunning = false;
  state.exampleId = STRESS_TEMPLATE_ID;
  state.stressPresetId = presetId;
  state.multiStressReport = null;
  var gen = generateStressPayload(presetId);
  state.files.tsx = gen.tsx;
  state.files.css = gen.css;
  state.stressMeta = gen;
  elStressBenchResult.classList.add("hidden");
  elStressBenchResult.textContent = "";
  if (state.view !== "playground") {
    switchView("playground");
  }
  loadActiveFileIntoEditor();
  renderExampleList();
  renderStressBar();
  clearConsole();
  compileAndRun();
}

function renderMultiStressBar() {
  if (!elMultiStressBar) return;
  var isMulti = state.exampleId === MULTI_STRESS_TEMPLATE_ID;
  elMultiStressBar.classList.toggle("hidden", !isMulti);
  if (!isMulti) return;

  elMultiStressSizes.innerHTML = "";
  for (var i = 0; i < MULTI_STRESS_PRESETS.length; i++) {
    var p = MULTI_STRESS_PRESETS[i];
    var btn = document.createElement("button");
    btn.type = "button";
    btn.className = "stress-size-btn" + (p.count === state.multiStressCount ? " active" : "");
    btn.textContent = state.lang === "zh" ? p.labelZh : p.labelEn;
    btn.disabled = state.multiStressRunning;
    btn.addEventListener("click", (function (cnt) {
      return function () {
        selectMultiStressPreset(cnt);
      };
    })(p.count));
    elMultiStressSizes.appendChild(btn);
  }

  var cores = getDefaultPoolSize();
  var noteText =
    state.lang === "zh"
      ? "真实 HTTP 拉取独立 .tsx (~48 KiB) / .css (~24 KiB) 文件（F12 Network 面板逐条可见）· 1 核 vs " +
        cores +
        " 核 Worker 池实测"
      : "Real HTTP fetch of standalone .tsx (~48 KiB) & .css (~24 KiB) files (visible in DevTools Network) · 1 vs " +
        cores +
        " Workers";
  elMultiStressNote.textContent = noteText;
  elMultiStressNote.title = noteText;

  if (state.multiStressReport && !state.multiStressRunning) {
    var r = state.multiStressReport;
    elMultiStressResult.classList.remove("hidden");
    elMultiStressResult.textContent =
      state.lang === "zh"
        ? "总耗时 " +
          r.e2eMs +
          " ms（HTTP " +
          r.fetchWallMs +
          " ms + " +
          r.poolSize +
          "核编译 " +
          r.multi.wallMs +
          " ms）| 总大小 " +
          formatSize(r.totalInBytes) +
          "（均 " +
          formatSize(r.avgFileBytes) +
          " × " +
          r.count +
          " 文件）| 1核 " +
          r.single.wallMs +
          " ms → " +
          r.poolSize +
          "核 " +
          r.multi.wallMs +
          " ms（" +
          r.speedup +
          "×）"
        : "Total " +
          r.e2eMs +
          " ms (HTTP " +
          r.fetchWallMs +
          " ms + " +
          r.poolSize +
          "W " +
          r.multi.wallMs +
          " ms) | Size " +
          formatSize(r.totalInBytes) +
          " (" +
          formatSize(r.avgFileBytes) +
          " × " +
          r.count +
          ") | 1W " +
          r.single.wallMs +
          " ms -> " +
          r.poolSize +
          "W " +
          r.multi.wallMs +
          " ms (" +
          r.speedup +
          "×)";
  }
}

function selectMultiStressPreset(count) {
  state.exampleId = MULTI_STRESS_TEMPLATE_ID;
  state.multiStressCount = count || 50;
  state.stressMeta = null;
  if (state.view !== "playground") {
    switchView("playground");
  }
  renderExampleList();
  renderStressBar();
  clearConsole();
  executeMultiFileStress(false);
}

var multiStressSeq = 0;

async function executeMultiFileStress(manual) {
  if (state.multiStressRunning) return;
  var runSeq = ++multiStressSeq;
  compileSeq++; // cancel any pending single-file compile

  state.multiStressRunning = true;
  renderMultiStressBar();
  if (elBtnRunMultiStress) {
    elBtnRunMultiStress.disabled = true;
    var lbl = elBtnRunMultiStress.querySelector(".multi-stress-label");
    if (lbl) lbl.textContent = t("multiStressRunning");
  }
  if (manual) setRunButtonState("running");

  elErrorBar.classList.add("hidden");
  elErrorText.textContent = "";
  elWasmDot.className = "dot loading";
  elMultiStressResult.classList.remove("hidden");
  if (elPreviewLoader && elPreviewLoader.classList.contains("is-hidden")) {
    elPreviewLoader.classList.add("is-compiling");
    elPreviewLoader.classList.remove("is-hidden");
  }

  var count = state.multiStressCount || 50;
  var cores = getDefaultPoolSize();

  function reportProgress(p) {
    if (runSeq !== multiStressSeq) return;
    var text = "";
    if (p.phase === "pool-init") {
      text =
        state.lang === "zh"
          ? "正在初始化 " + cores + " 核零拷贝 WASM Worker 池..."
          : "Initializing " + cores + "-Worker zero-copy WASM pool...";
    } else if (p.phase === "fetch") {
      text =
        state.lang === "zh"
          ? "阶段 1/3：真实 HTTP 并发拉取文件 " + p.done + " / " + p.total + "（查看 Network 面板）..."
          : "Phase 1/3: Real HTTP fetching " + p.done + " / " + p.total + " files...";
    } else if (p.phase === "single") {
      text =
        state.lang === "zh"
          ? "阶段 2/3：1 核单 Worker 编译 " + p.done + " / " + p.total + "..."
          : "Phase 2/3: 1-Worker compiling " + p.done + " / " + p.total + "...";
    } else if (p.phase === "multi") {
      text =
        state.lang === "zh"
          ? "阶段 3/3：" + cores + " 核 Worker 池并发编译 " + p.done + " / " + p.total + "..."
          : "Phase 3/3: " + cores + "-Worker pool compiling " + p.done + " / " + p.total + "...";
    }
    elMultiStressResult.textContent = text;
    elTelemetryText.textContent = text;
  }

  try {
    var report = await runMultiFileStress({
      count: count,
      target: state.target,
      minify: state.minify,
      importMap: runtimeImportMap,
      onProgress: reportProgress,
    });
    if (runSeq !== multiStressSeq) return;

    state.multiStressReport = report;
    if (!state.cssLoaded) {
      state.cssLoaded = true;
      elKernelCssStatus.textContent = t("cssReady");
      elKernelCssStatus.classList.add("ready");
    }

    // Load 1st real HTTP .tsx and .css into Monaco so user can inspect real source
    state.files.tsx = report.sampleTsxSource;
    state.files.css = report.sampleCssSource;
    loadActiveFileIntoEditor();

    // Update Compiled tab with 1st file compiled outputs
    state.lastCompiledJs = report.sampleCompiledJs;
    state.lastCompiledCss = report.sampleCompiledCss;
    elCompiledJs.textContent =
      report.sampleCompiledJs.length > COMPILED_TRUNCATE_CHARS
        ? report.sampleCompiledJs.slice(0, COMPILED_TRUNCATE_CHARS) + "\n/* ... truncated ... */"
        : report.sampleCompiledJs;
    elCompiledCss.textContent =
      report.sampleCompiledCss.length > COMPILED_TRUNCATE_CHARS
        ? report.sampleCompiledCss.slice(0, COMPILED_TRUNCATE_CHARS) + "\n/* ... truncated ... */"
        : report.sampleCompiledCss;
    elStatJs.textContent =
      report.sampleTsxName + " (" + report.tsxCount + " TSX total · " + report.multi.mbPerSec + " MB/s)";
    elStatCss.textContent =
      report.sampleCssName + " (" + report.cssCount + " CSS total · " + report.multi.wallMs + " ms pool)";

    // Update topbar telemetry
    runCount += 1;
    elWasmDot.className = "dot";
    elPreviewMeta.textContent =
      report.count +
      " files · target: " +
      report.target +
      (report.minify ? " · minify" : "") +
      " · " +
      report.clock;
    elTelemetryText.textContent =
      "#" +
      runCount +
      " " +
      report.count +
      (state.lang === "zh" ? " 文件 · " : " files · ") +
      "1W " +
      report.single.wallMs +
      "ms → " +
      report.poolSize +
      "W " +
      report.multi.wallMs +
      "ms (" +
      report.speedup +
      "×) · " +
      report.clock;

    var pill = document.getElementById("telemetry-pill");
    if (pill) {
      pill.classList.add("flash");
      setTimeout(function () { pill.classList.remove("flash"); }, 500);
    }
    if (manual) setRunButtonState("ok");

    clearCompatAuditUi();
    var bundle = buildMultiStressPreviewBundle(report, runtimeReactVendorUrl, state.lang);
    sendToPreview(bundle.jsCode, bundle.cssCode);
  } catch (err) {
    if (runSeq !== multiStressSeq) return;
    var msg = String(err && err.message ? err.message : err);
    elErrorBar.classList.remove("hidden");
    elErrorText.textContent = msg;
    elMultiStressResult.textContent = "Error: " + msg;
    elWasmDot.className = "dot error";
    elTelemetryText.textContent = t("compileErr");
    hidePreviewLoader();
    if (manual) setRunButtonState("idle");
  } finally {
    if (runSeq === multiStressSeq) {
      state.multiStressRunning = false;
      if (elBtnRunMultiStress) {
        elBtnRunMultiStress.disabled = false;
        var lblDone = elBtnRunMultiStress.querySelector(".multi-stress-label");
        if (lblDone) lblDone.textContent = t("btnRunMultiStress");
      }
      renderMultiStressBar();
    }
  }
}

function renderExampleList() {
  elExampleList.innerHTML = "";
  for (var i = 0; i < EXAMPLES.length; i++) {
    var ex = EXAMPLES[i];
    var btn = document.createElement("button");
    btn.type = "button";
    btn.className = "example-btn" + (ex.id === state.exampleId ? " active" : "");
    btn.setAttribute("data-id", ex.id);
    btn.innerHTML =
      '<span class="example-icon">' +
      (ICONS[ex.iconKey] || ICONS.todo) +
      '</span><span><span class="example-title">' +
      (state.lang === "zh" ? ex.titleZh : ex.titleEn) +
      '</span><span class="example-desc">' +
      (state.lang === "zh" ? ex.descZh : ex.descEn) +
      "</span></span>";
    btn.addEventListener("click", (function (example) {
      return function () {
        selectExample(example.id);
      };
    })(ex));
    elExampleList.appendChild(btn);
  }

  // 5th item: Large File Stress Test
  var stressBtn = document.createElement("button");
  stressBtn.type = "button";
  stressBtn.className = "example-btn" + (state.exampleId === STRESS_TEMPLATE_ID ? " active" : "");
  stressBtn.setAttribute("data-id", STRESS_TEMPLATE_ID);
  stressBtn.innerHTML =
    '<span class="example-icon">' +
    ICONS.flame +
    '</span><span><span class="example-title">' +
    t("stressTitle") +
    '</span><span class="example-desc">' +
    t("stressDesc") +
    "</span></span>";
  stressBtn.addEventListener("click", function () {
    selectStressPreset(state.stressPresetId || "1mb");
  });
  elExampleList.appendChild(stressBtn);

  // 6th item: Multi-File Concurrent HTTP Stress Test
  var multiBtn = document.createElement("button");
  multiBtn.type = "button";
  multiBtn.className = "example-btn" + (state.exampleId === MULTI_STRESS_TEMPLATE_ID ? " active" : "");
  multiBtn.setAttribute("data-id", MULTI_STRESS_TEMPLATE_ID);
  multiBtn.innerHTML =
    '<span class="example-icon">' +
    ICONS.layers +
    '</span><span><span class="example-title">' +
    t("multiStressTitle") +
    '</span><span class="example-desc">' +
    t("multiStressDesc") +
    "</span></span>";
  multiBtn.addEventListener("click", function () {
    selectMultiStressPreset(state.multiStressCount || 50);
  });
  elExampleList.appendChild(multiBtn);
}

function selectExample(id) {
  if (id === STRESS_TEMPLATE_ID) {
    selectStressPreset(state.stressPresetId || "1mb");
    return;
  }
  if (id === MULTI_STRESS_TEMPLATE_ID) {
    selectMultiStressPreset(state.multiStressCount || 50);
    return;
  }
  var found = null;
  for (var i = 0; i < EXAMPLES.length; i++) {
    if (EXAMPLES[i].id === id) {
      found = EXAMPLES[i];
      break;
    }
  }
  if (!found) return;
  multiStressSeq++;
  state.multiStressRunning = false;
  state.exampleId = found.id;
  state.stressMeta = null;
  state.files.tsx = found.tsx;
  state.files.css = found.css;
  if (state.view !== "playground") {
    switchView("playground");
  }
  loadActiveFileIntoEditor();
  renderExampleList();
  renderStressBar();
  clearConsole();
  compileAndRun();
}

function updateLineNumbers() {
  var text = elEditor.value || "";
  var count = text.split("\n").length;
  var lines = [];
  for (var i = 1; i <= count; i++) {
    lines.push(String(i));
  }
  elLineNumbers.textContent = lines.join("\n");
  elLineNumbers.scrollTop = elEditor.scrollTop;
}

function countLinesFast(str) {
  if (!str) return 1;
  var count = 1;
  for (var i = 0; i < str.length; i++) {
    if (str.charCodeAt(i) === 10) count++;
  }
  return count;
}

function updateEditorMeta() {
  var fullText = state.files[state.activeFile] || "";
  var lineCount =
    state.stressMeta && state.activeFile === "tsx" && fullText.length === state.stressMeta.tsx.length
      ? state.stressMeta.tsxLines
      : countLinesFast(fullText);
  var bytes =
    state.stressMeta && state.activeFile === "tsx" && fullText.length === state.stressMeta.tsx.length
      ? state.stressMeta.tsxBytes
      : state.stressMeta && state.activeFile === "css" && fullText.length === state.stressMeta.css.length
        ? state.stressMeta.cssBytes
        : new TextEncoder().encode(fullText).length;
  var modeTag = state.editorLargeMode
    ? state.lang === "zh"
      ? " · 大文件模式"
      : " · Large File"
    : "";
  elEditorMeta.textContent = lineCount.toLocaleString() + " " + t("lines") + " · " + formatSize(bytes) + modeTag;
}

function getDisplayTextForFile(fileKey, useMonaco) {
  var fullText = state.files[fileKey] || "";
  if (useMonaco) {
    // Monaco handles up to 20 MB+ natively via Piece Tree virtual scroll + Large File Mode
    return {
      truncated: false,
      largeMode: fullText.length >= MONACO_LARGE_FILE_BYTES,
      text: fullText,
    };
  }
  if (fullText.length > FALLBACK_TEXTAREA_TRUNCATE_BYTES) {
    var previewLines = fullText.split("\n").slice(0, 200).join("\n");
    return {
      truncated: true,
      largeMode: false,
      text:
        previewLines +
        "\n\n// ... [Preview truncated at 200 lines in fallback textarea; full " +
        formatSize(new TextEncoder().encode(fullText).length) +
        " payload is sent to esb-rs WASM] ...",
    };
  }
  return { truncated: false, largeMode: false, text: fullText };
}

function loadActiveFileIntoEditor() {
  var info = getDisplayTextForFile(state.activeFile, Boolean(monacoEditor));
  state.editorTruncated = info.truncated;
  state.editorLargeMode = info.largeMode;
  if (monacoEditor) {
    monacoEditor.setFile(state.activeFile, info.text, info.largeMode);
  } else {
    elEditor.value = info.text;
    elEditor.readOnly = info.truncated;
    elEditor.scrollTop = 0;
    updateLineNumbers();
  }
  updateEditorMeta();
  renderStressBar();
}

function switchFileTab(fileKey) {
  if (!state.editorTruncated && !state.editorLargeMode) {
    state.files[state.activeFile] = monacoEditor ? monacoEditor.getValue() : elEditor.value;
  }
  state.activeFile = fileKey;
  document.getElementById("tab-tsx").classList.toggle("active", fileKey === "tsx");
  document.getElementById("tab-css").classList.toggle("active", fileKey === "css");
  loadActiveFileIntoEditor();
}

function switchOutTab(tabKey) {
  state.activeOutTab = tabKey;
  document.getElementById("out-tab-preview").classList.toggle("active", tabKey === "preview");
  document.getElementById("out-tab-compiled").classList.toggle("active", tabKey === "compiled");
  document.getElementById("out-tab-console").classList.toggle("active", tabKey === "console");
  document.getElementById("panel-preview").classList.toggle("active", tabKey === "preview");
  document.getElementById("panel-compiled").classList.toggle("active", tabKey === "compiled");
  document.getElementById("panel-console").classList.toggle("active", tabKey === "console");
}

function switchView(viewName) {
  state.view = viewName;
  var isPlay = viewName === "playground";
  elViewPlayground.classList.toggle("hidden", !isPlay);
  elViewOverview.classList.toggle("hidden", isPlay);
  elPlaygroundActions.classList.toggle("hidden", !isPlay);
  document.getElementById("nav-playground").classList.toggle("active", isPlay);
  document.getElementById("nav-overview").classList.toggle("active", !isPlay);
  if (isPlay && monacoEditor) {
    setTimeout(function () { monacoEditor.layout(); }, 0);
  }
}

function updateConsoleBadge() {
  var total = state.consoleCount + state.compatIssues.length;
  elConsoleBadge.textContent = String(total);
  elConsoleBadge.classList.toggle("hidden", total === 0);
}

function clearConsole() {
  state.consoleCount = 0;
  updateConsoleBadge();
  elConsoleList.innerHTML = '<div class="console-empty">' + t("consoleEmpty") + "</div>";
}

function appendConsole(level, text) {
  if (state.consoleCount === 0) {
    elConsoleList.innerHTML = "";
  }
  state.consoleCount += 1;
  updateConsoleBadge();

  var row = document.createElement("div");
  row.className = "console-entry " + level;
  var prefix = level === "error" ? "[ERR] " : level === "warn" ? "[WARN] " : "> ";
  row.textContent = prefix + text;
  elConsoleList.appendChild(row);
  elConsoleList.scrollTop = elConsoleList.scrollHeight;
}

function sendToPreview(jsCode, cssCode) {
  var payload = { type: "preview-render", jsCode: jsCode, cssCode: cssCode };
  if (!state.previewReady || !elPreviewFrame.contentWindow) {
    state.pendingRender = payload;
    return;
  }
  elPreviewFrame.contentWindow.postMessage(payload, "*");
}

var compileSeq = 0;
var runCount = 0;
var runFlashTimer = null;

function setRunButtonState(mode) {
  var iconBox = document.getElementById("btn-run-icon");
  var span = elBtnRun.querySelector(".btn-run-label");
  if (!span) return;
  if (runFlashTimer) {
    clearTimeout(runFlashTimer);
    runFlashTimer = null;
  }
  elBtnRun.classList.remove("running", "flash-ok");
  if (mode === "running") {
    elBtnRun.classList.add("running");
    elBtnRun.disabled = true;
    if (iconBox) iconBox.innerHTML = ICONS.spinner;
    span.textContent = t("btnRunning");
  } else if (mode === "ok") {
    elBtnRun.disabled = false;
    elBtnRun.classList.add("flash-ok");
    if (iconBox) iconBox.innerHTML = ICONS.check;
    span.textContent = t("btnRanOk");
    runFlashTimer = setTimeout(function () {
      elBtnRun.classList.remove("flash-ok");
      if (iconBox) iconBox.innerHTML = ICONS.play;
      span.textContent = t("btnRun");
    }, 900);
  } else {
    elBtnRun.disabled = false;
    if (iconBox) iconBox.innerHTML = ICONS.play;
    span.textContent = t("btnRun");
  }
}

async function compileAndRun(manual) {
  if (!state.editorTruncated) {
    state.files[state.activeFile] = monacoEditor ? monacoEditor.getValue() : elEditor.value;
  }
  if (!state.wasmReady) return;

  var seq = ++compileSeq;
  var tsxSource = state.files.tsx;
  var cssSource = state.files.css;
  var target = state.target;
  var minify = state.minify;

  elPreviewMeta.textContent = "target: " + target + (minify ? " · minify" : "");
  elWasmDot.className = "dot loading";
  elTelemetryText.textContent = t("btnRunning");
  if (elPreviewLoader && elPreviewLoader.classList.contains("is-hidden") && tsxSource.length >= 400 * 1024) {
    elPreviewLoader.classList.add("is-compiling");
    elPreviewLoader.classList.remove("is-hidden");
  }
  if (manual) {
    setRunButtonState("running");
  }

  try {
    var tJs0 = nowMs();
    var esmRes = await transform(tsxSource, {
      loader: "tsx",
      format: "esm",
      target: target,
      minify: minify,
      sourcefile: "App.tsx",
    });
    var jsMs = roundMs(nowMs() - tJs0);

    var cssCode = "";
    var cssMs = 0;
    if (cssSource && cssSource.trim()) {
      var tCss0 = nowMs();
      var cssRes = await transform(cssSource, {
        loader: "css",
        target: target,
        minify: minify,
        sourcefile: "styles.css",
      });
      cssMs = roundMs(nowMs() - tCss0);
      cssCode = cssRes.code;
      if (!state.cssLoaded) {
        state.cssLoaded = true;
        elKernelCssStatus.textContent = t("cssReady");
        elKernelCssStatus.classList.add("ready");
      }
    }

    if (seq !== compileSeq) return;

    elErrorBar.classList.add("hidden");
    elErrorText.textContent = "";

    state.lastCompiledJs = esmRes.code;
    state.lastCompiledCss = cssCode;
    elCompiledJs.textContent =
      esmRes.code.length > COMPILED_TRUNCATE_CHARS
        ? esmRes.code.slice(0, COMPILED_TRUNCATE_CHARS) +
          "\n\n/* ... truncated display (total " +
          formatSize(new TextEncoder().encode(esmRes.code).length) +
          "; click Copy to copy full output) ... */"
        : esmRes.code;
    elCompiledCss.textContent =
      cssCode.length > COMPILED_TRUNCATE_CHARS
        ? cssCode.slice(0, COMPILED_TRUNCATE_CHARS) +
          "\n\n/* ... truncated display (total " +
          formatSize(new TextEncoder().encode(cssCode).length) +
          ") ... */"
        : cssCode || "/* (empty) */";

    var origJsBytes = new TextEncoder().encode(tsxSource).length;
    var outJsBytes = new TextEncoder().encode(esmRes.code).length;
    elStatJs.textContent = formatSize(origJsBytes) + " → " + formatSize(outJsBytes) + " · " + jsMs + " ms";

    var origCssBytes = new TextEncoder().encode(cssSource).length;
    var outCssBytes = new TextEncoder().encode(cssCode).length;
    elStatCss.textContent = formatSize(origCssBytes) + " → " + formatSize(outCssBytes) + " · " + cssMs + " ms";

    runCount += 1;
    var compiledAt = formatClockNow();
    var totalMs = roundMs(jsMs + cssMs);
    var totalInBytes = origJsBytes + origCssBytes;
    var mbPerSec = totalMs > 0 ? Math.round((totalInBytes / (1024 * 1024) / (totalMs / 1000)) * 10) / 10 : 0;
    elPreviewMeta.textContent = "target: " + target + (minify ? " · minify" : "") + " · " + compiledAt;
    elWasmDot.className = "dot";
    elTelemetryText.textContent =
      totalInBytes >= 100 * 1024
        ? "#" + runCount + " " + t("compileDone") + " " + totalMs + " ms (" + mbPerSec + " MB/s) · " + formatSize(totalInBytes) + " · " + compiledAt
        : "#" + runCount + " " + t("compileDone") + " " + totalMs + " ms · " + compiledAt;

    var pill = document.getElementById("telemetry-pill");
    if (pill) {
      pill.classList.add("flash");
      setTimeout(function () { pill.classList.remove("flash"); }, 500);
    }
    if (manual) {
      setRunButtonState("ok");
    }

    sendToPreview(esmRes.code, cssCode);
    runAsyncCompatAudit(esmRes.code, cssCode, target, seq);
  } catch (err) {
    if (seq !== compileSeq) return;
    var msg = String(err && err.message ? err.message : err);
    elErrorBar.classList.remove("hidden");
    elErrorText.textContent = msg;
    elWasmDot.className = "dot error";
    elTelemetryText.textContent = t("compileErr");
    hidePreviewLoader();
    if (manual) {
      setRunButtonState("idle");
    }
  }
}

// Lazy dev-only async MDN BCD compatibility audit (never blocks compilation or rendering)
var compatAuditModPromise = null;
function loadCompatAudit() {
  if (!compatAuditModPromise) {
    compatAuditModPromise = import("./wasm/compat-audit.mjs").catch(function (err) {
      compatAuditModPromise = null;
      throw err;
    });
  }
  return compatAuditModPromise;
}

function escapeHtmlSafe(s) {
  return String(s || "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function clearCompatAuditUi() {
  state.compatIssues = [];
  if (elCompatAuditBox) {
    elCompatAuditBox.classList.add("hidden");
    elCompatAuditBox.innerHTML = "";
  }
  if (monacoEditor && typeof monacoEditor.setCompatMarkers === "function") {
    monacoEditor.setCompatMarkers("tsx", []);
    monacoEditor.setCompatMarkers("css", []);
  }
  updateConsoleBadge();
}

function findFeatureTokenInSource(src, feature) {
  if (!src) return { line: 1, column: 1, length: 6 };
  var token = feature
    .replace(/^flexbox\s+/, "")
    .replace(/^(?:Array|String|Set)\.prototype\./, ".")
    .replace(/\(\)$/, "");
  var idx = src.indexOf(token);
  if (idx < 0) return { line: 1, column: 1, length: token.length || 6 };
  var before = src.slice(0, idx);
  var lines = before.split("\n");
  return {
    line: lines.length,
    column: lines[lines.length - 1].length + 1,
    length: token.length || 6,
  };
}

function renderCompatAuditUi(issues, target, bcdMeta) {
  state.compatIssues = issues || [];
  updateConsoleBadge();

  if (monacoEditor && typeof monacoEditor.setCompatMarkers === "function") {
    var tsxMarkers = [];
    var cssMarkers = [];
    for (var i = 0; i < state.compatIssues.length; i++) {
      var it = state.compatIssues[i];
      var isCss = it.file === "styles.css";
      var src = isCss ? state.files.css : state.files.tsx;
      var pos = findFeatureTokenInSource(src, it.feature);
      var marker = {
        line: pos.line,
        column: pos.column,
        length: pos.length,
        message:
          it.feature +
          " 需要 " +
          it.requires +
          "（当前 target=" +
          target +
          " · " +
          it.confidence +
          "）：" +
          it.suggestion,
      };
      if (isCss) cssMarkers.push(marker);
      else tsxMarkers.push(marker);
    }
    monacoEditor.setCompatMarkers("tsx", tsxMarkers);
    monacoEditor.setCompatMarkers("css", cssMarkers);
  }

  if (!elCompatAuditBox) return;
  if (state.compatIssues.length === 0) {
    elCompatAuditBox.classList.add("hidden");
    elCompatAuditBox.innerHTML = "";
    return;
  }

  var bcdVer = bcdMeta && bcdMeta.version ? "MDN BCD " + bcdMeta.version : "MDN BCD";
  var rowsHtml = state.compatIssues
    .map(function (it) {
      var mdnCell = it.mdn
        ? '<a class="compat-link" href="' + escapeHtmlSafe(it.mdn) + '" target="_blank" rel="noopener">MDN</a>'
        : "-";
      return (
        "<tr>" +
        "<td>" + escapeHtmlSafe(it.file) + "</td>" +
        "<td>" + escapeHtmlSafe(it.loc) + "</td>" +
        "<td>" + escapeHtmlSafe(it.feature) + "</td>" +
        '<td class="compat-req">' + escapeHtmlSafe(it.requires) + "</td>" +
        '<td><span class="compat-conf">' + escapeHtmlSafe(it.confidence) + "</span></td>" +
        "<td>" + escapeHtmlSafe(it.suggestion) + "</td>" +
        "<td>" + mdnCell + "</td>" +
        "</tr>"
      );
    })
    .join("");

  elCompatAuditBox.innerHTML =
    '<div class="compat-audit-head">' +
    '<span class="compat-audit-head-left">' +
    (ICONS.alert || "") +
    "检测到 " +
    state.compatIssues.length +
    " 处 target=" +
    escapeHtmlSafe(target) +
    " 兼容风险（已同步输出至浏览器 DevTools console.table）</span>" +
    '<span class="compat-audit-meta">' + escapeHtmlSafe(bcdVer) + " · 异步开发态</span>" +
    "</div>" +
    '<table class="compat-table">' +
    "<thead><tr><th>文件</th><th>位置</th><th>特性</th><th>最低要求</th><th>置信度</th><th>建议</th><th>文档</th></tr></thead>" +
    "<tbody>" + rowsHtml + "</tbody>" +
    "</table>";
  elCompatAuditBox.classList.remove("hidden");
}

function runAsyncCompatAudit(jsCode, cssCode, target, seq) {
  if (!state.compatAudit || state.editorLargeMode) {
    clearCompatAuditUi();
    return;
  }
  Promise.resolve()
    .then(loadCompatAudit)
    .then(function (mod) {
      if (seq !== compileSeq || !state.compatAudit) return;
      var jsIssues = mod.auditCompiledCode(jsCode, { loader: "js", target: target, file: "App.tsx" });
      var cssIssues = cssCode
        ? mod.auditCompiledCode(cssCode, { loader: "css", target: target, file: "styles.css" })
        : [];
      var all = jsIssues.concat(cssIssues);
      renderCompatAuditUi(all, target, mod.getBcdMeta());
      if (all.length > 0) {
        mod.logCompatAuditTable(all, { target: target });
      }
    })
    .catch(function () {
      // ignore optional dev audit failures
    });
}

// Debounced auto-run
var debounceTimer = null;
function scheduleAutoRun() {
  if (!state.autoRun) return;
  if (debounceTimer) clearTimeout(debounceTimer);
  debounceTimer = setTimeout(function () {
    compileAndRun();
  }, 280);
}

// Editor keyboard & scroll handlers
elEditor.addEventListener("input", function () {
  if (state.editorTruncated) return;
  state.files[state.activeFile] = elEditor.value;
  updateLineNumbers();
  updateEditorMeta();
  scheduleAutoRun();
});

elEditor.addEventListener("scroll", function () {
  elLineNumbers.scrollTop = elEditor.scrollTop;
});

elEditor.addEventListener("keydown", function (ev) {
  if ((ev.metaKey || ev.ctrlKey) && ev.key === "Enter") {
    ev.preventDefault();
    compileAndRun(true);
    return;
  }
  if (ev.key === "Tab") {
    ev.preventDefault();
    var start = elEditor.selectionStart;
    var end = elEditor.selectionEnd;
    var val = elEditor.value;
    elEditor.value = val.slice(0, start) + "  " + val.slice(end);
    elEditor.selectionStart = elEditor.selectionEnd = start + 2;
    state.files[state.activeFile] = elEditor.value;
    updateLineNumbers();
    updateEditorMeta();
    scheduleAutoRun();
  }
});

// UI controls
document.getElementById("tab-tsx").addEventListener("click", function () { switchFileTab("tsx"); });
document.getElementById("tab-css").addEventListener("click", function () { switchFileTab("css"); });
document.getElementById("out-tab-preview").addEventListener("click", function () { switchOutTab("preview"); });
document.getElementById("out-tab-compiled").addEventListener("click", function () { switchOutTab("compiled"); });
document.getElementById("out-tab-console").addEventListener("click", function () { switchOutTab("console"); });

document.getElementById("nav-playground").addEventListener("click", function () { switchView("playground"); });
document.getElementById("nav-overview").addEventListener("click", function () { switchView("overview"); });
document.getElementById("hero-go-playground").addEventListener("click", function () { switchView("playground"); });
document.getElementById("brand-link").addEventListener("click", function (ev) {
  ev.preventDefault();
  switchView("playground");
});

elBtnRun.addEventListener("click", function () {
  if (state.exampleId === MULTI_STRESS_TEMPLATE_ID) {
    executeMultiFileStress(true);
  } else {
    compileAndRun(true);
  }
});
elBtnReset.addEventListener("click", function () { selectExample(state.exampleId); });
elAutoRun.addEventListener("change", function () { state.autoRun = Boolean(elAutoRun.checked); });
elSelectTarget.addEventListener("change", function () {
  state.target = elSelectTarget.value;
  if (state.exampleId === MULTI_STRESS_TEMPLATE_ID) {
    executeMultiFileStress(false);
  } else {
    compileAndRun();
  }
});
elCheckMinify.addEventListener("change", function () {
  state.minify = Boolean(elCheckMinify.checked);
  if (state.exampleId === MULTI_STRESS_TEMPLATE_ID) {
    executeMultiFileStress(false);
  } else {
    compileAndRun();
  }
});
if (elBtnRunMultiStress) {
  elBtnRunMultiStress.addEventListener("click", function () {
    executeMultiFileStress(true);
  });
}
if (elCheckCompatAudit) {
  elCheckCompatAudit.addEventListener("change", function () {
    state.compatAudit = Boolean(elCheckCompatAudit.checked);
    if (!state.compatAudit) {
      clearCompatAuditUi();
    } else if (state.lastCompiledJs || state.lastCompiledCss) {
      runAsyncCompatAudit(state.lastCompiledJs, state.lastCompiledCss, state.target, compileSeq);
    }
  });
}
elBtnLang.addEventListener("click", function () {
  state.lang = state.lang === "zh" ? "en" : "zh";
  applyI18n();
  renderStressBar();
  if (state.exampleId === MULTI_STRESS_TEMPLATE_ID && state.multiStressReport && !state.multiStressRunning) {
    var bundle = buildMultiStressPreviewBundle(state.multiStressReport, runtimeReactVendorUrl, state.lang);
    sendToPreview(bundle.jsCode, bundle.cssCode);
  }
});

elBtnStressBench.addEventListener("click", async function () {
  if (!state.wasmReady) return;
  var tsxSource = state.files.tsx;
  var cssSource = state.files.css;
  var totalBytes = new TextEncoder().encode(tsxSource).length + new TextEncoder().encode(cssSource).length;
  var isHuge = totalBytes >= 8 * 1024 * 1024;
  var warmups = isHuge ? 1 : 2;
  var rounds = isHuge ? 5 : 10;

  elBtnStressBench.disabled = true;
  var benchLabel = elBtnStressBench.querySelector(".stress-bench-label");
  if (benchLabel) benchLabel.textContent = t("stressRunning");
  elStressBenchResult.classList.remove("hidden");
  elStressBenchResult.textContent =
    state.lang === "zh"
      ? "正在预热 " + warmups + " 轮（总输入 " + formatSize(totalBytes) + "）..."
      : "Warming up (" + warmups + " runs, " + formatSize(totalBytes) + ")...";

  try {
    var jsOpts = { loader: "tsx", format: "esm", target: state.target, minify: state.minify, sourcefile: "App.tsx" };
    var cssOpts = { loader: "css", target: state.target, minify: state.minify, sourcefile: "styles.css" };

    for (var w = 0; w < warmups; w++) {
      await transform(tsxSource, jsOpts);
      await transform(cssSource, cssOpts);
    }

    var times = [];
    for (var r = 0; r < rounds; r++) {
      elStressBenchResult.textContent =
        state.lang === "zh"
          ? "正在执行第 " + (r + 1) + " / " + rounds + " 轮压测（" + formatSize(totalBytes) + "）..."
          : "Running round " + (r + 1) + " / " + rounds + " (" + formatSize(totalBytes) + ")...";
      var t0 = nowMs();
      await transform(tsxSource, jsOpts);
      await transform(cssSource, cssOpts);
      times.push(nowMs() - t0);
    }
    times.sort(function (a, b) { return a - b; });
    var best = roundMs(times[0]);
    var mid = Math.floor(times.length / 2);
    var med = roundMs(times.length % 2 === 1 ? times[mid] : (times[mid - 1] + times[mid]) / 2);
    var p95 = roundMs(times[times.length - 1]);
    var mbps = med > 0 ? Math.round((totalBytes / (1024 * 1024) / (med / 1000)) * 10) / 10 : 0;

    elStressBenchResult.textContent =
      rounds +
      " 轮实测 (" +
      formatSize(totalBytes) +
      " · target=" +
      state.target +
      (state.minify ? " · minify" : "") +
      ") → Best: " +
      best +
      " ms | Median: " +
      med +
      " ms | Max: " +
      p95 +
      " ms | 吞吐: " +
      mbps +
      " MB/s";
  } catch (err) {
    elStressBenchResult.textContent = "Error: " + String(err && err.message ? err.message : err);
  } finally {
    elBtnStressBench.disabled = false;
    if (benchLabel) benchLabel.textContent = t("btnStressBench");
  }
});
document.getElementById("btn-clear-console").addEventListener("click", clearConsole);

function copyText(btn, text, origKey) {
  if (!navigator.clipboard || !text) return;
  navigator.clipboard.writeText(text).then(function () {
    btn.textContent = t("copied");
    setTimeout(function () {
      btn.textContent = t(origKey);
    }, 1200);
  }).catch(function () {});
}
document.getElementById("copy-js").addEventListener("click", function () {
  copyText(this, state.lastCompiledJs, "btnCopy");
});
document.getElementById("copy-css").addEventListener("click", function () {
  copyText(this, state.lastCompiledCss, "btnCopyCss");
});

// Resizable split handle
var isDragging = false;
elSplitHandle.addEventListener("mousedown", function () {
  isDragging = true;
  elSplitHandle.classList.add("dragging");
  elPreviewFrame.style.pointerEvents = "none";
});
window.addEventListener("mousemove", function (ev) {
  if (!isDragging) return;
  var rect = elViewPlayground.getBoundingClientRect();
  var pct = ((ev.clientX - rect.left) / rect.width) * 100;
  pct = Math.max(25, Math.min(75, pct));
  elEditorPane.style.width = pct + "%";
  if (monacoEditor) monacoEditor.layout();
});
window.addEventListener("mouseup", function () {
  if (!isDragging) return;
  isDragging = false;
  elSplitHandle.classList.remove("dragging");
  elPreviewFrame.style.pointerEvents = "";
});

function pingPreviewFrame() {
  if (state.previewReady) return;
  try {
    if (elPreviewFrame.contentWindow) {
      elPreviewFrame.contentWindow.postMessage({ type: "preview-ping" }, "*");
    }
  } catch (e) {
    // ignore
  }
}

elPreviewFrame.addEventListener("load", function () {
  pingPreviewFrame();
});

// Retry handshake briefly in case preview.html fired preview-ready before app.js attached its listener
var pingAttempts = 0;
var pingInterval = setInterval(function () {
  pingAttempts += 1;
  if (state.previewReady || pingAttempts > 20) {
    clearInterval(pingInterval);
    return;
  }
  pingPreviewFrame();
}, 120);

function hideEditorLoader() {
  if (elEditorLoader) {
    elEditorLoader.classList.add("is-hidden");
  }
}

function hidePreviewLoader() {
  if (elPreviewLoader) {
    elPreviewLoader.classList.add("is-hidden");
    elPreviewLoader.classList.remove("is-compiling");
  }
}

// Preview iframe messages
window.addEventListener("message", function (ev) {
  var data = ev.data;
  if (!data || !data.type) return;
  if (data.type === "preview-ready") {
    state.previewReady = true;
    clearInterval(pingInterval);
    if (state.pendingRender) {
      var p = state.pendingRender;
      state.pendingRender = null;
      sendToPreview(p.jsCode, p.cssCode);
    }
  } else if (data.type === "preview-rendered") {
    hidePreviewLoader();
  } else if (data.type === "preview-console") {
    appendConsole(data.level || "log", data.text || "");
  } else if (data.type === "preview-runtime-error") {
    hidePreviewLoader();
    appendConsole("error", data.message || "Runtime error");
  }
});
pingPreviewFrame();

// Upgrade editor progressively to Monaco (VS Code engine with React/JSX/CSS IntelliSense)
function bootMonaco() {
  var tsxInfo = getDisplayTextForFile("tsx", true);
  var cssInfo = getDisplayTextForFile("css", true);
  elMonacoHost.classList.remove("hidden");
  mountMonacoEditor({
    containerEl: elMonacoHost,
    initialFiles: { tsx: tsxInfo.text, css: cssInfo.text },
    activeFile: state.activeFile,
    onChange: function (fileKey, nextValue) {
      if (state.editorTruncated || state.editorLargeMode) return;
      state.files[fileKey] = nextValue;
      updateEditorMeta();
      scheduleAutoRun();
    },
    onRun: function () {
      compileAndRun(true);
    },
  })
    .then(function (instance) {
      monacoEditor = instance;
      elLineNumbers.classList.add("hidden");
      elEditor.classList.add("hidden");
      // Sync latest state in case user edited/switched template while Monaco was loading
      loadActiveFileIntoEditor();
      monacoEditor.layout();
      hideEditorLoader();
    })
    .catch(function () {
      // Keep native textarea fallback cleanly if Monaco fails to initialize
      elMonacoHost.classList.add("hidden");
      hideEditorLoader();
    });
}

// Boot esb-rs WASM kernel
async function boot() {
  applyI18n();
  loadActiveFileIntoEditor();
  bootMonaco();

  var t0 = nowMs();
  try {
    var base = new URL("./", window.location.href);
    var reactVendorUrl = new URL("./vendor/react.mjs", base).href;
    var runtimeVendorUrl = new URL("./vendor/runtime.mjs", base).href;
    runtimeReactVendorUrl = reactVendorUrl;
    runtimeImportMap = {
      react: reactVendorUrl,
      "react-dom": reactVendorUrl,
      "react-dom/client": reactVendorUrl,
      "<runtime>": runtimeVendorUrl,
    };
    await initialize({
      wasmURL: new URL("./wasm/esbuild-js.wasm", base).href,
      wasmCompatURL: new URL("./wasm/esbuild-js-compat.wasm", base).href,
      cssWasmURL: new URL("./wasm/esbuild-css.wasm", base).href,
      cssWasmCompatURL: new URL("./wasm/esbuild-css-compat.wasm", base).href,
      worker: true,
      workers: 1,
      workerURL: new URL("./wasm/worker.mjs", base).href,
      // Compile-time AST importMap rewrite: outputs Chrome 61+/80+ native URL-ESM directly (zero importmap / shim needed!)
      importMap: runtimeImportMap,
    });
    var bootMs = roundMs(nowMs() - t0);
    state.wasmReady = true;
    elKernelJsStatus.textContent = "773 KiB 就绪";
    elKernelJsStatus.title = "Initialized in " + bootMs + " ms";
    elKernelJsStatus.classList.add("ready");
    elWasmDot.className = "dot";
    await compileAndRun();
  } catch (err) {
    elWasmDot.className = "dot error";
    elTelemetryText.textContent = "WASM init failed";
    hidePreviewLoader();
    elErrorBar.classList.remove("hidden");
    elErrorText.textContent = String(err && err.message ? err.message : err);
  }
}

boot();
