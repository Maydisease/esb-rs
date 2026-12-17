package js_parser

import (
	"fmt"
	goast "go/ast"
	goparser "go/parser"
	"go/token"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/js_ast"
)

type passInput struct {
	text, options string
	unsupported   compat.JSFeature
}

// In addition to the literal arguments (including concatenation and raw
// strings) of js_ast_text/extract_corpus.py, expand the loops in the Go tests.
// Fail loudly if an upstream test starts generating inputs in another way.
func passInputText(e goast.Expr, variable, value string) string {
	if s, ok := exprString(e); ok {
		return s
	}
	switch x := e.(type) {
	case *goast.Ident:
		if x.Name == variable {
			return value
		}
	case *goast.BinaryExpr:
		if x.Op == token.ADD {
			return passInputText(x.X, variable, value) + passInputText(x.Y, variable, value)
		}
	case *goast.CallExpr:
		if fn, ok := x.Fun.(*goast.SelectorExpr); ok && fn.Sel.Name == "Sprintf" && len(x.Args) == 2 {
			return fmt.Sprintf(passInputText(x.Args[0], variable, value), tsTestString(x.Args[1]))
		}
	}
	panic(fmt.Sprintf("unexpected parser test input at %d", e.Pos()))
}

func passFeatures(e goast.Expr) compat.JSFeature {
	if x, ok := e.(*goast.BinaryExpr); ok && x.Op == token.OR {
		return passFeatures(x.X) | passFeatures(x.Y)
	}
	switch e.(*goast.SelectorExpr).Sel.Name {
	case "ConstAndLet":
		return compat.ConstAndLet
	case "Decorators":
		return compat.Decorators
	case "ImportAttributes":
		return compat.ImportAttributes
	case "ImportAssertions":
		return compat.ImportAssertions
	case "TopLevelAwait":
		return compat.TopLevelAwait
	}
	panic("unrecognized feature in parser test")
}

func passLiteral(e goast.Expr) *goast.CompositeLit {
	if id, ok := e.(*goast.Ident); ok {
		e = id.Obj.Decl.(*goast.AssignStmt).Rhs[0]
	}
	return e.(*goast.CompositeLit)
}

func passCorpus(emit func(passInput)) {
	for _, file := range []string{"js_parser_test.go", "ts_parser_test.go"} {
		f, err := goparser.ParseFile(token.NewFileSet(), file, nil, 0)
		if err != nil {
			panic(err)
		}
		for _, d := range f.Decls {
			fn, ok := d.(*goast.FuncDecl)
			if !ok || !strings.HasPrefix(fn.Name.Name, "Test") {
				continue
			}
			if fn.Name.Name == "TestBinOp" {
				// This loop ranges over operators, not a literal slice.
				for code, entry := range js_ast.OpTable {
					op := js_ast.OpCode(code)
					if op.IsLeftAssociative() || op.IsRightAssociative() {
						s := " " + entry.Text + " "
						emit(passInput{text: "a" + s + "b" + s + "c"})
						if op.IsLeftAssociative() || op.BinaryAssignTarget() == js_ast.AssignTargetNone {
							emit(passInput{text: "(a" + s + "b)" + s + "c"})
						}
						emit(passInput{text: "a" + s + "(b" + s + "c)"})
					}
				}
				continue
			}
			var walk func(goast.Node, string, string)
			walk = func(n goast.Node, variable, value string) {
				goast.Inspect(n, func(n goast.Node) bool {
					if _, ok := n.(*goast.FuncLit); ok {
						return false
					}
					if loop, ok := n.(*goast.RangeStmt); ok {
						for _, element := range passLiteral(loop.X).Elts {
							walk(loop.Body, loop.Value.(*goast.Ident).Name, tsTestString(element))
						}
						return false
					}
					call, ok := n.(*goast.CallExpr)
					if !ok {
						return true
					}
					id, ok := call.Fun.(*goast.Ident)
					if ok && id.Name == "check" {
						helper := id.Obj.Decl.(*goast.AssignStmt).Rhs[0].(*goast.FuncLit)
						walk(helper.Body, helper.Type.Params.List[0].Names[0].Name, tsTestString(call.Args[0]))
						return false
					}
					if !ok || !strings.HasPrefix(id.Name, "expect") {
						return true
					}
					arg, input := 1, passInput{}
					for _, flag := range []struct{ name, code string }{
						{"TS", "t"}, {"JSX", "j"}, {"TSX", "j"}, {"Mangle", "m"}, {"ExperimentalDecorator", "e"},
						{"AssignSemantics", "a"}, {"NoAmbiguousLessThan", "n"}, {"ASCII", "u"}, {"SideEffects", "s"},
					} {
						if strings.Contains(id.Name, flag.name) {
							input.options += flag.code
						}
					}
					switch {
					case strings.Contains(id.Name, "Target"):
						es, err := strconv.Atoi(call.Args[1].(*goast.BasicLit).Value)
						if err != nil {
							panic(err)
						}
						input.unsupported = compat.UnsupportedJSFeatures(map[compat.Engine]compat.Semver{compat.ES: {Parts: []int{es}}})
						arg++
					case strings.Contains(id.Name, "WithUnsupportedFeatures"):
						input.unsupported = passFeatures(call.Args[1])
						arg++
					case strings.Contains(id.Name, "Automatic"):
						input.options += "r"
						for _, item := range passLiteral(call.Args[1]).Elts {
							kv := item.(*goast.KeyValueExpr)
							switch kv.Key.(*goast.Ident).Name {
							case "Development":
								if kv.Value.(*goast.Ident).Name == "true" {
									input.options += "d"
								}
							case "SideEffects":
								input.options += "s"
							case "OmitJSXRuntimeForTests":
								input.options += "o"
							case "ImportSource":
								switch tsTestString(kv.Value) {
								case "preact":
									input.options += "p"
								case "my-jsx-lib":
									input.options += "l"
								default:
									panic("unknown JSX import source")
								}
							default:
								panic("unknown JSX option")
							}
						}
						arg++
					}
					input.text = passInputText(call.Args[arg], variable, value)
					emit(input)
					switch id.Name {
					case "expectPrintedNormalAndMangle":
						input.options = ""
						emit(input)
					case "expectPrintedJSX", "expectPrintedTSX":
						input.options += "k"
						emit(input)
					}
					return false
				})
			}
			walk(fn.Body, "", "")
		}
	}
}

// Boundary cases for the statement grammar and the state it leaves behind.
// Every source also runs under the language and target matrix in writePassOracle.
func passEdges(emit func(passInput)) {
	add := func(texts ...string) {
		for _, text := range texts {
			emit(passInput{text: text})
		}
	}
	add("", "\x00", "\xff", "let x = '\xff'", "/*\xfe*/ var x", "/*!\xff*/", "#!bin/js\n'foo';", "#!\xff\n;",
		"let x = 1e999; const y = 9_007_199_254_740_993n", "let x = 0123, y = 08", "var \\u0061, \\u{10000}", "'\\1'; 'use strict'; 'use asm'; !x",
		"'use asm'; 'other'; 'use strict'; with(x) {}", "function f(a=0){ 'use strict'; return\nx }", "return\n/*! legal */\nx",
		"return\nreturn\nf()", "return;\nfoo()", "return\n;\nfoo()", "return\n{}", "throw\nnew Error()", "throw\r\nnull",
		"/*!1*/", "/*!1*/ /*!2*/ foo(); /*!3*/", "if (f) ; else\ndebugger", "do break; while (0)\nfoo()", "while (x) {}",
		"L: while (a) { continue L; break L; }", "L: L: { break\nL }", "a: function f(){}", "a: async function* f(){}", "a: if (x) function f(){}",
		"try {} catch {}", "try {} finally {}", "try {} catch ({a,b:c}) { let d = c; } finally {throw e}", "try{}catch(e:unknown){var e}",
		"try{}catch([a, ...b]){}", "try {} catch (e) { let e }", "try{}", "try{}catch (e=0){}", "try{} finally", "try{ while (0) { break }",
		"function f() { for await (;;) {} }", "for await (x in y);", "for await (x; ; ) {}", "for (let of obj);", "for ((let) of obj);",
		"for (let[a] = b in c;;);", "for (async of xs);", "for await (async of xs);", "for (const x; ; ) {}", "for (using x; ; ) {}",
		"if (a) using x = y", "if (a) await using x = y", "if (a) {using x = y} else {await using x = y}",
		"switch(x){}", "switch(x){default:;default:;}", "switch(x){case 0: using a = y; break; default: await using b = z;}",
		"switch(x){case 0: {using a = v} case 1: {await using b = v}}", "switch(x){case y: z(); case class {}: function f(){} }",
		"switch(1){case y(()=>1): z=()=>2; break; case y(()=>3): z=()=>4; break;}",
		"switch(x){case 0: if(x){y()} case foo(function(){}, class X {}): {const a=0} default: {let b=1}}")
	for _, text := range []string{"return\nfoo()", "function f(){return\n1+2}", "import 'x' assert {type:'json'}"} {
		emit(passInput{text: text, options: "N"})
	}
	for _, kind := range []string{"var", "let", "const", "using", "await using"} {
		for _, binding := range []string{"x", "x, y", "x = 0", "[x] = []", "{x:y} = {}", "[x, ...y]", "let"} {
			init := kind + " " + binding
			add(init+";", "for ("+init+";;){}", "for ("+init+" in z);", "for ("+init+" of z)\n;", "for await ("+init+" of z){}")
		}
	}
	for _, binding := range []string{"[]", "[,]", "[,,x = () => 1, ...[y]]", "[...x,]", "[...x, y]", "[...[x],]", "[...x = 0]",
		"{}", "{x}", "{x = () => 1, ...rest}", "{[key()]: [a = 0], a_: {b: c}}", "{...x,}", "{...x, y}", "{...{}}", "{let}", "{yield}", "{await}"} {
		add("let "+binding+" = obj", "function f("+binding+"){}", "async function* f("+binding+"){}", "try{}catch("+binding+"){}")
	}
	for _, prefix := range []string{"function", "function*", "async function", "async function*"} {
		for _, name := range []string{"f", "await", "yield", "eval", "arguments", "let"} {
			add(prefix+" "+name+"(){return this}", "("+prefix+" "+name+"(){})", "export default "+prefix+" "+name+"(){}")
		}
		for _, args := range []string{"", "a", "a, a", "a, b = 2, ...c", "...x,", "...x,y", "arguments", "this: A, x?: number", "a = await x", "a = yield 1"} {
			add(prefix+" f("+args+"){}", "declare "+prefix+" f("+args+"): void;")
		}
	}
	add("function overload(x:number):void; function overload(x:any){}", "export default function<T>(){}", "export default async function*(){}",
		"export async\nfunction f(){}", "export type\nT = any", "export type\n{T} from 'm'", "export type\n* from 'm'", "export interface\nT{}",
		"export default interface\nT{}", "export as namespace Lib", "export = foo", "export default abstract class extends Base {}",
		"export default @dec abstract class Foo {}", "export default @dec class {}", "export {default}", "export {foo as 'x'}",
		"export { 'x' as y }", "export { 'x' as y } from 'm'", "export * as 'x' from 'm'", "export * as '\\udfff' from 'm'",
		"import '\\uD800'", "import 'a/\\udfff.js'", "export * from '\\uD800'", "import '\\uD800\\uDC00'", "import '\\uD800x\\uDC00'",
		"import source x from 'm'", "import defer * as x from 'm'", "import source from 'm'", "import defer from 'm'", "import.meta", "import('x')",
		"import x, * as ns from 'file.js'; import { a as b, c } from 'y'; export * from 'z';", "import type d, {x} from 'm'",
		"import type * as T from 'm'", "import type from 'm'", "import type, {x} from 'm'", "import type T = require('u')", "import type T = ns.T")
	for _, clause := range []string{"", "a", "a,b", "\na,\nb,\n", "type", "type a", "type as", "type as as", "type as as as", "type x as y", "a, type b", "type default as y", "default", "await", "class", "'a'", "'a' as b", "'\\ud800' as b", "a as '\\ud800'", "𐐀 as π"} {
		for _, prefix := range []string{"import ", "import d, ", "export "} {
			text := prefix + "{" + clause + "} from 'm'"
			add(text)
			emit(passInput{text: text, options: "tb"})
		}
	}
	for _, keyword := range []string{"with", "assert"} {
		for _, attrs := range []string{"{}", "{type:'json'}", "{'type':'json',type:'json'}", "{ type:'css', mode:'strict', }", "{'\\ud800':'\\udfff'}",
			"{x:0}", "{true:'x'}", "{foo}", "{ /* comment */ x: /* value */ 'test' }"} {
			text := "import 'x' " + keyword + " " + attrs
			add(text, "export * from 'x' "+keyword+" "+attrs, "import 'x'\n"+keyword+" "+attrs)
			for _, f := range []compat.JSFeature{compat.ImportAssertions, compat.ImportAttributes, compat.ImportAssertions | compat.ImportAttributes} {
				emit(passInput{text: text, unsupported: f})
			}
		}
	}
	add("class await {}", "let X = class await {}", "class A extends B { static { let x = 0; this.x = super.y; } }",
		"class C { static { return 1 } }", "class C { constructor(){} constructor(){} }", "class C { static constructor(){} ['constructor'](){} constructor(){} }",
		"class C { #value; get #x(){return this.#value} set #x(v){this.#value=v} f(o){return #value in o} }",
		"abstract class X<T> extends Base<T> implements A<T>, B { abstract m(): T; protected override x!: T; }",
		"declare class C { #x; m():void }", "class C { @foo constructor(){} }", "@a export @b class C{}", "@dec() declare abstract class C{}",
		"@a function f(){}", "class C { @a [key: string]: number; }", "let C = class { @d x }", "let C = @dec class {}", "class C { m(@x y){} }",
		"async function f(){class C { m(@bar(await x) y){} }}", "class C { accessor x; static accessor #x = 1; }")
	for _, modifier := range []string{"public", "protected", "private", "readonly", "override", "public override readonly", "private readonly"} {
		add("class C extends B { constructor("+modifier+" x?: T) { super() } }", "class C { constructor("+modifier+" [x]){} }",
			"class C { constructor("+modifier+" {x}){} }", "class C { constructor(@d "+modifier+" x = 1){} }")
	}
	for _, d := range []string{"", "@d", "@d @e", "@await", "@yield", "@x.#y", "@x?.y", "@π?.𐐀", "@x?.\ny", "@x().y", "@x!().y", "@(x.y)", "@x<T>(v)", "@x.y<Z>", "@x(\ny\n).z"} {
		add(d+" class C{}", "class C {"+d+" m(){} }", "class C {"+d+" constructor(){} }")
	}
	for _, body := range []string{"", "A", "A, B,", "A; B;", "'a b'=1, 'a'=2", "X=1, Y=X", "A B", "A=0 'B'", "'\\udfff', '\\ud800'=1", "a=()=>1, b=function(){}", "a=class X{}", "default, if, class", "A = this", "1"} {
		add("enum X{"+body+"}", "declare enum X{"+body+"}", "export const enum X{"+body+"}")
	}
	add("namespace N{}", "namespace N { export let N=1 }", "namespace N.M.O { export const a=1 }", "declare module 'fs';",
		"declare module 'fs' {global {namespace NodeJS {}}}", "declare global {interface Window{} }", "declare let declare:any, foo:any; declare foo",
		"namespace N { export enum E { X } } namespace N { export enum E { Y = X } }",
		"namespace N { export namespace M {export const x = 1} } namespace N {export namespace M {export const y=x}}",
		"enum N { X=1 } namespace N {export const Y=X}", "namespace N {export let x} enum N{ Y }",
		"namespace N { export function f(){} export class C{} export let {a:b,c:[d]}=x }",
		"namespace N {import x = n.X}", "namespace N {import x = n.X; import y = n.Y}", "namespace N {import x = n.X; export import y=x}",
		"import x = n.a.b; import y = require('\\uD800')", "export import X = require('m')", "import x = require(0)", "import x = a.let",
		"namespace N {return 0}", "namespace N {export declare let []}", "namespace N {export declare let [x]}", "namespace N {export declare let [x,y]}",
		"namespace N {export declare function f():void}", "namespace N {export declare class C{}}", "namespace N {export declare enum E{A}}", "namespace N {export declare namespace M{}}")
	for _, prefix := range []string{"/* @__NO_SIDE_EFFECTS__ */ ", "// #__NO_SIDE_EFFECTS__\n"} {
		for _, declaration := range []string{"const a = () => 1, b = () => 2", "const x = function() {}", "let f = () => 0", "function f() {}", "export default function() {}", "export const {x} = () => 1"} {
			emit(passInput{text: prefix + declaration, options: "D"})
		}
	}
	add("debugger;", "debugger\nfoo()", "function f(x = 1) { 'use strict'; return x }")
}
