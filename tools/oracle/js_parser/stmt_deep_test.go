// The indented tree dump is quadratic in nesting depth. Record a linear
// walk of every node on each long spine and the parse-pass scope order.
package js_parser

import (
	"bufio"
	"bytes"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func writeStmtDeepOracle(output string) {
	if output == os.DevNull {
		return
	}
	var out bytes.Buffer
	want, _ := strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
	line := 0
	emit := func(kind string, depth int, body string) {
		line++
		h := fnv.New64a()
		h.Write([]byte(body))
		fmt.Fprintf(&out, "%s\t%d\t%016x\n", kind, depth, h.Sum64())
		if want == line && os.Getenv("ORACLE_TRANSCRIPT_TABLE") == "stmt_deep" {
			dest := os.Getenv("ORACLE_TRANSCRIPT_OUT")
			if dest == "" {
				dest = filepath.Join(filepath.Dir(output), "stmt_deep.transcript")
			}
			if err := os.WriteFile(dest, []byte(body), 0600); err != nil {
				panic(err)
			}
		}
	}
	for _, kind := range []string{"block", "if", "else", "while", "for", "do", "with", "label", "mixed", "switch", "try", "catch", "finally", "array", "object", "pattern"} {
		for _, depth := range []int{0, 1, 2, 10000} {
			text := stmtDeepSource(kind, depth)
			source := test.SourceForTest(text)
			source.Index = 37
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			p := exprParser(log, source, 0)
			stmts := p.parseStmtsUpTo(js_lexer.TEndOfFile, parseStmtOpts{isModuleScope: true, allowDirectivePrologue: true})
			if len(stmts) != 1 || len(log.Done()) != 0 {
				panic("bad deep input: " + kind)
			}
			var b strings.Builder
			passState(&b, p, &js_ast.Part{})
			stmtDeepWalk(&b, stmts[0])
			emit(kind, depth, b.String())
		}
	}
	for _, n := range []int{0, 1, 52, 53, 54, 55, 3455, 3456, 3457, 3509, 3510, 3511} {
		emit("temps", n, stmtTempTranscript(n))
	}
	path := filepath.Join(filepath.Dir(output), "stmt_deep.tsv")
	if err := os.WriteFile(path, out.Bytes(), 0644); err != nil {
		panic(err)
	}
}

func stmtDeepSource(kind string, depth int) string {
	left, mid, right := "", ";", ""
	switch kind {
	case "block":
		left, right = "{", "}"
	case "if":
		left = "if(x)"
	case "else":
		left = "if(x);else "
	case "while":
		left = "while(x)"
	case "for":
		left = "for(;;)"
	case "do":
		left, right = "do ", "while(x);"
	case "with":
		left = "with(x)"
	case "label":
		left = "L:"
	case "switch":
		left, right = "switch(x){case y:", "}"
	case "try":
		left, right = "try{", "}catch{}"
	case "catch":
		left, right = "try{}catch{", "}"
	case "finally":
		left, right = "try{}finally{", "}"
	case "mixed":
		left, right = "{if(x)while(y)for(;;)L:", "}"
	case "array", "object", "pattern":
		left, right = "[", "]"
		if kind == "object" {
			left, right = "{a:", "}"
		}
		if kind == "pattern" {
			left, right = "[{a:", "}]"
		}
		return "let " + strings.Repeat(left, depth) + "x" + strings.Repeat(right, depth) + "=y;"
	}
	return strings.Repeat(left, depth) + mid + strings.Repeat(right, depth)
}

func stmtDeepWalk(b *strings.Builder, s js_ast.Stmt) {
	for {
		fmt.Fprintf(b, "@%d", s.Loc.Start)
		switch x := s.Data.(type) {
		case *js_ast.SEmpty:
			b.WriteByte(';')
			return
		case *js_ast.SBlock:
			fmt.Fprintf(b, "{%d/%d", x.CloseBraceLoc.Start, len(x.Stmts))
			s = x.Stmts[0]
		case *js_ast.SSwitch:
			fmt.Fprintf(b, "s%d/%d/%d/%d", x.Test.Loc.Start, x.BodyLoc.Start, x.Cases[0].Loc.Start, x.CloseBraceLoc.Start)
			s = x.Cases[0].Body[0]
		case *js_ast.STry:
			fmt.Fprintf(b, "t%d/%d", x.BlockLoc.Start, x.Block.CloseBraceLoc.Start)
			if x.Finally != nil {
				fmt.Fprintf(b, "f%d/%d", x.Finally.Loc.Start, x.Finally.Block.CloseBraceLoc.Start)
				s = x.Finally.Block.Stmts[0]
			} else {
				fmt.Fprintf(b, "c%d/%d", x.Catch.Loc.Start, x.Catch.Block.CloseBraceLoc.Start)
				if len(x.Block.Stmts) != 0 {
					s = x.Block.Stmts[0]
				} else {
					s = x.Catch.Block.Stmts[0]
				}
			}
		case *js_ast.SIf:
			fmt.Fprintf(b, "i%d/%t/%t", x.Test.Loc.Start, x.IsSingleLineYes, x.IsSingleLineNo)
			if x.NoOrNil.Data != nil {
				fmt.Fprintf(b, "e%d", x.Yes.Loc.Start)
				s = x.NoOrNil
			} else {
				s = x.Yes
			}
		case *js_ast.SWhile:
			fmt.Fprintf(b, "w%d/%t", x.Test.Loc.Start, x.IsSingleLineBody)
			s = x.Body
		case *js_ast.SFor:
			fmt.Fprintf(b, "f%t", x.IsSingleLineBody)
			s = x.Body
		case *js_ast.SDoWhile:
			fmt.Fprintf(b, "d%d", x.Test.Loc.Start)
			s = x.Body
		case *js_ast.SWith:
			fmt.Fprintf(b, "v%d/%d/%t", x.Value.Loc.Start, x.BodyLoc.Start, x.IsSingleLineBody)
			s = x.Body
		case *js_ast.SLabel:
			fmt.Fprintf(b, "l%d/%d/%t", x.Name.Loc.Start, x.Name.Ref.InnerIndex, x.IsSingleLineStmt)
			s = x.Stmt
		case *js_ast.SLocal:
			fmt.Fprintf(b, "k%d/%d", x.Kind, x.Decls[0].ValueOrNil.Loc.Start)
			v := x.Decls[0].Binding
			for {
				fmt.Fprintf(b, "@%d", v.Loc.Start)
				switch x := v.Data.(type) {
				case *js_ast.BArray:
					fmt.Fprintf(b, "[%d/%t/%t", x.CloseBracketLoc.Start, x.IsSingleLine, x.HasSpread)
					v = x.Items[0].Binding
				case *js_ast.BObject:
					fmt.Fprintf(b, "{%d/%t", x.CloseBraceLoc.Start, x.IsSingleLine)
					v = x.Properties[0].Value
				case *js_ast.BIdentifier:
					fmt.Fprintf(b, "x%d.%d", x.Ref.SourceIndex, x.Ref.InnerIndex)
					return
				default:
					panic("unexpected binding")
				}
			}
		default:
			panic("unexpected statement")
		}
	}
}

func stmtTempTranscript(n int) string {
	source := test.SourceForTest("")
	source.Index = 37
	p := exprParser(logger.NewDeferLog(logger.DeferLogAll, nil), source, 0)
	p.moduleScope = p.currentScope
	p.topLevelTempRefCount = n
	p.tempRefCount = n
	var b strings.Builder
	for i, kind := range []js_ast.ScopeKind{js_ast.ScopeEntry, js_ast.ScopeFunctionArgs, js_ast.ScopeFunctionBody, js_ast.ScopeBlock, js_ast.ScopeLabel} {
		if i != 0 {
			p.pushScopeForParsePass(kind, logger.Loc{Start: int32(i)})
		}
		for _, mode := range []generateTempRefArg{tempRefNeedsDeclare, tempRefNoDeclare, tempRefNeedsDeclareMayBeCapturedInsideLoop} {
			p.generateTempRef(mode, "")
			p.generateTempRef(mode, "named\xff")
		}
		p.generateTopLevelTempRef()
	}
	fmt.Fprintf(&b, "%d/%d", p.tempRefCount, p.topLevelTempRefCount)
	for _, s := range p.symbols {
		fmt.Fprintf(&b, " %d:%x", s.Kind, s.OriginalName)
	}
	for _, s := range p.scopesInOrder {
		b.WriteByte('|')
		for _, r := range s.scope.Generated {
			fmt.Fprintf(&b, "%d,", r.InnerIndex)
		}
	}
	for _, r := range p.tempRefsToDeclare {
		fmt.Fprintf(&b, "v%d", r.ref.InnerIndex)
	}
	for _, r := range p.tempLetsToDeclare {
		fmt.Fprintf(&b, "l%d", r.InnerIndex)
	}
	for _, r := range p.topLevelTempRefsToDeclare {
		fmt.Fprintf(&b, "t%d", r.ref.InnerIndex)
	}
	return b.String()
}

// validateDeclaredSymbolName is first called by the visit pass. Compare it
// directly here, including both strict input and strict output diagnostics.
func oracleStmtHelpers(out *bufio.Writer) {
	for _, name := range []string{"x", "arguments", "eval", "let", "implements", "yield", "static", "private", "public", "package", "interface", "protected", "await", "𐐀"} {
		for _, mode := range []string{"sloppy", "strict", "esm", "class"} {
			source := test.SourceForTest(name + ";")
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			p := exprParser(log, source, 0)
			switch mode {
			case "strict":
				p.currentScope.StrictMode = js_ast.ExplicitStrictMode
			case "esm":
				p.options.outputFormat = config.FormatESModule
			case "class":
				p.currentScope.StrictMode = js_ast.ImplicitStrictModeClass
			}
			p.validateDeclaredSymbolName(logger.Loc{}, name)
			oracleEmit(out, "declname", mode, source, "-", log)
		}
	}
	for _, text := range []string{"", "a", "ab", "abc", "abcd", "abcde", "π?", "𐐀.π", "π?.𐐀", "\xff\xfe\xed\xa0\x80"} {
		source := test.SourceForTest(text)
		oracleEmit(out, "parens", "-", source, textForParenthesesSuggestion(text), logger.NewDeferLog(logger.DeferLogAll, nil))
	}
}
