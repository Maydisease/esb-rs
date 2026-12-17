// Scope operations are scripted separately from parsing. This also exercises
// internal states such as a block that turned out not to be an arrow scope.
package js_parser

import (
	"bufio"
	"fmt"
	"sort"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func oracleScopeState(p *parser, b *strings.Builder) {
	// Assign scope IDs by push order, ignoring detached scopes.
	ids := map[*js_ast.Scope]int{nil: -1}
	for i, entry := range p.scopesInOrder {
		ids[entry.scope] = i
	}
	fmt.Fprintf(b, "|%d", ids[p.currentScope])
	for _, entry := range p.scopesInOrder {
		s := entry.scope
		fmt.Fprintf(b, "/%d:%d:%d:%d:%d:%t:%d.%d", entry.loc.Start, s.Kind, ids[s.Parent], s.StrictMode, s.UseStrictLoc.Start, s.ContainsDirectEval, s.Label.Ref.SourceIndex, s.Label.Ref.InnerIndex)
		for _, c := range s.Children {
			fmt.Fprintf(b, "c%d", ids[c])
		}
		names := make([]string, 0, len(s.Members))
		for name := range s.Members {
			names = append(names, name)
		}
		sort.Strings(names)
		for _, name := range names {
			m := s.Members[name]
			fmt.Fprintf(b, "m%s=%d.%d@%d", name, m.Ref.SourceIndex, m.Ref.InnerIndex, m.Loc.Start)
		}
		for _, m := range s.Replaced {
			fmt.Fprintf(b, "r%d.%d@%d", m.Ref.SourceIndex, m.Ref.InnerIndex, m.Loc.Start)
		}
		for _, r := range s.Generated {
			fmt.Fprintf(b, "g%d.%d", r.SourceIndex, r.InnerIndex)
		}
	}
	b.WriteByte('|')
	for i, s := range p.symbols {
		fmt.Fprintf(b, "%s:%d:%d:%d:%d.%d", s.OriginalName, s.Kind, s.Flags, s.UseCountEstimate, s.Link.SourceIndex, s.Link.InnerIndex)
		if r, ok := p.hoistedRefForSloppyModeBlockFn[ast.Ref{SourceIndex: p.source.Index, InnerIndex: uint32(i)}]; ok {
			fmt.Fprintf(b, "h%d.%d", r.SourceIndex, r.InnerIndex)
		}
		b.WriteByte(';')
	}
	b.WriteByte('|')
	for _, count := range p.tsUseCounts {
		fmt.Fprintf(b, "%d,", count)
	}
}

// Test the parser's internal ordering assertion independently of syntax errors.
func oracleScopeOrderAccepts(prev scopeOrder, loc logger.Loc) (ok bool) {
	defer func() {
		if r := recover(); r != nil && !strings.HasPrefix(fmt.Sprint(r), "Scope location ") {
			panic(r)
		}
	}()
	p := parser{scopesInOrder: []scopeOrder{prev}}
	p.pushScopeForParsePass(js_ast.ScopeBlock, loc)
	return true
}

func oracleScopes(out *bufio.Writer) {
	emit := func(flags int, script string) {
		source := test.SourceForTest("x x y z f f \"use strict\" export 𐊧 𐊧 ")
		source.Index = 37
		log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
		configOptions := config.Options{MinifySyntax: flags&2 != 0}
		configOptions.TS.Parse = flags&1 != 0
		if flags&4 != 0 {
			configOptions.Mode = config.ModeBundle
		}
		if flags&8 != 0 {
			configOptions.UnsupportedJSFeatures = compat.ConstAndLet
		}
		if flags&64 != 0 {
			configOptions.ASCIIOnly = true
			configOptions.UnsupportedJSFeatures |= compat.UnicodeEscapes
		}
		opts := OptionsFromConfig(&configOptions)
		p := newParser(log, source, js_lexer.NewLexer(log, source, opts.ts), &opts)
		p.willWrapModuleInTryCatchForUsing = flags&16 != 0
		p.isFileConsideredESM = flags&32 != 0
		if p.isFileConsideredESM {
			p.esmExportKeyword = logger.Range{Loc: logger.Loc{Start: 25}, Len: 6}
		}
		var b strings.Builder
		var mark int
		for i, op := range strings.Fields(script) {
			n := func() int {
				v, err := strconv.Atoi(op[1:])
				if err != nil {
					panic(err)
				}
				return v
			}
			switch op[0] {
			case 'T':
				prev := p.scopesInOrder[len(p.scopesInOrder)-1]
				for _, delta := range []int32{-1, 0, 1} {
					fmt.Fprintf(&b, "%t,", oracleScopeOrderAccepts(prev, logger.Loc{Start: prev.loc.Start + delta}))
				}
			case 'L':
				for kind := js_ast.LocalVar; kind <= js_ast.LocalAwaitUsing; kind++ {
					fmt.Fprintf(&b, "%d", p.selectLocalKind(kind))
				}
			case 'P':
				j := p.pushScopeForParsePass(js_ast.ScopeKind(n()), logger.Loc{Start: int32(i)})
				fmt.Fprintf(&b, "+%d", j)
			case 'Q':
				p.popScope()
			case 'E':
				p.currentScope.ContainsDirectEval = true
			case 'S':
				p.currentScope.StrictMode = js_ast.ExplicitStrictMode
				p.currentScope.UseStrictLoc = logger.Loc{Start: 12}
			case 'M':
				mark = len(p.scopesInOrder)
			case 'F':
				p.popAndFlattenScope(mark)
			case 'D':
				p.popAndDiscardScope(mark)
			case 'U':
				p.discardScopesUpTo(mark)
			case 'C':
				oracleScopeState(p, &b)
			case 'R':
				// Every pair, including pairs that can't occur in ordinary JavaScript.
				scope := js_ast.Scope{Kind: js_ast.ScopeKind(n())}
				for a := ast.SymbolUnbound; a <= ast.SymbolOther; a++ {
					for c := ast.SymbolUnbound; c <= ast.SymbolOther; c++ {
						fmt.Fprintf(&b, "%d", p.canMergeSymbols(&scope, a, c))
					}
				}
			case 'A', 'B', 'Y', 'Z', 'V', 'W':
				start := map[byte]int32{'A': 0, 'B': 2, 'Y': 4, 'Z': 6, 'V': 32, 'W': 37}[op[0]]
				size := int32(1)
				if start >= 32 {
					size = 4
				}
				r := p.declareSymbol(ast.SymbolKind(n()), logger.Loc{Start: start}, source.Contents[start:start+size])
				fmt.Fprintf(&b, "d%d.%d", r.SourceIndex, r.InnerIndex)
			case 'H':
				p.hoistSymbols(p.scopesInOrder[0].scope)
			case 'I':
				ident := func(i uint32) js_ast.Binding {
					return js_ast.Binding{Loc: logger.Loc{Start: int32(i)}, Data: &js_ast.BIdentifier{Ref: ast.Ref{SourceIndex: ^uint32(0), InnerIndex: i}}}
				}
				binding := js_ast.Binding{Data: &js_ast.BArray{Items: []js_ast.ArrayBinding{
					{Binding: ident(0)},
					{Binding: js_ast.Binding{Data: &js_ast.BMissing{}}},
					{Binding: js_ast.Binding{Data: &js_ast.BObject{Properties: []js_ast.PropertyBinding{{Value: ident(4)}, {Value: ident(6)}}}}},
				}}}
				p.declareBinding(ast.SymbolConst, binding, parseStmtOpts{isTypeScriptDeclare: n()&1 != 0, isNamespaceScope: n()&2 != 0, isExport: n()&4 != 0})
				js_ast.ForEachIdentifierBinding(binding, func(loc logger.Loc, id *js_ast.BIdentifier) {
					fmt.Fprintf(&b, "i%d.%d@%d", id.Ref.SourceIndex, id.Ref.InnerIndex, loc.Start)
				})
			case 'O':
				members := scopeMemberArray{}
				for _, i := range []uint32{1, 0, ^uint32(0), 2} {
					for _, j := range []uint32{1, 0, ^uint32(0), 2} {
						members = append(members, js_ast.ScopeMember{Ref: ast.Ref{InnerIndex: i, SourceIndex: j}})
					}
				}
				sort.Sort(members)
				for _, m := range members {
					fmt.Fprintf(&b, "o%d.%d", m.Ref.SourceIndex, m.Ref.InnerIndex)
				}
			case 'N':
				for i, name := range []string{"x", "y", "z", "f"} {
					r := p.newSymbol(ast.SymbolOther, name)
					p.symbols[r.InnerIndex].Flags = ast.SymbolFlags(i)
					p.symbols[r.InnerIndex].UseCountEstimate = uint32(i + 1)
				}
			case 'J':
				r := p.mergeSymbols(ast.Ref{SourceIndex: source.Index, InnerIndex: uint32(op[1] - '0')}, ast.Ref{SourceIndex: source.Index, InnerIndex: uint32(op[2] - '0')})
				fmt.Fprintf(&b, "j%d.%d", r.SourceIndex, r.InnerIndex)
			default:
				panic(op)
			}
		}
		oracleScopeState(p, &b)
		oracleEmit(out, "scopes", fmt.Sprintf("%d:%s", flags, script), source, b.String(), log)
	}

	for flags := 0; flags < 32; flags += 2 {
		emit(flags, "L P0 L Q")
	}
	for _, flags := range []int{0, 1} {
		for _, script := range []string{
			"", "S P0 P1 P2 Q Q Q", "M U", "M P0 F", "M P0 D", "P0 Q M P0 P1 P2 Q Q P3 Q C F P0 Q",
			"P0 Q M P7 P8 P0 Q Q Q P0 Q C U P9 Q", "P0 Q M P0 P0 P0 Q Q P0 Q C D P0 Q",
			"N J00 J01 J23 J02 J30", "N J32 J21 J10 J30", "N J01 J12 J23 J03", "N J23 J10 J13",
		} {
			emit(flags, script)
		}
	}

	for _, flags := range []int{0, 1} {
		for kind := js_ast.ScopeBlock; kind <= js_ast.ScopeClassStaticInit; kind++ {
			emit(flags, fmt.Sprintf("R%d", kind))
		}
	}
	for i := 0; i < 8; i++ {
		emit(1, fmt.Sprintf("I%d", i))
	}
	for _, flags := range []int{0, 4, 32, 36} {
		emit(flags, "A1 E Q")
		emit(flags, "A1 P0 B1 Y6 E Q Q")
		emit(flags, "A1 Q")
	}
	for _, flags := range []int{0, 3} {
		for _, script := range []string{
			"A0 B27", "A1 B1", "A2 B2", "A2 B4", "A4 B2", "P0 A4 B4", "P0 A2 B1",
			"A3 B1", "A5 B1", "A5 B22", "A6 B20", "A10 B11", "A11 B10", "A15 B16", "A16 B15",
			"A19 B19", "A19 B20", "A20 B19", "A20 B20", "A21 B6", "A22 B22",
			"P7 A1 Y2 Z5 P8 C B22 Q Q", "P7 A1 P8 B1 Q Q", "P7 A2 P8 B22 Q Q",
			"V1 W1", "V6 W6", "P0 A1 Q P0 B1 Q H", "P0 A2 Y2 Z2 Q H",
			"P0 P1 P2 A1 Y2 Q Q Q H", "P5 A3 P0 B1 Q Q H", "P5 A3 P0 B22 Q Q H",
			"P5 A3 P0 B2 Q Q H", "P5 A22 P0 B1 Q Q H", "P5 A3 P0 Z1 Q Q H",
			"P0 A22 P0 B1 Q Q H", "P0 A22 P0 B2 Q Q H", "P0 A22 P0 P0 B2 Q Q Q H",
			"S P0 A2 B2 Q H", "S P0 A2 Q H", "A2 B2 H", "A2 B1 H", "A1 B2 H",
			"P7 P8 A4 P0 B1 Q Q Q H", "P7 A4 P0 B1 Q Q H", "P9 P0 A1 Q Q H",
			"P0 A2 P0 B1 Q Q H", "P0 A2 P0 B2 Q Q H", "P0 A2 P0 B22 Q Q H",
		} {
			emit(flags, script)
		}
	}
	for _, kind := range []ast.SymbolKind{ast.SymbolUnbound, ast.SymbolHoisted, ast.SymbolHoistedFunction, ast.SymbolGeneratorOrAsyncFunction, ast.SymbolArguments, ast.SymbolConst} {
		emit(0, fmt.Sprintf("A%d P0 B1 Q H", kind))
	}
	emit(0, "O")
	emit(0, "T P0 T P1 T")
	emit(32, "A2 B2 H")
	emit(32, "A2 B1 H")
	emit(32, "A1 B2 H")
	emit(64, "V1 W1")
	emit(0, strings.Repeat("P0 ", 128)+"A1 "+strings.Repeat("Q ", 128)+"H")
}
