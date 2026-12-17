package main

import (
	"bufio"
	"fmt"
	"math"
	"strconv"
	"unicode/utf16"

	"github.com/evanw/esbuild/internal/ast"
	j "github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

// Random expressions rarely land exactly on a size tie. Keep each operator's
// witnesses independent so a change to just one branch is also observable.
func boundaryCases(out *bufio.Writer) {
	g := &gen{}
	at := g.at
	number := func(x float64) j.Expr { return at(&j.ENumber{Value: x}) }
	str := func(s string) j.Expr { return at(&j.EString{Value: utf16.Encode([]rune(s))}) }
	id := at(&j.EIdentifier{Ref: ast.Ref{InnerIndex: 1}})
	bound := at(&j.EIdentifier{})
	bin := func(op j.OpCode, a, b j.Expr) j.Expr { return at(&j.EBinary{Op: op, Left: a, Right: b}) }
	fold := func(op j.OpCode, x, y float64) { binaryCase(out, op, number(x), number(y)) }
	truthiness := func(v j.Expr) {
		fmt.Fprintf(out, "not\t%s\t%s\n", text(v), text(j.Not(v)))
		fmt.Fprintf(out, "helper\teffect\t%s\t%s\t%s\n", text(v), effectResult(j.ToNullOrUndefinedWithSideEffects(v.Data)), effectResult(j.ToBooleanWithSideEffects(v.Data)))
	}

	// Compute the width delta independently from the emitted decimal text.
	// Only << and >>> consult this delta. Use the real Go functions for both
	// the decision and the folded result.
	for _, v := range []struct {
		op          j.OpCode
		token       string
		left, right int
	}{
		{j.BinOpShl, "<<", 1, 13}, {j.BinOpShl, "<<", 1, 14}, {j.BinOpShl, "<<", 1, 17},
		{j.BinOpUShr, ">>>", -1, 13}, {j.BinOpUShr, ">>>", -1, 12}, {j.BinOpUShr, ">>>", -1, 9},
	} {
		b := &j.EBinary{Op: v.op, Left: number(float64(v.left)), Right: number(float64(v.right))}
		folded := j.FoldBinaryOperator(logger.Loc{}, b).Data.(*j.ENumber).Value
		before := strconv.Itoa(v.left) + v.token + strconv.Itoa(v.right)
		after := strconv.FormatInt(int64(folded), 10)
		fmt.Fprintf(out, "helper\tshift-size\t%s\t%s\t%s\t%d\t%t\n", text(at(b)), before, after, len(after)-len(before), j.ShouldFoldBinaryOperatorWhenMinifying(b))
	}
	// At a zero shift the sign and minimum digit count of zero can each
	// change the decision. Also cover adjacent decimal widths on both sides.
	for _, op := range []j.OpCode{j.BinOpShl, j.BinOpUShr} {
		for p := 1.0; p <= 1e10; p *= 10 {
			for _, x := range []float64{p - 1, p, p + 1} {
				for _, sign := range []float64{-1, 1} {
					fold(op, sign*x, 0)
					fold(op, 1, sign*x)
				}
			}
		}
		for _, x := range []float64{-1, math.Copysign(0, -1), 0, 1} {
			for _, y := range []float64{8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18} {
				fold(op, x, y)
			}
		}
	}
	// The actual fold and the size estimate each mask the shift count.
	for _, op := range []j.OpCode{j.BinOpShl, j.BinOpShr, j.BinOpUShr} {
		for _, x := range []float64{-3, 1, math.MaxUint32} {
			for _, y := range []float64{-33, -32, -31, -1, 0, 1, 30, 31, 32, 33, 62, 63, 64, 65} {
				fold(op, x, y)
			}
		}
	}
	// These limits are inclusive, apply to the absolute value, and must
	// hold independently for each operand. Exercise both truncation directions.
	for _, op := range []j.OpCode{j.BinOpAdd, j.BinOpSub, j.BinOpMul} {
		limit := float64(math.MaxUint32)
		if op == j.BinOpMul {
			limit = 255
		}
		for _, x := range []float64{limit - 1, limit, limit + 1, limit - 0.5, 0.5} {
			for _, v := range []float64{x, -x} {
				fold(op, v, 1)
				fold(op, 1, v)
			}
		}
	}
	for _, x := range []float64{-1, 0, 1} {
		for _, y := range []float64{-1, math.Copysign(0, -1), 0, 1} {
			fold(j.BinOpDiv, x, y)
		}
	}
	for _, x := range []float64{-1, math.Copysign(0, -1), 0, 1, 2} {
		v := number(x)
		for _, other := range []j.Expr{number(0), number(math.Copysign(0, -1)), at(&j.EBoolean{}), at(&j.EBoolean{Value: true})} {
			compareCase(out, v, other)
			compareCase(out, other, v)
		}
		truthiness(v)
	}
	binaryCase(out, j.BinOpAdd, str("a"), str(""))
	binaryCase(out, j.BinOpAdd, str("a"), number(0))
	// The fixed decisions have no result-length test. Include less, equal
	// and greater numeric operands, as well as a non-foldable pair.
	for _, op := range []j.OpCode{j.BinOpLooseEq, j.BinOpLooseNe, j.BinOpStrictEq, j.BinOpStrictNe,
		j.BinOpBitwiseAnd, j.BinOpBitwiseOr, j.BinOpBitwiseXor, j.BinOpShr, j.BinOpLt, j.BinOpGt, j.BinOpLe, j.BinOpGe} {
		for _, x := range []float64{-1, 0, 1} {
			fold(op, x, 0)
		}
		binaryCase(out, op, id, bound)
		for _, s := range []string{"a", "b", "c", "ba", ""} {
			binaryCase(out, op, str(s), str("b"))
		}
		// Identical prefixes make the comparison depend on length alone.
		for _, s := range []string{"b", "bb", "bbb"} {
			binaryCase(out, op, str(s), str("bb"))
		}
	}
	for _, op := range []j.OpCode{j.BinOpLogicalAnd, j.BinOpLogicalOr, j.BinOpNullishCoalescing} {
		for _, v := range []j.Expr{number(0), number(1), at(j.ENullShared), id, at(&j.EArray{})} {
			binaryCase(out, op, v, bound)
		}
	}

	// Both integer casts and the canonical decimal round trip must handle
	// the endpoints, the adjacent integers, and the adjacent floating values.
	for _, x := range []float64{math.MinInt32, math.MaxInt32, 0, math.MaxUint32, 1 << 32, -1 << 32} {
		for _, v := range []float64{x - 1, math.Nextafter(x, math.Inf(-1)), x, math.Nextafter(x, math.Inf(1)), x + 1} {
			for _, base := range []int{2, 3, 9, 10, 11, 35, 36} {
				integerCase(out, v, base)
			}
			if v == math.Trunc(v) {
				conversionCase(out, str(strconv.FormatInt(int64(v), 10)))
			}
		}
	}
	for _, s := range []string{"", "-", "+", ",1", ".1", "/", "0", "1", "8", "9", ":", "-0", "-1", "-9", "-10", "-/", "-:", "10", "99", "100", "00", "01", "000"} {
		conversionCase(out, str(s))
	}
	for _, s := range []string{"", "0", "00", "000", "1", "10", "100", "0x0", "/0"} {
		v := at(&j.EBigInt{Value: s})
		conversionCase(out, v)
		truthiness(v)
		for _, pair := range [][2]string{{s, "2"}, {"2", s}} {
			equal, ok := j.CheckEqualityBigInt(pair[0], pair[1])
			fmt.Fprintf(out, "bigint\t%s\t%s\t%t\t%t\n", pair[0], pair[1], equal, ok)
		}
	}
	// Lengths zero, one and two cover the first element, the last element
	// and the one-statement IIFE rule. Vary argument counts separately.
	for n := 0; n <= 2; n++ {
		items := []j.Expr{number(1), number(2)}[:n]
		props := []j.Property{{Key: str("a"), ValueOrNil: number(1)}, {Key: str("b"), ValueOrNil: number(2)}}[:n]
		for _, a := range []j.Expr{at(&j.EArray{Items: items}), at(&j.EObject{Properties: props})} {
			conversionCase(out, a)
			concatCase(out, a, str("x"), j.StringAdditionNormal)
			concatCase(out, str("x"), a, j.StringAdditionNormal)
		}
		for _, target := range []j.Expr{at(&j.EFunction{}), at(&j.EArrow{})} {
			unusedCase(out, at(&j.ECall{Target: target, Args: items}), 0)
		}
		for m := 0; m <= 2; m++ {
			missing := j.Arg{Binding: j.Binding{Data: &j.BMissing{}}}
			args := []j.Arg{missing, missing}[:n]
			stmts := []j.Stmt{{Data: &j.SExpr{Value: id}}, {Data: &j.SEmpty{}}}[:m]
			body := j.FnBody{Block: j.SBlock{Stmts: stmts}}
			empty := []j.Stmt{{Data: &j.SEmpty{}}, {Data: &j.SEmpty{}}}[:m]
			fn := j.Fn{Args: args, Body: j.FnBody{Block: j.SBlock{Stmts: empty}}}
			unusedCase(out, at(&j.ECall{Target: at(&j.EFunction{Fn: fn})}), 0)
			unusedCase(out, at(&j.ECall{Target: at(&j.EArrow{Args: args, Body: body})}), 0)
			y := at(&j.ECall{Target: bound, Args: items})
			z := at(&j.ECall{Target: bound, Args: []j.Expr{number(1), number(2)}[:m]})
			compareCase(out, y, z)
			z.Data.(*j.ECall).Args = []j.Expr{number(3), number(2)}[:m]
			e := &j.EIf{Test: bound, Yes: y, No: z}
			input := at(e)
			fmt.Fprintf(out, "helper\tif\t%s\t0\t%s\n", text(input), text(ctx.MangleIfExpr(input.Loc, e, 0)))
		}
		parts := []j.TemplatePart{{Value: id, TailCooked: []uint16{'t'}}, {Value: bound}}[:n]
		tpl := at(&j.ETemplate{HeadCooked: []uint16{'h'}, Parts: parts})
		concatCase(out, tpl, str("!"), j.StringAdditionNormal)
		for _, s := range []string{"", "x", "xy"} {
			v := str(s)
			if n == 0 {
				unusedCase(out, at(&j.EBinary{Op: j.BinOpAdd, Left: id, Right: v, IsParenthesized: true}), 0)
				truthiness(v)
				typeof := at(&j.EUnary{Op: j.UnOpTypeof, Value: id})
				concatCase(out, v, typeof, j.StringAdditionNormal)
				concatCase(out, typeof, v, j.StringAdditionNormal)
			}
			for _, suffix := range [][]j.TemplatePart{nil, {{Value: id}}} {
				p := append(append([]j.TemplatePart{}, parts...), j.TemplatePart{Value: v})
				t := &j.ETemplate{HeadCooked: []uint16{'h'}, Parts: append(p, suffix...)}
				x := at(t)
				fmt.Fprintf(out, "helper\tinline\t%s\t%s\n", text(x), text(j.InlinePrimitivesIntoTemplate(x.Loc, t)))
			}
		}
	}
	for _, v := range []float64{-1, 0, 1} {
		test := bin(j.BinOpStrictEq, bin(j.BinOpUShr, id, number(0)), number(v))
		fmt.Fprintf(out, "helper\tboolean\t%s\t%t\t%s\n", text(test), ctx.ExprCanBeRemovedIfUnused(test), text(ctx.SimplifyBooleanExpr(test)))
	}

	// A leading minus needs at least one digit. "-0" parses but fails
	// the canonical round trip. Keep these inputs readable in the transcript.
	for _, s := range []string{"-0", "-1", "-2", "-3", "-4", "-5", "-6", "-7", "-8", "-9", "-", "-10", "--1", "5", ""} {
		result := floatResult(j.StringToEquivalentNumberValue(utf16.Encode([]rune(s))))
		fmt.Fprintf(out, "helper\tdecimal\t%s\t%s\n", s, result)
	}
}
