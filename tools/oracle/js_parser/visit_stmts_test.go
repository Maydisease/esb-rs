// UPDATE_VISIT_STMTS=1 tools/run_oracle.sh js_parser regenerates this table.
// ORACLE_TRANSCRIPT_TABLE=visit_stmts ORACLE_TRANSCRIPT=N ORACLE_TRANSCRIPT_OUT=...
// writes the entire unhashed Go result for row N.
package js_parser

import (
	"bytes"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"reflect"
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
	if path == "" || path == os.DevNull || os.Getenv("VISIT_STMTS_CHILD") != "" || os.Getenv("ORACLE_CHILD") != "" || os.Getenv("ORACLE_OVERLAY") != "" {
		return
	}
	file := filepath.Join(filepath.Dir(path), "visit_stmts.tsv")
	var out bytes.Buffer
	line := 0
	emitResult := func(op, flags, src, result string) {
		line++
		h := fnv.New64a()
		h.Write([]byte(result))
		fmt.Fprintf(&out, "%s\t%s\t%x\t%016x", op, flags, src, h.Sum64())
		if line <= 200 && len(result) < 6000 {
			fmt.Fprintf(&out, "\t%q", result)
		}
		out.WriteByte('\n')
		if os.Getenv("ORACLE_TRANSCRIPT_TABLE") == "visit_stmts" && os.Getenv("ORACLE_TRANSCRIPT") == strconv.Itoa(line) {
			if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(result), 0644); err != nil {
				panic(err)
			}
		}
	}
	emit := func(op, flags, src string) { emitResult(op, flags, src, visitStmtsTranscript(op, flags, src)) }
	visitStmtsCases(emit)
	visitStmtsMangleCases(emit)
	visitStmtsClassCases(emit)
	visitStmtsDispatchCases(emit)
	visitStmtsSubstituteCases(emit)
	visitStmtsHelperCases(emit)
	visitStmtsUpstreamCases(emit)
	visitStmtsBeforeTSClosures(emitResult)
	if os.Getenv("UPDATE_VISIT_STMTS") == "1" {
		if err := os.WriteFile(file, out.Bytes(), 0644); err != nil {
			panic(err)
		}
	} else if want, err := os.ReadFile(file); err != nil || !bytes.Equal(out.Bytes(), want) {
		panic("visit_stmts.tsv differs from Go; regenerate with UPDATE_VISIT_STMTS=1 tools/run_oracle.sh js_parser")
	}
}

func visitStmtsCases(emit func(string, string, string)) {
	for _, input := range []string{"", ";", "debugger", "let x", "var x=1", "var []=x", "var {x,y:[a,,b],...z}=o", "function f(){}", "class C{}", "return 1", "throw x", "break", "continue", "with(o){}", "switch(x){}", "import 'x'", "export {}", "'a'", "/*\xff*/var x"} {
		emit("trim", "", input)
	}
	for _, wrapper := range []string{"{%s}", "if(x){%s}else var z", "if(x);else{%s}", "while(x){%s}", "do{%s}while(0)", "for(;;){%s}", "for(var x=1;;){%s}", "for(x in y){%s}", "for(var a of b){%s}", "for(x of y){%s}", "a:{%s}", "try{%s}catch{}", "try{}catch(e){%s}", "try{}finally{%s}"} {
		for _, body := range []string{"", "let y", "x();var [y,z]=x;var a=1", "function f(){}"} {
			emit("trim", "", fmt.Sprintf(wrapper, body))
		}
	}
	for _, src := range []string{"x", "let x", "with(o){}", "let x; with (o) {let a}", "class X{}", "class X{static {class Y{}}}", "namespace N{export let x} namespace N{}", "enum N{ x } enum N { y }"} {
		emit("lookup", "t", src)
	}
}

func visitStmtsTranscript(op, flags, src string) (result string) {
	defer func() {
		if r := recover(); r != nil {
			panic(fmt.Sprintf("%s %s %q: %v", op, flags, src, r))
		}
	}()
	source := test.SourceForTest(src)
	source.Index = 37
	options := passOptions(passInput{text: src, options: flags})
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	p := newParser(log, source, js_lexer.NewLexer(log, source, options.ts), &options)
	p.fnOrArrowDataParse.await = allowExpr
	p.fnOrArrowDataParse.isTopLevel = true
	stmts := p.parseStmtsUpTo(js_lexer.TEndOfFile, parseStmtOpts{isModuleScope: true, allowDirectivePrologue: op != "primitive" && !strings.HasPrefix(op, "capture")})
	p.prepareForVisitPass()
	part := js_ast.Part{SymbolUses: make(map[ast.Ref]js_ast.SymbolUse)}
	p.currentPart = &part
	var b strings.Builder
	switch op {
	case "substitute":
		// Give the replacement and the target real symbol references without
		// folding any expression or losing optional-chain and assignment nodes.
		refs := map[string]ast.Ref{}
		for _, name := range []string{"x", "a", "b"} {
			refs[name] = p.findSymbol(logger.Loc{}, name).ref
		}
		bindVisitNames(p, reflect.ValueOf(stmts), refs)
		value := stmts[0].Data.(*js_ast.SLocal).Decls[0].ValueOrNil
		stmts = stmts[1:]
		fmt.Fprintf(&b, "substitute %t\n", p.substituteSingleUseSymbolInStmt(stmts[0], refs["x"], value))
	case "iife":
		e := stmts[0].Data.(*js_ast.SExpr)
		call := e.Value.Data.(*js_ast.ECall)
		if arrow, ok := call.Target.Data.(*js_ast.EArrow); ok {
			fmt.Fprintf(&b, "remove %t\n", p.iifeCanBeRemovedIfUnused(arrow.Args, arrow.Body))
		}
		value, ok := p.maybeInlineIIFE(e.Value.Loc, call)
		fmt.Fprintf(&b, "inline %t\n", ok)
		if ok {
			e.Value = value
		}
	case "primitive":
		e := stmts[0].Data.(*js_ast.SExpr)
		fmt.Fprintf(&b, "primitive %t %t\n", isUnsightlyPrimitive(e.Value.Data), isSafeForConstLocalPrefix(e.Value))
		e.Value = p.maybeTransposeIfExprChain(e.Value, func(x js_ast.Expr) js_ast.Expr { return p.keepExprSymbolName(x, "name日") })
	case "temp0", "temp1", "temp2":
		n := int(op[4] - '0')
		p.tempRefCount = 7
		for i, name := range []string{"self", "args", "tmp"} {
			ref := p.newSymbol(ast.SymbolOther, name)
			if i == 0 {
				p.fnOnlyDataVisit.thisCaptureRef = &ref
			} else if i == 1 {
				p.fnOnlyDataVisit.argumentsRef = &p.requireRef
				p.fnOnlyDataVisit.argumentsCaptureRef = &ref
			} else {
				p.topLevelTempRefsToDeclare = []tempRef{{ref: ref}}
			}
			for j := 0; j < n; j++ {
				p.recordUsage(ref)
			}
		}
		loc := logger.Loc{Start: 3}
		stmts = p.visitStmtsAndPrependTempRefs(stmts, prependTempRefsOpts{fnBodyLoc: &loc})
	case "bind-1", "bind0", "bind1", "bind2":
		n, _ := strconv.Atoi(op[4:])
		seen := map[string]logger.Range{"x": {Len: int32(n)}}
		for _, d := range stmts[0].Data.(*js_ast.SLocal).Decls {
			p.visitBinding(d.Binding, bindingOpts{duplicateArgCheck: seen})
		}
	case "lower-1", "lower0", "lower1", "lower2", "await-1", "await0", "await1", "await2":
		n, _ := strconv.Atoi(op[5:])
		stmts[0].Data.(*js_ast.SForOf).Await = logger.Range{Loc: logger.Loc{Start: 4}, Len: int32(n)}
		if strings.HasPrefix(op, "lower") {
			// Only compare the decision to dispatch to lowerForAwaitLoop.
			p.options.unsupportedJSFeatures |= compat.ForAwait
			stmts = p.visitStmts(stmts, stmtsNormal)
			_, lowered := stmts[0].Data.(*js_ast.STry)
			return fmt.Sprintf("lowerForAwaitLoop %t\n", lowered)
		}
		stmts = p.visitStmts(stmts, stmtsNormal)
	case "label":
		// Simulate the loop produced by lowerForAwaitLoop to exercise
		// placement of the label when there are zero, one or two statements.
		for _, child := range stmts[0].Data.(*js_ast.SLabel).Stmt.Data.(*js_ast.STry).Block.Stmts {
			child.Data.(*js_ast.SFor).IsLoweredForAwait = true
		}
		stmts = p.visitStmts(stmts, stmtsNormal)
	case "keep":
		p.options.keepNames = true
		stmts = p.visitStmts(stmts, stmtsNormal)
	case "drop":
		p.options.dropDebugger = true
		p.dropLabelsMap = map[string]struct{}{"DEV": {}}
		stmts = p.visitStmts(stmts, stmtsNormal)
	case "visit", "ts", "upstream":
		stmts = p.visitStmts(stmts, stmtsNormal)
	case "class":
		r := p.visitClass(stmts[0].Loc, &stmts[0].Data.(*js_ast.SClass).Class, ast.InvalidRef, "")
		fmt.Fprintf(&b, "class %d %d %t %t\n", r.innerClassNameRef.InnerIndex, r.superCtorRef.InnerIndex, r.canBeRemovedIfUnused, r.bodyScope == p.moduleScope.Children[0].Children[0])
	case "trim":
		for _, stmt := range stmts {
			fmt.Fprintf(&b, "keep=%t\n", shouldKeepStmtInDeadControlFlow(stmt))
		}
	case "lookup":
		for len(p.scopesInOrder) > 0 {
			order := p.scopesInOrder[0]
			p.pushScopeForVisitPass(order.scope.Kind, order.loc)
		}
		for _, name := range []string{"x", "x", "arguments", "z", "z", "\xff"} {
			r := p.findSymbol(logger.Loc{}, name)
			fmt.Fprintf(&b, "symbol %d %d %t\n", r.ref.InnerIndex, r.declareLoc.Start, r.isInsideWithScope)
		}
		for _, name := range []string{"outer", "inner", "z"} {
			r, loop, ok := p.findLabelSymbol(logger.Loc{}, name)
			fmt.Fprintf(&b, "label %d %t %t\n", r.InnerIndex, loop, ok)
		}
	default:
		if !strings.HasPrefix(op, "capture") {
			panic(op)
		}
		e := stmts[0].Data.(*js_ast.SExpr)
		if op[7] == 'A' {
			order := p.scopesInOrder[0]
			p.pushScopeForVisitPass(js_ast.ScopeFunctionArgs, order.loc)
		}
		mode := captureValueMode(op[8] - '0')
		n := int(op[9] - '0')
		value, wrap := p.captureValueWithPossibleSideEffects(logger.Loc{Start: 4}, n, p.visitExpr(e.Value), mode)
		var result js_ast.Expr
		for i := 0; i < n; i++ {
			result = js_ast.JoinWithComma(result, value())
		}
		e.Value = wrap(result)
	}
	fmt.Fprintf(&b, "state %d %t %t %t %t %t %d %d %d\n", len(p.scopesInOrder), p.isControlFlowDead, p.hasTopLevelReturn, p.isFileConsideredESM, p.isFileConsideredToHaveESMExports, part.IsLive, p.singleStmtDepth, p.tempRefCount, p.topLevelTempRefCount)
	fmt.Fprintf(&b, "try %d %d\n", p.fnOrArrowDataVisit.tryBodyCount, p.fnOrArrowDataVisit.tryCatchLoc.Start)
	for _, c := range p.tsUseCounts {
		fmt.Fprintf(&b, " %d", c)
	}
	b.WriteByte('\n')
	for _, v := range p.relocatedTopLevelVars {
		fmt.Fprintf(&b, "reloc %d@%d\n", v.Ref.InnerIndex, v.Loc.Start)
	}
	part.Stmts = stmts
	tree := js_ast.AST{ModuleScope: p.moduleScope, Parts: []js_ast.Part{part}, Symbols: p.symbols, ExprComments: p.exprComments, MangledProps: p.mangledProps, ReservedProps: p.reservedProps, ImportRecords: p.importRecords, TopLevelAwaitKeyword: p.topLevelAwaitKeyword, ExportKeyword: p.esmExportKeyword, LiveTopLevelAwaitKeyword: p.liveTopLevelAwaitKeyword, ConstValues: p.constValues, TSEnums: p.tsEnums}
	dump, invalid := DumpAST(&tree)
	if len(invalid) > 0 {
		panic(invalid)
	}
	b.WriteString(dump)
	for _, msg := range log.Done() {
		fmt.Fprintf(&b, "%d/%d:%s", msg.ID, msg.Kind, msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
		for _, data := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
			if l := data.Location; l != nil {
				fmt.Fprintf(&b, ":%d,%d,%d,%x,%x", l.Line, l.Column, l.Length, l.LineText, l.Suggestion)
			}
		}
		b.WriteByte(';')
	}
	return b.String()
}

// This only resolves identifier references for the isolated substitution
// tests. In particular, it doesn't visit or simplify the expression.
func bindVisitNames(p *parser, v reflect.Value, refs map[string]ast.Ref) {
	switch v.Kind() {
	case reflect.Interface, reflect.Pointer:
		if !v.IsNil() {
			if id, ok := v.Interface().(*js_ast.EIdentifier); ok {
				name := p.loadNameFromRef(id.Ref)
				ref, ok := refs[name]
				if !ok {
					panic(name)
				}
				id.Ref = ref
				return
			}
			bindVisitNames(p, v.Elem(), refs)
		}
	case reflect.Struct:
		for i := 0; i < v.NumField(); i++ {
			bindVisitNames(p, v.Field(i), refs)
		}
	case reflect.Slice:
		for i := 0; i < v.Len(); i++ {
			bindVisitNames(p, v.Index(i), refs)
		}
	}
}

func visitStmtsHelperCases(emit func(string, string, string)) {
	for i := -1; i <= 2; i++ {
		emit(fmt.Sprintf("bind%d", i), "", "var x=0")
		emit(fmt.Sprintf("await%d", i), "f", "for (x of y);")
		emit(fmt.Sprintf("lower%d", i), "f", "for (x of y);")
	}
	for i := 0; i <= 2; i++ {
		emit("label", "", "x:try{"+strings.Repeat("for(;;);", i)+"}finally{}")
	}
	for _, src := range []string{"function f(x,x=1){}", "function f([x],x){}", "function f({y:x},x){}", "'use strict';function f(x,x){}", "'use strict';function f(x,y,x){}", "'use strict';var eval;", "var {a:x=1,b:[y=2,,...z],...rest}=obj", "if(false){var x=1;var y;var z=2}", "if(false){var x=1;var y;}", "if(false){var x=1}", "if(false){var []=a;var {}=b;}", "if(false){var [{x=1},,[y],...z]=q;var a}"} {
		emit("visit", "m", src)
	}
	for _, src := range []string{"function f(){}", "export default function(){}", "export default function f(){}", "{function f(){}}", "class Foo{}", "class Foo {static name;}"} {
		emit("keep", "", src)
	}
	for _, src := range []string{"debugger", "DEV:x()", "DEV:{x(); var a=1}", "OTHER: x()", "DEV:for(;;)break DEV"} {
		emit("drop", "m", src)
	}
	for _, stmt := range []string{"a+b", "a?b:0", "({})", "({a:1})", "({a:1,b:2})", "[]", "[a,b]", "a()", "a(0)", "a(0,1)", "a.b", "a[b]", "a||b"} {
		emit("substitute", "", "var x=1; "+stmt)
	}

	for _, f := range []string{"()=>{}", "()=>1", "()=>{return}", "()=>{return 123}", "()=>{0}", "()=>{0;1}", "()=>{throw 0}", "()=>{debugger}", "async()=>1", "(a)=>1", "(a,b)=>1", "(a=1)=>1", "(a=new (class {}))=>1", "([a])=>1", "({a})=>1", "()=>{(function(){})()}", "function(){}"} {
		for _, args := range []string{"", "0", "1,2"} {
			for _, prefix := range []string{"", "/* @__PURE__ */ "} {
				emit("iife", "", prefix+"("+f+")("+args+")")
			}
		}
	}
	for _, value := range []string{"1", "1e400", "null", "true", "false", "1n", "''", "'\\ud800'", "/x/", "{}", "{x:0}", "[]", "[,,]", "[[[]]]", "[1]", "[[],'x']", "()=>0", "function(){}", "a?1:b?2:3", "a?b?1:2:c?3:4"} {
		emit("primitive", "", "("+value+")")
	}
	for _, src := range []string{"", "'hello'", "'use strict';x()", "/*!hi*/ 'a'; /*!c*/ y;", "x();y()"} {
		for i := 0; i <= 2; i++ {
			emit(fmt.Sprintf("temp%d", i), "", src)
		}
	}
	for _, v := range []string{"null", "this", "false", "1", "123n", "'x'", "x", "f()", "obj.x", "[1]"} {
		for _, scope := range []string{"M", "A"} {
			src := "(" + v + ");"
			if scope == "A" {
				src += "function f(){}"
			}
			for mode := 0; mode <= 1; mode++ {
				for count := 0; count <= 3; count++ {
					emit(fmt.Sprintf("capture%s%d%d", scope, mode, count), "", src)
				}
			}
		}
	}
}
