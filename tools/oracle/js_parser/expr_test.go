// Expression-only parse pass, before symbols are bound. Regenerate with
// tools/run_oracle.sh js_parser. Set ORACLE_TRANSCRIPT to the line in expr.tsv
// and ORACLE_TRANSCRIPT_OUT to a file to inspect the original Go transcript.
package js_parser

import (
	"bufio"
	"encoding/json"
	"fmt"
	goast "go/ast"
	goparser "go/parser"
	"go/token"
	"hash/fnv"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

// TestZZOracle also generates the existing standalone parsers' table. Keep
// that table unchanged. A Go overlay instruments the unported functions in a
// temporary copy, so even a backtracking attempt or a syntax error partway
// through a method can be classified without guessing from the source text.
func TestMain(m *testing.M) {
	if code := m.Run(); code != 0 {
		os.Exit(code)
	}
	out := os.Getenv("ORACLE_OUT")
	if out == "" || os.Getenv("ORACLE_EXPR_CHILD") != "" {
		return
	}
	dir, err := os.MkdirTemp("", "js-parser-expr-")
	if err != nil {
		panic(err)
	}
	defer os.RemoveAll(dir)
	replace := map[string]string{}
	for _, file := range []string{"js_parser.go", "ts_parser.go"} {
		path, err := filepath.Abs(file)
		if err != nil {
			panic(err)
		}
		data, err := os.ReadFile(path)
		if err != nil {
			panic(err)
		}
		fset := token.NewFileSet()
		f, err := goparser.ParseFile(fset, path, data, 0)
		if err != nil {
			panic(err)
		}
		var generated strings.Builder
		start := 0
		for _, d := range f.Decls {
			fn, ok := d.(*goast.FuncDecl)
			if !ok || fn.Recv == nil || len(fn.Recv.List[0].Names) == 0 {
				continue
			}
			if _, ok := fn.Recv.List[0].Type.(*goast.StarExpr); !ok {
				continue
			}
			switch fn.Name.Name {
			case "parseFn", "parseFnBody", "parseBinding", "parseClassExpr", "parseDecorators", "parseStmtsUpTo", "parseAndDeclareDecls",
				"parseClauseAlias", "parseExportClause", "parsePath":
			default:
				continue
			}
			// The unguarded source index is used below to identify single statements.
			recv := fn.Recv.List[0].Names[0].Name
			index := fset.Position(fn.Body.Lbrace).Offset + 1
			generated.Write(data[start:index])
			fmt.Fprintf(&generated, "\nif %s.source.Index == 37 { panic(%q) }\n", recv, "seam:"+fn.Name.Name)
			start = index
		}
		generated.Write(data[start:])
		replace[path] = filepath.Join(dir, file)
		if err := os.WriteFile(replace[path], []byte(generated.String()), 0600); err != nil {
			panic(err)
		}
	}
	overlay := filepath.Join(dir, "overlay.json")
	data, err := json.Marshal(map[string]interface{}{"Replace": replace})
	if err != nil {
		panic(err)
	}
	if err := os.WriteFile(overlay, data, 0600); err != nil {
		panic(err)
	}
	cmd := exec.Command("go", "test", "-overlay", overlay, "-count=1", "-run", "^TestZZExpressions$", ".")
	cmd.Env = append(os.Environ(), "ORACLE_EXPR_CHILD=1")
	if data, err := cmd.CombinedOutput(); err != nil {
		panic(string(data))
	}
}

const (
	exprJSX = 1 << iota
	exprPreserve
	exprMinify
	exprMangle
	exprUnsupported
	exprNoIn
	exprAwaitIdent
	exprYield
	exprForbid
	exprSuper
	exprNoThis
	exprTS
	exprAutomatic
	exprIgnoreDCE
	exprDecorator
	exprNotTop
	exprIIFE
	exprQuoted
)

func exprOptions(flags int) Options {
	c := config.Options{MinifySyntax: flags&exprMinify != 0, MinifyWhitespace: flags&exprMinify != 0, IgnoreDCEAnnotations: flags&exprIgnoreDCE != 0, MangleQuoted: flags&exprQuoted != 0}
	c.TS.Parse = flags&exprTS != 0
	c.JSX.Parse = flags&exprJSX != 0
	c.JSX.Preserve = flags&exprPreserve != 0
	c.JSX.AutomaticRuntime = flags&exprAutomatic != 0
	c.JSX.Factory.Parts = defaultJSXFactory
	c.JSX.Fragment.Parts = defaultJSXFragment
	c.JSX.ImportSource = defaultJSXImportSource
	if flags&exprMangle != 0 {
		c.MangleProps = regexp.MustCompile("_$")
		c.ReserveProps = regexp.MustCompile("^keep")
	}
	if flags&exprUnsupported != 0 {
		c.UnsupportedJSFeatures = ^compat.JSFeature(0)
		c.OriginalTargetEnv = "es5"
	}
	if flags&exprIIFE != 0 {
		c.OutputFormat = config.FormatIIFE
	}
	return OptionsFromConfig(&c)
}

func exprParser(log logger.Log, source logger.Source, flags int) *parser {
	opts := exprOptions(flags)
	p := newParser(log, source, js_lexer.NewLexer(log, source, opts.ts), &opts)
	if p.lexer.Token == js_lexer.THashbang {
		p.lexer.Next()
	}
	ctx := &p.fnOrArrowDataParse
	ctx.await = allowExpr
	ctx.isTopLevel = flags&exprNotTop == 0
	ctx.allowSuperCall = flags&exprSuper != 0
	ctx.allowSuperProperty = flags&exprSuper != 0
	ctx.isThisDisallowed = flags&exprNoThis != 0
	if flags&exprAwaitIdent != 0 {
		ctx.await = allowIdent
	}
	if flags&exprYield != 0 {
		ctx.yield = allowExpr
	}
	if flags&exprForbid != 0 {
		ctx.await = forbidAll
		ctx.yield = forbidAll
	}
	if flags&exprDecorator != 0 {
		p.parseExperimentalDecoratorNesting = 1
	}
	p.allowIn = flags&exprNoIn == 0
	return p
}

// The regular AST dump indents every node. Use a linear, iterative preorder
// traversal for the stress inputs to avoid quadratic output and recursion in
// the Rust dumper and the destructor of the boxed AST.
func exprDeep(b *strings.Builder, x js_ast.Expr) {
	stack := []js_ast.Expr{x}
	for len(stack) > 0 {
		x = stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		fmt.Fprintf(b, "@%d", x.Loc.Start)
		switch e := x.Data.(type) {
		case *js_ast.EAwait:
			b.WriteByte('a')
			stack = append(stack, e.Value)
		case *js_ast.EUnary:
			fmt.Fprintf(b, "u%d.%t.%t", e.Op, e.WasOriginallyTypeofIdentifier, e.WasOriginallyDeleteOfIdentifierOrPropertyAccess)
			stack = append(stack, e.Value)
		case *js_ast.EBinary:
			fmt.Fprintf(b, "b%d.%t", e.Op, e.IsParenthesized)
			stack = append(stack, e.Right, e.Left)
		case *js_ast.EIdentifier:
			fmt.Fprintf(b, "i%d.%d.%t.%t.%t", e.Ref.SourceIndex, e.Ref.InnerIndex, e.MustKeepDueToWithStmt, e.CanBeRemovedIfUnused, e.CallCanBeUnwrappedIfUnused)
		default:
			panic(fmt.Sprintf("unexpected deep node %T", e))
		}
	}
}

func exprTranscript(text string, flags int, level js_ast.L, mode string) (result string) {
	source := test.SourceForTest(text)
	source.Index = 37
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	var b strings.Builder
	var p *parser
	var errors deferredErrors
	var stmt js_ast.Stmt
	defer func() {
		if r := recover(); r != nil {
			if s, ok := r.(string); ok && strings.HasPrefix(s, "seam:") {
				result = s
				return
			}
			if _, ok := r.(js_lexer.LexerPanic); !ok {
				panic(fmt.Sprintf("input %q: %v", text, r))
			}
			b.WriteString("error")
		}
		if p != nil {
			tree := js_ast.AST{ModuleScope: p.scopesInOrder[0].scope, Symbols: p.symbols, ExprComments: p.exprComments, MangledProps: p.mangledProps, ReservedProps: p.reservedProps, ImportRecords: p.importRecords, TopLevelAwaitKeyword: p.topLevelAwaitKeyword}
			var part js_ast.Part
			if stmt.Data != nil {
				part.Stmts = []js_ast.Stmt{stmt}
			}
			fmt.Fprintf(&b, "|%d@%d+%d|%t|%d,%d,%d,%d|", p.lexer.Token, p.lexer.Loc().Start, p.lexer.Range().Len, p.allowIn, p.latestArrowArgLoc.Start, p.forbidSuffixAfterAsLoc.Start, p.firstJSXElementLoc.Start, p.afterArrowBodyLoc.Start)
			for _, r := range append([]logger.Range{p.esmImportMeta, errors.invalidExprDefaultValue, errors.invalidExprAfterQuestion, errors.arraySpreadFeature}, errors.invalidParens...) {
				fmt.Fprintf(&b, "%d+%d,", r.Loc.Start, r.Len)
			}
			fmt.Fprintf(&b, "lex%t,%d,%d,jsx%t", p.lexer.PrevTokenWasAwaitKeyword, p.lexer.AwaitKeywordLoc.Start, p.lexer.FnOrArrowStartLoc.Start, p.options.jsx.Parse)
			for i, links := range []map[ast.Ref]ast.Ref{p.privateGetters, p.privateSetters} {
				var entries []string
				for k, v := range links {
					entries = append(entries, fmt.Sprintf("m%d.%d.%d.%d.%d", i, k.SourceIndex, k.InnerIndex, v.SourceIndex, v.InnerIndex))
				}
				sort.Strings(entries)
				for _, entry := range entries {
					b.WriteString(entry)
				}
			}
			for _, s := range p.scopesInOrder {
				part.Scopes = append(part.Scopes, s.scope)
				fmt.Fprintf(&b, "s%d.%t", s.loc.Start, s.scope == p.currentScope)
			}
			for _, name := range p.allocatedNames {
				fmt.Fprintf(&b, "n%x,", name)
			}
			for _, count := range p.tsUseCounts {
				fmt.Fprintf(&b, "t%d,", count)
			}
			var octals []logger.Range
			for _, r := range p.legacyOctalLiterals {
				octals = append(octals, r)
			}
			sort.Slice(octals, func(i, j int) bool { return octals[i].Loc.Start < octals[j].Loc.Start })
			for _, r := range octals {
				fmt.Fprintf(&b, "o%d+%d", r.Loc.Start, r.Len)
			}
			var names []string
			for name := range p.lowerAllOfThesePrivateNames {
				names = append(names, name)
			}
			sort.Strings(names)
			for _, name := range names {
				fmt.Fprintf(&b, "p%x,", name)
			}
			tree.Parts = []js_ast.Part{part}
			dump, invalid := DumpAST(&tree)
			if len(invalid) > 0 {
				panic(fmt.Sprintf("unrepresentable text %q in %q", invalid, text))
			}
			b.WriteString("\n" + dump)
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
	var x js_ast.Expr
	switch mode {
	case "e", "corpus", "deep":
		x = p.parseExpr(level)
	case "after-arrow":
		p.afterArrowBodyLoc = logger.Loc{Start: 1}
		x = p.parseExpr(level)
	case "after-as":
		p.forbidSuffixAfterAsLoc = logger.Loc{Start: 1}
		x = p.parseExpr(level)
	case "b":
		x = p.parseExprOrBindings(level, &errors)
	case "prop", "field", "static":
		opts := propertyOpts{isClass: mode != "prop", isStatic: mode == "static"}
		prop, ok := p.parseProperty(p.lexer.Loc(), js_ast.PropertyField, opts, &errors)
		if !ok {
			b.WriteString("skipped")
			return
		}
		x.Data = &js_ast.EObject{Properties: []js_ast.Property{prop}}
	case "let", "for", "forawait":
		x, stmt, _ = p.parseExprOrLetOrUsingStmt(parseStmtOpts{lexicalDecl: lexicalDeclAllowAll, isForLoopInit: mode != "let", isForAwaitLoopInit: mode == "forawait"})
		if stmt.Data != nil {
			return
		}
	case "visit":
		x.Data = p.dotOrMangledPropVisit(js_ast.Expr{Data: &js_ast.EThis{}}, text, p.lexer.Loc())
	case "binding":
		binding := js_ast.Binding{Data: &js_ast.BObject{Properties: []js_ast.PropertyBinding{p.parsePropertyBinding()}}}
		stmt.Data = &js_ast.SLocal{Decls: []js_ast.Decl{{Binding: binding}}}
		return
	default:
		flag, err := strconv.Atoi(mode)
		if err != nil {
			panic(err)
		}
		x = p.parseExprWithFlags(level, exprFlag(flag))
	}
	if mode == "deep" {
		exprDeep(&b, x)
	} else {
		stmt.Data = &js_ast.SExpr{Value: x}
	}
	return
}

func TestZZExpressions(t *testing.T) {
	if os.Getenv("ORACLE_EXPR_CHILD") == "" {
		t.Fatal("run via tools/run_oracle.sh js_parser")
	}
	path := filepath.Join(filepath.Dir(os.Getenv("ORACLE_OUT")), "expr.tsv")
	if os.Getenv("ORACLE_OUT") == os.DevNull {
		path = os.DevNull
	}
	f, err := os.Create(path)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	out := bufio.NewWriter(f)
	want, _ := strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
	line := 0
	seen := map[string]bool{}
	emit := func(text string, flags int, level js_ast.L, mode string) {
		input := fmt.Sprintf("%s\t%d\t%d\t%x", mode, flags, level, text)
		if seen[input] {
			return
		}
		seen[input] = true
		line++
		if mode == "deep" {
			parts := strings.Split(text, "|")
			n, err := strconv.Atoi(parts[0])
			if err != nil {
				panic(err)
			}
			text = strings.Repeat(parts[1], n) + parts[2] + strings.Repeat(parts[3], n)
		}
		result := exprTranscript(text, flags, level, mode)
		if line == want {
			dest := os.Getenv("ORACLE_TRANSCRIPT_OUT")
			if dest == "" {
				dest = filepath.Join(filepath.Dir(path), "expr.transcript")
			}
			if err := os.WriteFile(dest, []byte(result), 0600); err != nil {
				t.Fatal(err)
			}
		}
		if strings.HasPrefix(result, "seam:") {
			fmt.Fprintf(out, "%s\t%s\n", input, result)
		} else {
			h := fnv.New64a()
			h.Write([]byte(result))
			fmt.Fprintf(out, "%s\t%016x\n", input, h.Sum64())
		}
	}
	exprCases(emit)
	if err := out.Flush(); err != nil {
		t.Fatal(err)
	}
}
