package css_ast

// TestZZOracle is copied into the reference package by tools/run_oracle.sh
// so the private ampersand search can be tested too.
import (
	"bufio"
	"fmt"
	"math"
	"math/rand"
	"os"
	"reflect"
	"sort"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/css_lexer"
	"github.com/evanw/esbuild/internal/logger"
)

// Prefix notation: fields in Go declaration order, counted lists (- for nil),
// optional pointers (+ or -), interfaces tagged with the concrete node name.
// Strings are hex prefixed with x, preserving whitespace, NULs and bad UTF-8.
func tree(x interface{}) string {
	var s strings.Builder
	var emit func(reflect.Value)
	emit = func(v reflect.Value) {
		switch v.Kind() {
		case reflect.Interface:
			if v.IsNil() {
				s.WriteString("- ")
				return
			}
			fmt.Fprint(&s, v.Elem().Elem().Type().Name(), " ")
			emit(v.Elem().Elem())
		case reflect.Pointer:
			if v.IsNil() {
				s.WriteString("- ")
				return
			}
			s.WriteString("+ ")
			emit(v.Elem())
		case reflect.Slice:
			if v.IsNil() {
				s.WriteString("- ")
				return
			}
			fmt.Fprint(&s, v.Len(), " ")
			for i := 0; i < v.Len(); i++ {
				emit(v.Index(i))
			}
		case reflect.Struct:
			for i := 0; i < v.NumField(); i++ {
				emit(v.Field(i))
			}
		case reflect.String:
			fmt.Fprintf(&s, "x%x ", v.String())
		case reflect.Bool:
			if v.Bool() {
				s.WriteString("1 ")
			} else {
				s.WriteString("0 ")
			}
		case reflect.Int32:
			fmt.Fprint(&s, v.Int(), " ")
		default:
			fmt.Fprint(&s, v.Uint(), " ")
		}
	}
	emit(reflect.ValueOf(x))
	return strings.TrimSuffix(s.String(), " ")
}

func records(paths ...string) []ast.ImportRecord {
	var result []ast.ImportRecord
	for i, path := range paths {
		result = append(result, ast.ImportRecord{Path: logger.Path{Text: path}, Range: logger.Range{Len: int32(i + 1)}})
	}
	return result
}

func checks() []*CrossFileEqualityCheck {
	a, b := records("a", "b", "c", "d", "e"), records("b", "a", "c", "d", "z")
	m := ast.NewSymbolMap(2)
	for i := range m.SymbolsForSource {
		m.SymbolsForSource[i] = []ast.Symbol{
			{Kind: ast.SymbolGlobalCSS, OriginalName: "red", Link: ast.InvalidRef},
			{Kind: ast.SymbolGlobalCSS, OriginalName: "blue", Link: ast.InvalidRef},
			{Kind: ast.SymbolLocalCSS, OriginalName: "red", Link: ast.InvalidRef},
			{Link: ast.Ref{SourceIndex: 0, InnerIndex: 2}},
			{Link: ast.Ref{SourceIndex: 1, InnerIndex: 3}},
		}
	}
	return []*CrossFileEqualityCheck{nil,
		{ImportRecordsA: a, ImportRecordsB: b, SourceIndexB: 1},
		{ImportRecordsA: a, ImportRecordsB: b, SourceIndexB: 1, Symbols: m},
	}
}

type gen struct{ *rand.Rand }

func (g gen) loc() logger.Loc { return logger.Loc{Start: int32(g.Intn(200) - 5)} }
func (g gen) ref() ast.Ref {
	return ast.Ref{SourceIndex: uint32(g.Intn(2)), InnerIndex: uint32(g.Intn(5))}
}
func (g gen) name() string { return []string{"", "a", "ß", "红", "x-y", "Ki", "ſ", "*"}[g.Intn(8)] }
func (g gen) tokens(depth int) []Token {
	result := make([]Token, g.Intn(4))
	for i := range result {
		kind := css_lexer.T(g.Intn(int(css_lexer.TSymbol) + 1))
		if g.Intn(2) == 0 {
			kind = []css_lexer.T{css_lexer.TURL, css_lexer.TSymbol, css_lexer.TComma, css_lexer.TDelimAmpersand}[g.Intn(4)]
		}
		t := Token{Kind: kind, Text: g.name(), Loc: g.loc(), PayloadIndex: uint32(g.Intn(5)), Whitespace: WhitespaceFlags(g.Intn(4))}
		if g.Intn(6) == 0 {
			t.Text = "\xff\x00\xed\xa0\x80"
		}
		t.UnitOffset = uint16(g.Intn(len(t.Text) + 1))
		if depth > 0 && g.Intn(3) == 0 {
			children := g.tokens(depth - 1)
			t.Children = &children
		}
		result[i] = t
	}
	return result
}

func tokenCases(w *bufio.Writer, g gen, checks []*CrossFileEqualityCheck) {
	for i := 0; i < 10; i++ {
		for j := 0; j < 10; j++ {
			a, b := ast.Ref{SourceIndex: uint32(i / 5), InnerIndex: uint32(i % 5)}, ast.Ref{SourceIndex: uint32(j / 5), InnerIndex: uint32(j % 5)}
			fmt.Fprintf(w, "ref\t%s\t%s", tree(a), tree(b))
			for _, c := range checks {
				fmt.Fprintf(w, "\t%t", c.RefsAreEquivalent(a, b))
			}
			fmt.Fprintln(w)
		}
	}
	for i := 0; i < 1400; i++ {
		a := g.tokens(3)
		b := CloneTokensWithoutImportRecords(a)
		if len(a) > 0 {
			j := g.Intn(len(a))
			switch i % 11 {
			case 0:
				b[j].Kind = (b[j].Kind + 1) % (css_lexer.TSymbol + 1)
			case 1:
				b[j].Loc.Start++
			case 2:
				b[j].Text += "!"
			case 3:
				b[j].PayloadIndex = (b[j].PayloadIndex + 1) % 5
			case 4:
				b[j].UnitOffset = 65535
			case 5:
				b[j].Whitespace ^= WhitespaceAfter
			case 6:
				b = b[:len(b)-1]
			case 7:
				b[j].Children = &[]Token{}
			case 8:
				b = g.tokens(2)
			case 9:
				if c := b[j].Children; c != nil && len(*c) > 0 {
					(*c)[0].Whitespace ^= WhitespaceBefore
				}
			}
		}
		if i < 75 {
			k := []css_lexer.T{css_lexer.TURL, css_lexer.TSymbol, css_lexer.TIdent}[i/25]
			a = []Token{{Kind: k, PayloadIndex: uint32(i / 5 % 5)}}
			b = []Token{{Kind: k, PayloadIndex: uint32(i % 5)}}
		}
		if i == 75 {
			a = []Token{{Kind: css_lexer.TIdent}, {Kind: css_lexer.TComma}, {Kind: css_lexer.TIdent}, {Kind: css_lexer.TComma}, {Kind: css_lexer.TIdent}}
		}
		seed := g.Uint32()
		fmt.Fprintf(w, "tokens\t%d\t%s\t%s\t%d\t%d", seed, tree(a), tree(b), HashTokens(seed, a), HashTokens(seed, b))
		for _, c := range checks {
			fmt.Fprintf(w, "\t%t", TokensEqual(a, b, c))
		}
		fmt.Fprintf(w, "\t%t\t%t\t%t", TokensEqualIgnoringWhitespace(a, b), TokensAreCommaSeparated(a), tokensContainAmpersandRecursive(a))
		var out []Token
		var imports []ast.ImportRecord
		if i%2 == 0 {
			out = []Token{{Text: "kept", Loc: logger.Loc{Start: 42}}}
			imports = records("existing")
		}
		out, imports = CloneTokensWithImportRecords(a, checks[1].ImportRecordsA, out, imports)
		fmt.Fprintf(w, "\t%s\t%s\t%s\t%t\n", tree(CloneTokensWithoutImportRecords(a)), tree(out), tree(recordIDs(imports)), i%2 == 0)
	}
}

func recordIDs(records []ast.ImportRecord) []string {
	var ids []string
	for _, r := range records {
		ids = append(ids, fmt.Sprintf("%s:%d", r.Path.Text, r.Range.Len))
	}
	return ids
}

func TestZZOracle(t *testing.T) {
	f, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	w := bufio.NewWriter(f)
	g := gen{rand.New(rand.NewSource(13579))}
	c := checks()
	tokenCases(w, g, c)
	ruleCases(w, g, c)
	mediaCases(w, g, c)
	selectorCases(w, g, c)
	numericCases(w)
	edgeCases(w)
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
}

// Include the complete result of the two in-place rewrites and the exact bits
// from ParseFloat, including negative zero, subnormals and range errors.
func numericCases(w *bufio.Writer) {
	bits := func(f float64, ok bool) string {
		if !ok {
			return "-"
		}
		return fmt.Sprintf("%016x", math.Float64bits(f))
	}
	emit := func(t Token, scale float64, flags PercentageFlags) {
		a, b := t, t
		length := a.TurnLengthIntoNumberIfZero()
		either := b.TurnLengthOrPercentageIntoNumberIfZero()
		var percent string
		if t.Kind == css_lexer.TPercentage {
			percent = t.PercentageValue()
		}
		fmt.Fprintf(w, "numeric\t%d\t%x\t%d\t%016x\t%d\t%t\t%t\t%t\t%t\t%t\t%x\t%x\t%x\t%s\t%s\t%t:%d:%x:%d\t%t:%d:%x:%d\n",
			t.Kind, t.Text, t.UnitOffset, math.Float64bits(scale), flags,
			t.Kind.IsNumeric(), t.IsZero(), t.IsOne(), t.IsAngle(), t.DimensionUnitIsSafeLength(),
			percent, t.DimensionValue(), t.DimensionUnit(),
			bits(t.NumberOrFractionForPercentage(scale, flags)), bits(t.ClampedFractionForPercentage()),
			length, a.Kind, a.Text, a.UnitOffset, either, b.Kind, b.Text, b.UnitOffset)
	}

	for _, value := range []string{
		"", " ", ".", "1.2.3", " 0", "0 ", "1\x00", "\xff", "∞", "0", "1", "00", "-0", "+0", "-0.0", "+1", ".5", "-.3", "1.", "1.e2",
		"99.99999999999999", "100", "100.00000000000001", "101", "255", "-1", "-101", "3.14", "3e-2", "-1e20",
		"1.7976931348623157e308", "1.7976931348623159e308", "-1e99999", "1e99999", "1e-99999", "-1e-99999", "5e-324",
		"nan", "NaN", "-NaN", "+NaN", "Inf", "-iNf", "+Infinity", "infinity", "-inFiniTy", "Infi", "1e", "1e--1",
		"1_2.3_4e0_2", "_1", "1_", "1__1", "1_.1", "2._1", "2e_1", "2_e1", ".0_0", "0x_1p0", "-0X.aP+4", "+0x1.p-1",
		"0x1.8p1", "0x0p0", "-0x0p99999", "0x1p-1074", "0x1p-1075", "0x1.00000000000001p-1075",
		"0x1.fffffffffffffp1023", "0x1.fffffffffffff8p1023", "0x1.00000000000008p0", "0x1.00000000000008001p0",
		"0x1.fffffffffffffffffp0", "0x1.2_3p1_0", "0x1p-99999", "0x1p99999", "0x1p", "0x.p1", "0x1p-",
		"0x1", "0x1..2p3", "0x1p2p3", "0x1p_1", "0x_1_p2", "0x1p+_1", "0x1gP0", "0x__", "0x1.8p1x",
	} {
		emit(Token{Kind: css_lexer.TNumber, Text: value}, 255, 0)
		for flags := PercentageFlags(0); flags <= AllowAnyPercentage; flags++ {
			for _, scale := range []float64{1, 255, -3.5} {
				emit(Token{Kind: css_lexer.TPercentage, Text: value + "%"}, scale, flags)
			}
		}
	}
	for _, value := range []string{"", "0", "1", "0.0", "-0", "1e2"} {
		for _, unit := range []string{"cm", "eM", "IN", "İn", "mm", "pc", "Pt", "pX", "deg", "Grad", "RAD", "tUrN", "rem", "vh", "%", "px\x00", "\xff", ""} {
			emit(Token{Kind: css_lexer.TDimension, Text: value + unit, UnitOffset: uint16(len(value))}, 1, 0)
		}
	}
	for _, kind := range []css_lexer.T{css_lexer.TIdent, css_lexer.TString, css_lexer.TWhitespace} {
		for _, value := range []string{"0", "1", "25%", "deg", "px", "\xed\xa0\x80"} {
			emit(Token{Kind: kind, Text: value}, 1, 0)
		}
	}
	// Offsets can split a code point.
	emit(Token{Kind: css_lexer.TDimension, Text: "πpx", UnitOffset: 1}, 1, 0)
}

// Regenerate a twin from the same seed, then change a single field on it.
// Keep references and enum values inside their domains. Visiting children as
// well as the root checks comparisons that have to recurse before failing.
func (g gen) change(x interface{}) {
	var choices []reflect.Value
	var visit func(reflect.Value)
	visit = func(v reflect.Value) {
		switch v.Kind() {
		case reflect.Interface, reflect.Pointer:
			if !v.IsNil() {
				visit(v.Elem())
			}
		case reflect.Struct:
			for i := 0; i < v.NumField(); i++ {
				visit(v.Field(i))
			}
		case reflect.Slice:
			if v.Len() > 0 && v.CanSet() {
				choices = append(choices, v)
			}
			for i := 0; i < v.Len(); i++ {
				visit(v.Index(i))
			}
		default:
			choices = append(choices, v)
		}
	}
	visit(reflect.ValueOf(x))
	if len(choices) == 0 {
		return
	}
	v := choices[g.Intn(len(choices))]
	switch v.Kind() {
	case reflect.Bool:
		v.SetBool(!v.Bool())
	case reflect.String:
		v.SetString(v.String() + "!")
	case reflect.Int32:
		v.SetInt(v.Int() + 1)
	case reflect.Slice:
		v.SetLen(v.Len() - 1)
	default:
		// 0 and 1 are valid values in every enum and for both symbol tables.
		if v.Uint() == 0 {
			v.SetUint(1)
		} else {
			v.SetUint(0)
		}
	}
}

func seeded(seed int64) gen      { return gen{rand.New(rand.NewSource(seed))} }
func (g gen) locRef() ast.LocRef { return ast.LocRef{Loc: g.loc(), Ref: g.ref()} }
func (g gen) span() logger.Range { return logger.Range{Loc: g.loc(), Len: int32(g.Intn(12))} }
func (g gen) flag() bool         { return g.Intn(2) == 0 }
func (g gen) names() []string {
	result := make([]string, g.Intn(4))
	for i := range result {
		result[i] = g.name()
	}
	return result
}

const ruleKinds = 13

func (g gen) rules(depth int) []Rule {
	if depth <= 0 {
		return nil
	}
	result := make([]Rule, g.Intn(3))
	for i := range result {
		result[i] = g.rule(g.Intn(ruleKinds), depth-1)
	}
	return result
}
func (g gen) rule(kind, depth int) Rule {
	var data R
	switch kind {
	case 0:
		data = &RAtCharset{Encoding: g.name()}
	case 1:
		blocks := make([]KeyframeBlock, g.Intn(3))
		for i := range blocks {
			blocks[i] = KeyframeBlock{Selectors: g.names(), Rules: g.rules(depth), Loc: g.loc(), CloseBraceLoc: g.loc()}
		}
		data = &RAtKeyframes{AtToken: g.name(), Name: g.locRef(), Blocks: blocks, CloseBraceLoc: g.loc()}
	case 2:
		data = &RKnownAt{AtToken: g.name(), Prelude: g.tokens(1), Rules: g.rules(depth), CloseBraceLoc: g.loc()}
	case 3:
		data = &RUnknownAt{AtToken: g.name(), Prelude: g.tokens(1), Block: g.tokens(1)}
	case 4:
		data = &RQualified{Prelude: g.tokens(1), Rules: g.rules(depth), CloseBraceLoc: g.loc()}
	case 5:
		key := []D{DUnknown, DColor, DZoom, DUnknown}[g.Intn(4)]
		data = &RDeclaration{KeyText: g.name(), Value: g.tokens(2), KeyRange: g.span(), Key: key, Important: g.flag()}
	case 6:
		data = &RBadDeclaration{Tokens: g.tokens(2)}
	case 7:
		data = &RComment{Text: g.name() + "\xff"}
	case 11:
		data = &RSelector{Selectors: g.selectors(1), Rules: g.rules(depth), CloseBraceLoc: g.loc()}
	case 12:
		data = &RAtScope{Start: g.selectors(1), End: g.selectors(1), Rules: g.rules(depth), CloseBraceLoc: g.loc()}
	case 9:
		r := &RAtImport{ImportRecordIndex: g.Uint32()}
		if g.flag() {
			r.ImportConditions = &ImportConditions{Queries: g.queries(2), Layers: g.tokens(1), Supports: g.tokens(1)}
		}
		data = r
	case 10:
		data = &RAtMedia{Queries: g.queries(2), Rules: g.rules(depth), CloseBraceLoc: g.loc()}
	case 8:
		names := make([][]string, g.Intn(3))
		for i := range names {
			names[i] = g.names()
		}
		data = &RAtLayer{Names: names, Rules: g.rules(depth), CloseBraceLoc: g.loc()}
	}
	return Rule{Data: data, Loc: g.loc()}
}

func ruleCases(w *bufio.Writer, g gen, checks []*CrossFileEqualityCheck) {
	emit := func(a, b []Rule) {
		seed := g.Uint32()
		fmt.Fprintf(w, "rules\t%d\t%s\t%s\t%d\t%d", seed, tree(a), tree(b), HashRules(seed, a), HashRules(seed, b))
		for _, c := range checks {
			fmt.Fprintf(w, "\t%t", RulesEqual(a, b, c))
		}
		for _, rules := range [][]Rule{a, b} {
			if len(rules) > 0 {
				h, ok := rules[0].Data.Hash()
				fmt.Fprintf(w, "\t%d\t%t", h, ok)
			} else {
				fmt.Fprint(w, "\t-\t-")
			}
		}
		fmt.Fprintln(w)
	}
	emit(nil, nil)
	for kind := 0; kind < ruleKinds; kind++ {
		for i := 0; i < 160; i++ {
			seed := g.Int63()
			a, b := []Rule{seeded(seed).rule(kind, 3)}, []Rule{seeded(seed).rule(kind, 3)}
			switch i % 10 {
			case 0:
				b = g.rules(2)
			case 1:
				b[0] = g.rule((kind+1)%ruleKinds, 1)
			case 2: // Unmodified twin
			default:
				g.change(b[0].Data)
			}
			emit(a, b)
		}
	}
	for _, name := range []string{"KEYFRAMES", "Keyframes"} {
		emit([]Rule{{Data: &RAtKeyframes{AtToken: "keyframes"}}}, []Rule{{Data: &RAtKeyframes{AtToken: name}}})
		emit([]Rule{{Data: &RKnownAt{AtToken: "keyframes"}}}, []Rule{{Data: &RKnownAt{AtToken: name, Rules: []Rule{}}}})
		emit([]Rule{{Data: &RUnknownAt{AtToken: "keyframes"}}}, []Rule{{Data: &RUnknownAt{AtToken: name}}})
	}
	// EqualFold decodes each invalid byte as RuneError. Hashing and exact
	// comparisons of names, on the other hand, use the original bytes.
	g = seeded(123)
	for _, name := range []string{"\xff", "\xfe", "\xe2\x82", "�"} {
		emit([]Rule{{Data: &RUnknownAt{AtToken: "a\xff"}}}, []Rule{{Data: &RUnknownAt{AtToken: "A" + name}}})
		emit([]Rule{{Data: &RDeclaration{KeyText: "--\xff"}}}, []Rule{{Data: &RDeclaration{KeyText: "--" + name}}})
	}
}

func (g gen) queries(depth int) []MediaQuery {
	queries := make([]MediaQuery, g.Intn(3))
	for i := range queries {
		queries[i] = g.query(g.Intn(6), depth)
	}
	return queries
}
func (g gen) query(kind, depth int) MediaQuery {
	if depth == 0 {
		kind = 3 + g.Intn(3)
	}
	var data MQ
	switch kind {
	case 0:
		q := &MQType{Op: MQTypeOp(g.Intn(3)), Type: g.name()}
		if g.flag() {
			q.AndOrNull = g.query(g.Intn(6), depth-1)
		}
		data = q
	case 1:
		data = &MQNot{Inner: g.query(g.Intn(6), depth-1)}
	case 2:
		data = &MQBinary{Op: MQBinaryOp(g.Intn(2)), Terms: g.queries(depth - 1)}
	case 3:
		data = &MQArbitraryTokens{Tokens: g.tokens(2)}
	case 4:
		q := &MQPlainOrBoolean{Name: g.name()}
		if g.flag() {
			q.ValueOrNil = g.tokens(2)
		}
		data = q
	case 5:
		data = &MQRange{Before: g.tokens(1), After: g.tokens(1), BeforeCmp: MQCmp(g.Intn(6)), AfterCmp: MQCmp(g.Intn(6)), Name: g.name(), NameLoc: g.loc()}
	}
	return MediaQuery{Loc: g.loc(), Data: data}
}
func mediaCases(w *bufio.Writer, g gen, checks []*CrossFileEqualityCheck) {
	for i := MQCmpNone; i <= MQCmpGe; i++ {
		fmt.Fprintf(w, "cmp\t%d\t%s\t%d\t%d\t%d\n", i, i.String(), i.Dir(), i.Flip(), i.Reverse())
	}
	emit := func(a, b []MediaQuery) {
		seed := g.Uint32()
		fmt.Fprintf(w, "media\t%d\t%s\t%s\t%d\t%d", seed, tree(a), tree(b), HashMediaQueries(seed, a), HashMediaQueries(seed, b))
		for _, c := range checks {
			fmt.Fprintf(w, "\t%t", MediaQueriesEqual(a, b, c))
		}
		fmt.Fprintf(w, "\t%t", MediaQueriesEqualIgnoringWhitespace(a, b))
		imports := checks[1].ImportRecordsA
		prefix := []MediaQuery{{Loc: logger.Loc{Start: 21}, Data: &MQType{Type: "kept"}}}
		cloned, r := CloneMediaQueriesWithImportRecords(a, imports, prefix, records("old"))
		fmt.Fprintf(w, "\t%s\t%s\n", tree(cloned), tree(recordIDs(r)))
	}
	emit(nil, nil)
	emit([]MediaQuery{{Data: &MQPlainOrBoolean{}}}, []MediaQuery{{Data: &MQPlainOrBoolean{ValueOrNil: []Token{}}}})
	for kind := 0; kind < 6; kind++ {
		for i := 0; i < 130; i++ {
			seed := g.Int63()
			a, b := []MediaQuery{seeded(seed).query(kind, 4)}, []MediaQuery{seeded(seed).query(kind, 4)}
			switch i % 10 {
			case 0:
				b = g.queries(2)
			case 1:
				b[0] = g.query((kind+1)%6, 1)
			case 2: // Unmodified twin
			default:
				g.change(b[0].Data)
			}
			emit(a, b)
		}
	}
	for i := 0; i < 160; i++ {
		c := ImportConditions{Layers: g.tokens(1), Supports: g.tokens(1), Queries: g.queries(3)}
		if i == 0 {
			url := []Token{{Kind: css_lexer.TURL, PayloadIndex: 2, Loc: g.loc()}}
			c = ImportConditions{Layers: url, Supports: url, Queries: []MediaQuery{{Data: &MQRange{Before: url, After: url}}}}
		}
		clone, r := c.CloneWithImportRecords(checks[1].ImportRecordsA, records("old"))
		fmt.Fprintf(w, "imports\t%s\t%s\t%s\n", tree(c), tree(clone), tree(recordIDs(r)))
	}
}

func (g gen) nameToken() NameToken {
	kind := css_lexer.TIdent
	if g.flag() {
		kind = css_lexer.TDelimAsterisk
	}
	return NameToken{Text: g.name(), Range: g.span(), Kind: kind}
}
func (g gen) ns() NamespacedName {
	n := NamespacedName{Name: g.nameToken()}
	if g.flag() {
		prefix := g.nameToken()
		if g.flag() {
			prefix = n.Name
		}
		n.NamespacePrefix = &prefix
	}
	return n
}
func (g gen) subclass(kind, depth int) SubclassSelector {
	var data SS
	switch kind {
	case 0:
		data = &SSHash{Name: g.locRef()}
	case 1:
		data = &SSClass{Name: g.locRef()}
	case 2:
		data = &SSAttribute{MatcherOp: []string{"", "=", "~=", "|=", "^=", "$=", "*="}[g.Intn(7)], MatcherValue: g.name(), MatcherModifier: []byte{0, 'i', 'I', 's', 'S'}[g.Intn(5)], NamespacedName: g.ns()}
	case 3:
		p := &SSPseudoClass{Name: []string{"before", "after", "first-line", "first-letter", "Before", "test", ""}[g.Intn(7)], IsElement: g.flag()}
		if g.flag() {
			p.Args = g.tokens(2)
		}
		data = p
	case 4:
		data = &SSPseudoClassWithSelectorList{Selectors: g.selectors(depth - 1), Index: NthIndex{A: g.name(), B: g.name()}, Kind: PseudoClassKind(g.Intn(10))}
	}
	return SubclassSelector{Data: data, Range: g.span()}
}
func (g gen) compound(depth int) CompoundSelector {
	c := CompoundSelector{
		Combinator:                Combinator{Loc: g.loc(), Byte: []byte{0, 0, 0, '>', '+', '~', 255}[g.Intn(7)]},
		WasEmptyFromLocalOrGlobal: g.flag(),
	}
	if g.Intn(3) == 0 {
		n := g.ns()
		c.TypeSelector = &n
	}
	for i := g.Intn(3); i > 0; i-- {
		c.NestingSelectorLocs = append(c.NestingSelectorLocs, g.loc())
	}
	for i := g.Intn(3); i > 0; i-- {
		c.SubclassSelectors = append(c.SubclassSelectors, g.subclass(g.Intn(5), depth))
	}
	return c
}
func (g gen) selectors(depth int) []ComplexSelector {
	var result []ComplexSelector
	if depth >= 0 {
		for i := g.Intn(3); i > 0; i-- {
			var s ComplexSelector
			for j := 1 + g.Intn(2); j > 0; j-- {
				s.Selectors = append(s.Selectors, g.compound(depth))
			}
			result = append(result, s)
		}
	}
	return result
}
func selectorCases(w *bufio.Writer, g gen, checks []*CrossFileEqualityCheck) {
	for i := PseudoClassGlobal; i <= PseudoClassWhere; i++ {
		fmt.Fprintf(w, "pseudo\t%d\t%s\t%t\n", i, i.String(), i.HasNthIndex())
	}
	for _, a := range []string{"", "0", "1", "2", "-1", "12", "999999999999999999999999"} {
		for _, b := range []string{"", "even", "odd", "0", "1", "-1", "2", "000"} {
			n := NthIndex{A: a, B: b}
			before := tree(n)
			n.Minify()
			fmt.Fprintf(w, "nth\t%s\t%s\n", before, tree(n))
		}
	}
	emit := func(a, b []ComplexSelector) {
		seed := g.Uint32()
		fmt.Fprintf(w, "selectors\t%d\t%s\t%s\t%d\t%d", seed, tree(a), tree(b), HashComplexSelectors(seed, a), HashComplexSelectors(seed, b))
		for _, c := range checks {
			fmt.Fprintf(w, "\t%t", ComplexSelectorsEqual(a, b, c))
		}
		fmt.Fprintln(w)
		for _, s := range a {
			fmt.Fprintf(w, "complex\t%s\t%t\t%t\t%t\t%s\n", tree(s), s.ContainsNestingCombinator(), s.IsRelative(), s.UsesPseudoElement(), tree(s.Clone()))
			for _, c := range s.Selectors {
				fmt.Fprintf(w, "compound\t%s\t%t\t%t\t%s\t%s\n", tree(c), c.IsSingleAmpersand(), c.IsInvalidBecauseEmpty(), tree(c.Range()), tree(c.Clone()))
			}
		}
	}
	wrap := func(c CompoundSelector) []ComplexSelector {
		return []ComplexSelector{{Selectors: []CompoundSelector{c}}}
	}
	for i := 0; i < 650; i++ {
		seed := g.Int63()
		a, b := seeded(seed).selectors(2), seeded(seed).selectors(2)
		if len(a) == 0 {
			a, b = wrap(seeded(seed).compound(2)), wrap(seeded(seed).compound(2))
		}
		switch i % 10 {
		case 0:
			b = g.selectors(1)
		case 1: // Unmodified twin
		default:
			g.change(&b[0])
		}
		emit(a, b)
	}
	for i := 0; i < 400; i++ {
		seed := g.Int63()
		single := func(ss SubclassSelector) []ComplexSelector {
			return wrap(CompoundSelector{SubclassSelectors: []SubclassSelector{ss}})
		}
		a, b := seeded(seed).subclass(i%5, 2), seeded(seed).subclass(i%5, 2)
		if i%7 == 0 {
			b = g.subclass((i+1)%5, 1)
		} else {
			g.change(b.Data)
		}
		emit(single(a), single(b))
	}
	name := NameToken{Text: "a", Kind: css_lexer.TIdent}
	other := NameToken{Text: "b", Kind: css_lexer.TIdent}
	for _, x := range []*NameToken{nil, &name, &other} {
		for _, y := range []*NameToken{nil, &name, &other} {
			a, b := NamespacedName{Name: name, NamespacePrefix: x}, NamespacedName{Name: name, NamespacePrefix: y}
			emit(wrap(CompoundSelector{TypeSelector: &a}), wrap(CompoundSelector{TypeSelector: &b}))
		}
	}
	for _, name := range []string{"before", "after", "first-line", "first-letter", "BEFORE", "hover"} {
		a := wrap(CompoundSelector{SubclassSelectors: []SubclassSelector{{Data: &SSPseudoClass{Name: name}}}})
		emit(a, a)
	}
	amp := wrap(CompoundSelector{NestingSelectorLocs: []logger.Loc{{Start: 12}}})
	emit(amp, amp)
	nested := wrap(CompoundSelector{SubclassSelectors: []SubclassSelector{{Data: &SSPseudoClassWithSelectorList{Kind: PseudoClassIs, Selectors: amp}}}})
	emit(nested, nested)
	emit(wrap(CompoundSelector{}), nil)
}

// Invalid internal trees have different failure paths from malformed numeric
// text. Compare whether a call panics, without depending on runtime wording.
func edgeCases(w *bufio.Writer) {
	try := func(name string, call func()) {
		defer func() { fmt.Fprintf(w, "panic\t%s\t%t\n", name, recover() != nil) }()
		call()
	}
	try("percentage", func() { Token{}.PercentageValue() })
	try("dimension", func() { Token{UnitOffset: 65535}.DimensionValue() })
	try("unit", func() { Token{UnitOffset: 65535}.DimensionUnit() })
	try("url", func() {
		CloneTokensWithImportRecords([]Token{{Kind: css_lexer.TURL, PayloadIndex: ^uint32(0)}}, nil, nil, nil)
	})
	try("empty-selector", func() { ComplexSelector{}.IsRelative() })
	try("rule-equal", func() { RulesEqual([]Rule{{}}, []Rule{{}}, nil) })
	try("rule-hash", func() { HashRules(0, []Rule{{}}) })
	try("query-equal", func() { MediaQueriesEqual([]MediaQuery{{}}, []MediaQuery{{}}, nil) })
	try("query-hash", func() { HashMediaQueries(0, []MediaQuery{{}}) })
	try("query-clone", func() { CloneMediaQueriesWithImportRecords([]MediaQuery{{}}, nil, nil, nil) })
	try("subclass-equal", func() {
		s := ComplexSelector{Selectors: []CompoundSelector{{SubclassSelectors: []SubclassSelector{{}}}}}
		s.Equal(s, nil)
	})
	try("subclass-hash", func() {
		HashComplexSelectors(0, []ComplexSelector{{Selectors: []CompoundSelector{{SubclassSelectors: []SubclassSelector{{}}}}}})
	})
	try("subclass-clone", func() { CompoundSelector{SubclassSelectors: []SubclassSelector{{}}}.Clone() })

	// Range.End and Range.ExpandBy use signed 32-bit arithmetic.
	for _, locs := range [][]logger.Loc{
		{{Start: 2147483647}, {Start: 1}},
		{{Start: -2147483648}, {Start: 2147483646}},
	} {
		c := CompoundSelector{NestingSelectorLocs: locs}
		fmt.Fprintf(w, "compound\t%s\t%t\t%t\t%s\t%s\n", tree(c), c.IsSingleAmpersand(), c.IsInvalidBecauseEmpty(), tree(c.Range()), tree(c.Clone()))
	}

	// Visit the generated declaration table in deterministic order. For typo
	// suggestions skip ambiguous inputs (the Go table is a map).
	keys := make([]string, 0, len(KnownDeclarations))
	for k := range KnownDeclarations {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		fmt.Fprintf(w, "decl\t%s\t%d\n", k, KnownDeclarations[k])
	}
	for _, k := range []string{"", "--colr", "backgroud", "colr", "definitely-not-a-property"} {
		v, ok := MaybeCorrectDeclarationTypo(k)
		fmt.Fprintf(w, "typo\t%s\t%s\t%t\n", k, v, ok)
	}
}
