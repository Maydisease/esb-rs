// Run with tools/run_oracle.sh css_printer. Each tree uses the prefix notation
// from tools/oracle/css_ast. Keep all output bytes, including malformed UTF-8.
package main

import (
	"bufio"
	"fmt"
	"math/rand"
	"os"
	"reflect"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/css_printer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/sourcemap"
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
		case reflect.Int, reflect.Int32:
			fmt.Fprint(&s, v.Int(), " ")
		default:
			fmt.Fprint(&s, v.Uint(), " ")
		}
	}
	emit(reflect.ValueOf(x))
	return strings.TrimSuffix(s.String(), " ")
}

var records = []ast.ImportRecord{
	{Kind: ast.ImportAt, Path: logger.Path{Text: "外/é\"file.css"}},
	{Kind: ast.ImportAt, Path: logger.Path{Text: "unique-very-long-key"}, Flags: ast.ContainsUniqueKey | ast.ShouldNotBeExternalInMetafile},
	{Kind: ast.ImportURL, Path: logger.Path{Text: "a b"}},
	{Kind: ast.ImportURL, Path: logger.Path{Text: "x(y)"}},
	{Kind: ast.ImportURL, Path: logger.Path{Text: "abc"}, Flags: ast.ContainsUniqueKey},
	{Kind: ast.ImportURL, Path: logger.Path{Text: "a'b\"(x)</StYle>é\n零"}, Flags: ast.ShouldNotBeExternalInMetafile},
	{Kind: ast.ImportURL, Path: logger.Path{Text: ""}},
	{Kind: ast.ImportURL, Path: logger.Path{Text: "a\\b\tc"}},
	{Kind: ast.ImportURL, Path: logger.Path{Text: "\"'' ( )"}},
	{Kind: ast.ImportURL, Path: logger.Path{Text: "👍.png"}},
}
var symbols = ast.NewSymbolMap(2)
var localNames = map[ast.Ref]string{
	{SourceIndex: 0, InnerIndex: 1}: "9π",
	{SourceIndex: 1, InnerIndex: 2}: "short",
}
var tables = sourcemap.GenerateLineOffsetTables("a好😀bc\r\nmiddle line\nfoo\nbar baz\nlast line", 5)
var input = sourcemap.SourceMap{
	Names: []string{"原名", "😀\n\"name"},
	Mappings: []sourcemap.Mapping{
		{GeneratedLine: 0, GeneratedColumn: 1, SourceIndex: 1, OriginalLine: 63, OriginalColumn: 123, OriginalName: ast.MakeIndex32(1)},
		{GeneratedLine: 0, GeneratedColumn: 4, SourceIndex: 2, OriginalLine: 31, OriginalColumn: 4},
		{GeneratedLine: 1, SourceIndex: 1, OriginalLine: 2, OriginalColumn: 10, OriginalName: ast.MakeIndex32(0)},
		{GeneratedLine: 3, SourceIndex: 0, OriginalLine: 0, OriginalColumn: 0},
	},
}

func chunk(c sourcemap.Chunk) string {
	names := make([]string, len(c.QuotedNames))
	for i, n := range c.QuotedNames {
		names[i] = string(n)
	}
	return fmt.Sprintf("x%x %d %s %s %d %s", c.Buffer.Data, c.Buffer.FirstNameOffset.GetIndex(), tree(names), tree(c.EndState), c.FinalGeneratedColumn, tree(c.ShouldIgnore))
}

// For each layout the CSS and comments are invariant under the source map
// and metafile options. Store each distinct output once, checking this
// factorization against the complete Cartesian product in both languages.
func results(t css_ast.AST, o css_printer.Options) string {
	var css []byte
	var comments []string
	var imports [3][]string
	var chunks [4]sourcemap.Chunk
	for sm := config.SourceMapNone; sm <= config.SourceMapInlineAndExternal; sm++ {
		o.SourceMap = sm
		for bits := 0; bits < 16; bits++ {
			o.AddSourceMappings = bits&1 != 0
			o.InputSourceMap = nil
			if bits&2 != 0 {
				o.InputSourceMap = &input
			}
			o.NeedsMetafile = bits&4 != 0
			o.MetafileFormat = config.MetafileFormat(bits >> 3)
			r := css_printer.Print(t, symbols, o)
			m := 0
			if o.NeedsMetafile {
				m = 1 + int(o.MetafileFormat)
			}
			c := 0
			if sm != config.SourceMapNone {
				c = 1
				if o.AddSourceMappings {
					c = 2 + ((bits >> 1) & 1)
				}
			}
			if sm == config.SourceMapNone && bits == 0 {
				css = r.CSS
				comments = r.ExtractedLegalComments
			}
			if sm == config.SourceMapNone && (bits == 4 || bits == 12) {
				imports[m] = r.JSONMetadataImports
			}
			if sm == config.SourceMapInline && (bits == 0 || bits == 1 || bits == 3) {
				chunks[c] = r.SourceMapChunk
			}
			if !reflect.DeepEqual(r.CSS, css) || !reflect.DeepEqual(r.ExtractedLegalComments, comments) ||
				!reflect.DeepEqual(r.JSONMetadataImports, imports[m]) || !reflect.DeepEqual(r.SourceMapChunk, chunks[c]) {
				panic("unexpected interaction between options")
			}
		}
	}
	return fmt.Sprintf("x%x\t%s\t%s\t%s\t%s\t%s\t%s", css, tree(comments), tree(imports[1]), tree(imports[2]), chunk(chunks[1]), chunk(chunks[2]), chunk(chunks[3]))
}

func emit(w *bufio.Writer, limit int, rules ...css_ast.Rule) {
	fmt.Fprintf(w, "tree\t%d\t%s\n", limit, tree(rules))
	t := css_ast.AST{ImportRecords: records, Rules: rules}
	var rows []string
	ids := make(map[string][]string)
	for mask := 0; mask < 16; mask++ {
		o := css_printer.Options{LineOffsetTables: tables, LocalNames: localNames, InputSourceIndex: 1, MinifyWhitespace: mask&1 != 0, ASCIIOnly: mask&2 != 0}
		if mask&4 != 0 {
			o.LineLimit = limit
		}
		if mask&8 != 0 {
			o.UnsupportedFeatures = compat.InlineStyle
		}
		for legal := config.LegalCommentsInline; legal <= config.LegalCommentsExternalWithoutComment; legal++ {
			o.LegalComments = legal
			row := results(t, o)
			if ids[row] == nil {
				rows = append(rows, row)
			}
			ids[row] = append(ids[row], strconv.Itoa(mask*5+int(legal)))
		}
	}
	for _, row := range rows {
		fmt.Fprintf(w, "%s\t%s\n", strings.Join(ids[row], ","), row)
	}
}

func main() {
	for i := range symbols.SymbolsForSource {
		for _, name := range []string{"1st", "orig♥", "红😀", "a-b", "link"} {
			symbols.SymbolsForSource[i] = append(symbols.SymbolsForSource[i], ast.Symbol{OriginalName: name, Link: ast.InvalidRef})
		}
		symbols.SymbolsForSource[i][4].Link = ast.Ref{SourceIndex: 0, InnerIndex: 1}
	}
	w := bufio.NewWriter(os.Stdout)
	emit(w, 1)
	comment := css_ast.Rule{Data: &css_ast.RComment{Text: "/*! </STyle>\n\xff\x00 */"}}
	emit(w, 7, comment, css_ast.Rule{Data: &css_ast.RAtCharset{Encoding: "A'\"\n\t\ufeff好</sTyle>"}}, comment,
		css_ast.Rule{Data: &css_ast.RComment{Text: "/*! B */"}},
		css_ast.Rule{Data: &css_ast.RAtImport{}}, css_ast.Rule{Data: &css_ast.RAtImport{ImportRecordIndex: 1}})
	g := rand.New(rand.NewSource(3927))
	for i := 0; i < 10; i++ {
		emit(w, 1+g.Intn(24), css_ast.Rule{Loc: logger.Loc{Start: int32(g.Intn(40))}, Data: &css_ast.RAtCharset{Encoding: "𐀀éF\\0\n\t\x00\uFEFF\U0010ffffA"}})
	}
	for i, name := range []string{"keyframes", "æ", "0", "-0", "😄", "a b", "a\n", "a\ufeff", "a\b", "0a"} {
		keyframes := css_ast.Rule{Data: &css_ast.RAtKeyframes{
			AtToken: name, Name: ast.LocRef{Loc: logger.Loc{Start: 2}, Ref: ast.Ref{SourceIndex: uint32(i / 5), InnerIndex: uint32(i % 5)}},
			Blocks: []css_ast.KeyframeBlock{
				{Selectors: []string{"from", "50%", "to"}, Loc: logger.Loc{Start: 12}, Rules: []css_ast.Rule{comment}, CloseBraceLoc: logger.Loc{Start: 19}},
				{Selectors: []string{"0%"}},
			}, CloseBraceLoc: logger.Loc{Start: 26},
		}}
		emit(w, 1+i, css_ast.Rule{Data: &css_ast.RAtLayer{Names: [][]string{{"a", "b"}, {"c"}}, Rules: []css_ast.Rule{keyframes}, CloseBraceLoc: logger.Loc{Start: 33}}},
			css_ast.Rule{Data: &css_ast.RAtLayer{}}, css_ast.Rule{Data: &css_ast.RAtLayer{Rules: []css_ast.Rule{}}})
	}
	tokenCases(w, gen{g})
	mediaCases(w, gen{g})
	selectorCases(w, gen{g})
	randomTrees(w, gen{g})
	invalidTrees(w)
	if err := w.Flush(); err != nil {
		panic(err)
	}
}
