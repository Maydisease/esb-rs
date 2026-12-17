// UPDATE_PARSE_FULL=1 tools/run_oracle.sh js_parser regenerates these cases.
// ORACLE_TRANSCRIPT_TABLE=parse_full ORACLE_TRANSCRIPT=N ORACLE_TRANSCRIPT_OUT=...
// selects the full result of row N (or "all" for a hex-encoded line per case).
package js_parser

import (
	"bytes"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/runtime"
	"github.com/evanw/esbuild/internal/test"
)

func init() {
	path := os.Getenv("ORACLE_OUT")
	if path == "" || path == os.DevNull || os.Getenv("VISIT_STMTS_CHILD") != "" || os.Getenv("VISIT_EXPR_CHILD") != "" || os.Getenv("ORACLE_CHILD") != "" || os.Getenv("ORACLE_OVERLAY") != "" {
		return
	}
	parseFullBoundaries(filepath.Join(filepath.Dir(path), "parse_full_bounds.tsv"))
	file := filepath.Join(filepath.Dir(path), "parse_full.tsv")
	var out bytes.Buffer
	var inspect *os.File
	target := ""
	if os.Getenv("ORACLE_TRANSCRIPT_TABLE") == "parse_full" {
		target = os.Getenv("ORACLE_TRANSCRIPT")
		var err error
		inspect, err = os.Create(os.Getenv("ORACLE_TRANSCRIPT_OUT"))
		if err != nil {
			panic(err)
		}
		defer inspect.Close()
	}
	line := 0
	emit := func(op, flags, src string) {
		line++
		result := parseFullTranscript(op, flags, src)
		h := fnv.New64a()
		h.Write([]byte(result))
		fmt.Fprintf(&out, "%s\t%s\t%x\t%016x", op, flags, src, h.Sum64())
		if op == "runtime" {
			// The isolated parser worktree can always run the first pass.
			// Also save the full comparison above for the combined lowering build.
			first := fnv.New64a()
			first.Write([]byte(passTranscript(passInput{text: runtime.Source(0).Contents})))
			fmt.Fprintf(&out, "\t%016x", first.Sum64())
		} else if line <= 160 && len(result) < 5500 {
			fmt.Fprintf(&out, "\t%q", result)
		}
		out.WriteByte('\n')
		if target == "all" {
			fmt.Fprintf(inspect, "%x\n", result)
		} else if target == strconv.Itoa(line) {
			fmt.Fprint(inspect, result)
		}
	}
	add := func(flags, src string) { emit("parse", flags, src) }
	for _, op := range []string{"lazy", "runtime-helper", "global", "dot", "glob"} {
		for _, s := range []string{"", "x", "12", "abc", "\xff@\x00!"} {
			emit(op, "", s)
		}
	}
	emit("runtime", "TI", "")
	parseFullEdges(add)
	parseFullTS(add)
	passCorpus(func(input passInput) {
		// This matrix targets ESNext. Decorator lowering, TypeScript class
		// lowering and arrow functions require the separate lowering passes.
		if input.unsupported == 0 && !strings.ContainsAny(input.options, "ae") && !strings.Contains(input.text, "=>") && !strings.Contains(input.text, "@") && !strings.Contains(input.text, "class") {
			emit("upstream", input.options, input.text)
		}
	})
	if os.Getenv("UPDATE_PARSE_FULL") == "1" {
		if err := os.WriteFile(file, out.Bytes(), 0644); err != nil {
			panic(err)
		}
	} else if want, err := os.ReadFile(file); err != nil || !bytes.Equal(out.Bytes(), want) {
		panic("parse_full.tsv differs from Go; regenerate with UPDATE_PARSE_FULL=1 tools/run_oracle.sh js_parser")
	}
}

func parseFullTranscript(op, flags, src string) string {
	source := test.SourceForTest(src)
	source.Index = 37
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	if strings.Contains(flags, "N") {
		source.KeyPath.Text = "node_modules/pkg/test.js"
	}
	base := strings.Map(func(c rune) rune {
		if strings.ContainsRune("TIPEAFJYCML", c) {
			return -1
		}
		return c
	}, flags)
	options := passOptions(passInput{options: base})
	for _, flag := range flags {
		switch flag {
		case 'T':
			options.treeShaking = true
		case 'I':
			options.minifyIdentifiers = true
		case 'P':
			options.ts.Config.ImportsNotUsedAsValues = config.TSImportsNotUsedAsValues_Preserve
		case 'E':
			options.ts.Config.ImportsNotUsedAsValues = config.TSImportsNotUsedAsValues_Error
		case 'A':
			options.unsupportedJSFeatures = compat.Arrow | compat.LogicalAssignment
		case 'F':
			options.defines = &visitDefines
		case 'Y':
			options = OptionsForYarnPnP()
		case 'C':
			options.moduleTypeData.Type = js_ast.ModuleCommonJS_CJS
		case 'M':
			options.moduleTypeData.Type = js_ast.ModuleESM_MJS
		case 'L':
			options.mode = config.ModeConvertFormat
		case 'J':
			injected := test.SourceForTest("foo bar")
			injected.Index = 55
			injected.KeyPath.Text = "inject.js"
			options.injectedFiles = []config.InjectedFile{
				{Source: injected, DefineName: "defined"},
				{Source: injected, Exports: []config.InjectableExport{{Alias: "foo"}, {Alias: "bar.baz", Loc: logger.Loc{Start: 4}}, {Alias: "bad-name"}, {Alias: "x."}}},
				{Source: injected, IsCopyLoader: true, Exports: []config.InjectableExport{{Alias: "other"}}},
			}
		}
	}
	var tree js_ast.AST
	ok := true
	switch op {
	case "runtime":
		source = runtime.Source(0)
		tree, ok = Parse(log, source, options)
		if !ok || log.HasErrors() {
			panic("runtime failed to parse")
		}
	case "glob":
		var records []ast.ImportRecord
		for i := 0; i < len(src); i++ {
			records = append(records, ast.ImportRecord{Kind: ast.ImportDynamic, Path: logger.Path{Text: fmt.Sprintf("./x%d.js", i)}})
		}
		tree = GlobResolveAST(log, source, records, &js_ast.EObject{IsSingleLine: len(src) == 1}, "glob_test")
	case "parse", "upstream":
		tree, ok = Parse(log, source, options)
	default:
		var helper *HelperCall
		switch op {
		case "runtime-helper":
			helper = &HelperCall{Runtime: "__toBinary"}
		case "global":
			helper = &HelperCall{Global: []string{"atob"}}
		case "dot":
			helper = &HelperCall{Global: []string{"Uint8Array", "from", "call"}}
		}
		tree = LazyExportAST(log, source, options, js_ast.Expr{Loc: logger.Loc{Start: int32(len(src))}, Data: &js_ast.ENumber{Value: float64(len(src))}}, helper)
	}
	dump, bad := DumpAST(&tree)
	if len(bad) > 0 {
		panic(fmt.Sprintf("%s %q invalid dump %v", flags, src, bad))
	}
	var b strings.Builder
	fmt.Fprintf(&b, "%t\n%s", ok, dump)
	for _, msg := range log.Done() {
		fmt.Fprintf(&b, "%d/%d/%x:%s", msg.ID, msg.Kind, msg.PluginName, msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
		for _, d := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
			fmt.Fprintf(&b, "|%t,%t,%x", d.DisableMaximumWidth, d.UserDetail != nil, d.Text)
			if l := d.Location; l != nil {
				fmt.Fprintf(&b, ":%d,%d,%d,%x,%x,%x,%x,%x", l.Line, l.Column, l.Length, l.File.Abs, l.File.Rel, l.Namespace, l.LineText, l.Suggestion)
			}
		}
		b.WriteByte(';')
	}
	return b.String()
}

func parseFullEdges(add func(string, string)) {
	for _, flags := range []string{"", "T", "B", "BT", "BfTI", "BcT", "Li", "Lf", "m", "mBTIq", "C", "M", "S", "F", "FBTm", "JBTI", "JtBTI", "N", "NfB", "tB", "tBT", "tBTm"} {
		for _, src := range []string{
			"",
			";",
			"a",
			"x()",
			"x(a)",
			"x(a,b)",
			"x(...a)",
			"/*\xff*/var y",
			"\xff",
			"'\\ud800'",
			"#!x\n'use strict';'use strict';x()",
			"/*! a */'b';/*! c */'d';'b';e()",
			"'\\1';'use strict'",
			"'use strict';'\\01'",
			"'use strict';with(x)y",
			"<!-- x\nexport {}",
			"import 'a'",
			"import {} from 'x'",
			"export {}",
			"export {missing}",
			"export * from 'x'",
			"export * as ns from 'x'",
			"export {x,y as z} from 'x'",
			"export default function f(a){return arguments[0]}",
			"export const x=1,y=2; export {x}",
			"export default 1;export default 2",
			"var x;var x;if(foo){var y=1}",
			"function f(a,a){'use strict';return a}",
			"function f(a,b=1){'use strict';return arguments}",
			"function f(){var a; label:for(;;){let b;break label}}",
			"var exports;module.exports.a=1;exports.b=2",
			"let module;const exports=1;function require(){}",
			"module.exports=require('foo')",
			"return",
			"require",
			"require.resolve('a')",
			"if(false) require('a')",
			"import.meta",
			"await import('x')",
			"if(false)await foo()",
			"import('a')",
			"import(x)",
			"import('./dir/' + x + '.js')",
			"require('./'+x)",
			"require('./'+fn())",
			"import(`./a/${x}/${y}.js`)",
			"import(`./x-${n}.js`)",
			"import(`./${x}\\u002ejs`)",
			"import(`x${x}`)",
			"import('./'+x);import('./'+y);require('./'+z)",
			"import('./'+x,{with:{type:'json'}});import('./'+y,{with:{type:'json'}});import('./'+z,{with:{type:'css'}})",
			"import d from 'x' with {type:'json'};d()",
			"import {x} from 'x' with {type:'json'};x()",
			"export {x} from 'x' with {type:'json'}",
			"import * as ns from 'x';ns.z;ns.a;ns.b;ns.z",
			"import * as ns from 'x'; ns();ns();new ns;new ns()",
			"import * as ns from 'x';ns.x=1;delete ns.x",
			"import * as ns from 'x';use(ns)",
			"import x from 'x';x=1",
			"import {ab} from 'x';ab++",
			"import {_} from 'x';_++",
			"import {a1} from 'x';a1++",
			"import * as ns from 'x'; use(ns[''], ns['a'], ns['a-b'])",
			"import * as ns from 'x';ns['x']=1",
			"import * as ns from 'x';ns['z-z']=1",
			"import {x} from 'x' assert {type:'json'};x()",
			"export {x} from 'x' assert {type:'json'}",
			"import d from 'x' assert {type:'json'};d()",
			"import * as ns from 'x' assert {type:'json'};ns.invalid",
			"import * as X from 'x'; use(X.a, X.b, X)",
			"import('./'+x,{with:{a:'b'}});import('./'+z,{with:{b:'b'}})",
			"import('./'+x);import('./'+z,{with:{type:'json'}});import('./'+y)",
			"import('./'+x,{with:{a:'b'}});import('./'+z,{with:{a:'b',b:'c'}})",
			"import('../'+x);import('./'+x+x);import('./'+(x+y))",
			"import('./'+x+'.js');import('./'+x+'.css')",
			"import('./'+x,{assert:{type:'json'}});import('./'+y,{with:{type:'json'}})",
			"import.source('./'+x);import.defer('./'+y)",
			"import('./'+x+('a'+'b'))",
			"import('./a-'+x)",
			"require('./a-'+x+y+'.js')",
			"require('./'+x.y)",
			"require('./'+x())",
			"require('./'+tag`abc`)",
			"if(x){var y=1}; var y; if(z){var y}",
			"let x;export {x};export {x};export {x as y}",
			"'\\000';export {}",
			"'x';/*! hello */'y';/*! z */x();'a'",
			"#!/bin/node\n'use strict';\n//# sourceMappingURL=main.map",
			"import * as ns from 'x';ns(); ns(); new ns();",
			"import {é} from 'x';é=0",
			"import {x} from 'a';export {x}",
			"import d,{a,b,c} from 'x';use(c,a)",
			"var a=1;eval('a')",
			"with(o){foo=bar}",
			"const x=1;use(x)",
			"const a=1,b=a+2;use(b)",
			"FLAG && ENV.DEBUG; DROP.x(); import.meta.env",
			"foo;bar.baz;other",
			"let foo;bar.baz=foo",
			"obj.a_=obj.b_;obj.keep_",
			"x()\n//# sourceMappingURL=abc.map",
			"new Date();new Map();new Set();new WeakSet();new WeakMap()",
		} {
			add(flags, src)
		}
	}
	for _, flags := range []string{"j", "jr", "jrd", "jrB", "jrBf", "tjrBf", "jrmBTI", "jrp", "jrk", "jro", "tj"} {
		for _, src := range []string{
			"<div/>",
			"<><X/><a>text</a></>",
			"<div {...a} key='b'/>",
			"<X key='k' {...p}/>",
			"import * as X from 'x';<X/>",
			"/** @jsx h */ <Foo/>",
			"/** @jsxFrag null */ <>x</>",
			"/** @jsxRuntime automatic */ <Foo/>",
			"/** @jsxRuntime classic */ <Foo/>",
			"/** @jsxRuntime other */ <Foo/>",
			"/** @jsxImportSource preact */ <><b/></>",
			"/** @jsx 1 */ <Foo/>",
			"/** @jsxFrag x+y */ <>x</>",
			"function f(a,a){return <a/>}",
		} {
			add(flags, src)
		}
	}
	for _, name := range []string{"Date", "Map", "Set", "WeakMap", "WeakSet", "Other"} {
		for _, args := range []string{"", "null", "undefined", "[]", "[x]", "[[]]", "[[],[]]", "[[],x]", "0", "false", "true", "'a'", "x", "x,y", "...x"} {
			add("mBT", "new "+name+"("+args+")")
		}
	}
	for _, src := range []string{"function f(){return arguments[0]}", "function f(a,a){}", "function f(a,a=1){}", "function f(a,...a){}", "function f(a,a){'use strict'}", "function f({a},a){}", "function f(a=1){'use strict'}", "async function f(){await 0}", "function* f(){yield arguments}", "class X{m(a){return a}}"} {
		add("I", src)
	}
	for _, src := range []string{
		"hydrateRuntimeState()",
		"hydrateRuntimeState({a:1})",
		"hydrateRuntimeState({x:1},y)",
		"hydrateRuntimeState(JSON.parse('{}'))",
		"hydrateRuntimeState(JSON.parse('{\"a\":[1,2,{\"b\":3}]}'))",
		"const s='{\"a\":[\"x\"]}';hydrateRuntimeState(JSON.parse(s))",
		"hydrateRuntimeState(JSON.parse('bad'))",
		"hydrateRuntimeState(JSON.parse(x))",
	} {
		add("Y", src)
	}
}

// Synthesized nodes don't always carry real positions. In particular an
// absent close parenthesis and one at byte zero use the same sentinel.
func parseFullBoundaries(file string) {
	var out bytes.Buffer
	for _, item := range []struct {
		op, src string
		offsets []int32
	}{
		{"constant", "'./x'", []int32{0}},
		{"call", "'./'+fn()", []int32{-1, 0, 1, 8}},
		{"tail", "12345678\x60", []int32{7, 8, 9, 10}},
		{"tail", "12345678\\\x60", []int32{8, 9, 10, 11}},
		{"star", "* as ns", []int32{5}},
		{"star", "*ns", []int32{1}},
		{"star", "as *ns", []int32{4}},
		{"star", "as ns", []int32{3}},
		{"star", "*as ns", []int32{4}},
	} {
		for _, start := range item.offsets {
			source := test.SourceForTest(item.src)
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			options := passOptions(passInput{options: "f"})
			p := newParser(log, source, js_lexer.Lexer{}, &options)
			var expr js_ast.Expr
			loc := logger.Loc{Start: start}
			switch item.op {
			case "call":
				expr.Data = &js_ast.EBinary{Op: js_ast.BinOpAdd, Left: js_ast.Expr{Data: &js_ast.EString{Value: []uint16{'.', '/'}}}, Right: js_ast.Expr{Data: &js_ast.ECall{CloseParenLoc: loc}}}
			case "tail":
				expr.Data = &js_ast.ETemplate{Parts: []js_ast.TemplatePart{{TailLoc: loc}}}
			case "constant":
				p.prepareForVisitPass()
				p.currentPart = &js_ast.Part{SymbolUses: make(map[ast.Ref]js_ast.SymbolUse)}
				expr.Data = &js_ast.EString{Value: []uint16{'.', '/', 'x'}}
				result := p.handleGlobPattern(expr, ast.ImportRequire, ast.EvaluationPhase, "globRequire", nil)
				isGlob := 0
				if result.Data != nil {
					isGlob = 1
				}
				fmt.Fprintf(&out, "%s\t%s\t%d\t%d\n", item.op, item.src, start, isGlob)
				continue
			case "star":
				p.prepareForVisitPass()
				ref := p.newSymbol(ast.SymbolImport, "ns")
				p.moduleScope.Members["ns"] = js_ast.ScopeMember{Ref: ref, Loc: loc}
				p.importItemsForNamespace = map[ast.Ref]namespaceImportItems{ref: {entries: make(map[string]ast.LocRef)}}
				p.warnAboutImportNamespaceCall(js_ast.Expr{Loc: loc, Data: &js_ast.EIdentifier{Ref: ref}}, exprKindCall)
				fmt.Fprintf(&out, "%s\t%s\t%d\t%d\n", item.op, item.src, start, len(log.Done()[0].Notes))
				continue
			}
			_, r := p.globPatternFromExpr(expr)
			fmt.Fprintf(&out, "%s\t%s\t%d\t%d\n", item.op, item.src, start, r.Len)
		}
	}
	if os.Getenv("UPDATE_PARSE_FULL") == "1" {
		if err := os.WriteFile(file, out.Bytes(), 0644); err != nil {
			panic(err)
		}
	} else if want, err := os.ReadFile(file); err != nil || !bytes.Equal(out.Bytes(), want) {
		panic("parse_full_bounds.tsv differs from Go")
	}
}
