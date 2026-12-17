package js_parser

import (
	"bufio"
	"fmt"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func oracleDefine(out *bufio.Writer) {
	emit := func(text string) {
		define, inject := ParseDefineExpr(text)
		var b strings.Builder
		fmt.Fprintf(&b, "%d/%s/", define.InjectedDefineIndex.GetIndex(), strings.Join(define.Parts, ","))
		oracleExpr(&b, js_ast.Expr{Data: define.Constant})
		b.WriteByte('/')
		oracleExpr(&b, js_ast.Expr{Data: inject})
		oracleEmit(out, "define", "", test.SourceForTest(text), b.String(), logger.NewDeferLog(logger.DeferLogAll, nil))
	}
	// All lexer keywords at the head and in a property position. "null" and
	// "this" pass the identifier check. "import" needs "meta" after the dot.
	var words []string
	for word := range js_lexer.Keywords {
		words = append(words, word)
	}
	sort.Strings(words)
	for _, word := range words {
		emit(word)
		emit(word + ".x")
		emit(word + ".meta")
		emit("a." + word)
		emit("a." + word + ".b")
	}
	for _, text := range []string{
		"", " ", ".", ".a", "a.", "a..b", "a .b", "a. b", " a", "a ", "a;", "a()", "a?.b", "a[b]", "a.0", "0.b", "a/#",
		// JSX factory/fragment expressions from js_parser_test.go.
		"h", "f", "a.b.c", "React.createElement", "React.Fragment", "this.foo.bar", "import.meta.foo.bar",
		"import.meta", "import.Meta", "import.meta.", "import.meta.x", "import.metax", "import.meta.true", "import.meta.0",
		"null.foo", "null ", " null", "false ", "true.x", "let", "yield", "interface.foo", "await", "async", "undefined", "NaN", "Infinity",
		"$", "_", "$0", "0x", "π", "π.中文", "𐐀.π", "🍎", "a\u200c", "\u200d", "\\u0061", "a.\\u0062",
		"0", "-0", "-1", "1e-999", "1e999", "-.125", "1.5", "0.25", "1.e3", "0xFF", "01", "08", "1_234", "1e+", "--1",
		"1n", "-1n", "0xffn", "1_0n", "1234567890123456789012345678901234567890n", "9007199254740993",
		"\"\"", "'x'", "`x`", "\"a.b\"", "\"\\ud800\"", "\"\\udfff\"", "\"\\uD800\\uDC00\"", "\"\\u{110000}\"",
		"[]", "[1,2]", "[1n,0xffn]", "[null,true,false]", "[1,]", "[", "[1", "[1,2]more", "[undefined]", "/*a*/true",
		"{}", "{\"__proto__\":1}", "{\"a\":0,\"a\":1}", "{\"x\": [1,-0,{\"y\":true}]}", "{a:1}", "{\"a\":}", "{}{}", "true false",
		"\xff", "π.\xff", "a\xed\xa0\x80", "\xf0\x90", "\xc0\x80", "\ufefftrue", "\u2028null", "#!foo\nnull",
	} {
		emit(text)
	}
	for i := 0; i < 256; i++ {
		c := string([]byte{byte(i)})
		emit("a." + c)
		emit(c + ".x")
		emit("\"" + c + "\"")
	}
	for _, depth := range []int{1, 2, 3, 128} {
		emit(strings.Repeat("a.", depth) + "b")
		emit(strings.Repeat("[", depth) + "null" + strings.Repeat("]", depth))
		emit(strings.Repeat("[", depth) + "?")
	}
}
