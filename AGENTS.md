# esbuild → Rust port

A 1:1 port of [esbuild](https://github.com/evanw/esbuild) from Go to Rust. The goal is identical
observable behavior (byte-for-byte identical output and log messages) with performance at least as good
as the Go version.

- Go reference source: `reference/esbuild` (pinned to commit `f6058f8364fe7ab91ca57a83e02577ed74c9cae4`).
  Never edit it. Always port from this checkout, not from memory.
- Each Go package is one crate at the same path (`internal/logger` → crate `esbuild_logger`). Crates
  depend on each other under the Go package name (`logger::`, `helpers::`, `ast::`) via
  `[workspace.dependencies]` in the root `Cargo.toml`.
- `internal/go_std` is the only crate with no Go counterpart. It reproduces Go standard library behavior
  that esbuild's output depends on (UTF-8 decoding rules, `%q`, base64, `strings.ToLower`, ...).

## Commands

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets      # must be warning-free
cargo fmt --all                             # also run this after any generator
cargo check --workspace --target x86_64-pc-windows-gnu   # Windows-only code can't run here, only compile

python3 tools/gen_msg_ids.py     # logger: msg_ids.rs, vs_ids.rs
python3 tools/gen_tables.py      # css_ast, compat, js_ast (unicode.rs), js_lexer (tables.rs)
python3 tools/gen_js_ast_clone_in.py   # js_ast: clone_in.rs (after changing a node type)
python3 tools/gen_config_tables.py     # config: known_globals.rs
python3 tools/port_js_lexer_test.py   # js_lexer: tests/js_lexer_test.rs
(cd tools/gen_isprint && go run . > ../../internal/go_std/src/isprint_table.rs)
(cd tools/gen_casefold && go run . > ../../internal/go_std/src/casefold_table.rs)
cargo test --workspace --features esbuild_arena/bump-nodes   # the same tests with AST nodes in the arena
tools/run_oracle.sh <crate>      # regenerate internal/<crate>/tests/golden/<crate>.tsv from real Go

tools/run_bench.sh js_lexer bench/data/typescript.js   # same benchmark against Go and Rust
```

Benchmark inputs aren't checked in. Get the one above with
`curl -L -o bench/data/typescript.js https://unpkg.com/typescript@5.4.5/lib/typescript.js`.

`.cargo/config.toml` switches this workspace to the sparse crates.io index because the user-level cargo
config points at the full git index, which hangs.

## How correctness is checked

1. Go tests are ported next to the code (`tests/<name>_test.rs`, or an in-crate `mod` when they test
   private items).
2. Every crate also has a Go "oracle" (`tools/oracle/<crate>/main.go`) that runs the real Go
   implementation on thousands of generated inputs and writes self-describing golden data. The Rust test
   `tests/golden.rs` replays it. When porting a package, add an oracle for it. Include invalid UTF-8,
   out-of-range values, and ties in the generated inputs, since that's where ports diverge.
3. Check that a golden test can fail: mutate the Rust code once and watch it fail.
4. `tools/run_oracle.sh` has a time limit because some inputs make the Go code loop forever. When that
   happens, find the input, keep the oracle from generating it, and make the Rust code terminate (list
   it under "Known behavior differences" below).
5. An oracle that needs things the Go package doesn't export is a test inside that package instead:
   `tools/oracle/<crate>/oracle_test.go` with a `TestZZOracle` function that writes to the file named
   by `ORACLE_OUT` (see `fs`). `run_oracle.sh` copies it into the Go package and removes it afterward.
6. Results that depend on the platform (the real file system in `fs`) are recorded together with the
   platform they came from, and the Rust test skips them elsewhere with a note. The data in the repo is
   from macOS on a case-insensitive volume. Regenerate it on Linux to check Linux.
7. For stateful code (the JS lexer), a case is an input plus a script of operations, and the expected
   result is a transcript of the state after each operation. Only a hash of the transcript is stored;
   `ORACLE_TRANSCRIPT=<golden line number> tools/run_oracle.sh js_lexer` prints the Go transcript.

## Porting conventions

- Names map mechanically so Go and Rust can be grepped against each other: function `FooBar` →
  `foo_bar`; type names unchanged; Go constructor functions stay free functions (`NewDeferLog` →
  `new_defer_log`).
- Closed sets of `iota` constants become enums whose variants keep the Go name, re-exported from the
  crate root (`logger.LevelInfo` → `logger::LevelInfo`). Bit flags and other typed constants become
  module-level `SCREAMING_SNAKE` constants (`ast.IsUnused` → `ast::IS_UNUSED`), declared with
  `go_std::go_flags!`.
- Go `int` → `isize` when it can be negative or comes from user input, `usize` for counts and indices.
- Keep the Go comments. Mark every deliberate difference from Go with a `Note:` comment and every
  unfinished piece with `TODO:`.
- Strings: a Go `string` is arbitrary bytes. Use `&[u8]` / `Vec<u8>` / `go_std::SharedBytes` for
  anything that comes from source file contents (it may be invalid UTF-8, and offsets are byte offsets
  that can fall inside a character), and `String` / `&str` for message text and paths. Names of
  symbols, properties and enum members are bytes too (see "Decisions" below). Iterate
  with `go_std::utf8::runes`, never `str::chars`, when porting a Go `for range` over such data.
- Go operator precedence differs from Rust: in Go `<<` and `&` bind tighter than `+` and `|`. Fully
  parenthesize when porting bit arithmetic.
- Go's `sort.Sort` is unstable; the port uses stable sorts. That only differs for elements that compare
  equal, which esbuild's comparators avoid. Don't generate such ties in oracles.
- The current code point of a lexer is `Option<char>` (`None` at the end of the file, where Go uses -1),
  which can be matched on directly (`Some('a'..='z')`).
- `panic(LexerPanic{})` becomes `return Err(LexerPanic)`, and everything that can report a syntax
  error returns `LexResult<T>` and is called with `?`. The functions that report an error return the
  error value, so Go's `lexer.SyntaxError()` is `return Err(self.syntax_error())`. This isn't done
  with unwinding because a WebAssembly module can't catch a panic (verified: it traps). Go's
  `defer`/`recover` at the parser's entry point is just the function returning the `Result`.
- Go errors that are compared by identity or shown to the user are `fs::Error`, whose `Display` is
  the text of Go's `err.Error()`. Go functions that return a canonical and an original error return
  `Result<T, fs::ReadError>`; ones that return `(string, bool)` return `Option<String>`.
- A Go interface that is passed around (`fs.FS`) is `Arc<dyn Trait>`. A lazily computed value that Go
  guards with a mutex and a flag is a `OnceLock`.
- File contents are `SharedBytes` (bytes, not necessarily UTF-8). Paths are `String`.
- The Go package `internal/test` is the crate `esbuild_test`, imported as `test_util` (`test` is taken
  by the Rust test harness).
- Nil receivers: where Go calls methods on a possibly-nil pointer, either take `Option<&mut T>`
  (`LineColumnTracker` in `Log::add_error`) or make the type itself represent "disabled" (`helpers::Timer`).

## Working with agents

The user asked for the work to be split between Codex agents (`gpt-6.3-astra`, reasoning effort
`xhigh`) with a lead who directs and reviews them. How that works:

- At most five Codex agents and five Gemini agents (`tools/agents/launch.sh <task> --gemini`: the
  Antigravity CLI with Gemini 4 Neon, high) run at the same time (the user's limits).
- A task is a file `tools/agents/<task>.md` that names the Go files to port and the files the agent
  may touch. Tasks that run at the same time must not share files. `tools/agents/RULES.md` is given
  to every agent. Start one with `tools/agents/launch.sh <task>`; its log and its report are in
  `target/agents/<task>/`. Agents run in the `workspace-write` sandbox and don't commit.
- A worktree gets its own copy of the Go reference, so oracles of different agents can't collide.
- A task that depends on a crate that another agent is changing is started with
  `tools/agents/launch.sh <task> --worktree`. It then works in `target/worktrees/<task>` on the branch
  `agent/<task>`, against the last commit. To accept it: run `tools/accept.sh` inside the worktree,
  review and commit there, merge the branch into `main`, run the gate again on `main`, then
  `git worktree remove` it.
- Shared files (root `Cargo.toml`, this file, `tools/progress.py`, `internal/arena`) are only
  changed by the lead. Create the crate and add it to the workspace before starting an agent on it.
- Review with `tools/agents/review.sh <task> <crate>...` (report, changed files, gate), break the code
  with `tools/agents/mutate.sh` (prefer comparisons and constants at their boundaries), and land
  accepted work with `tools/agents/land.sh`. Agents' reports have been wrong about what their tests
  catch, so check the claims that matter instead of repeating them.
- Nothing is accepted on the agent's word. The lead runs `tools/accept.sh <crate>`, repeats a few
  mutations to see the tests fail, reads the diff (`git status`, `git diff`), and only then commits,
  updates `tools/progress.py` and reports the percentage. Work that fails goes back to the agent
  (`codex exec resume`) or is reverted.

## Where to continue

In this order (the first two are the decisions below, and come before code that depends on them):

1. The rest of the parse pass of `js_parser`: statements, bindings, functions and classes
   (`js_parser.go:5601–8656`) and the rest of `ts_parser.go` (lines 1360 on: enums, `import =`,
   namespaces, closures). Expressions (`js_parser.go:2166–5600`) and TS type skipping
   (`ts_parser.go:1–1359`) are ported and wired together.
2. The visit pass (`js_parser.go:8657` on) and the lowering files. With both passes there, compare
   whole trees with Go through `js_ast_text` and port `js_parser_test.go` and `ts_parser_test.go`.
3. Port `css_parser_test.go` and `css_printer_test.go` (all declaration, color, gradient and
   `calc()` files of `css_parser` are now ported with no seams left).
4. Step 2 of the bytes decision and wiring `go_regexp` into `config`/`pkg/api`, then `resolver`,
   `cache_ast.go`, `graph`, `bundler`, `linker`, the rest of `pkg/api` and `pkg/cli`, serve and
   watch, `cmd/esbuild`.
5. Measure the parser against Go once `js_parser` can parse a whole file (`tools/run_bench.sh`
   now covers both `js_lexer` and `js_printer`).

## Decisions that are made but not implemented yet

The user left both to the lead, to be decided for accuracy and performance. Do them in this order,
each before the code that depends on it is written. Step 1 of the first one is done; the rest
hasn't been started.

### Strings that can hold lone surrogates or invalid UTF-8 become bytes

A Go string is bytes, and a few of esbuild's strings really aren't UTF-8: `helpers.UTF16ToString`
writes a lone surrogate from a string literal as three bytes that aren't valid UTF-8 (35 calls in
`js_parser`), and the CSS lexer copies bytes of the source as they are. A `&str` can't hold either,
so today they turn into U+FFFD and the output differs from Go. Bytes are exact and cost nothing at
run time (no validation). An encoding inside valid UTF-8 was considered and rejected: it changes
lengths and sort order, which the minifier and the linker depend on.

1. **Done.** These are `&'a [u8]` (keys of maps included): `ast::Symbol.original_name`, the keys of
   `js_ast::Scope.members`, `TSNamespaceMembers`, `lazily_generated_propery_accesses`,
   `AST.ts_enums` (inner), `AST.mangled_props`, `AST.reserved_props` and
   `Part.import_symbol_property_uses` (inner), and `EInlinedEnum.comment`. What follows from them is
   bytes too: `renamer::Renamer::name_for_symbol` and everything else in `renamer`, the names in the
   parser (`new_symbol`, `declare_symbol`, `load_name_from_ref`), `js_printer::Options.ts_enums`,
   `css_printer::Options.local_names`, and the mangle cache (`api::MangleCache`,
   `config::MangleCache`: `HashMap<Vec<u8>, Option<Vec<u8>>>`). `js_ast_text` writes these fields as
   `b"..."`. Cases with lone surrogates are compared with Go for mangled properties (parser), enum
   members (dump, printer) and the mangle cache (parse and print). `EDot.name`, `ClauseItem`,
   `NamedImport.alias` and the keys of `named_exports` stay `&str`: Go only puts identifiers there,
   or reports an error first. **The rule for new code: a name is bytes.** Pass an identifier with
   `.as_bytes()`, a literal as `b"name"`; only convert to text for a message
   (`go_std::strconv::quote` takes bytes) or to match a regular expression
   (`go_std::utf8::to_string_like_go`, which sees a bad byte the way Go's `regexp` does).
2. Before `resolver` is ported, change `logger::Path.text` (import paths: `import "\uD800"`, and
   `url()` in CSS with invalid bytes) and with it the paths in `fs` to bytes. Also the names that
   the CSS parser reads (they go through a lossy conversion in `css_parser.rs` today) and the keys
   of `css_ast::AST.local_scope` and `global_scope`. This also removes the
   known difference that a file whose name isn't UTF-8 can be listed but not opened on Unix.

### Regular expressions: the `regex` crate behind a port of Go's syntax

esbuild only asks if a regular expression matches (plugin filters, `sideEffects` globs in
`package.json`, glob imports, mangling of properties, Yarn PnP ignore patterns), and three of those
run for every path or property name. Both Go's `regexp` and Rust's `regex` run in linear time and
Rust's is much faster, but they don't accept the same syntax (`\d`, `\w`, `\s` and `\b` are
ASCII-only in Go, `\Q...\E` exists only in Go) and Go's error text is part of esbuild's messages. So:

- **Done (`internal/go_regexp`).** Ports Go 1.26.1's `regexp/syntax` parser (`parse.go`,
  `perl_groups.go`, needed parts of `regexp.go`/`simplify.go`) with Go Unicode 15.0.0 tables,
  lowers directly to `regex-syntax` HIR, and matches via `regex-automata::meta::Regex`. Verified
  with 9,634 compile checks and 612,493 match checks against Go.
- Next: wire `go_regexp::compile` into `config::Regexp` at the call sites
  (`config.go:741`, `api_impl.go:439`, `resolver.go:684`, `package_json.go:445`, `yarnpnp.go:496`).
  `versionRegex` in `api_impl.go` is a fixed pattern and is parsed by hand.

## Status

**After every completed task, report how much of the whole port is left as a percentage** (the user
asked for this). Update `PORTED` in `tools/progress.py`, run `python3 tools/progress.py`, and give
the total and the remaining percentage in the report. It measures lines of Go ported, so say that it
doesn't count the Go tests and snapshots that still have to be ported.

| Go package | Status |
|---|---|
| `internal/logger` | Done. Windows console code compiles but has never been run. |
| `internal/helpers` | Done. `stack.rs` can't match Go's stack format. |
| `internal/ast` | Done. |
| `internal/compat` | Done. |
| `internal/css_ast` | Done. |
| `internal/arena` | Not a Go package: where AST memory comes from. Done. |
| `internal/css_lexer` | Done. |
| `internal/js_lexer` | Done. |
| `internal/js_ast` | Done. |
| `internal/config` | Done. Go's `regexp` fields are a `Regexp` type that wraps a matcher function; compiling a regular expression is left to the caller until the API layer picks an engine (a decision for the user). |
| `internal/test` | Done. |
| `internal/fs` | Done. The zip reader (`zip.rs`) replaces Go's `archive/zip` and uses the `miniz_oxide` crate for DEFLATE. |
| `internal/sourcemap` | Done. |
| `internal/renamer` | Done. |
| `internal/js_printer` | Done, tested on trees that Go's parser produced (through `js_ast_text`), and benchmarked against Go on `typescript.js` (faster in all three configurations, byte-for-byte identical checksums). `CloneIn` for the `js_ast` types is generated by `tools/gen_js_ast_clone_in.py`: run it again after changing a node type. |
| `internal/css_printer` | Done, tested on trees built from text. The Go tests that parse CSS first come with `css_parser`. |
| `internal/js_ast_text` | Not an esbuild package: a text form of a whole `js_ast::AST` that Go writes (`tools/oracle/js_ast_text/dump.go`) and Rust reads and writes. It lets the parser and the printer be compared with Go separately. Done. |
| `internal/css_parser` | Done. All files including declarations, colors, color spaces, gradients, and `calc()` reduction are ported with all seams removed (`css_parser_test.go` and `css_printer_test.go` remain to be ported). |
| `internal/go_url` | Not an esbuild package: what esbuild uses of Go's `net/url`. Done. |
| `internal/go_regexp` | Not an esbuild package: Go 1.26.1 `regexp/syntax` parser lowered to `regex-syntax` HIR + `regex-automata::meta::Regex`. Done. |
| `internal/cache` | `cache_fs.go` and the non-AST parts of `cache.go` (`FSCache`, `SourceIndexCache`, `CacheSet`). `cache_ast.go` awaits `js_parser`. |
| `internal/js_parser` | `json_parser.go`, `sourcemap_parser.go`, `global_name_parser.go`, `js_parser.go` lines 1–5600 (parser struct, scopes, symbols, literals, expressions, properties, arrow functions, JSX, templates), `ts_parser.go` lines 1–1359 (TS type skipping, generics, backtracking, `interface`/`type`), `newParser` and `ParseDefineExpr`. Next: statements, bindings, functions, classes (`js_parser.go:5601–8656`) and `ts_parser.go:1360+`, then visit and lowering passes. |
| `internal/resolver` | Only `dataurl.go` (with its own base64 and percent decoding, which can use `go_std` and `go_url` now). |
| `internal/api_helpers` | Done. |
| `cmd/esbuild` | Only `stdio_protocol.go` and `version.go`. |
| `pkg/api` | The types of `api.go`, `api_js_table.go`, `favicon.go`, and from `api_impl.go` the option validation, message conversion, message formatting and metafile analysis (lines 1–900, 1201–1253, 2216–2591). Contexts, build, transform, plugins, serve and watch aren't ported. `seam.rs` has working copies of `resolver.IsPackagePath` and `bundler.DefaultExtensionToLoaderMap` until those packages exist. Uses `go_std::path::clean_str`. |
| `pkg/cli` | The parsing of command-line flags (`cli.go`, most of `cli_impl.go`, `mangle_cache.go`). `Run`, `runImpl` and `serveImpl` need the build API and aren't ported. |
| `internal/xxhash` | Done. |
| `internal/runtime` | Done. The Rust parser doesn't exist yet, so the runtime source isn't parsed by it in a test like the Go test does. |
| `internal/cli_helpers` | Done. It has its own `Loader` enum until `pkg/api` is ported. |
| everything else | Not started (see `tools/agents/` for the tasks that are running). |

Port order (dependency order): `fs` → rest of `css_ast` → rest of `js_ast` → rest of `config` → `renamer` / `sourcemap` / `runtime` → `js_parser` → `js_printer` → `css_parser` →
`css_printer` → `cache` → `resolver` → `graph` → `bundler` → `linker` → `xxhash` → `pkg/api` →
`pkg/cli` → `cmd/esbuild`.

## Performance

Measure against the Go version with `tools/run_bench.sh`; both sides run the same driver and must print
the same token count and checksum.

| Benchmark | Go 1.26.1 | Rust 1.89 |
|---|---|---|
| JS lexer, `typescript.js` (9.1 MB, 1.25M tokens), Apple M2 Max, best of 30 | 37–40 ms | 29–30 ms |
| JS printer default, `typescript.js` (8.82 MB out), best / median of 30 | 41.1 / 46.0 ms | 36.9 / 38.4 ms |
| JS printer minify whitespace, `typescript.js` (6.41 MB out), best / median of 30 | 28.3 / 30.8 ms | 25.3 / 25.9 ms |
| JS printer minify + sourcemap, `typescript.js` (6.41 MB + 3.93 MB sm), best / median of 30 | 82.0 / 85.0 ms | 70.5 / 73.0 ms |
| `go_regexp` (100k inputs, median of 31): plugin / sideEffects glob / mangle | 7.51 / 91.69 / 3.70 ms | 2.21 / 4.96 / 1.68 ms |

Every string token allocates a `Vec<u16>` (Go does the same). Backtracking doesn't copy the lexer:
`Lexer::snapshot` / `restore` / `commit` (`internal/js_lexer/src/snapshot.rs`) save a position.

## AST memory model (decided: one owner per node, storage chosen in the `arena` crate)

Go's AST is a graph of shared, mutable, garbage collected pointers: the parser mutates nodes in place,
and the linker builds new nodes that point at existing subtrees while other threads read them. The
Rust AST is an owned tree instead, and all of its memory comes from `internal/arena` (not a Go package):

- A Go `*EBinary` inside an `Expr` is an `arena::Box<'a, EBinary<'a>>`, and a Go slice that is part of
  the AST is an `arena::Vec<'a, T>`. Each has exactly one owner and is changed through `&mut`. No `Rc`,
  no `Cell`. An AST is `Send`.
- `'a` is the lifetime of the file's `arena::Arena`. Names and other plain data are `&'a str` /
  `&'a [T]`, either slices of the source text or copies made with `alloc.str()` / `alloc.slice()`.
- Everything is made through an `arena::Alloc<'a>` (`alloc.new_box(x)`, `alloc.new_vec()`,
  `alloc.vec_from_std(v)`), and operations that can grow a list take it too (`list.push(alloc, x)`).
  A list doesn't hold a reference to its arena, because an arena isn't thread-safe and an AST has to
  be able to move to another thread (a test caught this: bumpalo's own `Vec` isn't `Send`).
- Where nodes and lists are stored is one switch, the `bump-nodes` feature of `arena`: on the heap
  (default, freed node by node) or in the arena (freed all at once). Both are tested
  (`cargo test -p esbuild_arena` and `... --features bump-nodes`) and both are measured below. The
  final binary also sets mimalloc as the global allocator where it's available.
- Don't put anything that owns heap memory in an AST (no `String`, no standard `Vec`) and don't rely
  on `Drop`: with `bump-nodes` nothing in the arena is ever dropped.
- Where Go puts the same node in two places, move it if the original isn't needed afterward and copy
  it with `CloneIn` (`x.clone_in(alloc)`) otherwise. Don't derive `Clone` on AST types. Mark each such
  place with a `Note:` comment. Most of these are in the linker.
- A Go node interface (`E`, `S`, `B`) is an enum whose variants are named after the node types, so the
  Go type switch `case *js_ast.EArray:` is `E::EArray(e)`. Nodes that are no bigger than a pointer
  (`ENumber`, `EBoolean`, `ENull`, ...) are stored inline, which replaces Go's shared instances
  (`ENullShared`). `Expr`, `Stmt` and `Binding` are 24 bytes, like in Go.
- A Go field named `...OrNil` is an `Option`. A Go string in a node is `&'a str`, except for text
  copied from the source as-is (regular expressions, comments, JSX text, raw template contents, the
  hashbang), which is `&'a [u8]` because it isn't necessarily valid UTF-8.
- Go's scopes point to each other. Here all scopes of a file are in a `js_ast::ScopeTree` and are
  referred to by `ScopeId`. The map that sibling TypeScript namespace blocks share (a Go map is a
  reference) is in the tree too, referred to by `TSNamespaceMembersId`.
- The result of parsing (`js_ast::AST`, `Part`, `Scope`) isn't itself in the arena, so it uses the
  standard `Vec` (imported as `StdVec` in `js_ast.rs`) and `HashMap`. Go maps iterate in random order
  and the Go code sorts where order matters. Do the same wherever a `HashMap` is iterated.
- Every node type has a `Default` (an expression field defaults to `EMissing`), so a node is written
  like a Go struct literal: `EDot { target, name, ..Default::default() }`.
- Go functions that build a new expression out of the parts of an existing one ("avoids mutating the
  input AST") take the expression apart here, because a node has one owner. They take ownership, or
  take `&mut` and only touch it when they return a replacement. `(Expr, bool)` results are
  `Result<Expr, Expr>` (the error gives the input back unchanged) or `Option<Expr>`. `expr.take()`
  moves an expression out and leaves `EMissing`. The printer, which works on a finished AST, will have
  to pass these functions a copy (`CloneIn`).
- `js_ast::Fn` (a node type) hides the closure trait when `js_ast::*` is imported. Write
  `std::ops::Fn(..)` for the trait.
- Tests for functions on expressions use a text form of expressions that both the Go oracle and the
  Rust test understand (`tools/oracle/js_ast/helpers.go`, `internal/js_ast/tests/helpers_golden.rs`).
  Add node kinds to both as later functions need them.
- `arena::Box` isn't the standard `Box`, so the compiler can't borrow two fields of a boxed node
  mutably at once. Write `let e = &mut **e;` first.
- With `bump-nodes`, `arena` has a little `unsafe` code (reading a value out of its slot). It's
  checked with Miri, which finds no undefined behavior and no leaks in either mode. Run it again after
  changing `arena` (the nightly toolchain has the `miri` component installed):
  `cargo +nightly miri test --workspace --features esbuild_arena/bump-nodes --test arena_test --test nodes --test op_table`
  (and the same without `--features`). A test that puts something that owns heap memory in an arena
  list is reported as a leak with `bump-nodes`, which is the rule above being broken, not a bug.

The experiment that led to this:

`prototypes/ast_models` measures three Rust representations against Go doing the same work (a
structure-only parser on the real lexer, a rewriting pass, and linker-style wrapping of every
statement). Run it with `tools/run_ast_models.sh bench/data/typescript.js`. Results for `typescript.js`
(1.2M nodes, 15,331 "statements"), Apple M2 Max, best of 15, all checksums identical:

| | build (incl. lexing) | rewrite | wrap statements | free |
|---|---|---|---|---|
| Go | 81 ms | 8.4 ms | 0.36 ms | (GC) |
| Go, GC disabled | 73 ms | 8.1 ms | 0.24 ms | never |
| `Box` per node, system allocator | 55 ms | 5.2 ms | 0.16 ms by moving, 24 ms by copying | 19 ms |
| `Box` per node, mimalloc | 40 ms | 5.2 ms | 0.06 ms by moving, 11 ms by copying | 6.3 ms |
| arena, one owner per node (`&mut`) | 42 ms | 5.3 ms | 0.04 ms by moving | 0 |
| arena, shared nodes (`&` + `Cell`) | 41 ms | 7.1 ms | 0.04 ms, original left intact | 0 |
| arena, shared nodes, mimalloc | 38 ms | 7.2 ms | 0.04 ms, original left intact | 0 |

What that shows:

- Every Rust variant is well ahead of Go. With mimalloc, `Box` and the arenas are within about 5% of
  each other for building plus rewriting. Without it, `Box` is about 30% slower to build.
- Only the shared arena can wrap existing statements without taking them out of the original tree,
  which is what Go's linker does. `Box` has to move them (fine if the linker owns the tree) or copy
  them (needed when the tree is cached for the next incremental build).
- `Box` has to free every node. That can be skipped at exit or done on another thread.
- The shared arena needs a lifetime on every AST type, `Cell` on every field the parser rewrites
  (which makes the AST not `Sync`, so sharing it between threads needs `unsafe` and discipline that the
  compiler can't check), and unsafe code for a cache entry to own both an AST and its arena.
- `Box` needs no unsafe code and is `Send + Sync` for free. The cost is that code which shares a node
  in Go has to be restructured, mostly in the linker.

### The same experiment as WebAssembly

`tools/run_ast_models_wasm.sh bench/data/typescript.js` runs the same workload with Go built the way
`esbuild-wasm` is (`GOOS=js GOARCH=wasm`) and Rust built for `wasm32-unknown-unknown`, both in Node 22:

| | build (incl. lexing) | rewrite | wrap statements | free | module size |
|---|---|---|---|---|---|
| Go | 410–430 ms | 70 ms | 2.6 ms | (GC) | 3,494 KB |
| Go, GC disabled | 285–295 ms | 21 ms | 1.1 ms | never | |
| `Box` per node (dlmalloc) | 58–60 ms | 6.7 ms | 0.11 ms by moving, 18 ms by copying | 25 ms | 261 KB |
| arena, one owner per node | 54–56 ms | 6.6 ms | 0.06 ms by moving | 0 | |
| arena, shared nodes | 52–54 ms | 9.7 ms | 0.05 ms, original left intact | 0 | |

(The sizes are for this small benchmark program, not for esbuild.)

The `arena` crate measured the same way ("port" in the output of both scripts), which shows that
going through it costs nothing compared to the hand-written models above:

| | native, mimalloc: build / free | WebAssembly: build / free |
|---|---|---|
| `Box` per node, written by hand | 41.9 ms / 6.4 ms | 53.0 ms / 18.8 ms |
| `arena`, nodes on the heap | 41.6 ms / 6.2 ms | 53.2 ms / 20.7 ms |
| arena with one owner, written by hand | 39.0 ms / 0 | 53.3 ms / 0 |
| `arena`, nodes in the arena (`bump-nodes`) | 38.3 ms / 0 | 51.8 ms / 0 |

What that adds to the picture:

- Rust is about 5–7x faster than Go here, and loses almost nothing compared to its own native build.
- mimalloc can't be used (the allocator is dlmalloc), and freeing a `Box` tree costs about 40% of the
  time it took to build it. That can't be moved to another thread, and it can't be skipped in a
  long-lived module, because linear memory never shrinks. So the arena is worth more here than it is
  natively. Whether a different allocator would close the gap hasn't been measured.
- **Unwinding doesn't work.** `wasm32-unknown-unknown` is `panic=abort`, so a syntax error reported by
  unwinding (what the lexer did at first) traps and kills the whole module. The lexer returns
  `Result` now (see "Conventions"). The same input is reported as an ordinary error in WebAssembly,
  and the lexer benchmark didn't change measurably (28–29 ms before, 29–30 ms after).
- Every library crate in the workspace compiles for `wasm32-unknown-unknown` today.

Still to revisit when the parser is ported: `js_lexer::Lexer::string_literal` returns a borrowed
`&[u16]`, so the parser has to copy it into the AST. It should be able to take the `Vec<u16>` instead,
which needs a look at how often the Go parser asks for the same token's string twice.

## Known behavior differences from Go (all deliberate)

- `helpers::quote_single` / `quote_for_json` terminate on text that ends inside a multi-byte sequence;
  the Go code loops forever.
- `logger::LineColumnTracker` stops at the end of the file for an offset past the end; Go loops forever.
- `css_ast::maybe_correct_declaration_typo` is deterministic for ambiguous typos; Go's answer depends on
  map iteration order.
- `css_lexer::range_of_identifier` stops at the end of the file; Go loops forever when an identifier
  runs up to the end of the file.
- `go_std::strconv::shortest_digits` / `format_float_g` are Go's shortest number formatting. Don't use
  Rust's `{}` / `{:e}` for numbers that end up in output: when a number is exactly halfway between two
  shortest candidates, Rust rounds up and Go rounds to even (1053.74566650390625 is `...9062` in Go and
  `...9063` in Rust). 43,000 numbers are compared against Go.
- `js_ast::expr_to_const_value`: Go converts a number to an integer in a way that depends on the
  processor when it doesn't fit. This does what Go does on arm64. It only matters for exactly 2^63,
  which Go inlines as a constant on arm64 and not on x86.
- `go_std::math` (sin, cos, atan2, cbrt, exp, log, pow, ...) gives the results of Go on arm64, bit
  for bit, on every platform. Go's own results differ in the last bits between arm64 and amd64
  (arm64 fuses multiply and add), so for some CSS color and `calc()` values Go on amd64 can print a
  different last digit than this port. `f64::mul_add` has no instruction on wasm32 and is slow there.
- `sourcemap`: encoding the most negative value as a VLQ never ends in Go (a signed shift); here it
  uses an unsigned shift and ends. `Finalize` on data that can't be advanced through loops forever in
  Go and returns an error here.
- `fs`: when two names in a mock file system or in a directory of a zip archive differ only by case,
  Go keeps whichever one its (randomly ordered) map yields last. Here it's the last one in input
  order for the mock, and the last one in sorted order for a zip archive.
- `fs`: file names that aren't valid UTF-8 (possible on Unix) are listed with U+FFFD in place of the
  invalid bytes, so such a file can be seen in a directory but not opened. Go passes the bytes through.
- `fs`: `ModKey` is filled in from `stat` on every Unix, where Go only does that on macOS, Linux and
  FreeBSD. On Windows the `mode` field only records "directory" and "read-only".
- `fs`: Go's hack that detects Windows from inside WebAssembly isn't ported (`check_if_windows`).
- File paths and message text must be valid UTF-8 (`String`); Go allows arbitrary bytes. The same goes
  for text that becomes a path or a name: `logger::Span.text` (source map URLs, JSX pragmas) and
  `js_lexer::Lexer::identifier` (an escaped lone surrogate, or a hashbang line, where `raw()` has the
  exact bytes). Invalid UTF-8 in those is replaced with U+FFFD.
