// Standalone, offline, async development-mode compatibility auditor powered by official MDN BCD.
//
// Designed to be dynamically imported ONLY in development mode (0 bytes in production builds).
// Audits *compiled* output from `esb-rs` so features already lowered by esb-rs (CSS nesting `&`,
// `inset`, modern color syntax, logical assignment, `#private`, TS enums) produce ZERO false positives.
//
// Chrome 80+ compatible ES module.

import { BCD_CHROME_DATA } from "./bcd-chrome-data.mjs";

const MDN_BASE = "https://developer.mozilla.org/docs/";
const DEFAULT_MAX_AUDIT_BYTES = 512 * 1024;

const SUGGESTIONS = {
  "flexbox gap": "改用子元素 margin 或 display: grid（Grid gap 兼容 Chrome 57+）",
  "flexbox row-gap": "改用子元素 margin-top 或 display: grid",
  "flexbox column-gap": "改用子元素 margin-left 或 display: grid",
  "aspect-ratio": "改用 padding-top 百分比容器或显式宽高",
  "accent-color": "老浏览器自动回退默认控件色，或改用自定义复选框样式",
  ":focus-visible": "改用 :focus 搭配样式约束，或按需降级",
  ":has": "改用 JS 状态类名或父容器 class 切换",
  ":is": "改写为展开的逗号分隔选择器",
  ":where": "改写为普通选择器并注意优先级",
  "@layer": "通过样式引入顺序或选择器层级控制优先级",
  "@container": "改用 @media 媒体查询或 ResizeObserver",
  "color-mix()": "改用预计算 rgba() 或 CSS 变量",
  "Object.hasOwn": "改用 Object.prototype.hasOwnProperty.call(obj, key)",
  "Promise.any": "改用 Promise.all / 自定义竞态封装",
  "structuredClone": "改用 JSON.parse(JSON.stringify(v)) 或浅拷贝/递归拷贝",
  "crypto.randomUUID": "改用 crypto.getRandomValues 生成 UUID v4",
  "Array.prototype.at": "改用 arr[arr.length - 1] 下标访问",
  "String.prototype.replaceAll": "改用 str.replace(/.../g, ...)",
  "Array.prototype.toSorted": "改用 arr.slice().sort(...)",
  "Array.prototype.toReversed": "改用 arr.slice().reverse()",
  "Array.prototype.findLast": "改用倒序 for 循环查找",
  "document.adoptedStyleSheets": "不支持时自动降级插入 <style> 标签",
};

/**
 * Extract target Chrome major version from esbuild `target` option (string or string[]).
 * Returns `null` when target is `esnext` or has no Chrome constraint.
 */
export function parseTargetChrome(target) {
  if (!target) return null;
  var list = Array.isArray(target) ? target : String(target).split(",");
  var lowest = null;
  for (var i = 0; i < list.length; i++) {
    var item = String(list[i] || "").trim().toLowerCase();
    if (!item || item === "esnext") continue;
    var cm = item.match(/^chrome(\d+)/);
    if (cm) {
      var n = Number(cm[1]);
      if (Number.isFinite(n) && (lowest === null || n < lowest)) lowest = n;
      continue;
    }
    // Approximate ES year targets to Chrome baseline when no explicit chromeNN is given
    var esMap = { es2015: 51, es6: 51, es2016: 52, es2017: 55, es2018: 64, es2019: 73, es2020: 80, es2021: 85, es2022: 94 };
    if (item in esMap) {
      var ev = esMap[item];
      if (lowest === null || ev < lowest) lowest = ev;
    }
  }
  return lowest;
}

function buildLineStarts(text) {
  var starts = [0];
  for (var i = 0; i < text.length; i++) {
    if (text.charCodeAt(i) === 10) starts.push(i + 1);
  }
  return starts;
}

function offsetToLineCol(starts, offset) {
  var lo = 0;
  var hi = starts.length - 1;
  while (lo <= hi) {
    var mid = (lo + hi) >> 1;
    if (starts[mid] <= offset) lo = mid + 1;
    else hi = mid - 1;
  }
  var lineIdx = Math.max(0, hi);
  return { line: lineIdx + 1, column: offset - starts[lineIdx] + 1 };
}

/**
 * Strip CSS comments and string literals while keeping exact offsets and newlines intact.
 */
function maskCssNonCode(src) {
  var out = new Array(src.length);
  var i = 0;
  var n = src.length;
  while (i < n) {
    var ch = src[i];
    if (ch === "/" && src[i + 1] === "*") {
      out[i] = " ";
      out[i + 1] = " ";
      i += 2;
      while (i < n && !(src[i] === "*" && src[i + 1] === "/")) {
        out[i] = src[i] === "\n" ? "\n" : " ";
        i++;
      }
      if (i < n) {
        out[i] = " ";
        out[i + 1] = " ";
        i += 2;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      var q = ch;
      out[i] = " ";
      i++;
      while (i < n && src[i] !== q) {
        if (src[i] === "\\" && i + 1 < n) {
          out[i] = " ";
          out[i + 1] = src[i + 1] === "\n" ? "\n" : " ";
          i += 2;
          continue;
        }
        out[i] = src[i] === "\n" ? "\n" : " ";
        i++;
      }
      if (i < n) {
        out[i] = " ";
        i++;
      }
      continue;
    }
    out[i] = ch;
    i++;
  }
  return out.join("");
}

/**
 * Strip JS comments, inline sourceMappingURL, and string/template literals while preserving offsets & newlines.
 */
function maskJsNonCode(src) {
  // Trim inline base64 sourcemap tail first (saves huge scan time)
  var smIdx = src.lastIndexOf("\n//# sourceMappingURL=");
  var code = smIdx >= 0 ? src.slice(0, smIdx) : src;
  var out = new Array(code.length);
  var i = 0;
  var n = code.length;
  while (i < n) {
    var ch = code[i];
    if (ch === "/" && code[i + 1] === "/") {
      while (i < n && code[i] !== "\n") {
        out[i] = " ";
        i++;
      }
      continue;
    }
    if (ch === "/" && code[i + 1] === "*") {
      out[i] = " ";
      out[i + 1] = " ";
      i += 2;
      while (i < n && !(code[i] === "*" && code[i + 1] === "/")) {
        out[i] = code[i] === "\n" ? "\n" : " ";
        i++;
      }
      if (i < n) {
        out[i] = " ";
        out[i + 1] = " ";
        i += 2;
      }
      continue;
    }
    if (ch === '"' || ch === "'" || ch === "`") {
      var q = ch;
      out[i] = " ";
      i++;
      while (i < n && code[i] !== q) {
        if (code[i] === "\\" && i + 1 < n) {
          out[i] = " ";
          out[i + 1] = code[i + 1] === "\n" ? "\n" : " ";
          i += 2;
          continue;
        }
        // Keep template literal `${...}` expressions visible for scanning? Simple safe mask keeps zero false positives.
        out[i] = code[i] === "\n" ? "\n" : " ";
        i++;
      }
      if (i < n) {
        out[i] = " ";
        i++;
      }
      continue;
    }
    out[i] = ch;
    i++;
  }
  return out.join("");
}

function makeIssue(file, starts, offset, category, feature, requiredChrome, mdnSlug, confidence) {
  var pos = offsetToLineCol(starts, offset);
  return {
    file: file || "<stdin>",
    line: pos.line,
    column: pos.column,
    loc: pos.line + ":" + pos.column,
    category: category,
    feature: feature,
    requires: "Chrome " + requiredChrome + "+",
    requiredChrome: requiredChrome,
    confidence: confidence,
    suggestion: SUGGESTIONS[feature] || "查阅 MDN 兼容性说明并考虑降级替代方案",
    mdn: mdnSlug ? MDN_BASE + mdnSlug : "",
  };
}

function deduplicateIssues(rawIssues) {
  var byKey = new Map();
  for (var i = 0; i < rawIssues.length; i++) {
    var item = rawIssues[i];
    var key = item.file + "|" + item.feature;
    var existing = byKey.get(key);
    if (!existing) {
      item.count = 1;
      byKey.set(key, item);
    } else {
      existing.count += 1;
    }
  }
  var result = [];
  byKey.forEach(function (item) {
    if (item.count > 1) {
      item.loc = item.line + ":" + item.column + " (+" + (item.count - 1) + "处)";
    }
    result.push(item);
  });
  result.sort(function (a, b) {
    return a.line - b.line || a.column - b.column;
  });
  return result;
}

/**
 * Audit compiled CSS against official MDN BCD Chrome compatibility data.
 */
export function auditCompiledCss(cssCode, opts) {
  opts = opts || {};
  var targetChrome = parseTargetChrome(opts.target);
  if (!targetChrome || !cssCode) return [];
  if (!opts.force && cssCode.length > (opts.maxBytes || DEFAULT_MAX_AUDIT_BYTES)) return [];

  var file = opts.file || "styles.css";
  var masked = maskCssNonCode(cssCode);
  var starts = buildLineStarts(cssCode);
  var issues = [];

  // 1. CSS @-rules (e.g. @layer, @container, @property, @scope)
  var atRe = /@([a-z][a-z0-9-]*)\b/gi;
  var m;
  while ((m = atRe.exec(masked)) !== null) {
    var key = "@" + m[1].toLowerCase();
    var entry = BCD_CHROME_DATA.cssAtRules[key];
    if (entry && entry[0] > targetChrome) {
      issues.push(makeIssue(file, starts, m.index, "CSS @-rule", key, entry[0], entry[1], "确信"));
    }
  }

  // 2. Walk brace-delimited rule blocks to inspect selectors vs declaration bodies accurately
  var n = masked.length;
  var pos = 0;
  var blockStack = []; // tracks { headerStart, headerEnd, bodyStart }

  function inspectSelectorText(selText, baseOffset) {
    var pseudoRe = /(::?[a-z][a-z0-9-]*)/gi;
    var pm;
    while ((pm = pseudoRe.exec(selText)) !== null) {
      var token = pm[1].toLowerCase();
      var entry = BCD_CHROME_DATA.cssSelectors[token];
      if (entry && entry[0] > targetChrome) {
        issues.push(makeIssue(file, starts, baseOffset + pm.index, "CSS Selector", token, entry[0], entry[1], "确信"));
      }
    }
  }

  function inspectDeclarationBody(bodyText, baseOffset) {
    // Parse top-level declarations (ignore nested blocks already handled)
    var decls = [];
    var isFlex = false;
    var declRe = /(?:^|[;\n])\s*([a-z-]+)\s*:\s*([^;{}]+)/gi;
    var dm;
    while ((dm = declRe.exec(bodyText)) !== null) {
      var prop = dm[1].toLowerCase();
      var val = dm[2];
      var propIdx = dm.index + dm[0].indexOf(dm[1]);
      var valIdx = dm.index + dm[0].indexOf(dm[2]);
      if (prop === "display" && /\b(?:inline-)?flex\b/i.test(val)) {
        isFlex = true;
      }
      decls.push({ prop: prop, val: val, propOffset: baseOffset + propIdx, valOffset: baseOffset + valIdx });
    }

    for (var k = 0; k < decls.length; k++) {
      var d = decls[k];
      if (d.prop.indexOf("--") === 0) continue; // skip CSS custom properties

      // Standard CSS property check
      var propEntry = BCD_CHROME_DATA.cssProps[d.prop];
      if (propEntry && propEntry[0] > targetChrome) {
        issues.push(makeIssue(file, starts, d.propOffset, "CSS Property", d.prop, propEntry[0], propEntry[1], "确信"));
      }

      // Flexbox gap context check (gap / row-gap / column-gap in Chrome < 84)
      if (isFlex) {
        var flexEntry = BCD_CHROME_DATA.cssFlexProps[d.prop];
        if (flexEntry && flexEntry[0] > targetChrome) {
          issues.push(
            makeIssue(file, starts, d.propOffset, "CSS Flexbox", "flexbox " + d.prop, flexEntry[0], flexEntry[1], "确信")
          );
        }
      }

      // CSS value functions (color-mix(), light-dark(), clamp(), oklch(), etc.)
      var fnRe = /\b([a-z][a-z0-9-]*)\s*\(/gi;
      var fm;
      while ((fm = fnRe.exec(d.val)) !== null) {
        var fnName = fm[1].toLowerCase();
        var fnEntry = BCD_CHROME_DATA.cssFunctions[fnName];
        if (fnEntry && fnEntry[0] > targetChrome) {
          issues.push(
            makeIssue(file, starts, d.valOffset + fm.index, "CSS Function", fnName + "()", fnEntry[0], fnEntry[1], "确信")
          );
        }
      }

      // CSS length units (dvh, svh, lvh, cqw, cqh, lh, etc.)
      var unitRe = /\b\d+(?:\.\d+)?([a-z]{2,5})\b/gi;
      var um;
      while ((um = unitRe.exec(d.val)) !== null) {
        var unitName = um[1].toLowerCase();
        var unitEntry = BCD_CHROME_DATA.cssUnits[unitName];
        if (unitEntry && unitEntry[0] > targetChrome) {
          issues.push(
            makeIssue(file, starts, d.valOffset + um.index, "CSS Unit", unitName, unitEntry[0], unitEntry[1], "确信")
          );
        }
      }
    }
  }

  var segStart = 0;
  while (pos < n) {
    var ch = masked[pos];
    if (ch === "{") {
      var header = masked.slice(segStart, pos);
      var isAtGroup = /^\s*@(?:media|supports|layer|container|scope|document|keyframes|-webkit-keyframes)\b/i.test(header);
      if (!isAtGroup) {
        inspectSelectorText(header, segStart);
      }
      blockStack.push({ isAtGroup: isAtGroup, bodyStart: pos + 1, hasInnerBlocks: false });
      if (blockStack.length >= 2) {
        blockStack[blockStack.length - 2].hasInnerBlocks = true;
      }
      segStart = pos + 1;
    } else if (ch === "}") {
      var popped = blockStack.pop();
      if (popped && !popped.isAtGroup && !popped.hasInnerBlocks) {
        inspectDeclarationBody(masked.slice(popped.bodyStart, pos), popped.bodyStart);
      }
      segStart = pos + 1;
    } else if (ch === ";" && blockStack.length === 0) {
      segStart = pos + 1;
    }
    pos++;
  }

  return opts.deduplicate === false ? issues : deduplicateIssues(issues);
}

/**
 * Audit compiled JS against official MDN BCD Chrome compatibility data.
 */
export function auditCompiledJs(jsCode, opts) {
  opts = opts || {};
  var targetChrome = parseTargetChrome(opts.target);
  if (!targetChrome || !jsCode) return [];
  if (!opts.force && jsCode.length > (opts.maxBytes || DEFAULT_MAX_AUDIT_BYTES)) return [];

  var file = opts.file || "App.tsx";
  var masked = maskJsNonCode(jsCode);
  var starts = buildLineStarts(jsCode);
  var issues = [];

  // 1. Exact static & Web API expressions (e.g. Object.hasOwn, Promise.any, crypto.randomUUID, AbortSignal.timeout)
  var staticRe = /\b([A-Za-z_$][A-Za-z0-9_$]*)\s*\.\s*([A-Za-z_$][A-Za-z0-9_$]*)\b/g;
  var sm;
  while ((sm = staticRe.exec(masked)) !== null) {
    var pair = sm[1] + "." + sm[2];
    var sEntry = BCD_CHROME_DATA.jsStatics[pair];
    if (sEntry && sEntry[0] > targetChrome) {
      // Ensure not preceded by another property dot (like `foo.Object.hasOwn`)
      var prevChar = sm.index > 0 ? masked[sm.index - 1] : "";
      if (prevChar === ".") continue;
      issues.push(makeIssue(file, starts, sm.index, "JS / Web API", pair, sEntry[0], sEntry[1], "确信"));
    }
  }

  // 2. High-signal global constructors/functions (e.g. structuredClone, WeakRef, AggregateError)
  var globalNames = Object.keys(BCD_CHROME_DATA.jsGlobals);
  if (globalNames.length > 0) {
    var globalRe = new RegExp("\\b(" + globalNames.join("|") + ")\\b", "g");
    var gm;
    while ((gm = globalRe.exec(masked)) !== null) {
      var gName = gm[1];
      var gEntry = BCD_CHROME_DATA.jsGlobals[gName];
      if (!gEntry || gEntry[0] <= targetChrome) continue;
      // Ignore property access `.structuredClone` or object literal key `structuredClone:` or `typeof structuredClone`
      var before = masked.slice(Math.max(0, gm.index - 10), gm.index);
      if (/\.\s*$/.test(before) || /\btypeof\s+$/.test(before) || /\b(?:function|class|const|let|var)\s+$/.test(before)) {
        continue;
      }
      var after = masked.slice(gm.index + gName.length, gm.index + gName.length + 6);
      if (/^\s*:(?!:)/.test(after)) continue;
      issues.push(makeIssue(file, starts, gm.index, "JS / Web Global", gName, gEntry[0], gEntry[1], "确信"));
    }
  }

  // 3. Prototype methods (heuristic — clearly labeled "疑似" to distinguish from static exact matches)
  var methodRe = /\.\s*([a-z][A-Za-z0-9]*)\s*\(/g;
  var mm;
  while ((mm = methodRe.exec(masked)) !== null) {
    var mName = mm[1];
    var mEntry = BCD_CHROME_DATA.jsMethods[mName];
    if (mEntry && mEntry[0] > targetChrome) {
      var label = mEntry[2] || "." + mName;
      issues.push(makeIssue(file, starts, mm.index, "JS Prototype", label, mEntry[0], mEntry[1], "疑似"));
    }
  }

  return opts.deduplicate === false ? issues : deduplicateIssues(issues);
}

/**
 * Unified audit entry point for any compiled esb-rs output.
 */
export function auditCompiledCode(code, opts) {
  opts = opts || {};
  var loader = String(opts.loader || "js").toLowerCase();
  if (loader === "css") {
    return auditCompiledCss(code, opts);
  }
  return auditCompiledJs(code, opts);
}

/**
 * Print a clean, collapsed `console.table` compatibility report in browser DevTools.
 * Produces zero console noise when `issues` is empty.
 */
export function logCompatAuditTable(issues, opts) {
  if (!issues || issues.length === 0) return;
  if (typeof console === "undefined") return;
  opts = opts || {};
  var targetLabel = Array.isArray(opts.target) ? opts.target.join(",") : String(opts.target || "chrome80");
  var bcdVer = BCD_CHROME_DATA.meta && BCD_CHROME_DATA.meta.version ? "MDN BCD " + BCD_CHROME_DATA.meta.version : "MDN BCD";
  var header =
    "[esb-rs] 检测到 " +
    issues.length +
    " 处 target=" +
    targetLabel +
    " 兼容风险（" +
    bcdVer +
    " · 仅开发态异步检测）";

  var rows = issues.map(function (it) {
    return {
      file: it.file,
      loc: it.loc,
      feature: it.feature,
      requires: it.requires,
      confidence: it.confidence,
      suggestion: it.suggestion,
      mdn: it.mdn,
    };
  });

  if (typeof console.groupCollapsed === "function") {
    console.groupCollapsed("%c" + header, "color:#f59e0b;font-weight:700");
    if (typeof console.table === "function") {
      console.table(rows);
    } else {
      console.warn(rows);
    }
    console.groupEnd();
  } else if (typeof console.table === "function") {
    console.warn(header);
    console.table(rows);
  } else {
    console.warn(header, rows);
  }
}

export function getBcdMeta() {
  return BCD_CHROME_DATA.meta;
}
