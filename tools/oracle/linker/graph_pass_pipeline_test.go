package linker

import (
	"fmt"
	"io"
	"sort"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

// Use numeric specifiers instead of a resolver so that an input can describe
// circular graphs and the exact indices are shared between both parsers.
func graphPassPipeline(out io.Writer) {
	const runtime = "export var __export, __reExport, __toCommonJS, __commonJSMin, __esmMin, __toESM, __require, __commonJS, __esm;"
	cases := [][]string{
		{"import {x,y} from '3'; console.log(y,x)", "export {x,y} from '3'", "export let x=foo(), y=2, dead=0"},
		{"import * as ns from '3'; foo(ns)", "export * from '3'", "export default 1; export var z=0,a=1,b=2"},
		{"import x from '3'; use(x)", "export {default as x} from '3'", "module.exports=1"},
		{"import {x} from '3'; use(x)", "export * from '3'", "export * from '4';export * from '5'", "export const x=1", "export const x=2"},
		{"import {x} from '3'; use(x)", "export * from '3'", "export * from '4';export * from '5'", "export * from '6'", "export {x} from '6'", "export const x=1"},
		{"export {x} from '3'", "import '3'", "export {x} from '4'", "export {x} from '3'"},
		{"import {x} from '3'; foo(x)", "export {y} from '4'", "export * from '4';export let x=1", "export * from '3';export let y=2"},
		{"const a=require('3'); console.log(a)", "import {x} from '3'; alert(x)", "export let x=require('4')", "module.exports=require('3')"},
		{"module.exports=require('3')", "export * from '3'", "exports.a=1;require('1')"},
		{"import '3'; console.log(1)", "import '3'", "foo(); export const x=/* @__PURE__ */bar();export let y=2"},
		{"export {x} from '3'", "import('3');import('4');import('ext')", "export const x=1; import('4')", "import('1'); import('4'); console.log(3)"},
		{"import('3'); import('3'); import('2')", "import('1'); export * from '4'", "import {foo} from '4'; foo()", "export function foo(){}"},
		{"import {x as a} from '3'; import {x as b} from '4'; use(a,b)", "export {x} from '4'; export {x as z} from '3'", "export let x=1", "export let x=2"},
		{"import * as ns from '3'; use(ns.missing)", "import {abcx} from '3'; use(abcx)", "export const abcd=1"},
		{"import * as ns from '3'; use(ns)", "export * from '3'", "export * from 'ext'; export var foo=1"},
		{"import {missing} from '3'; use(missing)", "import x from '4'; use(x)", "foo()", "bar()"},
		{"import '3'; import '4'; import '5'", "import '3'; import '5'", "import '4'; fn()", "export const foo=0", "import '4'; other()"},
		{"export const a=1; export default foo()", "export {b as a} from '3'", "export const b=2;export let c=b*10"},
		{"import {foo} from '3'; let x=foo(1); console.log(x)", "export {foo} from '3'", "export function foo(x){return x}"},
		{"import {x} from '3'; console.log(x)", "export {y} from '3'", "export {x} from '4'; export {y} from '5'", "export const x=1", "export const y=2"},
	}
	for _, sources := range cases {
		for mask := 0; mask < 32; mask++ {
			o := config.Options{Mode: config.ModeBundle, TreeShaking: mask&1 != 0, CodeSplitting: mask&2 != 0, MinifyIdentifiers: mask&4 != 0, MinifySyntax: mask&4 != 0, OutputFormat: config.FormatESModule, ProfilerNames: mask&8 != 0, IgnoreDCEAnnotations: mask&16 != 0}
			if !o.CodeSplitting && mask&8 != 0 {
				o.OutputFormat = config.FormatCommonJS
				if mask&16 != 0 {
					o.OutputFormat = config.FormatIIFE
					if mask&4 != 0 {
						o.GlobalName = []string{"lib"}
					}
				}
			}
			files := []graph.InputFile{graphPassJS(0, runtime, &o)}
			reachable := []uint32{0}
			for j, text := range sources {
				i := uint32(j + 1)
				f := graphPassJS(i, text, &o)
				// Probe the export-keyword length test on both sides of zero.
				if i == 1 && strings.HasPrefix(text, "export const a=1;") {
					f.Repr.(*graph.JSRepr).AST.ExportKeyword.Len = int32(mask%3) - 1
				}
				if i == 3 && mask&8 != 0 {
					f.SideEffects.Kind = graph.NoSideEffects_PackageJSON
				}
				records := *f.Repr.ImportRecords()
				for k := range records {
					if n, err := strconv.Atoi(records[k].Path.Text); err == nil {
						records[k].SourceIndex = ast.MakeIndex32(uint32(n))
					}
				}
				files = append(files, f)
				reachable = append(reachable, i)
			}
			if mask&16 != 0 {
				for l, r := 1, len(reachable)-1; l < r; l, r = l+1, r-1 {
					reachable[l], reachable[r] = reachable[r], reachable[l]
				}
			}
			entries := []graph.EntryPoint{{SourceIndex: 1}}
			if o.CodeSplitting {
				entries = append(entries, graph.EntryPoint{SourceIndex: 2})
			}
			c := linkerContext{graph: graph.CloneLinkerGraph(files, reachable, entries, o.CodeSplitting), options: &o, log: logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil), fs: fs.MockFS(nil, fs.MockUnix, "/"), uniqueKeyPrefix: "KEY", unboundModuleRef: ast.InvalidRef}
			rt := files[0].Repr.(*graph.JSRepr).AST.NamedExports
			if o.ProfilerNames {
				c.cjsRuntimeRef = rt["__commonJS"].Ref
				c.esmRuntimeRef = rt["__esm"].Ref
			} else {
				c.cjsRuntimeRef = rt["__commonJSMin"].Ref
				c.esmRuntimeRef = rt["__esmMin"].Ref
			}
			for _, entry := range entries {
				js := c.graph.Files[entry.SourceIndex].InputFile.Repr.(*graph.JSRepr)
				if js.AST.ExportKeyword.Len > 0 && (o.OutputFormat == config.FormatCommonJS || o.OutputFormat == config.FormatIIFE && len(o.GlobalName) > 0) {
					js.AST.UsesExportsRef = true
					js.Meta.ForceIncludeExportsForEntryPoint = true
				}
			}
			if o.OutputFormat == config.FormatCommonJS {
				c.unboundModuleRef = c.graph.GenerateNewSymbol(0, ast.SymbolUnbound, "module")
			}
			c.scanImportsAndExports()
			if !c.log.HasErrors() {
				c.treeShakingAndCodeSplitting()
				if o.CodeSplitting {
					c.computeChunks()
				}
				c.computeCrossChunkDependencies()
				c.enforceNoCyclicChunkImports()
			}
			fmt.Fprintf(out, "pipeline\t%d\t%s\t%s\t%s\n", mask, runtime, strings.Join(sources, "\t"), graphPassState(&c))
		}
	}
}

func graphPassState(c *linkerContext) string {
	var b strings.Builder
	for i, f := range c.graph.Files {
		js := f.InputFile.Repr.(*graph.JSRepr)
		fmt.Fprintf(&b, "F%d:%t/%x/%d/%d/%d/%t/%t/%t/%d/%d", i, f.IsLive, f.EntryBits.String(), f.DistanceFromEntryPoint, js.AST.ExportsKind, js.Meta.Wrap, js.Meta.NeedsExportsVariable, js.Meta.ForceIncludeExportsForEntryPoint, js.Meta.NeedsExportSymbolFromRuntime, js.Meta.WrapperPartIndex.GetIndex(), js.Meta.EntryPointPartIndex.GetIndex())
		for _, name := range js.Meta.SortedAndFilteredExportAliases {
			x := js.Meta.ResolvedExports[name]
			fmt.Fprintf(&b, "=%s:%d.%d", name, x.Ref.SourceIndex, x.Ref.InnerIndex)
		}
		for _, r := range js.AST.ImportRecords {
			fmt.Fprintf(&b, "@%s:%d/%d", r.Path.Text, r.SourceIndex.GetIndex(), r.Flags)
		}
		for _, p := range js.AST.Parts {
			var deps []string
			for _, d := range p.Dependencies {
				deps = append(deps, fmt.Sprintf("%d.%d", d.SourceIndex, d.PartIndex))
			}
			sort.Strings(deps)
			fmt.Fprintf(&b, ";%t:%s", p.IsLive, strings.Join(deps, ","))
		}
		for k, s := range c.graph.Symbols.SymbolsForSource[i] {
			if s.ChunkIndex.IsValid() {
				fmt.Fprintf(&b, "$%d:%d", k, s.ChunkIndex.GetIndex())
			}
		}
	}
	for i, ch := range c.chunks {
		fmt.Fprintf(&b, "C%d:%x", i, ch.entryBits.String())
		for _, im := range ch.crossChunkImports {
			fmt.Fprintf(&b, "/%d.%d", im.importKind, im.chunkIndex)
		}
		js := ch.chunkRepr.(*chunkReprJS)
		items := func(list []js_ast.ClauseItem) {
			for _, item := range list {
				fmt.Fprintf(&b, "=%s:%d.%d", item.Alias, item.Name.Ref.SourceIndex, item.Name.Ref.InnerIndex)
			}
		}
		for _, s := range js.crossChunkPrefixStmts {
			im := s.Data.(*js_ast.SImport)
			fmt.Fprintf(&b, "I%d", im.ImportRecordIndex)
			if im.Items != nil {
				b.WriteByte('+')
				items(*im.Items)
			}
		}
		for _, s := range js.crossChunkSuffixStmts {
			b.WriteByte('E')
			items(s.Data.(*js_ast.SExportClause).Items)
		}
	}
	for _, m := range c.log.Done() {
		fmt.Fprintf(&b, "M%d.%d", m.Kind, m.ID)
		for _, d := range append([]logger.MsgData{m.Data}, m.Notes...) {
			fmt.Fprintf(&b, ":%x", d.Text)
			if l := d.Location; l != nil {
				fmt.Fprintf(&b, "/%s.%d.%d.%d.%x", l.File.Rel, l.Line, l.Column, l.Length, l.Suggestion)
			}
		}
	}
	return b.String()
}
