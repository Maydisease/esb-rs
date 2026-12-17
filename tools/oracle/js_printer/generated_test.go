package js_printer

import (
	"fmt"
	"math"
	"regexp"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/sourcemap"
)

// Each run is one input tree with several printer configurations. A missing
// source/dump in the TSV means the same input as the preceding generated case.
func run(name, src string, tree js_ast.AST) func(Options, string) {
	dump := dumpTree(&tree)
	return func(opts Options, r string) {
		emit("G", name, src, dump, opts, tree, r)
		dump = ""
	}
}

func inputMap() *sourcemap.SourceMap {
	sm := &sourcemap.SourceMap{Sources: []string{"source0", "source1"}, Names: []string{"π", "from-input💐"}}
	for i := int32(0); i < 16; i++ {
		for _, col := range []int32{0, 10, 24} {
			sm.Mappings = append(sm.Mappings, sourcemap.Mapping{
				GeneratedLine: i, GeneratedColumn: col, SourceIndex: i % 2, OriginalLine: 20 - i, OriginalColumn: col + 3,
				OriginalName: ast.MakeIndex32(uint32(i % 2)),
			})
		}
	}
	return sm
}

func generatedCases() {
	// Cross every independent option with every other option, including
	// individual unsupported features the printer tests.
	const src = "'use strict';\n/*! abc */\nimport {first} from 'é.js' with {type:'json'};\n" +
		"import logo from 'x' assert {type:'json'};\n" +
		"export function longName(value, {field_: first}) {\n" +
		"/*! abc */\nlet temp = {value, field_: first};\n" +
		"return [temp.field_,value?.x?.(1), 'λ💐</script>', 0x20000000000001n, (class {}).name];\n}\n" +
		"console.log(first, logo, import('ζ'), import('ß', {with:{type:'json'}}));\n" +
		"//! end\n"
	tree := parse(src, config.Options{Mode: config.ModeBundle, MangleProps: regexp.MustCompile("_$")})
	check := run("pairs", src, tree)
	type option struct {
		group string
		set   func(*Options, *string)
	}
	opts := []option{
		{"", func(p *Options, _ *string) { p.MinifyWhitespace = true }},
		{"", func(p *Options, _ *string) { p.MinifySyntax = true }},
		{"", func(p *Options, _ *string) { p.MinifyIdentifiers = true }},
		{"", func(p *Options, _ *string) { p.ASCIIOnly = true }},
		{"", func(p *Options, _ *string) { p.Indent = 2 }},
		{"", func(p *Options, _ *string) { p.LineLimit = 12 }},
		{"", func(p *Options, _ *string) { p.NeedsMetafile = true }},
		{"", func(p *Options, _ *string) { p.MetafileFormat = config.MinifiedMetafile }},
		{"", func(p *Options, _ *string) {
			p.MangledProps = make(map[ast.Ref]string)
			for _, ref := range tree.MangledProps {
				p.MangledProps[ref] = fmt.Sprintf("m%d", ref.InnerIndex)
			}
		}},
		{"renamer", func(_ *Options, r *string) { *r = "min" }},
		{"renamer", func(_ *Options, r *string) { *r = "number" }},
		{"maps", func(p *Options, _ *string) {
			p.SourceMap = config.SourceMapInline
			p.AddSourceMappings = true
			p.InputSourceMap = inputMap()
		}},
		{"maps", func(p *Options, _ *string) { p.SourceMap = config.SourceMapInline }},
		{"maps", func(p *Options, _ *string) { p.AddSourceMappings = true }},
	}
	for _, format := range []config.Format{config.FormatIIFE, config.FormatCommonJS, config.FormatESModule} {
		format := format
		opts = append(opts, option{"format", func(p *Options, _ *string) { p.OutputFormat = format }})
	}
	for _, legal := range []config.LegalComments{config.LegalCommentsNone, config.LegalCommentsEndOfFile, config.LegalCommentsLinkedWithComment, config.LegalCommentsExternalWithoutComment} {
		legal := legal
		opts = append(opts, option{"legal", func(p *Options, _ *string) { p.LegalComments = legal }})
	}
	for _, mode := range []config.SourceMap{config.SourceMapInline, config.SourceMapLinkedWithComment, config.SourceMapExternalWithoutComment, config.SourceMapInlineAndExternal} {
		mode := mode
		opts = append(opts, option{"maps", func(p *Options, _ *string) { p.SourceMap = mode; p.AddSourceMappings = true }})
	}
	for _, feature := range []compat.JSFeature{compat.Arrow, compat.Bigint, compat.DynamicImport, compat.FunctionOrClassPropertyAccess, compat.ImportAssertions, compat.ImportAttributes, compat.InlineScript, compat.ObjectExtensions, compat.TemplateLiteral, compat.UnicodeEscapes} {
		feature := feature
		opts = append(opts, option{"", func(p *Options, _ *string) { p.UnsupportedFeatures |= feature }})
	}
	check(Options{}, "")
	for i, a := range opts {
		var p Options
		var r string
		a.set(&p, &r)
		check(p, r)
		for _, b := range opts[:i] {
			if a.group != "" && a.group == b.group {
				continue
			}
			pair, renamer := p, r
			b.set(&pair, &renamer)
			check(pair, renamer)
		}
	}

	const lines = "export {x as y} from 'm'; let [a, b] = t, {foo, bar} = obj; function f(x,y) {return [foo(x,y),a+b+c+d, [1,2,3], {x,y}, 'aa\\x00a\u2028𐐀bb',a?b:c, a&&b&&c];}\n" +
		"if (a) { x(); } else if (b) { y(); }\nfor(let i=0;i<5;i++)x(i);"
	check = run("line-limits", lines, parse(lines, config.Options{}))
	for limit := -1; limit <= 80; limit++ {
		for _, min := range []bool{false, true} {
			check(Options{MinifyWhitespace: min, LineLimit: limit, AddSourceMappings: true, SourceMap: config.SourceMapInline}, "")
		}
	}
	var numbers []string
	for _, v := range []float64{0, 1, 9, 10, 99, 100, 999, 1000, 1e12, 0xFFFFFFFFFFFFF800, math.MaxFloat64, math.SmallestNonzeroFloat64, 1053.74566650390625} {
		for _, f := range []float64{v - 1, math.Nextafter(v, math.Inf(-1)), v, math.Nextafter(v, math.Inf(1)), v + 1} {
			if !math.IsInf(f, 0) {
				numbers = append(numbers, strconv.FormatFloat(f, 'g', -1, 64))
			}
		}
	}
	for _, base := range []string{"1", "1.2", "1.23", "1.2345", "1.23456", "1.234567", "1.2345678", "1.23456789012345", "1.234567890123456", "1.2345678901234567"} {
		for e := -12; e <= 12; e++ {
			numbers = append(numbers, base+"e"+strconv.Itoa(e))
		}
	}
	floats := "x=[" + strings.Join(numbers, ",") + "];"
	check = run("float", floats, parse(floats, config.Options{}))
	check(Options{}, "")
	check(Options{MinifyWhitespace: true}, "")
	var ints []string
	for _, num := range []uint64{1<<53 - 1, 1 << 53, 1<<53 + 1, 1 << 54, 1 << 63, 1<<64 - 1} {
		for _, base := range []int{2, 8, 10, 16} {
			ints = append(ints, map[int]string{2: "0b", 8: "0o", 16: "0x"}[base]+strconv.FormatUint(num, base)+"n")
		}
	}
	big := "x=[" + strings.Join(ints, ",") + ",0x10000000000000000n,0x" + strings.Repeat("f", 400) + "n," + strings.Repeat("8", 401) + "n]"
	check = run("bigint", big, parse(big, config.Options{}))
	for _, min := range []bool{false, true} {
		check(Options{UnsupportedFeatures: compat.Bigint, MinifySyntax: true, MinifyWhitespace: min}, "")
	}
	linkageCases()
	boundaryCases()
	const levels = "x=[new Foo(a), new Bar().x, (/* @__PURE__ */ new Foo()).x, (/* @__PURE__ */ fn()).x, (a?b:c)?d:e, (0x1000n).x, new (1n)(), new (import(a))(), new (require.resolve('a'))(), a.b, 0x10n, 0x1000000000n];"
	check = run("levels", levels, parse(levels, config.Options{Mode: config.ModeBundle}))
	for _, min := range []bool{false, true} {
		for limit := -1; limit <= 1; limit++ {
			check(Options{LineLimit: limit, MinifySyntax: true, MinifyWhitespace: min, UnsupportedFeatures: compat.Bigint}, "")
		}
	}
}

// These fields are normally filled in after parsing, during linking.
func linkageCases() {
	src := "x = [require('a'), import('b'), import('c'), require('d'), import('e'), require('f'), import('g'), new (require('h'))]; import('i'); import('j');"
	tree := parse(src, config.Options{Mode: config.ModeBundle})
	tree.ModuleTypeData.Type = js_ast.ModuleESM_MJS
	helpers := map[string]ast.Ref{}
	for _, name := range []string{"__require", "__toESM", "__toCommonJS", "initMod", "exportsMod"} {
		helpers[name] = ast.Ref{InnerIndex: uint32(len(tree.Symbols))}
		tree.Symbols = append(tree.Symbols, ast.Symbol{OriginalName: name, Kind: ast.SymbolOther, Link: ast.InvalidRef})
	}
	for i := range tree.ImportRecords {
		rec := &tree.ImportRecords[i]
		switch rec.Path.Text {
		case "a", "b":
			rec.Flags |= ast.WrapWithToESM | ast.CallRuntimeRequire | ast.ShouldNotBeExternalInMetafile
		case "c", "d", "h", "i":
			rec.SourceIndex = ast.MakeIndex32(1)
			rec.Flags |= ast.WrapWithToCJS
		case "e", "j":
			rec.SourceIndex = ast.MakeIndex32(2)
		case "f", "g":
			rec.SourceIndex = ast.MakeIndex32(0)
			rec.Flags |= ast.WrapWithToESM
		}
	}
	check := run("imports", src, tree)
	for _, unsupported := range []compat.JSFeature{0, compat.DynamicImport, compat.Arrow, compat.Arrow | compat.DynamicImport} {
		for _, min := range []bool{false, true} {
			check(Options{
				ToCommonJSRef: helpers["__toCommonJS"], ToESMRef: helpers["__toESM"], RuntimeRequireRef: helpers["__require"],
				RequireOrImportMetaForSource: func(index uint32) RequireOrImportMeta {
					exports := helpers["exportsMod"]
					if index == 0 {
						exports = ast.InvalidRef
					}
					return RequireOrImportMeta{ExportsRef: exports, WrapperRef: helpers["initMod"], IsWrapperAsync: index == 2}
				},
				UnsupportedFeatures: unsupported, MinifyWhitespace: min, NeedsMetafile: true, SourceMap: config.SourceMapInline, AddSourceMappings: true,
			}, "")
		}
	}

	src = "import {E, N, Str, U, T, F, Null, bad, fn, prop, empty, id, mut} from 'lib';\n" +
		"var ns; x=[E.A,E['B'],E['*/'],E['\\ud800'],E['\\ud800_'],E['\\udfff'],E.other,N,Str,U,T,F,Null,bad,bad.x,fn(),prop(),{fn,N,T,prop},\n" +
		"N|8, +N,-N,~N,!N,T?N:Str,F?Str:N, E.A|N, E.A+N, `[${E.A}:${E.B}]`,`\u00e9`];\n" +
		"empty(); (empty(), empty(),g(),id(42)); empty(1,g(),...args); empty(id(g())); id(x.y)(); id(eval)(''); delete id(x.y); id(...args); mut(1);\n" +
		"delete (empty(),x); (empty(),x.y)(); (empty(),eval)(1); id(x[0])(); id(x.y)`tag`; x=[id(),id(1),id(1,2),empty(x()),empty(),mut(g())]; for (empty(g());a;b) empty(); if (test) id(a()); else empty();"
	tree = parse(src, config.Options{Mode: config.ModeBundle})
	tree.HasLazyExport = true
	var ns ast.Ref
	for i, s := range tree.Symbols {
		if s.OriginalName == "ns" {
			ns = ast.Ref{InnerIndex: uint32(i)}
		}
	}
	for i := range tree.Symbols {
		s := &tree.Symbols[i]
		switch s.OriginalName {
		case "E":
			s.Kind = ast.SymbolTSEnum
		case "bad":
			s.ImportItemStatus = ast.ImportItemMissing
		case "fn":
			s.NamespaceAlias = &ast.NamespaceAlias{NamespaceRef: ns, Alias: "member"}
		case "prop":
			s.NamespaceAlias = &ast.NamespaceAlias{NamespaceRef: ns, Alias: "not-id"}
		case "empty":
			s.Flags |= ast.IsEmptyFunction
		case "id":
			s.Flags |= ast.IsIdentityFunction
		case "mut":
			s.Flags |= ast.IsIdentityFunction | ast.CouldPotentiallyBeMutated
		}
	}
	check = run("inline", src, tree)
	for mask := 0; mask < 16; mask++ {
		p := Options{
			MinifyWhitespace: mask&1 != 0, MinifySyntax: mask&2 != 0, MinifyIdentifiers: mask&4 != 0, ASCIIOnly: mask&8 != 0,
			SourceMap: config.SourceMapInline, AddSourceMappings: true,
			ConstValues: map[ast.Ref]js_ast.ConstValue{}, TSEnums: map[ast.Ref]map[string]js_ast.TSEnumValue{},
		}
		for i, s := range tree.Symbols {
			ref := ast.Ref{InnerIndex: uint32(i)}
			switch s.OriginalName {
			case "E":
				// The last two names are lone surrogates the way "helpers.UTF16ToString" writes them
				p.TSEnums[ref] = map[string]js_ast.TSEnumValue{"A": {Number: 4}, "B": {String: []uint16{'é', 0xd800}}, "*/": {Number: -3},
					"\xed\xa0\x80": {Number: 7}, "\xed\xa0\x80_": {String: []uint16{'y'}}}
			case "N":
				p.ConstValues[ref] = js_ast.ConstValue{Kind: js_ast.ConstValueNumber, Number: 3}
			case "Str":
				p.ConstValues[ref] = js_ast.ConstValue{Kind: js_ast.ConstValueString, String: []uint16{'x', 0xdc00}}
			case "U":
				p.ConstValues[ref] = js_ast.ConstValue{Kind: js_ast.ConstValueUndefined}
			case "T":
				p.ConstValues[ref] = js_ast.ConstValue{Kind: js_ast.ConstValueTrue}
			case "F":
				p.ConstValues[ref] = js_ast.ConstValue{Kind: js_ast.ConstValueFalse}
			case "Null":
				p.ConstValues[ref] = js_ast.ConstValue{Kind: js_ast.ConstValueNull}
			}
		}
		check(p, "")
	}
}

// Deliberately construct positions the parser doesn't produce. Generated
// closing tokens use zero or the opening token's position and must not mask
// the previous source mapping. Also cover exactly one byte on each side.
func boundaryCases() {
	src := strings.Repeat(" ", 80)
	for _, delta := range []int32{-1, 0, 1} {
		at := logger.Loc{Start: 20}
		closeAt := logger.Loc{Start: 20 + delta}
		num := js_ast.Expr{Loc: logger.Loc{Start: 9}, Data: &js_ast.ENumber{Value: 1}}
		target := js_ast.Expr{Loc: logger.Loc{Start: 14}, Data: &js_ast.EIdentifier{Ref: ast.Ref{}}}
		prop := js_ast.Property{Loc: at, Key: num, ValueOrNil: num, Flags: js_ast.PropertyIsComputed, CloseBracketLoc: closeAt}
		tree := parse("", config.Options{})
		// Use "async" to distinguish for-of from for-await-of even
		// with a synthetic one-byte await range.
		tree.Symbols[0].OriginalName = "async"
		var stmts []js_ast.Stmt
		add := func(s js_ast.S) { stmts = append(stmts, js_ast.Stmt{Loc: at, Data: s}) }
		expr := func(e js_ast.E) { add(&js_ast.SExpr{Value: js_ast.Expr{Loc: at, Data: e}}) }
		add(&js_ast.SClass{Class: js_ast.Class{Name: &ast.LocRef{Loc: target.Loc}, BodyLoc: at, CloseBraceLoc: closeAt, Properties: []js_ast.Property{prop}}})
		add(&js_ast.SBlock{Stmts: []js_ast.Stmt{{Loc: target.Loc, Data: &js_ast.SDebugger{}}}, CloseBraceLoc: closeAt})
		binding := js_ast.Binding{Data: &js_ast.BIdentifier{Ref: ast.Ref{}}}
		add(&js_ast.SLocal{Decls: []js_ast.Decl{{Binding: js_ast.Binding{Data: &js_ast.BObject{
			Properties: []js_ast.PropertyBinding{{Loc: at, Key: num, IsComputed: true, Value: binding, CloseBracketLoc: closeAt}}}}, ValueOrNil: target}}})
		add(&js_ast.SForOf{Await: logger.Range{Loc: target.Loc, Len: delta}, Init: js_ast.Stmt{Data: &js_ast.SExpr{Value: target}}, Value: target, Body: js_ast.Stmt{Data: &js_ast.SEmpty{}}})
		expr(&js_ast.EIndex{Target: target, Index: num, CloseBracketLoc: closeAt})
		expr(&js_ast.EArray{Items: []js_ast.Expr{num}, CloseBracketLoc: closeAt})
		expr(&js_ast.EObject{Properties: []js_ast.Property{prop}, CloseBraceLoc: closeAt})
		expr(&js_ast.ECall{Target: target, Args: []js_ast.Expr{num}, CloseParenLoc: closeAt})
		expr(&js_ast.ENew{Target: target, Args: []js_ast.Expr{num}, CloseParenLoc: closeAt})
		expr(&js_ast.EImportCall{Expr: target, CloseParenLoc: closeAt})
		for _, kind := range []ast.ImportKind{ast.ImportRequire, ast.ImportDynamic, ast.ImportRequireResolve} {
			tree.ImportRecords = append(tree.ImportRecords, ast.ImportRecord{Kind: kind, Range: logger.Range{Loc: at}, Path: logger.Path{Text: "ex"}})
		}
		// A different mapping between path and closing token ensures
		// that the mapping builder cannot coalesce the two locations.
		tree.ImportRecords[1].AssertOrWith = &ast.ImportAssertOrWith{
			Keyword: ast.WithKeyword, KeywordLoc: target.Loc, OuterOpenBraceLoc: num.Loc, OuterCloseBraceLoc: target.Loc,
			InnerOpenBraceLoc: target.Loc, InnerCloseBraceLoc: num.Loc,
		}
		tree.ImportRecords[2].Range.Loc = num.Loc
		add(&js_ast.SLabel{Name: ast.LocRef{Loc: target.Loc}, Stmt: js_ast.Stmt{Data: &js_ast.SEmpty{}}})
		expr(&js_ast.ERequireString{ImportRecordIndex: 0, CloseParenLoc: closeAt})
		expr(&js_ast.EImportString{ImportRecordIndex: 1, CloseParenLoc: closeAt})
		expr(&js_ast.ERequireResolveString{ImportRecordIndex: 2, CloseParenLoc: closeAt})
		tree.Parts = []js_ast.Part{{Stmts: stmts}}
		check := run("locations", src, tree)
		for indent := -1; indent <= 1; indent++ {
			check(Options{SourceMap: config.SourceMapInline, AddSourceMappings: true, Indent: indent}, "")
		}
	}

	tree := parse("", config.Options{})
	var raw []js_ast.Stmt
	expr := func(e js_ast.E) { raw = append(raw, js_ast.Stmt{Data: &js_ast.SExpr{Value: js_ast.Expr{Data: e}}}) }
	raw = append(raw, js_ast.Stmt{Data: &js_ast.SComment{Text: "/*! one\n \xff \x00 two */", IsLegalComment: true}})
	expr(&js_ast.ERegExp{Value: "/\xff/"})
	for _, value := range []string{"/scrip", "/script", "/script/", "/ScRiPt/", "/zzzzzz/"} {
		expr(&js_ast.EBinary{Op: js_ast.BinOpLt, Left: js_ast.Expr{Data: &js_ast.ENumber{Value: 1}}, Right: js_ast.Expr{Data: &js_ast.ERegExp{Value: value}}})
	}
	expr(&js_ast.ETemplate{TagOrNil: js_ast.Expr{Data: &js_ast.EIdentifier{Ref: ast.Ref{}}}, HeadRaw: "\x80\x00\xf0"})
	expr(&js_ast.EJSXElement{TagOrNil: js_ast.Expr{Data: &js_ast.EString{Value: []uint16{'a'}}}, NullableChildren: []js_ast.Expr{{Data: &js_ast.EJSXText{Raw: "\xffx"}}, {Loc: logger.Loc{Start: 7}}}})
	tree.ExprComments = map[logger.Loc][]string{{Start: 7}: {"/* keep */"}}
	for _, c := range []uint16{'@', 'A', 'B', 'Y', 'Z', '['} {
		expr(&js_ast.EString{Value: []uint16{'<', '/', c, 'c', 'r', 'i', 'p', 't'}})
	}
	for _, units := range [][]uint16{
		{'\'', '"', '$', '{'}, {'\'', '"', '$', '{', 'x'},
		{}, {0}, {0, '/'}, {0, '0'}, {0, '9'}, {0, ':'}, {0xd7ff, 0xd800, 0xd801, 0xdbfe, 0xdbff, 0xdc00, 0xdc01, 0xdffe, 0xdfff, 0xe000},
		{0xd800, 0xdc00, 0xd800, 0xdfff, 0xdbff, 0xdc00, 0xdbff, 0xdfff}, {0xd800, 0xdbff, 0xe000, 0xd800},
		{'<', '/', 's', 'c', 'r', 'i', 'p'}, {'<', '/', 's', 'C', 'r', 'i', 'P', 't'}, {'<', '/', 'S', 'C', 'R', 'I', 'P', 'T', '>'},
		{0, 1, 7, 8, 9, 10, 11, 12, 13, 27, 31, 32, 33, 125, 126, 127, 128, 254, 255, 256, 0x2028, 0x2029, 0xfeff},
		{'\'', '"', 10}, {'\'', '"', '`', '$', '{'}, {'\'', '"', '`', '$', '{', '}'},
	} {
		expr(&js_ast.EString{Value: units})
	}
	for _, n := range []float64{math.NaN(), math.Copysign(math.NaN(), -1), math.Copysign(0, -1), math.Inf(1), math.Inf(-1)} {
		expr(&js_ast.ENumber{Value: n})
	}
	// Deliberately place these expressions in contexts at their exact
	// precedence threshold. The parser restricts assignment targets.
	for _, operand := range []js_ast.E{&js_ast.EBoolean{}, &js_ast.EUndefined{}, &js_ast.EAwait{Value: js_ast.Expr{Data: &js_ast.EThis{}}}} {
		expr(&js_ast.EUnary{Op: js_ast.UnOpPostInc, Value: js_ast.Expr{Data: operand}})
	}
	for _, operand := range []js_ast.E{&js_ast.EArrow{}, &js_ast.EYield{}} {
		expr(&js_ast.EBinary{Op: js_ast.BinOpAssign, Left: js_ast.Expr{Data: operand}, Right: js_ast.Expr{Data: &js_ast.ENull{}}})
	}
	tree.Parts = []js_ast.Part{{Stmts: raw}}
	check := run("raw", "", tree)
	for mask := 0; mask < 32; mask++ {
		opts := Options{ASCIIOnly: mask&1 != 0, MinifyWhitespace: mask&2 != 0, MinifySyntax: mask&4 != 0}
		if mask&8 != 0 {
			opts.UnsupportedFeatures |= compat.UnicodeEscapes | compat.InlineScript
			opts.LegalComments = config.LegalCommentsEndOfFile
		}
		if mask&16 != 0 {
			opts.LineLimit = 4
		}
		check(opts, "")
	}
}
