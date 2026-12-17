package js_parser

// Exercise switch liveness and minification together. The known and unknown
// tests reach different paths even when the cases have the same shape.
func visitStmtsClassCases(emit func(string, string, string)) {
	for _, flags := range []string{"", "m"} {
		for _, test := range []string{"x", "0", "1", "2", "'1'", "f()"} {
			for _, body := range []string{
				"", "default:", "default: a()", "case 1:", "case 1: a()",
				"case 1: break; default: b()", "default: a(); break; case 1: b()",
				"case 1: a(); default: b()", "default: a(); case 1: b()",
				"case 1: a(); break; default: b()", "case 1: a(); break; case 2: b()",
				"case 0: case 1: default: c()", "case 0: case f(): default: c()",
				"case 0: a(); case 1: b(); default: c()",
				"case 0: a(); break; case 1: b(); default: c()",
				"case 0: case 1: b(); break; case 2: c(); default: d()",
				"case 0: var a; break; case 1: b(); break; case 2: var c",
				"case 0: case 1: case 2: case 3: break",
				"case 0: a(); break; case f(): b(); default: c()",
				"case '1': a(); break; case 1: b(); break; default: c()",
				"case 1: a(); break; case 1: b()", "case null: a(); break; case false: b()",
			} {
				emit("visit", flags, "switch("+test+"){"+body+"}")
			}
		}
	}

	// A lexical declaration must retain its block. A labeled break or a
	// non-trivial statement can invalidate inlining of either case.
	for _, body := range []string{
		";", "debugger", "a()", "throw e", "return x", "break", "a(); break; b()",
		"var a", "let b", "const c = 2", "{ let b; break }", "{{ const c = 1; break }}",
		"while (y) a()", "if (y) break", "try {a()} finally {b()}", "class A{}",
	} {
		emit("visit", "m", "switch(0){default:"+body+"}")
		emit("visit", "m", "switch(x){case y:"+body+"}")
		emit("visit", "m", "switch(x){case y:a();break;default:"+body+"}")
	}
	for _, src := range []string{
		"L:switch(x){case 0:break L;default:b()}",
		"L:switch(x){case 0:a();break;default:break L}",
		"while(x)switch(y){case 0:continue;default:break}",
		"if(false)switch(x){case 1:var a;break;default:var b}",
		"switch(true){case false: a(); break; case true: b(); default: c()}",
		"switch(0n){case 1n: a(); break; case 0n: b()}",
		"switch(null){case null: return a; default: return b}",
		"switch('a'){case 'a': a(); case 'b': b(); case 'c': c(); break; default: var d}",
	} {
		emit("visit", "m", src)
	}

	// Stop immediately after visitClass so the tree contains the actual class
	// body, before any lowering, and the result includes the side-effect flag.
	for _, flags := range []string{"", "m"} {
		for _, src := range []string{
			"class C {}", "class C extends Base {}", "class C extends C {}",
			"class eval {}", "class arguments {}", "class C { x; y = 1; static z = 2 }",
			"class C { x = f() }", "class C { static x = f() }", "class C { [f()] = 1 }",
			"class C { a = C; static b = C }", "class C { a = arguments; [arguments] = 0 }",
			"class C { #x; static #y = 1 }", "class C { #f(){} static #g(){} }",
			"class C { get #x(){} set #x(v){} }", "class C { get x(){} set x(v){} }",
			"class C { constructor(){} m(a){} static n(b){} }", "class C extends B { constructor(){} }",
			"class C { a; a; static a; static a }", "class C { f(){} f(){} }",
			"class C { static {} }", "class C { static { f() } }", "class C { static { arguments } }",
			"class C { static { var x = 1 } static { let y = 2 } }",
			"class C { static { f(C) } [g()] = h() }",
			"class C { x = 1; static { a() } #y = b(); static { c() } }",
			"class C { ['-1']; ['0']; ['1']; ['01']; ['1.5']; ['1e3']; [123] }",
			"class C { ['constructor']; static ['constructor']; static ['prototype']; ['prototype'] }",
			"class C { ['constructor'](){} static ['constructor'](){} static ['prototype'](){} }",
			"class C { ['x'] = 0; ['y'](){} static ['name']; [''] = 1 }",
			"class C { '\\ud800' = 1; ['\\udfff'] = 2 }", "class 类 { 字段 = 类; #私有 }",
			"@dec class C {}", "@a @b class C { @c x; @d m(){} }",
			"class C { @dec(x) a = y; @dec(C) b = z }",
		} {
			emit("class", flags, src)
		}
	}
	for _, src := range []string{
		"class C { constructor(public x: number){} }",
		"class C { constructor(private a: string, protected b: number = 1){} }",
		"class C { constructor(readonly x: unknown, y: boolean){} }",
		"class C { public x!: number; static y: string; declare z: number }",
		"class C<T> { #x: T; m(y: T): T { return y } }",
	} {
		emit("class", "t", src)
	}
	for _, src := range []string{
		"@dec class C {}", "class C { @dec x: number }",
		"class C { constructor(@dec public x: number){} }",
		"class C { @dec m(@a x: string, @b y: number){} }",
	} {
		emit("class", "te", src)
	}
}
