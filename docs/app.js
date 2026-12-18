import { initialize, transform, supportsModernWasm } from "./wasm/browser.mjs";
import { EXAMPLES } from "./examples.js";

const I18N = {
  zh: {
    navPlayground: "⚡ 在线演练场",
    navOverview: "🏠 官网 & 性能",
    autoRun: "自动运行",
    btnReset: "↺ 重置",
    btnRun: "▶ 运行",
    sidebarExamples: "示例模板",
    sidebarOptions: "编译选项",
    optMinify: "开启 Minify 压缩",
    sidebarKernel: "WASM 内核状态",
    kernelTrack: "运行轨",
    kernelFoot: "比 Go esbuild.wasm (11.36 MiB) 缩小 15.06×",
    compileErrorTitle: "⚠️ 编译错误",
    tabPreview: "🖥️ 实时渲染",
    tabCompiled: "📦 编译产物",
    tabConsole: "📟 控制台",
    btnCopy: "复制 JS",
    btnCopyCss: "复制 CSS",
    copied: "已复制 ✓",
    consoleHint: "捕获右侧预览页的 console.log / 报错信息",
    btnClear: "清空",
    consoleEmpty: "暂无日志输出（在 TodoList 中添加任务试试）",
    heroTitle: "纯 Rust 重写的 esbuild 与 772 KiB 浏览器编译内核",
    heroDesc:
      "全部 29 个 Go 包 100% 移植，原生 CLI 产物与 Go 0.28.2 字节级一致且提速 1.26×–1.61×；浏览器端模块化 WASM 仅 772 KiB（比 Go 缩小 15.06×），支持 Chrome 80+ 双轨渐进增强与零拷贝多核编译。",
    heroBtnPlay: "⚡ 打开在线演练场",
    heroBtnGithub: "查看 GitHub 源码 ↗",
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
    cssReady: "358 KiB ✓",
    wasmLoading: "WASM 初始化中...",
    compileDone: "编译",
    compileErr: "编译出错",
    lines: "行",
  },
  en: {
    navPlayground: "⚡ Playground",
    navOverview: "🏠 Overview & Benchmarks",
    autoRun: "Auto-run",
    btnReset: "↺ Reset",
    btnRun: "▶ Run",
    sidebarExamples: "Examples",
    sidebarOptions: "Compiler Options",
    optMinify: "Minify Output",
    sidebarKernel: "WASM Kernel",
    kernelTrack: "Track",
    kernelFoot: "15.06× smaller than Go esbuild.wasm (11.36 MiB)",
    compileErrorTitle: "⚠️ Compile Error",
    tabPreview: "🖥️ Preview",
    tabCompiled: "📦 Compiled",
    tabConsole: "📟 Console",
    btnCopy: "Copy JS",
    btnCopyCss: "Copy CSS",
    copied: "Copied ✓",
    consoleHint: "Captures console.log & runtime errors from the preview",
    btnClear: "Clear",
    consoleEmpty: "No logs yet — try adding a task in TodoList",
    heroTitle: "Pure-Rust esbuild & 772 KiB Browser WASM Kernel",
    heroDesc:
      "All 29 Go packages ported 1:1 with byte-for-byte native parity (1.26×–1.61× faster CLI) and a modular 772 KiB browser WASM compiler (15.06× smaller than Go) with Chrome 80+ dual-track fallback.",
    heroBtnPlay: "⚡ Launch Live Playground",
    heroBtnGithub: "View on GitHub ↗",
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
    cssReady: "358 KiB ✓",
    wasmLoading: "Booting WASM...",
    compileDone: "Compiled",
    compileErr: "Compile error",
    lines: "Ln",
  },
};

const state = {
  lang: "zh",
  view: "playground",
  exampleId: EXAMPLES[0].id,
  activeFile: "tsx",
  activeOutTab: "preview",
  files: {
    tsx: EXAMPLES[0].tsx,
    css: EXAMPLES[0].css,
  },
  target: "chrome80",
  minify: false,
  autoRun: true,
  wasmReady: false,
  cssLoaded: false,
  previewReady: false,
  pendingRender: null,
  lastCompiledJs: "",
  lastCompiledCss: "",
  consoleCount: 0,
};

// DOM references
const elExampleList = document.getElementById("example-list");
const elEditor = document.getElementById("code-editor");
const elLineNumbers = document.getElementById("line-numbers");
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
const elSelectTarget = document.getElementById("select-target");
const elCheckMinify = document.getElementById("check-minify");
const elAutoRun = document.getElementById("autorun-checkbox");
const elBtnRun = document.getElementById("btn-run");
const elBtnReset = document.getElementById("btn-reset");
const elBtnLang = document.getElementById("btn-lang");
const elPlaygroundActions = document.getElementById("playground-actions");
const elViewPlayground = document.getElementById("view-playground");
const elViewOverview = document.getElementById("view-overview");
const elEditorPane = document.getElementById("editor-pane");
const elSplitHandle = document.getElementById("split-handle");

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
      ex.icon +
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
}

function selectExample(id) {
  var found = null;
  for (var i = 0; i < EXAMPLES.length; i++) {
    if (EXAMPLES[i].id === id) {
      found = EXAMPLES[i];
      break;
    }
  }
  if (!found) return;
  state.exampleId = found.id;
  state.files.tsx = found.tsx;
  state.files.css = found.css;
  if (state.view !== "playground") {
    switchView("playground");
  }
  loadActiveFileIntoEditor();
  renderExampleList();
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

function updateEditorMeta() {
  var text = elEditor.value || "";
  var lineCount = text.split("\n").length;
  var bytes = new TextEncoder().encode(text).length;
  elEditorMeta.textContent = lineCount + " " + t("lines") + " · " + bytes + " B";
}

function loadActiveFileIntoEditor() {
  elEditor.value = state.files[state.activeFile] || "";
  elEditor.scrollTop = 0;
  updateLineNumbers();
  updateEditorMeta();
}

function switchFileTab(fileKey) {
  state.files[state.activeFile] = elEditor.value;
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
}

function clearConsole() {
  state.consoleCount = 0;
  elConsoleBadge.textContent = "0";
  elConsoleBadge.classList.add("hidden");
  elConsoleList.innerHTML = '<div class="console-empty">' + t("consoleEmpty") + "</div>";
}

function appendConsole(level, text) {
  if (state.consoleCount === 0) {
    elConsoleList.innerHTML = "";
  }
  state.consoleCount += 1;
  elConsoleBadge.textContent = String(state.consoleCount);
  elConsoleBadge.classList.remove("hidden");

  var row = document.createElement("div");
  row.className = "console-entry " + level;
  var prefix = level === "error" ? "✖ " : level === "warn" ? "▲ " : "› ";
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
async function compileAndRun() {
  state.files[state.activeFile] = elEditor.value;
  if (!state.wasmReady) return;

  var seq = ++compileSeq;
  var tsxSource = state.files.tsx;
  var cssSource = state.files.css;
  var target = state.target;
  var minify = state.minify;

  elPreviewMeta.textContent = "target: " + target + (minify ? " · minify" : "");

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
    elCompiledJs.textContent = esmRes.code;
    elCompiledCss.textContent = cssCode || "/* (empty) */";

    var origJsBytes = new TextEncoder().encode(tsxSource).length;
    var outJsBytes = new TextEncoder().encode(esmRes.code).length;
    elStatJs.textContent = origJsBytes + " B → " + outJsBytes + " B · " + jsMs + " ms";

    var origCssBytes = new TextEncoder().encode(cssSource).length;
    var outCssBytes = new TextEncoder().encode(cssCode).length;
    elStatCss.textContent = origCssBytes + " B → " + outCssBytes + " B · " + cssMs + " ms";

    var totalMs = roundMs(jsMs + cssMs);
    elWasmDot.className = "dot";
    elTelemetryText.textContent = "🦀 " + t("compileDone") + " " + totalMs + " ms · JS 772 KiB";

    sendToPreview(esmRes.code, cssCode);
  } catch (err) {
    if (seq !== compileSeq) return;
    var msg = String(err && err.message ? err.message : err);
    elErrorBar.classList.remove("hidden");
    elErrorText.textContent = msg;
    elWasmDot.className = "dot error";
    elTelemetryText.textContent = "⚠️ " + t("compileErr");
  }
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
    compileAndRun();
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

elBtnRun.addEventListener("click", function () { compileAndRun(); });
elBtnReset.addEventListener("click", function () { selectExample(state.exampleId); });
elAutoRun.addEventListener("change", function () { state.autoRun = Boolean(elAutoRun.checked); });
elSelectTarget.addEventListener("change", function () {
  state.target = elSelectTarget.value;
  compileAndRun();
});
elCheckMinify.addEventListener("change", function () {
  state.minify = Boolean(elCheckMinify.checked);
  compileAndRun();
});
elBtnLang.addEventListener("click", function () {
  state.lang = state.lang === "zh" ? "en" : "zh";
  applyI18n();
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
});
window.addEventListener("mouseup", function () {
  if (!isDragging) return;
  isDragging = false;
  elSplitHandle.classList.remove("dragging");
  elPreviewFrame.style.pointerEvents = "";
});

// Preview iframe messages
window.addEventListener("message", function (ev) {
  var data = ev.data;
  if (!data || !data.type) return;
  if (data.type === "preview-ready") {
    state.previewReady = true;
    if (state.pendingRender) {
      var p = state.pendingRender;
      state.pendingRender = null;
      sendToPreview(p.jsCode, p.cssCode);
    }
  } else if (data.type === "preview-console") {
    appendConsole(data.level || "log", data.text || "");
  } else if (data.type === "preview-runtime-error") {
    appendConsole("error", data.message || "Runtime error");
  }
});

// Boot esb-rs WASM kernel
async function boot() {
  applyI18n();
  loadActiveFileIntoEditor();

  var t0 = nowMs();
  try {
    var base = new URL("./", window.location.href);
    await initialize({
      wasmURL: new URL("./wasm/esbuild-js.wasm", base).href,
      wasmCompatURL: new URL("./wasm/esbuild-js-compat.wasm", base).href,
      cssWasmURL: new URL("./wasm/esbuild-css.wasm", base).href,
      cssWasmCompatURL: new URL("./wasm/esbuild-css-compat.wasm", base).href,
      worker: true,
      workers: 1,
      workerURL: new URL("./wasm/worker.mjs", base).href,
    });
    var bootMs = roundMs(nowMs() - t0);
    state.wasmReady = true;
    elKernelJsStatus.textContent = "772 KiB ✓";
    elKernelJsStatus.title = "Initialized in " + bootMs + " ms";
    elKernelJsStatus.classList.add("ready");
    elWasmDot.className = "dot";
    await compileAndRun();
  } catch (err) {
    elWasmDot.className = "dot error";
    elTelemetryText.textContent = "WASM init failed";
    elErrorBar.classList.remove("hidden");
    elErrorText.textContent = String(err && err.message ? err.message : err);
  }
}

boot();
