# Task "css_decls_rest": declaration processing of the CSS parser (without colors)

`internal/css_parser` has the parser itself. What it calls to process declarations isn't ported:
`src/decls_seam.rs` has stand-ins that do nothing. Two agents are porting that code at the same
time. This task is everything except colors and gradients; the other agent ports
`css_decls_color.go`, `css_color_spaces.go` and `css_decls_gradient.go`. Don't touch what isn't yours.

Port, each into a Rust file of the same name in `internal/css_parser/src`: `css_decls.go` (567
lines), `css_reduce_calc.go` (605), `css_decls_animation.go`, `css_decls_border_radius.go`,
`css_decls_box.go`, `css_decls_box_shadow.go`, `css_decls_composes.go`, `css_decls_container.go`,
`css_decls_font.go`, `css_decls_font_family.go`, `css_decls_font_weight.go`,
`css_decls_list_style.go` and `css_decls_transform.go` (about 2,800 lines together). Then delete
`decls_seam.rs`: everything in it is yours. What your code calls from the other agent's three files
(`lowerAndMinifyColor`, `lowerAndMinifyGradient`, `parseColor` and so on) goes to
`src/seam_decls.rs` with the signature it will have and a `TODO:` (see "Large tasks" in the rules);
a stand-in returns its input unchanged.

Numbers in `calc()` go through `go_std::math` and `go_std::strconv` (never `f64` methods like
`powf` or Rust's number formatting: see "Known behavior differences" in `AGENTS.md`).

The oracle is the one that is there (`tools/oracle/css_parser`: add `decls_test.go` next to the
files). It leaves out input that reaches the stand-ins of `decls_seam.rs`: take those filters out
for what you port, and keep leaving out what reaches a color function (mark such cases on the Go
side, and assert in the Rust test that everything that isn't marked matches). Cover every property
that `processDeclarations` handles, with and without minifying and lowering, under the unsupported
features and prefix data that change the result: every shorthand and its long forms (box, border
radius, font, list style, animation, container, inset), `composes` with every form and error,
`transform` functions and their simplifications, `calc()` reduction with every operator, unit and
function, nested and invalid ones, and the cases of `css_parser_test.go` for these properties.

Files you may touch: the Rust files named above in `internal/css_parser/src` (all new),
`seam_decls.rs` (new), `decls_seam.rs` (to delete), the `mod` lines in `src/lib.rs`, the call sites
of the stand-ins in the four parser files where a signature has to change (say which), new test
files in `internal/css_parser/tests` and changes to `tests/golden.rs` for the filters,
`tools/oracle/css_parser/decls_test.go` and the filters in `oracle_test.go`. Build directory name:
`agent-css_decls_rest`. Accept with `tools/accept.sh css_parser`.
