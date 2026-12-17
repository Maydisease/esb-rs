package linker

import (
	"fmt"
	"io"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/css_parser"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/js_printer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/renamer"
)

// The lazy loader, CSS stub, CSS URLs and a copy-loader import share one
// graph. Compare both the graph changes and the printed generated statements.
func graphPassScan(out io.Writer) {
	samples := []string{
		"null", "{}", "[]", "[1,true,null]", "\"a\\ud800b\"",
		"{\"a\":1}", "{\"a\":{},\"b\":[false],\"default\":2}",
		"{\"__proto__\":1,\"x-y\":0,\"\":null,\"π\":true}",
		"{\"foo\":1,\"foo\":2}", "css",
	}
	const runtime = "export var __export, __toCommonJS, __commonJSMin, __esmMin, __toESM, __require;"
	const css2 = ".a{composes:b from '3';composes:c; background:url(1)}.c{composes:d from '3'; mask:url(4)}.z{}.only{color:red}.single{composes:only}"
	const css3 = ".b{composes:d}.d{composes:a from '2'}"
	for _, sample := range samples {
		for mask := 0; mask < 16; mask++ {
			o := config.Options{Mode: config.ModeBundle, OutputFormat: config.FormatESModule, TreeShaking: true}
			if mask&1 != 0 {
				o.UnsupportedJSFeatures = compat.Arrow | compat.ArbitraryModuleNamespaceNames | compat.ObjectExtensions
			}
			if mask&8 != 0 {
				o.OutputFormat = config.FormatCommonJS
			}
			log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
			loader := config.LoaderJSON
			if mask&2 != 0 {
				loader = config.LoaderWithTypeJSON
			}
			text := sample
			if sample == "css" {
				text = "null"
				loader = config.LoaderEmpty
			}
			source := logger.Source{Index: 1, IdentifierName: "file1", Contents: text}
			expr, ok := js_parser.ParseJSON(log, source, js_parser.JSONOptions{})
			if !ok {
				panic(text)
			}
			tree := js_parser.LazyExportAST(log, source, js_parser.OptionsFromConfig(&o), expr, nil)
			tree.URLForCSS = "data:" + text
			if mask&1 != 0 {
				tree.URLForCSS = "preKEYpost"
			}
			lazy := &graph.JSRepr{AST: tree}
			if sample == "css" {
				lazy.CSSSourceIndex = ast.MakeIndex32(2)
			}
			cssFile := func(i uint32, text string) graph.InputFile {
				src := logger.Source{Index: i, IdentifierName: fmt.Sprintf("file%d", i), Contents: text}
				tree := css_parser.Parse(log, src, css_parser.OptionsFromConfig(config.LoaderLocalCSS, &o))
				return graph.InputFile{Loader: config.LoaderLocalCSS, Repr: &graph.CSSRepr{AST: tree}, Source: src}
			}
			entry := uint32(1)
			main := "import '4'; export const __proto__=1;"
			if mask&4 != 0 {
				entry = 5
				main += "consume(require('1'))"
			}
			files := []graph.InputFile{
				graphPassJS(0, runtime, &o),
				{Source: source, Loader: loader, Repr: lazy, AdditionalFiles: []graph.OutputFile{{AbsPath: "one"}}},
				cssFile(2, css2), cssFile(3, css3),
				{Loader: config.LoaderCopy, Repr: &graph.CopyRepr{URLForCode: "KEY4\xff"}, AdditionalFiles: []graph.OutputFile{{AbsPath: "four\xff"}}},
				graphPassJS(5, main, &o),
			}
			files[2].AdditionalFiles = []graph.OutputFile{{AbsPath: "original"}}
			c := linkerContext{options: &o, log: log, uniqueKeyPrefix: "KEY",
				graph: graph.CloneLinkerGraph(files, []uint32{0, 1, 2, 3, 4, 5}, []graph.EntryPoint{{SourceIndex: entry}}, false)}
			for _, i := range []uint32{2, 3, 5} {
				records := *c.graph.Files[i].InputFile.Repr.ImportRecords()
				for j := range records {
					r := &records[j]
					r.Path.Namespace = "original"
					if r.Path.Text == "4" {
						r.CopySourceIndex = ast.MakeIndex32(4)
					} else {
						r.SourceIndex = ast.MakeIndex32(uint32(r.Path.Text[0] - '0'))
					}
				}
			}
			runtimeAST := files[0].Repr.(*graph.JSRepr).AST
			c.cjsRuntimeRef = runtimeAST.NamedExports["__commonJSMin"].Ref
			c.esmRuntimeRef = runtimeAST.NamedExports["__esmMin"].Ref
			c.unboundModuleRef = ast.InvalidRef
			if o.OutputFormat == config.FormatCommonJS {
				c.unboundModuleRef = c.graph.GenerateNewSymbol(0, ast.SymbolUnbound, "module")
				js := c.graph.Files[entry].InputFile.Repr.(*graph.JSRepr)
				if js.AST.ExportKeyword.Len > 0 {
					js.AST.UsesExportsRef = true
					js.Meta.ForceIncludeExportsForEntryPoint = true
				}
			}
			c.scanImportsAndExports()
			var result strings.Builder
			for _, i := range []uint32{1, 2, 3, 5} {
				f := &c.graph.Files[i].InputFile
				fmt.Fprintf(&result, "|%d", i)
				for _, extra := range f.AdditionalFiles {
					fmt.Fprintf(&result, "+%x", extra.AbsPath)
				}
				for _, r := range *f.Repr.ImportRecords() {
					fmt.Fprintf(&result, "@%x/%x/%d/%d/%d", r.Path.Text, r.Path.Namespace, r.SourceIndex.GetIndex(), r.CopySourceIndex.GetIndex(), r.Flags)
				}
				if js, ok := f.Repr.(*graph.JSRepr); ok {
					fmt.Fprintf(&result, "=%d,%d,%t,%t", js.AST.ExportsKind, js.Meta.Wrap, js.AST.UsesExportsRef, js.AST.UsesModuleRef)
					for _, alias := range js.Meta.SortedAndFilteredExportAliases {
						e := js.Meta.ResolvedExports[alias]
						fmt.Fprintf(&result, "#%x:%d:%d", alias, e.Ref.InnerIndex, e.NameLoc.Start)
					}
					for j, p := range js.AST.Parts {
						var deps []string
						for _, d := range p.Dependencies {
							deps = append(deps, fmt.Sprintf("%d.%d", d.SourceIndex, d.PartIndex))
						}
						sort.Strings(deps)
						fmt.Fprintf(&result, ";%d:%t:%t:%s", j, p.CanBeRemovedIfUnused, p.ForceTreeShaking, strings.Join(deps, ","))
						if i == 1 || j == 0 {
							tree := js_ast.AST{Parts: []js_ast.Part{p}, HasLazyExport: js.AST.HasLazyExport}
							printed := js_printer.Print(tree, c.graph.Symbols, renamer.NewNoOpRenamer(c.graph.Symbols), js_printer.Options{})
							fmt.Fprintf(&result, "~%x", printed.JS)
						}
					}
				}
			}
			fmt.Fprintf(out, "scan\t%d\t%x\t%x\t%x\t%x\t%x\t%s\n", mask, sample, runtime, css2, css3, main, result.String())
		}
	}
}
