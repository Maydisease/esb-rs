#!/usr/bin/env node
// Offline generator: fetches official `@mdn/browser-compat-data` from npm (or reads a local
// data.json path passed as argv[2]) and emits a tiny, self-contained, Chrome-only ES module
// (`pkg/wasm/js/bcd-chrome-data.mjs`) for async dev-mode compatibility auditing.
//
// Zero runtime dependencies; Chrome 80+ compatible output.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");
const OUT_FILE = path.join(ROOT, "pkg/wasm/js/bcd-chrome-data.mjs");

const MIN_TRACKED_CHROME = 61; // track every feature added AFTER Chrome 60 (covers Chrome 61..150+)

function parseChromeVersion(compat) {
  if (!compat || !compat.support || !compat.support.chrome) return null;
  let entries = compat.support.chrome;
  if (!Array.isArray(entries)) entries = [entries];

  // If every unflagged entry was removed, the feature is no longer supported; skip it.
  const hasActiveEntry = entries.some((e) => e && !e.flags && !e.prefix && !e.alternative_name && !e.version_removed);
  if (!hasActiveEntry) return null;

  // Find the earliest unflagged, non-prefixed version where Chrome introduced this feature
  // (including older partial entries superseded by a newer Chrome version, e.g. `outline` 1 -> 94).
  let best = null;
  for (const e of entries) {
    if (!e || e.flags || e.prefix || e.alternative_name) continue;
    const va = e.version_added;
    if (typeof va !== "string") continue;
    const cleaned = va.replace(/^≤/, "");
    const m = cleaned.match(/^(\d+)/);
    if (!m) continue;
    const num = Number(m[1]);
    if (!Number.isFinite(num) || num <= 0) continue;
    if (best === null || num < best) best = num;
  }
  return best;
}

function isStandardActive(compat) {
  if (!compat || !compat.status) return true;
  if (compat.status.deprecated) return false;
  if (compat.status.standard_track === false) return false;
  return true;
}

function mdnPath(compat) {
  const url = compat && typeof compat.mdn_url === "string" ? compat.mdn_url : "";
  return url.replace(/^https:\/\/developer\.mozilla\.org\/docs\//, "");
}

async function loadMdnBcd(localPath) {
  if (localPath && fs.existsSync(localPath)) {
    console.log("Reading local MDN BCD from:", localPath);
    return JSON.parse(fs.readFileSync(localPath, "utf8"));
  }
  console.log("Fetching latest @mdn/browser-compat-data metadata from npm registry...");
  const metaResp = await fetch("https://registry.npmjs.org/@mdn/browser-compat-data/latest");
  if (!metaResp.ok) throw new Error(`Failed to fetch npm metadata: HTTP ${metaResp.status}`);
  const meta = await metaResp.json();
  const tarballUrl = meta.dist && meta.dist.tarball;
  if (!tarballUrl) throw new Error("Missing tarball URL in npm metadata");

  console.log(`Downloading @mdn/browser-compat-data@${meta.version} (${tarballUrl})...`);
  const tarResp = await fetch(tarballUrl);
  if (!tarResp.ok) throw new Error(`Failed to download tarball: HTTP ${tarResp.status}`);
  const tarBuf = Buffer.from(await tarResp.arrayBuffer());

  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), "mdn-bcd-"));
  const tgzPath = path.join(tmpDir, "bcd.tgz");
  fs.writeFileSync(tgzPath, tarBuf);
  try {
    execFileSync("tar", ["-xzf", tgzPath, "-C", tmpDir, "package/data.json"]);
    const dataPath = path.join(tmpDir, "package/data.json");
    return JSON.parse(fs.readFileSync(dataPath, "utf8"));
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

function buildCompactDb(bcd) {
  const bcdVersion = (bcd.__meta && bcd.__meta.version) || "unknown";
  const bcdTimestamp = (bcd.__meta && bcd.__meta.timestamp) || "";

  // 1. CSS standard properties added in Chrome >= 61
  // Skip properties that esbuild-css lowers automatically (`inset`, `inset-block`, `inset-inline`?
  // Note: esbuild lowers `inset`, NOT `inset-block`/`inset-inline`! And since we audit COMPILED CSS,
  // lowered `inset` is already gone from output anyway.)
  const cssProps = {};
  const cssFlexProps = {};
  for (const [prop, node] of Object.entries((bcd.css && bcd.css.properties) || {})) {
    if (prop.startsWith("-") || prop.startsWith("_")) continue;
    const c = node && node.__compat;
    if (c && isStandardActive(c)) {
      const ver = parseChromeVersion(c);
      if (ver !== null && ver >= MIN_TRACKED_CHROME) {
        cssProps[prop] = [ver, mdnPath(c)];
      }
    }
    // Track flexbox-specific context (e.g., gap / row-gap / column-gap in flex_context -> Chrome 84!)
    const flexNode = node && node.flex_context && node.flex_context.__compat;
    if (flexNode && isStandardActive(flexNode)) {
      const fver = parseChromeVersion(flexNode);
      if (fver !== null && fver >= MIN_TRACKED_CHROME) {
        cssFlexProps[prop] = [fver, mdnPath(flexNode) || mdnPath(c)];
      }
    }
  }

  // 2. CSS pseudo-classes / pseudo-elements added in Chrome >= 61
  const cssSelectors = {};
  for (const [sel, node] of Object.entries((bcd.css && bcd.css.selectors) || {})) {
    if (sel.startsWith("_")) continue;
    const c = node && node.__compat;
    if (!c || !isStandardActive(c)) continue;
    const ver = parseChromeVersion(c);
    if (ver === null || ver < MIN_TRACKED_CHROME) continue;
    // Only capture recognizable pseudo-class/element names (`:has`, `:focus-visible`, `::marker`, etc.)
    const desc = (c.description || "").trim();
    const isPseudoEl = desc.startsWith("::") || (mdnPath(c) || "").includes("/::");
    const isPseudoCls = !isPseudoEl && (desc.startsWith(":") || (mdnPath(c) || "").includes("/:"));
    if (!isPseudoEl && !isPseudoCls) continue;
    if (!/^[a-z][a-z0-9-]*$/i.test(sel)) continue;
    const key = (isPseudoEl ? "::" : ":") + sel;
    cssSelectors[key] = [ver, mdnPath(c)];
  }

  // 3. CSS @-rules added in Chrome >= 61
  const cssAtRules = {};
  for (const [rule, node] of Object.entries((bcd.css && bcd.css["at-rules"]) || {})) {
    if (rule.startsWith("_") || !/^[a-z][a-z0-9-]*$/i.test(rule)) continue;
    const c = node && node.__compat;
    if (!c || !isStandardActive(c)) continue;
    const ver = parseChromeVersion(c);
    if (ver !== null && ver >= MIN_TRACKED_CHROME) {
      cssAtRules["@" + rule] = [ver, mdnPath(c)];
    }
  }

  // 4. CSS modern color/math functions & viewport/container units added in Chrome >= 61
  const cssFunctions = {};
  const fnSources = [
    ...Object.entries((bcd.css && bcd.css.types && bcd.css.types.color) || {}),
    ...Object.entries((bcd.css && bcd.css.types && bcd.css.types.image) || {}),
    ...Object.entries((bcd.css && bcd.css.types && bcd.css.types.length) || {}),
    ...Object.entries((bcd.css && bcd.css.types) || {}),
  ];
  for (const [name, node] of fnSources) {
    if (name.startsWith("_") || !/^[a-z][a-z0-9-]*$/i.test(name)) continue;
    const c = node && node.__compat;
    if (!c || !isStandardActive(c)) continue;
    const desc = (c.description || "").trim();
    if (!desc.includes("()")) continue;
    const ver = parseChromeVersion(c);
    if (ver !== null && ver >= MIN_TRACKED_CHROME) {
      cssFunctions[name] = [ver, mdnPath(c)];
    }
  }

  // Curated CSS length units extracted straight from MDN css.types.length
  const cssUnits = {};
  const lengthNode = (bcd.css && bcd.css.types && bcd.css.types.length) || {};
  const unitGroupMap = {
    svh: "vh", svw: "vh", lvh: "vh", lvw: "vh", dvh: "vh", dvw: "vh",
    svi: "vi", lvi: "vi", dvi: "vi", svb: "vb", lvb: "vb", dvb: "vb",
    svmin: "vmin", lvmin: "vmin", dvmin: "vmin", svmax: "vmax", lvmax: "vmax", dvmax: "vmax",
    cqw: "container_query_length_units", cqh: "container_query_length_units",
    cqi: "container_query_length_units", cqb: "container_query_length_units",
    cqmin: "container_query_length_units", cqmax: "container_query_length_units",
    rlh: "rlh", lh: "lh", cap: "cap", rcap: "rcap", rex: "rex", rch: "rch", ic: "ic", ric: "ric",
  };
  for (const [unit, mdnKey] of Object.entries(unitGroupMap)) {
    const n = lengthNode[unit] || lengthNode[mdnKey];
    const c = n && n.__compat;
    if (!c || !isStandardActive(c)) continue;
    const ver = parseChromeVersion(c);
    if (ver !== null && ver >= MIN_TRACKED_CHROME) {
      cssUnits[unit] = [ver, mdnPath(c)];
    }
  }
  // MDN tracks dvh/svh/lvh under css.types.length.dvh or viewport_percentage_units_dynamic
  const dynVp =
    (lengthNode.dvh && lengthNode.dvh.__compat) ||
    (lengthNode.viewport_percentage_units_dynamic && lengthNode.viewport_percentage_units_dynamic.__compat);
  if (dynVp) {
    const dv = parseChromeVersion(dynVp);
    if (dv !== null && dv >= MIN_TRACKED_CHROME) {
      for (const u of ["dvh", "dvw", "svh", "svw", "lvh", "lvw", "dvmin", "dvmax", "svmin", "svmax", "lvmin", "lvmax"]) {
        if (!cssUnits[u]) cssUnits[u] = [dv, mdnPath(dynVp)];
      }
    }
  }

  // 5. JS static/global builtins & high-signal Web APIs added in Chrome >= 61 (zero/ultra-low false positives)
  const jsGlobals = {};
  const jsStatics = {};
  const jsMethods = {};

  const builtins = (bcd.javascript && bcd.javascript.builtins) || {};
  const trackedStaticParents = [
    "Object", "Array", "Promise", "Number", "Math", "Reflect", "Intl", "Map", "Set",
    "BigInt", "Symbol", "Error", "RegExp", "JSON", "Float16Array",
  ];
  const trackedGlobalConstructors = [
    "BigInt", "WeakRef", "FinalizationRegistry", "AggregateError", "Iterator", "DisposableStack",
  ];
  for (const g of trackedGlobalConstructors) {
    const c = builtins[g] && builtins[g].__compat;
    if (c && isStandardActive(c)) {
      const ver = parseChromeVersion(c);
      if (ver !== null && ver >= MIN_TRACKED_CHROME) {
        jsGlobals[g] = [ver, mdnPath(c)];
      }
    }
  }

  for (const parent of trackedStaticParents) {
    const pNode = builtins[parent];
    if (!pNode) continue;
    for (const [member, mNode] of Object.entries(pNode)) {
      if (member.startsWith("_") || member === parent) continue;
      const c = mNode && mNode.__compat;
      if (!c || !isStandardActive(c)) continue;
      const ver = parseChromeVersion(c);
      if (ver === null || ver < MIN_TRACKED_CHROME) continue;
      const desc = (c.description || "");
      // Distinguish static members (`Object.hasOwn`, `Promise.any`, `Intl.Segmenter`) vs prototype methods
      const isStatic =
        parent === "Object" ||
        parent === "Reflect" ||
        parent === "Math" ||
        parent === "Intl" ||
        parent === "JSON" ||
        desc.includes(`${parent}.${member}`) ||
        member === "fromAsync" ||
        member === "groupBy" ||
        member === "any" ||
        member === "allSettled" ||
        member === "withResolvers" ||
        member === "try" ||
        member === "isError" ||
        member === "escape" ||
        member === "fromEntries";
      if (isStatic && /^[A-Za-z$][A-Za-z0-9$]*$/.test(member) && !member.includes("_")) {
        jsStatics[`${parent}.${member}`] = [ver, mdnPath(c)];
      }
    }
  }

  // High-signal JS prototype methods (marked as medium-confidence heuristic in auditor)
  const trackedProtoMethods = [
    ["Array", "at"], ["Array", "flat"], ["Array", "flatMap"],
    ["Array", "findLast"], ["Array", "findLastIndex"],
    ["Array", "toSorted"], ["Array", "toReversed"], ["Array", "toSpliced"],
    ["String", "replaceAll"], ["String", "matchAll"], ["String", "at"],
    ["String", "trimStart"], ["String", "trimEnd"], ["String", "isWellFormed"], ["String", "toWellFormed"],
    ["Set", "union"], ["Set", "intersection"], ["Set", "difference"], ["Set", "symmetricDifference"],
    ["Set", "isSubsetOf"], ["Set", "isSupersetOf"], ["Set", "isDisjointFrom"],
  ];
  for (const [cls, method] of trackedProtoMethods) {
    const c = builtins[cls] && builtins[cls][method] && builtins[cls][method].__compat;
    if (!c || !isStandardActive(c)) continue;
    const ver = parseChromeVersion(c);
    if (ver === null || ver < MIN_TRACKED_CHROME) continue;
    const existing = jsMethods[method];
    // Keep lowest version across Array/String if shared (e.g. `.at` = Chrome 92 for both)
    if (!existing || ver < existing[0]) {
      jsMethods[method] = [ver, mdnPath(c), `${cls}.prototype.${method}`];
    }
  }

  // High-signal Browser Web APIs added in Chrome >= 61 (zero false positives)
  const api = bcd.api || {};
  const webGlobalChecks = [
    ["structuredClone", api.structuredClone || (api.Window && api.Window.structuredClone)],
    ["queueMicrotask", api.queueMicrotask || (api.Window && api.Window.queueMicrotask)],
    ["reportError", api.reportError || (api.Window && api.Window.reportError)],
    ["ResizeObserver", api.ResizeObserver],
    ["AbortController", api.AbortController],
    ["BroadcastChannel", api.BroadcastChannel],
    ["CompressionStream", api.CompressionStream],
    ["DecompressionStream", api.DecompressionStream],
    ["EyeDropper", api.EyeDropper],
    ["FileSystemFileHandle", api.FileSystemFileHandle],
    ["showOpenFilePicker", api.Window && api.Window.showOpenFilePicker],
  ];
  for (const [name, node] of webGlobalChecks) {
    const c = node && node.__compat;
    if (!c || !isStandardActive(c)) continue;
    const ver = parseChromeVersion(c);
    if (ver !== null && ver >= MIN_TRACKED_CHROME) {
      jsGlobals[name] = [ver, mdnPath(c)];
    }
  }

  const webStaticChecks = [
    ["crypto.randomUUID", api.Crypto && api.Crypto.randomUUID],
    ["navigator.clipboard", api.Navigator && api.Navigator.clipboard],
    ["navigator.locks", api.Navigator && api.Navigator.locks],
    ["navigator.share", api.Navigator && api.Navigator.share],
    ["AbortSignal.timeout", api.AbortSignal && (api.AbortSignal.timeout_static || api.AbortSignal.timeout)],
    ["AbortSignal.any", api.AbortSignal && (api.AbortSignal.any_static || api.AbortSignal.any)],
    ["AbortSignal.abort", api.AbortSignal && (api.AbortSignal.abort_static || api.AbortSignal.abort)],
    ["URL.canParse", api.URL && (api.URL.canParse_static || api.URL.canParse)],
    ["URL.parse", api.URL && (api.URL.parse_static || api.URL.parse)],
    ["Response.json", api.Response && api.Response.json_static],
    ["document.startViewTransition", api.Document && api.Document.startViewTransition],
    ["document.adoptedStyleSheets", api.Document && api.Document.adoptedStyleSheets],
    ["HTMLScriptElement.supports", api.HTMLScriptElement && api.HTMLScriptElement.supports_static],
    ["window.navigation", api.Window && api.Window.navigation],
    ["window.scheduler", api.Window && api.Window.scheduler],
  ];
  for (const [expr, node] of webStaticChecks) {
    const c = node && node.__compat;
    if (!c || !isStandardActive(c)) continue;
    const ver = parseChromeVersion(c);
    if (ver !== null && ver >= MIN_TRACKED_CHROME) {
      jsStatics[expr] = [ver, mdnPath(c)];
    }
  }

  return {
    meta: {
      source: "@mdn/browser-compat-data",
      version: bcdVersion,
      timestamp: bcdTimestamp,
      minTrackedChrome: MIN_TRACKED_CHROME,
    },
    cssProps,
    cssFlexProps,
    cssSelectors,
    cssAtRules,
    cssFunctions,
    cssUnits,
    jsGlobals,
    jsStatics,
    jsMethods,
  };
}

const bcd = await loadMdnBcd(process.argv[2]);
const compact = buildCompactDb(bcd);

const banner =
  `// Auto-generated from official @mdn/browser-compat-data@${compact.meta.version}\n` +
  `// Run \`node tools/gen_compat_audit_db.mjs\` to refresh from latest MDN BCD.\n` +
  `// Chrome 80+ compatible offline ES module (loaded lazily in dev mode only).\n\n`;

const content = banner + "export const BCD_CHROME_DATA = " + JSON.stringify(compact) + ";\n";
fs.writeFileSync(OUT_FILE, content, "utf8");

const stats = {
  bcdVersion: compact.meta.version,
  bytes: Buffer.byteLength(content, "utf8"),
  cssProps: Object.keys(compact.cssProps).length,
  cssFlexProps: Object.keys(compact.cssFlexProps).length,
  cssSelectors: Object.keys(compact.cssSelectors).length,
  cssAtRules: Object.keys(compact.cssAtRules).length,
  cssFunctions: Object.keys(compact.cssFunctions).length,
  cssUnits: Object.keys(compact.cssUnits).length,
  jsGlobals: Object.keys(compact.jsGlobals).length,
  jsStatics: Object.keys(compact.jsStatics).length,
  jsMethods: Object.keys(compact.jsMethods).length,
};
console.log("Generated:", OUT_FILE);
console.log("Summary:", JSON.stringify(stats, null, 2));
