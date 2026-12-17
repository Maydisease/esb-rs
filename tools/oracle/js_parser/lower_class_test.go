// UPDATE_LOWER_CLASS=1 tools/run_oracle.sh js_parser regenerates lower_class.tsv.
// Set ORACLE_TRANSCRIPT_TABLE=lower_class, ORACLE_TRANSCRIPT=N, and
// ORACLE_TRANSCRIPT_OUT=... to inspect the complete Go transcript for row N.
package js_parser

import (
	"bytes"
	"fmt"
	goast "go/ast"
	goparser "go/parser"
	"go/token"
	"hash/fnv"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func init() {
	path := os.Getenv("ORACLE_OUT")
	if path == "" || path == os.DevNull || os.Getenv("ORACLE_OVERLAY") != "" || os.Getenv("ORACLE_CHILD") != "" ||
		os.Getenv("VISIT_EXPR_CHILD") != "" || os.Getenv("VISIT_STMTS_CHILD") != "" {
		return
	}
	var out bytes.Buffer
	line := 0
	emit := func(op, flags string, features compat.JSFeature, src string) {
		line++
		result := lowerClassTranscript(op, flags, features, src)
		h := fnv.New64a()
		h.Write([]byte(result))
		fmt.Fprintf(&out, "%s\t%s\t%x\t%x\t%016x", op, flags, uint64(features), src, h.Sum64())
		if line <= 150 && len(result) < 6000 {
			fmt.Fprintf(&out, "\t%q", result)
		}
		out.WriteByte('\n')
		if os.Getenv("ORACLE_TRANSCRIPT_TABLE") == "lower_class" && os.Getenv("ORACLE_TRANSCRIPT") == strconv.Itoa(line) {
			if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(result), 0644); err != nil {
				panic(err)
			}
		}
	}
	lowerClassFullCases(emit)
	lowerClassCases(emit)
	lowerClassUpstreamCases(emit)
	for _, mode := range []string{"i", "s", "r"} {
		for _, call := range []string{"super.f()", "super.f(a)", "super[k()](a, b)", "obj.m(x)", "f()"} {
			emit("call"+mode, "", 0, "class C extends B { test(){return "+call+"} }")
		}
	}
	for _, src := range []string{
		"class C { x_; keep_; y; static z_=1 }",
		"class C { @d x_; @d static get y_(){} @d accessor z_ = 1; @d [key_]() {} }",
		"class C { accessor 0; accessor 1; accessor [key_]; static accessor [a()] = 2 }",
		"class C { @d 1 = 0; @e 2(){} @f accessor 3 }",
		"class C { 'x_' = 1; ['y_'] = 2; 'keep_' = 3; static ['x_'] = 4 }",
		"class C extends B { constructor(public x_:number, private keep_:number) { super() } }",
		"class C { constructor(public x_:number){} }",
		"class C { x_=1; @d get [x_](){} @d set [y_](v){} }",
		"class C { @d static x_:any; @f declare y_:string; @g [a()] : number; }",
	} {
		for _, flags := range []string{"tq", "taq", "teq", "teaq", "tqm"} {
			for _, features := range []compat.JSFeature{0, compat.Decorators, lowerClassFeatures} {
				emit("mangle", flags, features, src)
			}
		}
	}
	for _, key := range []string{"\\ud800", "\\udfff", "a\\ud800b", "\\ud800\\ud800"} {
		emit("printedKey", "tam", lowerClassFeatures, "class A { '"+key+"' = 1 }")
	}
	file := filepath.Join(filepath.Dir(path), "lower_class.tsv")
	if os.Getenv("UPDATE_LOWER_CLASS") == "1" {
		if err := os.WriteFile(file, out.Bytes(), 0644); err != nil {
			panic(err)
		}
	} else if want, err := os.ReadFile(file); err != nil || !bytes.Equal(out.Bytes(), want) {
		panic("lower_class.tsv differs from Go; regenerate with UPDATE_LOWER_CLASS=1 tools/run_oracle.sh js_parser")
	}
}

const lowerClassFeatures = compat.ClassField | compat.ClassPrivateAccessor | compat.ClassPrivateBrandCheck |
	compat.ClassPrivateField | compat.ClassPrivateMethod | compat.ClassPrivateStaticAccessor |
	compat.ClassPrivateStaticField | compat.ClassPrivateStaticMethod | compat.ClassStaticBlocks |
	compat.ClassStaticField | compat.Decorators

func lowerClassCases(emit func(string, string, compat.JSFeature, string)) {
	// Bind all names before invoking helpers that normally come from lowerAssign
	// and maybeLowerSetBinOp. Exercise instance, static, and relocated static code.
	for _, decl := range []string{
		"#x;",
		"static #x;",
		"#x(){}",
		"static #x(){}",
		"get #x(){}",
		"static get #x(){}",
		"set #x(v){}",
		"static set #x(v){}",
		"get #x(){} set #x(v){}",
		"static get #x(){} static set #x(v){}",
	} {
		for _, mode := range []string{"i", "s", "r"} {
			for _, target := range []string{"this", "obj", "obj()"} {
				prefix := "class C extends B { " + decl + " test(){return "
				suffix := "}}"
				for _, left := range []string{target + ".#x", "super.prop", "super[key()]", "super[key]"} {
					emit("add"+mode, "", 0, prefix+left+" += f()"+suffix)
				}
				for _, pattern := range []string{
					"[a]",
					"[" + target + ".#x]",
					"[super.p, super[q],..." + target + ".#x]",
					"({a:[super.x,,{v:" + target + ".#x}],...super[z]})",
				} {
					emit("assign"+mode, "", 0, prefix+pattern+suffix)
				}
			}
		}
	}
}

func lowerClassTranscript(op, flags string, features compat.JSFeature, src string) (result string) {
	source := test.SourceForTest(src)
	source.Index = 37
	options := passOptions(passInput{text: src, options: strings.ReplaceAll(flags, "K", ""), unsupported: features})
	options.keepNames = strings.Contains(flags, "K")
	if options.ts.Parse && !strings.Contains(flags, "a") {
		options.ts.Config.UseDefineForClassFields = config.True
	}
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	var b strings.Builder
	defer func() {
		if v := recover(); v != nil {
			if _, ok := v.(js_lexer.LexerPanic); !ok {
				panic(fmt.Sprintf("%s %s %q: %v", op, flags, src, v))
			}
			b.WriteString("error\n")
		}
		for _, msg := range log.Done() {
			fmt.Fprintf(&b, "%d/%d:%s", msg.ID, msg.Kind, msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
			for _, data := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
				if l := data.Location; l != nil {
					fmt.Fprintf(&b, ":%d,%d,%d,%x,%x", l.Line, l.Column, l.Length, l.LineText, l.Suggestion)
				}
			}
			b.WriteByte(';')
		}
		result = b.String()
	}()
	p := newParser(log, source, js_lexer.NewLexer(log, source, options.ts), &options)
	p.fnOrArrowDataParse.await = allowExpr
	p.fnOrArrowDataParse.isTopLevel = true
	stmts := p.parseStmtsUpTo(js_lexer.TEndOfFile, parseStmtOpts{isModuleScope: true, allowDirectivePrologue: true})
	p.prepareForVisitPass()
	part := js_ast.Part{SymbolUses: make(map[ast.Ref]js_ast.SymbolUse)}
	p.currentPart = &part
	if strings.HasPrefix(op, "direct:") {
		// These upstream cases contain arrows. Invoke lowerClass directly
		// on the parsed tree to isolate it from the separate lowerFunction
		// pass. No visitation (including "this" substitution) is assumed.
		r := visitClassResult{innerClassNameRef: ast.InvalidRef, superCtorRef: ast.InvalidRef}
		if len(stmts) != 1 {
			panic(src)
		}
		if s, ok := stmts[0].Data.(*js_ast.SExpr); ok {
			expr := &s.Value
			if e, ok := expr.Data.(*js_ast.EBinary); ok {
				expr = &e.Right
			}
			_, *expr = p.lowerClass(js_ast.Stmt{}, *expr, r, "")
		} else {
			stmts, _ = p.lowerClass(stmts[0], js_ast.Expr{}, r, "")
		}
	} else {
		stmts = p.visitStmts(stmts, stmtsNormal)
	}
	if strings.HasPrefix(op, "add") || strings.HasPrefix(op, "assign") || strings.HasPrefix(op, "call") {
		c := &stmts[0].Data.(*js_ast.SClass).Class
		prop := c.Properties[len(c.Properties)-1]
		value := &prop.ValueOrNil.Data.(*js_ast.EFunction).Fn.Body.Block.Stmts[0].Data.(*js_ast.SReturn).ValueOrNil
		p.options.unsupportedJSFeatures = lowerClassFeatures
		p.fnOnlyDataVisit.innerClassNameRef = &c.Name.Ref
		p.fnOnlyDataVisit.isInStaticClassContext = !strings.HasSuffix(op, "i")
		p.fnOnlyDataVisit.shouldReplaceThisWithInnerClassNameRef = strings.HasSuffix(op, "r")
		p.fnOrArrowDataVisit.shouldLowerSuperPropertyAccess = true
		if strings.HasPrefix(op, "call") {
			p.maybeLowerSuperPropertyGetInsideCall(value.Data.(*js_ast.ECall))
		} else if strings.HasPrefix(op, "add") {
			binary := value.Data.(*js_ast.EBinary)
			if target, loc, private := p.extractPrivateIndex(binary.Left); private != nil {
				*value = p.lowerPrivateSetBinOp(target, loc, private, js_ast.BinOpAdd, binary.Right)
			} else {
				*value = p.lowerSuperPropertySetBinOp(binary.Left.Loc, p.extractSuperProperty(binary.Left), js_ast.BinOpAdd, binary.Right)
			}
		} else {
			var changed bool
			*value, changed = p.lowerSuperPropertyOrPrivateInAssign(*value)
			fmt.Fprintf(&b, "changed %t\n", changed)
		}
	}
	names := make([]string, 0, len(p.runtimeImports))
	for name := range p.runtimeImports {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		it := p.runtimeImports[name]
		fmt.Fprintf(&b, "runtime %s %d@%d\n", name, it.Ref.InnerIndex, it.Loc.Start)
	}
	fmt.Fprintf(&b, "temps %d %d\n", p.tempRefCount, p.topLevelTempRefCount)
	for i, refs := range [][]tempRef{p.tempRefsToDeclare, p.topLevelTempRefsToDeclare} {
		for _, temp := range refs {
			fmt.Fprintf(&b, "%d %d %t\n", i, temp.ref.InnerIndex, temp.valueOrNil.Data != nil)
		}
	}
	for _, r := range p.tempLetsToDeclare {
		fmt.Fprintf(&b, "let %d\n", r.InnerIndex)
	}
	for _, count := range p.tsUseCounts {
		fmt.Fprintf(&b, " %d", count)
	}
	b.WriteByte('\n')
	part.Stmts = stmts
	tree := js_ast.AST{
		ModuleScope: p.moduleScope, Parts: []js_ast.Part{part}, Symbols: p.symbols,
		ExprComments: p.exprComments, MangledProps: p.mangledProps, ReservedProps: p.reservedProps,
		ImportRecords: p.importRecords, TopLevelAwaitKeyword: p.topLevelAwaitKeyword,
		ExportKeyword: p.esmExportKeyword, LiveTopLevelAwaitKeyword: p.liveTopLevelAwaitKeyword,
		ConstValues: p.constValues, TSEnums: p.tsEnums,
	}
	if op == "printedKey" {
		// The printer falls back to printQuotedUTF8 on these non-identifier
		// keys. Its input contains invalid UTF-8, which DumpAST cannot encode.
		ctor := stmts[0].Data.(*js_ast.SClass).Class.Properties[0].ValueOrNil.Data.(*js_ast.EFunction)
		left := ctor.Fn.Body.Block.Stmts[0].Data.(*js_ast.SExpr).Value.Data.(*js_ast.EBinary).Left
		dot := left.Data.(*js_ast.EDot)
		fmt.Fprintf(&b, "key@%d", dot.NameLoc.Start)
		for _, c := range helpers.StringToUTF16(dot.Name) {
			fmt.Fprintf(&b, " %04x", c)
		}
		return
	}
	dump, invalid := DumpAST(&tree)
	if len(invalid) > 0 {
		panic(invalid)
	}
	b.WriteString(dump)
	return
}

// Generate classes in several syntactic positions and with independent feature
// bits. In particular, ES2022 supports fields but still needs decorator lowering.
func lowerClassFullCases(emit func(string, string, compat.JSFeature, string)) {
	all := lowerClassFeatures
	for _, src := range []string{
		"",
		"class",
		"class {",
		"class C { # }",
		"class C { #x; #x }",
		"class C { #x(){} #x(){} }",
		"class C { static { return x } }",
		"class C { static prototype }",
		"class C { x; x; static y; static y; }",
		"class C { m(){ return this.#no } }",
		"class C { x = 1e999; y = -1e999; }",
		"/*\xff*/class A { #x; static #y }",
		"class X { '\\ud800' = 1; ['\\udfff'] = 2 }",
		"class C { accessor '\\ud800'; accessor ['\\udfff'] = 0 }",
		"class C { [f()] = 1; [C]() {} }",
		"class C { static { arguments } }",
		"class X { static { ; side(); ; } static { let a=1 } static { let a=side(); use(a) } }",
		"class X { m() { return X } } eval('X')",
		"class A extends B { #x; static { this.#x = super.y } }",
		"function f(x=class Foo { static x = Foo }){}",
		"for(let k of list){ class A { #x; #f(){} static g = this; } use(A) }",
	} {
		emit("visit", "", all, src)
	}
	for _, features := range []compat.JSFeature{all, compat.Decorators, 0, compat.ClassField, compat.ClassStaticField, compat.ClassStaticBlocks, compat.ClassPrivateField, compat.ClassPrivateMethod, compat.ClassPrivateBrandCheck, compat.ClassPrivateStaticField, compat.ClassPrivateAccessor, compat.ClassPrivateStaticAccessor, compat.ClassPrivateStaticMethod} {
		for _, flags := range []string{"", "t", "ta", "K", "m", "Bf"} {
			for _, body := range []string{
				"",
				"x; y=1; static z; static w = this",
				"[a()](){} static [b()]=1; [c()](){} [d()]=2",
				"[a()]; [b()](){} [c()];",
				"static { f(); } static { let x = 0; use(x) }",
				"static [a()]; [b()]=x; [c()](){} [d()]=y; static [e()]=z",
				"x = 1; #a = 2; static b = new C().#a",
				"static #x; #f(){} static #g(){} get #a(){} static set #b(v){}",
				"accessor x; accessor [f()] = y; static accessor z; static accessor [g()] = w",
				"accessor #foo = 1; static accessor #bar",
				"static { this.y = super.foo; super.x = f(); super[x](1,2) }",
				"static x = super.f(); static y=super[g()]; static z=++super.x",
				"static f = function(){}; x = function(){return 1}; static name = 1;",
				"x = this.#f(); #f(){} #g(){} static #h(){} static #i(){}",
				"get #x(){} set #x(v){} m(){return #x in this}",
				"static {f(C)} static x = C; [g()] = 0",
				"[a()](){} [b()] = null; get [c()](){} set [d()](v){} [e()];",
			} {
				for _, head := range []string{"class C extends B", "let v = class C extends base()", "export default class extends B"} {
					emit("visit", flags, features, head+" { "+body+" }")
				}
			}
		}
	}
	for _, decl := range []string{
		"#x;",
		"static #x;",
		"#x(){}",
		"static #x(){}",
		"get #x(){}",
		"static get #x(){}",
		"set #x(v){}",
		"static set #x(v){}",
		"get #x(){} set #x(v){}",
		"static get #x(){} static set #x(v){}",
	} {
		for _, expr := range []string{
			"this.#x",
			"obj().#x",
			"this.#x = 123",
			"obj().#x = value",
			"++this.#x",
			"obj().#x--",
			"--this.#x",
			"this.#x++",
			"#x in this",
			"#x in obj()",
			"this.#x(a,b)",
			"obj().#x(a,b)",
		} {
			for _, flags := range []string{"", "m", "K"} {
				emit("private", flags, all, "class C { "+decl+" f(){return "+expr+"} }")
			}
		}
	}
	for _, body := range []string{
		"",
		"before()",
		"super()",
		"super(); after()",
		"before(); super(); after()",
		"super(1); super(2)",
		"if(a)super(1);else super(2)",
		"if(a)super(1);else return b",
		"try{super(a)}catch(e){fail(e)}finally{clean()}",
		"try{super(a)}catch{super(b)}",
		"a(),super(),b()",
		"a(),(b(),super()),(c(),d())",
		"return super()",
		"return a(),super(),b()",
		"throw super()",
		"throw a(),super(),b()",
		"if(super()) a()",
		"if(super(),ok) a();else b()",
		"switch(super()){}",
		"switch(x(),super(),k){case 0:a();break;default:b()}",
		"for(super();;){break}",
		"for(a(),super(),b();x;y)z()",
		"for(let x=super();;){break}",
		"for(;x;)super()",
		"a?super(1):super(2)",
		"x=super()",
		"f(super())",
		"return f(a(), super(), b())",
		"return (x(),(super(), y()))",
		"return",
		"while(a)super();",
	} {
		for _, params := range []string{"", "public x: number", "private y=1, readonly z=2"} {
			for _, flags := range []string{"t", "ta", "tm", "tam"} {
				for _, features := range []compat.JSFeature{0, all} {
					emit("ctor", flags, features, "class A extends B { m(){} a = init(); constructor("+params+") { "+body+" } n(){} }")
				}
			}
		}
	}
	for _, body := range []string{
		"",
		"@d x",
		"@d x = y; @e static y = z",
		"@d #x = 1; @e static #y",
		"@d m(){} @e static n(){}",
		"@d get x(){} @e set x(v){}",
		"@d #m(){} @e static #n(){}",
		"@d get #x(){} @e set #x(v){}",
		"@d static get #x(){} @e static set #x(v){}",
		"@d accessor x = 1; @e static accessor y",
		"@d accessor #x=1; @e static accessor #y; @f set z(v){} @g x; @h static a=2;",
		"@d accessor [a()] = 0; @e static x; @f #y; @g [b()](){}",
		"@d @e [f()] = 2; @g @h static [i()](){}",
		"@d static [f()](){} [g()] = 1; @e static accessor [h()] = 2; static { j() }",
		"@d static get p(){} @d static set p(v){} @d accessor q; @d r; @d static s; @d static accessor t; @d [x()](){}",
	} {
		for _, head := range []string{
			"class C",
			"@a @b class C extends base()",
			"@a export default class",
			"@a export class C",
			"let v = @a class C extends B",
			"let x = @d class",
		} {
			for _, flags := range []string{"", "t", "ta", "K", "m", "Bf"} {
				for _, features := range []compat.JSFeature{all, compat.Decorators, 0} {
					emit("standard", flags, features, head+" { "+body+" }")
				}
			}
		}
	}
	for _, head := range []string{
		"class A",
		"@d class A extends B",
		"@d @e export class A",
		"@d export default class",
		"export default class A",
	} {
		for _, body := range []string{
			"",
			"@d p: number; @d static q = 0;",
			"@d f(@a x, @b @c y){}",
			"@d static [f()](@a x){}",
			"constructor(@a public z: number){}",
			"@m [f()](@a x,@b @c y){} constructor(@d public z:number){}",
			"@d accessor x=1; @d static accessor [g()]",
			"@d get x(){} set x(v){}",
			"static old = A; static getNew = function(){return A}; static { f(A) }",
		} {
			for _, flags := range []string{"te", "tea", "teK", "tem", "teBf"} {
				for _, features := range []compat.JSFeature{0, all} {
					emit("legacy", flags, features, head+" { "+body+" }")
				}
			}
		}
	}
}

// Port the class cases next to the generated matrix. Reuse the literal input
// in the pinned tests and check the entire lowered tree before printing.
// Restrict ES targets to this file's features (e.g. lowering rest arguments
// in the constructor belongs to lowerFunction).
func lowerClassUpstreamCases(emit func(string, string, compat.JSFeature, string)) {
	for _, file := range []string{"js_parser_lower_test.go", "js_parser_test.go", "ts_parser_test.go"} {
		f, err := goparser.ParseFile(token.NewFileSet(), file, nil, 0)
		if err != nil {
			panic(err)
		}
		for _, d := range f.Decls {
			fn, ok := d.(*goast.FuncDecl)
			if !ok {
				continue
			}
			switch fn.Name.Name {
			case "TestLowerClassSideEffectOrder", "TestLowerClassInstance", "TestLowerClassStatic", "TestLowerClassStaticThis", "TestLowerClassStaticBlocks", "TestLowerAutoAccessors",
				"TestClass", "TestClassFields", "TestClassStaticBlocks", "TestAutoAccessors", "TestDecorators", "TestSuperCall", "TestSuperProp", "TestPrivateIdentifiers", "TestWarningDuplicateClassMember", "TestMangleClass", "TestMangleUnusedClassExpressionNames",
				"TestTSClass", "TestTSAutoAccessors", "TestTSPrivateIdentifiers", "TestTSExperimentalDecorator", "TestTSDecorators", "TestTSSuperCall", "TestTSClassSideEffectOrder":
			default:
				continue
			}
			goast.Inspect(fn.Body, func(n goast.Node) bool {
				call, ok := n.(*goast.CallExpr)
				if !ok {
					return true
				}
				name, ok := call.Fun.(*goast.Ident)
				if !ok || !strings.HasPrefix(name.Name, "expect") || len(call.Args) < 3 {
					return true
				}
				flags := ""
				for _, flag := range []struct{ sub, code string }{{"TS", "t"}, {"AssignSemantics", "a"}, {"ExperimentalDecorator", "e"}, {"Mangle", "m"}} {
					if strings.Contains(name.Name, flag.sub) {
						flags += flag.code
					}
				}
				arg := 1
				var features compat.JSFeature
				if strings.Contains(name.Name, "Target") {
					target, err := strconv.Atoi(call.Args[arg].(*goast.BasicLit).Value)
					if err != nil {
						panic(err)
					}
					features = compat.UnsupportedJSFeatures(map[compat.Engine]compat.Semver{compat.ES: {Parts: []int{target}}}) & lowerClassFeatures
					arg++
				} else if strings.Contains(name.Name, "WithUnsupportedFeatures") {
					goast.Inspect(call.Args[arg], func(n goast.Node) bool {
						if sel, ok := n.(*goast.SelectorExpr); ok {
							switch sel.Sel.Name {
							case "Decorators":
								features |= compat.Decorators
							case "ClassPrivateField":
								features |= compat.ClassPrivateField
							case "ClassPrivateStaticField":
								features |= compat.ClassPrivateStaticField
							case "ClassField":
								features |= compat.ClassField
							case "ClassStaticField":
								features |= compat.ClassStaticField
							case "ClassStaticBlocks":
								features |= compat.ClassStaticBlocks
							default:
								panic(sel.Sel.Name)
							}
						}
						return true
					})
					arg++
				}
				if src, ok := exprString(call.Args[arg]); ok && strings.Contains(src, "class") {
					op := fn.Name.Name
					if strings.Contains(src, "=>") && !strings.Contains(src, "declare class") && !strings.Contains(src, "declare abstract class") {
						op = "direct:" + op
					}
					emit(op, flags, features, src)
				}
				return false
			})
		}
	}
}
