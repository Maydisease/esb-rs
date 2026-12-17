# Task "css_decls_color": colors and gradients of the CSS parser

`internal/css_parser` has the parser itself. What it calls to process declarations isn't ported:
`src/decls_seam.rs` has stand-ins that do nothing. Two agents are porting that code at the same
time. This task is the color half; the other agent ports `css_decls.go` (which calls into this
code) and the remaining files, and replaces `decls_seam.rs`. Don't touch what isn't yours.

Port, each into a Rust file of the same name in `internal/css_parser/src`:
`css_decls_color.go` (938 lines), `css_color_spaces.go` (620) and `css_decls_gradient.go` (1,038).
What they call from the other agent's files (for example `tryToReduceCalcExpression`) goes to
`src/seam_color.rs` with the signature it will have and a `TODO:` (see "Large tasks" in the rules).

The digits that come out of the color math end up in the output, so the arithmetic has to be Go's
bit for bit: use `go_std::math` for every function of Go's `math` package (never the methods of
`f64` such as `powf`, `sin`, `cbrt`), keep the order of operations of the Go code exactly, and note
that Go on arm64 fuses `x*y + z` into one operation where the Go compiler chooses to: read the note
in `internal/go_std/src/math.rs` and "Known behavior differences" in `AGENTS.md`, then find out for
this code (compare with the oracle on arm64; if a result differs in the last bit, that is the
reason) and write down which expressions needed `mul_add`.

The oracle is a test inside the Go package (`tools/oracle/css_parser`: add `color_test.go` next to
the files there). It calls the functions of these files directly on tokens (build the tokens by
parsing a declaration value with the parser, as the Go code does) and compares the resulting
tokens and log messages byte for byte: every color syntax (names, hex in every length, `rgb`,
`hsl`, `hwb`, `lab`, `lch`, `oklab`, `oklch`, `color()` with every color space, `color-mix`,
relative colors where supported, `none`, percentages, angles in every unit, out-of-range and
out-of-gamut values), under every combination of the unsupported features that change the result
and with and without minifying; every gradient function with stops, hints, double positions and
interpolation in every color space and hue direction; tens of thousands of random colors. Also
port the color cases of `css_parser_test.go` as inputs.

Files you may touch: `internal/css_parser/src/css_decls_color.rs`, `css_color_spaces.rs`,
`css_decls_gradient.rs`, `seam_color.rs` (all new), the `mod` lines in `src/lib.rs`, new test files
in `internal/css_parser/tests`, `tools/oracle/css_parser/color_test.go` and other new files there.
Build directory name: `agent-css_decls_color`. Accept with `tools/accept.sh css_parser`.
