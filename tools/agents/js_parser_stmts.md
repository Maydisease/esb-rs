# Task "js_parser_stmts": the rest of the parse pass of `js_parser` and `ts_parser`

`internal/js_parser` already has:
- `js_parser.go` lines 1–5600 (parser struct, options, scopes, symbols, literals, properties,
  arrow functions, expressions, JSX, templates) in `src/js_parser.rs` and `src/js_parser_expr.rs`;
- `ts_parser.go` lines 1–1359 (TypeScript type skipping, generics, backtracking, `interface`/`type`)
  in `src/ts_parser.rs`.

Read `tools/agents/js_parser_parse.md` and `AGENTS.md` first: all decisions (arena memory model,
`LexResult<T>` without panics, names as `&'a [u8]`, `logger::Path.text` as `Vec<u8>`, explicit
iteration or depth handling for deep nesting) apply here.

## What to port

1. `reference/esbuild/internal/js_parser/js_parser.go` lines **5601–8656** (everything remaining
   before `pushScopeForVisitPass`), in order, into new file(s) in `internal/js_parser/src/` (e.g.
   `js_parser_decls.rs` for lines 5601–7100 and `js_parser_stmts.rs` for lines 7101–8656, or one
   file `js_parser_stmts.rs` — whichever is cleaner):
   - `parseAndDeclareDecls`, `requireInitializers`, `forbidInitializers`, `parseClauseAlias`,
     `parseImportClause`, `parseExportClause`, `parseBinding`, `parseFn`, `validateFunctionName`,
     `validateDeclaredSymbolName`, `parseClassStmt`, `parseClassExpr`, `parseClass`,
     `parseLabelName`, `parsePath`, `maybeWarnAboutAssertKeyword`, `parseFnStmt`,
     `parseDecorators`, `parseDecorator`, `textForParenthesesSuggestion`, `parseStmt`,
     `addImportRecord`, `parseFnBody`, `forbidLexicalDecl`, `forbidUsingInSwitch`,
     `parseStmtsUpTo`, `generateTempRef`, `generateTopLevelTempRef`.
2. `reference/esbuild/internal/js_parser/ts_parser.go` lines **1360–1821**, in order, appended to
   `internal/js_parser/src/ts_parser.rs`:
   - `parseTypeScriptEnumStmt`, `parseTypeScriptImportEqualsStmt`,
     `getOrCreateExportedNamespaceMembers`, `parseTypeScriptNamespaceStmt`.
   (Lines 1822–2086 are visit-pass closure/inlining helpers; leave those for the visit pass.)
3. Remove ALL parse-pass seams:
   - Delete `internal/js_parser/src/seam_types.rs` (all 3 remaining methods `parse_clause_alias`,
     `parse_export_clause`, `parse_path` are now ported).
   - Remove the parse-pass stand-ins from `internal/js_parser/src/seam.rs` (`parse_and_declare_decls`,
     `parse_binding`, `parse_fn`, `parse_class_expr`, `parse_decorators`, `parse_fn_body`,
     `parse_stmts_up_to`, and move the already-ported helpers `require_initializers`,
     `forbid_lexical_decl`, `forbid_using_in_switch`, `text_for_parentheses_suggestion`,
     `validate_function_name`, `ParseBindingOpts`, `FnKind`, `DecoratorContextFlags` to their real
     homes in order). Keep only visit/lowering-pass items in `seam.rs`.
   - Note that `logger::Path.text` is now `Vec<u8>`, so `parse_path` and `add_import_record` keep
     exact raw bytes (including lone surrogates from `import "\uD800"`).
4. Remove the parse-pass seam instrumentation in `tools/oracle/js_parser/expr_test.go` and
   regenerate `expr.tsv` so ALL 10,958 expression cases (0 `seam:` skips!) are verified end-to-end!

## Testing against Go

Add a **whole-file parse-pass oracle** (`tools/oracle/js_parser/parse_pass_test.go`, plus corpus
files as needed) that runs the first half of Go's `Parse` (up to `parseStmtsUpTo(js_lexer.TEndOfFile, ...)`
before `prepareForVisitPass`), dumps the complete AST/statements via `js_ast_text/dump.go` (already
in `include.txt`), symbols, whole scope tree, `scopesInOrder`, import records, parser state flags
set by the parse pass, and log messages. The Rust test runs the same parse pass through a
`#[doc(hidden)] pub` entry point and compares hashes (keeping golden files under 3 MB, with a few
hundred readable samples and `ORACLE_TRANSCRIPT` support).

Inputs:
- All inputs extracted from `js_parser_test.go` and `ts_parser_test.go` (JS, TS, JSX, TSX) across
  option combinations that affect the parse pass (strict/sloppy, TS, JSX, experimental decorators,
  unsupported JS features, minify, mangle, output formats);
- Generated edge cases for every statement form, `using`/`await using`, `for`/`for-in`/`for-of`/
  `for-await`, `switch`, `try`/`catch`/`finally`, labels, functions/generators/async, classes
  (fields, static blocks, private names, decorators, TS `abstract`/`override`/parameter properties/
  accessibility), imports/exports & import attributes/assertions, lone surrogates in import paths
  (`import "\uD800"`), TS enums/namespaces/`import =`, every error message in the range, and deep
  nesting (10,000 levels of blocks/statements/bindings without stack overflow).

Note: `tools/run_oracle.sh js_parser` runs `TestZZOracle`; make sure `parse_pass_test.go` runs and
verifies/updates its golden cleanly without colliding with `expr_test.go`'s `TestMain` or
`ts_types_test.go`'s `init()`.

Files you may touch: `internal/js_parser/**`, `tools/oracle/js_parser/**`. Do NOT touch
`internal/js_ast`, `internal/ast`, `internal/logger`, or root `Cargo.toml`.
Build directory name: `agent-js_parser_stmts`. Accept with `tools/accept.sh js_parser`.
