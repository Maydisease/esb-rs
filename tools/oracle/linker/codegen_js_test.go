package linker

import (
	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/renamer"
	"regexp"
	"sort"
	"strings"
	"sync"

	"fmt"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
	"io"
)

func codegenJS(w io.Writer) {
	for _, text := range []string{"", "export", "export ", "exportx", "let a; export  \t\r\nclass A{}", "a\xffexport", "exportexport", "export\f"} {
		for i := 0; i <= len(text); i++ {
			fmt.Fprintf(w, "js\tmove\t%x\t%d\t%d\n", text, i, moveBeforeExport(text, i))
		}
	}

	for _, pattern := range []string{"", "a", "aa", "aaa", "ab", "aabbaa", "aAa", "aaAAbbB", "abcABCxabc", "aaaaaxaa", "abaabcbbcccaaa", "cabxabc"} {
		var stmts []js_ast.Stmt
		for i, c := range []byte(pattern) {
			stmt := js_ast.Stmt{Loc: logger.Loc{Start: int32(i)}}
			if c == 'x' {
				stmt.Data = &js_ast.SEmpty{}
			} else {
				stmt.Data = &js_ast.SLocal{Kind: js_ast.LocalKind((c | 32) - 'a'), IsExport: c < 'a', Decls: []js_ast.Decl{{Binding: js_ast.Binding{Loc: stmt.Loc}}}}
			}
			stmts = append(stmts, stmt)
		}
		fmt.Fprintf(w, "js\tmerge\t%s\t", pattern)
		for _, stmt := range mergeAdjacentLocalStmts(stmts) {
			fmt.Fprintf(w, "%d:", stmt.Loc.Start)
			if s, ok := stmt.Data.(*js_ast.SLocal); ok {
				for _, d := range s.Decls {
					fmt.Fprintf(w, "%d,", d.Binding.Loc.Start)
				}
			}
		}
		fmt.Fprintln(w)
	}
	// Exercise the print pass directly on the same parsed files in both languages.
	// Supply the wrapper and import metadata normally written by the graph pass.
	for _, text := range []string{
		"var a=1;var b=2;var c=3;let l;let [x,y=3]=arr;const {p:q}=obj;run(a,b,c)",
		"'use strict'; 'use abc'; exports.foo=module.exports; module.exports={a:1}",
		"export function foo(){} export class C{} export let longName=2; export {longName as bar}",
		"export default function (){return 1}",
		"export default class {}",
		"export default {foo:2, bar:'ß'}; export var foo=2",
		"export default 5",
		"import * as ns from 'outside'; ns.long_(); const obj = {long_: 1}",
		"import x, {a as b} from 'outside'; x(b)",
		"export {a as b, c} from 'outside'; export * as more from 'other'",
		"export * from 'external';export * from 'more'",
		"export const x=3;export {x as 'bad-key', x as if}; export default x;",
		"import {'bad key' as x} from 'outside'; export {'q-r' as 'a b'} from 'more'; use(x)",
		"require('foo'); import('foo').then(f)",
		"await go(); export default await import('x')",
		"/*! hi */ console.log('雪')",
	} {
		for n := 0; n < 48; n++ {
			codegenJSFile(w, n, text)
		}
	}
}

func codegenJSFile(w io.Writer, n int, text string) {
	parserOptions := config.Options{TreeShaking: true, Mode: config.ModeBundle, OutputFormat: config.FormatESModule, MangleProps: regexp.MustCompile("_$")}
	options := config.Options{Mode: config.ModeBundle, OutputFormat: config.Format(n & 3), MinifySyntax: n&8 != 0, MinifyWhitespace: n&16 != 0, ProfilerNames: n&4 != 0, Platform: config.PlatformNode, ASCIIOnly: n&16 == 0, NeedsMetafile: true, MetafileFormat: config.MetafileFormat((n >> 2) & 1)}
	if n&8 != 0 {
		options.UnsupportedJSFeatures |= compat.Arrow | compat.ObjectExtensions
	}
	if n&16 != 0 {
		options.UnsupportedJSFeatures |= compat.ArbitraryModuleNamespaceNames
		options.GlobalName = []string{"global"}
	}
	if n >= 36 {
		options.Mode = config.ModePassThrough
	}
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	files := make([]graph.InputFile, 3)
	for i, srcText := range []string{"var __reExport, __toCommonJS, __toESM, __require, __commonJS, __esm, module", text, "export var value=4"} {
		src := logger.Source{Index: uint32(i), IdentifierName: []string{"runtime", "main", "dep"}[i], Contents: srcText, PrettyPaths: logger.PrettyPaths{Rel: "dir/foo 雪.js"}}
		tree, ok := js_parser.Parse(log, src, js_parser.OptionsFromConfig(&parserOptions))
		if !ok {
			panic(srcText)
		}
		if i == 1 && (text == "export default 5" || strings.HasPrefix(text, "export default {")) {
			tree.HasLazyExport = true
		}
		if i == 1 && n < 4 && len(tree.Parts) > 1 {
			tree.Parts[0].Stmts = tree.Parts[1].Stmts
		}
		files[i] = graph.InputFile{Source: src, Repr: &graph.JSRepr{AST: tree}, Loader: config.LoaderJS}
	}
	if n == 27 || n == 32 {
		files[1].Loader = config.LoaderFile
		files[1].UniqueKeyForAdditionalFile = "KEYA00000001"
	}
	var entries []graph.EntryPoint
	if n%5 != 0 || n >= 36 {
		entries = []graph.EntryPoint{{SourceIndex: 1}}
	}
	c := linkerContext{options: &options, log: log, graph: graph.CloneLinkerGraph(files, []uint32{0, 1, 2}, entries, false), mangledProps: make(map[ast.Ref]string)}
	runtime := c.graph.Files[0].InputFile.Repr.(*graph.JSRepr).AST.ModuleScope.Members
	c.cjsRuntimeRef = runtime["__commonJS"].Ref
	c.esmRuntimeRef = runtime["__esm"].Ref
	c.unboundModuleRef = runtime["module"].Ref
	repr := c.graph.Files[1].InputFile.Repr.(*graph.JSRepr)
	for _, r := range repr.AST.MangledProps {
		c.mangledProps[r] = "q"
	}
	other := c.graph.Files[2].InputFile.Repr.(*graph.JSRepr)
	other.Meta.Wrap = graph.WrapKind((n / 3) % 3)
	other.Meta.IsAsyncOrHasAsyncDependency = n%2 != 0
	c.graph.Files[2].IsLive = n%7 != 0
	if n&8 != 0 {
		other.AST.ExportsKind = js_ast.ExportsESMWithDynamicFallback
	}
	for i := range repr.AST.ImportRecords {
		record := &repr.AST.ImportRecords[i]
		if n >= 12 && n < 36 {
			record.SourceIndex = ast.MakeIndex32(2)
		}
		if n%3 != 0 {
			record.Flags |= ast.CallsRunTimeReExportFn
		}
	}
	for i := range repr.AST.Parts {
		repr.AST.Parts[i].IsLive = n%11 != 6 || i%2 == 0
	}
	repr.Meta.Wrap = graph.WrapKind((n / 4) % 3)
	repr.Meta.IsAsyncOrHasAsyncDependency = n%2 != 0
	repr.Meta.ForceIncludeExportsForEntryPoint = n&8 != 0
	if repr.Meta.Wrap != graph.WrapNone {
		repr.Meta.WrapperPartIndex = ast.MakeIndex32(c.graph.AddPartToFile(1, js_ast.Part{IsLive: true}))
	}
	for alias := range repr.Meta.ResolvedExports {
		repr.Meta.SortedAndFilteredExportAliases = append(repr.Meta.SortedAndFilteredExportAliases, alias)
	}
	sort.Strings(repr.Meta.SortedAndFilteredExportAliases)
	for i, alias := range repr.Meta.SortedAndFilteredExportAliases {
		tmp := c.graph.GenerateNewSymbol(1, ast.SymbolOther, "tmp")
		repr.Meta.CJSExportCopies = append(repr.Meta.CJSExportCopies, tmp)
		if i == 0 && n%3 == 0 {
			target := c.graph.GenerateNewSymbol(1, ast.SymbolOther, "ns_value")
			c.graph.Symbols.Get(target).NamespaceAlias = &ast.NamespaceAlias{Alias: "prop", NamespaceRef: other.AST.ExportsRef}
			repr.Meta.ImportsToBind[repr.Meta.ResolvedExports[alias].Ref] = graph.ImportData{SourceIndex: 1, Ref: target}
		}
	}
	parts := partRange{sourceIndex: 1, partIndexEnd: uint32(len(repr.AST.Parts))}
	if n == 0 {
		parts.partIndexEnd = 0
	}
	if n == 1 {
		parts.partIndexEnd = 1
	}
	if n == 2 {
		parts.partIndexBegin = 1
	}
	if n == 3 {
		parts.partIndexBegin = 1
		parts.partIndexEnd = 1
	}
	r := renamer.NewNoOpRenamer(c.graph.Symbols)
	var result compileResultJS
	var wg sync.WaitGroup
	wg.Add(1)
	c.generateCodeForFileInChunkJS(r, &wg, parts, runtime["__toCommonJS"].Ref, runtime["__toESM"].Ref, runtime["__require"].Ref, &result, nil)
	wg.Wait()
	tail := c.generateEntryPointTailJS(r, runtime["__toCommonJS"].Ref, runtime["__toESM"].Ref, 1)
	fmt.Fprintf(w, "js\tfile\t%d\t%x\t%x\t%x\t%x\t", n, text, result.JS, tail.JS, strings.Join(result.JSONMetadataImports, "\n"))
	for _, msg := range log.Done() {
		if msg.Kind == logger.Error {
			fmt.Fprintf(w, "%x,", msg.Data.Text)
		}
	}
	fmt.Fprintln(w)
}
