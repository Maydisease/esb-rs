// Copy the real Go lexer the way the parser does for speculative scans.
// [ saves the lexer and disables logging, ] restores it, ! commits the scan.
// A and B do the same for the outermost scan. p and q catch LexerPanic
// while looking ahead one token or decoding the current string.
package main

import (
	"fmt"
	"strings"

	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
)

func snapshotCases() {
	check := func(mode int, contents, script, compact string) {
		if !run(nil, mode, contents, script, compact) {
			panic(fmt.Sprintf("unexpected panic during %q on %q", script, contents))
		}
	}
	for _, mode := range []int{0, 1} {
		test := func(text, ops string) { check(mode, text, ops, "") }
		for _, token := range []string{"", "x", "await", "é", "\\u0061", "#x", "#\\u0061", "1_0n", "1n",
			"0.5", "077", "1e309", "!==", ">>=", "#!\xff\n", "/*#__PURE__*/ a", "/* @__KEY__ */ x", "/* @__NO_SIDE_EFFECTS__ */ x"} {
			for _, script := range []string{"[N]N", "[N!N", "[N[N]N]N", "[N[N!]N", "[[NN!]N", "[[N[N!A", "[N[NA", "[N[NB", "pN"} {
				test(token+"\n /* @jsx factory */ foo #\\u0062 42", script)
			}
		}
		for _, literal := range []string{"''", "'abc'", "'\\n'", "'\\7'", "'\\uD800'", "'😀'", "'\xff'", "`a`", "`x${"} {
			for _, script := range []string{"[NS]S", "S[NS]S", "[S]S", "[[NS!]S", "[NS[NS!]S", "S[N[NSAS", "qS"} {
				test(literal+" 'a\\nb' 'foo'", script)
			}
		}
		for _, invalid := range []string{"'", "\\u", "/*", "1e", "0x", "#", "'\\", "1__0", "'\n"} {
			test("a "+invalid, "pN")
			test("a "+invalid, "[p]N")
		}
		for _, literal := range []string{"'\\xZZ'", "'\\u{}'", "'\\u{110000}'", "`\\xZ`"} {
			test(literal+" 'x'", "q[NS]S")
		}
		test("", "[N]N")
		test("a\n<!-- x\nb", "[N]N")
		test("a\n--> x\nb", "[N]N")
		test("x >>==", "[NGG]NGG")
		test("x <<==", "[NLL]NLL")
		test("x /a/g", "[NR]NR")
		test("}a${x}", "[TK]TK")
		test("<'a&amp;b' 'c'>text&lt;{", "J[JS]SJJC[NS]S")
		test("<x> a\nb &amp; c { 'd' }", "JJC[NNS]S")
		test("<x a=\"x\\\"y", "[JJJJ]JJJJ")
		test("/*a*//*b*/x /*c*/ y /*d*//*e*//*f*/z /*g*/k", "[N[NN!]N")
		test("/*!a*/x /*!b*/ y /*!c*//*!d*/z /*!e*/k", "[N[NN]N]N")
		test("/* @jsx A @jsxFrag F @jsxRuntime A @jsxImportSource X */\n//# sourceMappingURL=a\nx "+
			"/* @jsx B @jsxFrag G @jsxRuntime B @jsxImportSource Y */\n//# sourceMappingURL=b\ny", "[N]")
		test("/* @jsx X\xff */ x /* @jsx two */ y", "[N]")
		test("a\n//# sourceMappingURL=x\n/* @jsx h @jsxFrag g @jsxRuntime automatic @jsxImportSource preact */ b", "[N]")
		test("x y", strings.Repeat("[", 128)+"N"+strings.Repeat("]", 128)+"N")
	}
	for _, mode := range []int{2, 3, 4} {
		check(mode, "\"\\u0061\" \"b\"", "S[NS]S", "")
		check(mode, "x /*a*/ y", "[N]N", "")
	}

	// When Next reuses the same backing array, a saved lexer sees the new
	// comments. Test each growth boundary and both of its neighbors without
	// storing tens of thousands of identical comments in the golden file.
	for n := 0; n <= 10000; {
		for m := n - 1; m <= n+1; m++ {
			if m < 0 {
				continue
			}
			text := strings.Repeat("/*!a*/", n) + "x" + strings.Repeat("/*!b*/", m) + "y/*!c*/z"
			check(1, text, "[NN]", fmt.Sprintf("comments:%d:%d", n, m))
		}
		src := logger.Source{Contents: strings.Repeat("/*!a*/", n+1) + "x"}
		lexer := js_lexer.NewLexer(logger.NewDeferLog(logger.DeferLogAll, nil), src, config.TSOptions{})
		n = cap(lexer.CommentsBeforeToken)
	}
}
