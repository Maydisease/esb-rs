// Regenerate with UPDATE_LOWER=1 tools/run_oracle.sh js_parser.
// ORACLE_TRANSCRIPT_TABLE=lower ORACLE_TRANSCRIPT=N ORACLE_TRANSCRIPT_OUT=...
// writes the full transcript of one row, including symbol and runtime state.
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
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func init() {
	path := os.Getenv("ORACLE_OUT")
	if path == "" || path == os.DevNull || os.Getenv("VISIT_STMTS_CHILD") != "" || os.Getenv("VISIT_EXPR_CHILD") != "" || os.Getenv("ORACLE_CHILD") != "" || os.Getenv("ORACLE_OVERLAY") != "" {
		return
	}
	var out bytes.Buffer
	line := 0
	emit := func(mode, flags string, features compat.JSFeature, text string) {
		line++
		result := lowerTranscript(mode, passInput{text, flags, features})
		h := fnv.New64a()
		h.Write([]byte(result))
		fmt.Fprintf(&out, "%s\t%s\t%x\t%x\t%016x", mode, flags, uint64(features), text, h.Sum64())
		if line <= 125 && len(result) < 4700 {
			fmt.Fprintf(&out, "\t%q", result)
		}
		out.WriteByte('\n')
		if os.Getenv("ORACLE_TRANSCRIPT_TABLE") == "lower" && os.Getenv("ORACLE_TRANSCRIPT") == strconv.Itoa(line) {
			if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(result), 0644); err != nil {
				panic(err)
			}
		}
	}
	lowerCases(emit)
	path = filepath.Join(filepath.Dir(path), "lower.tsv")
	if os.Getenv("UPDATE_LOWER") == "1" {
		if err := os.WriteFile(path, out.Bytes(), 0644); err != nil {
			panic(err)
		}
	} else if want, err := os.ReadFile(path); err != nil || !bytes.Equal(want, out.Bytes()) {
		panic("lower.tsv differs from Go; regenerate with UPDATE_LOWER=1 tools/run_oracle.sh js_parser")
	}
}

func lowerTranscript(mode string, input passInput) (result string) {
	source := test.SourceForTest(input.text)
	source.Index = 37
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	var b strings.Builder
	defer func() {
		if r := recover(); r != nil {
			if _, ok := r.(js_lexer.LexerPanic); !ok {
				panic(fmt.Sprintf("%s %q: %v", mode, input.text, r))
			}
			b.WriteString("error")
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
	opts := passOptions(input)
	p := newParser(log, source, js_lexer.NewLexer(log, source, opts.ts), &opts)
	p.fnOrArrowDataParse.await = allowExpr
	p.fnOrArrowDataParse.isTopLevel = true
	stmts := p.parseStmtsUpTo(js_lexer.TEndOfFile, parseStmtOpts{isModuleScope: true, allowDirectivePrologue: true})
	p.prepareForVisitPass()
	p.willWrapModuleInTryCatchForUsing = p.shouldLowerUsingDeclarations(stmts)
	part := js_ast.Part{SymbolUses: make(map[ast.Ref]js_ast.SymbolUse)}
	p.currentPart = &part
	switch mode {
	case "capture":
		for i := 0; i < len(input.text); i++ {
			p.captureThis()
			p.captureArguments()
		}
	case "fn-expr":
		value := stmts[0].Data.(*js_ast.SExpr).Value
		obj, method := value.Data.(*js_ast.EObject)
		if method {
			value = obj.Properties[0].ValueOrNil
		}
		p.visitFn(&value.Data.(*js_ast.EFunction).Fn, value.Loc, visitFnOpts{isMethod: method})
	case "fn":
		fn := &stmts[0].Data.(*js_ast.SFunction).Fn
		p.visitFn(fn, fn.OpenParenLoc, visitFnOpts{})
	case "loop0", "loop1", "loop2", "rest0", "rest1", "rest2":
		s := stmts[0].Data.(*js_ast.SForOf)
		decls := &s.Init.Data.(*js_ast.SLocal).Decls
		*decls = (*decls)[:int(mode[4]-'0')]
		if strings.HasPrefix(mode, "loop") {
			stmts = p.lowerForAwaitLoop(stmts[0].Loc, s, nil)
		} else {
			p.lowerObjectRestInForLoopInit(s.Init, &s.Body)
		}
	case "visit":
		stmts = p.visitStmts(stmts, stmtsNormal)
	default:
		panic(mode)
	}
	fmt.Fprintf(&b, "temps %d %d\n", p.tempRefCount, p.topLevelTempRefCount)
	for _, refs := range [][]tempRef{p.tempRefsToDeclare, p.topLevelTempRefsToDeclare} {
		for _, v := range refs {
			fmt.Fprintf(&b, "%d ", v.ref.InnerIndex)
		}
		b.WriteByte('\n')
	}
	keys := []string{}
	for k := range p.runtimeImports {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		v := p.runtimeImports[k]
		fmt.Fprintf(&b, "%s %d@%d\n", k, v.Ref.InnerIndex, v.Loc.Start)
	}
	for _, n := range p.tsUseCounts {
		fmt.Fprintf(&b, " %d", n)
	}
	b.WriteByte('\n')
	part.Stmts = stmts
	tree := js_ast.AST{ModuleScope: p.moduleScope, Parts: []js_ast.Part{part}, Symbols: p.symbols, ExprComments: p.exprComments, MangledProps: p.mangledProps, ReservedProps: p.reservedProps, ImportRecords: p.importRecords, TopLevelAwaitKeyword: p.topLevelAwaitKeyword, ExportKeyword: p.esmExportKeyword, LiveTopLevelAwaitKeyword: p.liveTopLevelAwaitKeyword, ConstValues: p.constValues, TSEnums: p.tsEnums}
	dump, invalid := DumpAST(&tree)
	if len(invalid) > 0 {
		panic(invalid)
	}
	b.WriteString(dump)
	return
}

type lowerEmit func(string, string, compat.JSFeature, string)

func lowerTarget(year int) compat.JSFeature {
	return compat.UnsupportedJSFeatures(map[compat.Engine]compat.Semver{compat.ES: {Parts: []int{year}}})
}

func lowerCases(emit lowerEmit) {
	for _, src := range []string{"", ";", ";;", ";;;"} {
		emit("capture", "", 0, src)
	}
	for _, flags := range []string{"", "m", "t", "tm"} {
		for _, feature := range []compat.JSFeature{0, compat.Using, compat.Using | compat.ForAwait, compat.Using | compat.ForAwait | compat.AsyncAwait} {
			for _, body := range []string{"using x=f()", "using x=f(), y=g(x); h(y)", "await using x=f()", "using x=f(); await using y=g(x); h(y)", "using x=f(); using y=g(x); throw y"} {
				for _, block := range []string{"%s", "{ %s }", "try { %s } catch(e) { fail(e) } finally { done() }", "if (a) { %s }", "switch (x) {case 0: %s; break; default: break}", "for(;;) {%s; break}", "for(x of y){%s; continue}", "{using a=g(); {%s}}"} {
					emit("visit", flags, feature, fmt.Sprintf(block, body))
				}
			}
			for _, init := range []string{"x", "let x", "var x", "const x", "using x", "await using x"} {
				for _, body := range []string{";", "f(x)", "{if(x) break; continue}", "{using y=f(x);g(y)}"} {
					emit("visit", flags, feature, "for await ("+init+" of items)"+body)
				}
			}
		}
	}
	lowerOptionalCases(emit)
	lowerRestCases(emit)
	lowerFunctionCases(emit)
	lowerOperatorCases(emit)
	lowerTemplateCases(emit)
	lowerUpstreamCases(emit)
	lowerBoundaryCases(emit)
}

func lowerFunctionCases(emit lowerEmit) {
	for _, year := range []int{2016, 2017, 2018} {
		target := lowerTarget(year)
		for _, flags := range []string{"", "m", "t"} {
			for _, args := range []string{"", "x", "x,y", "...x", "x,...y", "x=0", "x=null", "x=true", "x=void 0", "x=1n", "x='abc'", "x=()=>1", "x=function(){}", "x=g()", "x,y=g(),...z", "[x]", "{x}", "{a,...x}", "{a,...x}=g(),b=c()", "[{[a()]:w,...x},y=b()],z=c()", "[...{...x}]"} {
				for _, body := range []string{"", "return this", "return await h()", "return arguments[0]", "arguments[0]=1; return arguments[1]"} {
					emit("fn", flags, target, "async function f("+args+"){"+body+"}")
				}
				for _, body := range []string{"yield await x", "yield* g()", "for await (const a of b) yield a", "await using u=g();yield await h(u)"} {
					emit("fn", flags, target, "async function* f("+args+"){"+body+"}")
				}
				for _, body := range []string{"x", "this", "await h()", "{return await this.g()}"} {
					emit("visit", flags, target, "async ("+args+")=>"+body)
				}
			}
		}
	}
	for _, features := range []compat.JSFeature{compat.Arrow, compat.AsyncAwait, compat.AsyncGenerator, compat.AsyncAwait | compat.Arrow, compat.AsyncAwait | compat.ForAwait | compat.Using | compat.ObjectRestSpread} {
		for _, src := range []string{"function f(x){return ()=>this.x}", "function f(x){return ()=>()=>this.x}", "async function f(...x){return arguments}", "async function f(){for await (const {x,...y} of z) {use(y)}}", "async function* f(){for await ({x,...y} of z) yield await y}", "async function* f(){await using x=a; for await (await using y of z) yield y}", "async function f(){using x=a;return await g(x)}", "async function f(){await using x=a;throw x}"} {
			emit("fn", "", features, src)
		}
	}
}

func lowerOptionalCases(emit lowerEmit) {
	for _, flags := range []string{"", "m", "t"} {
		for _, base := range []string{"a", "a.b", "a[b()]", "f()", "f().g", "(a,b)", "(void f())", "null", "undefined", "this", "(f()?.x)", "(f()?.x.y)", "(a?.[k()])"} {
			for _, suffix := range []string{"?.b", "?.[k()]", "?.()", "?.(a,...b)", "?.b.c", "?.b(c)", "?.[x](y)", "?.b?.()", "?.b?.[x]?.(a)", "?.b(c).d[e]?.(x)", "?.().b?.()", "?.b.c?.(a).d", "?.(f()).g.h"} {
				x := base + suffix
				for _, wrapper := range []string{"%s", "delete %s", "(%s)(z)", "(%s)?.(z)", "a=(%s)"} {
					emit("visit", flags, compat.OptionalChain, fmt.Sprintf(wrapper, x))
				}
			}
		}
	}
	for _, x := range []string{"a()?.b", "a?.b?.()", "a.b.c?.()", "foo()?.bar.baz?.()", "(f()?.a.b)()", "(a?.[g()])?.(arg()).x()"} {
		emit("fn", "", compat.OptionalChain, "function f(a="+x+"){}")
		emit("visit", "", compat.OptionalChain, "(a="+x+")=>a")
	}
}

func lowerRestCases(emit lowerEmit) {
	for _, flags := range []string{"", "m", "t"} {
		for _, pattern := range []string{"{}", "{a}", "{...r}", "{a,...r}", "{a,b,...r}", "{a:b=foo(),...r}", "{[key()]:x,...r}", "{[k]:x,[l]:y,...r}", "{[0]:x,'a':y,...r}", "{1:x,2.5:y,1e99:z,...r}", "{'\\uD800':x,...r}", "{[x()]:{a,...b},[y()]:{c,...d},...r}", "{a:{x,...y}=foo(),b,...r}", "{a:{x,...y},b}", "[{...r}]", "[,{a,...r},,z]", "[a,{x,...y}=z,c,...d]", "[{...x},{...y}]", "[...{...x}]", "{a:[{x,...y}],b:{c,...d},...r}"} {
			for _, value := range []string{"src", "f()", "obj.x"} {
				for _, kind := range []string{"var", "let", "const"} {
					emit("visit", flags, compat.ObjectRestSpread, kind+" "+pattern+"="+value)
				}
				for _, form := range []string{"(%s)", "out=(%s)", "foo(%s)", "()=> (%s)"} {
					emit("visit", flags, compat.ObjectRestSpread, fmt.Sprintf(form, pattern+"="+value))
				}
			}
			for _, op := range []string{" of ", " in "} {
				for _, kind := range []string{"", "let ", "var ", "const "} {
					emit("visit", flags, compat.ObjectRestSpread, "for ("+kind+pattern+op+"src) f()")
				}
			}
			emit("visit", flags, compat.ObjectRestSpread, "try {f()} catch("+pattern+") {g()}")
			emit("fn", flags, compat.ObjectRestSpread, "function f("+pattern+"){g()}")
			emit("visit", flags, compat.ObjectRestSpread, "("+pattern+")=>g()")
		}
	}
}

func lowerOperatorCases(emit lowerEmit) {
	for _, flags := range []string{"", "m", "t", "tm"} {
		for _, target := range []compat.JSFeature{lowerTarget(2015), lowerTarget(2020), lowerTarget(2021)} {
			for _, lhs := range []string{"a", "a.b", "a[b]", "a[0]", "a['x']", "a.b[c]", "a()[b()]", "f().a", "a[b()].c", "a.b[c()]", "this.a", "(a,b).c", "foo().bar()[baz()]"} {
				for _, op := range []string{" ?? ", " **= ", " ??= ", " &&= ", " ||= ", " += "} {
					for _, rhs := range []string{"x", "x()", "(a=b)"} {
						emit("visit", flags, target, lhs+op+rhs)
					}
				}
			}
		}
		for _, x := range []string{"a() ?? b", "a() ?? b() ?? c()", "a() **= b", "a()[i()] **= c", "a().b ??= c", "a.b[c()] ||= d", "f()[k()] &&= g()", "++a ?? b", "false ?? 0", "1e9999 ?? 0", "0n ?? 1", "a ?? b && c", "a ?? b || c", "(a?.b) ??= c", "a() ||= x"} {
			emit("visit", flags, lowerTarget(2015), x)
			emit("fn", flags, lowerTarget(2015), "function f(x="+x+"){}")
		}
		for _, a := range []string{"", "x,", "a:1,b:2,", "...z,", "get a(){return b},", "__proto__:null,", "[k()]:v(),"} {
			for _, b := range []string{"", "...b", "...b,...c", "x,y", "x,...b", "[f()]:g(),...h()", "set x(a){y=a}", "__proto__:null", "...b,\n c:1", "...{a,b}"} {
				emit("visit", flags, compat.ObjectRestSpread, "({"+a+"...a,"+b+"})")
			}
		}
	}
}

func lowerTemplateCases(emit lowerEmit) {
	for _, flags := range []string{"", "m", "t"} {
		for _, features := range []compat.JSFeature{lowerTarget(5), compat.TemplateLiteral, compat.OptionalChain, compat.OptionalChain | compat.TemplateLiteral} {
			for _, tag := range []string{"", "tag", "obj.fn", "f()[k()]", "(f()?.g)", "(a?.b.c)", "(a?.[x()])"} {
				for _, body := range []string{"", "a", "${x}", "${x}${y}", "a${x}b${f()}cc", "\\uD800${x}\\uDFFF", "\\0", "\\8", "\\xZ", "\\unicode${x}", "x${a}\\u{110000}", "\\\n", "\\\r\n\\\n", "\\\u2028\\\u2029", "日${x}😀", "</script>", "a${f()}</script>", "\xff${x}"} {
					emit("visit", flags, features, tag+"`"+body+"`")
				}
			}
		}
		for _, text := range []string{"tag`a`; tag`b`", "(a?.b)`x${c}`", "function f(){return tag`a${b}`}", "(x=(a()?.b)`foo`)=>x", "a`\\n${x}\\t`"} {
			emit("visit", flags, lowerTarget(5), text)
		}
	}
}

// Take literal test inputs directly from the pinned Go tests. Keep their target
// year and syntax minification, including invalid inputs that stop in the lexer.
func lowerUpstreamCases(emit lowerEmit) {
	for _, file := range []string{"js_parser_lower_test.go", "js_parser_test.go"} {
		f, err := goparser.ParseFile(token.NewFileSet(), file, nil, 0)
		if err != nil {
			panic(err)
		}
		for _, decl := range f.Decls {
			fn, ok := decl.(*goast.FuncDecl)
			if !ok {
				continue
			}
			var features compat.JSFeature
			switch fn.Name.Name {
			case "TestLowerNullishCoalescing", "TestLowerNullishCoalescingAssign", "TestLowerLogicalAssign", "TestLowerAsyncFunctions", "TestLowerOptionalChain", "TestAsyncGeneratorFns", "TestForAwait":
			case "TestUsing":
				features = compat.Using
			case "TestTemplate", "TestMangleTemplate":
				features = compat.TemplateLiteral
			default:
				continue
			}
			goast.Inspect(fn.Body, func(n goast.Node) bool {
				call, ok := n.(*goast.CallExpr)
				if !ok {
					return true
				}
				id, ok := call.Fun.(*goast.Ident)
				if !ok || !strings.HasPrefix(id.Name, "expect") {
					return true
				}
				idx, flags, unsupported := 1, "", features
				if strings.Contains(id.Name, "Mangle") {
					flags = "m"
				}
				if strings.Contains(id.Name, "Target") {
					year, err := strconv.Atoi(call.Args[1].(*goast.BasicLit).Value)
					if err != nil {
						panic(err)
					}
					unsupported = lowerTarget(year)
					idx++
				} else if strings.Contains(id.Name, "WithUnsupportedFeatures") {
					unsupported = lowerFeatures(call.Args[1])
					idx++
				}
				input, ok := call.Args[idx].(*goast.BasicLit)
				if !ok || input.Kind != token.STRING {
					return false
				}
				text := tsTestString(input)
				// Private field lowering belongs to js_parser_lower_class.go.
				if strings.Contains(text, "#") {
					return false
				}
				mode := "visit"
				if strings.HasPrefix(text, "function* ") || strings.HasPrefix(text, "async function ") || strings.HasPrefix(text, "async function* ") {
					mode = "fn"
				} else if fn.Name.Name == "TestAsyncGeneratorFns" {
					mode = "fn-expr"
				}
				emit(mode, flags, unsupported, text)
				return false
			})
		}
	}
}

func lowerFeatures(e goast.Expr) compat.JSFeature {
	if x, ok := e.(*goast.BinaryExpr); ok && x.Op == token.OR {
		return lowerFeatures(x.X) | lowerFeatures(x.Y)
	}
	switch e.(*goast.SelectorExpr).Sel.Name {
	case "AsyncAwait":
		return compat.AsyncAwait
	case "AsyncGenerator":
		return compat.AsyncGenerator
	case "Generator":
		return compat.Generator
	case "ForAwait":
		return compat.ForAwait
	}
	return passFeatures(e)
}

// Include parser recovery forms and directly exercise the declaration count
// guards even when the grammar rejects them before the visit pass.
func lowerBoundaryCases(emit lowerEmit) {
	for _, n := range []string{"0", "1", "2"} {
		for _, mode := range []string{"rest", "loop"} {
			emit(mode+n, "", compat.ObjectRestSpread|compat.ForAwait, "for (let {x,...y}, z of list) {}")
		}
	}
	for _, flags := range []string{"", "m", "t"} {
		for _, src := range []string{
			"using x=f(); export {x}", "'use strict'; using x=f(); function f(){}",
			"using u=g(); export const a=0,b=1", "using u=g(); export let {a,b:c}=obj",
			"using u=g(); export default function f(){}", "using u=g(); export * from 'pkg'",
			"import 'pkg'; using u=g(); export {x} from 'pkg'",
			"using x=f();{using y=g();{using z=h()}}", "{using a=f();function f(){};g(a)}",
			"for (using x=f(); x; g()) { if (done) break; continue }",
			"for (using x of xs);", "for (using x of xs) g(x)", "for (await using x of xs) {f(x)}",
			"for await (using x of xs) {continue}", "loop:for await (let x of y){if(x)continue loop;break loop}",
			"for await (const [a, {b,...r}] of xs) { f(r) }", "for await ({[k()]:x,...y} of xs) g(y)",
			"for (let {x,...r}=f();x;g(r)){}", "for (var {a,...b} in foo) {use(b)}",
			"var a=0, {x,...b}=g(), c, {y,...d}=h(), e=1",
			"let {a:{...x}}=src", "let {a:{...x},b,c}=f()", "let {a:{...x},b:{...y}}=f()",
			"let {a:{...x},b:{...y},...z}=f()", "let [...{...x}]=s",
			"let {a:[...x],...y}=obj", "let [{x,...y},...rest]=obj", "let [x,{...y},...rest]=obj",
			"let [{...x},y=foo(),...rest]=obj", "let [[...x],{...y}]=obj", "let [{...x},[...y]]=obj",
			"let [{...x},...[y]]=obj", "let [{...x},...{y}]=obj", "let {a:[x,y,...z],...b}=obj",
			"let {x,...r}=null", "let {x,...r}=void 0", "let {x,...r}=123",
			"let {x,...r}=true", "let {x,...r}=1n", "let {x,...r}='text'", "let {x,...r}=this",
			"try {} catch ({x,...r}) {f(x,r)}", "try {} catch ([{...x},y]) {}",
			"/*\xff*/ ({a,...r}=x)", "var {'\xff':x,...r}=obj", "let {[k()]:v,...r}=g()",
			"({a,...r}=f())", "f(({x,...y}=obj))", "(x=({[k()]:a,...r}=f()))=>x",
			"let x; x ||= {};", "let y; y ??= 1", "let z; z &&= 2",
			"(x=a()[k()] **= v)=>x", "(x=a()[k()] ??= v)=>x", "(x=a()[k()] ||= v)=>x",
			"f()?.a\n  ?.b?.(\n  x,\n  y,\n)", "/* @__PURE__ */ x.f?.()", "(a?.b)(\n c, d\n)",
			"delete (void f())?.[g()]", "delete (a?.x)?.[y]", "({ ...obj, __proto__:null, [f()]:g(), ...h })",
		} {
			emit("visit", flags, lowerTarget(2015), src)
		}
	}
}
