# Task "go_url": Go's `net/url` and the last three functions of `helpers/path.go`

esbuild uses Go's standard `net/url` package for source map URLs and file URLs. Rust has no
equivalent with identical behavior, so port what esbuild uses into the crate `internal/go_url` (it
exists and is empty). Find every use in the Go reference first
(`grep -rn 'url\.' reference/esbuild/internal reference/esbuild/pkg --include=*.go`): at least
`url.Parse`, the `URL` struct with its fields, `URL.String`, `URL.ResolveReference`, `URL.IsAbs`,
`url.PathEscape` / `PathUnescape` / `QueryEscape` / `QueryUnescape` where used, and the escaping
rules behind `EscapedPath` / `RawPath` / `Opaque` / `Fragment`. Port from the Go standard library
source (`$(go env GOROOT)/src/net/url/url.go`), keeping its license header, and match its error
messages exactly.

Then finish `reference/esbuild/internal/helpers/path.go`: port `IsFileURL`, `FileURLFromFilePath`
and `FilePathFromFileURL` into `internal/helpers/src/path.rs` (see the TODO there; `fs` is ported).

The oracle (`tools/oracle/go_url`) has to compare parsing, printing and resolving for thousands of
URLs: generated from pieces (schemes, hosts with ports and IPv6, userinfo, paths with dots and
percent-escapes, queries, fragments, opaque forms, Windows drive paths, invalid escapes, control
characters, non-ASCII and invalid UTF-8), plus every pair of base and reference for resolving,
including the examples from RFC 3986 section 5.4. Compare all fields and error messages.

Files you may touch: `internal/go_url/**`, `tools/oracle/go_url/**`, `internal/helpers/src/path.rs`,
`internal/helpers/Cargo.toml`, `internal/helpers/tests/**`, `tools/oracle/helpers/**`. Build
directory name: `agent-go_url`. Accept with `tools/accept.sh go_url helpers`.
