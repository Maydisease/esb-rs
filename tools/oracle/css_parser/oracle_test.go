package css_parser

import (
	"bufio"
	"encoding/hex"
	"fmt"
	goast "go/ast"
	"go/constant"
	goparser "go/parser"
	gotoken "go/token"
	"os"
	"sort"
	"strings"
	"testing"

	esast "github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

const coreCompatMask = compat.Nesting | compat.MediaRange | compat.IsPseudoClass

type oracleCase struct {
	input     string
	loader    config.Loader
	flags     uint32
	targetEnv string
}

const (
	flagMinifySyntax        uint32 = 1 << 0
	flagMinifyWhitespace    uint32 = 1 << 1
	flagMinifyIdentifiers   uint32 = 1 << 2
	flagCompatNesting       uint32 = 1 << 3
	flagCompatMediaRange    uint32 = 1 << 4
	flagCompatIsPseudo      uint32 = 1 << 5
	flagCompatInsetProperty uint32 = 1 << 6
	flagAllPrefixes         uint32 = 1 << 7
	flagCustomMozWidth      uint32 = 1 << 8
)

func optionsFromFlags(loader config.Loader, flags uint32, targetEnv string) Options {
	var unsupported compat.CSSFeature
	if (flags & flagCompatNesting) != 0 {
		unsupported |= compat.Nesting
	}
	if (flags & flagCompatMediaRange) != 0 {
		unsupported |= compat.MediaRange
	}
	if (flags & flagCompatIsPseudo) != 0 {
		unsupported |= compat.IsPseudoClass
	}
	if (flags & flagCompatInsetProperty) != 0 {
		unsupported |= compat.InsetProperty
	}
	var prefixData map[css_ast.D]compat.CSSPrefix
	if (flags & flagAllPrefixes) != 0 {
		prefixData = compat.CSSPrefixData(map[compat.Engine]compat.Semver{
			compat.Chrome:  {Parts: []int{0}},
			compat.Edge:    {Parts: []int{0}},
			compat.Firefox: {Parts: []int{0}},
			compat.IE:      {Parts: []int{0}},
			compat.IOS:     {Parts: []int{0}},
			compat.Opera:   {Parts: []int{0}},
			compat.Safari:  {Parts: []int{0}},
		})
	}
	if (flags & flagCustomMozWidth) != 0 {
		if prefixData == nil {
			prefixData = make(map[css_ast.D]compat.CSSPrefix)
		}
		prefixData[css_ast.DWidth] = compat.WebkitPrefix | compat.MozPrefix
		prefixData[css_ast.DHeight] = compat.MozPrefix
	}
	return OptionsFromConfig(loader, &config.Options{
		MinifySyntax:           (flags & flagMinifySyntax) != 0,
		MinifyWhitespace:       (flags & flagMinifyWhitespace) != 0,
		MinifyIdentifiers:      (flags & flagMinifyIdentifiers) != 0,
		UnsupportedCSSFeatures: unsupported,
		OriginalTargetEnv:      targetEnv,
		CSSPrefixData:          prefixData,
	})
}

func loaderNum(loader config.Loader) int {
	switch loader {
	case config.LoaderGlobalCSS:
		return 1
	case config.LoaderLocalCSS:
		return 2
	default:
		return 0
	}
}

// Serialize css_ast.AST in prefix notation matching internal/css_ast/tests/golden.rs,
// extended with AST metadata (import records, symbols, scopes, layers, char freq).
// Non-optional slices always print their length (including 0); the 4 optional slice
// fields (RKnownAt.Rules, RAtLayer.Rules, SSPseudoClass.Args, MQPlainOrBoolean.ValueOrNil)
// print "-" for nil and a length (including 0) for non-nil.
type serializer struct {
	b strings.Builder
}

func (s *serializer) str(v string) {
	fmt.Fprintf(&s.b, "x%x ", v)
}

func (s *serializer) bytes(v string) {
	fmt.Fprintf(&s.b, "x%x ", v)
}

func (s *serializer) num(v int64) {
	fmt.Fprintf(&s.b, "%d ", v)
}

func (s *serializer) unum(v uint64) {
	fmt.Fprintf(&s.b, "%d ", v)
}

func (s *serializer) flag(v bool) {
	if v {
		s.b.WriteString("1 ")
	} else {
		s.b.WriteString("0 ")
	}
}

func (s *serializer) loc(v logger.Loc) {
	s.num(int64(v.Start))
}

func (s *serializer) rng(v logger.Range) {
	s.loc(v.Loc)
	s.num(int64(v.Len))
}

func (s *serializer) ref(v esast.Ref) {
	s.unum(uint64(v.SourceIndex))
	s.unum(uint64(v.InnerIndex))
}

func (s *serializer) locRef(v esast.LocRef) {
	s.loc(v.Loc)
	s.ref(v.Ref)
}

func (s *serializer) token(t css_ast.Token) {
	if t.Children == nil {
		s.b.WriteString("- ")
	} else {
		s.b.WriteString("+ ")
		s.tokens(*t.Children)
	}
	s.bytes(t.Text)
	s.loc(t.Loc)
	s.unum(uint64(t.PayloadIndex))
	s.unum(uint64(t.UnitOffset))
	s.unum(uint64(t.Kind))
	s.unum(uint64(t.Whitespace))
}

func (s *serializer) tokens(ts []css_ast.Token) {
	s.num(int64(len(ts)))
	for _, t := range ts {
		s.token(t)
	}
}

func (s *serializer) optTokens(ts []css_ast.Token) {
	if ts == nil {
		s.b.WriteString("- ")
		return
	}
	s.tokens(ts)
}

func (s *serializer) nameToken(t css_ast.NameToken) {
	s.str(t.Text)
	s.rng(t.Range)
	s.unum(uint64(t.Kind))
}

func (s *serializer) namespacedName(n css_ast.NamespacedName) {
	if n.NamespacePrefix == nil {
		s.b.WriteString("- ")
	} else {
		s.b.WriteString("+ ")
		s.nameToken(*n.NamespacePrefix)
	}
	s.nameToken(n.Name)
}

func (s *serializer) nth(n css_ast.NthIndex) {
	s.str(n.A)
	s.str(n.B)
}

func (s *serializer) subclass(ss css_ast.SubclassSelector) {
	switch d := ss.Data.(type) {
	case nil:
		s.b.WriteString("- ")
	case *css_ast.SSHash:
		s.b.WriteString("SSHash ")
		s.locRef(d.Name)
	case *css_ast.SSClass:
		s.b.WriteString("SSClass ")
		s.locRef(d.Name)
	case *css_ast.SSAttribute:
		s.b.WriteString("SSAttribute ")
		s.str(d.MatcherOp)
		s.str(d.MatcherValue)
		s.namespacedName(d.NamespacedName)
		s.unum(uint64(d.MatcherModifier))
	case *css_ast.SSPseudoClass:
		s.b.WriteString("SSPseudoClass ")
		s.str(d.Name)
		s.optTokens(d.Args)
		s.flag(d.IsElement)
	case *css_ast.SSPseudoClassWithSelectorList:
		s.b.WriteString("SSPseudoClassWithSelectorList ")
		s.selectors(d.Selectors)
		s.nth(d.Index)
		s.unum(uint64(d.Kind))
	default:
		panic(fmt.Sprintf("unknown SS %T", d))
	}
	s.rng(ss.Range)
}

func (s *serializer) compound(c css_ast.CompoundSelector) {
	if c.TypeSelector == nil {
		s.b.WriteString("- ")
	} else {
		s.b.WriteString("+ ")
		s.namespacedName(*c.TypeSelector)
	}
	s.num(int64(len(c.SubclassSelectors)))
	for _, ss := range c.SubclassSelectors {
		s.subclass(ss)
	}
	s.num(int64(len(c.NestingSelectorLocs)))
	for _, loc := range c.NestingSelectorLocs {
		s.loc(loc)
	}
	s.loc(c.Combinator.Loc)
	s.unum(uint64(c.Combinator.Byte))
	s.flag(c.WasEmptyFromLocalOrGlobal)
}

func (s *serializer) complex(c css_ast.ComplexSelector) {
	s.num(int64(len(c.Selectors)))
	for _, sel := range c.Selectors {
		s.compound(sel)
	}
}

func (s *serializer) selectors(sels []css_ast.ComplexSelector) {
	s.num(int64(len(sels)))
	for _, sel := range sels {
		s.complex(sel)
	}
}

func (s *serializer) query(q css_ast.MediaQuery) {
	s.loc(q.Loc)
	switch d := q.Data.(type) {
	case nil:
		s.b.WriteString("- ")
	case *css_ast.MQType:
		s.b.WriteString("MQType ")
		s.unum(uint64(d.Op))
		s.str(d.Type)
		s.query(d.AndOrNull)
	case *css_ast.MQNot:
		s.b.WriteString("MQNot ")
		s.query(d.Inner)
	case *css_ast.MQBinary:
		s.b.WriteString("MQBinary ")
		s.unum(uint64(d.Op))
		s.queries(d.Terms)
	case *css_ast.MQArbitraryTokens:
		s.b.WriteString("MQArbitraryTokens ")
		s.tokens(d.Tokens)
	case *css_ast.MQPlainOrBoolean:
		s.b.WriteString("MQPlainOrBoolean ")
		s.str(d.Name)
		s.optTokens(d.ValueOrNil)
	case *css_ast.MQRange:
		s.b.WriteString("MQRange ")
		s.tokens(d.Before)
		s.str(d.Name)
		s.tokens(d.After)
		s.loc(d.NameLoc)
		s.unum(uint64(d.BeforeCmp))
		s.unum(uint64(d.AfterCmp))
	default:
		panic(fmt.Sprintf("unknown MQ %T", d))
	}
}

func (s *serializer) queries(qs []css_ast.MediaQuery) {
	s.num(int64(len(qs)))
	for _, q := range qs {
		s.query(q)
	}
}

func (s *serializer) conditions(c css_ast.ImportConditions) {
	s.queries(c.Queries)
	s.tokens(c.Layers)
	s.tokens(c.Supports)
}

func (s *serializer) rule(r css_ast.Rule) {
	switch d := r.Data.(type) {
	case nil:
		s.b.WriteString("- ")
	case *css_ast.RAtImport:
		s.b.WriteString("RAtImport ")
		if d.ImportConditions == nil {
			s.b.WriteString("- ")
		} else {
			s.b.WriteString("+ ")
			s.conditions(*d.ImportConditions)
		}
		s.unum(uint64(d.ImportRecordIndex))
	case *css_ast.RAtMedia:
		s.b.WriteString("RAtMedia ")
		s.queries(d.Queries)
		s.rules(d.Rules)
		s.loc(d.CloseBraceLoc)
	case *css_ast.RSelector:
		s.b.WriteString("RSelector ")
		s.selectors(d.Selectors)
		s.rules(d.Rules)
		s.loc(d.CloseBraceLoc)
	case *css_ast.RAtScope:
		s.b.WriteString("RAtScope ")
		s.selectors(d.Start)
		s.selectors(d.End)
		s.rules(d.Rules)
		s.loc(d.CloseBraceLoc)
	case *css_ast.RAtCharset:
		s.b.WriteString("RAtCharset ")
		s.str(d.Encoding)
	case *css_ast.RAtKeyframes:
		s.b.WriteString("RAtKeyframes ")
		s.str(d.AtToken)
		s.locRef(d.Name)
		s.num(int64(len(d.Blocks)))
		for _, b := range d.Blocks {
			s.num(int64(len(b.Selectors)))
			for _, sel := range b.Selectors {
				s.str(sel)
			}
			s.rules(b.Rules)
			s.loc(b.Loc)
			s.loc(b.CloseBraceLoc)
		}
		s.loc(d.CloseBraceLoc)
	case *css_ast.RKnownAt:
		s.b.WriteString("RKnownAt ")
		s.str(d.AtToken)
		s.tokens(d.Prelude)
		s.optRules(d.Rules)
		s.loc(d.CloseBraceLoc)
	case *css_ast.RUnknownAt:
		s.b.WriteString("RUnknownAt ")
		s.str(d.AtToken)
		s.tokens(d.Prelude)
		s.tokens(d.Block)
	case *css_ast.RQualified:
		s.b.WriteString("RQualified ")
		s.tokens(d.Prelude)
		s.rules(d.Rules)
		s.loc(d.CloseBraceLoc)
	case *css_ast.RDeclaration:
		s.b.WriteString("RDeclaration ")
		s.str(d.KeyText)
		s.tokens(d.Value)
		s.rng(d.KeyRange)
		s.unum(uint64(d.Key))
		s.flag(d.Important)
	case *css_ast.RBadDeclaration:
		s.b.WriteString("RBadDeclaration ")
		s.tokens(d.Tokens)
	case *css_ast.RComment:
		s.b.WriteString("RComment ")
		s.bytes(d.Text)
	case *css_ast.RAtLayer:
		s.b.WriteString("RAtLayer ")
		s.num(int64(len(d.Names)))
		for _, parts := range d.Names {
			s.num(int64(len(parts)))
			for _, part := range parts {
				s.str(part)
			}
		}
		s.optRules(d.Rules)
		s.loc(d.CloseBraceLoc)
	default:
		panic(fmt.Sprintf("unknown R %T", d))
	}
	s.loc(r.Loc)
}

func (s *serializer) rules(rs []css_ast.Rule) {
	s.num(int64(len(rs)))
	for _, r := range rs {
		s.rule(r)
	}
}

func (s *serializer) optRules(rs []css_ast.Rule) {
	if rs == nil {
		s.b.WriteString("- ")
		return
	}
	s.rules(rs)
}

func (s *serializer) scope(m map[string]esast.LocRef) {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	s.num(int64(len(keys)))
	for _, k := range keys {
		s.str(k)
		s.locRef(m[k])
	}
}

func (s *serializer) layers(ls [][]string) {
	s.num(int64(len(ls)))
	for _, parts := range ls {
		s.num(int64(len(parts)))
		for _, part := range parts {
			s.str(part)
		}
	}
}

func (s *serializer) composes(m map[esast.Ref]*css_ast.Composes) {
	refs := make([]esast.Ref, 0, len(m))
	for r := range m {
		refs = append(refs, r)
	}
	sort.Slice(refs, func(i, j int) bool {
		if refs[i].SourceIndex != refs[j].SourceIndex {
			return refs[i].SourceIndex < refs[j].SourceIndex
		}
		return refs[i].InnerIndex < refs[j].InnerIndex
	})
	s.num(int64(len(refs)))
	for _, r := range refs {
		s.ref(r)
		c := m[r]
		s.num(int64(len(c.Names)))
		for _, name := range c.Names {
			s.locRef(name)
		}
		s.num(int64(len(c.ImportedNames)))
		for _, imp := range c.ImportedNames {
			s.str(imp.Alias)
			s.loc(imp.AliasLoc)
			s.unum(uint64(imp.ImportRecordIndex))
		}
		props := make([]string, 0, len(c.Properties))
		for k := range c.Properties {
			props = append(props, k)
		}
		sort.Strings(props)
		s.num(int64(len(props)))
		for _, k := range props {
			s.str(k)
			s.loc(c.Properties[k])
		}
	}
}

func serializeAST(tree css_ast.AST) string {
	var s serializer
	s.rules(tree.Rules)
	// Symbols
	s.num(int64(len(tree.Symbols)))
	for _, sym := range tree.Symbols {
		s.unum(uint64(sym.Kind))
		s.str(sym.OriginalName)
		s.unum(uint64(sym.UseCountEstimate))
		s.ref(sym.Link)
	}
	// ImportRecords
	s.num(int64(len(tree.ImportRecords)))
	for _, rec := range tree.ImportRecords {
		s.unum(uint64(rec.Kind))
		s.str(rec.Path.Text)
		s.rng(rec.Range)
		s.unum(uint64(rec.Flags))
	}
	// LocalSymbols
	s.num(int64(len(tree.LocalSymbols)))
	for _, lr := range tree.LocalSymbols {
		s.locRef(lr)
	}
	// Scopes
	s.scope(tree.LocalScope)
	s.scope(tree.GlobalScope)
	// Composes
	s.composes(tree.Composes)
	// Layers
	s.layers(tree.LayersPreImport)
	s.layers(tree.LayersPostImport)
	// Line count & SourceMapComment
	s.num(int64(tree.ApproximateLineCount))
	s.str(tree.SourceMapComment.Text)
	s.rng(tree.SourceMapComment.Range)
	// CharFreq
	if tree.CharFreq == nil {
		s.b.WriteString("- ")
	} else {
		s.b.WriteString("+ ")
		for _, c := range *tree.CharFreq {
			s.num(int64(c))
		}
	}
	return strings.TrimSuffix(s.b.String(), " ")
}

func serializeLogs(msgs []logger.Msg) string {
	var sb strings.Builder
	for _, msg := range msgs {
		fmt.Fprintf(&sb, "[id=%d kind=%d", msg.ID, msg.Kind)
		if msg.Data.Location != nil && msg.Data.Location.Suggestion != "" {
			fmt.Fprintf(&sb, " sug=%q", msg.Data.Location.Suggestion)
		}
		sb.WriteString("]\n")
		sb.WriteString(msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
	}
	return sb.String()
}

// Detect whether an input under the given options reaches any function in seam_decls.rs
// (colors and gradients).
func reachesSeam(input string, loader config.Loader, flags uint32) bool {
	return reachesColorSeam(input, loader, flags)
}

// Extract string literals from constant expressions in css_parser_test.go.
func evalStringExpr(e goast.Expr) (string, bool) {
	switch x := e.(type) {
	case *goast.BasicLit:
		if x.Kind == gotoken.STRING {
			v := constant.MakeFromLiteral(x.Value, gotoken.STRING, 0)
			if v.Kind() == constant.String {
				return constant.StringVal(v), true
			}
		}
	case *goast.BinaryExpr:
		if x.Op == gotoken.ADD {
			a, okA := evalStringExpr(x.X)
			b, okB := evalStringExpr(x.Y)
			if okA && okB {
				return a + b, true
			}
		}
	case *goast.ParenExpr:
		return evalStringExpr(x.X)
	}
	return "", false
}

func evalFeatureExpr(e goast.Expr) (uint32, bool) {
	switch x := e.(type) {
	case *goast.SelectorExpr:
		switch x.Sel.Name {
		case "Nesting":
			return flagCompatNesting, true
		case "MediaRange":
			return flagCompatMediaRange, true
		case "IsPseudoClass":
			return flagCompatIsPseudo, true
		case "InsetProperty":
			return flagCompatInsetProperty, true
		default:
			return 0, true
		}
	case *goast.BinaryExpr:
		if x.Op == gotoken.OR {
			a, okA := evalFeatureExpr(x.X)
			b, okB := evalFeatureExpr(x.Y)
			if okA && okB {
				return a | b, true
			}
		}
	case *goast.ParenExpr:
		return evalFeatureExpr(x.X)
	}
	return 0, false
}

func extractCorpusFromGoTests(t *testing.T) []oracleCase {
	fset := gotoken.NewFileSet()
	file, err := goparser.ParseFile(fset, "css_parser_test.go", nil, 0)
	if err != nil {
		t.Fatal(err)
	}

	var cases []oracleCase
	goast.Inspect(file, func(n goast.Node) bool {
		call, ok := n.(*goast.CallExpr)
		if !ok {
			return true
		}
		ident, ok := call.Fun.(*goast.Ident)
		if !ok {
			return true
		}
		var (
			argIdx int
			loader = config.LoaderCSS
			flags  uint32
		)
		switch ident.Name {
		case "expectPrinted":
			argIdx = 1
		case "expectPrintedLocal":
			argIdx = 1
			loader = config.LoaderLocalCSS
		case "expectPrintedMinify":
			argIdx = 1
			flags = flagMinifyWhitespace
		case "expectPrintedMangle":
			argIdx = 1
			flags = flagMinifySyntax
		case "expectPrintedMangleMinify":
			argIdx = 1
			flags = flagMinifySyntax | flagMinifyWhitespace
		case "expectPrintedWithAllPrefixes":
			argIdx = 1
			flags = flagAllPrefixes
		case "expectPrintedLower":
			argIdx = 1
			flags = flagCompatNesting | flagCompatMediaRange | flagCompatIsPseudo | flagCompatInsetProperty
		case "expectPrintedLowerMangle":
			argIdx = 1
			flags = flagMinifySyntax | flagCompatNesting | flagCompatMediaRange | flagCompatIsPseudo | flagCompatInsetProperty
		case "expectPrintedLowerMinify":
			argIdx = 1
			flags = flagMinifyWhitespace | flagCompatNesting | flagCompatMediaRange | flagCompatIsPseudo | flagCompatInsetProperty
		case "expectPrintedLowerUnsupported":
			if len(call.Args) < 3 {
				return true
			}
			f, ok := evalFeatureExpr(call.Args[1])
			if !ok {
				return true
			}
			flags = f
			argIdx = 2
		default:
			return true
		}
		if len(call.Args) <= argIdx {
			return true
		}
		input, ok := evalStringExpr(call.Args[argIdx])
		if !ok {
			return true
		}
		// Mark color/gradient seam cases in the TSV instead of dropping them,
		// while still testing the non-seam version if default options don't hit the seam.
		if reachesSeam(input, loader, flags) && flags != 0 && !reachesSeam(input, config.LoaderCSS, 0) {
			cases = append(cases, oracleCase{input: input, loader: config.LoaderCSS, flags: 0})
		}
		cases = append(cases, oracleCase{input: input, loader: loader, flags: flags})
		return true
	})
	return cases
}

func generatedCases() []oracleCase {
	var cases []oracleCase
	add := func(input string, loader config.Loader, flags uint32, targetEnv string) {
		if reachesSeam(input, loader, flags) {
			panic(fmt.Sprintf("generated case hits seam: %q (flags=%d)", input, flags))
		}
		cases = append(cases, oracleCase{input: input, loader: loader, flags: flags, targetEnv: targetEnv})
	}

	// 1. Every at-rule (known, unknown, empty, declarations, inherit-context, qualified-or-empty)
	atRules := []string{
		"@charset \"UTF-8\";",
		"@charset \"utf-8\";",
		"@charset \"ISO-8859-1\";",
		"@charset 'latin1';",
		"@charset;",
		"@charset \"UTF-8\"",
		"@charset 123;",
		"a {} @charset \"UTF-8\";",
		"@import \"a.css\"; @charset \"UTF-8\";",
		"@layer a; @charset \"UTF-8\";",
		"@media screen { @charset \"UTF-8\"; }",
		"@import \"a.css\";",
		"@import url(a.css);",
		"@import url(\"a.css\");",
		"@import url(  'a.css'  );",
		"@import url('a.css'",
		"@import url();",
		"@import 123;",
		"@import \"a.css\" layer;",
		"@import \"a.css\" layer(foo.bar);",
		"@import \"a.css\" supports(display: grid);",
		"@import \"a.css\" layer(a) supports(display: flex) screen and (width >= 600px);",
		"@import \"a.css\" layer supports((--foo: )) (100px <= width < 200px);",
		"@import \"a.css\" screen, print;",
		"@import \"a.css\" { a {} }",
		"@import \"a.css\"",
		"@layer pre; @import \"a.css\"; @layer post;",
		"@layer pre {} @import \"a.css\";",
		"@import \"a.css\"; @layer mid; @import \"b.css\";",
		"a {} @import \"a.css\";",
		"@media screen { @import \"a.css\"; }",
		"@namespace url(http://www.w3.org/1999/xhtml);",
		"@namespace svg url(http://www.w3.org/2000/svg);",
		"@font-face { src: url(a.woff2); font-display: swap; }",
		"@font-face {}",
		"@page :first { @top-left { content: 'a'; } @bottom-right-corner {} }",
		"@page { @top-center {} @top-right {} @bottom-left {} @bottom-left-corner {} @bottom-center {} @bottom-right {} @left-top {} @left-middle {} @left-bottom {} @right-top {} @right-middle {} @right-bottom {} @top-left-corner {} @top-right-corner {} }",
		"@viewport { width: device-width; }",
		"@-ms-viewport { width: device-width; }",
		"@document url-prefix() { a { display: block; } }",
		"@-moz-document url-prefix() { a { display: block; } }",
		"@supports (display: grid) { a { display: grid; } }",
		"@supports (--foo: ) { a { display: block; } }",
		"@supports (--foo:  ) { a { display: block; } }",
		"@supports (display: grid) {}",
		"@supports ;",
		"@font-palette-values --p { base-palette: 1; }",
		"@font-palette-values --p {}",
		"@counter-style thumbs { system: cyclic; symbols: \"+\"; }",
		"@counter-style 123 { system: cyclic; }",
		"@font-feature-values Foo { @styleset { a: 1; } @annotation { b: 2; } @character-variant { c: 3; } @historical-forms { d: 4; } @ornaments { e: 5; } @stylistic { f: 6; } @swash { g: 7; } }",
		"@container sidebar (min-width: 400px) { .card { display: flex; } }",
		"@container not (min-width: 400px) { .card { display: flex; } }",
		"@container (min-width: 400px) {}",
		"@starting-style { a { opacity: 0; } }",
		"@starting-style {}",
		"@position-try --custom { position-area: top; }",
		"@view-transition { navigation: auto; }",
		"@unknown-at foo bar;",
		"@unknown-at foo { a: url(x.png); }",
		"@unknown-at foo { a: 1 }",
		"@scope (.card) to (.content) { p { display: block; } }",
		"@scope (.card) { p { display: block; } }",
		"@scope to (.content) { p { display: block; } }",
		"@scope { p { display: block; } }",
		"@scope (123) { p { display: block; } }",
		"@scope (.card) to 123 { p { display: block; } }",
		"@scope (.card) to (123) { p { display: block; } }",
		"@scope (.card) ;",
		"@layer a;",
		"@layer a, b.c, d.e.f;",
		"@layer a { @layer b { div { display: block; } } }",
		"@layer a { @layer b {} }",
		"@layer { @layer inner { div { display: block; } } }",
		"@layer {}",
		"@layer a {}",
		"@layer initial;",
		"@layer inherit;",
		"@layer unset;",
		"@layer a.initial;",
		"@layer a, b {}",
		"@layer a",
		"@media screen { @layer a }",
		"@layer a }",
		"@layer a 123;",
		"@layer a.123;",
		"@keyframes spin { from { opacity: 0 } 50%, 75% { opacity: .5 } 100% { opacity: 1 } }",
		"@keyframes spin { from {} to { opacity: 1 } }",
		"@keyframes spin { from {} to {} }",
		"@keyframes 'quoted-name' { from { opacity: 0 } }",
		"@-webkit-keyframes wk { 0% { opacity: 0 } }",
		"@-moz-keyframes mz { 100% { opacity: 1 } }",
		"@-ms-keyframes ms { to { opacity: 1 } }",
		"@-o-keyframes op { from { opacity: 0 } }",
		"@keyframes bad { from { opacity: 0 } 10px { opacity: 1 } }",
		"@keyframes bad { 0% 50% { opacity: 0 } }",
		"@keyframes bad { 0%, { opacity: 0 } }",
		"@keyframes bad { {} }",
		"@keyframes bad { 0% }",
		"@keyframes bad { 0%",
		"@keyframes bad {",
		"@keyframes bad { unknown { opacity: 0 } }",
		"@keyframes {}",
	}
	for _, css := range atRules {
		for _, flags := range []uint32{
			0,
			flagMinifySyntax,
			flagMinifyWhitespace,
			flagMinifySyntax | flagMinifyWhitespace,
			flagCompatNesting | flagCompatMediaRange | flagCompatIsPseudo,
			flagMinifySyntax | flagCompatNesting | flagCompatMediaRange | flagCompatIsPseudo,
		} {
			add(css, config.LoaderCSS, flags, "")
		}
	}

	// 2. CSS modules: local, global, minifyIdentifiers (CharFreq!), symbols, scopes
	moduleCases := []string{
		".a { display: block; } #b { display: block; }",
		":local(.a) :global(.b) { display: block; }",
		":global(.a) :local(.b) { display: block; }",
		":local .a .b :global .c .d { display: block; }",
		":global .a :local .b { display: block; }",
		".foo:local(.bar) { display: block; }",
		"div:local(span) { display: block; }",
		".foo:local(div) { display: block; }",
		".foo:local(&) { display: block; }",
		"div:local(.a .b):hover { display: block; }",
		"div:local(+ .foo):hover { display: block; }",
		":local { .a { display: block; } :global { .b { display: block; } } }",
		".a { :global { display: block; } }",
		".a { :local { display: block; } }",
		":local(.a, .b) { display: block; }",
		":global(.a, .b) { display: block; }",
		":is(:local(.a), :global(.b)) { display: block; }",
		":nth-child(2n+1 of :local(.a), :global(.b)) { display: block; }",
		"@keyframes fade { from { opacity: 0; } to { opacity: 1; } }",
		"@container card (width > 100px) { .a { display: block; } }",
		"@counter-style custom { system: cyclic; }",
		"/* comment */ /*! legal */ .a { display: block; } @import \"x.css\";",
		".a { background-image: url(img.png); } .a { display: block; }",
	}
	for _, css := range moduleCases {
		for _, loader := range []config.Loader{config.LoaderCSS, config.LoaderGlobalCSS, config.LoaderLocalCSS} {
			for _, flags := range []uint32{
				0,
				flagMinifyIdentifiers,
				flagMinifySyntax | flagMinifyIdentifiers,
				flagCompatNesting | flagMinifyIdentifiers,
			} {
				add(css, loader, flags, "")
			}
		}
	}

	// 3. Nesting in every form, with and without :is() support, with targetEnv
	nestingCases := []string{
		"a { & b { display: block; } }",
		"a { & > b { display: block; } }",
		"a { > b { display: block; } }",
		"a { + b { display: block; } }",
		"a { ~ b { display: block; } }",
		"a { & + b { display: block; } }",
		"a { & &.b { display: block; } }",
		"a { & .b:not(& .c) { display: block; } }",
		"a { .b, & div { display: block; } }",
		"a { & div, .b { display: block; } }",
		"a { & div, > span { display: block; } }",
		"a { & div, span { display: block; } }",
		"a { & { display: block; } }",
		"a { & { opacity: 1; } display: block; }",
		"a, b::before { & { display: block; } }",
		"a, b:before { & { display: block; } }",
		"a, b::after { @media screen { display: block; } }",
		"a, b::first-line { @supports (display: flex) { display: flex; } }",
		"a, b::first-letter { @layer foo { display: block; } }",
		"a::before { &:hover { display: block; } }",
		"a::before { @media screen { display: block; &:hover { opacity: 1; } } }",
		"a, b { c, d { display: block; } }",
		".a, .b, .c { & > & { display: block; } }",
		".a .b { :hover & { display: block; } }",
		".a .b { > &:hover { display: block; } }",
		".a .b { &:hover { display: block; } }",
		"div { span& { display: block; } }",
		"div { &span { display: block; } }",
		"div { .a &span { display: block; } }",
		"div { &ns|span { display: block; } }",
		"div { :is(&.foo) { display: block; } }",
		"div { :is(> &.foo) { display: block; } }",
		"& { display: block; }",
		"& .a { display: block; }",
		"a { & { } }",
		"@media screen { a { b { display: block; } } }",
		"@supports (display: grid) { a { b { display: block; } } }",
		"@supports (display: grid) { a { & {} } }",
		"@layer x { a { b { display: block; } } }",
		"@layer x { a { & {} } }",
		"div { @layer foo {} }",
		"div { @layer foo { display: block; } }",
		"div { @layer foo { &:hover { display: block; } } }",
		"div { @supports (display: grid) { display: grid; &:hover { opacity: 1; } } }",
		"div { @media screen { display: block; &:hover { opacity: 1; } } }",
		"div { @media screen { @layer foo { display: block; } } }",
		"div { --json: {\"a\": 1}; display: block; }",
		"div { --json : { a: 1; b: { c: 2 } }; display: block; }",
		"div { --not-json { display: block; } }",
		"div { a: b; c: d }",
		"@media screen { display: block; a { opacity: 1; } }",
		"> a, > b { & c { display: block; } }",
		"> .foo { .bar & { display: block; } }",
	}
	for _, css := range nestingCases {
		for _, tc := range []struct {
			flags uint32
			env   string
		}{
			{0, ""},
			{flagMinifySyntax, ""},
			{flagCompatNesting, ""},
			{flagCompatNesting | flagMinifySyntax, ""},
			{flagCompatNesting | flagCompatIsPseudo, ""},
			{flagCompatNesting | flagCompatIsPseudo, "chrome80"},
			{flagCompatNesting | flagCompatIsPseudo | flagMinifySyntax, "safari13"},
		} {
			add(css, config.LoaderCSS, tc.flags, tc.env)
		}
	}

	// 4. Media queries: ranges, boolean, plain, not, and, or, ratios, arbitrary tokens, invalid, nested @media unwrapping
	mediaCases := []string{
		"@media screen { a { display: block; } }",
		"@media not screen { a { display: block; } }",
		"@media only screen { a { display: block; } }",
		"@media not screen and (width: 100px) { a { display: block; } }",
		"@media only print and (color) and (hover: hover) { a { display: block; } }",
		"@media not (width: 100px) { a { display: block; } }",
		"@media not (not (width: 100px)) { a { display: block; } }",
		"@media not (not (not (width: 100px))) { a { display: block; } }",
		"@media not ((not (width: 1px)) and (not (height: 2px))) { a { display: block; } }",
		"@media not ((not (width: 1px)) or (not (height: 2px))) { a { display: block; } }",
		"@media not ((not (width: 1px)) and (height: 2px)) { a { display: block; } }",
		"@media ((width: 1px) and (height: 2px)) and (color) { a { display: block; } }",
		"@media ((width: 1px) or (height: 2px)) or (color) { a { display: block; } }",
		"@media ((width: 1px) and (height: 2px)) or (color) { a { display: block; } }",
		"@media (width = 100px) { a { display: block; } }",
		"@media (width < 100px) { a { display: block; } }",
		"@media (width <= 100px) { a { display: block; } }",
		"@media (width > 100px) { a { display: block; } }",
		"@media (width >= 100px) { a { display: block; } }",
		"@media (100px = width) { a { display: block; } }",
		"@media (100px < width) { a { display: block; } }",
		"@media (100px <= width) { a { display: block; } }",
		"@media (100px > width) { a { display: block; } }",
		"@media (100px >= width) { a { display: block; } }",
		"@media (100px < width < 200px) { a { display: block; } }",
		"@media (100px <= width <= 200px) { a { display: block; } }",
		"@media (200px > width > 100px) { a { display: block; } }",
		"@media (200px >= width >= 100px) { a { display: block; } }",
		"@media (100px < width > 200px) { a { display: block; } }",
		"@media (100px = width = 200px) { a { display: block; } }",
		"@media (width < = 100px) { a { display: block; } }",
		"@media (width > = 100px) { a { display: block; } }",
		"@media not (width = 100px) { a { display: block; } }",
		"@media not (width < 100px) { a { display: block; } }",
		"@media not (width <= 100px) { a { display: block; } }",
		"@media not (width > 100px) { a { display: block; } }",
		"@media not (width >= 100px) { a { display: block; } }",
		"@media not (100px < width) { a { display: block; } }",
		"@media not (100px < width < 200px) { a { display: block; } }",
		"@media (aspect-ratio: 16 / 9) { a { display: block; } }",
		"@media (16 / 9 <= aspect-ratio <= 21 / 9) { a { display: block; } }",
		"@media (min-color: 8) { a { display: block; } }",
		"@media foo(bar) { a { display: block; } }",
		"@media (width: 10px 20px) { a { display: block; } }",
		"@media (10px < width < ) { a { display: block; } }",
		"@media only { a { display: block; } }",
		"@media not { a { display: block; } }",
		"@media and { a { display: block; } }",
		"@media or { a { display: block; } }",
		"@media layer { a { display: block; } }",
		"@media not only { a { display: block; } }",
		"@media not 123 { a { display: block; } }",
		"@media 123 { a { display: block; } }",
		"@media screen and (a) or (b) { a { display: block; } }",
		"@media (a) and (b) or (c) { a { display: block; } }",
		"@media screen and { a { display: block; } }",
		"@media not (a { a { display: block; } }",
		"@media (a { a { display: block; } }",
		"@media screen { a { display: block; } @media screen { b { display: block; } } }",
		"@media screen { @media print { @media screen { a { display: block; } } } }",
	}
	for _, css := range mediaCases {
		for _, flags := range []uint32{
			0,
			flagMinifySyntax,
			flagCompatMediaRange,
			flagMinifySyntax | flagCompatMediaRange,
			flagMinifySyntax | flagMinifyWhitespace | flagCompatMediaRange,
		} {
			add(css, config.LoaderCSS, flags, "")
		}
	}

	// 5. Selectors, attributes, nth-child, pseudo-elements, numbers, times, calc warnings, comments, error recovery
	miscCases := []string{
		"",
		"   \t\n\r\f  ",
		"<!-- a { display: block; } -->",
		"/* regular */ /*! legal */ /* @license MIT */ /* @preserve */ a { display: block; } /*! trailing */",
		"/*# sourceMappingURL=a.css.map */ a { display: block; }",
		"/*@ sourceMappingURL=b.css.map */ a { display: block; }",
		"a { opacity: 0.0; opacity: 0.50; opacity: -0.50; opacity: +0.50; opacity: 1.000; opacity: .0; opacity: -.0; opacity: +.0; opacity: 10.20; opacity: 0.; opacity: -0.; opacity: +0.; opacity: 00.5; opacity: 0.5; opacity: -0.5; opacity: +0.5; }",
		"a { width: 0.50%; width: 10.0%; width: 0.50px; width: 10.0px; }",
		"a { transition-duration: 1000ms; transition-duration: 10000ms; transition-duration: 500ms; transition-duration: 150ms; transition-duration: 100ms; transition-duration: 50ms; transition-duration: 10ms; transition-duration: 5ms; transition-duration: 1ms; transition-duration: 0ms; transition-duration: 000ms; transition-duration: 0000ms; transition-duration: -50ms; transition-duration: +50ms; }",
		"a { transition-duration: 0.1s; transition-duration: 0.055s; transition-duration: 0.01s; transition-duration: 0.0055s; transition-duration: 0.005s; transition-duration: 0.001s; transition-duration: 0.0001s; transition-duration: 1.5s; transition-duration: 0s; transition-duration: -0.05s; transition-duration: -0.01s; transition-duration: +0.01s; transition-duration: +500ms; transition-duration: 1e3ms; transition-duration: 1e-3s; }",
		"@layer a { @layer b {} @layer c {} } @layer a { @layer b, c; } @layer; @counter-style foo bar { system: cyclic; } @page { @top-left { display: block; } }",
		"a { &, .b { display: block; } & .c { display: block; } }",
		"@media (width:) { a { display: block; } } @media (width <) { a { display: block; } } @media (width >) { a { display: block; } } @media (aspect-ratio: 1 /) { a { display: block; } } @media (1px = width < 2px) { a { display: block; } } @media (1px < width = 2px) { a { display: block; } } @media (1px = width > 2px) { a { display: block; } } @media (1px > width = 2px) { a { display: block; } } @media not (1px = width) { a { display: block; } }",
		"a[x=y ii], a:nth-child(-0), a:nth-child(+0), a:nth-child(00), a:nth-child(0n), a:nth-child(02n) {}",
		"a { /*! inner legal */ display: block; } /*! outer legal */",
		"a { width: calc(1+2); width: calc(1-2); width: calc(1- 2); width: calc(1 -2); width: calc(-(1 + 2)); width: calc(+(1 + 2)); width: calc(1, -(2)); width: calc(1 + 2); width: calc(+); width: calc(-); width: calc(1 +); width: calc(1 -); }",
		"a { width: foo(1,); }",
		"a { --empty: ; --spaces:   ; --val: 1  2 ; --fn: var(  --a  ,  1  ); }",
		// Trailing "!important" boundary cases and neighbors
		"a { display:; display: ; display:important; display: important; display: important ; display:!; display: !; display: ! ; }",
		"a { display:!important; display: !important; display:! important; display: ! important; display: ! important ; }",
		"a { display:/*c*/!/*c*/important/*c*/; display: /*c*/ ! /*c*/ important /*c*/ ; display: block /*c*/ ! /*c*/ important /*c*/ ; }",
		"a { display: block !important; opacity: 1 ! IMPORTANT ; opacity: 2 !ImPoRtAnT; width: 10px !imp; height: 10px !; }",
		"a { display: block !important extra; display: !important 1; display: !important !important; }",
		"a { --x: !important; --y:!important; --z: ! important ; --w: 1 !important; --v: important; --u: !; }",
		"a { color: !important; color:! important; }",
		"a { backgroud: 1; colr: 1; --colr: 1; unknown-prop: 1; }",
		"a { missing-colon; } b { 123: 456; }",
		"a { display: block",
		"a[x][|x][*|x][ns|x][x=y][x='y'][x~=y][x|=y][x^=y][x$=y][x*=y][x=y i][x=y I][x=y s][x=y S][x=y z] {}",
		"a[x=123] {} a[x~z] {} a[|123] {} a[*x] {} a[x|123] {} a[x {}",
		"a|b, *|b, |b, *|*, a|*, |*, a|123 {}",
		"a#id, a#123, a.cls, a.123, a:hover, a:123, a::before, a::after, a::first-line, a::first-letter, a::selection, a::part(foo), a::before() {}",
		"a:is(), a:where(), a:not(.x), a:has(> .x), a:lang(en, fr), a:foo(), a:foo(1;2) {}",
		"a:nth-child(even), a:nth-child(odd), a:nth-child(0), a:nth-child(007), a:nth-child(+3), a:nth-child(-3), a:nth-child(n), a:nth-child(-n), a:nth-child(+n), a:nth-child(2n), a:nth-child(-2n), a:nth-child(+2n), a:nth-child(2n+1), a:nth-child(2n-1), a:nth-child(2n + 1), a:nth-child(2n - 1), a:nth-child(0n+0), a:nth-child(0n+5), a:nth-child(1n+0), a:nth-child(2n+0), a:nth-child(2n-0), a:nth-child(n-1), a:nth-child(n - 1), a:nth-child(2n+1 of .a, .b), a:nth-last-child(odd of .x), a:nth-of-type(3n+2), a:nth-last-of-type(-n+3) {}",
		"a:nth-child(1.5), a:nth-child(2n +), a:nth-child(2n -), a:nth-child(2n + +1), a:nth-child(2n - -1), a:nth-child(2x), a:nth-child(1.5n), a:nth-child(2n-foo), a:nth-child(2nfoo), a:nth-child(+123), a:nth-child(2n of > .a), a:nth-child(2n of .a {}",
		"a { display: block } b { display: block } div { display: block } a { display: block }",
		"a { display: block } /*! keep */ b { display: block }",
		"a { display: block } a:hover { display: block } a:focus { display: block } a:first-child { display: block } a:active { display: block } a:link { display: block } a:visited { display: block }",
		"a { display: block; display: block; opacity: 1; display: block; }",
		"a { background: url(a.png); background: url('a.png'); background: url(b.png); }",
		"a { :is() { display: block; } :where() { display: block; } b, :is() { display: block; } }",
		// Invalid UTF-8 in comments, strings, and syntax error raw text (Go and Rust match byte-for-byte)
		"/* \xff\xfe */ /*! \xff\xfe */ a { content: \"\xff\xfe\"; }",
		"a { width: \xff; }",
		"1\xff {}",
		// Unbalanced brackets/parens/braces and EOF
		"a { b: (1 + [2 + {3",
		"a { b: fn(1, 2",
		"} a { display: block; }",
		"a { display: block; } }",
		"@unknown (1) { a: 1; }",
		"@unknown (1) { a: 1 }",
		"a { width: calc(+",
		"a { width: calc(1 +",
	}
	for _, css := range miscCases {
		for _, flags := range []uint32{
			0,
			flagMinifySyntax,
			flagMinifyWhitespace,
			flagMinifySyntax | flagMinifyWhitespace,
		} {
			if reachesSeam(css, config.LoaderCSS, flags) {
				continue
			}
			add(css, config.LoaderCSS, flags, "")
		}
	}

	// Source bytes must survive identifier decoding, symbol lookup, lowering,
	// and the sorted metadata tables. Some of these names look identical
	// when decoded as runes but are different keys in Go.
	for _, css := range []string{
		".x\xff, .x\xfe, .x\ufffd, #x\xff, .\\78 \xff { --x\xff: var(--x\xfe); --x\xfe: 2 }",
		":local(.x\xff) :global(.x\xff), :global(.x\xfe) :local(.x\xfe) { x\xff: y }",
		".x\xed\xa0\x80 { composes: a\xff a\xfe; composes: b\xff from global; --p\xff: 0; --p\xfe: 1 }",
		".a\xff { composes: ext\xfe from 'b\xff.css'; composes: u\x80 from url(f\xfe.css) }",
		"@charset '\xe2\x82'; @layer pre\xff.inner\xfe; @import 'file\xff.css'; @layer post\xff { @layer sub\xfe; }",
		"@import url(x\xff.css) layer(a\xfe); @import url('y\x80.css'); a { src: url(z\xff), url('q\xfe') }",
		"@keyframes f\xff { from, 100% { opacity: 0 } } .a { animation: 1s f\xff; animation-name: 'f\xfe' }",
		"@keyframes 'k\xfe' { s\xff { opacity: 1 } }",
		"@container c\xff (width > 0px) { .a { container: c\xff / size; container-name: c\xff c\xfe } }",
		"@counter-style s\xff { system: cyclic } .a { list-style: s\xff; list-style-type: s\xfe }",
		"ns\xff|el\xfe#i\x80.c\xff[ns\x80|a\xfe='v\xff' i]:p\xff(x)::e\xfe { k\xff: f\xff(0) }",
		"@media t\xff and (a\xfe: 1), (b\xff), (1px < w\xfe <= 2px), (z\xff >= 1), (y\xff > 2) { a { x: y } }",
		"@a\xff x; @a\xfe y { b: 2 } @a\xe2\x82 z; .a\xff\\62\xfe { x: y }",
		".a { composes: b from x\xff; }",
		".a { composes: a\xff; composes: a\xff from; composes: a\xff from global; composes: a\xff from global extra }",
		".x\xff[x=y i], .x\xfe[x=y ii], .x\xff[x=y] { k\xff: v }",
		".a:nth-child(0n-000), .b:nth-child(0001n-1), .c:nth-child(-2n+01), .d:nth-child(n-\xff) { x: y }",
	} {
		for _, loader := range []config.Loader{config.LoaderCSS, config.LoaderGlobalCSS, config.LoaderLocalCSS} {
			add(css, loader, 0, "")
			add(css, loader, flagMinifySyntax|flagMinifyWhitespace|flagMinifyIdentifiers|flagCompatMediaRange, "")
		}
	}

	return cases
}

func deadRuleCases(w *bufio.Writer) {
	// Test cross-file DeadRuleRemover with symbols, import records, dead selectors, duplicates
	symbols := esast.NewSymbolMap(2)
	symbols.SymbolsForSource[0] = []esast.Symbol{
		{Kind: esast.SymbolGlobalCSS, OriginalName: "shared", Link: esast.InvalidRef},
		{Kind: esast.SymbolLocalCSS, OriginalName: "a", Link: esast.InvalidRef},
	}
	symbols.SymbolsForSource[1] = []esast.Symbol{
		{Kind: esast.SymbolGlobalCSS, OriginalName: "shared", Link: esast.InvalidRef},
		{Kind: esast.SymbolLocalCSS, OriginalName: "b", Link: esast.InvalidRef},
	}

	parseFile := func(srcIdx uint32, css string, loader config.Loader) css_ast.AST {
		log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
		s := test.SourceForTest(css)
		s.Index = srcIdx
		return Parse(log, s, OptionsFromConfig(loader, &config.Options{}))
	}

	pairs := [][2]string{
		{
			"a { display: block; } b { display: flex; } :is() { display: none; }",
			"a { display: block; } c { display: grid; }",
		},
		{
			"a { background-image: url(x.png); } b { background-image: url(y.png); }",
			"a { background-image: url(x.png); } b { background-image: url(z.png); }",
		},
		{
			".shared { display: block; } .localA { display: flex; }",
			".shared { display: block; } .localB { display: flex; }",
		},
		{
			"@import \"a.css\"; @import \"a.css\"; a { display: block; }",
			"@import \"a.css\"; a { display: block; }",
		},
		{
			"a { display: block; } a { display: block; } :where() { opacity: 0; } b, :is() { opacity: 1; }",
			"b, :is() { opacity: 1; }",
		},
	}

	for _, pair := range pairs {
		for _, loader := range []config.Loader{config.LoaderCSS, config.LoaderGlobalCSS, config.LoaderLocalCSS} {
			a0 := parseFile(0, pair[0], loader)
			a1 := parseFile(1, pair[1], loader)
			symMap := esast.NewSymbolMap(2)
			symMap.SymbolsForSource[0] = a0.Symbols
			symMap.SymbolsForSource[1] = a1.Symbols
			remover := MakeDeadRuleMangler(symMap)
			// Linker scans from last file to first file
			r1 := remover.RemoveDeadRulesInPlace(1, append([]css_ast.Rule{}, a1.Rules...), a1.ImportRecords)
			r0 := remover.RemoveDeadRulesInPlace(0, append([]css_ast.Rule{}, a0.Rules...), a0.ImportRecords)
			var s0, s1 serializer
			s0.rules(r0)
			s1.rules(r1)
			fmt.Fprintf(w, "dead_rules\t%d\t%s\t%s\t%s\t%s\n",
				loaderNum(loader),
				hex.EncodeToString([]byte(pair[0])),
				hex.EncodeToString([]byte(pair[1])),
				strings.TrimSuffix(s0.b.String(), " "),
				strings.TrimSuffix(s1.b.String(), " "),
			)
		}
	}
}

func optionsEqCases(w *bufio.Writer) {
	opts := []Options{
		OptionsFromConfig(config.LoaderCSS, &config.Options{}),
		OptionsFromConfig(config.LoaderGlobalCSS, &config.Options{}),
		OptionsFromConfig(config.LoaderLocalCSS, &config.Options{}),
		OptionsFromConfig(config.LoaderCSS, &config.Options{MinifySyntax: true}),
		OptionsFromConfig(config.LoaderCSS, &config.Options{MinifyWhitespace: true}),
		OptionsFromConfig(config.LoaderCSS, &config.Options{MinifyIdentifiers: true}),
		OptionsFromConfig(config.LoaderCSS, &config.Options{UnsupportedCSSFeatures: compat.Nesting}),
		OptionsFromConfig(config.LoaderCSS, &config.Options{OriginalTargetEnv: "chrome80"}),
		OptionsFromConfig(config.LoaderCSS, &config.Options{CSSPrefixData: map[css_ast.D]compat.CSSPrefix{css_ast.DAppearance: compat.WebkitPrefix}}),
		OptionsFromConfig(config.LoaderCSS, &config.Options{CSSPrefixData: map[css_ast.D]compat.CSSPrefix{css_ast.DAppearance: compat.MozPrefix}}),
		OptionsFromConfig(config.LoaderCSS, &config.Options{CSSPrefixData: map[css_ast.D]compat.CSSPrefix{css_ast.DUserSelect: compat.WebkitPrefix}}),
	}
	for i := range opts {
		for j := range opts {
			fmt.Fprintf(w, "options_eq\t%d\t%d\t%t\n", i, j, opts[i].Equal(&opts[j]))
		}
	}
}

func TestZZOracle(t *testing.T) {
	outPath := os.Getenv("ORACLE_OUT")
	f, err := os.Create(outPath)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	w := bufio.NewWriter(f)

	all := append(extractCorpusFromGoTests(t), generatedCases()...)
	all = append(all, declsCases()...)

	// Deduplicate identical (input, loader, flags, targetEnv) cases while preserving order
	type key struct {
		input     string
		loader    config.Loader
		flags     uint32
		targetEnv string
	}
	seen := make(map[key]struct{}, len(all))
	for _, c := range all {
		k := key(c)
		if _, ok := seen[k]; ok {
			continue
		}
		seen[k] = struct{}{}

		log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
		opts := optionsFromFlags(c.loader, c.flags, c.targetEnv)
		tree := Parse(log, test.SourceForTest(c.input), opts)
		msgs := log.Done()

		colorSeam := 0
		if reachesColorSeam(c.input, c.loader, c.flags) {
			colorSeam = 1
		}
		fmt.Fprintf(w, "parse\t%s\t%d\t%d\t%s\t%s\t%s\t%d\n",
			hex.EncodeToString([]byte(c.input)),
			loaderNum(c.loader),
			c.flags,
			hex.EncodeToString([]byte(c.targetEnv)),
			serializeAST(tree),
			hex.EncodeToString([]byte(serializeLogs(msgs))),
			colorSeam,
		)
	}

	deadRuleCases(w)
	optionsEqCases(w)

	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
}
