package linker

import (
	"fmt"
	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/bundler"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/sourcemap"
	"io"
	"strings"
)

func codegenChunkJS(w io.Writer) {
	codegenJSFiles(w)
	for _, path := range [][]string{{"a"}, {"this"}, {"import", "meta"}, {"import", "meta", "foo", "bar-baz"}, {"this", "é", "𐐀"}, {"a", "b"}, {"4foo", "❄", "k\n\""}, {"π", "雪", ""}, {"", "default"}, {"import", "k", "a.b"}, {"𐐀", "z"}} {
		for n := 0; n < 16; n++ {
			options := config.Options{GlobalName: path, MinifyWhitespace: n&1 != 0, ASCIIOnly: n&2 != 0}
			if n&4 != 0 {
				options.UnsupportedJSFeatures |= compat.LogicalAssignment
			}
			if n&8 != 0 {
				options.UnsupportedJSFeatures |= compat.UnicodeEscapes
			}
			c := linkerContext{options: &options}
			fmt.Fprintf(w, "chunkjs\tprefix\t%d\t%x\t%x\n", n, strings.Join(path, "\x00"), c.generateGlobalNamePrefix())
		}
	}
	for _, source := range []string{
		"let longName=1; function again(longName) { let value=longName; return value*value } again(longName)",
		"let hidden=0; export const {x:a, b:[c]} = obj; export function first(){} export class Second{}",
		"import f, {k as x} from 'outside'; let again = f(x); export {again}; export * from 'more'; export {y} from 'stuff'",
		"export default function hello(v) { return v+v }",
		"var exports, module, require, Promise; function again(module) { return module }",
		"let hidden=1; import 'side-effect';",
		"let hello=1; export {hello as world};",
		"let hello=1; export * from 'outside'",
		"let hello=1; export {other} from 'outside'",
		"module.exports = function xyz({alpha,beta}) { return exports[alpha] + beta }",
	} {
		for n := 0; n < 32; n++ {
			options := config.Options{MinifyIdentifiers: n&1 != 0, OutputFormat: config.Format((n >> 1) & 3), Platform: config.PlatformNode}
			if n&8 != 0 {
				options.Mode = config.ModeBundle
			}
			names := []string{"var again = 3; var longName = again + again", source}
			files := make([]graph.InputFile, 2)
			for i, text := range names {
				src := logger.Source{Index: uint32(i), IdentifierName: "xyz", Contents: text}
				tree, ok := js_parser.Parse(logger.NewDeferLog(logger.DeferLogAll, nil), src, js_parser.OptionsFromConfig(&options))
				if !ok {
					panic(text)
				}
				for j := range tree.Parts {
					tree.Parts[j].IsLive = n%3 != 0 || j%2 == 0
				}
				files[i] = graph.InputFile{Source: src, Repr: &graph.JSRepr{AST: tree}}
			}
			c := linkerContext{options: &options, graph: graph.CloneLinkerGraph(files, []uint32{0, 1}, nil, false)}
			repr := c.graph.Files[1].InputFile.Repr.(*graph.JSRepr)
			if n&16 != 0 {
				repr.Meta.Wrap = graph.WrapCJS
				if n&8 == 0 && len(repr.AST.ImportRecords) > 0 {
					repr.AST.ImportRecords[0].SourceIndex = ast.MakeIndex32(0)
				}
			} else if n&8 != 0 {
				repr.Meta.Wrap = graph.WrapESM
			}
			if n&8 == 0 {
				c.preventExportsFromBeingRenamed(1)
			}
			if n&2 != 0 {
				c.graph.GenerateNewSymbol(1, ast.SymbolUnbound, "longName")
				c.graph.GenerateNewSymbol(1, ast.SymbolOther, "again")
			}
			chunk := chunkInfo{chunkRepr: &chunkReprJS{importsFromOtherChunks: map[uint32]crossChunkImportItemArray{0: {{ref: ast.Ref{SourceIndex: 1, InnerIndex: 0}}, {ref: ast.Ref{SourceIndex: 0, InnerIndex: 0}}}}}}
			r := c.renameSymbolsInChunk(&chunk, []uint32{0, 1}, nil)
			fmt.Fprintf(w, "chunkjs\trename\t%d\t%x\t", n, source)
			for i, syms := range c.graph.Symbols.SymbolsForSource {
				for j, s := range syms {
					fmt.Fprintf(w, "%x/%t/%t,", r.NameForSymbol(ast.Ref{SourceIndex: uint32(i), InnerIndex: uint32(j)}), s.Flags.Has(ast.MustNotBeRenamed), s.Kind == ast.SymbolUnbound)
				}
			}
			fmt.Fprintln(w)
		}
	}
}

// Drive the complete chunk printer, path hashing, metadata callbacks and
// output assembly with real parser ASTs and a synthetic, already-linked graph.
func codegenJSFiles(w io.Writer) {
	for n := 0; n < 128; n++ {
		options := config.Options{
			OutputFormat: config.Format(n & 3), Mode: config.ModeBundle, MinifyWhitespace: n&4 != 0, MinifyIdentifiers: n&8 != 0, MinifySyntax: n&16 != 0,
			ASCIIOnly: n&32 != 0, KeepNames: n&64 != 0, SourceMap: config.SourceMap(n % 5), ExcludeSourcesContent: n&16 != 0,
			LegalComments: config.LegalComments((n / 5) % 5), NeedsMetafile: n%7 != 0, MetafileFormat: config.MetafileFormat((n >> 3) & 1),
			AbsOutputDir: "/out", OmitRuntimeForTests: n&16 == 0,
		}
		if n&8 != 0 {
			options.JSBanner = "/* header 雪 */"
			options.JSFooter = "/* footer */"
			options.PublicPath = "https://cdn.test/"
		}
		if n&16 != 0 {
			options.GlobalName = []string{"this", "abc", "v-x"}
			options.UnsupportedJSFeatures = compat.Arrow | compat.LogicalAssignment
		}
		if n&32 != 0 {
			options.SourceRoot = "/source root/"
		}
		if n&64 != 0 {
			options.UnsupportedJSFeatures |= compat.InlineScript
			options.LineLimit = 23
		}
		input := "\"use strict\";\n\"use client\";\n/*! bundled </script> */\nconst longVar = '雪'; console.log(longVar);"
		if n&16 != 0 {
			input = "#!/usr/bin/env node\n" + input
		}
		if n%3 == 0 {
			input += "\nimport('external');"
		}
		if n%3 == 1 {
			input += "\nrequire('external');"
		}
		if n%3 == 2 && options.OutputFormat == config.FormatESModule {
			input += "\nimport 'external'; await run()"
		}
		if n%4 == 2 || n%4 == 3 {
			input += "\nconsole.log('KEYA00000002');"
		}
		contents := []string{"var __toCommonJS, __toESM, __require;", input, "/*! lib */\nfunction twice(v) { return v+v } twice('KEYC00000001');"}
		files := make([]graph.InputFile, len(contents))
		var ranges []partRange
		data := make([]bundler.DataForSourceMap, len(contents))
		paths := []string{"runtime.js", "src/雪\r\n\u2028\u2029.js", "node_modules/pkg/lib.js"}
		for i, text := range contents {
			src := logger.Source{Index: uint32(i), IdentifierName: "xyz", Contents: text, PrettyPaths: logger.PrettyPaths{Rel: paths[i], Abs: "/" + paths[i]}, KeyPath: logger.Path{Namespace: "file", Text: "/" + paths[i]}}
			tree, ok := js_parser.Parse(logger.NewDeferLog(logger.DeferLogAll, nil), src, js_parser.OptionsFromConfig(&options))
			if !ok {
				panic(text)
			}
			for j := range tree.Parts {
				tree.Parts[j].IsLive = true
			}
			files[i] = graph.InputFile{Source: src, Repr: &graph.JSRepr{AST: tree}, Loader: config.LoaderJS, OmitFromSourceMapsAndMetafile: i == 0}
			data[i] = bundler.DataForSourceMap{LineOffsetTables: sourcemap.GenerateLineOffsetTables(text, 0), QuotedContents: [][]byte{helpers.QuoteForJSON(text, options.ASCIIOnly)}}
			ranges = append(ranges, partRange{sourceIndex: uint32(i), partIndexEnd: uint32(len(tree.Parts))})
		}
		files[2].AdditionalFiles = []graph.OutputFile{{AbsPath: "/out/images/雪.png", Contents: []byte{0, 255, 1}}}
		files[2].UniqueKeyForAdditionalFile = "KEYA00000002"
		c := linkerContext{options: &options, graph: graph.CloneLinkerGraph(files, []uint32{0, 1, 2}, []graph.EntryPoint{{SourceIndex: 1}}, false),
			fs: fs.MockFS(nil, fs.MockUnix, "/"), log: logger.NewDeferLog(logger.DeferLogAll, nil), uniqueKeyPrefix: "KEY", uniqueKeyPrefixBytes: []byte("KEY"),
			dataForSourceMaps: func() []bundler.DataForSourceMap { return data },
		}
		js := &chunkReprJS{filesInChunkInOrder: []uint32{0, 1, 2}, partsInChunkInOrder: ranges}
		if n == 126 {
			js.filesInChunkInOrder = []uint32{1}
			js.partsInChunkInOrder = []partRange{ranges[1]}
		} else if n == 127 {
			tail := ranges[1]
			ranges[1].partIndexEnd = 1
			tail.partIndexBegin = 1
			js.partsInChunkInOrder = append(ranges, tail)
		}
		other := &chunkReprJS{exportsToOtherChunks: map[ast.Ref]string{{InnerIndex: 1}: "z", {}: "a"}}
		c.chunks = []chunkInfo{
			{chunkRepr: js, uniqueKey: "KEYC00000000", sourceIndex: 1, isEntryPoint: true, finalTemplate: []config.PathTemplate{{Data: "js/main-", Placeholder: config.HashPlaceholder}, {Data: ".js"}}},
			{chunkRepr: other, uniqueKey: "KEYC00000001", finalTemplate: []config.PathTemplate{{Data: "shared/lib-", Placeholder: config.HashPlaceholder}, {Data: ".js"}}},
		}
		if n&8 != 0 {
			c.chunks[0].crossChunkImports = []chunkImport{{chunkIndex: 1, importKind: ast.ImportStmt}}
			c.chunks[1].crossChunkImports = []chunkImport{{chunkIndex: 0, importKind: ast.ImportDynamic}}
			js.crossChunkPrefixStmts = []js_ast.Stmt{{Data: &js_ast.SImport{ImportRecordIndex: 0}}}
			js.crossChunkSuffixStmts = []js_ast.Stmt{{Data: &js_ast.SExportClause{}}}
		}
		if n%11 == 0 {
			c.chunks[1].finalTemplate = []config.PathTemplate{{Data: "shared/no hash.js"}}
		}
		var additional []graph.OutputFile
		if n%3 == 1 {
			additional = []graph.OutputFile{{AbsPath: "/out/copy.bin", Contents: []byte("copy")}}
		}
		out := c.generateChunksInParallel(additional)
		fmt.Fprintf(w, "chunkjs\toutput\t%d\t%x", n, input)
		for _, f := range out {
			fmt.Fprintf(w, "\t%x:%x:%x:%t:%t", f.AbsPath, f.Contents, f.JSONMetadataChunk, f.IsExecutable, f.CanBeMerged)
		}
		fmt.Fprintln(w)
	}
}
