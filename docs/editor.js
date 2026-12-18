// Monaco Editor integration (VS Code engine) with React 18 + JSX + CSS IntelliSense
// and automatic fallback to native <textarea> if offline (Chrome 80+ compatible).

import { REACT_DTS } from "./vendor/react-types.js";
import { SEMANTIC_LEGEND, computeTsxSemanticTokens } from "./highlighter.js";

const MONACO_CDN_BASES = [
  "https://cdn.jsdelivr.net/npm/monaco-editor@0.45.0/min",
  "https://cdnjs.cloudflare.com/ajax/libs/monaco-editor/0.45.0/min",
  "https://unpkg.com/monaco-editor@0.45.0/min",
];

function loadScript(src, timeoutMs) {
  return new Promise(function (resolve, reject) {
    var done = false;
    var s = document.createElement("script");
    s.src = src;
    s.async = true;
    var timer = setTimeout(function () {
      if (!done) {
        done = true;
        reject(new Error("Timeout loading " + src));
      }
    }, timeoutMs || 8000);
    s.onload = function () {
      if (!done) {
        done = true;
        clearTimeout(timer);
        resolve();
      }
    };
    s.onerror = function () {
      if (!done) {
        done = true;
        clearTimeout(timer);
        reject(new Error("Failed to load " + src));
      }
    };
    document.head.appendChild(s);
  });
}

async function loadMonacoAmd() {
  var lastErr = null;
  for (var i = 0; i < MONACO_CDN_BASES.length; i++) {
    var base = MONACO_CDN_BASES[i];
    try {
      await loadScript(base + "/vs/loader.js", 7000);
      if (typeof window.require !== "function") {
        throw new Error("AMD loader missing");
      }

      // Cross-origin Web Worker bootstrapper (required on GitHub Pages & localhost)
      window.MonacoEnvironment = {
        getWorkerUrl: function () {
          var code =
            "self.MonacoEnvironment = { baseUrl: '" +
            base +
            "/' };" +
            "importScripts('" +
            base +
            "/vs/base/worker/workerMain.js');";
          return "data:text/javascript;charset=utf-8," + encodeURIComponent(code);
        },
      };

      window.require.config({ paths: { vs: base + "/vs" } });

      var monaco = await new Promise(function (resolve, reject) {
        window.require(
          ["vs/editor/editor.main"],
          function (m) {
            resolve(m || window.monaco);
          },
          function (err) {
            reject(err);
          }
        );
      });
      if (monaco) return monaco;
    } catch (err) {
      lastErr = err;
    }
  }
  throw lastErr || new Error("Failed to load Monaco Editor");
}

function registerReactSnippets(monaco) {
  monaco.languages.registerCompletionItemProvider("typescript", {
    triggerCharacters: ["<"],
    provideCompletionItems: function (model, position) {
      var word = model.getWordUntilPosition(position);
      var range = {
        startLineNumber: position.lineNumber,
        endLineNumber: position.lineNumber,
        startColumn: word.startColumn,
        endColumn: word.endColumn,
      };
      var kind = monaco.languages.CompletionItemKind.Snippet;
      var rule = monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet;
      return {
        suggestions: [
          {
            label: "useState",
            kind: kind,
            insertText: "const [${1:state}, set${1/(.*)/${1:/capitalize}/}] = useState<${2:string}>(${3:''});",
            insertTextRules: rule,
            detail: "React Hook: useState",
            range: range,
          },
          {
            label: "useEffect",
            kind: kind,
            insertText: "useEffect(() => {\n  ${1}\n}, [${2}]);",
            insertTextRules: rule,
            detail: "React Hook: useEffect",
            range: range,
          },
          {
            label: "useMemo",
            kind: kind,
            insertText: "const ${1:memoized} = useMemo(() => {\n  return ${2};\n}, [${3}]);",
            insertTextRules: rule,
            detail: "React Hook: useMemo",
            range: range,
          },
          {
            label: "useCallback",
            kind: kind,
            insertText: "const ${1:fn} = useCallback((${2}) => {\n  ${3}\n}, [${4}]);",
            insertTextRules: rule,
            detail: "React Hook: useCallback",
            range: range,
          },
          {
            label: "rfc",
            kind: kind,
            insertText:
              "export default function ${1:App}() {\n  return (\n    <div className=\"${2:container}\">\n      ${3}\n    </div>\n  );\n}",
            insertTextRules: rule,
            detail: "React Functional Component",
            range: range,
          },
          {
            label: "jsx-div",
            kind: kind,
            insertText: "<div className=\"${1:box}\">${2}</div>",
            insertTextRules: rule,
            detail: "JSX <div> element",
            range: range,
          },
          {
            label: "jsx-button",
            kind: kind,
            insertText: "<button type=\"button\" onClick={${1:() => {}}}>${2:Click}</button>",
            insertTextRules: rule,
            detail: "JSX <button> element",
            range: range,
          },
          {
            label: "jsx-input",
            kind: kind,
            insertText:
              "<input value={${1:value}} onChange={(e) => ${2:setValue}(e.target.value)} placeholder=\"${3}\" />",
            insertTextRules: rule,
            detail: "Controlled JSX <input>",
            range: range,
          },
        ],
      };
    },
  });
}

/**
 * Create a Monaco-powered dual-file editor (file:///App.tsx + file:///styles.css)
 * inside `containerEl`, keeping fallback textarea visible until Monaco finishes mounting.
 */
export async function mountMonacoEditor(options) {
  var containerEl = options.containerEl;
  var initialFiles = options.initialFiles;
  var activeFile = options.activeFile || "tsx";
  var onChange = options.onChange;
  var onRun = options.onRun;

  var monaco = await loadMonacoAmd();

  // Configure TypeScript + React JSX language service
  var ts = monaco.languages.typescript;
  ts.typescriptDefaults.setCompilerOptions({
    target: ts.ScriptTarget.ES2020,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.NodeJs,
    jsx: ts.JsxEmit.React,
    jsxFactory: "React.createElement",
    jsxFragmentFactory: "React.Fragment",
    allowSyntheticDefaultImports: true,
    esModuleInterop: true,
    allowNonTsExtensions: true,
    noEmit: true,
    strict: false,
  });
  ts.typescriptDefaults.setDiagnosticsOptions({
    noSemanticValidation: false,
    noSyntaxValidation: false,
  });
  ts.typescriptDefaults.addExtraLib(REACT_DTS, "file:///node_modules/@types/react/index.d.ts");

  // Disable Monaco 0.45 legacy CSS validator (it flags modern CSS Nesting `&` selectors as syntax errors),
  // while keeping full CSS syntax highlighting, property IntelliSense, and inline color pickers.
  if (monaco.languages.css && monaco.languages.css.cssDefaults) {
    monaco.languages.css.cssDefaults.setOptions({
      validate: false,
    });
  }

  registerReactSnippets(monaco);

  // Register semantic syntax highlighter for rich VS Code One Dark Pro JSX/TSX colors
  monaco.languages.registerDocumentSemanticTokensProvider("typescript", {
    getLegend: function () {
      return SEMANTIC_LEGEND;
    },
    provideDocumentSemanticTokens: function (model) {
      return {
        data: computeTsxSemanticTokens(model),
        resultId: null,
      };
    },
    releaseDocumentSemanticTokens: function () {},
  });

  // Rich VS Code One Dark Pro inspired theme matching the esb-rs Playground palette (#0b1120)
  monaco.editor.defineTheme("esb-dark", {
    base: "vs-dark",
    inherit: true,
    rules: [
      { token: "comment", foreground: "64748b", fontStyle: "italic" },
      { token: "keyword", foreground: "c084fc" },
      { token: "keyword.flow", foreground: "c084fc" },
      { token: "delimiter", foreground: "94a3b8" },
      { token: "delimiter.bracket", foreground: "cbd5e1" },
      { token: "string", foreground: "4ade80" },
      { token: "number", foreground: "fb923c" },
      { token: "regexp", foreground: "f472b6" },
      { token: "type.identifier", foreground: "2dd4bf" },
      { token: "identifier", foreground: "e2e8f0" },
      // Semantic token colors (JSX tags, components, props, functions, TS types)
      { token: "jsxTag", foreground: "f87171" },
      { token: "jsxComponent", foreground: "fbbf24" },
      { token: "jsxAttr", foreground: "fcd34d", fontStyle: "italic" },
      { token: "function", foreground: "60a5fa" },
      { token: "type", foreground: "2dd4bf" },
      { token: "property", foreground: "93c5fd" },
      // CSS tokens
      { token: "tag.css", foreground: "f87171" },
      { token: "attribute.name.css", foreground: "60a5fa" },
      { token: "attribute.value.css", foreground: "4ade80" },
      { token: "attribute.value.number.css", foreground: "fb923c" },
      { token: "attribute.value.unit.css", foreground: "fb923c" },
      { token: "attribute.value.hex.css", foreground: "fcd34d" },
      { token: "keyword.css", foreground: "c084fc" },
    ],
    colors: {
      "editor.background": "#0b1120",
      "editor.foreground": "#e2e8f0",
      "editor.lineHighlightBackground": "#131c2e",
      "editorLineNumber.foreground": "#475569",
      "editorLineNumber.activeForeground": "#94a3b8",
      "editorCursor.foreground": "#fb923c",
      "editor.selectionBackground": "#334155",
      "editorGutter.background": "#080d1a",
      "editorWidget.background": "#0f172a",
      "editorWidget.border": "#334155",
      "editorSuggestWidget.background": "#0f172a",
      "editorSuggestWidget.border": "#334155",
      "editorSuggestWidget.selectedBackground": "#1e293b",
    },
  });

  var tsxUri = monaco.Uri.parse("file:///App.tsx");
  var cssUri = monaco.Uri.parse("file:///styles.css");
  var models = {
    tsx: monaco.editor.getModel(tsxUri) || monaco.editor.createModel(initialFiles.tsx || "", "typescript", tsxUri),
    css: monaco.editor.getModel(cssUri) || monaco.editor.createModel(initialFiles.css || "", "css", cssUri),
  };

  var suppressChange = false;
  var editor = monaco.editor.create(containerEl, {
    model: models[activeFile] || models.tsx,
    theme: "esb-dark",
    "semanticHighlighting.enabled": true,
    fontSize: 13,
    lineHeight: 21,
    fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", monospace',
    tabSize: 2,
    insertSpaces: true,
    minimap: { enabled: false },
    scrollBeyondLastLine: false,
    automaticLayout: true,
    smoothScrolling: true,
    cursorBlinking: "smooth",
    bracketPairColorization: { enabled: true },
    autoClosingBrackets: "always",
    autoClosingQuotes: "always",
    formatOnPaste: true,
    quickSuggestions: { other: true, comments: false, strings: true },
    suggestOnTriggerCharacters: true,
    parameterHints: { enabled: true },
    padding: { top: 12, bottom: 16 },
    scrollbar: {
      verticalScrollbarSize: 8,
      horizontalScrollbarSize: 8,
    },
  });

  // Cmd+Enter / Ctrl+Enter -> Run Playground
  editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.Enter, function () {
    if (typeof onRun === "function") onRun();
  });

  editor.onDidChangeModelContent(function () {
    if (suppressChange) return;
    var currentKey = editor.getModel() === models.css ? "css" : "tsx";
    if (typeof onChange === "function") {
      onChange(currentKey, editor.getValue());
    }
  });

  return {
    monaco: monaco,
    editor: editor,
    setFile: function (fileKey, text, readOnly) {
      var model = models[fileKey] || models.tsx;
      suppressChange = true;
      if (model.getValue() !== text) {
        model.setValue(text);
      }
      if (editor.getModel() !== model) {
        editor.setModel(model);
      }
      editor.updateOptions({ readOnly: Boolean(readOnly) });
      editor.setScrollTop(0);
      suppressChange = false;
    },
    setValue: function (text, readOnly) {
      var model = editor.getModel();
      if (!model) return;
      suppressChange = true;
      if (model.getValue() !== text) {
        model.setValue(text);
      }
      editor.updateOptions({ readOnly: Boolean(readOnly) });
      editor.setScrollTop(0);
      suppressChange = false;
    },
    getValue: function () {
      return editor.getValue();
    },
    layout: function () {
      editor.layout();
    },
  };
}
