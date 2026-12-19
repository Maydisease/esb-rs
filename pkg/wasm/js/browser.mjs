// Browser SDK for esbuild-2-rust `pkg/wasm` (zero-copy + multi-worker pool + Chrome 80+ dual-track).
// Drop-in compatible `initialize` / `transform` API, supporting modular `esbuild-js.wasm` + lazy `esbuild-css.wasm`.

const LOADER_MAP = { js: 0, jsx: 1, ts: 2, tsx: 3, css: 4 };
const TARGET_MAP = { esnext: 0, es2022: 1, es2020: 2, es2018: 3, es2017: 4, es2015: 5 };
const FORMAT_MAP = { preserve: 0, esm: 1, cjs: 2, iife: 3 };

// Synchronous 0ms WebAssembly.validate() micro-probes for Chrome 96+ modern WASM features
// (SIMD128 [Chrome 91+], reference-types [Chrome 96+], multivalue [Chrome 85+]).
const SIMD_PROBE = new Uint8Array([0,97,115,109,1,0,0,0,1,5,1,96,0,1,123,3,2,1,0,10,10,1,8,0,65,0,253,15,253,98,11]);
const REF_TYPES_PROBE = new Uint8Array([0,97,115,109,1,0,0,0,1,5,1,96,1,111,0,3,2,1,0,10,4,1,2,0,11]);
const MULTIVALUE_PROBE = new Uint8Array([0,97,115,109,1,0,0,0,1,6,1,96,0,2,127,127,3,2,1,0,10,8,1,6,0,65,0,65,0,11]);

let modernWasmCached = null;

/**
 * Returns true if the current browser supports SIMD128 + reference-types + multivalue (Chrome 96+).
 * Chrome 80-95 returns false and automatically loads the `*-compat.wasm` track.
 */
export function supportsModernWasm() {
  if (modernWasmCached !== null) return modernWasmCached;
  try {
    modernWasmCached =
      typeof WebAssembly !== "undefined" &&
      typeof WebAssembly.validate === "function" &&
      WebAssembly.validate(SIMD_PROBE) &&
      WebAssembly.validate(REF_TYPES_PROBE) &&
      WebAssembly.validate(MULTIVALUE_PROBE);
  } catch {
    modernWasmCached = false;
  }
  return modernWasmCached;
}

export function encodeFlags(opts = {}) {
  let flags = LOADER_MAP[opts.loader || "js"] ?? 0;
  const minifyAll = Boolean(opts.minify);
  if (minifyAll || opts.minifyWhitespace) flags |= 1 << 3;
  if (minifyAll || opts.minifyIdentifiers) flags |= 1 << 4;
  if (minifyAll || opts.minifySyntax) flags |= 1 << 5;

  if (opts.sourcemap === "inline" || opts.sourcemap === true) {
    flags |= 1 << 6;
  } else if (opts.sourcemap === "external") {
    flags |= 2 << 6;
  }

  if (opts.jsx === "preserve") {
    flags |= 1 << 8;
  } else if (opts.jsx === "automatic") {
    flags |= 2 << 8;
  }
  if (opts.jsxDev) flags |= 1 << 10;
  if (opts.charset === "utf8") flags |= 1 << 11;
  if (opts.keepNames) flags |= 1 << 12;

  const target = typeof opts.target === "string" ? opts.target.toLowerCase() : "esnext";
  flags |= (TARGET_MAP[target] ?? 0) << 13;

  const format = typeof opts.format === "string" ? opts.format.toLowerCase() : "preserve";
  flags |= (FORMAT_MAP[format] ?? 0) << 16;

  return flags >>> 0;
}

function normalizeImportMap(raw) {
  if (!raw || typeof raw !== "object") return null;
  const src = raw.imports && typeof raw.imports === "object" ? raw.imports : raw;
  const out = {};
  let count = 0;
  for (const [k, v] of Object.entries(src)) {
    if (typeof k === "string" && k.length > 0 && typeof v === "string" && v.length > 0) {
      out[k] = v;
      count++;
    }
  }
  return count > 0 ? out : null;
}

export function encodeConfig(opts = {}, fallbackImportMap = null) {
  const parts = [];
  if (Array.isArray(opts.target)) {
    const joined = opts.target.filter(Boolean).join(",");
    if (joined) parts.push(`T${joined}`);
  } else if (typeof opts.target === "string" && opts.target.trim()) {
    const lower = opts.target.trim().toLowerCase();
    if (!(lower in TARGET_MAP)) {
      parts.push(`T${lower}`);
    }
  }
  if (opts.define && typeof opts.define === "object") {
    for (const [k, v] of Object.entries(opts.define)) {
      parts.push(`D${k}=${v}`);
    }
  }
  if (opts.jsxFactory && opts.jsxFactory !== "React.createElement") {
    parts.push(`F${opts.jsxFactory}`);
  }
  if (opts.jsxFragment && opts.jsxFragment !== "React.Fragment") {
    parts.push(`G${opts.jsxFragment}`);
  }
  if (opts.jsxImportSource) {
    parts.push(`I${opts.jsxImportSource}`);
  }
  if (opts.importMap !== false) {
    const callMap = normalizeImportMap(opts.importMap);
    const merged =
      fallbackImportMap && callMap
        ? Object.assign({}, fallbackImportMap, callMap)
        : callMap || fallbackImportMap;
    if (merged) {
      for (const [k, v] of Object.entries(merged)) {
        parts.push(`M${k}=${v}`);
      }
    }
  }
  return parts.length > 0 ? parts.join("\0") : "";
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

let compiledModule = null;
let directExports = null;
let cssSourceOption = null;
let cssModulePromise = null;
let directCssExports = null;
let defaultImportMap = null;
let compatAuditConfig = null;
let compatAuditModulePromise = null;
let pool = [];
let nextId = 1;

function loadCompatAuditModule(auditURL) {
  if (!compatAuditModulePromise) {
    const resolvedUrl = auditURL || new URL("./compat-audit.mjs", import.meta.url).href;
    compatAuditModulePromise = import(resolvedUrl).catch((err) => {
      compatAuditModulePromise = null;
      throw err;
    });
  }
  return compatAuditModulePromise;
}

function scheduleAsyncCompatAudit(code, options) {
  if (!compatAuditConfig || typeof code !== "string" || !code) return;
  const target = options.target || compatAuditConfig.target;
  if (!target) return;
  const loader = options.loader || "js";
  const file = options.sourcefile || (loader === "css" ? "styles.css" : "index.js");
  const cfg = compatAuditConfig;
  // Strictly asynchronous & non-blocking: runs after transform() has already resolved!
  Promise.resolve()
    .then(() => loadCompatAuditModule(cfg.auditURL))
    .then((mod) => {
      const issues = mod.auditCompiledCode(code, { loader, target, file });
      if (issues.length > 0 && cfg.logTable !== false) {
        mod.logCompatAuditTable(issues, { target, file });
      }
      if (typeof cfg.onAudit === "function") {
        cfg.onAudit(issues, { file, loader, target });
      }
    })
    .catch(() => {
      // Dev-only audit must never break compilation
    });
}

async function compileWasmSource(src) {
  if (src instanceof WebAssembly.Module) return src;
  if (src instanceof ArrayBuffer || ArrayBuffer.isView(src)) {
    return WebAssembly.compile(src);
  }
  if (src instanceof Response) {
    return WebAssembly.compileStreaming
      ? WebAssembly.compileStreaming(src)
      : WebAssembly.compile(await src.arrayBuffer());
  }
  const resp = await fetch(src);
  if (!resp.ok) throw new Error(`Failed to fetch WASM (${resp.status}): ${src}`);
  return WebAssembly.compileStreaming
    ? WebAssembly.compileStreaming(resp)
    : WebAssembly.compile(await resp.arrayBuffer());
}

function pickWorker() {
  let best = pool[0];
  for (let i = 1; i < pool.length; i++) {
    if (pool[i].inFlight < best.inFlight) best = pool[i];
  }
  return best;
}

async function ensureCssReady() {
  if (!cssSourceOption) return;
  if (!cssModulePromise) {
    cssModulePromise = compileWasmSource(cssSourceOption).then(async (mod) => {
      if (directExports) {
        directCssExports = new WebAssembly.Instance(mod, {}).exports;
      } else if (pool.length > 0) {
        await Promise.all(
          pool.map(
            (slot) =>
              new Promise((resolve, reject) => {
                const id = nextId++;
                slot.pending.set(id, { resolve, reject });
                slot.worker.postMessage({ type: "init-css", id, module: mod });
              })
          )
        );
      }
      return mod;
    }).catch((err) => {
      cssModulePromise = null;
      throw err;
    });
  }
  await cssModulePromise;
}

function runDirectTransform(ex, input, sourcefile, config, flags, rawBytes) {
  const bytes = input instanceof Uint8Array ? input : encoder.encode(input);
  const sfBytes = sourcefile ? encoder.encode(sourcefile) : new Uint8Array(0);
  const cfgBytes = config ? encoder.encode(config) : new Uint8Array(0);
  const inPtr = ex.prepare_input(bytes.length);
  new Uint8Array(ex.memory.buffer, inPtr, bytes.length).set(bytes);
  if (sfBytes.length > 0) {
    const sfPtr = ex.prepare_sourcefile(sfBytes.length);
    new Uint8Array(ex.memory.buffer, sfPtr, sfBytes.length).set(sfBytes);
  }
  if (cfgBytes.length > 0) {
    const cfgPtr = ex.prepare_config(cfgBytes.length);
    new Uint8Array(ex.memory.buffer, cfgPtr, cfgBytes.length).set(cfgBytes);
  }
  const rc = ex.transform_ex(bytes.length, sfBytes.length, cfgBytes.length, flags);
  if (rc !== 0) {
    throw new Error(decoder.decode(new Uint8Array(ex.memory.buffer, ex.error_ptr(), ex.error_len())));
  }
  const codeView = new Uint8Array(ex.memory.buffer, ex.result_ptr(), ex.result_len());
  const mapLen = ex.map_len();
  const mapView = mapLen > 0 ? new Uint8Array(ex.memory.buffer, ex.map_ptr(), mapLen) : null;
  if (rawBytes) {
    return { codeBytes: codeView.slice(), mapBytes: mapView ? mapView.slice() : new Uint8Array(0), warnings: [] };
  }
  return {
    code: decoder.decode(codeView),
    map: mapView ? decoder.decode(mapView) : "",
    warnings: [],
  };
}

/**
 * Initialize the browser WASM transform engine.
 * @param {object} options
 * @param {string | URL | Response | ArrayBuffer} options.wasmURL - Modern `esbuild-js.wasm` (or unified wasm)
 * @param {string | URL | Response | ArrayBuffer} [options.wasmCompatURL] - Chrome 80-95 compat `esbuild-js-compat.wasm`
 * @param {string | URL | Response | ArrayBuffer} [options.cssWasmURL] - Optional lazy `esbuild-css.wasm`
 * @param {string | URL | Response | ArrayBuffer} [options.cssWasmCompatURL] - Optional lazy Chrome 80-95 `esbuild-css-compat.wasm`
 * @param {boolean} [options.worker=true] - Run in Web Worker(s) (false = run directly on calling thread)
 * @param {number | "auto"} [options.workers=1] - Number of persistent Web Workers in pool
 * @param {string | URL} [options.workerURL] - Optional explicit URL for `worker.mjs`
 * @param {Record<string, string> | { imports: Record<string, string> }} [options.importMap] - Optional default compile-time AST importMap
 * @param {boolean | { target?: string, logTable?: boolean, auditURL?: string | URL, onAudit?: Function }} [options.compatAudit=false] - Dev-only async MDN BCD audit (never loaded in production when false)
 */
export async function initialize(options = {}) {
  const {
    wasmURL,
    wasmCompatURL,
    cssWasmURL,
    cssWasmCompatURL,
    worker = true,
    workers = 1,
    workerURL,
    importMap,
    compatAudit = false,
  } = options;
  const isModern = supportsModernWasm();
  const chosenWasm = !isModern && wasmCompatURL ? wasmCompatURL : wasmURL;
  if (!chosenWasm) throw new Error("initialize() requires `wasmURL`");

  compiledModule = await compileWasmSource(chosenWasm);

  stop();
  cssSourceOption = !isModern && cssWasmCompatURL ? cssWasmCompatURL : (cssWasmURL || null);
  defaultImportMap = normalizeImportMap(importMap);
  compatAuditConfig = compatAudit ? (typeof compatAudit === "object" ? compatAudit : { logTable: true }) : null;

  if (!worker) {
    const inst = new WebAssembly.Instance(compiledModule, {});
    directExports = inst.exports;
    return;
  }

  const count =
    workers === "auto"
      ? Math.max(1, Math.min(typeof navigator !== "undefined" ? navigator.hardwareConcurrency || 4 : 4, 8))
      : Math.max(1, workers | 0);
  const wUrl = workerURL || new URL("./worker.mjs", import.meta.url);

  const readyPromises = [];
  for (let i = 0; i < count; i++) {
    const w = new Worker(wUrl, { type: "module" });
    const slot = { worker: w, inFlight: 0, pending: new Map() };
    pool.push(slot);

    readyPromises.push(
      new Promise((resolve, reject) => {
        w.onmessage = (ev) => {
          const msg = ev.data;
          if (msg.type === "ready") {
            resolve();
            return;
          }
          if (msg.type === "init-error") {
            reject(new Error(msg.error));
            return;
          }
          const cb = slot.pending.get(msg.id);
          if (!cb) return;
          slot.pending.delete(msg.id);
          if (msg.type === "css-ready") {
            cb.resolve();
            return;
          }
          slot.inFlight--;
          if (msg.type === "result") {
            cb.resolve(msg);
          } else {
            cb.reject(new Error(msg.error));
          }
        };
        w.postMessage({ type: "init", module: compiledModule });
      })
    );
  }
  await Promise.all(readyPromises);
}

/**
 * Update or clear the default compile-time AST importMap used by subsequent `transform()` calls.
 * @param {Record<string, string> | { imports: Record<string, string> } | null} map
 */
export function setImportMap(map) {
  defaultImportMap = normalizeImportMap(map);
}

/**
 * Transform a single JS/JSX/TS/TSX/CSS source string or Uint8Array.
 */
export async function transform(input, options = {}) {
  const flags = encodeFlags(options);
  const isCss = (flags & 0b111) === 4;
  if (isCss && cssSourceOption) {
    await ensureCssReady();
  }
  const sourcefile = options.sourcefile || "";
  const config = encodeConfig(options, defaultImportMap);
  const rawBytes = Boolean(options.rawBytes);

  if (directExports) {
    const ex = isCss && directCssExports ? directCssExports : directExports;
    const res = runDirectTransform(ex, input, sourcefile, config, flags, rawBytes);
    if (!rawBytes && options.compatAudit !== false) {
      scheduleAsyncCompatAudit(res.code, options);
    }
    return res;
  }

  if (pool.length === 0) {
    throw new Error("Call initialize() before transform()");
  }

  const slot = pickWorker();
  const id = nextId++;
  slot.inFlight++;
  return new Promise((resolve, reject) => {
    slot.pending.set(id, {
      resolve: (msg) => {
        if (!rawBytes && options.compatAudit !== false) {
          scheduleAsyncCompatAudit(msg.code, options);
        }
        resolve(
          rawBytes
            ? { codeBytes: msg.codeBytes, mapBytes: msg.mapBytes, warnings: [] }
            : { code: msg.code, map: msg.map, warnings: [] }
        );
      },
      reject,
    });
    const payload = { type: "transform", id, inputBytes: input, sourcefile, config, flags, rawBytes };
    if (input instanceof Uint8Array && options.transferInput) {
      slot.worker.postMessage(payload, [input.buffer]);
    } else {
      slot.worker.postMessage(payload);
    }
  });
}

/**
 * Transform multiple files in parallel across the entire Web Worker pool.
 */
export function transformBatch(items) {
  return Promise.all(items.map((item) => transform(item.input, item.options)));
}

export function stop() {
  for (const slot of pool) {
    slot.worker.terminate();
  }
  pool = [];
  directExports = null;
  directCssExports = null;
  cssModulePromise = null;
  cssSourceOption = null;
  defaultImportMap = null;
  compatAuditConfig = null;
}
