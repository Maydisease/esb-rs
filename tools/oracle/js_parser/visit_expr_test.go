// Regenerate with UPDATE_VISIT_EXPR=1 tools/run_oracle.sh js_parser.
// ORACLE_TRANSCRIPT_TABLE=visit_expr ORACLE_TRANSCRIPT=N and VISIT_TRANSCRIPT_OUT
// select the full transcript for row N.
package js_parser

import (
	"bytes"
	"encoding/json"
	"fmt"
	"hash/fnv"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

const (
	visitStrict = 1 << (18 + iota)
	visitESM
	visitBundle
	visitQuiet
	visitDefine
	visitFold
	visitAssign
	visitNested
	visitInject
)

type visitSeam string

var visitDefines = config.ProcessDefines([]config.DefineData{
	{KeyParts: []string{"FLAG"}, DefineExpr: &config.DefineExpr{Constant: &js_ast.EBoolean{Value: true}}},
	{KeyParts: []string{"ENV", "DEBUG"}, DefineExpr: &config.DefineExpr{Constant: &js_ast.EBoolean{Value: false}}},
	{KeyParts: []string{"this"}, DefineExpr: &config.DefineExpr{Constant: &js_ast.EString{Value: helpers.StringToUTF16("defined")}}},
	{KeyParts: []string{"import", "meta", "env"}, DefineExpr: &config.DefineExpr{Constant: &js_ast.ENumber{Value: 123}}},
	{KeyParts: []string{"DROP"}, Flags: config.MethodCallsMustBeReplacedWithUndefined},
})

func visitTranscript(mode string, flags int, text string) (result string) {
	if mode == "script" {
		return fmt.Sprint(containsClosingScriptTag(text))
	}
	source := test.SourceForTest(text)
	source.Index = 37
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	var b strings.Builder
	var p *parser
	var x js_ast.Expr
	var out exprOut
	defer func() {
		if r := recover(); r != nil {
			switch v := r.(type) {
			case visitSeam:
				result = "!" + string(v)
				return
			case js_lexer.LexerPanic:
				b.WriteString("error")
			default:
				panic(fmt.Sprintf("%s flags=%d input=%q: %v", mode, flags, text, r))
			}
		}
		if p != nil && p.currentPart != nil {
			fmt.Fprintf(&b, "|%t,%t,%t,%t,%t|%t,%t,%t,%t,%t|", out.thisArgFunc != nil, out.thisArgWrapFunc != nil, out.childContainsOptionalChain, out.callMustBeReplacedWithUndefined, out.methodCallMustBeReplacedWithUndefined, p.fnOnlyDataVisit.hasThisUsage, p.messageAboutThisIsUndefined, p.isControlFlowDead, p.fnOrArrowDataVisit.isOutsideFnOrArrow, p.fnOnlyDataVisit.silenceMessageAboutThisBeingUndefined)
			for _, n := range p.tsUseCounts {
				fmt.Fprintf(&b, "t%d,", n)
			}
			part := p.currentPart
			if mode == "deep" {
				visitDeep(&b, x)
			} else if x.Data != nil {
				part.Stmts = []js_ast.Stmt{{Data: &js_ast.SExpr{Value: x}}}
			}
			tree := js_ast.AST{ModuleScope: p.moduleScope, Symbols: p.symbols, Parts: []js_ast.Part{*part}, ExprComments: p.exprComments, MangledProps: p.mangledProps, ReservedProps: p.reservedProps, ImportRecords: p.importRecords, TopLevelAwaitKeyword: p.topLevelAwaitKeyword}
			dump, invalid := DumpAST(&tree)
			if len(invalid) > 0 {
				panic(fmt.Sprintf("invalid dump %q", invalid))
			}
			b.WriteString(dump)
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
	p = exprParser(log, source, flags)
	if mode != "regex" && mode != "define" {
		x = p.parseExpr(js_ast.LLowest)
	}
	p.moduleScope = p.currentScope
	p.scopesInOrder = p.scopesInOrder[1:]
	p.fnOrArrowDataVisit.isOutsideFnOrArrow = true
	p.fnOnlyDataVisit.isThisNested = flags&visitNested != 0
	p.suppressWarningsAboutWeirdCode = flags&visitQuiet != 0
	p.shouldFoldTypeScriptConstantExpressions = flags&visitFold != 0
	p.currentPart = &js_ast.Part{SymbolUses: make(map[ast.Ref]js_ast.SymbolUse)}
	if flags&visitStrict != 0 {
		p.currentScope.StrictMode = js_ast.ExplicitStrictMode
	}
	if flags&visitESM != 0 {
		p.isFileConsideredESM = true
		p.isFileConsideredToHaveESMExports = true
		p.esmExportKeyword = logger.Range{Len: 1}
	}
	if flags&visitBundle != 0 {
		p.options.mode = config.ModeBundle
		p.exportsRef = p.newSymbol(ast.SymbolHoisted, "exports")
	}
	if flags&visitDefine != 0 {
		p.options.defines = &visitDefines
	}
	if flags&visitInject != 0 {
		r := p.newSymbol(ast.SymbolInjected, "injected.foo")
		p.injectedDefineSymbols = []ast.Ref{r}
		p.injectedDotNames = map[string][]injectedDotName{"foo": {{parts: []string{"injected", "foo"}}}}
		p.injectedSymbolSources = map[ast.Ref]injectedSymbolSource{r: {source: test.SourceForTest("injected.foo")}}
	}
	in := exprIn{}
	if flags&visitAssign != 0 {
		in.assignTarget = js_ast.AssignTargetReplace
	}
	switch mode {
	case "match":
		parts := []string{}
		if flags != 0 {
			parts = strings.Split([]string{"", "x", "a.x", "b.a.x"}[flags], ".")
		}
		fmt.Fprint(&b, p.isDotOrIndexDefineMatch(x, parts))
	case "commonjs", "try":
		// Declare the CommonJS globals that prepareForVisitPass normally creates.
		p.requireRef = p.newSymbol(ast.SymbolUnbound, "require")
		p.moduleRef = p.newSymbol(ast.SymbolHoisted, "module")
		for name, ref := range map[string]ast.Ref{"require": p.requireRef, "exports": p.exportsRef, "module": p.moduleRef} {
			p.moduleScope.Members[name] = js_ast.ScopeMember{Ref: ref, Loc: logger.Loc{Start: -1}}
		}
		if mode == "try" {
			p.fnOrArrowDataVisit.tryBodyCount = 1
			p.fnOrArrowDataVisit.tryCatchLoc = logger.Loc{Start: 2}
		}
		x, out = p.visitExprInOut(x, in)
	case "jsx-dev":
		p.options.jsx.Development = true
		x, out = p.visitExprInOut(x, in)
	case "arrow-test":
		// Only the expression returned by the arrow, without visiting statements.
		e := x.Data.(*js_ast.EArrow)
		x = e.Body.Block.Stmts[0].Data.(*js_ast.SReturn).ValueOrNil
		p.suspiciousLogicalOperatorInsideArrow = x.Data
		x, out = p.visitExprInOut(x, in)
	case "bound":
		for _, item := range []struct {
			name string
			kind ast.SymbolKind
		}{{"C", ast.SymbolConst}, {"I", ast.SymbolInjected}, {"K", ast.SymbolClassInComputedPropertyKey}, {"ENV", ast.SymbolOther}} {
			ref := p.newSymbol(item.kind, item.name)
			p.moduleScope.Members[item.name] = js_ast.ScopeMember{Ref: ref}
			if item.name == "I" {
				p.injectedSymbolSources = map[ast.Ref]injectedSymbolSource{ref: {source: test.SourceForTest("I")}}
			}
		}
		x, out = p.visitExprInOut(x, in)
	case "rewrite":
		x = visitRewrite(p, x, flags)
	case "regex":
		pattern, f, ok := p.isUnsupportedRegularExpression(logger.Loc{}, text)
		fmt.Fprintf(&b, "%x/%x/%t", pattern, f, ok)
	case "define":
		d := config.DefineExpr{}
		if text != "" {
			d.Parts = strings.Split(text, ".")
		}
		if text == "$injected" {
			d.InjectedDefineIndex = ast.MakeIndex32(0)
		}
		x = p.instantiateDefineExpr(logger.Loc{}, d, identifierOpts{matchAgainstDefines: true, assignTarget: in.assignTarget})
	case "args":
		e := x.Data.(*js_ast.EFunction)
		p.visitArgs(e.Fn.Args, visitArgsOpts{body: e.Fn.Body.Block.Stmts, hasRestArg: e.Fn.HasRestArg, isUniqueFormalParameters: flags&visitAssign != 0})
	case "target":
		fmt.Fprint(&b, p.isValidAssignmentTarget(x))
	case "case":
		x = p.visitExpr(x)
		fmt.Fprint(&b, p.warnAboutEqualityCheck("case", x, logger.Loc{}))
	case "typeof":
		e := x.Data.(*js_ast.EBinary)
		p.warnAboutTypeofAndString(e.Left, e.Right, onlyCheckOriginalOrder)
	default:
		x, out = p.visitExprInOut(x, in)
	}
	return
}

func visitDeep(b *strings.Builder, x js_ast.Expr) {
	stack := []js_ast.Expr{x}
	for len(stack) > 0 {
		x = stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		fmt.Fprintf(b, "@%d", x.Loc.Start)
		switch e := x.Data.(type) {
		case *js_ast.EBinary:
			fmt.Fprintf(b, "b%d.%t", e.Op, e.IsParenthesized)
			stack = append(stack, e.Right, e.Left)
		case *js_ast.EUnary:
			fmt.Fprintf(b, "u%d.%t.%t", e.Op, e.WasOriginallyTypeofIdentifier, e.WasOriginallyDeleteOfIdentifierOrPropertyAccess)
			stack = append(stack, e.Value)
		case *js_ast.ECall:
			fmt.Fprintf(b, "c%d.%d.%d.%t.%t.%d", e.Kind, e.OptionalChain, e.CloseParenLoc.Start, e.CanBeUnwrappedIfUnused, e.IsMultiLine, len(e.Args))
			stack = append(stack, e.Target)
		case *js_ast.EDot:
			fmt.Fprintf(b, "d%x.%d.%d.%t.%t.%t", e.Name, e.NameLoc.Start, e.OptionalChain, e.CanBeRemovedIfUnused, e.CallCanBeUnwrappedIfUnused, e.IsSymbolInstance)
			stack = append(stack, e.Target)
		case *js_ast.EIdentifier:
			fmt.Fprintf(b, "i%d.%d.%t.%t.%t", e.Ref.SourceIndex, e.Ref.InnerIndex, e.MustKeepDueToWithStmt, e.CanBeRemovedIfUnused, e.CallCanBeUnwrappedIfUnused)
		default:
			panic(fmt.Sprintf("unexpected deep node %T", e))
		}
	}
}

// Run the real visitor. Only intercept calls that cross an unfinished
// dependency, at the callee's entry (not by guessing from the source text).
// The overlay is temporary and never changes a file in the Go checkout.
func init() {
	if child := os.Getenv("VISIT_EXPR_CHILD"); child != "" {
		writeVisitOracle(child)
		os.Exit(0)
	}
	path := os.Getenv("ORACLE_OUT")
	if path == "" || path == os.DevNull {
		return
	}
	dir, err := os.MkdirTemp("", "visit-expr-")
	if err != nil {
		panic(err)
	}
	defer os.RemoveAll(dir)
	cwd, err := os.Getwd()
	if err != nil {
		panic(err)
	}
	replace := map[string]string{}
	for file, methods := range map[string][]string{
		"js_parser.go":             {"visitFn", "visitClass", "visitStmtsAndPrependTempRefs", "captureValueWithPossibleSideEffects", "handleGlobPattern"},
		"js_parser_lower.go":       {"captureThis", "captureArguments", "lowerParenthesizedOptionalChain", "lowerTemplateLiteral", "lowerNullishCoalescing", "lowerExponentiationAssignmentOperator"},
		"js_parser_lower_class.go": {"lowerPrivateGet", "lowerPrivateSet", "lowerSuperPropertyGet", "lowerPrivateBrandCheck"},
	} {
		raw, err := os.ReadFile(file)
		if err != nil {
			panic(err)
		}
		s := string(raw)
		if file == "js_parser_lower.go" {
			for _, spec := range [][2]string{{"lowerLogicalAssignmentOperator", "compat.LogicalAssignment"}, {"lowerNullishCoalescingAssignmentOperator", "compat.LogicalAssignment"}, {"maybeLowerAwait", "compat.AsyncAwait"}, {"lowerAssign", "compat.ObjectRestSpread"}} {
				i := strings.Index(s, "func (p *parser) "+spec[0]+"(")
				j := i + strings.Index(s[i:], " {\n") + 3
				s = s[:j] + "if p.options.unsupportedJSFeatures.Has(" + spec[1] + "){panic(visitSeam(" + strconv.Quote(spec[0]) + "))}\n" + s[j:]
			}
			s = strings.Replace(s, "if !needsLowering {\n\t\treturn js_ast.Expr{Loc: loc, Data: e}", "if needsLowering { panic(visitSeam(\"lowerObjectSpread\")) }; if !needsLowering {\n\t\treturn js_ast.Expr{Loc: loc, Data: e}", 1)
			s = strings.Replace(s, "// Step 2: Figure out if we need to capture", "panic(visitSeam(\"lowerOptionalChain\"))\n // Step 2: Figure out if we need to capture", 1)
		}
		for _, method := range methods {
			i := strings.Index(s, "func (p *parser) "+method+"(")
			if i < 0 {
				panic("missing seam " + method)
			}
			j := i + strings.Index(s[i:], " {\n") + 3
			cond := ""
			if method == "handleGlobPattern" {
				cond = "switch e := expr.Data.(type){case *js_ast.ETemplate: if e.TagOrNil.Data == nil {panic(visitSeam(\"handleGlobPattern\"))}; case *js_ast.EBinary: if e.Op == js_ast.BinOpAdd {panic(visitSeam(\"handleGlobPattern\"))}}\n"
			}
			if cond == "" {
				cond = "panic(visitSeam(" + strconv.Quote(method) + "))\n"
			}
			s = s[:j] + cond + s[j:]
		}
		dst := filepath.Join(dir, file)
		if err := os.WriteFile(dst, []byte(s), 0600); err != nil {
			panic(err)
		}
		replace[filepath.Join(cwd, file)] = dst
	}
	overlay, err := json.Marshal(map[string]interface{}{"Replace": replace})
	if err != nil {
		panic(err)
	}
	f := filepath.Join(dir, "overlay.json")
	if err := os.WriteFile(f, overlay, 0600); err != nil {
		panic(err)
	}
	generated := filepath.Join(dir, "visit_expr.tsv")
	cmd := exec.Command("go", "test", "-vet=off", "-overlay", f, "-count=1", "-run", "^$", ".")
	cmd.Env = append(os.Environ(), "ORACLE_OUT="+os.DevNull, "VISIT_EXPR_CHILD="+generated)
	if output, err := cmd.CombinedOutput(); err != nil {
		fmt.Fprintf(os.Stderr, "visit overlay: %v\n%s", err, output)
		panic(err)
	}
	got, err := os.ReadFile(generated)
	if err != nil {
		panic(err)
	}
	golden := filepath.Join(filepath.Dir(path), "visit_expr.tsv")
	if os.Getenv("UPDATE_VISIT_EXPR") == "1" {
		if err := os.WriteFile(golden, got, 0644); err != nil {
			panic(err)
		}
	} else if want, err := os.ReadFile(golden); err != nil || !bytes.Equal(got, want) {
		panic("visit_expr.tsv differs from Go; regenerate with UPDATE_VISIT_EXPR=1 tools/run_oracle.sh js_parser")
	}
}

func writeVisitOracle(file string) {
	var b bytes.Buffer
	n := 0
	add := func(mode string, flags int, input string) {
		text := input
		if mode == "deep" {
			f := strings.Split(input, "|")
			d, _ := strconv.Atoi(f[0])
			text = strings.Repeat(f[1], d) + f[2] + strings.Repeat(f[3], d)
		}
		n++
		t := visitTranscript(mode, flags, text)
		if os.Getenv("ORACLE_TRANSCRIPT_TABLE") == "visit_expr" && os.Getenv("ORACLE_TRANSCRIPT") == strconv.Itoa(n) {
			if err := os.WriteFile(os.Getenv("VISIT_TRANSCRIPT_OUT"), []byte(t), 0644); err != nil {
				panic(err)
			}
		}
		if !strings.HasPrefix(t, "!") {
			h := fnv.New64a()
			h.Write([]byte(t))
			t = fmt.Sprintf("%016x", h.Sum64())
		}
		fmt.Fprintf(&b, "%s\t%d\t%x\t%s\n", mode, flags, input, t)
	}
	for _, s := range []string{"", "</", "</scrip", "</script", "</scripta", "</SCRipT>", "<//</script", "</scr\xffpt>", "</scripx</Script>"} {
		add("script", 0, s)
	}
	for _, s := range []string{"//", "/x/", "/x/gi", "/x/yg", "/x/u", "/x/s", "/x/d", "/x/v", "/x/w", "/x/é", "/x/\xff", "/x/mids", "/[/]/", "/[/", "/[/)]/", "/[\\]]/", "/\\/", "/(?!x)/", "/()()/", "/)/", "/())/", "/(/", "/(?</", "/(?<a>x)/", "/(?<=x)/", "/(?<!x)/", "/a(?<π>b)c/", "/\\p{L}/", "/\\p{L}/u", "/\\P{L}/u", "/\\P{/u", "/[\\p{L}]/u", "/\\(x\\)/", "/x/umq"} {
		for _, f := range []int{0, exprUnsupported} {
			add("regex", f, s)
		}
	}
	for _, s := range []string{"", "NaN", "Infinity", "null", "undefined", "this", "this.foo", "import", "import.meta", "import.meta.name", "X", "X.foo", "X.foo.bar_", "ENV.DEBUG", "injected.foo"} {
		for _, f := range []int{0, visitDefine | exprMangle, visitInject, visitInject | visitAssign} {
			add("define", f, s)
		}
	}
	add("define", visitInject, "$injected")
	for _, s := range []string{"(){}", "(a,a){}", "(a,a){'use strict'}", "(a,b=1){'use strict'}", "(...args){'use strict'}", "(a,a=2){}", "([a],{b:a}){}", "(a,{x:y=1},...rest){'a';'use strict'}", "(a=2){foo();'use strict'}"} {
		for _, f := range []int{0, visitStrict, visitAssign} {
			add("args", f, "function"+s)
		}
	}
	for _, s := range []string{"x", "eval", "arguments", "a.b", "a?.b", "a[b]", "a?.[b]", "[]", "([])", "{}", "({})", "0", "new.target", "this"} {
		for _, f := range []int{0, visitStrict} {
			add("target", f, s)
		}
	}
	for _, s := range []string{"-0", "NaN", "[]", "{}", "/re/", "1"} {
		add("case", 0, s)
	}
	for _, s := range []string{"typeof x=='null'", "'null'==typeof x", "typeof x=='unknown'"} {
		add("typeof", 0, s)
	}
	for _, s := range []string{"10001|x+|x|", "10001|x**|x|", "10001|x=|x|", "12000|!|x|", "12000|void |x|", "12000||x|()", "10001||x|().a"} {
		add("deep", 0, s)
	}
	visitRewriteCases(add)
	visitExprCases(add)
	for _, mode := range []string{"commonjs", "try"} {
		for _, f := range []int{visitBundle, visitBundle | exprMinify, visitBundle | exprIIFE, visitBundle | visitESM} {
			for _, x := range []string{"require", "require()", "require('a')", "require('a',b)", "require(x)", "require(...args)", "require(x?'a':'b')", "require.resolve('a')", "require.resolve(x)", "require.resolve(x?'a':'b')", "require.resolve()", "require.resolve('a',b)", "module.require('a')", "module['require'](x)", "false&&require('a')", "true||require.resolve('b')", "require?.('a')", "module.exports = 1", "exports.x = 2", "eval('x')", "await import('abc')", "import('x').then()", "import('x').then(a)", "import('x').then(a,b)", "import('x').then(a,b,c)", "import('x').catch(a)", "import('x').then(a).catch(b)", "import.meta"} {
				add(mode, f, x)
			}
		}
	}
	for _, prefix := range []string{"", " ", "/*\r\n*/", "/*\n*/", "/*\r*/", "/*\u2028*/", "/*\u2029*/", "/*\ufffe*/", "/*\uffff*/", "/*\U00010000*/"} {
		for _, x := range []string{"<X/>", "<X>{1}</X>", "<X>{1}{2}</X>", "<X>{...a}</X>", "<X><Y/>\r\n<Z/></X>", "<><X/>a<B/></>"} {
			add("jsx-dev", exprJSX|exprAutomatic, prefix+x)
		}
	}
	for _, f := range []int{0, exprMinify, visitQuiet} {
		for _, x := range []string{"x=>1 || x<=0", "x => 0 && x<=1", "x=>(1 || x<=0)", "x=>0 || x", "x=>1 && x"} {
			add("arrow-test", f, x)
		}
	}
	for _, f := range []int{0, exprMinify, visitBundle, visitDefine} {
		for _, x := range []string{"C=1", "C++", "++C", "C||=0", "I=1", "I++", "K", "K.prop", "ENV.DEBUG", "ENV['DEBUG']"} {
			add("bound", f, x)
		}
	}
	for _, x := range []string{"", "(", "x +", "x?.", "[", "\xff", "'\xff'", "/[", "x + )"} {
		add("visit", 0, x)
	}
	for _, f := range []int{0, exprMinify} {
		for _, name := range []string{"Symbol", "Boolean", "Number", "String", "BigInt"} {
			for _, args := range []string{"", "0", "0,1", "0,1,2", "...x"} {
				add("visit", f, name+"("+args+")")
			}
		}
		for _, x := range []string{"({__proto__:null}).missing", "({__proto__:null}).__proto__", "({x:1,x:2}).x", "({['__proto__']:1}).__proto__", "({'0':1})[0]", "'🦝'[0]", "'🦝'[1]", "foo?.['x']", "({a:b=1,...c}=d)"} {
			add("visit", f, x)
		}
	}
	for _, x := range []string{"x", "a.x", "a['x']", "b.a.x", "b.a['x']", "b['a'].x", "this.x", "import.meta.x"} {
		for i := 0; i <= 3; i++ {
			add("match", i, x)
		}
	}
	if b.Len() >= 3000000 {
		panic(fmt.Sprintf("visit golden too large: %d", b.Len()))
	}
	if err := os.WriteFile(file, b.Bytes(), 0644); err != nil {
		panic(err)
	}
}
