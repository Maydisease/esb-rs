#!/usr/bin/env node
// Generates 50 realistic, medium-heavy static modules in `docs/stress-files/`
// (40 x ~32 KB React TSX business pages + 10 x ~12 KB modern nested CSS files)
// for authentic Chrome Network multi-file concurrent fetch + multi-worker WASM stress testing.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(__dirname, "..");
const OUT_DIR = path.join(ROOT, "docs/stress-files");

const TSX_COUNT = 40;
const CSS_COUNT = 10;

const DOMAINS = [
  "AssetDiscovery", "TrafficGuard", "PolicyAudit", "ClusterMetrics", "OrderPipeline",
  "TenantBilling", "EdgeGateway", "SchemaRegistry", "TraceExplorer", "AlertRouter",
  "SecretVault", "QuotaManager", "StreamIngest", "IncidentBoard", "DeployMatrix",
  "ServiceMesh", "CanaryControl", "CacheCluster", "AuditLedger", "FeatureFlags",
];

function pad3(n) {
  return String(n).padStart(3, "0");
}

function generateTsxModule(idx) {
  const domain = DOMAINS[idx % DOMAINS.length];
  const suffix = pad3(idx + 1);
  const compName = `${domain}Module${suffix}`;
  const blocks = [];

  blocks.push(`// Realistic TSX module #${suffix} (${domain}) — ~32 KB target for multi-file WASM stress testing
import React, { useState, useMemo, useCallback } from "react";

export enum ${compName}Status {
  Active = "ACTIVE",
  Degraded = "DEGRADED",
  Offline = "OFFLINE",
  Maintenance = "MAINTENANCE",
}

export interface ${compName}Record {
  id: string;
  tenant: string;
  region: "cn-east" | "cn-north" | "us-west" | "eu-central";
  status: ${compName}Status;
  qps: number;
  p99Ms: number;
  errorRate: number;
  tags?: string[];
  meta?: { owner?: string; tier?: number; canary?: boolean };
}
`);

  // ~28 rich sub-blocks per file -> ~32 KB of real TS generics, enums, JSX, ?. / ?? / hooks
  const subCount = 28;
  for (let b = 0; b < subCount; b++) {
    const fnId = `${suffix}_${b}`;
    blocks.push(`export interface ${domain}Slice${fnId} {
  key: string;
  weight: number;
  budgetMs: number;
  active?: boolean;
  labels?: Record<string, string>;
}

export function evaluate${domain}Slice${fnId}<T extends ${compName}Record>(
  item: T,
  slice: ${domain}Slice${fnId},
  bias = ${(1 + ((idx + b) % 7) * 0.15).toFixed(2)}
): { score: number; healthy: boolean; summary: string } {
  const tier = item.meta?.tier ?? 1;
  const owner = item.meta?.owner ?? "core-platform";
  const tagBoost = (item.tags?.length ?? 0) * 1.35 + (slice.active ? 4.5 : 0);
  const latencyPenalty = Math.max(0, item.p99Ms - slice.budgetMs) * 0.35;
  const errPenalty = item.errorRate * 140;
  const raw = Math.max(0, 100 - latencyPenalty - errPenalty + tagBoost * bias + tier * 2.1);
  const score = Math.round(raw * 100) / 100;
  const healthy = score >= 75 && item.status !== ${compName}Status.Offline;
  return {
    score,
    healthy,
    summary: \`[\${item.region}] \${item.id} (\${owner}) score=\${score} qps=\${item.qps}\`,
  };
}

export function ${domain}Row${fnId}({
  record,
  slice,
  onSelect,
}: {
  record: ${compName}Record;
  slice: ${domain}Slice${fnId};
  onSelect?: (id: string) => void;
}) {
  const res = evaluate${domain}Slice${fnId}(record, slice);
  const tone = res.score >= 85 ? "ok" : res.score >= 65 ? "warn" : "bad";
  return (
    <div className={\`mf-row mf-\${tone}\`} onClick={() => onSelect?.(record.id)}>
      <span className="mf-id">{record.id}</span>
      <span className="mf-region">{record.region}</span>
      <span className="mf-summary">{res.summary}</span>
      <strong className="mf-score">{res.score}</strong>
    </div>
  );
}
`);
  }

  blocks.push(`const SAMPLE_${suffix}: ${compName}Record[] = [
  { id: "${domain.toLowerCase()}-${suffix}-a", tenant: "prod-alpha", region: "cn-east", status: ${compName}Status.Active, qps: ${1200 + idx * 37}, p99Ms: ${(14 + (idx % 12) * 1.8).toFixed(1)}, errorRate: 0.002, tags: ["edge", "wasm"], meta: { owner: "infra", tier: 3 } },
  { id: "${domain.toLowerCase()}-${suffix}-b", tenant: "prod-beta", region: "cn-north", status: ${compName}Status.Degraded, qps: ${840 + idx * 29}, p99Ms: ${(32 + (idx % 9) * 2.3).toFixed(1)}, errorRate: 0.014, tags: ["api"], meta: { owner: "platform", tier: 2 } },
  { id: "${domain.toLowerCase()}-${suffix}-c", tenant: "staging", region: "us-west", status: ${compName}Status.Active, qps: ${430 + idx * 19}, p99Ms: ${(19 + (idx % 7) * 1.4).toFixed(1)}, errorRate: 0.004, tags: ["canary"], meta: { owner: "qa", tier: 1 } },
];

export default function ${compName}() {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<string>("");
  const slice: ${domain}Slice${suffix}_0 = { key: "default-${suffix}", weight: 1.2, budgetMs: 25, active: true };
  const handleSelect = useCallback((id: string) => setSelected(id), []);
  const items = useMemo(() => {
    const q = query.trim().toLowerCase();
    return SAMPLE_${suffix}.filter((r) => !q || r.id.includes(q) || r.region.includes(q));
  }, [query]);
  return (
    <section className="mf-module-card" data-module="${compName}">
      <header className="mf-head">
        <h4>${compName}</h4>
        <span>{items.length} nodes {selected ? "· " + selected : ""}</span>
      </header>
      <input value={query} onChange={(e) => setQuery(e.target.value)} placeholder="Filter ${domain}..." />
      <div className="mf-list">
        {items.map((r) => (
          <${domain}Row${suffix}_0 key={r.id} record={r} slice={slice} onSelect={handleSelect} />
        ))}
      </div>
    </section>
  );
}
`);

  return blocks.join("\n");
}

function generateCssModule(idx) {
  const suffix = pad3(idx + 1);
  const rules = [];
  rules.push(`/* Realistic nested CSS module #${suffix} — ~12 KB target for esbuild-css.wasm multi-file stress testing */`);
  const count = 42;
  for (let r = 0; r < count; r++) {
    const hue = (idx * 31 + r * 9) % 360;
    rules.push(`.mf-sheet-${suffix}-card-${r} {
  position: relative;
  display: grid;
  gap: ${(8 + (r % 4) * 2)}px;
  padding: 12px 14px;
  border-radius: 10px;
  background: rgb(255 255 255 / 96%);
  border: 1px solid rgb(226 232 240 / 90%);
  & .mf-overlay-${r} {
    position: absolute;
    inset: 0;
    pointer-events: none;
    background: linear-gradient(135deg, hsl(${hue} 85% 58% / 8%), transparent 65%);
  }
  &:hover {
    border-color: hsl(${hue} 82% 52%);
    box-shadow: 0 8px 20px rgb(15 23 42 / 8%);
  }
  & .mf-badge-${r} {
    font-size: 11px;
    color: hsl(${hue} 70% 35%);
    background: hsl(${hue} 90% 94%);
  }
}`);
  }
  return rules.join("\n\n") + "\n";
}

fs.rmSync(OUT_DIR, { recursive: true, force: true });
fs.mkdirSync(OUT_DIR, { recursive: true });

const manifest = { tsx: [], css: [], totalBytes: 0 };

for (let i = 0; i < TSX_COUNT; i++) {
  const name = `mod-${pad3(i + 1)}.tsx`;
  const content = generateTsxModule(i);
  const bytes = Buffer.byteLength(content, "utf8");
  fs.writeFileSync(path.join(OUT_DIR, name), content, "utf8");
  manifest.tsx.push({ name, bytes, lines: content.split("\n").length });
  manifest.totalBytes += bytes;
}

for (let i = 0; i < CSS_COUNT; i++) {
  const name = `style-${pad3(i + 1)}.css`;
  const content = generateCssModule(i);
  const bytes = Buffer.byteLength(content, "utf8");
  fs.writeFileSync(path.join(OUT_DIR, name), content, "utf8");
  manifest.css.push({ name, bytes, lines: content.split("\n").length });
  manifest.totalBytes += bytes;
}

fs.writeFileSync(path.join(OUT_DIR, "manifest.json"), JSON.stringify(manifest, null, 2) + "\n", "utf8");

console.log(`Generated ${TSX_COUNT} TSX + ${CSS_COUNT} CSS files in ${OUT_DIR}`);
console.log(`Avg TSX: ${(manifest.tsx.reduce((s, f) => s + f.bytes, 0) / TSX_COUNT / 1024).toFixed(1)} KiB`);
console.log(`Avg CSS: ${(manifest.css.reduce((s, f) => s + f.bytes, 0) / CSS_COUNT / 1024).toFixed(1)} KiB`);
console.log(`Total raw: ${(manifest.totalBytes / 1024 / 1024).toFixed(2)} MiB`);
