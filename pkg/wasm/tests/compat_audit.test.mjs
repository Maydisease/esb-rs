import { describe, it } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { initialize, transform, stop } from "../js/browser.mjs";
import { auditCompiledCode, auditCompiledCss, auditCompiledJs, parseTargetChrome, getBcdMeta } from "../js/compat-audit.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "../../..");

describe("esb-rs async MDN BCD compat-audit", () => {
  it("loads official MDN BCD metadata and parses Chrome targets", () => {
    const meta = getBcdMeta();
    assert.equal(meta.source, "@mdn/browser-compat-data");
    assert.ok(meta.version && meta.version !== "unknown");
    assert.equal(parseTargetChrome("chrome80"), 80);
    assert.equal(parseTargetChrome(["chrome89", "chrome80"]), 80);
    assert.equal(parseTargetChrome("esnext"), null);
  });

  it("audits compiled CSS accurately without flagging lowered inset/& or grid gap", async () => {
    await initialize({
      wasmURL: fs.readFileSync(path.join(ROOT, "docs/wasm/esbuild-js.wasm")),
      cssWasmURL: fs.readFileSync(path.join(ROOT, "docs/wasm/esbuild-css.wasm")),
      worker: false,
    });
    const css = `
      .grid { display: grid; gap: 12px; }
      .row { display: flex; gap: 10px; accent-color: #f97316; & .child { inset: 0; } }
      /* aspect-ratio: 16/9; :has(.ignored) */
      .box:has(.a) { aspect-ratio: 16/9; min-height: 100dvh; }
    `;
    const res = await transform(css, { loader: "css", target: "chrome80", sourcefile: "styles.css" });
    const issues = auditCompiledCss(res.code, { target: "chrome80", file: "styles.css" });
    const names = issues.map((i) => i.feature);
    assert.ok(names.includes("flexbox gap"), names.join(", "));
    assert.ok(names.includes("accent-color"), names.join(", "));
    assert.ok(names.includes(":has"), names.join(", "));
    assert.ok(names.includes("aspect-ratio"), names.join(", "));
    assert.ok(names.includes("dvh"), names.join(", "));
    assert.ok(!names.includes("inset"), "lowered inset must not be flagged");
    assert.equal(issues.filter((i) => i.feature === "gap").length, 0, "grid gap must not be flagged");
    assert.equal(auditCompiledCss(res.code, { target: "esnext", file: "styles.css" }).length, 0);
    stop();
  });

  it("audits compiled JS static APIs with exact confidence and prototype methods as heuristic", async () => {
    await initialize({
      wasmURL: fs.readFileSync(path.join(ROOT, "docs/wasm/esbuild-js.wasm")),
      worker: false,
    });
    const ts = `
      export function run(arr: number[], obj: Record<string, number>) {
        let v: number | undefined;
        v ??= 1;
        const txt = "structuredClone Object.hasOwn .at(";
        const cloned = structuredClone(obj);
        return [v, txt, Object.hasOwn(cloned, "k"), arr.at(-1)];
      }
    `;
    const res = await transform(ts, { loader: "ts", target: "chrome80", sourcefile: "app.ts" });
    const issues = auditCompiledJs(res.code, { target: "chrome80", file: "app.ts" });
    assert.ok(issues.some((i) => i.feature === "structuredClone" && i.confidence === "确信"));
    assert.ok(issues.some((i) => i.feature === "Object.hasOwn" && i.confidence === "确信"));
    assert.ok(issues.some((i) => i.feature === "Array.prototype.at" && i.confidence === "疑似"));
    assert.equal(auditCompiledCode(res.code, { loader: "js", target: "esnext" }).length, 0);
    stop();
  });
});
