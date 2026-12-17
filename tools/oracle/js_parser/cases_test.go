package js_parser

import (
	"bufio"
	"fmt"
	"math"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

// One byte per expression, including colliding identifiers, optional chains,
// non-hashable subexpressions, signed zeros, NaN and unpaired surrogates.
func oracleCaseExpr(k byte) js_ast.Expr {
	var e js_ast.E
	switch k {
	case '-': // default
	case 'n':
		e = &js_ast.ENull{}
	case 'u':
		e = &js_ast.EUndefined{}
	case 't', 'f':
		e = &js_ast.EBoolean{Value: k == 't'}
	case '0', '1', '2':
		e = &js_ast.ENumber{Value: float64(k - '0')}
	case 'z':
		e = &js_ast.ENumber{Value: math.Copysign(0, -1)}
	case 'N':
		e = &js_ast.ENumber{Value: math.Float64frombits(0x7ff8000000000001)}
	case 'M':
		e = &js_ast.ENumber{Value: math.MaxFloat64}
	case 's':
		e = &js_ast.EString{Value: []uint16{'x'}}
	case 'S':
		e = &js_ast.EString{Value: []uint16{0xd800, 0, 0xffff}}
	case 'b':
		e = &js_ast.EBigInt{Value: "1"}
	case 'B':
		e = &js_ast.EBigInt{Value: "0x1"}
	case 'x', 'y', 'X':
		ref := ast.Ref{InnerIndex: 17}
		if k == 'X' {
			ref.SourceIndex = 1
		}
		if k == 'y' {
			ref.InnerIndex++
		}
		e = &js_ast.EIdentifier{Ref: ref}
	case 'e', 'E':
		value := oracleCaseExpr('s')
		if k == 'E' {
			value = oracleCaseExpr('1')
		}
		e = &js_ast.EInlinedEnum{Value: value}
	case 'd', 'D', 'h', 'p', 'q':
		d := &js_ast.EDot{Target: oracleCaseExpr('x'), Name: "π"}
		switch k {
		case 'D':
			d.OptionalChain = js_ast.OptionalChainStart
		case 'h':
			d.Name = "y"
		case 'p':
			d.Target = oracleCaseExpr('y')
		case 'q':
			d.Target = oracleCaseExpr('?')
		}
		e = d
	case 'i', 'I', 'j', 'k', 'l', 'm':
		i := &js_ast.EIndex{Target: oracleCaseExpr('x'), Index: oracleCaseExpr('1')}
		switch k {
		case 'I':
			i.OptionalChain = js_ast.OptionalChainStart
		case 'j':
			i.Index = oracleCaseExpr('2')
		case 'k':
			i.Target = oracleCaseExpr('y')
		case 'l':
			i.Index = oracleCaseExpr('?')
		case 'm':
			i.Target = oracleCaseExpr('?')
		}
		e = i
	case '?':
		e = &js_ast.EThis{}
	default:
		panic("bad expression")
	}
	return js_ast.Expr{Data: e}
}

// One byte per case body. Leading statements and nested blocks exercise the
// last-statement rule independently of the test for scope-sensitive locals.
func oracleCaseBody(k byte) []js_ast.Stmt {
	var s js_ast.S
	switch k {
	case '-':
		return nil
	case 'b', 'B', 'A', 'c', 'C', 'D':
		var label *ast.LocRef
		if k != 'b' && k != 'c' {
			label = &ast.LocRef{Ref: ast.Ref{InnerIndex: uint32(k)}}
		}
		if k == 'b' || k == 'B' || k == 'A' {
			s = &js_ast.SBreak{Label: label}
		} else {
			s = &js_ast.SContinue{Label: label}
		}
	case 'r':
		s = &js_ast.SReturn{}
	case 'R', 'T':
		s = &js_ast.SReturn{ValueOrNil: oracleCaseExpr(k - 'R' + '0')}
	case 't', 'u':
		s = &js_ast.SThrow{Value: oracleCaseExpr(k - 't' + '0')}
	case 'v':
		s = &js_ast.SLocal{Kind: js_ast.LocalVar}
	case 'l':
		s = &js_ast.SLocal{Kind: js_ast.LocalLet}
	case 'g':
		s = &js_ast.SFunction{}
	case 'o':
		s = &js_ast.SBlock{}
	case 'h':
		s = &js_ast.SBlock{Stmts: oracleCaseBody('b')}
	case 'H':
		s = &js_ast.SBlock{Stmts: oracleCaseBody('h')}
	case 'e':
		s = &js_ast.SEmpty{}
	case 'p':
		return append(oracleCaseBody('b'), oracleCaseBody('e')...)
	case 'q':
		return append(oracleCaseBody('e'), oracleCaseBody('l')...)
	case 'w':
		return append(oracleCaseBody('l'), oracleCaseBody('b')...)
	default:
		panic("bad statement")
	}
	return []js_ast.Stmt{{Data: s}}
}

func oracleCases(out *bufio.Writer) {
	emit := func(script, result string) {
		oracleEmit(out, "cases", script, test.SourceForTest(""), result, logger.NewDeferLog(logger.DeferLogAll, nil))
	}
	// Scripts contain the switch test and a sequence of (value, body) pairs.
	live := func(script string) {
		s := js_ast.SSwitch{Test: oracleCaseExpr(script[0])}
		for i := 1; i < len(script); i += 2 {
			s.Cases = append(s.Cases, js_ast.Case{ValueOrNil: oracleCaseExpr(script[i]), Body: oracleCaseBody(script[i+1])})
		}
		var b strings.Builder
		for _, c := range analyzeSwitchCasesForLiveness(&s) {
			fmt.Fprintf(&b, "%d%t,", c.status, c.canFallThrough)
		}
		emit("live/"+script, b.String())
	}
	for _, script := range []string{"1", "1--", "1-l", "11b", "12l", "12l1b", "12b-l", "11b-b", "1xb-b", "1--1-2-", "11-2-0-", "11b2b1b", "1xb1bxb", "1xb2q", "12qxb", "nub", "01bfb", "bBb1b", "1Eb1b"} {
		// Keep the test and field tags separate even when a value is a digit.
		live(script)
	}
	for _, body := range []byte("-bBcCrRtuvlgohHepqw") {
		for _, a := range []byte("12x-") {
			for _, b := range []byte("12x-") {
				if a != '-' || b != '-' {
					live(string([]byte{'1', a, body, b, 'b'}))
				}
			}
		}
	}

	const exprs = "nutf012zNMsSbBxyXeEdDhpqiIjklm?"
	for _, a := range []byte(exprs) {
		left := oracleCaseExpr(a)
		hash, ok := duplicateCaseHash(left)
		var b strings.Builder
		fmt.Fprintf(&b, "%08x%t/", hash, ok)
		for _, c := range []byte(exprs) {
			equal, uncertain := duplicateCaseEquals(left, oracleCaseExpr(c))
			var flags byte
			if equal {
				flags |= 1
			}
			if uncertain {
				flags |= 2
			}
			b.WriteByte('0' + flags)
		}
		emit("equal/"+string(a)+exprs, b.String())
	}

	// Check complete bloom filters, including the bucket and byte boundaries,
	// before and after reset. Go zeroes a copy, so the bits survive reset.
	for _, n := range []int{0, 1, 7, 8, 9, 249, 250, 251, 252, 502} {
		dc := duplicateCaseChecker{}
		p := &parser{}
		for i := 0; i < n; i++ {
			dc.check(p, js_ast.Expr{Data: &js_ast.EIdentifier{Ref: ast.Ref{InnerIndex: uint32(i)}}})
		}
		result := fmt.Sprintf("%d/%x", len(dc.cases), dc.bloomFilter)
		dc.reset()
		emit(fmt.Sprintf("filter/%d", n), result+fmt.Sprintf("/%d/%x", len(dc.cases), dc.bloomFilter))
	}

	for _, script := range []string{"--", "nn", "uu", "tt", "ff", "11", "0z", "NN", "MM", "ss", "SS", "se", "es", "bb", "bB", "EE", "xx", "xXX", "xXx", "yy", "dd", "dDD", "ddD", "ii", "iII", "ijj", "qq", "??", "xxx", "x-x", "x|x", "x|xx"} {
		for _, suppress := range []bool{false, true} {
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			source := test.SourceForTest(strings.Repeat("case 'x':\n", len(script)))
			p := &parser{log: log, source: source, tracker: logger.MakeLineColumnTracker(&source), suppressWarningsAboutWeirdCode: suppress}
			dc := &p.duplicateCaseChecker
			for i, k := range []byte(script) {
				if k == '|' {
					dc.reset()
					continue
				}
				expr := oracleCaseExpr(k)
				expr.Loc.Start = int32(i*10 + 5)
				if expr.Data != nil {
					dc.check(p, expr)
				}
			}
			oracleEmit(out, "cases", fmt.Sprintf("check/%t/%s", suppress, script), source, fmt.Sprintf("%d", len(dc.cases)), log)
		}
	}
	oracleCaseProps(out)
}

// A property is encoded as (kind, key), with uppercase kinds for static members.
func oracleCaseProps(out *bufio.Writer) {
	for _, in := range []duplicatePropertiesIn{duplicatePropertiesInClass, duplicatePropertiesInObject} {
		for _, script := range []string{"", "ax", "axax", "axaxax", "axay", "axAx", "AxAx", "AxaxAx", "gxmx", "mxgx", "gxgx", "mxmx", "gxmxgx", "mxgxmx", "gxaxmx", "sxax", "axsx", "axnx", "nxnx", "apap", "acac", "ahah", "ahal", "auau", "axayax", "gxMxgx", "gxMxGxmx"} {
			var props []js_ast.Property
			for i := 0; i < len(script); i += 2 {
				p := js_ast.Property{Kind: js_ast.PropertyField}
				k := script[i]
				if k < 'a' {
					p.Flags |= js_ast.PropertyIsStatic
					k += 'a' - 'A'
				}
				key := map[byte]string{'x': "x", 'y': "y", 'p': "__proto__", 'c': "constructor", 'u': "π"}[script[i+1]]
				value := helpers.StringToUTF16(key)
				if script[i+1] == 'h' {
					value = []uint16{0xd800}
				}
				if script[i+1] == 'l' {
					value = []uint16{0xdc00}
				}
				p.Key = js_ast.Expr{Loc: logger.Loc{Start: int32(i)}, Data: &js_ast.EString{Value: value}}
				switch k {
				case 's':
					p.Kind = js_ast.PropertySpread
				case 'n':
					p.Key.Data = &js_ast.ENumber{}
				case 'g':
					p.Kind = js_ast.PropertyGetter
				case 'm':
					p.Kind = js_ast.PropertySetter
				}
				props = append(props, p)
			}
			source := test.SourceForTest(strings.Repeat("x ", len(props)))
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			p := &parser{log: log, source: source, tracker: logger.MakeLineColumnTracker(&source)}
			p.warnAboutDuplicateProperties(props, in)
			oracleEmit(out, "cases", fmt.Sprintf("props/%d/%s", in, script), source, "", log)
		}
	}

	const stmts = "bBAcCDrRTtuvlgohHe"
	for _, a := range []byte(stmts) {
		s := oracleCaseBody(a)[0]
		var b strings.Builder
		fmt.Fprintf(&b, "%t/%t/", isJumpStatement(s.Data), stmtCaresAboutScope(s))
		for _, c := range []byte(stmts) {
			if jumpStmtsLookTheSame(s.Data, oracleCaseBody(c)[0].Data) {
				b.WriteByte('1')
			} else {
				b.WriteByte('0')
			}
		}
		oracleEmit(out, "cases", "jump/"+string(a)+stmts, test.SourceForTest(""), b.String(), logger.NewDeferLog(logger.DeferLogAll, nil))
	}
}
