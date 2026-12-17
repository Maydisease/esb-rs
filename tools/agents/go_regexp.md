# Task "go_regexp": Go's regular expressions on top of the `regex` crates

esbuild compiles regular expressions with Go's `regexp` and only ever asks if one matches
(`MatchString`): plugin filters, `sideEffects` globs, glob imports, mangling of properties, Yarn PnP
ignore patterns. Read "Regular expressions" under "Decisions" in `AGENTS.md`: the syntax and the
error messages have to be Go's, and the matching is done by the Rust `regex` engine because it is
faster. The crate `internal/go_regexp` exists and already depends on `regex-syntax` and
`regex-automata` (don't add other dependencies; you may change the features of these two).

1. Port the parser of Go's `regexp/syntax` (`$(go env GOROOT)/src/regexp/syntax`: `parse.go`,
   `perl_groups.go`, `regexp.go` as far as needed, and `simplify.go` only if the translation needs
   it; keep the license header) so that the same patterns are accepted and the error text is the
   same (`regexp.Compile` returns "error parsing regexp: ..." and esbuild prints it). Flags are those
   of `regexp.Compile` (Perl syntax). Go's Unicode tables and case folding are in the standard
   library of the pinned Go version: where a class comes from them (`\pL`, `(?i)`), make sure the
   result is the same set as Go's, and say in the report how (which Unicode version each side has,
   and what you did about differences).
2. Translate the parsed expression into a `regex_syntax::hir::Hir` and build a
   `regex_automata::meta::Regex` from it. The semantics have to be Go's: `\d`, `\w`, `\s` and `\b`
   are ASCII-only, `.` doesn't match `\n` unless `(?s)`, `^` and `$` without `(?m)` match only at
   the ends, and the input is bytes that Go reads rune by rune, so a byte that isn't valid UTF-8 is
   one U+FFFD (see `go_std::utf8::to_string_like_go`; decide whether to match on converted text or
   to make the automaton treat such bytes that way, measure both, and say what you chose).
3. The API: `compile(pattern: &str) -> Result<Regexp, Error>` with `Error`'s `Display` being Go's
   text, `Regexp::match_string(&self, text: &[u8]) -> bool`, `Regexp::string()`. `Regexp` is `Send +
   Sync` and cheap to clone. Don't change `config::Regexp`; say in the report how it should use this.

The oracle (`tools/oracle/go_regexp`, a program) compares with Go: for thousands of patterns (every
syntax form of `parse.go`, every error, the patterns that esbuild itself builds for globs, patterns
from esbuild's tests and documentation, random combinations of pieces, pathological ones that would
be slow with backtracking) whether it compiles and the error text; and for the ones that compile,
the result of matching many inputs (generated from the pattern's own pieces so that many match,
plus empty input, non-ASCII, invalid UTF-8, very long input). Also a benchmark against Go for the
three hot uses (a plugin filter like `\.tsx?$` over 100,000 paths, a `sideEffects` glob pattern, a
mangle pattern like `_$` over 100,000 names): put it in `tools/bench/go_regexp` with a script, and
report the numbers.

Files you may touch: `internal/go_regexp/**`, `tools/oracle/go_regexp/**`, `tools/bench/go_regexp/**`.
Build directory name: `agent-go_regexp`. Accept with `tools/accept.sh go_regexp`.
