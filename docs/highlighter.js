// Fast zero-dependency TSX/JSX semantic tokenizer for Monaco Editor's
// DocumentSemanticTokensProvider (colors JSX tags, JSX props, React components,
// Hooks/function calls, and TypeScript types like VS Code One Dark Pro).

export const SEMANTIC_LEGEND = {
  tokenTypes: [
    "jsxTag",       // 0: <div>, <button>, </li>
    "jsxComponent", // 1: <App>, <MetricBadge />
    "jsxAttr",      // 2: className=, onClick=, value=
    "function",     // 3: useState, useMemo, addTodo, map
    "type",         // 4: TodoItem, Priority, React, Record
    "property",     // 5: .length, .done, .target
  ],
  tokenModifiers: [],
};

const JS_KEYWORDS = new Set([
  "import", "export", "from", "default", "as", "const", "let", "var",
  "function", "return", "if", "else", "for", "while", "do", "switch",
  "case", "break", "continue", "new", "typeof", "instanceof", "in", "of",
  "try", "catch", "finally", "throw", "async", "await", "yield", "class",
  "extends", "implements", "interface", "type", "enum", "true", "false",
  "null", "undefined", "void", "this", "super", "static", "readonly",
  "public", "private", "protected", "keyof", "infer", "never", "any",
  "unknown", "string", "number", "boolean", "object", "symbol",
]);

/**
 * Scan lines of a TSX/TS model and emit Monaco semantic token quintuples:
 * [deltaLine, deltaStartChar, length, tokenTypeIndex, tokenModifiersBitset]
 */
export function computeTsxSemanticTokens(model) {
  var lineCount = model.getLineCount();
  // Guard huge stress-test files (>500 lines already truncated to ~200 lines in editor)
  var maxLines = Math.min(lineCount, 800);
  var rawTokens = [];
  var inBlockComment = false;

  for (var lineIdx = 0; lineIdx < maxLines; lineIdx++) {
    var line = model.getLineContent(lineIdx + 1);
    var len = line.length;
    var i = 0;

    while (i < len) {
      var ch = line.charCodeAt(i);

      // Block comment continuation
      if (inBlockComment) {
        var endBlock = line.indexOf("*/", i);
        if (endBlock < 0) {
          i = len;
        } else {
          inBlockComment = false;
          i = endBlock + 2;
        }
        continue;
      }

      // Line comment
      if (ch === 47 && i + 1 < len && line.charCodeAt(i + 1) === 47) {
        break;
      }

      // Start block comment
      if (ch === 47 && i + 1 < len && line.charCodeAt(i + 1) === 42) {
        inBlockComment = true;
        i += 2;
        continue;
      }

      // Skip string / template literals
      if (ch === 34 || ch === 39 || ch === 96) {
        var quote = ch;
        i += 1;
        while (i < len) {
          var c2 = line.charCodeAt(i);
          if (c2 === 92) {
            i += 2;
            continue;
          }
          if (c2 === quote) {
            i += 1;
            break;
          }
          i += 1;
        }
        continue;
      }

      // JSX opening/closing tag: <div, </div, <Component, </Component
      if (ch === 60) { // '<'
        var j = i + 1;
        var isClosing = false;
        if (j < len && line.charCodeAt(j) === 47) { // '/'
          isClosing = true;
          j += 1;
        }
        if (j < len && isIdentStart(line.charCodeAt(j))) {
          var tagStart = j;
          while (j < len && isTagIdentPart(line.charCodeAt(j))) j += 1;
          var tagName = line.slice(tagStart, j);
          var nextCh = j < len ? line.charCodeAt(j) : 0;
          // Distinguish JSX tags from TypeScript generics like useState<TodoItem[]>
          var isLowerHtml = tagName.charCodeAt(0) >= 97 && tagName.charCodeAt(0) <= 122;
          var looksLikeJsx =
            isClosing ||
            nextCh === 62 || // '>'
            nextCh === 32 || // ' '
            nextCh === 9 ||  // '\t'
            nextCh === 47 || // '/>'
            j === len;
          // Avoid treating `Array<string>` or `Record<Priority, string>` as JSX
          var prevNonSpace = findPrevNonSpace(line, i - 1);
          var precededByIdent = prevNonSpace >= 0 && isIdentPart(line.charCodeAt(prevNonSpace));

          if (looksLikeJsx && !precededByIdent) {
            rawTokens.push([lineIdx, tagStart, tagName.length, isLowerHtml ? 0 : 1]);
            // Scan JSX attributes on the same line until '>'
            if (!isClosing) {
              var k = j;
              while (k < len) {
                var kc = line.charCodeAt(k);
                if (kc === 62) { // '>'
                  k += 1;
                  break;
                }
                if (kc === 123) { // '{' expression inside JSX prop — let main loop scan inside
                  break;
                }
                if (kc === 34 || kc === 39) {
                  var q = kc;
                  k += 1;
                  while (k < len) {
                    if (line.charCodeAt(k) === 92) { k += 2; continue; }
                    if (line.charCodeAt(k) === q) { k += 1; break; }
                    k += 1;
                  }
                  continue;
                }
                if (isIdentStart(kc)) {
                  var aStart = k;
                  while (k < len && isTagIdentPart(line.charCodeAt(k))) k += 1;
                  var aLen = k - aStart;
                  // Skip spaces after attr name to check '='
                  var eq = k;
                  while (eq < len && line.charCodeAt(eq) === 32) eq += 1;
                  if (eq < len && line.charCodeAt(eq) === 61) { // '='
                    rawTokens.push([lineIdx, aStart, aLen, 2]);
                  }
                  continue;
                }
                k += 1;
              }
              i = k;
              continue;
            }
            i = j;
            continue;
          }
        }
        i += 1;
        continue;
      }

      // Identifiers: functions, JSX prop on multiline tag, TS types, member properties
      if (isIdentStart(ch)) {
        var idStart = i;
        i += 1;
        while (i < len && isIdentPart(line.charCodeAt(i))) i += 1;
        var word = line.slice(idStart, i);
        if (JS_KEYWORDS.has(word)) continue;

        var after = i;
        while (after < len && line.charCodeAt(after) === 32) after += 1;
        var afterCh = after < len ? line.charCodeAt(after) : 0;
        var prevIdx = findPrevNonSpace(line, idStart - 1);
        var prevCh = prevIdx >= 0 ? line.charCodeAt(prevIdx) : 0;

        // Multiline JSX attribute: indented `className=...`, `onClick={...}`, `value={...}`
        if (
          afterCh === 61 && // '='
          (after + 1 >= len || line.charCodeAt(after + 1) !== 61) && // not '==' or '==='
          prevIdx < 0 && // start of line (multiline JSX prop)
          idStart > 0
        ) {
          rawTokens.push([lineIdx, idStart, word.length, 2]);
          continue;
        }

        // Function call or declaration: `useState(`, `useMemo<T>(`, `addTodo(`
        if (afterCh === 40 || (afterCh === 60 && word.charCodeAt(0) >= 97 && word.charCodeAt(0) <= 122)) {
          rawTokens.push([lineIdx, idStart, word.length, 3]);
          continue;
        }

        // PascalCase TypeScript types / interfaces / React components (not ALL_CAPS constants)
        var firstCode = word.charCodeAt(0);
        if (firstCode >= 65 && firstCode <= 90 && !isAllUpper(word)) {
          rawTokens.push([lineIdx, idStart, word.length, 4]);
          continue;
        }

        // Member property access: `.length`, `.done`, `.target`
        if (prevCh === 46) { // '.'
          rawTokens.push([lineIdx, idStart, word.length, 5]);
          continue;
        }
        continue;
      }

      i += 1;
    }
  }

  // Sort & deduplicate tokens by (line, startChar) as required by Monaco delta encoding
  rawTokens.sort(function (a, b) {
    return a[0] !== b[0] ? a[0] - b[0] : a[1] - b[1];
  });

  var data = [];
  var prevLine = 0;
  var prevChar = 0;
  for (var t = 0; t < rawTokens.length; t++) {
    var tok = rawTokens[t];
    if (t > 0 && tok[0] === rawTokens[t - 1][0] && tok[1] === rawTokens[t - 1][1]) continue;
    var deltaLine = tok[0] - prevLine;
    var deltaChar = deltaLine === 0 ? tok[1] - prevChar : tok[1];
    data.push(deltaLine, deltaChar, tok[2], tok[3], 0);
    prevLine = tok[0];
    prevChar = tok[1];
  }

  return new Uint32Array(data);
}

function isIdentStart(c) {
  return (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c === 95 || c === 36;
}

function isIdentPart(c) {
  return isIdentStart(c) || (c >= 48 && c <= 57);
}

function isTagIdentPart(c) {
  return isIdentPart(c) || c === 45; // '-' for custom tags & data-*/aria-* attrs
}

function findPrevNonSpace(str, fromIdx) {
  for (var i = fromIdx; i >= 0; i--) {
    var c = str.charCodeAt(i);
    if (c !== 32 && c !== 9) return i;
  }
  return -1;
}

function isAllUpper(word) {
  var hasLetter = false;
  for (var i = 0; i < word.length; i++) {
    var c = word.charCodeAt(i);
    if (c >= 97 && c <= 122) return false;
    if (c >= 65 && c <= 90) hasLetter = true;
  }
  return hasLetter;
}
