package js_parser

import (
	"fmt"
	goast "go/ast"
	goparser "go/parser"
	"go/token"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

type emitExpression = func(string, int, js_ast.L, string)

// Read the same literal arguments as js_ast_text/extract_corpus.py. Use Go's
// parser to also include concatenated and raw strings and parse-error helpers.
func exprString(n goast.Expr) (string, bool) {
	switch n := n.(type) {
	case *goast.BasicLit:
		if n.Kind == token.STRING {
			s, err := strconv.Unquote(n.Value)
			return s, err == nil
		}
	case *goast.BinaryExpr:
		if n.Op == token.ADD {
			a, ok := exprString(n.X)
			if ok {
				b, ok := exprString(n.Y)
				return a + b, ok
			}
		}
	case *goast.ParenExpr:
		return exprString(n.X)
	}
	return "", false
}

func exprSingleStatement(input string, flags int) (ok bool) {
	defer func() {
		if r := recover(); r != nil {
			if _, ok := r.(js_lexer.LexerPanic); !ok {
				panic(r)
			}
		}
	}()
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	p := exprParser(log, test.SourceForTest(input), flags)
	stmts := p.parseStmtsUpTo(js_lexer.TEndOfFile, parseStmtOpts{isModuleScope: true, allowDirectivePrologue: true})
	if len(stmts) == 1 {
		_, ok = stmts[0].Data.(*js_ast.SExpr)
	}
	return
}

func exprCorpus(emit emitExpression) {
	file, err := goparser.ParseFile(token.NewFileSet(), "js_parser_test.go", nil, 0)
	if err != nil {
		panic(err)
	}
	goast.Inspect(file, func(n goast.Node) bool {
		call, ok := n.(*goast.CallExpr)
		if !ok {
			return true
		}
		id, ok := call.Fun.(*goast.Ident)
		if !ok || (!strings.HasPrefix(id.Name, "expectPrinted") && !strings.HasPrefix(id.Name, "expectParseError")) {
			return true
		}
		i, flags := 1, 0
		if strings.Contains(id.Name, "Target") || strings.Contains(id.Name, "WithUnsupportedFeatures") || strings.Contains(id.Name, "Automatic") {
			i++
		}
		if strings.Contains(id.Name, "JSX") {
			flags |= exprJSX
		}
		if strings.Contains(id.Name, "Automatic") {
			flags |= exprAutomatic
		}
		if strings.Contains(id.Name, "Mangle") {
			flags |= exprMinify
		}
		if len(call.Args) > i {
			if s, ok := exprString(call.Args[i]); ok && exprSingleStatement(s, flags) {
				emit(s, flags, 0, "corpus")
				if id.Name == "expectPrintedJSX" {
					emit(s, flags|exprPreserve, 0, "corpus")
				}
				if id.Name == "expectPrintedNormalAndMangle" {
					emit(s, 0, 0, "corpus")
				}
			}
		}
		return true
	})
}

func exprCases(emit emitExpression) {
	all := func(flags int, mode string, inputs ...string) {
		for _, s := range inputs {
			emit(s, flags, 0, mode)
		}
	}
	all(0, "e", "", " ", "\xff", "'\xff'", "1+\x80", "/*", "/*\xed\xa0\x80*/ x", "//x\n  y", "#! /usr/bin/node\nfoo", "x", "π", "𐐀", "\\u0061", "\\u{10000}", "\\u{110000}", "\\uD800", "null", "true", "false", "this", "0", "01", "09", "1n", "1e999", "0x1234567890123456789n", "'x'", "'\\ud800'", "'\\007'", "/x/gi", "/=/", "/==/", "/[/]/g", "/a/π", "/bad[", "/", "\x00", "return", "if", ";", "...x", "*", "=>", "::", "function(){}", "function* a(){}", "class X {}", "@dec class {}", "x=>{}", "({m(){}})", "({get x(){}})", "({set x(v){}})")
	// Precedence at, above, and below each transition including the right-hand
	// side of right-associative operators and explicit grouping on either side.
	ops := strings.Fields(", + += - -= * ** **= *= / /= % %= == != === !== < <= > >= << <<= >> >>= >>> >>>= ?? ??= || ||= && &&= | |= & &= ^ ^= = in instanceof")
	// Exercise both orders of every pair of operators, including the two
	// different right-associative precedence levels.
	for _, op := range ops {
		for _, other := range ops {
			emit("a "+op+" b "+other+" c", 0, js_ast.LLowest, "e")
		}
		mid := " " + op + " "
		for l := js_ast.LLowest; l <= js_ast.LMember; l++ {
			emit("a"+mid+"b"+mid+"c", 0, l, "e")
		}
		all(0, "e", "a"+mid+"(b"+mid+"c)", "(a"+mid+"b)"+mid+"c", "a"+mid, "a"+mid+"b + c * d", "a + b"+mid+"c = d")
	}
	for l := js_ast.LLowest; l <= js_ast.LMember; l++ {
		for _, s := range []string{"a ? b : c ? d : e", "a++", "a--", "a.b", "a[x]", "a(x)", "a?.b", "a?.[x]", "a?.(x)", "a`x`", "a`x${y}`", "async", "async x => x", "async (x) => x", "async(x)", "x=>x", "(x)=>x", "(a,b)", "import(x)", "new a(x)", "new a?.b.c()", "/* @__PURE__ */ a(x).b()", "a ?? b && c", "a && b ?? c", "a || b ?? c", "a ?? b || c", "a ?? b ?? c", "#x in y", "!x in y", "!x instanceof y"} {
			emit(s, 0, l, "e")
		}
		emit("super()", exprSuper, l, "e")
		emit("yield x", exprYield, l, "e")
		emit("async x => x", 0, l, "b")
		emit("x ? y : z", 0, l, "8")
	}
	for _, flag := range []exprFlag{exprFlagDecorator, exprFlagForLoopInit, exprFlagForAwaitLoopInit, exprFlagAfterQuestionAndBeforeColon, exprFlagIsNewTarget} {
		all(0, fmt.Sprint(flag), "foo.bar[baz](x)", "foo?.bar[2]()", "foo?.(x)", "new a?.b()", "a`tag`", "async of xs", "async of => x", "async (x) => y", "a ? (b) : c", "a[b]", "async a => a", "x in y", "let [x]", "a.#foo", "a + b")
	}
	for _, s := range []string{"++", "--", "!", "~", "+", "-", "void ", "delete ", "typeof "} {
		for _, tail := range []string{"", "x", "x ** 2", "++x ** 2", "x.y", "x[y]", "x?.y", "(x)", "(a,b)", "x()", "x.#p", "x?.#p", "x++", "!x"} {
			emit(s+tail, 0, 0, "e")
		}
	}
	for _, flags := range []int{0, exprNoIn, exprSuper, exprNoThis, exprDecorator} {
		all(flags, "e", "this", "this.x", "this=>x", "super", "super()", "super(1,...args)", "super.x", "super[x]", "super.#x", "super?.x", "super`tag`", "super.#x()", "x.#priv", "#x", "#x in y", "#x in y in z", "#x + y", "a ? b in c : d in e", "(x in y)", "[a in b]", "{a:b in c}", "a(x in y)", "x[a in b]", "import(x in y)", "new.target", "new.target()", "new.bad", "new.", "new x", "new x()", "new x(...args,)", "new new x", "new a.b[c](x).foo()", "new a?.b?.c()", "new a?.[x]()", "new a?.()", "new (a?.b)()", "new import('x')", "new import.meta.x")
	}
	for _, flags := range []int{0, exprAwaitIdent, exprYield, exprForbid, exprNotTop, exprYield | exprNotTop, exprIIFE, exprUnsupported} {
		all(flags, "e", "await", "await x", "await (x)", "await\nx", "await x ** y", "await x => x", "await + 1", "await 2n", "await /x/", "aw\\u0061it x", "yield", "yield;", "yield * x", "yield*", "yield *\nx", "yield\n*x", "yield\nx", "yield, x", "yield + x", "yield false", "yield true", "yield null", "yield 1", "yield 1n", "yield 's'", "yield (x)", "yield /r/", "yield yield x", "yi\\u0065ld x", "yield x => x", "(x=await y)=>x", "(x=yield y)=>x", "({await})", "({yield})", "async x => await x", "async (x=await y)=>x", "async (await)=>x", "async yield=>yield", "x=>await y", "x=>yield y")
	}
	for _, flags := range []int{0, exprUnsupported} {
		all(flags, "e", "import", "import.", "import.foo", "import()", "import(x)", "import(x,)", "import(x,y)", "import(x,y,)", "import(x,,)", "import(x,y,z)", "import( /* a */x /* b */)", "import(...x)", "import('x',{with:{type:'json'}})", "import.meta", "import . meta.url", "import.defer('x')", "import.source('x')", "import.defer", "import.source", "import.bad(x)", "import(0).then(x=>x)")
	}
	for _, flags := range []int{0, exprMinify, exprIgnoreDCE, exprUnsupported} {
		all(flags, "e", "/* @__PURE__ */ foo()", "/* @__PURE__ */ foo.bar() + 1", "/* #__PURE__ */ new Foo(1)", "/* @__PURE__ */ (x)", "/* @__NO_SIDE_EFFECTS__ */ x=>x", "/* #__NO_SIDE_EFFECTS__ */ (a,b)=>a", "/* #__NO_SIDE_EFFECTS__ */ async x=>x", "/*a*/ ( /*b*/ ( /*c*/ x ) )", "foo( /*a*/ x, /*b*/ ...y, /*c*/ )", "foo(,x)", "foo(...)", "foo(\na,b)", "foo(a,\n...b,\n)", "foo(a\n,b)", "foo(a,b\n)", "foo(\n)", "foo(1,2,)", "foo(a b)", "foo(\n...args /* x */)", "foo(a)++", "x\n++y", "x\n--y", "x++ ** y", "-x ** y", "!++x ** y", "x == y == z", "(a&&b)??c", "a??(b||c)", "a?b", "a?b:", "(a ? b : c)()")
	}
	for _, start := range []string{"a?.b", "a?.[x]", "a?.(x)", "a?.#b", "(a?.b)"} {
		for _, middle := range []string{"", ".c", "[y]", "(z)", "?.c", "?.[y]", "?.(z)"} {
			for _, end := range []string{"", ".d", "[e]", "(f)", "?.d", "?.[e]", "?.(f)", "`tag`", "`tag${x}`"} {
				emit(start+middle+end, 0, 0, "e")
			}
		}
	}
	for _, flags := range []int{0, exprMangle, exprMangle | exprQuoted, exprUnsupported} {
		for _, mode := range []string{"e", "b"} {
			all(flags, mode, "[]", "[,]", "[,,x,,]", "[a,b,]", "[a,\nb]", "[a\n,b]", "[a\n]", "[\n]", "[...x]", "[...x,]", "[a,...x,b]", "[...x,]=a", "[...x,y]=z", "[...x]=z", "[a,b=c,,...d]=x", "[x=]", "[a b]", "[x", "[...x, y]=>x", "{}", "{\n}", "{a:1,}", "{x}", "{default}", "{a_,keep_,b}", "{'x_':1}", "{a:1,\nb:2}", "{a\n,b}", "{a\n}", "{...x,}", "{...x,y}", "{a=1}", "{a=1}=b", "{...x}=z", "{[a+b]:x}", "{[a,b]:x}", "{[x]:[a]}=z", "{1:1,01:2,2n:3,'a':1,default:2}", "{a:1,a:2}", "{#x:2}", "{\\u0061:2}", "{async}", "{get}", "{set}", "{static}", "{*}", "{async *}", "{a b}", "{a:}", "{a:1", "(a)", "((a))", "(a,b)", "(a,,b)", "(a,)", "()", "(...x)", "(...x,y)", "(a=b)", "({a=1})", "({a=1}=x)", "({x,y:z,...a}=obj)", "a.b_", "a['b_']", "a?.['b_']", "a.keep_", "a['\\ud800_']", "/* @__KEY__ */'\\udfff_'")
		}
		for _, mode := range []string{"prop", "binding", "field", "static"} {
			all(flags, mode, "", "x", "x=1", "x: y", "x_:y", "keep_", "...x", "...123", "default", "await", "yield", "0", "01", "0n", "123n", "'x_'", "[x]", "[x", "[x]: y", "[foo()]=bar", "42:val", "*", "get x", "set x", "async x", "async\nx", "constructor", "prototype", "static", "static x", "static #x", "#x", "#constructor", "accessor x", "accessor #x", "accessor\nx", "static { x }", "'constructor' = 1", "['prototype'] = x")
		}
	}
	for _, flags := range []int{0, exprUnsupported} {
		all(flags, "e", "x=>x", "(x)=>x", "()=>x", "(x,y)=>x+y", "(x,)=>x", "(x,x)=>x", "(a=b,b=1)=>b", "(a=(x=>x))=>a", "(...x)=>x", "(x,...y)=>y", "(...x,)=>x", "(...x,y)=>x", "(...[x,y])=>x", "(...{a})=>a", "([x=1,,...xs],{y:z=2,...rest})=>x", "({a=1})=>a", "({[x]:y})=>y", "([...[x]])=>x", "([a,...b,c])=>a", "({a,...b,c})=>a", "([x,...y,])=>y", "(...x=1)=>x", "((a))=>a", "((a),b)=>a", "(1)=>x", "(a+b)=>x", "(x.y)=>z", "(a+=b)=>x", "(a,b)\n=>x", "x\n=>x", "x=>", "x=>y=>x+y", "x=>x,y", "x=>({a:x})", "(x=>(y=>x+y))(1)", "(x=>(y=>y),z=>z)", "async", "async()", "async(x,)", "async(x,...args)", "async\n(x)=>x", "async x", "async x=>x", "async x\n=>x", "async(a,b)=>a", "async(...a)=>a", "async (a=await x)=>x", "async => x", "async\n=>x", "async (...x,)", "async (...x, y)", "async(x=>y)", "async x=>async y=>await y", "async x=>x, y", "async of => x", "async of xs")
	}
	for _, mode := range []string{"let", "for", "forawait"} {
		all(0, mode, "x+y", "async of xs", "let", "let(x)", "let.x", "let + x", "let\nx", "let x=1", "let [x]=xs", "using", "using.x", "using (x)", "using\nx", "using of xs", "using x=y", "await x", "await using", "await using()", "await using.foo", "await using ** 2", "await using x=y", "await using\nx", "await x ** 2")
	}
	all(exprTS, "e", "x!", "x!.y", "x as T", "x satisfies T", "(x:T)=>x", "<T>x", "<T>(x)=>x", "a<T>()", "x?.<T>()", "(x?:T)=>x", "(x?)=>x", "(x?):T=>x", "(x):T=>x", "x ? (y):z", "async<T>(x)=>x")
	all(exprTS, "field", "x!", "x! = y", "x?: T", "[x: T]: T", "readonly x", "abstract x", "declare x", "#foo", "declare #foo", "public static x", "private x", "protected x", "override x")
	all(exprTS|exprJSX, "e", "<Foo<T>/>", "<T,>(x)=>x", "<div/>")
	for _, flags := range []int{0, exprDecorator, exprUnsupported, exprMangle} {
		all(flags, "e", "\\uD800", "\\u{DFFF}", "a\\uD800z", "\\uD800\\uDF00", "\\uFFFD", "a.#\\uD800", "a?.#\\uD800", "delete a.#\\uD800", "#\\uDFFF in a", "async \\ud800=>x", "\\uD800=>x", "{\\uD800}", "({\\uD800_})", "({\\uD800:1})", "({\\uD800})=>x")
		all(flags, "binding", "\\uD800", "...\\uD800", "\\ud800_=x")
		all(flags, "field", "#\\ud800", "accessor #\\ud800", "static accessor #\\ud800", "π", "𐐀", "static #π = super.x", "static accessor #x = this", "accessor #constructor")
	}
	for _, flags := range []int{0, exprMinify, exprMangle, exprUnsupported, exprYield} {
		all(flags, "e", "(a,b) => c", "((x)=>x, y=>y)", "(((a),b)=>c)", "((x)=>x)(1)", "((x)=>x).y", "((x)=>x)?.y", "((a=b)=>b, a=>c)", "((x) + 1, y)", "((x) ? y : z)", "((...x))", "((a),...b)=>c", "((a)=1)=>x", "(/* @__PURE__ */ (x)())", "((/*__NO_SIDE_EFFECTS__*/x=>x))", "((a, b) => ((a) => b))", "(x=(await y))=>x", "(x=(yield y))=>x", "({x:[a=1,...[b,c]],y:{z=2}})=>z", "((x) => (y) => (z) => x)", "0?.x?.y", "[]?.[a]", "({})?.()", "true?.foo", "(null)?.x", "a?.<T>()")
	}
	exprJSXCases(emit)
	exprTemplateCases(emit)
	exprCorpus(emit)
	for l := js_ast.LLowest; l <= js_ast.LMember; l++ {
		emit("a,b,c", 0, l, "after-arrow")
		emit("a+b", 0, l, "after-arrow")
		for _, s := range []string{"a.b", "a+b", "a(x)", "a[b]", "a?.b", "a++", "a=b"} {
			emit(s, 0, l, "after-as")
		}
		for _, s := range []string{"async => x", "async of => x", "async of xs"} {
			emit(s, 0, l, "e")
			emit(s, 0, l, fmt.Sprint(exprFlagForLoopInit))
			emit(s, 0, l, fmt.Sprint(exprFlagForAwaitLoopInit))
		}
		for _, s := range []string{"x as T", "x satisfies T", "x\nas T", "x\nsatisfies T"} {
			emit(s, exprTS, l, "e")
		}
	}
	for _, flags := range []int{0, exprNoIn} {
		for _, s := range []string{"[...x,]", "{a=1}", "{...x,}", "[a]"} {
			for _, suffix := range []string{" in y", " of y", " \\u006ff y", " next", " = y", " += z"} {
				emit(s+suffix, flags, 0, "e")
			}
		}
	}
	all(0, "e", "a=b=>c=d", "a=b=c?d:e", "a=b+=c*=d", "a=b**c**d", "a**b**c+d**e", "a=(b=c)?d:e", "a=b=c=>d", "a=b=c, d=e", "a=b=c&&d||e", "a=b=c??d", "a=(b=c)=d", "a = /* @__PURE__ */ b()", "a=(b)+c", "a=b+=c**=d&&=e", "await z()", "( /* a */ ( /* b */ foo) )")
	for _, name := range []string{"x", "ab", "abc", "abcd", "abcde", "π", "ππ", "πππ"} {
		all(0, "e", "!"+name+" in y", "!"+name+" instanceof y")
	}
	for _, flags := range []int{0, exprMangle} {
		all(flags, "visit", "x", "x_", "keep_", "π_", "__proto__", "prototype", "constructor")
	}
	// Store the repeated prefix and suffix once instead of thousands of times.
	for _, depth := range []int{1, 2, 3, 16, 32, 64, 10000} {
		deep := func(prefix, middle, suffix string) {
			emit(fmt.Sprintf("%d|%s|%s|%s", depth, prefix, middle, suffix), 0, 0, "deep")
		}
		deep("(", "x", ")")
		deep("(", "", ")")
		deep("(", "x", ")+x")
		deep("(", "x", ")*x")
		deep("(", "x", "")
		for _, prefix := range []string{"!", "typeof ", "await ", "!await ", "delete void ~", "x+", "x=", "x**", "x&&", "x??="} {
			deep(prefix, "x", "")
			deep(prefix, "", "")
		}
	}

}

func exprJSXCases(emit emitExpression) {
	for _, flags := range []int{exprJSX, exprJSX | exprPreserve, exprJSX | exprAutomatic, exprJSX | exprMangle} {
		for _, s := range []string{
			"<", "<>", "</>", "<></>", "<><A/><B/></>", "<A/>", "<A></A>", "<A></B>", "<A></>", "<>x</A>", "<A>", "<A></A", "<A/", "<A/ /", "<A>EOF", "<A>foo</B>", "<>x", "<A><B></A>", "<A><B/></A>", "<A><B/> <B/> text </A>", "<A/><B/>", "<A/> + <B/>", "<A/>.x", "<a></a><b></b>",
			"<a/>", "<z/>", "<A/>", "<Z/>", "<_/>", "<$/>", "<π/>", "<this/>", "<this.foo/>", "<Foo.foo/>", "<Foo.a-b/>", "<a.b:c/>", "<a:b.c/>", "<abc-def/>", "<ns: />", "<ns:foo/>", "<ns: foo></ns:foo>", "<f.g.h></f.g.i>", "<a :/>", "<Foo./>", "<a.1/>",
			"<A \\>", "<A x=\"\\\"q\\\"\"/>", "<A x='\\'q\\''/>", "<A x='\\'q\\", "<A x/>", "<A x x/>", "<A x y z/>", "<A x y x/>", "<A x {...y} x/>", "<A {...x} {...y}/>", "<A {...x,y}/>", "<A {x}/>", "<A { ... }/>", "<a foo:bar/>", "<a foo: />", "<a foo:bar='x'/>", "<Foo x_ y_='x' keep_='y' z_:x_/>", "<Foo foo-bar={v}/>", "<A x=\"\"/>", "<A x=''/>", "<A x=<b/>/>", "<a a=<><b/></>/>", "<a x=foo/>", "<a x={}/>", "<A x={a,b}/>", "<A x={'a'}/>", "<a x=\"foo\\\"bar\\\"\"/>", "<a x='foo\\'bar\\''/>", "<a x='foo\\'/>", "<A\n  x\n  y={z}\n/>", "<a\n/>",
			"<a> </a>", "<a>\n \n </a>", "<a>\n a\n b \t c \n </a>", "<a>\r\nx\r\ny</a>", "<a>𐐀</a>", "<a>\xff</a>", "<a a='\xff'/>", "<a>{}</a>", "<a>{/* x */}</a>", "<a>{/* x */}{...x}</a>", "<a>{...}</a>", "<a>{a,b}</a>", "<a>{a ? <b/> : <c/>}</a>", "<A>{x}{y}{z}</A>", "<a>{ x </a>", "<a>></a>", "<a>}</a>", "<a> &amp; &gt; &lt; &quot; &apos; &nbsp; &#0; &#65; &#x1f4a9; &#xD800; &#x110000; &bad; &#; & </a>", "<a x='&amp;&#x41;&#x1F436;'/>",
		} {
			emit(s, flags, 0, "e")
		}
	}
	for _, s := range []string{"<a/>", "<A x='b'/>", "<></>", "<a></a>", "<a>", "<a><b/></a>"} {
		emit(s, 0, 0, "e")
	}
}

func exprTemplateCases(emit emitExpression) {
	for _, s := range []string{"`", "`unterminated", "`${", "`${}`", "`${x", "`${x}", "`${x,${y}}`", "`${x,y}`", "`${`${x}`}`", "`a${x}b${y}c`", "tag``", "tag`${a}b${c}`", "a.b`raw${a + b}`", "a`x``y`", "new a`x`", "a?.b`x`", "a?.b`x${y}`"} {
		emit(s, 0, 0, "e")
	}
	for _, s := range []string{"", "\n", "\r", "\r\n", "\u2028", "\u2029", "\\\n", "\\\r\n", "\\\\", "\\n", "\\r", "\\t", "\\b", "\\f", "\\v", "\\${", "\\`", "\\0", "\\00", "\\01", "\\07", "\\08", "\\09", "\\1", "\\7", "\\8", "\\9", "\\377", "\\400", "\\x", "\\x0", "\\x41", "\\xGG", "\\u", "\\u{}", "\\u1234", "\\ud800", "\\udfff", "\\ud800\\udc00", "\\u{0}", "\\u{10FFFF}", "\\u{110000}", "\\u{10000000}", "\xff", "\xed\xa0\x80", "\\q", "\\π"} {
		for _, prefix := range []string{"", "tag"} {
			emit(prefix+"`"+s+"`", 0, 0, "e")
			emit(prefix+"`"+s+"${x}`", 0, 0, "e")
			emit(prefix+"`${x}"+s+"`", 0, 0, "e")
			emit(prefix+"`${x}"+s+"${y}z`", 0, 0, "e")
		}
	}
	for c := 0; c < 256; c++ {
		emit("tag`a${x}\\"+string([]byte{byte(c)})+"b`", 0, 0, "e")
	}
}
