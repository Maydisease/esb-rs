package main

// Cases for "js_ast_helpers.go". Expressions are written as text so that the
// Rust test can build the same ones: "<loc>:<kind>" followed by the fields of
// the node in parentheses. See "ser" for the format.

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"math"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

func b2i(b bool) int {
	if b {
		return 1
	}
	return 0
}

func serAll(sb *strings.Builder, exprs []js_ast.Expr) {
	for _, expr := range exprs {
		sb.WriteByte(',')
		ser(sb, expr)
	}
}

func ser(sb *strings.Builder, expr js_ast.Expr) {
	fmt.Fprintf(sb, "%d:", expr.Loc.Start)
	switch e := expr.Data.(type) {
	case *js_ast.EMissing:
		sb.WriteString("missing")
	case *js_ast.ENull:
		sb.WriteString("null")
	case *js_ast.EUndefined:
		sb.WriteString("undef")
	case *js_ast.EThis:
		sb.WriteString("this")
	case *js_ast.EBoolean:
		fmt.Fprintf(sb, "bool(%d)", b2i(e.Value))
	case *js_ast.ENumber:
		fmt.Fprintf(sb, "num(%016x)", math.Float64bits(e.Value))
	case *js_ast.EBigInt:
		fmt.Fprintf(sb, "big(%s)", e.Value)
	case *js_ast.EString:
		parts := make([]string, len(e.Value))
		for i, c := range e.Value {
			parts[i] = fmt.Sprintf("%x", c)
		}
		fmt.Fprintf(sb, "str(%s)", strings.Join(parts, "."))
	case *js_ast.EIdentifier:
		fmt.Fprintf(sb, "id(%d)", e.Ref.InnerIndex)
	case *js_ast.ERegExp:
		fmt.Fprintf(sb, "re(%s)", hex.EncodeToString([]byte(e.Value)))
	case *js_ast.EUnary:
		fmt.Fprintf(sb, "un(%d,", e.Op)
		ser(sb, e.Value)
		sb.WriteByte(')')
	case *js_ast.EBinary:
		fmt.Fprintf(sb, "bin(%d,%d,", e.Op, b2i(e.IsParenthesized))
		ser(sb, e.Left)
		sb.WriteByte(',')
		ser(sb, e.Right)
		sb.WriteByte(')')
	case *js_ast.EIf:
		sb.WriteString("if(")
		ser(sb, e.Test)
		serAll(sb, []js_ast.Expr{e.Yes, e.No})
		sb.WriteByte(')')
	case *js_ast.EDot:
		fmt.Fprintf(sb, "dot(%s,%d,%d,", e.Name, e.OptionalChain, b2i(e.IsSymbolInstance))
		ser(sb, e.Target)
		sb.WriteByte(')')
	case *js_ast.EIndex:
		fmt.Fprintf(sb, "idx(%d,%d,", e.OptionalChain, b2i(e.IsSymbolInstance))
		ser(sb, e.Target)
		serAll(sb, []js_ast.Expr{e.Index})
		sb.WriteByte(')')
	case *js_ast.ECall:
		fmt.Fprintf(sb, "call(%d,", e.OptionalChain)
		ser(sb, e.Target)
		serAll(sb, e.Args)
		sb.WriteByte(')')
	case *js_ast.EArray:
		sb.WriteString("arr(")
		serAll(sb, e.Items)
		sb.WriteByte(')')
	case *js_ast.EObject:
		sb.WriteString("obj()")
	case *js_ast.EFunction:
		sb.WriteString("fn()")
	case *js_ast.EArrow:
		sb.WriteString("arrow()")
	case *js_ast.ETemplate:
		sb.WriteString("tpl()")
	case *js_ast.EAnnotation:
		fmt.Fprintf(sb, "ann(%d,", e.Flags)
		ser(sb, e.Value)
		sb.WriteByte(')')
	case *js_ast.EInlinedEnum:
		sb.WriteString("enum(")
		ser(sb, e.Value)
		sb.WriteByte(')')
	case *js_ast.ESpread:
		sb.WriteString("spread(")
		ser(sb, e.Value)
		sb.WriteByte(')')
	default:
		fmt.Fprintf(sb, "?%T", e)
	}
}

func text(expr js_ast.Expr) string {
	if expr.Data == nil {
		return "-"
	}
	var sb strings.Builder
	ser(&sb, expr)
	return sb.String()
}

type gen struct {
	r   *rng
	loc int32
}

func (g *gen) n(n int) int { return int(g.r.next() % uint64(n)) }

func (g *gen) at(data js_ast.E) js_ast.Expr {
	g.loc++
	return js_ast.Expr{Loc: logger.Loc{Start: g.loc}, Data: data}
}

var unaryOps = []js_ast.OpCode{js_ast.UnOpNot, js_ast.UnOpNot, js_ast.UnOpNot, js_ast.UnOpTypeof, js_ast.UnOpTypeof, js_ast.UnOpVoid, js_ast.UnOpNeg,
	js_ast.UnOpPos, js_ast.UnOpCpl, js_ast.UnOpDelete, js_ast.UnOpPreInc, js_ast.UnOpPostDec}
var equalityOps = []js_ast.OpCode{js_ast.BinOpLooseEq, js_ast.BinOpLooseNe, js_ast.BinOpStrictEq, js_ast.BinOpStrictNe}
var numbers = []float64{0, math.Copysign(0, -1), 1, -1.5, math.NaN(), math.Inf(1), 123}
var strs = []string{"", "a", "undefined", "undefined", "u", "abc"}
var bigints = []string{"0", "1", "0x0", "00", "123", "0b1"}

func (g *gen) expr(depth int) js_ast.Expr {
	kind := g.n(30)
	if depth <= 0 && kind >= 13 {
		kind = g.n(13)
	}
	switch kind {
	case 0:
		return g.at(js_ast.ENullShared)
	case 1:
		return g.at(js_ast.EUndefinedShared)
	case 2, 3:
		return g.at(&js_ast.EBoolean{Value: g.n(2) == 0})
	case 4, 5:
		return g.at(&js_ast.ENumber{Value: numbers[g.n(len(numbers))]})
	case 6:
		return g.at(&js_ast.EBigInt{Value: bigints[g.n(len(bigints))]})
	case 7, 8:
		value := []uint16{}
		for _, c := range strs[g.n(len(strs))] {
			value = append(value, uint16(c))
		}
		return g.at(&js_ast.EString{Value: value})
	case 9, 10:
		return g.at(&js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: uint32(g.n(4))}})
	case 11:
		return g.at([]js_ast.E{&js_ast.EFunction{}, &js_ast.EArrow{}, &js_ast.ERegExp{Value: "/x/"}, &js_ast.ETemplate{}, &js_ast.EObject{},
			js_ast.EThisShared, js_ast.EMissingShared}[g.n(7)])
	case 12:
		return g.at(&js_ast.EArray{})
	case 13, 14, 15, 16:
		return g.at(&js_ast.EUnary{Op: unaryOps[g.n(len(unaryOps))], Value: g.expr(depth - 1)})
	case 17, 18, 19:
		return g.at(&js_ast.EBinary{Op: equalityOps[g.n(4)], Left: g.expr(depth - 1), Right: g.expr(depth - 1), IsParenthesized: g.n(3) == 0})
	case 20, 21, 22, 23:
		op := js_ast.OpCode(int(js_ast.BinOpAdd) + g.n(int(js_ast.BinOpLogicalAndAssign-js_ast.BinOpAdd)+1))
		return g.at(&js_ast.EBinary{Op: op, Left: g.expr(depth - 1), Right: g.expr(depth - 1), IsParenthesized: g.n(3) == 0})
	case 24:
		return g.at(&js_ast.EIf{Test: g.expr(depth - 1), Yes: g.expr(depth - 1), No: g.expr(depth - 1)})
	case 25:
		return g.at(&js_ast.EDot{Target: g.expr(depth - 1), Name: "x", OptionalChain: js_ast.OptionalChain(g.n(3)), IsSymbolInstance: g.n(4) == 0})
	case 26:
		return g.at(&js_ast.EIndex{Target: g.expr(depth - 1), Index: g.expr(depth - 1), OptionalChain: js_ast.OptionalChain(g.n(3)), IsSymbolInstance: g.n(4) == 0})
	case 27:
		args := []js_ast.Expr{}
		for i, n := 0, g.n(3); i < n; i++ {
			args = append(args, g.expr(depth-1))
		}
		return g.at(&js_ast.ECall{Target: g.expr(depth - 1), Args: args, OptionalChain: js_ast.OptionalChain(g.n(3))})
	case 28:
		return g.at(&js_ast.EAnnotation{Value: g.expr(depth - 1), Flags: js_ast.AnnotationFlags(g.n(2))})
	default:
		if g.n(2) == 0 {
			return g.at(&js_ast.EInlinedEnum{Value: g.expr(depth - 1), Comment: "c"})
		}
		return g.at(&js_ast.EArray{Items: []js_ast.Expr{g.expr(depth - 1), g.at(&js_ast.ESpread{Value: g.expr(depth - 1)})}})
	}
}

func helperCases(out *bufio.Writer, r *rng) {
	g := &gen{r: r}
	for i := 0; i < 2000; i++ {
		g.loc = 0
		a := g.expr(1 + g.n(4))
		b := g.expr(1 + g.n(3))
		in, in2 := text(a), text(b)

		fmt.Fprintf(out, "not\t%s\t%s\n", in, text(js_ast.Not(a)))

		result, ok := js_ast.MaybeSimplifyNot(a)
		fmt.Fprintf(out, "simplify_not\t%s\t%t\t%s\n", in, ok, text(result))

		typeof, typeofOK := js_ast.TypeofWithoutSideEffects(a.Data)
		if !typeofOK {
			typeof = "-"
		}
		fmt.Fprintf(out, "info\t%s\t%d\t%t\t%s\t%t\t%t\t%t\n", in, js_ast.KnownPrimitiveType(a.Data), js_ast.IsPrimitiveLiteral(a.Data), typeof,
			js_ast.IsPropertyAccess(a), js_ast.IsOptionalChain(a), js_ast.IsSymbolInstance(a.Data))

		fmt.Fprintf(out, "pair\t%s\t%s\t%d\t%t\n", in, in2, js_ast.MergedKnownPrimitiveTypes(a, b), js_ast.CanChangeStrictToLoose(a, b))

		// An equality comparison where one side is often a primitive or a "typeof"
		left, right := a, b
		switch g.n(4) {
		case 0:
			right = g.at(&js_ast.EBoolean{Value: g.n(2) == 0})
		case 1:
			left = g.at(&js_ast.EUnary{Op: js_ast.UnOpTypeof, Value: a})
			right = g.at(&js_ast.EString{Value: []uint16{'u', 'n', 'd', 'e', 'f', 'i', 'n', 'e', 'd'}})
		}
		if g.n(2) == 0 {
			left, right = right, left
		}
		binary := &js_ast.EBinary{Op: equalityOps[g.n(4)], Left: left, Right: right}
		features := compat.JSFeature(0)
		if g.n(4) == 0 {
			features = compat.TypeofExoticObjectIsObject
		}
		binaryText := text(js_ast.Expr{Loc: logger.Loc{Start: 999}, Data: binary})
		result, ok = js_ast.MaybeSimplifyEqualityComparison(logger.Loc{Start: 999}, binary, features)
		fmt.Fprintf(out, "eq\t%s\t%d\t%t\t%s\n", binaryText, b2i(features != 0), ok, text(result))

		op := []js_ast.OpCode{js_ast.BinOpComma, js_ast.BinOpLogicalAnd, js_ast.BinOpLogicalOr, js_ast.BinOpBitwiseOr}[g.n(4)]
		fmt.Fprintf(out, "join\t%d\t%s\t%s\t%s\n", op, in, in2, text(js_ast.JoinWithLeftAssociativeOp(op, a, b)))

		x, y := a, b
		if g.n(4) == 0 {
			x = js_ast.Expr{}
		}
		if g.n(4) == 0 {
			y = js_ast.Expr{}
		}
		fmt.Fprintf(out, "comma\t%s\t%s\t%s\t%s\t%s\n", text(x), text(y), in, text(js_ast.JoinWithComma(x, y)),
			text(js_ast.JoinAllWithComma([]js_ast.Expr{x, y, a})))

		fmt.Fprintf(out, "assign\t%s\t%s\t%s\n", in, in2, text(js_ast.Assign(a, b)))
	}

	for _, pair := range [][2]string{{"0", "0"}, {"1", "0"}, {"0x0", "0"}, {"00", "0"}, {"0", "0b0"}, {"12", "13"}, {"", ""}, {"1", ""}, {"0x1", "0x1"}, {"01", "1"}} {
		equal, ok := js_ast.CheckEqualityBigInt(pair[0], pair[1])
		fmt.Fprintf(out, "bigint\t%s\t%s\t%t\t%t\n", pair[0], pair[1], equal, ok)
	}
}
