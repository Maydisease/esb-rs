// Built-in interactive templates for the esb-rs Live Playground (Chrome 80+ safe JS).

export const EXAMPLES = [
  {
    id: "todolist",
    iconKey: "todo",
    titleZh: "TodoList 任务清单",
    titleEn: "TodoList App",
    descZh: "React TSX + 现代 CSS 嵌套",
    descEn: "React TSX + CSS Nesting",
    tsx: `import React, { useState, useMemo } from "react";

type Priority = "high" | "medium" | "low";
type Filter = "all" | "active" | "done";

interface TodoItem {
  id: number;
  title: string;
  done: boolean;
  priority: Priority;
}

const INITIAL_TODOS: TodoItem[] = [
  { id: 1, title: "用 772 KB Rust WASM 在浏览器里实时编译 TSX", done: true, priority: "high" },
  { id: 2, title: "体验 CSS 嵌套语法自动降级到 Chrome 80", done: true, priority: "medium" },
  { id: 3, title: "试着修改左侧代码并按 Cmd+Enter 瞬间预览", done: false, priority: "high" },
  { id: 4, title: "切到右上角「编译产物」查看生成的标准 JS / CSS", done: false, priority: "low" },
];

const PRIORITY_LABEL: Record<Priority, string> = {
  high: "高优",
  medium: "常规",
  low: "低优",
};

export default function App() {
  const [todos, setTodos] = useState<TodoItem[]>(INITIAL_TODOS);
  const [input, setInput] = useState("");
  const [priority, setPriority] = useState<Priority>("medium");
  const [filter, setFilter] = useState<Filter>("all");

  const stats = useMemo(() => {
    const done = todos.filter((t) => t.done).length;
    return { total: todos.length, done, active: todos.length - done };
  }, [todos]);

  const visibleTodos = useMemo(() => {
    if (filter === "active") return todos.filter((t) => !t.done);
    if (filter === "done") return todos.filter((t) => t.done);
    return todos;
  }, [todos, filter]);

  const addTodo = (e: React.FormEvent) => {
    e.preventDefault();
    const title = input.trim();
    if (!title) return;
    const next: TodoItem = { id: Date.now(), title, done: false, priority };
    setTodos((prev) => [next, ...prev]);
    setInput("");
    console.log("Added todo:", title);
  };

  const toggleTodo = (id: number) => {
    setTodos((prev) => prev.map((t) => (t.id === id ? { ...t, done: !t.done } : t)));
  };

  const removeTodo = (id: number) => {
    setTodos((prev) => prev.filter((t) => t.id !== id));
  };

  const clearDone = () => {
    setTodos((prev) => prev.filter((t) => !t.done));
  };

  return (
    <div className="todo-page">
      <div className="todo-card">
        <header className="todo-header">
          <div>
            <h1 className="todo-heading">
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="#ea580c" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">
                <rect x="3" y="3" width="18" height="18" rx="4" />
                <path d="M8.5 12.2l2.4 2.4 4.8-5.2" />
              </svg>
              <span>任务清单</span>
            </h1>
            <p className="todo-sub">由浏览器内 esb-rs WASM 毫秒级实时编译渲染</p>
          </div>
          <div className="todo-progress">
            <span>{stats.done} / {stats.total}</span>
            <small>已完成</small>
          </div>
        </header>

        <form className="todo-form" onSubmit={addTodo}>
          <input
            className="todo-input"
            value={input}
            onChange={(e) => setInput(e.target.value)}
            placeholder="输入新任务，回车添加..."
          />
          <select
            className="todo-select"
            value={priority}
            onChange={(e) => setPriority(e.target.value as Priority)}
          >
            <option value="high">高优</option>
            <option value="medium">常规</option>
            <option value="low">低优</option>
          </select>
          <button className="todo-add-btn" type="submit">添加</button>
        </form>

        <div className="todo-toolbar">
          <div className="todo-filters">
            {(["all", "active", "done"] as Filter[]).map((key) => (
              <button
                key={key}
                type="button"
                className={filter === key ? "filter-btn active" : "filter-btn"}
                onClick={() => setFilter(key)}
              >
                {key === "all" ? \`全部 (\${stats.total})\` : key === "active" ? \`待办 (\${stats.active})\` : \`已完成 (\${stats.done})\`}
              </button>
            ))}
          </div>
          {stats.done > 0 && (
            <button type="button" className="clear-btn" onClick={clearDone}>
              清空已完成
            </button>
          )}
        </div>

        <ul className="todo-list">
          {visibleTodos.length === 0 ? (
            <li className="todo-empty">当前筛选条件下暂无任务</li>
          ) : (
            visibleTodos.map((item) => (
              <li key={item.id} className={item.done ? "todo-item done" : "todo-item"}>
                <label className="todo-check">
                  <input
                    type="checkbox"
                    checked={item.done}
                    onChange={() => toggleTodo(item.id)}
                  />
                  <span className="todo-title">{item.title}</span>
                </label>
                <div className="todo-right">
                  <span className={\`tag tag-\${item.priority}\`}>{PRIORITY_LABEL[item.priority]}</span>
                  <button
                    type="button"
                    className="del-btn"
                    title="删除"
                    onClick={() => removeTodo(item.id)}
                  >
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
                      <line x1="18" y1="6" x2="6" y2="18" />
                      <line x1="6" y1="6" x2="18" y2="18" />
                    </svg>
                  </button>
                </div>
              </li>
            ))
          )}
        </ul>
      </div>
    </div>
  );
}
`,
    css: `/* 使用现代 CSS 嵌套语法 —— esbuild-css.wasm 会自动按 target 降级 */
.todo-page {
  min-height: 100vh;
  padding: 28px 20px;
  background: linear-gradient(145deg, #f8fafc 0%, #eef2ff 100%);
  display: flex;
  justify-content: center;
  align-items: flex-start;
}

.todo-card {
  width: 100%;
  max-width: 560px;
  background: #ffffff;
  border-radius: 16px;
  border: 1px solid #e2e8f0;
  box-shadow: 0 12px 32px rgba(15, 23, 42, 0.06);
  padding: 24px;
}

.todo-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 18px;

  & h1 {
    margin: 0;
    font-size: 20px;
    color: #0f172a;
    display: inline-flex;
    align-items: center;
    gap: 8px;
  }

  & .todo-sub {
    margin: 4px 0 0;
    font-size: 12px;
    color: #64748b;
  }
}

.todo-progress {
  text-align: right;
  padding: 6px 12px;
  border-radius: 10px;
  background: #fff7ed;
  border: 1px solid #fed7aa;
  white-space: nowrap;
  flex-shrink: 0;

  & span {
    display: block;
    font-size: 16px;
    font-weight: 700;
    color: #c2410c;
  }

  & small {
    font-size: 11px;
    color: #9a3412;
  }
}

.todo-form {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-bottom: 14px;
}

.todo-input {
  flex: 1 1 140px;
  min-width: 0;
  height: 38px;
  padding: 0 12px;
  border: 1px solid #cbd5e1;
  border-radius: 9px;
  font-size: 13px;
  outline: none;

  &:focus {
    border-color: #ea580c;
    box-shadow: 0 0 0 3px rgba(234, 88, 12, 0.14);
  }
}

.todo-select {
  height: 38px;
  padding: 0 8px;
  border: 1px solid #cbd5e1;
  border-radius: 9px;
  font-size: 12px;
  background: #fff;
  color: #334155;
}

.todo-add-btn {
  height: 38px;
  padding: 0 16px;
  border: none;
  border-radius: 9px;
  background: #ea580c;
  color: #ffffff;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;

  &:hover {
    background: #c2410c;
  }
}

.todo-toolbar {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 12px;
  padding-bottom: 10px;
  border-bottom: 1px solid #f1f5f9;
}

.todo-filters {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.filter-btn {
  padding: 5px 10px;
  border-radius: 7px;
  border: 1px solid transparent;
  background: #f1f5f9;
  color: #475569;
  font-size: 12px;
  white-space: nowrap;
  cursor: pointer;

  &.active {
    background: #0f172a;
    color: #ffffff;
  }
}

.clear-btn {
  background: transparent;
  border: none;
  color: #64748b;
  font-size: 12px;
  cursor: pointer;

  &:hover {
    color: #dc2626;
  }
}

.todo-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.todo-empty {
  text-align: center;
  padding: 28px 0;
  color: #94a3b8;
  font-size: 13px;
}

.todo-item {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 10px;
  padding: 10px 12px;
  border-radius: 10px;
  border: 1px solid #e2e8f0;
  background: #ffffff;
  transition: background 0.15s ease;

  &:hover {
    background: #f8fafc;
  }

  &.done {
    background: #f8fafc;

    & .todo-title {
      text-decoration: line-through;
      color: #94a3b8;
    }
  }
}

.todo-check {
  display: flex;
  align-items: center;
  gap: 10px;
  cursor: pointer;
  flex: 1;
  font-size: 13px;
  color: #1e293b;
}

.todo-right {
  display: flex;
  align-items: center;
  gap: 8px;
}

.tag {
  font-size: 11px;
  padding: 2px 7px;
  border-radius: 999px;
  font-weight: 600;
}
.tag-high { background: #fee2e2; color: #b91c1c; }
.tag-medium { background: #e0f2fe; color: #0369a1; }
.tag-low { background: #f1f5f9; color: #475569; }

.del-btn {
  border: none;
  background: transparent;
  color: #94a3b8;
  cursor: pointer;
  font-size: 13px;
  padding: 2px 6px;
  border-radius: 6px;

  &:hover {
    background: #fee2e2;
    color: #dc2626;
  }
}
`,
  },
  {
    id: "dashboard",
    iconKey: "chart",
    titleZh: "性能对比看板",
    titleEn: "Benchmark Widget",
    descZh: "交互式柱状图 + TS 泛型",
    descEn: "Interactive Chart + TS",
    tsx: `import React, { useState } from "react";

interface MetricRow {
  label: string;
  rust: number;
  go: number;
  unit: string;
  desc: string;
}

const METRICS: Record<"wasm" | "native", MetricRow[]> = {
  wasm: [
    { label: "WASM 原始体积", rust: 0.75, go: 11.36, unit: "MiB", desc: "15.06× 更小" },
    { label: "Gzip 传输体积", rust: 0.32, go: 3.01, unit: "MiB", desc: "9.29× 更小" },
    { label: "WASM 冷编译", rust: 1.12, go: 12.21, unit: "ms", desc: "10.88× 更快" },
    { label: "React TSX 编译", rust: 1.21, go: 8.78, unit: "ms", desc: "7.24× 更快" },
    { label: "16× 并发批处理", rust: 9.4, go: 103.7, unit: "ms", desc: "11.03× 更快" },
  ],
  native: [
    { label: "transform 默认", rust: 214.9, go: 302.3, unit: "ms", desc: "1.41× 更快" },
    { label: "transform --minify", rust: 197.6, go: 282.4, unit: "ms", desc: "1.43× 更快" },
    { label: "minify + sourcemap", rust: 269.8, go: 434.1, unit: "ms", desc: "1.61× 更快" },
    { label: "bundle --minify", rust: 226.9, go: 284.9, unit: "ms", desc: "1.26× 更快" },
    { label: "二进制体积", rust: 7.8, go: 14.0, unit: "MB", desc: "1.79× 更小" },
  ],
};

export default function App() {
  const [tab, setTab] = useState<"wasm" | "native">("wasm");
  const rows = METRICS[tab];

  return (
    <div className="dash-wrap">
      <div className="dash-card">
        <div className="dash-top">
          <div>
            <h2>esb-rs vs Go esbuild</h2>
            <p>Apple M2 Max · 全部指标均经 SHA-256 校验与实测</p>
          </div>
          <div className="dash-tabs">
            <button
              type="button"
              className={tab === "wasm" ? "dtab active" : "dtab"}
              onClick={() => setTab("wasm")}
            >
              浏览器 WASM
            </button>
            <button
              type="button"
              className={tab === "native" ? "dtab active" : "dtab"}
              onClick={() => setTab("native")}
            >
              原生 CLI
            </button>
          </div>
        </div>

        <div className="dash-rows">
          {rows.map((r) => {
            const max = Math.max(r.rust, r.go);
            const rPct = Math.max(4, Math.round((r.rust / max) * 100));
            const gPct = Math.max(4, Math.round((r.go / max) * 100));
            return (
              <div key={r.label} className="metric-box">
                <div className="metric-head">
                  <strong>{r.label}</strong>
                  <span className="pill">{r.desc}</span>
                </div>
                <div className="bar-row">
                  <span className="who rust">Rust</span>
                  <div className="track"><div className="fill rust" style={{ width: rPct + "%" }} /></div>
                  <span className="val">{r.rust} {r.unit}</span>
                </div>
                <div className="bar-row">
                  <span className="who go">Go</span>
                  <div className="track"><div className="fill go" style={{ width: gPct + "%" }} /></div>
                  <span className="val">{r.go} {r.unit}</span>
                </div>
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
`,
    css: `.dash-wrap {
  padding: 24px 18px;
  min-height: 100vh;
  background: #f8fafc;
}
.dash-card {
  max-width: 600px;
  margin: 0 auto;
  background: #fff;
  border: 1px solid #e2e8f0;
  border-radius: 16px;
  padding: 22px;
  box-shadow: 0 8px 24px rgba(15, 23, 42, 0.05);
}
.dash-top {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 12px;
  margin-bottom: 18px;

  & h2 { margin: 0; font-size: 18px; }
  & p { margin: 4px 0 0; font-size: 12px; color: #64748b; }
}
.dash-tabs {
  display: flex;
  gap: 6px;
  background: #f1f5f9;
  padding: 4px;
  border-radius: 10px;
}
.dtab {
  border: none;
  padding: 6px 12px;
  border-radius: 7px;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
  background: transparent;
  color: #475569;

  &.active {
    background: #0f172a;
    color: #fff;
  }
}
.dash-rows {
  display: flex;
  flex-direction: column;
  gap: 12px;
}
.metric-box {
  padding: 12px 14px;
  border-radius: 10px;
  background: #f8fafc;
  border: 1px solid #e2e8f0;
}
.metric-head {
  display: flex;
  justify-content: space-between;
  align-items: center;
  margin-bottom: 8px;
  font-size: 13px;
}
.pill {
  font-size: 11px;
  font-weight: 700;
  padding: 2px 8px;
  border-radius: 999px;
  background: #dcfce7;
  color: #166534;
}
.bar-row {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 5px;
  font-size: 12px;
}
.who { width: 34px; font-weight: 600; }
.who.rust { color: #ea580c; }
.who.go { color: #0284c7; }
.track {
  flex: 1;
  height: 8px;
  background: #e2e8f0;
  border-radius: 999px;
  overflow: hidden;
}
.fill {
  height: 100%;
  border-radius: 999px;
  transition: width 0.25s ease;
}
.fill.rust { background: linear-gradient(90deg, #f97316, #ea580c); }
.fill.go { background: #38bdf8; }
.val { width: 78px; text-align: right; color: #334155; font-variant-numeric: tabular-nums; }
`,
  },
  {
    id: "css-lab",
    iconKey: "palette",
    titleZh: "CSS 嵌套与降级",
    titleEn: "Modern CSS Lab",
    descZh: "按需懒加载 esbuild-css.wasm",
    descEn: "Lazy esbuild-css.wasm",
    tsx: `import React, { useState } from "react";

export default function App() {
  const [dark, setDark] = useState(false);

  return (
    <div className={dark ? "css-demo dark" : "css-demo"}>
      <div className="showcase-card">
        <span className="badge">esbuild-css.wasm · 358 KiB</span>
        <h2>现代 CSS 嵌套实时降级</h2>
        <p>
          左侧 <code>styles.css</code> 使用了原生 CSS Nesting（<code>&amp;</code> 嵌套）、
          <code>inset</code> 简写与 8 位十六进制透明度。切换左侧栏的 <strong>target</strong>
          （<code>chrome80</code> vs <code>esnext</code>）再点「编译产物」，可实时对比降级结果。
        </p>
        <div className="actions">
          <button type="button" className="btn-primary" onClick={() => setDark(!dark)}>
            切换 {dark ? "浅色" : "深色"} 卡片主题
          </button>
        </div>
      </div>
    </div>
  );
}
`,
    css: `/* 切到右上角「编译产物」查看 chrome80 自动降级效果 */
.css-demo {
  min-height: 100vh;
  padding: 36px 20px;
  display: flex;
  justify-content: center;
  align-items: center;
  background: #f1f5f9;
  transition: background 0.2s ease;

  &.dark {
    background: #0f172a;

    & .showcase-card {
      background: #1e293b;
      border-color: #334155;
      color: #f8fafc;

      & p { color: #94a3b8; }
      & code { background: #0f172a; color: #fb923c; }
    }
  }
}

.showcase-card {
  position: relative;
  max-width: 460px;
  padding: 28px;
  border-radius: 16px;
  background: #ffffff;
  border: 1px solid #e2e8f0;
  box-shadow: 0 16px 36px #0f172a14;

  & .badge {
    display: inline-block;
    font-size: 11px;
    font-weight: 700;
    padding: 3px 10px;
    border-radius: 999px;
    background: #ffedd5;
    color: #c2410c;
  }

  & h2 {
    margin: 12px 0 8px;
    font-size: 20px;
  }

  & p {
    margin: 0 0 20px;
    font-size: 13px;
    line-height: 1.7;
    color: #475569;
  }

  & code {
    padding: 2px 5px;
    border-radius: 4px;
    background: #f1f5f9;
    color: #c2410c;
    font-size: 12px;
  }
}

.btn-primary {
  padding: 9px 16px;
  border: none;
  border-radius: 9px;
  background: #ea580c;
  color: #ffffff;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;

  &:hover {
    background: #c2410c;
  }
}
`,
  },
  {
    id: "ts-lowering",
    iconKey: "zap",
    titleZh: "TS 语法降级",
    titleEn: "TS Lowering",
    descZh: "Enum / ?. / ?? / 类字段",
    descEn: "Enum / ?. / ?? / Class",
    tsx: `import React, { useState } from "react";

enum BuildStatus {
  Idle = "IDLE",
  Fast = "BLAZING_FAST",
}

class CompilerStats {
  engine = "esb-rs";
  wasmKB = 772;
  #secret = "zero-gc";

  describe(extra?: { note?: string }) {
    const note = extra?.note ?? "Chrome 80+ Ready";
    return \`\${this.engine} (\${this.wasmKB} KiB · \${this.#secret}) — \${note}\`;
  }
}

export default function App() {
  const [note, setNote] = useState("");
  const stats = new CompilerStats();
  const status: BuildStatus = note ? BuildStatus.Fast : BuildStatus.Idle;

  return (
    <div className="ts-box">
      <div className="ts-card">
        <h3>TypeScript 特性降级演示</h3>
        <p className="ts-out">{stats.describe(note ? { note } : undefined)}</p>
        <p className="ts-meta">当前枚举状态：<code>{status}</code></p>
        <input
          className="ts-input"
          value={note}
          onChange={(e) => setNote(e.target.value)}
          placeholder="输入备注测试 ?. 与 ?? 降级行为..."
        />
        <p className="ts-tip">
          提示：在左侧栏把 <strong>target</strong> 切换为 <code>es2017</code> 并勾选 <strong>Minify</strong>，再切到「编译产物」查看 <code>#secret</code> 私有字段、<code>enum</code>、<code>?.</code> 与 <code>??</code> 的完整降级代码。
        </p>
      </div>
    </div>
  );
}
`,
    css: `.ts-box {
  min-height: 100vh;
  padding: 36px 20px;
  background: #f8fafc;
  display: flex;
  justify-content: center;
  align-items: flex-start;
}
.ts-card {
  width: 100%;
  max-width: 500px;
  padding: 24px;
  border-radius: 14px;
  background: #fff;
  border: 1px solid #e2e8f0;
}
.ts-card h3 { margin: 0 0 12px; font-size: 18px; }
.ts-out {
  padding: 12px;
  border-radius: 9px;
  background: #0f172a;
  color: #38bdf8;
  font-family: ui-monospace, monospace;
  font-size: 13px;
}
.ts-meta { font-size: 13px; color: #475569; }
.ts-input {
  width: 100%;
  height: 38px;
  padding: 0 12px;
  border: 1px solid #cbd5e1;
  border-radius: 8px;
  font-size: 13px;
  margin: 8px 0 14px;
}
.ts-tip {
  margin: 0;
  font-size: 12px;
  line-height: 1.65;
  color: #64748b;
  background: #fff7ed;
  border: 1px solid #fed7aa;
  border-radius: 9px;
  padding: 10px 12px;
}
`,
  },
];
