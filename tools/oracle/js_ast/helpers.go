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
	case *js_ast.EImportIdentifier:
		sb.WriteString("imported")
	case *js_ast.EClass:
		sb.WriteString("class")
	case *js_ast.EImportMeta:
		sb.WriteString("meta")
	case *js_ast.EThis:
		sb.WriteString("this")
	case *js_ast.EBoolean:
		fmt.Fprintf(sb, "bool(%d)", b2i(e.Value))
	case *js_ast.ENumber:
		fmt.Fprintf(sb, "num(%016x)", math.Float64bits(e.Value))
	case *js_ast.EBigInt:
		fmt.Fprintf(sb, "big(%s)", e.Value)
	case *js_ast.EString:
		if e.PreferTemplate {
			fmt.Fprintf(sb, "ticks(%s)", units(e.Value))
		} else {
			fmt.Fprintf(sb, "str(%s)", units(e.Value))
		}
	case *js_ast.EIdentifier:
		if e.MustKeepDueToWithStmt || e.CanBeRemovedIfUnused {
			fmt.Fprintf(sb, "ident(%d,%d,%d)", e.Ref.InnerIndex, b2i(e.MustKeepDueToWithStmt), b2i(e.CanBeRemovedIfUnused))
		} else {
			fmt.Fprintf(sb, "id(%d)", e.Ref.InnerIndex)
		}
	case *js_ast.ERegExp:
		fmt.Fprintf(sb, "re(%s)", hex.EncodeToString([]byte(e.Value)))
	case *js_ast.EUnary:
		if e.WasOriginallyTypeofIdentifier {
			sb.WriteString("typeof(")
		} else {
			fmt.Fprintf(sb, "un(%d,", e.Op)
		}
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
		fmt.Fprintf(sb, "dot(%s,%d,%d,", e.Name, e.OptionalChain, b2i(e.IsSymbolInstance)+2*b2i(e.CanBeRemovedIfUnused)+4*b2i(e.CallCanBeUnwrappedIfUnused))
		ser(sb, e.Target)
		sb.WriteByte(')')
	case *js_ast.EIndex:
		fmt.Fprintf(sb, "idx(%d,%d,", e.OptionalChain, b2i(e.IsSymbolInstance))
		ser(sb, e.Target)
		serAll(sb, []js_ast.Expr{e.Index})
		sb.WriteByte(')')
	case *js_ast.ECall:
		if e.CanBeUnwrappedIfUnused {
			fmt.Fprintf(sb, "pure(%d,", e.OptionalChain)
		} else {
			fmt.Fprintf(sb, "call(%d,", e.OptionalChain)
		}
		ser(sb, e.Target)
		serAll(sb, e.Args)
		sb.WriteByte(')')
	case *js_ast.EArray:
		if e.IsSingleLine {
			sb.WriteString("line(")
		} else {
			sb.WriteString("arr(")
		}
		serAll(sb, e.Items)
		sb.WriteByte(')')
	case *js_ast.EObject:
		sb.WriteString("obj(")
		for _, p := range e.Properties {
			fmt.Fprintf(sb, ",%d,%d,", p.Kind, p.Flags)
			ser(sb, p.Key)
			sb.WriteByte(',')
			sb.WriteString(text(p.ValueOrNil))
		}
		sb.WriteByte(')')
	case *js_ast.ENew:
		fmt.Fprintf(sb, "new(%d,", b2i(e.CanBeUnwrappedIfUnused))
		ser(sb, e.Target)
		serAll(sb, e.Args)
		sb.WriteByte(')')
	case *js_ast.EFunction:
		if len(e.Fn.Args) == 0 && len(e.Fn.Body.Block.Stmts) == 0 {
			sb.WriteString("fn()")
		} else {
			fmt.Fprintf(sb, "function(%d,%d)", len(e.Fn.Args), len(e.Fn.Body.Block.Stmts))
		}
	case *js_ast.EArrow:
		if len(e.Args) == 0 && len(e.Body.Block.Stmts) == 0 && !e.IsAsync {
			sb.WriteString("arrow()")
		} else {
			fmt.Fprintf(sb, "body(%d,%d,%d", b2i(e.IsAsync), b2i(e.PreferExpr), len(e.Args))
			for _, stmt := range e.Body.Block.Stmts {
				switch s := stmt.Data.(type) {
				case *js_ast.SExpr:
					fmt.Fprintf(sb, ",expr,%s", text(s.Value))
				case *js_ast.SReturn:
					fmt.Fprintf(sb, ",return,%s", text(s.ValueOrNil))
				case *js_ast.SEmpty:
					sb.WriteString(",empty,-")
				default:
					panic("unknown arrow statement")
				}
			}
			sb.WriteByte(')')
		}
	case *js_ast.ETemplate:
		if e.TagOrNil.Data == nil && !e.CanBeUnwrappedIfUnused && e.HeadLoc.Start == 0 && len(e.HeadCooked) == 0 && len(e.Parts) == 0 {
			sb.WriteString("tpl()")
			break
		}
		fmt.Fprintf(sb, "tpl(%s,%d,%d,%s", text(e.TagOrNil), b2i(e.CanBeUnwrappedIfUnused), e.HeadLoc.Start, units(e.HeadCooked))
		for _, p := range e.Parts {
			fmt.Fprintf(sb, ",%d,%s,", p.TailLoc.Start, units(p.TailCooked))
			ser(sb, p.Value)
		}
		sb.WriteByte(')')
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
		panic(fmt.Sprintf("unhandled expression %T", e))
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

func units(value []uint16) string {
	parts := make([]string, len(value))
	for i, c := range value {
		parts[i] = fmt.Sprintf("%x", c)
	}
	return strings.Join(parts, ".")
}

var ctx = js_ast.MakeHelperContext(func(ref ast.Ref) bool { return ref.InnerIndex%2 == 1 })

func unusedCase(out *bufio.Writer, a js_ast.Expr, features compat.JSFeature) {
	in := text(a)
	fmt.Fprintf(out, "helper\tunused\t%s\t%d\t%s\n", in, features, text(ctx.SimplifyUnusedExpr(a, features)))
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
	unusedCases(out)
	conversionCases(out)
	binaryCases(out)
	stringCases(out)
	effectCases(out)
	booleanCases(out)
	removalCases(out)
	mangleCases(out)
	boundaryCases(out)
}

func unusedCases(out *bufio.Writer) {
	g := &gen{r: &rng{state: 971}}
	at := g.at
	id := at(&js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: 1}})
	bound := at(&js_ast.EIdentifier{})
	call := at(&js_ast.ECall{Target: id})
	str := at(&js_ast.EString{Value: []uint16{'x'}})
	spread := at(&js_ast.ESpread{Value: bound})
	add := func(l, r js_ast.Expr) js_ast.Expr {
		return at(&js_ast.EBinary{Op: js_ast.BinOpAdd, Left: l, Right: r, IsParenthesized: true})
	}
	for _, a := range []js_ast.Expr{
		id, bound, at(&js_ast.EImportMeta{}), at(&js_ast.EIdentifier{MustKeepDueToWithStmt: true}), at(&js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: 1}, CanBeRemovedIfUnused: true}),
		at(&js_ast.EUnary{Op: js_ast.UnOpTypeof, Value: id, WasOriginallyTypeofIdentifier: true}),
		at(&js_ast.EUnary{Op: js_ast.UnOpTypeof, Value: id}),
		at(&js_ast.EUnary{Op: js_ast.UnOpNeg, Value: at(&js_ast.EBigInt{Value: "123"})}),
		add(str, call), add(call, str), add(call, at(&js_ast.EString{})), add(add(str, id), str), add(add(str, call), bound),
		at(&js_ast.ECall{Target: at(&js_ast.EFunction{})}), at(&js_ast.ECall{Target: at(&js_ast.EArrow{})}),
		at(&js_ast.ECall{Target: id, CanBeUnwrappedIfUnused: true, Args: []js_ast.Expr{spread, call, bound}}),
		at(&js_ast.ENew{Target: id, CanBeUnwrappedIfUnused: true, Args: []js_ast.Expr{spread, call, bound}}),
		at(&js_ast.ENew{Target: id, Args: []js_ast.Expr{call}}),
		at(&js_ast.EArray{Items: []js_ast.Expr{str, spread, call}}), at(&js_ast.EArray{Items: []js_ast.Expr{id, bound, call}}),
	} {
		unusedCase(out, a, 0)
	}
	for _, a := range []js_ast.Expr{bound, id, call, str} {
		for _, b := range []js_ast.Expr{bound, id, call, str} {
			unusedCase(out, at(&js_ast.EIf{Test: call, Yes: a, No: b}), 0)
			for _, op := range append(equalityOps, js_ast.BinOpComma) {
				unusedCase(out, at(&js_ast.EBinary{Op: op, Left: a, Right: b}), 0)
			}
			props := []js_ast.Property{{Key: id, ValueOrNil: a, Flags: js_ast.PropertyIsComputed}, {Key: str, ValueOrNil: b}}
			unusedCase(out, at(&js_ast.EObject{Properties: props}), 0)
			unusedCase(out, at(&js_ast.EObject{Properties: append(props, js_ast.Property{Kind: js_ast.PropertySpread, Key: bound, ValueOrNil: id})}), 0)
			parts := []js_ast.TemplatePart{{Value: a}, {Value: b}, {Value: str}, {Value: call}}
			for i := 0; i < 3; i++ {
				t := &js_ast.ETemplate{Parts: parts, HeadCooked: []uint16{0xd800}}
				if i > 0 {
					t.TagOrNil = id
					t.CanBeUnwrappedIfUnused = i == 2
				}
				unusedCase(out, at(t), 0)
			}
		}
	}
}

func floatResult(n float64, ok bool) string {
	if !ok {
		return "-"
	}
	return fmt.Sprintf("%016x", math.Float64bits(n))
}

func integerCase(out *bufio.Writer, x float64, radix int) {
	s, ok := js_ast.TryToStringOnNumberSafely(x, radix)
	if !ok {
		s = "-"
	}
	fmt.Fprintf(out, "helper\tint\t%016x\t%d\t%d\t%d\t%t\t%s\n", math.Float64bits(x), js_ast.ToInt32(x), js_ast.ToUint32(x), radix, ok, s)
}

func conversionCase(out *bufio.Writer, a js_ast.Expr) {
	s, ok := js_ast.ToStringWithoutSideEffects(a.Data)
	num := "-"
	if str, isStr := a.Data.(*js_ast.EString); isStr {
		num = floatResult(js_ast.StringToEquivalentNumberValue(str.Value))
	}
	fmt.Fprintf(out, "helper\tconvert\t%s\t%s\t%t\t%x\t%s\n", text(a), floatResult(js_ast.ToNumberWithoutSideEffects(a.Data)), ok, s, num)
}

func conversionCases(out *bufio.Writer) {
	g := &gen{r: &rng{state: 67625}}
	at := g.at
	floats := append(numbers, math.Inf(-1), math.SmallestNonzeroFloat64, math.MaxFloat64, -2147483648, -2147483648.5, 2147483647, 2147483648, 4294967295, 4294967296, 4294967297, -6442450944, 1e30, -1e30, 255, 256, 24, 31, 32, 10, 1000)
	for i := 0; i < 2000; i++ {
		x := math.Float64frombits(g.r.next())
		if i < len(floats)*5 {
			x = floats[i/5]
		} else if i%2 == 0 {
			x = float64(int32(g.r.next()))
		}
		radix := []int{2, 8, 10, 16, 36}[i%5]
		integerCase(out, x, radix)
	}

	for _, s := range []string{"", "0", "-0", "-", "1", "-1", "+1", "01", "-01", " 0", "1.0", "1e5", "2147483647", "2147483648", "-2147483648", "-2147483649", "4294967296", "9999999999999999999999999"} {
		v := []uint16{}
		for _, c := range s {
			v = append(v, uint16(c))
		}
		conversionCase(out, at(&js_ast.EString{Value: v}))
	}
	conversionCase(out, at(&js_ast.EString{Value: []uint16{0xd800}}))
	for _, d := range []js_ast.E{&js_ast.EString{}, &js_ast.ERegExp{Value: "/\xff/"}, &js_ast.EIdentifier{}} {
		a := at(d)
		conversionCase(out, a)
		conversionCase(out, at(&js_ast.EDot{Name: "constructor", Target: a}))
	}
	for i := 0; i < 1000; i++ {
		g.loc = 0
		conversionCase(out, g.expr(3))
	}
	for _, x := range floats {
		for _, y := range []float64{0, 1, 3, 24, 31, 255, 256, -1, 4294967295, 4294967296} {
			for _, op := range []js_ast.OpCode{js_ast.BinOpAdd, js_ast.BinOpSub, js_ast.BinOpMul, js_ast.BinOpDiv, js_ast.BinOpShl, js_ast.BinOpUShr} {
				g.loc = 0
				b := &js_ast.EBinary{Op: op, Left: at(&js_ast.ENumber{Value: x}), Right: at(&js_ast.ENumber{Value: y})}
				fmt.Fprintf(out, "helper\tminify\t%s\t%t\n", text(at(b)), js_ast.ShouldFoldBinaryOperatorWhenMinifying(b))
			}
		}
	}
}

func optionalBool(v, ok bool) string {
	if !ok {
		return "-"
	}
	return fmt.Sprint(v)
}

func binaryCase(out *bufio.Writer, op js_ast.OpCode, a, b js_ast.Expr) {
	e := &js_ast.EBinary{Op: op, Left: a, Right: b, IsParenthesized: true}
	loc := logger.Loc{Start: 777}
	fmt.Fprintf(out, "helper\tfold\t%s\t%t\t%s\n", text(js_ast.Expr{Data: e, Loc: loc}), js_ast.ShouldFoldBinaryOperatorWhenMinifying(e), text(js_ast.FoldBinaryOperator(loc, e)))
}

func compareCase(out *bufio.Writer, a, b js_ast.Expr) {
	fmt.Fprintf(out, "helper\tcompare\t%s\t%s\t%s\t%s\t%t\n", text(a), text(b), optionalBool(js_ast.CheckEqualityIfNoSideEffects(a.Data, b.Data, js_ast.LooseEquality)), optionalBool(js_ast.CheckEqualityIfNoSideEffects(a.Data, b.Data, js_ast.StrictEquality)), js_ast.ValuesLookTheSame(a.Data, b.Data))
}

func binaryCases(out *bufio.Writer) {
	g := &gen{r: &rng{state: 0x7891}}
	at := g.at
	id := at(&js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: 1}})
	other := at(&js_ast.EIdentifier{})
	null, undef := at(js_ast.ENullShared), at(js_ast.EUndefinedShared)
	values := []js_ast.Expr{null, undef, at(&js_ast.EBoolean{}), at(&js_ast.EBoolean{Value: true}), id, other,
		at(&js_ast.EString{}), at(&js_ast.EString{Value: []uint16{0xd800}}), at(&js_ast.EString{Value: []uint16{0xd800, 0xdc00}}), at(&js_ast.EString{Value: []uint16{0xffff}}),
		at(&js_ast.EBigInt{Value: "1"}), at(&js_ast.EBigInt{Value: "2"}), at(&js_ast.EBigInt{Value: "0x1"}),
		at(&js_ast.EInlinedEnum{Value: null}), at(&js_ast.EAnnotation{Value: undef})}
	for _, n := range numbers {
		values = append(values, at(&js_ast.ENumber{Value: n}))
	}

	for _, a := range values {
		for _, b := range values {
			compareCase(out, a, b)
		}
	}
	for i := 0; i < 600; i++ {
		g.loc = 0
		a, b := g.expr(3), g.expr(2)
		compareCase(out, a, b)
		compareCase(out, a, a)
	}
	for _, x := range []js_ast.Expr{id, other, at(&js_ast.EInlinedEnum{Value: id})} {
		for chain := js_ast.OptionalChainNone; chain <= js_ast.OptionalChainContinue; chain++ {
			for depth := 1; depth <= 5; depth++ {
				for offset := 0; offset < 3; offset++ {
					a := id
					for i := 0; i < depth; i++ {
						switch (i + offset) % 3 {
						case 0:
							a = at(&js_ast.ECall{Target: a, OptionalChain: chain})
						case 1:
							a = at(&js_ast.EDot{Target: a, Name: "x", OptionalChain: chain})
						case 2:
							a = at(&js_ast.EIndex{Target: a, Index: other, OptionalChain: chain})
						}
					}
					in := text(a)
					ok := js_ast.TryToInsertOptionalChain(x, a)
					fmt.Fprintf(out, "helper\tchain\t%s\t%s\t%t\t%s\n", text(x), in, ok, text(a))
				}
			}
		}
	}
	for _, op := range equalityOps {
		for i := 0; i < 64; i++ {
			l, r := id, id
			x, y := null, undef
			if i&1 != 0 {
				x, y = y, x
			}
			if i&2 != 0 {
				l, x = x, l
			}
			if i&4 != 0 {
				r, y = y, r
			}
			if i&8 != 0 {
				r = other
			}
			if i&16 != 0 {
				x = null
			}
			op2 := op
			if i&32 != 0 {
				op2 = js_ast.BinOpSub
			}
			a, b := at(&js_ast.EBinary{Op: op, Left: l, Right: x}), at(&js_ast.EBinary{Op: op2, Left: r, Right: y})
			u, v, ok := js_ast.IsBinaryNullAndUndefined(a, b, op)
			fmt.Fprintf(out, "helper\tnullpair\t%s\t%s\t%d\t%t\t%s\t%s\n", text(a), text(b), op, ok, text(u), text(v))
		}
	}
	for op := js_ast.BinOpAdd; op <= js_ast.BinOpLogicalAndAssign; op++ {
		if op == js_ast.BinOpLogicalAnd || op == js_ast.BinOpLogicalOr || op == js_ast.BinOpNullishCoalescing {
			continue
		}
		for _, v := range values {
			binaryCase(out, op, v, id)
		}
		for _, a := range values[6:10] {
			for _, b := range values[6:10] {
				binaryCase(out, op, a, b)
			}
		}
		for _, x := range []float64{-32, -1, 0, 3, 4.5, 0xffffffff} {
			for _, y := range []float64{-1, 1, 3, 31, 32, 33} {
				binaryCase(out, op, at(&js_ast.ENumber{Value: x}), at(&js_ast.ENumber{Value: y}))
			}
		}
	}
}

func concatCase(out *bufio.Writer, a, b js_ast.Expr, kind js_ast.StringAdditionKind) {
	fmt.Fprintf(out, "helper\tconcat\t%s\t%s\t%d\t%s\n", text(a), text(b), kind, text(js_ast.FoldStringAddition(a, b, kind)))
}

func stringCases(out *bufio.Writer) {
	g := &gen{r: &rng{state: 0x83412}}
	at := g.at
	id := at(&js_ast.EIdentifier{})
	str := at(&js_ast.EString{Value: []uint16{0xd800, 'a'}})
	num := at(&js_ast.ENumber{Value: 3})
	re := at(&js_ast.ERegExp{Value: "/\xfe/"})
	values := []js_ast.Expr{str, id, num, re, at(&js_ast.EString{}), at(&js_ast.EString{Value: []uint16{'z'}, PreferTemplate: true}), at(js_ast.ENullShared), at(js_ast.EUndefinedShared), at(&js_ast.EObject{}),
		at(&js_ast.EInlinedEnum{Value: num}), at(&js_ast.EInlinedEnum{Value: str}), at(&js_ast.EInlinedEnum{Value: id}), at(&js_ast.EUnary{Op: js_ast.UnOpTypeof, Value: id}),
		at(&js_ast.EArray{}), at(&js_ast.EArray{Items: []js_ast.Expr{str, num, at(js_ast.ENullShared), at(js_ast.EUndefinedShared), re}}), at(&js_ast.EArray{Items: []js_ast.Expr{num, id}})}
	for _, n := range numbers {
		values = append(values, at(&js_ast.ENumber{Value: n}))
	}
	template := func(args []js_ast.Expr, tag bool) js_ast.Expr {
		t := &js_ast.ETemplate{HeadLoc: logger.Loc{Start: 14}, HeadCooked: []uint16{'a', 0xdc00}}
		if tag {
			t.TagOrNil = id
		}
		for i, x := range args {
			t.Parts = append(t.Parts, js_ast.TemplatePart{Value: x, TailCooked: []uint16{uint16(i + 65)}, TailLoc: logger.Loc{Start: int32(i + 20)}})
		}
		a := at(t)
		fmt.Fprintf(out, "helper\tinline\t%s\t%s\n", text(a), text(js_ast.InlinePrimitivesIntoTemplate(a.Loc, t)))
		return a
	}
	values = append(values, template(nil, false), template([]js_ast.Expr{str, num}, false), template([]js_ast.Expr{id, str}, false), template([]js_ast.Expr{num, id}, true))
	for _, a := range values {
		for _, b := range values {
			for _, kind := range []js_ast.StringAdditionKind{js_ast.StringAdditionNormal, js_ast.StringAdditionWithNestedLeft} {
				concatCase(out, a, b, kind)
			}
		}
	}
	for i := 0; i < 500; i++ {
		g.loc = 0
		template([]js_ast.Expr{values[g.n(len(values))], g.expr(2), num, str, g.expr(1)}, i%7 == 0)
	}
	for _, x := range []float64{0, math.Copysign(0, -1), -2, math.Inf(1), math.Inf(-1), math.NaN(), 9.7, 1e300} {
		for _, y := range []float64{0, 1, 0.5, 1.7, -3, math.Inf(1), math.NaN()} {
			for _, op := range []js_ast.OpCode{js_ast.BinOpPow, js_ast.BinOpRem, js_ast.BinOpDiv} {
				binaryCase(out, op, at(&js_ast.ENumber{Value: x}), at(&js_ast.ENumber{Value: y}))
			}
		}
	}
}

func effectResult(value bool, effects js_ast.SideEffects, ok bool) string {
	if !ok {
		return "-"
	}
	return fmt.Sprintf("%t/%d", value, effects)
}

func effectCases(out *bufio.Writer) {
	g := &gen{r: &rng{state: 0xa87288}}
	at := g.at
	id := at(&js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: 1}})
	test := func(a js_ast.Expr) {
		fmt.Fprintf(out, "helper\teffect\t%s\t%s\t%s\n", text(a), effectResult(js_ast.ToNullOrUndefinedWithSideEffects(a.Data)), effectResult(js_ast.ToBooleanWithSideEffects(a.Data)))
	}
	for i := 0; i < 2000; i++ {
		g.loc = 0
		a := g.expr(4)
		test(a)
		if i < 300 {
			for _, op := range []js_ast.OpCode{js_ast.BinOpLogicalAnd, js_ast.BinOpLogicalOr, js_ast.BinOpNullishCoalescing} {
				binaryCase(out, op, a, id)
			}
		}
	}
	for op := js_ast.BinOpAdd; op <= js_ast.BinOpLogicalAndAssign; op++ {
		test(at(&js_ast.EBinary{Op: op, Left: id, Right: at(js_ast.ENullShared)}))
	}
	test(at(&js_ast.EUnary{Op: js_ast.UnOpTypeof, Value: id, WasOriginallyTypeofIdentifier: true}))
	for _, op := range []js_ast.OpCode{js_ast.UnOpPreInc, js_ast.UnOpPreDec, js_ast.UnOpPostInc, js_ast.UnOpPostDec} {
		test(at(&js_ast.EUnary{Op: op, Value: id}))
	}
}

func booleanCases(out *bufio.Writer) {
	g := &gen{r: &rng{state: 0x778822}}
	at := g.at
	id := at(&js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: 1}})
	bound := at(&js_ast.EIdentifier{})
	other := at(&js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: 3}})
	null := at(js_ast.ENullShared)
	call := at(&js_ast.ECall{Target: id})
	bin := func(op js_ast.OpCode, l, r js_ast.Expr) js_ast.Expr {
		return at(&js_ast.EBinary{Op: op, Left: l, Right: r, IsParenthesized: true})
	}
	test := func(a js_ast.Expr) {
		fmt.Fprintf(out, "helper\tboolean\t%s\t%t\t%s\n", text(a), ctx.ExprCanBeRemovedIfUnused(a), text(ctx.SimplifyBooleanExpr(a)))
		unusedCase(out, a, 0)
	}
	for i := 0; i < 2200; i++ {
		g.loc = 0
		test(g.expr(4))
	}
	test(at(&js_ast.EClass{}))
	test(at(&js_ast.EImportIdentifier{}))
	test(at(&js_ast.EImportMeta{}))
	test(at(&js_ast.EIdentifier{MustKeepDueToWithStmt: true}))
	test(at(&js_ast.EIdentifier{CanBeRemovedIfUnused: true, Ref: ast.Ref{InnerIndex: 1}}))
	test(at(&js_ast.EDot{Name: "prop", Target: id, CanBeRemovedIfUnused: true}))
	for _, v := range []js_ast.Expr{bound, id, call, null} {
		test(at(&js_ast.ECall{Target: id, CanBeUnwrappedIfUnused: true, Args: []js_ast.Expr{v}}))
		test(at(&js_ast.ENew{Target: id, CanBeUnwrappedIfUnused: true, Args: []js_ast.Expr{v}}))
		test(at(&js_ast.EArray{Items: []js_ast.Expr{at(&js_ast.ESpread{Value: at(&js_ast.EArray{Items: []js_ast.Expr{v}})})}}))
		for _, key := range []js_ast.Expr{bound, null, at(&js_ast.EIndex{Target: id, Index: call, IsSymbolInstance: true})} {
			test(at(&js_ast.EObject{Properties: []js_ast.Property{{Flags: js_ast.PropertyIsComputed, Key: key, ValueOrNil: v}}}))
		}
		for i := 0; i < 3; i++ {
			t := &js_ast.ETemplate{Parts: []js_ast.TemplatePart{{Value: v}}}
			if i > 0 {
				t.TagOrNil = id
				t.CanBeUnwrappedIfUnused = i == 2
			}
			test(at(t))
		}
	}
	for _, op := range append(equalityOps, js_ast.BinOpLt, js_ast.BinOpGt, js_ast.BinOpLe, js_ast.BinOpGe) {
		for _, s := range []string{"undefined", "u", "object"} {
			for i := 0; i < 16; i++ {
				g.loc = 10
				x := id
				if i&8 != 0 {
					x = other
				}
				a := at(&js_ast.EUnary{Op: js_ast.UnOpTypeof, Value: id, WasOriginallyTypeofIdentifier: i&1 == 0})
				str := []uint16{}
				for _, c := range s {
					str = append(str, uint16(c))
				}
				b := at(&js_ast.EString{Value: str})
				if i&2 != 0 {
					a, b = b, a
				}
				guard := bin(op, a, b)
				if i&4 != 0 {
					test(at(&js_ast.EIf{Test: guard, Yes: x, No: null}))
					test(bin(js_ast.BinOpLogicalAnd, guard, x))
				} else {
					test(at(&js_ast.EIf{Test: guard, Yes: null, No: x}))
					test(bin(js_ast.BinOpLogicalOr, guard, x))
				}
			}
		}
	}
	z := at(&js_ast.ENumber{})
	shift := bin(js_ast.BinOpUShr, call, bound)
	for _, op := range equalityOps {
		for _, v := range []js_ast.Expr{shift, bin(js_ast.BinOpLogicalAnd, shift, shift), bin(js_ast.BinOpLogicalOr, shift, bound), at(&js_ast.EIf{Test: id, Yes: shift, No: shift})} {
			test(bin(op, v, z))
		}
	}
	for _, x := range []js_ast.Expr{id, bound, at(&js_ast.EIdentifier{MustKeepDueToWithStmt: true})} {
		for _, op := range []js_ast.OpCode{js_ast.BinOpLogicalAnd, js_ast.BinOpLogicalOr} {
			eq := js_ast.BinOpLooseNe
			if op == js_ast.BinOpLogicalOr {
				eq = js_ast.BinOpLooseEq
			}
			for _, guard := range []js_ast.Expr{bin(eq, x, null), bin(eq, null, x), bin(eq, x, other)} {
				a := bin(op, guard, at(&js_ast.EDot{Target: x, Name: "p"}))
				test(a)
				unusedCase(out, a, compat.OptionalChain)
			}
		}
	}
	stmt := js_ast.Stmt{Data: &js_ast.SExpr{Value: call}}
	for _, args := range [][]js_ast.Arg{nil, {{}}} {
		for _, body := range [][]js_ast.Stmt{nil, {stmt}, {stmt, stmt}, {{Data: &js_ast.SReturn{ValueOrNil: call}}}, {{Data: &js_ast.SReturn{}}}, {{Data: &js_ast.SEmpty{}}}} {
			for _, async := range []bool{false, true} {
				arrow := &js_ast.EArrow{Args: args, IsAsync: async}
				arrow.Body.Block.Stmts = append([]js_ast.Stmt{}, body...)
				test(at(&js_ast.ECall{Target: at(arrow), OptionalChain: js_ast.OptionalChainStart}))
			}
		}
		fn := &js_ast.EFunction{}
		fn.Fn.Args = args
		test(at(&js_ast.ECall{Target: at(fn)}))
		fn.Fn.Body.Block.Stmts = []js_ast.Stmt{{Data: &js_ast.SEmpty{}}}
		test(at(&js_ast.ECall{Target: at(fn)}))
	}
}

func mangleCases(out *bufio.Writer) {
	g := &gen{r: &rng{state: 0xffab92}}
	at := g.at
	ident := func(n uint32) js_ast.Expr { return at(&js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: n}}) }
	a, b, c, d := ident(0), ident(2), ident(4), ident(6)
	unbound := ident(1)
	null, undef := at(js_ast.ENullShared), at(js_ast.EUndefinedShared)
	boolYes, boolNo := at(&js_ast.EBoolean{Value: true}), at(&js_ast.EBoolean{})
	call := func(x js_ast.Expr, args ...js_ast.Expr) js_ast.Expr { return at(&js_ast.ECall{Target: x, Args: args}) }
	bin := func(op js_ast.OpCode, l, r js_ast.Expr) js_ast.Expr {
		return at(&js_ast.EBinary{Op: op, Left: l, Right: r})
	}
	spread := func(v js_ast.Expr) js_ast.Expr { return at(&js_ast.ESpread{Value: v}) }
	array := func(items ...js_ast.Expr) js_ast.Expr { return at(&js_ast.EArray{Items: items}) }
	object := func(props ...js_ast.Property) js_ast.Expr { return at(&js_ast.EObject{Properties: props}) }
	field := js_ast.Property{Key: c, ValueOrNil: a}
	objSpread := func(v js_ast.Expr) js_ast.Property {
		return js_ast.Property{Key: b, Kind: js_ast.PropertySpread, ValueOrNil: v}
	}
	proto := at(&js_ast.EString{Value: []uint16{'_', '_', 'p', 'r', 'o', 't', 'o', '_', '_'}})
	for _, x := range []js_ast.Expr{a, null, undef, boolYes, at(&js_ast.EMissing{}), at(&js_ast.ERegExp{Value: "/x/"}), at(&js_ast.EArrow{}), at(&js_ast.EFunction{}), at(&js_ast.EBigInt{Value: "42"}), at(&js_ast.ENumber{}), proto, array(), object(), object(field), spread(a), call(a)} {
		for _, items := range [][]js_ast.Expr{nil, {spread(x)}, {a, spread(array(x, at(js_ast.EMissingShared), b)), spread(x), x}} {
			in := text(array(items...))
			result := js_ast.InlineSpreadsOfArrayLiterals(items)
			fmt.Fprintf(out, "helper\tarray\t%s\t%s\n", in, text(js_ast.Expr{Loc: logger.Loc{Start: g.loc}, Data: &js_ast.EArray{Items: result}}))
		}
		for _, special := range []js_ast.Property{field, {Kind: js_ast.PropertyGetter, Key: a, ValueOrNil: x}, {Kind: js_ast.PropertySetter, Key: b, ValueOrNil: x}, {Key: proto, ValueOrNil: x}, {Key: proto, Flags: js_ast.PropertyIsComputed, ValueOrNil: x}, {Kind: js_ast.PropertyMethod, Key: proto, ValueOrNil: x}, objSpread(x)} {
			props := []js_ast.Property{objSpread(x), field, objSpread(object(field, special, field)), field}
			in := object(props...)
			fmt.Fprintf(out, "helper\tobject\t%s\t%s\n", text(in), text(js_ast.Expr{Loc: in.Loc, Data: &js_ast.EObject{Properties: js_ast.MangleObjectSpread(props)}}))
		}
	}
	cond := func(t, y, n js_ast.Expr) js_ast.Expr { return at(&js_ast.EIf{Test: t, Yes: y, No: n}) }
	mangle := func(t, y, n js_ast.Expr, features compat.JSFeature) {
		v := cond(t, y, n)
		in := text(v)
		fmt.Fprintf(out, "helper\tif\t%s\t%d\t%s\n", in, features, text(ctx.MangleIfExpr(v.Loc, v.Data.(*js_ast.EIf), features)))
	}
	for _, t := range []js_ast.Expr{a, unbound, call(a), bin(js_ast.BinOpComma, a, b), at(&js_ast.EUnary{Op: js_ast.UnOpNot, Value: a})} {
		for _, pair := range [][2]js_ast.Expr{{b, b}, {b, c}, {boolYes, boolNo}, {boolNo, boolYes}, {a, b}, {b, a}, {cond(b, c, d), d}, {b, cond(c, b, d)},
			{c, bin(js_ast.BinOpComma, b, c)}, {bin(js_ast.BinOpComma, b, c), c}, {bin(js_ast.BinOpLogicalOr, b, c), c}, {c, bin(js_ast.BinOpLogicalAnd, b, c)},
			{call(b, c, d), call(b, a, d)}, {call(b, c, d), call(b, a, b)}, {call(b, spread(c)), call(b, spread(d))}, {call(b, c), call(b, spread(d))},
			{call(unbound, c), call(unbound, d)}, {call(b, c), call(c, d)}, {call(b, c), call(b, c, d)}, {call(b, c), at(&js_ast.ECall{Target: b, Args: []js_ast.Expr{d}, CanBeUnwrappedIfUnused: true})}} {
			mangle(t, pair[0], pair[1], 0)
		}
	}
	for _, x := range []js_ast.Expr{a, unbound, call(b)} {
		for _, op := range []js_ast.OpCode{js_ast.BinOpLooseEq, js_ast.BinOpLooseNe, js_ast.BinOpStrictNe} {
			for _, t := range []js_ast.Expr{bin(op, x, null), bin(op, null, x), bin(op, x, b)} {
				for _, features := range []compat.JSFeature{0, compat.NullishCoalescing, compat.OptionalChain, compat.OptionalChain | compat.NullishCoalescing} {
					access := call(at(&js_ast.EIndex{Target: at(&js_ast.EDot{Target: x, Name: "foo"}), Index: d}), b)
					for _, pair := range [][2]js_ast.Expr{{x, b}, {b, x}, {access, undef}, {undef, access}} {
						mangle(t, pair[0], pair[1], features)
					}
				}
			}
		}
	}
	for i := 0; i < 1300; i++ {
		g.loc = 0
		mangle(g.expr(2), g.expr(3), g.expr(3), 0)
	}
}
