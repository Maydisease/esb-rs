package main

import (
	"bufio"
	"fmt"
	"math/rand"
	"strconv"

	"github.com/evanw/esbuild/internal/ast"
	. "github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/css_lexer"
	"github.com/evanw/esbuild/internal/css_printer"
	"github.com/evanw/esbuild/internal/logger"
)

// Adapted from tools/oracle/css_ast. Only use valid payload indexes, locations,
// and node shapes here since the printer dereferences them directly.
type gen struct{ *rand.Rand }

func (g gen) loc() logger.Loc { return logger.Loc{Start: int32(g.Intn(44))} }
func (g gen) ref() ast.Ref {
	return ast.Ref{SourceIndex: uint32(g.Intn(2)), InnerIndex: uint32(g.Intn(5))}
}
func (g gen) name() string {
	names := []string{"", "a", "two words", "ß", "红", "x-y", "Ki", "ſ", "*", "éa", "1", "-9", "--", "a:", "\x00", "A\n", "b\"'", "a#b", "🚀", "\ufeff"}
	return names[g.Intn(len(names))]
}
func (g gen) tokens(depth int) []Token {
	result := make([]Token, g.Intn(4))
	for i := range result {
		k := css_lexer.T(g.Intn(int(css_lexer.TSymbol) + 1))
		if g.flag() {
			kinds := []css_lexer.T{css_lexer.TIdent, css_lexer.TString, css_lexer.TURL, css_lexer.TSymbol, css_lexer.TFunction, css_lexer.TDimension, css_lexer.TComma, css_lexer.TWhitespace, css_lexer.THash}
			k = kinds[g.Intn(len(kinds))]
		}
		result[i] = g.token(k, depth)
	}
	return result
}
func (g gen) token(kind css_lexer.T, depth int) Token {
	t := Token{Kind: kind, Text: g.name(), Loc: g.loc(), Whitespace: WhitespaceFlags(g.Intn(4))}
	if g.Intn(6) == 0 {
		t.Text = "\xff\x00\xed\xa0\x80\xf0\x90"
	}
	switch kind {
	case css_lexer.TURL:
		t.PayloadIndex = uint32(2 + g.Intn(len(records)-2))
	case css_lexer.TSymbol:
		t.PayloadIndex = uint32(g.Intn(5))
	case css_lexer.TComma:
		t.Text = ","
	case css_lexer.TDimension:
		t.UnitOffset = uint16(g.Intn(len(t.Text) + 1))
	case css_lexer.TFunction, css_lexer.TOpenParen, css_lexer.TOpenBrace, css_lexer.TOpenBracket:
		var children []Token
		if depth > 0 {
			children = g.tokens(depth - 1)
		}
		t.Children = &children
	}
	return t
}

func tokenCases(w *bufio.Writer, g gen) {
	// Maximal input offsets on the ASCII last line, and extreme line limits.
	for _, limit := range []int{-1, 1<<31 - 1} {
		emit(w, limit, Rule{Data: &RBadDeclaration{Tokens: []Token{
			{Kind: css_lexer.TString, Text: "😀", Loc: logger.Loc{Start: 1<<31 - 1}},
			{Kind: css_lexer.TIdent, Text: "f", Loc: logger.Loc{Start: 0}},
		}}})
	}
	decl := func(tokens ...Token) Rule {
		return Rule{Data: &RDeclaration{KeyText: "--k", Value: tokens, Important: true}}
	}
	// All token kinds, including the pass-through cases and verbatim whitespace.
	for i := 0; i <= int(css_lexer.TSymbol); i += 5 {
		var tokens []Token
		for j := i; j < i+5 && j <= int(css_lexer.TSymbol); j++ {
			tokens = append(tokens, g.token(css_lexer.T(j), 2))
		}
		emit(w, 8, decl(tokens...))
	}
	for i := 2; i < len(records); i++ {
		url := Token{Kind: css_lexer.TURL, PayloadIndex: uint32(i)}
		emit(w, 3+len(records[i].Path.Text), decl(url, url))
	}
	for _, pair := range [][2]string{{"1", "e2x"}, {"1", "E-2x"}, {"2", "2a"}, {"1E2", "e2"}, {"-1.3e-4", "E-2x"}, {"1", "e-"}, {"0", ""}, {"1", "é f"}} {
		value, unit := pair[0], pair[1]
		emit(w, 6, decl(Token{Kind: css_lexer.TDimension, Text: value + unit, UnitOffset: uint16(len(value)), Whitespace: WhitespaceAfter},
			Token{Kind: css_lexer.TNumber, Text: "-1.234567890123456789e+999999"}, Token{Kind: css_lexer.TPercentage, Text: ".0%"}))
	}
	for _, text := range []string{"", "\xffA", "\xe2\x82", "\xffabF", "\xed\xa0\x80", "\x00\r\n\f", "a\n 9\tb", "a\ufefff", "\U0010ffffA", "1x", "1a", "#_:/", "a</STylE></STYLE", "ß😅A"} {
		emit(w, 5, decl(Token{Kind: css_lexer.TIdent, Text: text, Whitespace: WhitespaceAfter},
			Token{Kind: css_lexer.THash, Text: text, Whitespace: WhitespaceAfter},
			Token{Kind: css_lexer.TString, Text: text, Whitespace: WhitespaceAfter},
			Token{Kind: css_lexer.TUnterminatedString, Text: text, Whitespace: WhitespaceAfter}))
	}
	for _, name := range []string{"linear-gradient", "RADIAL-gradient", "conic-gradient", "repeating-linear-gradient", "RePeating-radial-gradient", "repeating-conic-gradient", "matrix", "MATRİX", "matrix3d", "unknown", "\xff"} {
		n := 3
		switch name {
		case "matrix", "MATRİX":
			n = 6
		case "matrix3d":
			n = 16
		}
		var args []Token
		for i := 0; i < n; i++ {
			if i > 0 {
				args = append(args, Token{Kind: css_lexer.TComma, Text: ",", Whitespace: WhitespaceAfter})
			}
			args = append(args, Token{Kind: css_lexer.TNumber, Text: strconv.Itoa(i)})
		}
		short := args[:len(args)-2]
		emit(w, 14, decl(Token{Kind: css_lexer.TFunction, Text: name, Children: &args, Whitespace: WhitespaceBefore}),
			decl(Token{Kind: css_lexer.TFunction, Text: name, Children: &short, Whitespace: WhitespaceBefore}))
	}
	emit(w, 9, decl(), decl(Token{Kind: css_lexer.TWhitespace}),
		decl(Token{Kind: css_lexer.TIdent, Text: "a", Whitespace: WhitespaceBefore},
			Token{Kind: css_lexer.TComma, Text: ",", Whitespace: WhitespaceAfter}, Token{Kind: css_lexer.TIdent, Text: "b"},
			Token{Kind: css_lexer.TComma, Text: ",", Whitespace: WhitespaceAfter}, Token{Kind: css_lexer.TIdent, Text: "c"}))
	for i := 0; i < 4; i++ {
		var prelude, block []Token
		var rules []Rule
		if i&1 != 0 {
			prelude = []Token{{Kind: css_lexer.TIdent, Text: "abc"}}
		}
		if i&2 != 0 {
			rules = []Rule{decl(), {Data: &RBadDeclaration{Tokens: g.tokens(2)}}}
			block = []Token{{Kind: css_lexer.TOpenBrace, Text: "{", Children: &[]Token{}}}
		}
		emit(w, 3, Rule{Data: &RKnownAt{AtToken: "supports", Prelude: prelude, Rules: rules}},
			Rule{Data: &RUnknownAt{AtToken: "other", Prelude: prelude, Block: block}},
			Rule{Data: &RQualified{Prelude: prelude, Rules: []Rule{decl(g.tokens(2)...)}}})
	}
}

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

func mediaCases(w *bufio.Writer, g gen) {
	plain := MediaQuery{Loc: g.loc(), Data: &MQPlainOrBoolean{Name: "color"}}
	empty := MediaQuery{Loc: g.loc(), Data: &MQPlainOrBoolean{Name: "hover", ValueOrNil: []Token{}}}
	not := MediaQuery{Loc: g.loc(), Data: &MQNot{Inner: plain}}
	either := MediaQuery{Loc: g.loc(), Data: &MQBinary{Op: MQBinaryOpOr, Terms: []MediaQuery{not, empty}}}
	both := MediaQuery{Loc: g.loc(), Data: &MQBinary{Op: MQBinaryOpAnd, Terms: []MediaQuery{plain, either}}}
	screen := MediaQuery{Loc: g.loc(), Data: &MQType{Type: "screen", Op: MQTypeOpOnly, AndOrNull: either}}
	printType := MediaQuery{Loc: g.loc(), Data: &MQType{Type: "print", Op: MQTypeOpNot, AndOrNull: both}}
	for mask := 0; mask < 8; mask++ {
		c := &ImportConditions{}
		if mask&1 != 0 {
			c.Layers = []Token{{Kind: css_lexer.TIdent, Text: "layer"}}
		}
		if mask&2 != 0 {
			c.Supports = []Token{{Kind: css_lexer.TFunction, Text: "supports", Children: &[]Token{{Kind: css_lexer.TIdent, Text: "color"}}}}
		}
		if mask&4 != 0 {
			c.Queries = []MediaQuery{screen, printType}
		}
		emit(w, 15, Rule{Data: &RAtImport{ImportRecordIndex: uint32(mask % 2), ImportConditions: c}})
	}
	for i := 0; i < 6; i++ {
		q := MediaQuery{Data: &MQRange{Name: "width", NameLoc: g.loc(), BeforeCmp: MQCmp(i), AfterCmp: MQCmp(5 - i),
			Before: []Token{{Text: "1px", Kind: css_lexer.TDimension, UnitOffset: 1}}, After: []Token{{Text: "2px", Kind: css_lexer.TDimension, UnitOffset: 1}}}}
		emit(w, 6+i, Rule{Data: &RAtMedia{Queries: []MediaQuery{g.query(i, 3), q, not}}})
	}
	emit(w, 7, Rule{Data: &RAtMedia{Queries: []MediaQuery{screen, printType}}}, Rule{Data: &RAtMedia{}})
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
		r := &RAtImport{ImportRecordIndex: uint32(g.Intn(2))}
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
	if g.Intn(5) == 0 {
		n.Name.Kind = css_lexer.TDelimAmpersand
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
		data = &SSPseudoClassWithSelectorList{Selectors: g.selectors(depth - 1), Index: indices[g.Intn(len(indices))], Kind: PseudoClassKind(g.Intn(10))}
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

var indices = []NthIndex{{}, {A: "-1", B: "3"}, {A: "1", B: "-2"}, {A: "2"}, {B: "odd"}, {A: "3", B: "2"}, {B: "1234567890123456789012345678901234567890"}}

func selectorCases(w *bufio.Writer, g gen) {
	ns := &NamespacedName{Name: NameToken{Kind: css_lexer.TIdent, Text: "é", Range: g.span()}, NamespacePrefix: &NameToken{Kind: css_lexer.TIdent, Text: "svg", Range: g.span()}}
	amp := &NamespacedName{Name: NameToken{Kind: css_lexer.TDelimAmpersand, Range: g.span()}, NamespacePrefix: &NameToken{Kind: css_lexer.TDelimAsterisk, Range: g.span()}}
	class := CompoundSelector{SubclassSelectors: []SubclassSelector{{Data: &SSClass{Name: ast.LocRef{Loc: g.loc(), Ref: ast.Ref{InnerIndex: 4}}}, Range: g.span()}}}
	typed := CompoundSelector{TypeSelector: ns}
	for i := 0; i < 10; i++ {
		first := class
		if i%2 != 0 {
			first = typed
		}
		index := indices[i%len(indices)]
		list := &SSPseudoClassWithSelectorList{Kind: PseudoClassKind(i), Index: index, Selectors: []ComplexSelector{{Selectors: []CompoundSelector{first, typed}}, {Selectors: []CompoundSelector{class}}}}
		comp := CompoundSelector{
			TypeSelector: amp, NestingSelectorLocs: []logger.Loc{g.loc(), g.loc()}, Combinator: Combinator{Loc: g.loc(), Byte: '>'},
			SubclassSelectors: []SubclassSelector{
				{Data: &SSHash{Name: ast.LocRef{Loc: g.loc(), Ref: ast.Ref{}}}, Range: g.span()},
				{Data: &SSAttribute{NamespacedName: *ns, MatcherOp: "=", MatcherValue: []string{"a", "é", "a b", "1", "a\"b"}[i%5], MatcherModifier: 'i'}, Range: g.span()},
				{Data: &SSPseudoClass{Name: "is"}, Range: g.span()},
				{Data: &SSPseudoClass{Name: "is", Args: []Token{}}, Range: g.span()},
				{Data: &SSPseudoClass{Name: "before", IsElement: true}, Range: g.span()},
				{Data: list, Range: g.span()},
			},
		}
		selectors := []ComplexSelector{{Selectors: []CompoundSelector{typed, comp}}, {Selectors: []CompoundSelector{class}}}
		emit(w, 4+i, Rule{Data: &RSelector{Selectors: selectors}})
	}
	for i := 0; i < 4; i++ {
		scope := &RAtScope{Rules: []Rule{{Data: &RSelector{Selectors: []ComplexSelector{{Selectors: []CompoundSelector{typed, class}}}}}}}
		if i&1 != 0 {
			scope.Start = []ComplexSelector{{Selectors: []CompoundSelector{class}}, {Selectors: []CompoundSelector{typed}}}
		}
		if i&2 != 0 {
			scope.End = []ComplexSelector{{Selectors: []CompoundSelector{typed}}}
		}
		emit(w, 5, Rule{Data: scope})
	}
}

func randomTrees(w *bufio.Writer, g gen) {
	for i := 0; i < ruleKinds*12; i++ {
		rules := []Rule{g.rule(i%ruleKinds, 3)}
		rules = append(rules, g.rules(3)...)
		emit(w, 1+g.Intn(40), rules...)
	}
}

// These malformed trees can't come from the parser. Check the printer's
// internal errors separately from Go's bounds and nil pointer checks.
func invalidTrees(w *bufio.Writer) {
	selector := func(c CompoundSelector) R {
		return &RSelector{Selectors: []ComplexSelector{{Selectors: []CompoundSelector{c}}}}
	}
	token := func(t Token) R { return &RDeclaration{Value: []Token{t}} }
	for _, r := range []R{
		nil,
		&RAtMedia{Queries: []MediaQuery{{}}},
		selector(CompoundSelector{SubclassSelectors: []SubclassSelector{{}}}),
		selector(CompoundSelector{TypeSelector: &NamespacedName{}}),
		selector(CompoundSelector{TypeSelector: &NamespacedName{NamespacePrefix: &NameToken{}, Name: NameToken{Kind: css_lexer.TIdent}}}),
		&RAtImport{ImportRecordIndex: ^uint32(0)},
		token(Token{Kind: css_lexer.TURL, PayloadIndex: ^uint32(0)}),
		token(Token{Kind: css_lexer.TSymbol, PayloadIndex: ^uint32(0)}),
		token(Token{Kind: css_lexer.TDimension, UnitOffset: ^uint16(0)}),
		token(Token{Kind: css_lexer.TFunction}),
	} {
		rules := []Rule{{Data: r}}
		func() {
			defer func() {
				failure := recover()
				if failure == nil {
					panic("expected a printer panic")
				}
				kind := "runtime"
				if failure == "Internal error" {
					kind = "internal"
				}
				fmt.Fprintf(w, "panic\t%s\t%s\n", kind, tree(rules))
			}()
			css_printer.Print(AST{Rules: rules, ImportRecords: records}, symbols, css_printer.Options{})
		}()
	}
}
