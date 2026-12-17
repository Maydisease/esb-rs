# Task "css_bytes_and_tests": CSS names as bytes + upstream `css_parser_test.go` and `css_printer_test.go`

`internal/css_parser` and `internal/css_printer` are now both 100% ported with no seams left, and
`logger::Path.text` is already `Vec<u8>`. Two things remain to finish CSS completely:

## 1. CSS names and scopes as bytes (Step 2 of the bytes decision in `AGENTS.md`)

Today `internal/css_parser/src/css_parser.rs` converts CSS identifiers/names through a lossy
`bytes_to_arena_str` into `&'a str`, which turns invalid UTF-8 bytes in CSS source into U+FFFD and
differs from Go. Change these to `&'a [u8]` (preserving raw source bytes just like Go):
- In `internal/css_ast`:
  - `AST.local_scope` and `AST.global_scope`: `HashMap<&'a [u8], LocRef>`;
  - `AST.layers_pre_import`, `AST.layers_post_import`, `AST.composes` (`Composes.names`),
    `RAtCharset.encoding`, `RAtNamespace.at_token`, `RAtKeyframes.at_token`, `RAtLayer.at_token`,
    `RAtLayer.names`, `RDeclaration.key_text`, `RSelector`/`SSAttribute`/`SSPseudoClass`/
    `NameToken`/`MediaQuery` name/text fields — every field in `css_ast` that holds text copied
    from CSS source or decoded CSS identifiers/strings. Keep fixed ASCII tokens like `matcher_op`
    or `a`/`b` only if Go only ever puts ASCII literals there; otherwise make them `&'a [u8]`.
- In `internal/css_parser`:
  - Remove `bytes_to_arena_str` (and `decoded_str` where it was only converting to `&'a str` for
    AST/scope storage); store exact `&'a [u8]` bytes in `css_ast`, `local_scope`, `global_scope`,
    and symbols. Use `go_std::utf8::to_string_like_go` or `go_std::strconv::quote` only where
    case-folding keywords or formatting diagnostic messages.
- In `internal/css_printer`:
  - Print those `&'a [u8]` fields byte-for-byte like Go (passing bytes directly without UTF-8 loss).
- Add oracle and unit test cases with invalid UTF-8 bytes in CSS identifiers, class/animation/
  container/layer/custom-property names, `composes`, `url()`, `@import`, and selectors, verifying
  byte-for-byte agreement with Go through both `css_parser` and `css_printer`.

## 2. Port `css_parser_test.go` and `css_printer_test.go`

`internal/css_parser/Cargo.toml` already has `css_printer` and `test_util` in `[dev-dependencies]`,
and `internal/css_printer/Cargo.toml` already has `css_parser` and `test_util` in `[dev-dependencies]`.
- Port ALL tests of `reference/esbuild/internal/css_parser/css_parser_test.go` (3,126 lines) into
  `internal/css_parser/tests/css_parser_test.rs` (split into submodules if helpful).
- Port ALL tests of `reference/esbuild/internal/css_printer/css_printer_test.go` (456 lines) into
  `internal/css_printer/tests/css_printer_test.rs`.
- Do NOT skip, weaken, or ignore any upstream test case. If any upstream test uncovers a real
  discrepancy between Rust and Go in `css_parser` or `css_printer`, fix the root cause in Rust and
  document it in your report.

Files you may touch: `internal/css_ast/**`, `internal/css_parser/**`, `internal/css_printer/**`,
`tools/oracle/css_ast/**`, `tools/oracle/css_parser/**`, `tools/oracle/css_printer/**`. Do NOT
touch `Cargo.toml` files, `AGENTS.md`, `tools/progress.py`, or crates outside CSS.
Build directory name: `agent-css_bytes_and_tests`. Accept with `tools/accept.sh css_ast css_parser css_printer`.
