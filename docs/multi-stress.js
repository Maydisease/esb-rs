// Real Multi-File HTTP Fetch + Persistent Multi-Worker WASM Pool Stress Engine
// Chrome 80+ compatible, zero external CDN dependencies, zero emojis.

import { encodeFlags, encodeConfig, supportsModernWasm } from "./wasm/browser.mjs";

export const MULTI_STRESS_PRESETS = [
  { id: "20", count: 20, labelZh: "20 文件", labelEn: "20 files" },
  { id: "50", count: 50, labelZh: "50 文件", labelEn: "50 files" },
  { id: "100", count: 100, labelZh: "100 文件", labelEn: "100 files" },
  { id: "200", count: 200, labelZh: "200 文件", labelEn: "200 files" },
  { id: "500", count: 500, labelZh: "500 文件", labelEn: "500 files" },
];

export function getDefaultPoolSize() {
  var cores =
    typeof navigator !== "undefined" && navigator.hardwareConcurrency
      ? navigator.hardwareConcurrency
      : 4;
  return Math.max(2, Math.min(cores, 8));
}

function nowMs() {
  return typeof performance !== "undefined" && typeof performance.now === "function"
    ? performance.now()
    : Date.now();
}

function round1(n) {
  return Math.round(n * 10) / 10;
}

function round2(n) {
  return Math.round(n * 100) / 100;
}

function percentile(sorted, p) {
  if (!sorted.length) return 0;
  var idx = Math.min(sorted.length - 1, Math.max(0, Math.floor((sorted.length - 1) * p)));
  return sorted[idx];
}

// Cached manifest + persistent multi-worker WASM pool
var manifestPromise = null;
var poolInitPromise = null;
var poolSlots = [];
var msgSeq = 1;
var runCounter = 0;

async function loadManifest() {
  if (!manifestPromise) {
    var base = new URL("./", window.location.href);
    var url = new URL("./stress-files/manifest.json", base).href;
    manifestPromise = fetch(url, { cache: "no-cache" })
      .then(function (resp) {
        if (!resp.ok) throw new Error("Failed to load stress-files/manifest.json (" + resp.status + ")");
        return resp.json();
      })
      .catch(function (err) {
        manifestPromise = null;
        throw err;
      });
  }
  return manifestPromise;
}

async function compileWasmUrl(url) {
  var resp = await fetch(url);
  if (!resp.ok) throw new Error("Failed to fetch WASM (" + resp.status + "): " + url);
  if (typeof WebAssembly.compileStreaming === "function") {
    try {
      return await WebAssembly.compileStreaming(resp.clone());
    } catch (e) {
      // Fallback if server MIME type isn't application/wasm
    }
  }
  return WebAssembly.compile(await resp.arrayBuffer());
}

function createWorkerSlot(workerUrl, jsMod, cssMod, workerIdx) {
  return new Promise(function (resolve, reject) {
    var w = new Worker(workerUrl, { type: "module" });
    var slot = {
      index: workerIdx,
      worker: w,
      pending: new Map(),
      jsReady: false,
      cssReady: false,
    };

    w.onerror = function (ev) {
      reject(new Error("Worker #" + (workerIdx + 1) + " error: " + (ev.message || "unknown")));
    };

    w.onmessage = function (ev) {
      var msg = ev.data;
      if (msg.type === "ready") {
        slot.jsReady = true;
        var cssId = msgSeq++;
        slot.pending.set(cssId, {
          resolve: function () {
            slot.cssReady = true;
            resolve(slot);
          },
          reject: reject,
        });
        w.postMessage({ type: "init-css", id: cssId, module: cssMod });
        return;
      }
      if (msg.type === "init-error") {
        reject(new Error(msg.error || "WASM worker init failed"));
        return;
      }
      var cb = slot.pending.get(msg.id);
      if (!cb) return;
      slot.pending.delete(msg.id);
      if (msg.type === "css-ready") {
        cb.resolve();
      } else if (msg.type === "result") {
        cb.resolve(msg);
      } else {
        cb.reject(new Error(msg.error || "Transform error"));
      }
    };

    w.postMessage({ type: "init", module: jsMod });
  });
}

function sendTransformToSlot(slot, bytes, sourcefile, config, flags) {
  return new Promise(function (resolve, reject) {
    var id = msgSeq++;
    slot.pending.set(id, { resolve: resolve, reject: reject });
    // Pass Uint8Array without transferring so the same buffer can be reused across 1-core and N-core runs
    slot.worker.postMessage({
      type: "transform",
      id: id,
      inputBytes: bytes,
      sourcefile: sourcefile,
      config: config,
      flags: flags,
      rawBytes: true,
    });
  });
}

async function ensureWorkerPool(poolSize) {
  if (poolInitPromise) {
    await poolInitPromise;
    return poolSlots;
  }

  poolInitPromise = (async function () {
    var base = new URL("./", window.location.href);
    var modern = supportsModernWasm();
    var jsUrl = new URL(modern ? "./wasm/esbuild-js.wasm" : "./wasm/esbuild-js-compat.wasm", base).href;
    var cssUrl = new URL(modern ? "./wasm/esbuild-css.wasm" : "./wasm/esbuild-css-compat.wasm", base).href;
    var workerUrl = new URL("./wasm/worker.mjs", base).href;

    var mods = await Promise.all([compileWasmUrl(jsUrl), compileWasmUrl(cssUrl)]);
    var jsMod = mods[0];
    var cssMod = mods[1];

    var creators = [];
    for (var i = 0; i < poolSize; i++) {
      creators.push(createWorkerSlot(workerUrl, jsMod, cssMod, i));
    }
    poolSlots = await Promise.all(creators);

    // Warm up every worker once so JIT tier-up doesn't skew 1-core vs N-core comparison
    var enc = new TextEncoder();
    var warmJs = enc.encode("export const warm: number = 1;\n");
    var warmCss = enc.encode(".w { &:hover { color: #f97316; } }\n");
    var warmJsFlags = encodeFlags({ loader: "tsx", format: "esm", target: "chrome80" });
    var warmCssFlags = encodeFlags({ loader: "css", target: "chrome80" });
    var warmCfg = encodeConfig({ target: "chrome80" });

    await Promise.all(
      poolSlots.map(function (slot) {
        return sendTransformToSlot(slot, warmJs, "warm.tsx", warmCfg, warmJsFlags).then(function () {
          return sendTransformToSlot(slot, warmCss, "warm.css", warmCfg, warmCssFlags);
        });
      })
    );
    return poolSlots;
  })().catch(function (err) {
    poolInitPromise = null;
    throw err;
  });

  return poolInitPromise;
}

async function fetchStressBatch(count, onProgress) {
  var manifest = await loadManifest();
  var tsxPool = Array.isArray(manifest.tsx)
    ? manifest.tsx.map(function (f) {
        return { name: f.name, bytes: f.bytes, lines: f.lines, loader: "tsx" };
      })
    : (manifest.files || []).filter(function (f) {
        return f.loader === "tsx";
      });
  var cssPool = Array.isArray(manifest.css)
    ? manifest.css.map(function (f) {
        return { name: f.name, bytes: f.bytes, lines: f.lines, loader: "css" };
      })
    : (manifest.files || []).filter(function (f) {
        return f.loader === "css";
      });
  var totalStaticCount = tsxPool.length + cssPool.length;

  var base = new URL("./", window.location.href);
  var runId = Date.now().toString(36) + "-" + (++runCounter);
  var tsxCount = Math.round(count * 0.8);
  var cssCount = count - tsxCount;

  // Interleave TSX & CSS realistically (4 TSX then 1 CSS)
  var plan = [];
  var ti = 0;
  var ci = 0;
  for (var idx = 0; idx < count; idx++) {
    var pickCss = ci < cssCount && (ti >= tsxCount || idx % 5 === 4);
    var src = pickCss ? cssPool[ci % cssPool.length] : tsxPool[ti % tsxPool.length];
    if (pickCss) ci++;
    else ti++;

    var seqStr = String(idx + 1).padStart(3, "0");
    var relPath = "./stress-files/" + src.name + "?run=" + runId + "&seq=" + seqStr;
    var fullUrl = new URL(relPath, base).href;
    plan.push({
      seq: idx + 1,
      name: src.name,
      displayName: count > totalStaticCount ? src.name + " #" + seqStr : src.name,
      loader: src.loader,
      relPath: relPath,
      url: fullUrl,
    });
  }

  var results = new Array(count);
  var nextIdx = 0;
  var doneCount = 0;
  var concurrency = Math.min(32, count);
  var tFetchStart = nowMs();

  async function fetchWorker() {
    while (true) {
      var i = nextIdx++;
      if (i >= count) break;
      var item = plan[i];
      var t0 = nowMs();
      var resp = await fetch(item.url, { cache: "no-store" });
      if (!resp.ok) {
        throw new Error("HTTP " + resp.status + " fetching " + item.relPath);
      }
      var buf = await resp.arrayBuffer();
      var bytes = new Uint8Array(buf);
      var fMs = nowMs() - t0;

      results[i] = {
        seq: item.seq,
        name: item.name,
        displayName: item.displayName,
        loader: item.loader,
        relPath: item.relPath,
        status: resp.status,
        bytes: bytes,
        inBytes: bytes.byteLength,
        fetchMs: fMs,
      };
      doneCount++;
      if (onProgress && (doneCount % 10 === 0 || doneCount === count)) {
        onProgress({
          phase: "fetch",
          done: doneCount,
          total: count,
        });
      }
    }
  }

  var runners = [];
  for (var c = 0; c < concurrency; c++) {
    runners.push(fetchWorker());
  }
  await Promise.all(runners);
  var fetchWallMs = nowMs() - tFetchStart;

  var totalBytes = 0;
  for (var k = 0; k < results.length; k++) {
    totalBytes += results[k].inBytes;
  }

  var dec = new TextDecoder();
  var firstTsx = results.find(function (r) {
    return r.loader === "tsx";
  });
  var firstCss = results.find(function (r) {
    return r.loader === "css";
  });

  return {
    runId: runId,
    files: results,
    fetchWallMs: fetchWallMs,
    totalBytes: totalBytes,
    tsxCount: tsxCount,
    cssCount: cssCount,
    sampleTsxName: firstTsx ? firstTsx.name : "mod-001.tsx",
    sampleCssName: firstCss ? firstCss.name : "style-001.css",
    sampleTsxSource: firstTsx ? dec.decode(firstTsx.bytes) : "",
    sampleCssSource: firstCss ? dec.decode(firstCss.bytes) : "",
  };
}

async function runPoolBatch(files, activeSlots, opts, onProgress, phaseName) {
  var jsFlags = encodeFlags({
    loader: "tsx",
    format: "esm",
    target: opts.target,
    minify: opts.minify,
  });
  var cssFlags = encodeFlags({
    loader: "css",
    target: opts.target,
    minify: opts.minify,
  });
  var jsConfig = encodeConfig({ target: opts.target, importMap: opts.importMap });
  var cssConfig = encodeConfig({ target: opts.target });

  var count = files.length;
  var nextIdx = 0;
  var doneCount = 0;
  var perFileMs = new Array(count);
  var outBytesArr = new Array(count);
  var workerIdArr = new Array(count);
  var perWorkerCounts = new Array(activeSlots.length).fill(0);
  var totalOutBytes = 0;
  var sampleJsBytes = null;
  var sampleCssBytes = null;

  var tStart = nowMs();

  async function workerLoop(slot, localSlotIdx) {
    while (true) {
      var i = nextIdx++;
      if (i >= count) break;
      var f = files[i];
      var isCss = f.loader === "css";
      var t0 = nowMs();
      var res = await sendTransformToSlot(
        slot,
        f.bytes,
        f.name,
        isCss ? cssConfig : jsConfig,
        isCss ? cssFlags : jsFlags
      );
      var elapsed = nowMs() - t0;
      var outLen = res.codeBytes ? res.codeBytes.byteLength : 0;

      perFileMs[i] = elapsed;
      outBytesArr[i] = outLen;
      workerIdArr[i] = localSlotIdx + 1;
      perWorkerCounts[localSlotIdx]++;
      totalOutBytes += outLen;

      if (!isCss && !sampleJsBytes && res.codeBytes) {
        sampleJsBytes = res.codeBytes;
      } else if (isCss && !sampleCssBytes && res.codeBytes) {
        sampleCssBytes = res.codeBytes;
      }

      doneCount++;
      if (onProgress && (doneCount % 10 === 0 || doneCount === count)) {
        onProgress({
          phase: phaseName,
          done: doneCount,
          total: count,
        });
      }
    }
  }

  await Promise.all(
    activeSlots.map(function (slot, idx) {
      return workerLoop(slot, idx);
    })
  );

  var wallMs = nowMs() - tStart;
  var sorted = perFileMs.slice().sort(function (a, b) {
    return a - b;
  });

  var totalInBytes = 0;
  for (var j = 0; j < count; j++) totalInBytes += files[j].inBytes;
  var secs = wallMs / 1000;

  return {
    workers: activeSlots.length,
    wallMs: wallMs,
    filesPerSec: secs > 0 ? count / secs : 0,
    mbPerSec: secs > 0 ? totalInBytes / (1024 * 1024) / secs : 0,
    p50Ms: percentile(sorted, 0.5),
    p95Ms: percentile(sorted, 0.95),
    maxMs: sorted.length ? sorted[sorted.length - 1] : 0,
    totalOutBytes: totalOutBytes,
    perWorkerCounts: perWorkerCounts,
    perFileMs: perFileMs,
    outBytesArr: outBytesArr,
    workerIdArr: workerIdArr,
    sampleJsBytes: sampleJsBytes,
    sampleCssBytes: sampleCssBytes,
  };
}

/**
 * Runs a full real-HTTP multi-file stress benchmark:
 * 1) Real concurrent HTTP fetch() of N static .tsx & .css files (all visible in Chrome Network!)
 * 2) Persistent 1-Worker single-core pure WASM compile benchmark
 * 3) Persistent Multi-Worker pool (N cores) pure WASM compile benchmark
 */
export async function runMultiFileStress(options) {
  var tAllStart = nowMs();
  var count = options.count || 50;
  var target = options.target || "chrome80";
  var minify = Boolean(options.minify);
  var importMap = options.importMap || null;
  var onProgress = options.onProgress || null;
  var poolSize = getDefaultPoolSize();

  if (onProgress) onProgress({ phase: "pool-init", done: 0, total: poolSize });
  var slots = await ensureWorkerPool(poolSize);

  if (onProgress) onProgress({ phase: "fetch", done: 0, total: count });
  var fetched = await fetchStressBatch(count, onProgress);

  var compileOpts = { target: target, minify: minify, importMap: importMap };

  if (onProgress) onProgress({ phase: "single", done: 0, total: count });
  var singleRes = await runPoolBatch(fetched.files, [slots[0]], compileOpts, onProgress, "single");

  if (onProgress) onProgress({ phase: "multi", done: 0, total: count });
  var multiRes = await runPoolBatch(fetched.files, slots, compileOpts, onProgress, "multi");

  var totalWallMs = nowMs() - tAllStart;
  var speedup = multiRes.wallMs > 0 ? singleRes.wallMs / multiRes.wallMs : 1;
  var dec = new TextDecoder();

  var tsxBytesTotal = 0;
  var cssBytesTotal = 0;
  for (var fi = 0; fi < fetched.files.length; fi++) {
    if (fetched.files[fi].loader === "css") cssBytesTotal += fetched.files[fi].inBytes;
    else tsxBytesTotal += fetched.files[fi].inBytes;
  }
  var avgTsxBytes = fetched.tsxCount > 0 ? Math.round(tsxBytesTotal / fetched.tsxCount) : 0;
  var avgCssBytes = fetched.cssCount > 0 ? Math.round(cssBytesTotal / fetched.cssCount) : 0;
  var e2eMs = fetched.fetchWallMs + multiRes.wallMs;
  var fetchPct = e2eMs > 0 ? round1((fetched.fetchWallMs / e2eMs) * 100) : 0;
  var compilePct = e2eMs > 0 ? round1(100 - fetchPct) : 0;

  var fileRows = fetched.files.map(function (f, i) {
    return {
      seq: f.seq,
      name: f.displayName,
      relPath: f.relPath,
      loader: f.loader,
      status: f.status,
      inBytes: f.inBytes,
      outBytes: multiRes.outBytesArr[i],
      fetchMs: round2(f.fetchMs),
      singleCompileMs: round2(singleRes.perFileMs[i]),
      multiCompileMs: round2(multiRes.perFileMs[i]),
      workerId: multiRes.workerIdArr[i],
    };
  });

  var finishedAt = new Date();
  var clock =
    String(finishedAt.getHours()).padStart(2, "0") +
    ":" +
    String(finishedAt.getMinutes()).padStart(2, "0") +
    ":" +
    String(finishedAt.getSeconds()).padStart(2, "0");

  return {
    runId: fetched.runId,
    clock: clock,
    count: count,
    tsxCount: fetched.tsxCount,
    cssCount: fetched.cssCount,
    target: target,
    minify: minify,
    track: supportsModernWasm() ? "SIMD128" : "Chrome 80 Compat",
    poolSize: poolSize,
    totalInBytes: fetched.totalBytes,
    totalOutBytes: multiRes.totalOutBytes,
    avgFileBytes: Math.round(fetched.totalBytes / count),
    avgTsxBytes: avgTsxBytes,
    avgCssBytes: avgCssBytes,
    fetchWallMs: round1(fetched.fetchWallMs),
    fetchPct: fetchPct,
    compilePct: compilePct,
    totalWallMs: round1(totalWallMs),
    single: {
      workers: 1,
      wallMs: round1(singleRes.wallMs),
      filesPerSec: round1(singleRes.filesPerSec),
      mbPerSec: round1(singleRes.mbPerSec),
      p50Ms: round2(singleRes.p50Ms),
      p95Ms: round2(singleRes.p95Ms),
    },
    multi: {
      workers: multiRes.workers,
      wallMs: round1(multiRes.wallMs),
      filesPerSec: round1(multiRes.filesPerSec),
      mbPerSec: round1(multiRes.mbPerSec),
      p50Ms: round2(multiRes.p50Ms),
      p95Ms: round2(multiRes.p95Ms),
      perWorkerCounts: multiRes.perWorkerCounts,
    },
    speedup: round2(speedup),
    e2eMs: round1(e2eMs),
    sampleTsxName: fetched.sampleTsxName,
    sampleCssName: fetched.sampleCssName,
    sampleTsxSource: fetched.sampleTsxSource,
    sampleCssSource: fetched.sampleCssSource,
    sampleCompiledJs: multiRes.sampleJsBytes ? dec.decode(multiRes.sampleJsBytes) : "",
    sampleCompiledCss: multiRes.sampleCssBytes ? dec.decode(multiRes.sampleCssBytes) : "",
    fileRows: fileRows,
  };
}

/**
 * Generates a self-contained ESM React dashboard module (compiled-ready JS + CSS)
 * rendered inside preview.html so the user sees live interactive multi-file metrics,
 * 1-core vs N-core speedup bars, per-worker load distribution, and all real HTTP files.
 */
export function buildMultiStressPreviewBundle(report, reactVendorUrl, lang) {
  var isZh = lang !== "en";
  var dataJson = JSON.stringify({
    clock: report.clock,
    count: report.count,
    tsxCount: report.tsxCount,
    cssCount: report.cssCount,
    target: report.target,
    minify: report.minify,
    track: report.track,
    poolSize: report.poolSize,
    totalInBytes: report.totalInBytes,
    totalOutBytes: report.totalOutBytes,
    avgFileBytes: report.avgFileBytes,
    avgTsxBytes: report.avgTsxBytes,
    avgCssBytes: report.avgCssBytes,
    fetchWallMs: report.fetchWallMs,
    fetchPct: report.fetchPct,
    compilePct: report.compilePct,
    totalWallMs: report.totalWallMs,
    single: report.single,
    multi: report.multi,
    speedup: report.speedup,
    e2eMs: report.e2eMs,
    fileRows: report.fileRows,
  });

  var jsCode =
    'import React, { useState, useMemo } from "' +
    reactVendorUrl +
    '";\n' +
    "const REPORT = " +
    dataJson +
    ";\n" +
    "const IS_ZH = " +
    (isZh ? "true" : "false") +
    ";\n" +
    `
function fmtSize(b) {
  if (b >= 1048576) return (b / 1048576).toFixed(2) + " MiB";
  if (b >= 1024) return (b / 1024).toFixed(1) + " KiB";
  return b + " B";
}

function IconLayers() {
  return React.createElement("svg", { width: 18, height: 18, viewBox: "0 0 24 24", fill: "none", stroke: "#ea580c", strokeWidth: 2, strokeLinecap: "round", strokeLinejoin: "round" },
    React.createElement("polygon", { points: "12 2 2 7 12 12 22 7 12 2" }),
    React.createElement("polyline", { points: "2 17 12 22 22 17" }),
    React.createElement("polyline", { points: "2 12 12 17 22 12" })
  );
}

function IconNet() {
  return React.createElement("svg", { width: 14, height: 14, viewBox: "0 0 24 24", fill: "none", stroke: "#0284c7", strokeWidth: 2, strokeLinecap: "round", strokeLinejoin: "round" },
    React.createElement("circle", { cx: 12, cy: 12, r: 10 }),
    React.createElement("line", { x1: 2, y1: 12, x2: 22, y2: 12 }),
    React.createElement("path", { d: "M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z" })
  );
}

function IconBolt() {
  return React.createElement("svg", { width: 14, height: 14, viewBox: "0 0 24 24", fill: "none", stroke: "#16a34a", strokeWidth: 2.2, strokeLinecap: "round", strokeLinejoin: "round" },
    React.createElement("polygon", { points: "13 2 3 14 12 14 11 22 21 10 12 10 13 2" })
  );
}

export default function MultiStressDashboard() {
  const [filter, setFilter] = useState("all");
  const [query, setQuery] = useState("");
  const [pageSize, setPageSize] = useState(50);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return REPORT.fileRows.filter((row) => {
      if (filter !== "all" && row.loader !== filter) return false;
      if (q && row.name.toLowerCase().indexOf(q) < 0) return false;
      return true;
    });
  }, [filter, query]);

  const visible = filtered.slice(0, pageSize);
  const maxBarMs = Math.max(REPORT.single.wallMs, REPORT.multi.wallMs, 1);
  const singlePct = Math.max(8, Math.round((REPORT.single.wallMs / maxBarMs) * 100));
  const multiPct = Math.max(8, Math.round((REPORT.multi.wallMs / maxBarMs) * 100));
  const maxWorkerCount = Math.max.apply(null, REPORT.multi.perWorkerCounts.concat([1]));

  return React.createElement("div", { className: "ms-page" },
    React.createElement("div", { className: "ms-shell" },
      React.createElement("header", { className: "ms-head" },
        React.createElement("div", null,
          React.createElement("h1", { className: "ms-title" },
            React.createElement(IconLayers, null),
            React.createElement("span", null, IS_ZH ? "多文件并发压测实测报告" : "Multi-File Concurrent Stress Report")
          ),
          React.createElement("p", { className: "ms-sub" },
            IS_ZH
              ? "总大小 " + fmtSize(REPORT.totalInBytes) + " = " + fmtSize(REPORT.avgTsxBytes) + " × " + REPORT.tsxCount + " TSX + " + fmtSize(REPORT.avgCssBytes) + " × " + REPORT.cssCount + " CSS（均 " + fmtSize(REPORT.avgFileBytes) + " × " + REPORT.count + " 文件）"
              : "Total " + fmtSize(REPORT.totalInBytes) + " = " + fmtSize(REPORT.avgTsxBytes) + " × " + REPORT.tsxCount + " TSX + " + fmtSize(REPORT.avgCssBytes) + " × " + REPORT.cssCount + " CSS (avg " + fmtSize(REPORT.avgFileBytes) + " × " + REPORT.count + " files)"
          )
        ),
        React.createElement("div", { className: "ms-meta-pill" },
          React.createElement("span", { className: "ms-tag" }, REPORT.track),
          React.createElement("span", { className: "ms-tag" }, "target=" + REPORT.target + (REPORT.minify ? " · minify" : "")),
          React.createElement("span", { className: "ms-clock" }, REPORT.clock)
        )
      ),

      React.createElement("section", { className: "ms-summary-card" },
        React.createElement("div", { className: "ms-summary-grid" },
          React.createElement("div", { className: "ms-summary-col" },
            React.createElement("div", { className: "ms-summary-lbl" },
              IS_ZH ? "总耗时（HTTP 拉取 + " + REPORT.poolSize + " 核编译）" : "Total Time (HTTP Fetch + " + REPORT.poolSize + "-Core Compile)"
            ),
            React.createElement("div", { className: "ms-summary-num ms-orange" }, REPORT.e2eMs + " ms"),
            React.createElement("div", { className: "ms-summary-formula" },
              IS_ZH
                ? "HTTP 拉取 " + REPORT.fetchWallMs + " ms (" + REPORT.fetchPct + "%) + " + REPORT.poolSize + " 核编译 " + REPORT.multi.wallMs + " ms (" + REPORT.compilePct + "%)"
                : "HTTP " + REPORT.fetchWallMs + " ms (" + REPORT.fetchPct + "%) + " + REPORT.poolSize + "W Compile " + REPORT.multi.wallMs + " ms (" + REPORT.compilePct + "%)"
            )
          ),
          React.createElement("div", { className: "ms-summary-col ms-summary-div" },
            React.createElement("div", { className: "ms-summary-lbl" },
              IS_ZH ? "总大小（单个大小 × 数量）" : "Total Size (Avg Size × Count)"
            ),
            React.createElement("div", { className: "ms-summary-num ms-slate" }, fmtSize(REPORT.totalInBytes)),
            React.createElement("div", { className: "ms-summary-formula" },
              IS_ZH
                ? fmtSize(REPORT.avgFileBytes) + " × " + REPORT.count + " 文件（" + fmtSize(REPORT.avgTsxBytes) + " × " + REPORT.tsxCount + " TSX + " + fmtSize(REPORT.avgCssBytes) + " × " + REPORT.cssCount + " CSS）"
                : fmtSize(REPORT.avgFileBytes) + " × " + REPORT.count + " files (" + fmtSize(REPORT.avgTsxBytes) + " × " + REPORT.tsxCount + " TSX + " + fmtSize(REPORT.avgCssBytes) + " × " + REPORT.cssCount + " CSS)"
            )
          )
        ),
        React.createElement("div", { className: "ms-ratio-wrap" },
          React.createElement("div", { className: "ms-ratio-bar" },
            React.createElement("div", { className: "ms-ratio-net", style: { width: Math.max(2, REPORT.fetchPct) + "%" } }),
            React.createElement("div", { className: "ms-ratio-cmp", style: { width: Math.max(2, REPORT.compilePct) + "%" } })
          ),
          React.createElement("div", { className: "ms-ratio-legend" },
            React.createElement("span", null,
              React.createElement("i", { className: "ms-dot-net" }),
              IS_ZH ? "网络拉取 " + REPORT.fetchPct + "%" : "Network " + REPORT.fetchPct + "%",
              "  ",
              React.createElement("i", { className: "ms-dot-cmp" }),
              IS_ZH ? "WASM 编译 " + REPORT.compilePct + "%" : "WASM Compile " + REPORT.compilePct + "%"
            ),
            React.createElement("span", { className: "ms-muted" },
              IS_ZH ? "压测全程耗时 " + REPORT.totalWallMs + " ms（含 1 核对比）" : "Full bench wall " + REPORT.totalWallMs + " ms (incl. 1W)"
            )
          )
        )
      ),

      React.createElement("div", { className: "ms-net-banner" },
        React.createElement(IconNet, null),
        React.createElement("span", null,
          IS_ZH
            ? "全部 " + REPORT.count + " 个独立 .tsx / .css 文件均走真实 HTTP GET (no-store)，打开 Chrome F12 Network 面板可逐条核验 200 OK。"
            : "All " + REPORT.count + " standalone .tsx / .css files fetched via real HTTP GET (no-store). Open Chrome DevTools Network to inspect every 200 OK."
        )
      ),

      React.createElement("section", { className: "ms-kpi-grid" },
        React.createElement("div", { className: "ms-kpi" },
          React.createElement("div", { className: "ms-kpi-label" }, IS_ZH ? "HTTP 并发拉取" : "HTTP Fetch"),
          React.createElement("div", { className: "ms-kpi-val ms-blue" }, REPORT.fetchWallMs + " ms"),
          React.createElement("div", { className: "ms-kpi-sub" },
            IS_ZH ? REPORT.count + " 个请求 · 全部 200 OK" : REPORT.count + " requests · all 200 OK"
          )
        ),
        React.createElement("div", { className: "ms-kpi" },
          React.createElement("div", { className: "ms-kpi-label" }, IS_ZH ? "1 核单 Worker 编译" : "1-Worker Compile"),
          React.createElement("div", { className: "ms-kpi-val ms-slate" }, REPORT.single.wallMs + " ms"),
          React.createElement("div", { className: "ms-kpi-sub" }, REPORT.single.mbPerSec + " MB/s · " + REPORT.single.filesPerSec + " files/s")
        ),
        React.createElement("div", { className: "ms-kpi ms-kpi-hi" },
          React.createElement("div", { className: "ms-kpi-label" },
            IS_ZH ? REPORT.poolSize + " 核并发池编译" : REPORT.poolSize + "-Worker Compile"
          ),
          React.createElement("div", { className: "ms-kpi-val ms-orange" }, REPORT.multi.wallMs + " ms"),
          React.createElement("div", { className: "ms-kpi-sub" }, REPORT.multi.mbPerSec + " MB/s · " + REPORT.multi.filesPerSec + " files/s")
        ),
        React.createElement("div", { className: "ms-kpi ms-kpi-green" },
          React.createElement("div", { className: "ms-kpi-label" },
            React.createElement("span", { className: "ms-inline-ico" }, React.createElement(IconBolt, null), IS_ZH ? "多核加速比" : "Multi-Core Speedup")
          ),
          React.createElement("div", { className: "ms-kpi-val ms-green" }, REPORT.speedup + "×"),
          React.createElement("div", { className: "ms-kpi-sub" },
            (IS_ZH ? "单文件 P50 " : "Per-file P50 ") + REPORT.multi.p50Ms + " ms · P95 " + REPORT.multi.p95Ms + " ms"
          )
        )
      ),

      React.createElement("section", { className: "ms-card" },
        React.createElement("div", { className: "ms-card-head" },
          React.createElement("strong", null, IS_ZH ? "纯 WASM 编译耗时对比（越短越快）" : "Pure WASM Compile Time (Lower is Better)"),
          React.createElement("span", { className: "ms-muted" },
            (IS_ZH ? "编译产物总计 " : "Output total ") + fmtSize(REPORT.totalOutBytes)
          )
        ),
        React.createElement("div", { className: "ms-bars" },
          React.createElement("div", { className: "ms-bar-item" },
            React.createElement("div", { className: "ms-bar-top" },
              React.createElement("span", { className: "ms-bar-lbl" }, IS_ZH ? "1 核单 Worker" : "1 Worker"),
              React.createElement("span", { className: "ms-bar-val" }, REPORT.single.wallMs + " ms · " + REPORT.single.mbPerSec + " MB/s")
            ),
            React.createElement("div", { className: "ms-bar-track" },
              React.createElement("div", { className: "ms-bar-fill ms-fill-single", style: { width: singlePct + "%" } })
            )
          ),
          React.createElement("div", { className: "ms-bar-item" },
            React.createElement("div", { className: "ms-bar-top" },
              React.createElement("span", { className: "ms-bar-lbl" },
                IS_ZH ? REPORT.poolSize + " 核并发池" : REPORT.poolSize + " Workers"
              ),
              React.createElement("span", { className: "ms-bar-val ms-bar-val-hi" },
                REPORT.multi.wallMs + " ms · " + REPORT.multi.mbPerSec + " MB/s · " + REPORT.speedup + "×"
              )
            ),
            React.createElement("div", { className: "ms-bar-track" },
              React.createElement("div", { className: "ms-bar-fill ms-fill-multi", style: { width: multiPct + "%" } })
            )
          )
        ),
        React.createElement("div", { className: "ms-cores" },
          React.createElement("div", { className: "ms-cores-title" },
            IS_ZH ? "各 Worker 核心动态负载均衡（Work-Stealing · 单位: 文件数）：" : "Per-Worker Dynamic Work-Stealing Load (files):"
          ),
          React.createElement("div", { className: "ms-cores-grid" },
            REPORT.multi.perWorkerCounts.map((cnt, idx) =>
              React.createElement("div", { key: idx, className: "ms-core-chip" },
                React.createElement("div", { className: "ms-core-top" },
                  React.createElement("span", null, "W#" + (idx + 1)),
                  React.createElement("strong", null, String(cnt))
                ),
                React.createElement("div", { className: "ms-core-bar" },
                  React.createElement("div", {
                    className: "ms-core-fill",
                    style: { width: Math.round((cnt / maxWorkerCount) * 100) + "%" },
                  })
                )
              )
            )
          )
        )
      ),

      React.createElement("section", { className: "ms-card" },
        React.createElement("div", { className: "ms-table-head" },
          React.createElement("div", { className: "ms-filters" },
            ["all", "tsx", "css"].map((k) =>
              React.createElement("button", {
                key: k,
                type: "button",
                className: "ms-flt-btn" + (filter === k ? " active" : ""),
                onClick: () => { setFilter(k); setPageSize(50); },
              },
                k === "all"
                  ? (IS_ZH ? "全部 (" + REPORT.count + ")" : "All (" + REPORT.count + ")")
                  : k === "tsx"
                    ? "TSX (" + REPORT.tsxCount + ")"
                    : "CSS (" + REPORT.cssCount + ")"
              )
            )
          ),
          React.createElement("input", {
            className: "ms-search",
            value: query,
            onChange: (e) => setQuery(e.target.value),
            placeholder: IS_ZH ? "筛选文件名 (如 mod-012 / style)..." : "Filter file name...",
          })
        ),
        React.createElement("div", { className: "ms-table-wrap" },
          React.createElement("table", { className: "ms-table" },
            React.createElement("thead", null,
              React.createElement("tr", null,
                React.createElement("th", null, "#"),
                React.createElement("th", null, IS_ZH ? "真实 HTTP 文件" : "HTTP File"),
                React.createElement("th", null, IS_ZH ? "状态" : "HTTP"),
                React.createElement("th", null, IS_ZH ? "体积 (输入 → 产物)" : "Size (In -> Out)"),
                React.createElement("th", null, IS_ZH ? "拉取耗时" : "Fetch"),
                React.createElement("th", null, IS_ZH ? "WASM 编译" : "Compile"),
                React.createElement("th", null, IS_ZH ? "核心" : "Core")
              )
            ),
            React.createElement("tbody", null,
              visible.map((row) =>
                React.createElement("tr", { key: row.seq },
                  React.createElement("td", { className: "ms-mono ms-dim" }, row.seq),
                  React.createElement("td", { className: "ms-mono" },
                    React.createElement("span", { className: "ms-badge ms-badge-" + row.loader }, row.loader.toUpperCase()),
                    " ",
                    row.name
                  ),
                  React.createElement("td", null, React.createElement("span", { className: "ms-ok" }, row.status)),
                  React.createElement("td", { className: "ms-mono" }, fmtSize(row.inBytes) + " → " + fmtSize(row.outBytes)),
                  React.createElement("td", { className: "ms-mono ms-dim" }, row.fetchMs + " ms"),
                  React.createElement("td", { className: "ms-mono ms-strong" }, row.multiCompileMs + " ms"),
                  React.createElement("td", { className: "ms-mono" }, "W#" + row.workerId)
                )
              )
            )
          )
        ),
        filtered.length > visible.length && React.createElement("div", { className: "ms-more-wrap" },
          React.createElement("button", {
            type: "button",
            className: "ms-more-btn",
            onClick: () => setPageSize((n) => n + 100),
          }, IS_ZH ? "展开更多 (" + visible.length + " / " + filtered.length + ")" : "Show more (" + visible.length + " / " + filtered.length + ")")
        )
      )
    )
  );
}
`;

  // Static CSS (Chrome 80+ safe: no flex gap dependency — uses margins / grid gap!)
  var cssCode = `
* { box-sizing: border-box; }
body { margin: 0; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; background: #f8fafc; color: #0f172a; }
.ms-page { min-height: 100vh; padding: 18px 16px 28px; background: linear-gradient(155deg, #f8fafc 0%, #fff7ed 100%); }
.ms-shell { max-width: 820px; margin: 0 auto; }
.ms-head { display: flex; flex-wrap: wrap; align-items: flex-start; justify-content: space-between; margin-bottom: 12px; }
.ms-title { margin: 0; font-size: 18px; font-weight: 800; color: #0f172a; display: flex; align-items: center; }
.ms-title svg { margin-right: 8px; flex-shrink: 0; }
.ms-sub { margin: 5px 0 0; font-size: 12.5px; color: #475569; }
.ms-meta-pill { display: flex; flex-wrap: wrap; align-items: center; margin-top: 4px; }
.ms-tag { font-size: 11px; font-weight: 700; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; padding: 3px 8px; border-radius: 999px; background: #ffffff; border: 1px solid #e2e8f0; color: #334155; margin-left: 6px; }
.ms-clock { font-size: 11px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; color: #64748b; margin-left: 8px; }
.ms-net-banner { display: flex; align-items: center; padding: 9px 12px; border-radius: 10px; background: #f0f9ff; border: 1px solid #bae6fd; color: #0369a1; font-size: 12px; line-height: 1.45; margin-bottom: 12px; }
.ms-net-banner svg { margin-right: 8px; flex-shrink: 0; }
.ms-summary-card { background: #ffffff; border: 1px solid #fed7aa; border-radius: 12px; padding: 13px 15px; margin-bottom: 12px; box-shadow: 0 3px 12px rgba(234, 88, 12, 0.06); }
.ms-summary-grid { display: grid; grid-template-columns: 1fr; grid-gap: 12px; }
@media (min-width: 560px) { .ms-summary-grid { grid-template-columns: 1fr 1fr; } .ms-summary-div { border-left: 1px solid #f1f5f9; padding-left: 14px; } }
.ms-summary-lbl { font-size: 11.5px; font-weight: 700; color: #475569; margin-bottom: 3px; }
.ms-summary-num { font-size: 24px; font-weight: 800; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; letter-spacing: -0.02em; line-height: 1.15; white-space: nowrap; }
.ms-summary-formula { font-size: 11.5px; color: #64748b; margin-top: 4px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; line-height: 1.45; }
.ms-ratio-wrap { margin-top: 11px; padding-top: 10px; border-top: 1px solid #f1f5f9; }
.ms-ratio-bar { display: flex; width: 100%; height: 8px; border-radius: 99px; overflow: hidden; background: #e2e8f0; margin-bottom: 6px; }
.ms-ratio-net { height: 100%; background: #0284c7; }
.ms-ratio-cmp { height: 100%; background: #ea580c; }
.ms-ratio-legend { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; font-size: 11px; color: #475569; }
.ms-dot-net, .ms-dot-cmp { display: inline-block; width: 8px; height: 8px; border-radius: 50%; margin-right: 4px; vertical-align: middle; }
.ms-dot-net { background: #0284c7; }
.ms-dot-cmp { background: #ea580c; margin-left: 10px; }
.ms-kpi-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); grid-gap: 10px; margin-bottom: 14px; }
@media (min-width: 640px) { .ms-kpi-grid { grid-template-columns: repeat(4, minmax(0, 1fr)); } }
.ms-kpi { background: #ffffff; border: 1px solid #e2e8f0; border-radius: 12px; padding: 12px 13px; box-shadow: 0 2px 8px rgba(15, 23, 42, 0.04); }
.ms-kpi-hi { border-color: #fdba74; background: #fffaf5; }
.ms-kpi-green { border-color: #86efac; background: #f0fdf4; }
.ms-kpi-label { font-size: 11px; font-weight: 700; color: #64748b; margin-bottom: 4px; }
.ms-inline-ico { display: inline-flex; align-items: center; }
.ms-inline-ico svg { margin-right: 4px; }
.ms-kpi-val { font-size: 19px; font-weight: 800; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; letter-spacing: -0.02em; white-space: nowrap; }
.ms-blue { color: #0284c7; }
.ms-slate { color: #334155; }
.ms-orange { color: #ea580c; }
.ms-green { color: #15803d; }
.ms-kpi-sub { font-size: 11px; color: #64748b; margin-top: 3px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
.ms-card { background: #ffffff; border: 1px solid #e2e8f0; border-radius: 12px; padding: 14px 15px; margin-bottom: 14px; box-shadow: 0 2px 10px rgba(15, 23, 42, 0.04); }
.ms-card-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; font-size: 13px; margin-bottom: 11px; }
.ms-muted { font-size: 11.5px; color: #64748b; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
.ms-bars { margin-bottom: 12px; }
.ms-bar-item { margin-bottom: 10px; }
.ms-bar-item:last-child { margin-bottom: 0; }
.ms-bar-top { display: flex; align-items: center; justify-content: space-between; margin-bottom: 5px; }
.ms-bar-lbl { font-size: 12px; font-weight: 700; color: #334155; white-space: nowrap; }
.ms-bar-val { font-size: 11.5px; font-weight: 700; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; color: #475569; white-space: nowrap; }
.ms-bar-val-hi { color: #ea580c; }
.ms-bar-track { width: 100%; height: 12px; background: #f1f5f9; border-radius: 99px; overflow: hidden; }
.ms-bar-fill { height: 100%; border-radius: 99px; transition: width 0.3s ease; }
.ms-fill-single { background: linear-gradient(90deg, #64748b, #475569); }
.ms-fill-multi { background: linear-gradient(90deg, #f97316, #ea580c); }
.ms-cores { padding-top: 10px; border-top: 1px solid #f1f5f9; }
.ms-cores-title { font-size: 11.5px; color: #475569; margin-bottom: 8px; font-weight: 600; }
.ms-cores-grid { display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); grid-gap: 7px; }
.ms-core-chip { background: #f8fafc; border: 1px solid #e2e8f0; border-radius: 8px; padding: 6px 8px; min-width: 0; }
.ms-core-top { display: flex; justify-content: space-between; align-items: center; font-size: 11px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; color: #334155; margin-bottom: 5px; white-space: nowrap; }
.ms-core-bar { height: 5px; background: #e2e8f0; border-radius: 99px; overflow: hidden; }
.ms-core-fill { height: 100%; background: #0ea5e9; border-radius: 99px; }
.ms-table-head { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; margin-bottom: 8px; }
.ms-filters { display: flex; align-items: center; margin-bottom: 6px; }
.ms-flt-btn { height: 28px; padding: 0 9px; margin-right: 5px; border-radius: 7px; border: 1px solid #e2e8f0; background: #f8fafc; color: #475569; font-size: 11.5px; font-weight: 600; cursor: pointer; white-space: nowrap; }
.ms-flt-btn.active { background: #0f172a; border-color: #0f172a; color: #ffffff; }
.ms-search { height: 28px; padding: 0 10px; border-radius: 7px; border: 1px solid #cbd5e1; font-size: 12px; min-width: 170px; margin-bottom: 6px; outline: none; }
.ms-search:focus { border-color: #ea580c; }
.ms-table-wrap { max-height: 290px; overflow: auto; border: 1px solid #e2e8f0; border-radius: 8px; }
.ms-table { width: 100%; border-collapse: collapse; font-size: 11.5px; }
.ms-table thead th { position: sticky; top: 0; background: #f8fafc; text-align: left; padding: 7px 9px; font-weight: 700; color: #475569; border-bottom: 1px solid #e2e8f0; white-space: nowrap; }
.ms-table tbody td { padding: 6px 9px; border-bottom: 1px solid #f1f5f9; white-space: nowrap; }
.ms-table tbody tr:hover { background: #fffaf5; }
.ms-mono { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
.ms-dim { color: #64748b; }
.ms-strong { color: #ea580c; font-weight: 700; }
.ms-badge { display: inline-block; padding: 1px 5px; border-radius: 4px; font-size: 10px; font-weight: 700; }
.ms-badge-tsx { background: #e0f2fe; color: #0369a1; }
.ms-badge-css { background: #f3e8ff; color: #7e22ce; }
.ms-ok { display: inline-block; padding: 1px 6px; border-radius: 99px; background: #dcfce7; color: #15803d; font-weight: 700; font-size: 10.5px; font-family: ui-monospace, SFMono-Regular, Menlo, monospace; }
.ms-more-wrap { text-align: center; margin-top: 10px; }
.ms-more-btn { height: 30px; padding: 0 14px; border-radius: 8px; border: 1px solid #cbd5e1; background: #ffffff; color: #334155; font-size: 12px; font-weight: 600; cursor: pointer; }
.ms-more-btn:hover { border-color: #ea580c; color: #ea580c; }
`;

  return { jsCode: jsCode, cssCode: cssCode };
}
