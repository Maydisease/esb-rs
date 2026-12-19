// Monaco Editor integration (VS Code engine) with React 18 + JSX + CSS IntelliSense
// and automatic fallback to native <textarea> if offline (Chrome 80+ compatible).

import { REACT_DTS } from "./vendor/react-types.js";
import { SEMANTIC_LEGEND, computeTsxSemanticTokens } from "./highlighter.js";

const LOCAL_MONACO_BASE = new URL("./vendor/monaco", import.meta.url).href.replace(/\/$/, "");
// Files >= 512 KiB enter Monaco Large File Mode (VS Code Piece Tree virtual scroll,
// bypassing tsWorker/cssWorker to prevent OOM while rendering all 500k+ lines smoothly).
export const MONACO_LARGE_FILE_BYTES = 512 * 1024;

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
    }, timeoutMs || 15000);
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
  var base = LOCAL_MONACO_BASE;
  await loadScript(base + "/vs/loader.js", 15000);
  if (typeof window.require !== "function") {
    throw new Error("AMD loader missing");
  }

  // Direct same-origin Web Worker — zero external CDN, zero data: URL wrapper!
  window.MonacoEnvironment = {
    baseUrl: base + "/",
    getWorkerUrl: function () {
      return base + "/vs/base/worker/workerMain.js";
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
  if (!monaco) throw new Error("Failed to initialize local Monaco Editor");
  return monaco;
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
      if (model.getValueLength() >= MONACO_LARGE_FILE_BYTES) {
        return { data: new Uint32Array(0), resultId: null };
      }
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
  var baseLangByKey = { tsx: "typescript", css: "css" };
  var initialTsx = initialFiles.tsx || "";
  var initialCss = initialFiles.css || "";
  var models = {
    tsx:
      monaco.editor.getModel(tsxUri) ||
      monaco.editor.createModel(
        initialTsx,
        initialTsx.length >= MONACO_LARGE_FILE_BYTES ? "plaintext" : "typescript",
        tsxUri
      ),
    css:
      monaco.editor.getModel(cssUri) ||
      monaco.editor.createModel(
        initialCss,
        initialCss.length >= MONACO_LARGE_FILE_BYTES ? "plaintext" : "css",
        cssUri
      ),
  };
  var lastTextByKey = { tsx: initialTsx, css: initialCss };

  function applyEditorPerformanceMode(isLarge, readOnly) {
    editor.updateOptions({
      readOnly: Boolean(readOnly || isLarge),
      folding: !isLarge,
      links: !isLarge,
      matchBrackets: isLarge ? "never" : "always",
      occurrencesHighlight: isLarge ? "off" : "singleFile",
      renderValidationDecorations: isLarge ? "off" : "editable",
      bracketPairColorization: { enabled: !isLarge },
      wordBasedSuggestions: isLarge ? "off" : "currentDocument",
      quickSuggestions: isLarge ? false : { other: true, comments: false, strings: true },
      suggestOnTriggerCharacters: !isLarge,
      parameterHints: { enabled: !isLarge },
      "semanticHighlighting.enabled": !isLarge,
    });
  }

  var suppressChange = false;
  var editor = monaco.editor.create(containerEl, {
    model: models[activeFile] || models.tsx,
    theme: "esb-dark",
    largeFileOptimizations: true,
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
    var val = editor.getValue();
    lastTextByKey[currentKey] = val;
    if (typeof onChange === "function") {
      onChange(currentKey, val);
    }
  });

  function setModelContentSafe(fileKey, text) {
    var model = models[fileKey] || models.tsx;
    var baseLang = baseLangByKey[fileKey] || "typescript";
    var isLarge = text.length >= MONACO_LARGE_FILE_BYTES;
    var targetLang = isLarge ? "plaintext" : baseLang;
    var currentLang = model.getLanguageId ? model.getLanguageId() : baseLang;

    // Order matters: switch to plaintext BEFORE loading large text so tsWorker never receives a 20 MB payload;
    // switch back to typescript/css AFTER replacing large text with small text!
    if (isLarge && currentLang !== "plaintext") {
      monaco.editor.setModelLanguage(model, "plaintext");
    }
    if (lastTextByKey[fileKey] !== text) {
      model.setValue(text);
      lastTextByKey[fileKey] = text;
    }
    if (!isLarge && currentLang !== targetLang) {
      monaco.editor.setModelLanguage(model, targetLang);
    }
    return { model: model, isLarge: isLarge };
  }

  return {
    monaco: monaco,
    editor: editor,
    setFile: function (fileKey, text, readOnly) {
      suppressChange = true;
      var res = setModelContentSafe(fileKey, text || "");
      if (editor.getModel() !== res.model) {
        editor.setModel(res.model);
      }
      applyEditorPerformanceMode(res.isLarge, readOnly);
      editor.setScrollTop(0);
      suppressChange = false;
      return res.isLarge;
    },
    setValue: function (text, readOnly) {
      var currentKey = editor.getModel() === models.css ? "css" : "tsx";
      return this.setFile(currentKey, text, readOnly);
    },
    getValue: function () {
      return editor.getValue();
    },
    setCompatMarkers: function (fileKey, markers) {
      var model = models[fileKey];
      if (!model) return;
      var formatted = (markers || []).map(function (m) {
        return {
          severity: monaco.MarkerSeverity.Warning,
          startLineNumber: m.line || 1,
          startColumn: m.column || 1,
          endLineNumber: m.line || 1,
          endColumn: (m.column || 1) + Math.max(1, m.length || 8),
          message: m.message || "",
          source: "esb-rs (MDN BCD)",
        };
      });
      monaco.editor.setModelMarkers(model, "esb-compat", formatted);
    },
    layout: function () {
      editor.layout();
    },
  };
}
