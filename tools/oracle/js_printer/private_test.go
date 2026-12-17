package js_printer

import (
	"fmt"
	"hash/fnv"
	"math"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/renamer"
)

// Exercise printExpr directly. Using real parent nodes alone cannot select
// every level without also setting flags that force the same parentheses.
func privateCases() {
	tree := parse("", config.Options{})
	for _, kind := range []ast.ImportKind{ast.ImportRequire, ast.ImportRequireResolve, ast.ImportDynamic} {
		tree.ImportRecords = append(tree.ImportRecords, ast.ImportRecord{Kind: kind})
	}
	x := js_ast.Expr{Data: &js_ast.EThis{}}
	var stmts []js_ast.Stmt
	for _, data := range []js_ast.E{
		&js_ast.ENew{Target: x}, &js_ast.ENew{Target: x, CanBeUnwrappedIfUnused: true},
		&js_ast.ECall{Target: x}, &js_ast.ECall{Target: x, CanBeUnwrappedIfUnused: true},
		&js_ast.ERequireString{}, &js_ast.ERequireResolveString{ImportRecordIndex: 1},
		&js_ast.EImportString{ImportRecordIndex: 2}, &js_ast.EImportCall{Expr: x},
		&js_ast.EIf{Test: x, Yes: x, No: x}, &js_ast.EArrow{}, &js_ast.EBoolean{Value: true},
		&js_ast.EBigInt{Value: "0x10"}, &js_ast.EAwait{Value: x}, &js_ast.EYield{ValueOrNil: x},
		&js_ast.EUnary{Op: js_ast.UnOpNeg, Value: x}, &js_ast.EBinary{Op: js_ast.BinOpAdd, Left: x, Right: x},
		&js_ast.EUndefined{}, &js_ast.ENumber{Value: math.NaN()}, &js_ast.ENumber{Value: math.Inf(-1)},
		&js_ast.ENumber{Value: math.Inf(1)}, &js_ast.ENumber{Value: -1}, &js_ast.ENumber{Value: math.Copysign(0, -1)},
	} {
		stmts = append(stmts, js_ast.Stmt{Data: &js_ast.SExpr{Value: js_ast.Expr{Data: data}}})
	}
	tree.Parts = []js_ast.Part{{Stmts: stmts}}
	dump := dumpTree(&tree)
	symbols := ast.NewSymbolMap(1)
	symbols.SymbolsForSource[0] = tree.Symbols
	for mask := 0; mask < 8; mask++ {
		for level := js_ast.LLowest; level <= js_ast.LMember; level++ {
			p := printer{options: Options{MinifySyntax: mask&1 != 0, MinifyWhitespace: mask&2 != 0, UnsupportedFeatures: compat.Bigint},
				symbols: symbols, renamer: renamer.NewNoOpRenamer(symbols), importRecords: tree.ImportRecords,
				stmtStart: -1, exportDefaultStart: -1, arrowExprStart: -1, forOfInitStart: -1, prevOpEnd: -1, prevRegExpEnd: -1,
				needSpaceBeforeDot: -1, noLeadingNewlineHere: -1, withNesting: mask >> 2}
			for _, stmt := range stmts {
				p.printExpr(stmt.Data.(*js_ast.SExpr).Value, level, 0)
				p.print(";")
			}
			h := fnv.New64a()
			h.Write(p.js)
			row++
			if row == transcript {
				fmt.Fprintf(traceOutput, "level=%d mask=%d JS=%q\n", level, mask, p.js)
			}
			fmt.Fprintf(output, "H\te\t%d\t%d\t%016x\t%s\n", mask, level, h.Sum64(), dump)
			dump = ""
		}
	}

	// Unlike the output of a parser, helper inputs can end inside a surrogate
	// pair or contain code units that aren't valid in an identifier.
	units := []uint16{0, 31, 32, 33, 125, 126, 127, 254, 255, 256, 0xd7ff, 0xd800, 0xd801, 0xdbfe, 0xdbff, 0xdc00, 0xdc01, 0xdffe, 0xdfff, 0xe000, 0xfffe, 0xffff}
	for _, a := range units {
		for _, b := range append(units, '$') {
			for mask := 0; mask < 4; mask++ {
				p := printer{options: Options{ASCIIOnly: mask&1 != 0, MinifySyntax: mask&2 != 0}}
				value := []uint16{a, b}
				p.printIdentifierUTF16(value)
				p.print("|")
				p.printQuotedUTF16(value, printQuotedAllowBacktick)
				p.print("|")
				p.printUnquotedUTF16(value, '`', 0)
				row++
				if row == transcript {
					fmt.Fprintf(traceOutput, "UTF16=%x JS=%q\n", value, p.js)
				}
				h := fnv.New64a()
				h.Write(p.js)
				fmt.Fprintf(output, "H\tu\t%d\t%04x%04x\t%016x\n", mask, a, b, h.Sum64())
			}
		}
	}

	// Test lengths on both sides of the token-spacing checks. The partial
	// buffer need not itself be a complete JavaScript expression.
	for i := 0; i <= 3; i++ {
		p := printer{js: []byte("x<!")[3-i:], prevOp: js_ast.UnOpNot, prevOpEnd: i}
		p.printSpaceBeforeOperator(js_ast.UnOpPreDec)
		op := string(p.js)
		p.js = []byte("x//")[3-i:]
		p.printExpr(js_ast.Expr{Data: &js_ast.ERegExp{Value: "/x/"}}, js_ast.LLowest, 0)
		row++
		fmt.Fprintf(output, "H\tb\t%d\t%x\t%x\t%s\n", i, op, p.js, p.smallIntToBytes(i-1))
	}
}
