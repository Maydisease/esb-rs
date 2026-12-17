package linker

import (
	"encoding/base64"
	"fmt"
	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/bundler"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/css_parser"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/sourcemap"
	"io"
)

func codegenCSS(w io.Writer) {
	for n := 0; n < 100; n++ {
		codegenCSSChunk(w, n)
	}
	// Exercise concatenation independently of the printers, including chunks
	// without names, null mappings and duplicate source indices.
	for n := 0; n < 96; n++ {
		options := config.Options{ASCIIOnly: n&1 != 0, ExcludeSourcesContent: n&2 != 0}
		if n&4 != 0 {
			options.SourceRoot = "https://cdn.test/雪/"
		}
		c := linkerContext{options: &options, fs: fs.MockFS(nil, fs.MockUnix, "/")}
		files := make([]graph.LinkerFile, 4)
		c.graph.Files = files
		paths := []logger.Path{
			{Namespace: "file", Text: "/a b/雪#é\xff.css"},
			{Namespace: "https", Text: "//example.org/雪.css", IgnoredSuffix: "?raw"},
			{Text: "/bad%zz", IgnoredSuffix: "#x"},
			{Namespace: "file", Text: "/input.css"},
		}
		data := make([]bundler.DataForSourceMap, len(files))
		for i, p := range paths {
			files[i].InputFile.Source = logger.Source{KeyPath: p, Index: uint32(i), Contents: "雪\n"}
			data[i].QuotedContents = [][]byte{helpers.QuoteForJSON("雪\n", options.ASCIIOnly)}
		}
		files[3].InputFile.InputSourceMap = &sourcemap.SourceMap{Sources: []string{"file:///root/a%20b.ts", "https://a.org/é.ts"}}
		data[3].QuotedContents = [][]byte{helpers.QuoteForJSON("α", options.ASCIIOnly), []byte("null")}
		var results []compileResultForSourceMap
		for i, k := range []uint32{0, 3, 1, 0, 2, 1} {
			r := compileResultForSourceMap{sourceIndex: k, generatedOffset: sourcemap.LineColumnOffset{Lines: (n/16 + i) % 3, Columns: (n + i) % 4}}
			chunk := &r.sourceMapChunk
			chunk.Buffer.Data = []byte("AAAA")
			chunk.FinalGeneratedColumn = 2 + i
			if i%2 == 0 {
				chunk.Buffer.Data = []byte("AAAAA,CACAC")
				chunk.Buffer.FirstNameOffset = ast.MakeIndex32(4)
				chunk.QuotedNames = [][]byte{[]byte("\"b\""), []byte("\"c\"")}
				chunk.EndState = sourcemap.SourceMapState{GeneratedColumn: 1, OriginalLine: 1, OriginalName: 1}
			} else if i == 3 {
				chunk.Buffer.Data = []byte(";AAAA")
				chunk.EndState.GeneratedLine = 1
			}
			results = append(results, r)
			if n&16 != 0 && i == 2 {
				results = append(results, compileResultForSourceMap{sourceIndex: 9, isNullEntry: true})
			}
		}
		if n >= 80 {
			results = nil
		}
		pieces := c.generateSourceMapForChunk(results, "/out/d", data, n&8 != 0)
		fmt.Fprintf(w, "css\tmap\t%d\t%x\t%x\t%x\n", n, pieces.Prefix, pieces.Mappings, pieces.Suffix)
	}
}

// Assemble actual output files from parsed trees, preserving full bytes for
// each path, stylesheet, source map, legal comment file and metadata chunk.
func codegenCSSChunk(w io.Writer, n int) {
	options := config.Options{
		AbsOutputDir: "/out", Mode: config.ModeBundle, MinifyWhitespace: n&1 != 0,
		MinifySyntax: n&2 != 0, ASCIIOnly: n&4 != 0, NeedsMetafile: n%3 != 0,
		ExcludeSourcesContent: n&8 != 0, SourceMap: config.SourceMap(n % 5),
		LegalComments: config.LegalComments(n / 5 % 5), LineLimit: []int{0, 15, 16, 17}[n/5%4],
	}
	if n&8 != 0 {
		options.CSSBanner = "/* 雪 banner */"
		options.CSSFooter = "/* end */"
	}
	if n&16 != 0 {
		options.MetafileFormat = config.MinifiedMetafile
		options.SourceRoot = "https://host/root/"
	}
	if n&32 != 0 {
		options.PublicPath = "/static/"
	}
	if n%7 == 0 {
		options.UnsupportedCSSFeatures = compat.InlineStyle
	}
	if n%11 == 0 {
		options.Mode = config.ModePassThrough
	}
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	texts := []string{
		"@charset \"UTF-8\"; @layer base; @import 'b.css'; @layer late; /*! Notice </style> */ .same {color:blue} .a {background:url(KEYA00000000); color:red}",
		[]string{
			"/*! Notice </style> */ .same {color:blue} @media screen and (300px < width < 900px) {h1 { color:blue }}",
			"@keyframes test {from {opacity:0} to {opacity:1}} @supports (display:grid) {.雪{display:grid}}",
			"",
			".same {color:blue} @layer theme { a {color:red}} @unknown hi{ abc:def }",
			"@scope (.a) to (.b) {p {font-size:12px}} @media not screen and (color) {body { color:red }}",
			"@media ((width < 600px) or (orientation:landscape)) { .p {color:green} }",
		}[n/4%6],
		"@import 'a' layer(foo.bar) supports(display: grid) print; @import 'b' layer supports(background: url(image.svg)) screen and (width > 40px); @import 'c' (min-width: 2em);",
	}
	if n%3 == 1 {
		texts[0] = "/*! A */ .same {color:blue} .wide { margin:0 1px; }"
	}
	files := make([]graph.InputFile, len(texts))
	data := make([]bundler.DataForSourceMap, len(texts))
	for i, text := range texts {
		name := fmt.Sprintf("src/f%d.css", i)
		src := logger.Source{Index: uint32(i), Contents: text, PrettyPaths: logger.PrettyPaths{Abs: "/" + name, Rel: name}, KeyPath: logger.Path{Namespace: "file", Text: "/" + name}}
		tree := css_parser.Parse(log, src, css_parser.OptionsFromConfig(config.LoaderCSS, &options))
		files[i] = graph.InputFile{Source: src, Loader: config.LoaderCSS, Repr: &graph.CSSRepr{AST: tree}}
		data[i] = bundler.DataForSourceMap{LineOffsetTables: sourcemap.GenerateLineOffsetTables(text, 0), QuotedContents: [][]byte{helpers.QuoteForJSON(text, options.ASCIIOnly)}}
	}
	if n%6 == 3 {
		// Chain two generated positions back to different source files and
		// carry the original name through the CSS printer and chunk joiner.
		files[0].InputSourceMap = &sourcemap.SourceMap{
			Sources: []string{"file:///src/a%20b.scss", "https://origin.test/other.scss"},
			Names:   []string{"雪"},
			Mappings: []sourcemap.Mapping{
				{OriginalLine: 3, OriginalColumn: 4, OriginalName: ast.MakeIndex32(0)},
				{GeneratedColumn: 85, SourceIndex: 1, OriginalLine: 5, OriginalColumn: 1},
			},
		}
		data[0].QuotedContents = [][]byte{helpers.QuoteForJSON("original 雪", options.ASCIIOnly), []byte("null")}
	}
	if n%3 != 1 {
		files[0].UniqueKeyForAdditionalFile = "KEYA00000000"
		files[0].AdditionalFiles = []graph.OutputFile{{AbsPath: "/out/img/雪 logo.svg", Contents: []byte("<svg/>")}}
	}
	makeEntry := func(kind cssImportKind, k uint32, count int) cssImportOrder {
		item := cssImportOrder{kind: kind, sourceIndex: k}
		conditions := files[2].Repr.(*graph.CSSRepr).AST
		for i := 0; i < count; i++ {
			rule := conditions.Rules[(i+n/4)%3].Data.(*css_ast.RAtImport)
			var copy css_ast.ImportConditions
			copy, item.conditionImportRecords = rule.ImportConditions.CloneWithImportRecords(conditions.ImportRecords, item.conditionImportRecords)
			// These synthetic imports come from a different tree. Avoid
			// feeding the target file offsets outside its line-offset table.
			for j := range copy.Queries {
				copy.Queries[j].Loc = logger.Loc{}
			}
			item.conditions = append(item.conditions, copy)
		}
		return item
	}
	layers := makeEntry(cssImportLayers, 0, n%3)
	if n&1 == 0 {
		layers.layers = [][]string{{"base"}, {"nested", "theme"}}
	}
	ext := makeEntry(cssImportExternalPath, 0, n%4)
	ext.externalPath = logger.Path{Text: "https://cdn.test/雪.css"}
	entries := []cssImportOrder{layers, ext, makeEntry(cssImportSourceIndex, 1, n%4), makeEntry(cssImportSourceIndex, 0, 0)}
	if n == 98 {
		entries = nil
	}
	if n == 99 {
		entries = entries[2:3]
	}
	chunk := chunkInfo{
		uniqueKey: "KEYC00000000", chunkRepr: &chunkReprCSS{importsInChunkInOrder: entries},
		finalTemplate: []config.PathTemplate{{Data: "css/site-", Placeholder: config.HashPlaceholder}, {Data: ".css"}},
		isEntryPoint:  n%4 != 3,
	}
	c := linkerContext{options: &options, log: log, fs: fs.MockFS(nil, fs.MockUnix, "/"), graph: graph.CloneLinkerGraph(files, []uint32{0, 1, 2}, nil, false),
		chunks: []chunkInfo{chunk}, uniqueKeyPrefix: "KEY", uniqueKeyPrefixBytes: []byte("KEY"), dataForSourceMaps: func() []bundler.DataForSourceMap { return data }}
	output := c.generateChunksInParallel(nil)
	if log.HasErrors() {
		panic(log.Done())
	}
	encode := base64.StdEncoding.EncodeToString
	fmt.Fprintf(w, "css\tchunk\t%d\t%x\t%x\t%x", n, texts[0], texts[1], texts[2])
	for _, f := range output {
		fmt.Fprintf(w, "\t%s\t%s\t%s\t%t\t%t", encode([]byte(f.AbsPath)), encode(f.Contents), encode([]byte(f.JSONMetadataChunk)), f.IsExecutable, f.CanBeMerged)
	}
	fmt.Fprintln(w)
}
