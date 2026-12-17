package js_parser

import (
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/js_ast"
)

// Keep inputs short so that the operator matrices, the Go test corpus and the
// focused helper tests all fit in a single golden file.
func visitExprCases(add func(mode string, flags int, input string)) {
	type entry struct {
		flags int
		input string
	}
	seen := make(map[entry]bool)
	emit := func(flags int, inputs ...string) {
		for _, s := range inputs {
			k := entry{flags, s}
			if !seen[k] {
				seen[k] = true
				add("visit", flags, s)
			}
		}
	}
	both := func(flags int, inputs ...string) {
		emit(flags, inputs...)
		emit(flags|exprMinify, inputs...)
	}

	// Reuse the parse oracle's Go AST walk and strconv.Unquote for literal,
	// concatenated and raw-string inputs to the helpers in js_parser_test.go.
	// Only include inputs that Go identified as single expression statements.
	exprCorpus(func(s string, flags int, _ js_ast.L, _ string) {
		both(flags&^exprMinify, s)
	})

	// First exercise the operators with values that can fold. Also include
	// unknown values and expressions with side effects in both positions.
	for _, op := range strings.Fields(", + - * / % ** << >> >>> & | ^ < <= > >= in instanceof == === != !== && || ??") {
		for _, a := range []string{"x", "f()", "0", "(-1)", "3", "2.5", "''", "'a'", "null", "true", "(void 0)"} {
			for _, b := range []string{"y", "g()", "0", "-0", "2", "0.5", "'b'", "null", "false", "void 0"} {
				both(0, a+" "+op+" "+b)
			}
		}
		for _, pair := range [][2]string{{"a", "b"}, {"(-3)", "2"}, {"1", "0"}, {"3", "0.25"}, {"'a'", "'b'"}} {
			emit(visitFold, pair[0]+" "+op+" "+pair[1])
		}
		both(0, "a "+op+" b "+op+" c", "a "+op+" (b "+op+" c)", "(a, b) "+op+" c", "(a(), b) "+op+" c")
	}

	// Integer folding thresholds, both signs, left and right. Include ties
	// in estimated printed length, wraparound of the shift count and signed 0.
	for _, op := range []string{"+", "-", "*", "/", "%", "**", "<<", ">>", ">>>"} {
		for _, n := range []string{"-0", "0", "1", "9", "10", "16", "17", "23", "24", "30", "31", "32", "33", "254", "255", "256", "2147483647", "2147483648", "4294967294", "4294967295", "4294967296", "1e999"} {
			emit(exprMinify, "1 "+op+" "+n, "(-1) "+op+" "+n, "("+n+") "+op+" 2")
		}
	}
	for _, n := range []string{"254", "255", "256", "4294967294", "4294967295", "4294967296"} {
		for _, op := range []string{"+", "-", "*"} {
			emit(exprMinify, "-"+n+" "+op+" 1", "1 "+op+" -"+n)
		}
	}

	// Operator order, strict vs. loose equality and warning locations.
	for _, op := range []string{"==", "!=", "===", "!=="} {
		for _, value := range []string{"-0", "-0.0", "-0e0", "NaN", "0/0", "[]", "[1]", "{}", "({})", "new Date", "/x/", "function(){}", "()=>0", "class {}", "false", "0n", "1n", "0x1n", "undefined", "null", "!a", "!!a", "a < b", "x ? 1 : 0"} {
			both(0, "x "+op+" ("+value+")", "("+value+") "+op+" x")
			emit(visitQuiet, "x "+op+" ("+value+")")
		}
		for _, kind := range []string{"", "boolean", "number", "bigint", "object", "string", "symbol", "function", "unknown", "undefined", "null", "array", "Object", "boolean ", "\\ud800"} {
			both(0, "typeof x "+op+" '"+kind+"'", "'"+kind+"' "+op+" typeof x")
		}
		for _, name := range []string{"x", "y", "x.z", "f()"} {
			for _, logical := range []string{"||", "&&"} {
				emit(exprMinify, "x "+op+" null "+logical+" "+name+" "+op+" void 0",
					"void 0 "+op+" "+name+" "+logical+" null "+op+" x")
			}
		}
	}

	// Dead branches can still produce diagnostics. Exercise independent
	// nested visits and restoration of the surrounding control-flow state.
	for _, cond := range []string{"x", "true", "false", "null", "void 0", "void f()", "0", "1", "-0", "0n", "1n", "''", "'a'", "this", "[]", "({})", "/a/", "(f(),0)", "(f(),1)", "(x===y)", "typeof x", "!x", "!!x", "0/0"} {
		for _, op := range []string{"||", "&&", "??"} {
			both(0, cond+" "+op+" b()", cond+" "+op+" (a "+op+" b)", cond+" "+op+" (x == -0)")
			emit(visitQuiet, cond+" "+op+" y")
			emit(visitBundle|visitESM, "("+cond+" "+op+" (module.exports=1)),module.exports=2")
		}
		for _, rest := range []string{"x:y", "true:false", "false:true", "1:0", "a():b()", "a():a()", "x:null", "x?y:z:q"} {
			both(0, cond+"?"+rest)
		}
	}
	for _, op := range strings.Fields("= += -= *= /= %= **= <<= >>= >>>= |= &= ^= ??= ||= &&=") {
		for _, lhs := range []string{"x", "x.y", "x['y']", "f()[g()]", "x?.y", "x?.[y]", "x.#y", "this", "arguments", "eval", "[x]", "({x})"} {
			both(0, lhs+" "+op+" y")
			emit(visitStrict, lhs+" "+op+" y")
		}
		emit(exprUnsupported, "x "+op+" y")
		both(0, "x "+op+" y "+op+" 1", "x "+op+" (()=>1)")
	}
	for _, lhs := range []string{"eval", "arguments", "x", "this", "1", "null", "x.y", "x[y]", "x?.y", "x?.[y]", "(x?.y).z", "x()", "[a]", "([a])", "{a}", "({a})", "[a=1,b,...c]", "{a:b=1,...c}", "[...a,b]", "[a+b]", "(a,b)", "(x=y)"} {
		both(visitAssign, lhs)
		emit(visitAssign|visitStrict, lhs)
	}
	for _, s := range []string{"module.exports", "module.exports.x", "exports.x", "exports['x']", "module.foo", "foo.exports", "foo.exports.x", "module['exports'].x"} {
		for _, flags := range []int{0, visitESM, visitBundle, visitBundle | visitESM, visitBundle | visitESM | visitQuiet} {
			both(flags, s+"=1", s+"=1,"+s+"=2")
		}
	}

	// Cover prefix and postfix assignment targets as well as simplifications
	// of side-effecting, literal and unbound identifier operands.
	for _, op := range []string{"!", "!!", "!!!", "+", "-", "~", "~~", "void ", "typeof ", "delete ", "++", "--"} {
		for _, val := range []string{"x", "eval", "arguments", "this", "x.y", "x?.y", "x[k]", "(0,x)", "true", "false", "null", "undefined", "void 0", "NaN", "Infinity", "0", "-0", "1.5", "1n", "''", "'12'", "[]", "({})", "/x/", "f()", "(x<y)", "(x===y)", "(x&&y)", "(a?b:c)", "(true&&x.y)"} {
			both(0, op+"("+val+")")
			emit(visitStrict, op+"("+val+")")
		}
	}
	for _, val := range []string{"x", "x.y", "x?.y", "x[k]", "1", "this", "eval", "arguments"} {
		both(visitStrict, val+"++", val+"--", "delete "+val)
	}

	// Accesses that can be folded, access/call/tag context, optional-chain
	// boundaries, computed keys, and keys that look like numbers.
	for _, target := range []string{"x", "null", "void 0", "this", "import.meta", "f()", "({a:1})", "({a:f(),b:g()})", "({a:1,a:2})", "({a:1,...x})", "[1,2]", "'a'", "'𐐀'"} {
		for _, suffix := range []string{".a", ".length", "['a']", "[0]", "[1]", "?.a", "?.['a']", "?.[f()]", "?.a.b", "?.a?.b", "?.a()", "?.a?.()", "?.()", "?.().x", ".a?.().b"} {
			x := "(" + target + ")" + suffix
			both(0, x, "delete "+x)
			emit(exprMinify, "("+x+")()", "("+x+")`a`")
		}
	}
	for _, key := range []string{"-1", "-0", "0", ".5", "1", "2", "3", "2147483648", "4294967295", "1e999"} {
		both(0, "''["+key+"]", "'x'["+key+"]", "'😀'["+key+"]")
	}
	for _, key := range []string{"a", "a_", "keep_", "_", "0", "-0", "-1", "1", "1.0", "01", "1e2", "foo-bar", "__proto__", "π_", "\\ud800_"} {
		for _, flags := range []int{0, exprMangle, exprMangle | exprQuoted} {
			q := "'" + key + "'"
			both(flags, "x["+q+"]", q+" in x", "(0,"+q+") in x", "({"+q+":1})",
				"({["+q+"]:1})", "({"+q+":1})["+q+"]", "({"+q+":1,"+q+":2})")
		}
	}
	for _, flags := range []int{0, exprMangle, exprMangle | exprQuoted} {
		both(flags, "x.a_", "x.keep_", "x?.a_", "x['a_']()", "/* @__KEY__ */ 'a_'", "/* @__KEY__ */ 'keep_'",
			"({a_,keep_})", "({a_:1,...{b_:2},...null})", "({['__proto__']: 0, __proto__:1})", "({__proto__:1, __proto__:2})",
			"({a:1,[String.fromCharCode(97)]:2}).a", "[,,...[,1],...x,]", "[...[1,2],3]", "[x=1,...y]=a", "({x:y=1,...z}=a)")
	}

	// Defines can be replaced, shadowed by assignment, deleted, or used
	// as call targets. Optional access must not match a longer dotted name.
	for _, name := range []string{"FLAG", "ENV.DEBUG", "ENV['DEBUG']", "ENV?.DEBUG", "ENV[DEBUG]", "this", "import.meta", "import.meta.env", "import.meta['env']", "DROP", "DROP.log", "DROP['log']", "injected.foo", "injected['foo']", "injected?.foo"} {
		for _, flags := range []int{visitDefine, visitInject, visitDefine | visitInject | visitBundle} {
			both(flags, name, "!"+name, "delete "+name, "typeof "+name, name+"()", name+"(f())", name+"?.(x)", name+"=0", name+"++", name+".x")
		}
	}
	for _, flags := range []int{0, visitNested, visitBundle, visitESM, visitBundle | visitESM, visitBundle | exprIIFE, visitBundle | exprIIFE | visitQuiet, exprUnsupported} {
		both(flags, "this", "this()", "this.x", "this&&this.x", "this||this.x", "delete this", "this=1", "import.meta",
			"import.meta.url", "import.meta()", "delete import.meta", "import.meta=1", "new.target")
	}

	// Boundary conditions for built-in call folding and string indexing.
	for _, n := range []string{"", "-2147483649", "-2147483648", "-2147483647", "-1", "-0", "0", "0.5", "1", "2", "3", "2147483646", "2147483647", "2147483648", "x", "0,1", "...x"} {
		both(0, "''.charCodeAt("+n+")", "'x'.charCodeAt("+n+")", "'😀'.charCodeAt("+n+")")
	}
	for _, radix := range []string{"", "-1", "0", "1", "2", "3", "10", "16", "35", "36", "37", "2.5", "x", "2,3"} {
		for _, target := range []string{"15", "-0", "0.5", "9007199254740991", "9007199254740992", "1e999"} {
			both(0, "("+target+").toString("+radix+")")
		}
	}
	for _, n := range []string{"", "-1", "0", "1", "65", "65,66", "65,66.5", "55295", "55296", "57343", "57344", "65534", "65535", "65536", "65537", "x", "...a"} {
		both(0, "String.fromCharCode("+n+")")
	}
	for _, target := range []string{"f", "x.y", "x[y]", "(0,x.y)", "eval", "(0,eval)", "Array", "Object", "Date", "Map", "Set", "WeakMap", "WeakSet", "RegExp", "Object.create", "String", "Math.abs"} {
		for _, args := range []string{"", "0", "null", "x", "x,y", "...a", "...[a,b]"} {
			both(0, target+"("+args+")", "new "+target+"("+args+")")
			emit(exprIgnoreDCE, "/* @__PURE__ */ "+target+"("+args+")")
		}
	}
	for _, flags := range []int{0, visitBundle, visitBundle | visitQuiet, exprUnsupported} {
		both(flags, "require()", "require('a')", "require(x)", "require('a','b')", "require(...a)", "require(x?'a':'b')",
			"require.resolve()", "require.resolve('x')", "require.resolve(x?'a':'b')", "require.resolve(x)", "require.resolve(x,y)",
			"import('a')", "import(x)", "import('a').then()", "import('a').then(x)", "import('a').then(x,y)", "import('b').catch(z)",
			"import(x?'a':'b')", "import('./'+x+'.js')", "import('a',{with:{type:'json'}})", "await import('a')", "await import(x).catch(y)")
	}

	// Literal template parts can fold into the head, into the previous part
	// or into another template. Tagged strings also retain the raw bytes.
	for _, tag := range []string{"", "tag", "x.tag", "(0,x.tag)"} {
		for _, value := range []string{"0", "true", "null", "void 0", "1n", "'x'", "'\\ud800'", "x", "f()", "`x${y}`"} {
			both(0, tag+"`a${"+value+"}b`", tag+"`${x}${"+value+"}${'z'}`")
		}
		for _, raw := range []string{"</scrip", "</script", "</scriptx", "A</ScRiPt>", "</a></script>", "\\x61", "\\xzz", "\\001"} {
			if tag == "" && raw == "\\xzz" {
				continue
			}
			both(0, tag+"`"+raw+"`", tag+"`a${x}"+raw+"`")
			emit(exprUnsupported, tag+"`"+raw+"`")
		}
	}
	for _, text := range []string{"a", "π", "😀", "\ufffe", "\uffff", "\U00010000", "\\ud800", "\\udfff"} {
		s := "'" + text + "'"
		both(0, s+"+'b'", "a+"+s+"+'b'", "a+'b'+"+s, "('a'+"+s+").length",
			"`a${x}`+"+s, s+"+`a${x}`", s+"+`a${x}`+'z'")
	}
	for _, flags := range []int{0, exprPreserve, exprAutomatic, exprAutomatic | exprMangle, exprIgnoreDCE} {
		for _, attrs := range []string{"", " a_='x'", " key='k'", " key={x} ref={y}", " {...x}", " {...x} key='a'", " key='a' {...x}", " a={1} a={2}"} {
			for _, count := range []int{0, 1, 2, 3} {
				children := ""
				for i := 0; i < count; i++ {
					children += "{" + strconv.Itoa(i) + "}"
				}
				both(flags|exprJSX, "<X"+attrs+">"+children+"</X>")
			}
		}
		both(flags|exprJSX, "<></>", "<>a{x}</>", "<div/>", "<A.B/>", "<svg:path/>", "<div>{/*x*/}</div>", "<a/>",
			"<A a-b='x'/>", "<a> a &amp; b </a>", "<A {...{a:1}}/>", "<A children='x'>y</A>", "<A key/>")
	}

	for _, flags := range []int{0, visitStrict, visitQuiet, exprUnsupported} {
		both(flags, "0n", "1n", "0123", "09", "'\\123'", "'\\8'", "`\\9`", "implements", "interface", "arguments", "eval",
			"typeof NaN", "typeof undefined", "new.target", "#x in y", "x.#x", "\\u0061", "'\\ud800'", "'\xff'", "'\xed\xa0\x80'",
			"/a/", "/a/gi", "/a/s", "/a/v", "/(?<=a)b/", "/(?<group>x)/", "/[()]/", "/\\p{L}/u", "/a)/")
	}
	for _, s := range []string{"super.x", "super[x]", "super.x()", "super()", "super.x=1", "super.x+=2", "++super[x]"} {
		both(exprSuper, s)
	}
	both(exprYield, "(yield)", "yield x", "yield* x", "yield (x,y)", "yield (yield x)", "yield await x")
	both(exprTS, "x as number", "x!+1", "x!.y", "x!?.y", "x satisfies T", "<T>x", "f<T>(1)", "x as const", "a[0] as const")
	both(0, "await 0", "await x", "await (0,x)", "await (await x)", "[...x]", "({x=0}=y)", "({[x]:y=0}=z)",
		"class {}", "class X extends Y {}", "(function(){})", "(function f(a,b){return a+b})", "async x=>await x",
		"x=>0 && x<=1", "x=>1 || x<=0", "x=>(0 && x<=1)", "(a=1,...b)=>a", "({a})=>a", "([a])=>a")
}
