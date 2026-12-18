// Deterministic generator of realistic large React TSX + nested CSS stress-test payloads (Chrome 80+ safe).

export const STRESS_PRESETS = [
  { id: "100kb", label: "100 KB", targetTsxBytes: 100 * 1024, targetCssBytes: 16 * 1024 },
  { id: "500kb", label: "500 KB", targetTsxBytes: 500 * 1024, targetCssBytes: 50 * 1024 },
  { id: "1mb", label: "1 MB", targetTsxBytes: 1024 * 1024, targetCssBytes: 100 * 1024 },
  { id: "3mb", label: "3 MB", targetTsxBytes: 3 * 1024 * 1024, targetCssBytes: 180 * 1024 },
  { id: "5mb", label: "5 MB", targetTsxBytes: 5 * 1024 * 1024, targetCssBytes: 250 * 1024 },
  { id: "10mb", label: "10 MB", targetTsxBytes: 10 * 1024 * 1024, targetCssBytes: 350 * 1024 },
  { id: "15mb", label: "15 MB", targetTsxBytes: 15 * 1024 * 1024, targetCssBytes: 450 * 1024 },
  { id: "20mb", label: "20 MB", targetTsxBytes: 20 * 1024 * 1024, targetCssBytes: 550 * 1024 },
];

function makeModuleBlock(idx) {
  return (
    "export interface ServiceRecord_" + idx + " {\n" +
    "  id: string;\n" +
    "  region: 'cn-east' | 'cn-north' | 'us-west' | 'eu-central';\n" +
    "  latencyMs: number;\n" +
    "  errorRate: number;\n" +
    "  tags?: string[];\n" +
    "  meta?: { owner?: string; tier?: number };\n" +
    "}\n" +
    "function computeScore_" + idx + "<T extends ServiceRecord_" + idx + ">(item: T, weight = 1.25): number {\n" +
    "  const tier = item.meta?.tier ?? 1;\n" +
    "  const base = Math.max(0, 100 - item.latencyMs * 0.42 - item.errorRate * 180);\n" +
    "  const bonus = (item.tags?.length ?? 0) * 1.5 + tier * weight;\n" +
    "  return Math.round((base + bonus) * 100) / 100;\n" +
    "}\n" +
    "function formatSummary_" + idx + "(rec: ServiceRecord_" + idx + "): string {\n" +
    "  const owner = rec.meta?.owner ?? 'platform-team';\n" +
    "  const score = computeScore_" + idx + "(rec);\n" +
    "  return `${rec.id} [${rec.region}] score=${score} owner=${owner}`;\n" +
    "}\n" +
    "function MetricBadge_" + idx + "({ label, value }: { label: string; value: number }) {\n" +
    "  const level = value >= 85 ? 'ok' : value >= 60 ? 'warn' : 'bad';\n" +
    "  return (\n" +
    "    <span className={`st-badge st-${level}`}>\n" +
    "      <strong>{label}</strong>: {value}\n" +
    "    </span>\n" +
    "  );\n" +
    "}\n"
  );
}

function makeCssBlock(idx) {
  return (
    ".st-mod-" + idx + " {\n" +
    "  padding: 10px 12px;\n" +
    "  border-radius: 8px;\n" +
    "  border: 1px solid #e2e8f0;\n" +
    "  &:hover { border-color: #ea580c; background: #fff7ed; }\n" +
    "  & .st-title-" + idx + " { font-size: 13px; font-weight: 600; color: #0f172a; }\n" +
    "}\n"
  );
}

const SAMPLE_BLOCK_BYTES = makeModuleBlock(1000).length;
const SAMPLE_CSS_BYTES = makeCssBlock(1000).length;

export function generateStressPayload(presetId) {
  var preset = STRESS_PRESETS[0];
  for (var p = 0; p < STRESS_PRESETS.length; p++) {
    if (STRESS_PRESETS[p].id === presetId) {
      preset = STRESS_PRESETS[p];
      break;
    }
  }

  var moduleCount = Math.max(20, Math.floor((preset.targetTsxBytes - 3600) / SAMPLE_BLOCK_BYTES));
  var cssCount = Math.max(10, Math.floor((preset.targetCssBytes - 2000) / SAMPLE_CSS_BYTES));

  var tsxParts = [
    'import React, { useState, useMemo } from "react";\n\n' +
      "enum StressTier {\n" +
      '  Light = "LIGHT",\n' +
      '  Heavy = "HEAVY",\n' +
      '  Extreme = "EXTREME",\n' +
      "}\n\n" +
      "const GENERATED_MODULES = " + moduleCount + ";\n" +
      "const GENERATED_CSS_RULES = " + cssCount + ";\n" +
      'const PRESET_LABEL = "' + preset.label + '";\n\n',
  ];

  for (var i = 0; i < moduleCount; i++) {
    tsxParts.push(makeModuleBlock(i));
  }

  // Reference first & last generated helpers so everything is genuinely live and runnable
  var lastIdx = moduleCount - 1;
  tsxParts.push(
    "\nconst SAMPLE_SERVICES = [\n" +
      "  { id: 'svc-gateway-01', region: 'cn-east' as const, latencyMs: 12.4, errorRate: 0.002, tags: ['edge', 'http3'], meta: { owner: 'infra', tier: 3 } },\n" +
      "  { id: 'svc-compiler-02', region: 'cn-north' as const, latencyMs: 4.8, errorRate: 0.000, tags: ['rust', 'wasm', 'simd'], meta: { owner: 'core', tier: 4 } },\n" +
      "  { id: 'svc-registry-03', region: 'us-west' as const, latencyMs: 38.2, errorRate: 0.015, tags: ['cache'], meta: { owner: 'platform', tier: 2 } },\n" +
      "  { id: 'svc-analytics-04', region: 'eu-central' as const, latencyMs: 64.5, errorRate: 0.032, tags: ['etl'], meta: { owner: 'data', tier: 1 } },\n" +
      "];\n\n" +
      "export default function App() {\n" +
      "  const [query, setQuery] = useState('');\n" +
      "  const [weight, setWeight] = useState(1.25);\n\n" +
      "  const tier: StressTier =\n" +
      "    GENERATED_MODULES >= 2000 ? StressTier.Extreme : GENERATED_MODULES >= 400 ? StressTier.Heavy : StressTier.Light;\n\n" +
      "  const rows = useMemo(() => {\n" +
      "    return SAMPLE_SERVICES.filter((s) => !query || s.id.indexOf(query) >= 0 || s.region.indexOf(query) >= 0).map((s, idx) => ({\n" +
      "      ...s,\n" +
      "      score: idx % 2 === 0 ? computeScore_0(s, weight) : computeScore_" + lastIdx + "(s, weight),\n" +
      "      summary: idx % 2 === 0 ? formatSummary_0(s) : formatSummary_" + lastIdx + "(s),\n" +
      "    }));\n" +
      "  }, [query, weight]);\n\n" +
      "  return (\n" +
      "    <div className='st-page'>\n" +
      "      <div className='st-card'>\n" +
      "        <div className='st-head'>\n" +
      "          <div>\n" +
      "            <span className='st-pill'>🔥 压测档位 {PRESET_LABEL} · {tier}</span>\n" +
      "            <h1>大文件实时编译压测已渲染成功</h1>\n" +
      "            <p className='st-sub'>\n" +
      "              本次由 esb-rs WASM 全量编译了 <strong>{GENERATED_MODULES.toLocaleString()}</strong> 个独立 TypeScript 模块块\n" +
      "              （含 Interface / 泛型 / 枚举 / ?./?? / React 组件）与 <strong>{GENERATED_CSS_RULES.toLocaleString()}</strong> 组嵌套 CSS 规则。\n" +
      "            </p>\n" +
      "          </div>\n" +
      "        </div>\n\n" +
      "        <div className='st-kpis'>\n" +
      "          <div className='st-kpi'><strong>{GENERATED_MODULES.toLocaleString()}</strong><span>TSX 模块块</span></div>\n" +
      "          <div className='st-kpi'><strong>{(GENERATED_MODULES * 4).toLocaleString()}</strong><span>编译符号数</span></div>\n" +
      "          <div className='st-kpi'><strong>{GENERATED_CSS_RULES.toLocaleString()}</strong><span>CSS 嵌套块</span></div>\n" +
      "        </div>\n\n" +
      "        <div className='st-controls'>\n" +
      "          <input\n" +
      "            className='st-input'\n" +
      "            value={query}\n" +
      "            onChange={(e) => setQuery(e.target.value)}\n" +
      "            placeholder='筛选服务名或区域 (如 rust / cn-east)...'\n" +
      "          />\n" +
      "          <label className='st-slider'>\n" +
      "            权重 {weight.toFixed(2)}\n" +
      "            <input\n" +
      "              type='range'\n" +
      "              min='0.5'\n" +
      "              max='3'\n" +
      "              step='0.25'\n" +
      "              value={weight}\n" +
      "              onChange={(e) => setWeight(Number(e.target.value))}\n" +
      "            />\n" +
      "          </label>\n" +
      "        </div>\n\n" +
      "        <div className='st-list'>\n" +
      "          {rows.map((r, i) => (\n" +
      "            <div key={r.id} className='st-row'>\n" +
      "              <div>\n" +
      "                <div className='st-row-title'>{r.summary}</div>\n" +
      "                <div className='st-row-sub'>延迟 {r.latencyMs}ms · 错误率 {(r.errorRate * 100).toFixed(2)}%</div>\n" +
      "              </div>\n" +
      "              {i % 2 === 0 ? <MetricBadge_0 label='Score' value={r.score} /> : <MetricBadge_" + lastIdx + " label='Score' value={r.score} />}\n" +
      "            </div>\n" +
      "          ))}\n" +
      "        </div>\n" +
      "      </div>\n" +
      "    </div>\n" +
      "  );\n" +
      "}\n"
  );

  var cssParts = [
    ".st-page {\n" +
      "  min-height: 100vh;\n" +
      "  padding: 24px 18px;\n" +
      "  background: linear-gradient(145deg, #f8fafc 0%, #fff7ed 100%);\n" +
      "}\n" +
      ".st-card {\n" +
      "  max-width: 640px;\n" +
      "  margin: 0 auto;\n" +
      "  background: #ffffff;\n" +
      "  border: 1px solid #e2e8f0;\n" +
      "  border-radius: 16px;\n" +
      "  padding: 22px;\n" +
      "  box-shadow: 0 10px 28px rgba(15, 23, 42, 0.06);\n" +
      "}\n" +
      ".st-pill {\n" +
      "  display: inline-block;\n" +
      "  font-size: 11px;\n" +
      "  font-weight: 700;\n" +
      "  padding: 3px 10px;\n" +
      "  border-radius: 999px;\n" +
      "  background: #ffedd5;\n" +
      "  color: #c2410c;\n" +
      "}\n" +
      ".st-head h1 { margin: 10px 0 6px; font-size: 19px; color: #0f172a; }\n" +
      ".st-sub { margin: 0 0 16px; font-size: 12.5px; line-height: 1.65; color: #475569; }\n" +
      ".st-kpis {\n" +
      "  display: grid;\n" +
      "  grid-template-columns: repeat(3, minmax(0, 1fr));\n" +
      "  gap: 10px;\n" +
      "  margin-bottom: 16px;\n" +
      "}\n" +
      ".st-kpi {\n" +
      "  padding: 12px;\n" +
      "  border-radius: 10px;\n" +
      "  background: #f8fafc;\n" +
      "  border: 1px solid #e2e8f0;\n" +
      "  text-align: center;\n" +
      "  & strong { display: block; font-size: 18px; color: #ea580c; }\n" +
      "  & span { font-size: 11px; color: #64748b; }\n" +
      "}\n" +
      ".st-controls {\n" +
      "  display: flex;\n" +
      "  flex-wrap: wrap;\n" +
      "  gap: 10px;\n" +
      "  align-items: center;\n" +
      "  margin-bottom: 14px;\n" +
      "}\n" +
      ".st-input {\n" +
      "  flex: 1 1 180px;\n" +
      "  min-width: 0;\n" +
      "  height: 36px;\n" +
      "  padding: 0 12px;\n" +
      "  border: 1px solid #cbd5e1;\n" +
      "  border-radius: 8px;\n" +
      "  font-size: 12.5px;\n" +
      "}\n" +
      ".st-slider {\n" +
      "  display: inline-flex;\n" +
      "  align-items: center;\n" +
      "  gap: 8px;\n" +
      "  font-size: 12px;\n" +
      "  color: #334155;\n" +
      "}\n" +
      ".st-list { display: flex; flex-direction: column; gap: 8px; }\n" +
      ".st-row {\n" +
      "  display: flex;\n" +
      "  justify-content: space-between;\n" +
      "  align-items: center;\n" +
      "  gap: 10px;\n" +
      "  padding: 10px 12px;\n" +
      "  border-radius: 10px;\n" +
      "  border: 1px solid #e2e8f0;\n" +
      "  background: #ffffff;\n" +
      "  &:hover { background: #f8fafc; }\n" +
      "}\n" +
      ".st-row-title { font-size: 12.5px; font-weight: 600; color: #0f172a; font-family: ui-monospace, monospace; }\n" +
      ".st-row-sub { font-size: 11px; color: #64748b; margin-top: 2px; }\n" +
      ".st-badge { font-size: 11px; padding: 3px 8px; border-radius: 999px; white-space: nowrap; }\n" +
      ".st-ok { background: #dcfce7; color: #166534; }\n" +
      ".st-warn { background: #fef3c7; color: #92400e; }\n" +
      ".st-bad { background: #fee2e2; color: #991b1b; }\n",
  ];

  for (var j = 0; j < cssCount; j++) {
    cssParts.push(makeCssBlock(j));
  }

  var tsx = tsxParts.join("");
  var css = cssParts.join("");
  return {
    preset: preset,
    tsx: tsx,
    css: css,
    tsxBytes: new TextEncoder().encode(tsx).length,
    cssBytes: new TextEncoder().encode(css).length,
    tsxLines: tsx.split("\n").length,
    cssLines: css.split("\n").length,
    moduleCount: moduleCount,
    cssCount: cssCount,
  };
}
