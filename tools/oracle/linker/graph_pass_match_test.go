package linker

import (
	"fmt"
	"io"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/logger"
)

// Exercise private graph operations at their boundaries, including states that
// would need billions of statements or modules to reach through a full build.
func graphPassMatch(out io.Writer) {
	options := config.Options{Mode: config.ModeBundle, OutputFormat: config.FormatESModule, TreeShaking: true, CodeSplitting: true}
	entries := []graph.EntryPoint{{SourceIndex: 1}, {SourceIndex: 2}}
	context := func(sources []string, inPackage bool) linkerContext {
		files := make([]graph.InputFile, len(sources)+1)
		reachable := make([]uint32, len(sources))
		for j, source := range sources {
			i := uint32(j + 1)
			reachable[j] = i
			files[i] = graphPassJS(i, source, &options)
			if options.TS.Parse {
				files[i].Loader = config.LoaderTS
			}
		}
		if inPackage {
			files[1].Source.KeyPath.Text = "/node_modules/pkg/a.js"
		}
		c := linkerContext{options: &options, log: logger.NewDeferLog(logger.DeferLogAll, nil),
			graph: graph.CloneLinkerGraph(files, reachable, entries, true)}
		for _, i := range reachable {
			repr := c.graph.Files[i].InputFile.Repr.(*graph.JSRepr)
			for j := range repr.AST.ImportRecords {
				record := &repr.AST.ImportRecords[j]
				if path := record.Path.Text; len(path) == 1 && path[0] >= '1' && path[0] <= '4' {
					record.SourceIndex = ast.MakeIndex32(uint32(path[0] - '0'))
				}
			}
			repr.Meta.ResolvedExportStar = &graph.ExportData{SourceIndex: i, Ref: repr.AST.ExportsRef}
		}
		return c
	}

	writeMessages := func(log logger.Log) {
		for _, msg := range log.Done() {
			fmt.Fprintf(out, "|%d.%d", msg.Kind, msg.ID)
			for _, data := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
				fmt.Fprintf(out, "/%s", data.Text)
				if loc := data.Location; loc != nil {
					fmt.Fprintf(out, "@%s.%d.%d.%d=%s", loc.File.Rel, loc.Line, loc.Column, loc.Length, loc.Suggestion)
				}
			}
		}
	}

	// Generated namespace property imports with zero uses are silent. At one
	// use they warn (or log at debug level for files under node_modules).
	for _, sample := range []struct {
		alias, target, a, b string
	}{
		{"ab", "export const abc = 1", "", ""},
		{"abc", "export const abcd = 1", "", ""},
		{"abcd", "export const abcde = 1, abcdf = 2", "", ""},
		{"abcx", "export const abcd = 1", "", ""},
		{"missing", "console.log(1)", "", ""},
		{"ok", "export const ok = 123", "", ""},
		{"both", "export * from '3'; export * from '4'", "export const both=1", "export const both=2"},
		{"same", "export * from '3'; export * from '4'", "export {same} from '4'", "export const same=2"},
		{"loop", "export {loop} from '3'", "export {loop} from '2'", ""},
		{"via", "export {via} from '3'", "export {via} from 'ext'", ""},
		{"fallback", "export * from 'ext'", "", ""},
		{"shadow", "export * from '3'; export * from '4'; export const shadow = 3", "export const shadow=1", "export const shadow=2"},
	} {
		for mask := 0; mask < 4; mask++ {
			source := fmt.Sprintf("import * as ns from '2'; console.log(ns.%s)", sample.alias)
			if mask&1 != 0 {
				source = fmt.Sprintf("import {%s} from '2'; console.log(%s)", sample.alias, sample.alias)
			}
			sources := []string{source, sample.target, sample.a, sample.b}
			for _, n := range []uint32{0, 1, 2, 0xffffffff} {
				c := context(sources, mask&2 != 0)
				c.hasDynamicExportsDueToExportStar(2, make(map[uint32]bool))
				c.addExportsForExportStar(c.graph.Files[2].InputFile.Repr.(*graph.JSRepr).Meta.ResolvedExports, 2, nil)
				repr := c.graph.Files[1].InputFile.Repr.(*graph.JSRepr)
				var refs []ast.Ref
				for ref, named := range repr.AST.NamedImports {
					if !named.AliasIsStar {
						c.graph.Symbols.Get(ref).UseCountEstimate = n
					}
					refs = append(refs, ref)
				}
				sort.Slice(refs, func(i, j int) bool { return refs[i].InnerIndex < refs[j].InnerIndex })
				c.matchImportsWithExportsForFile(1)
				fmt.Fprintf(out, "match\timport\t%d\t%d\t%s\t", mask, n, strings.Join(sources, "\t"))
				for _, ref := range refs {
					symbol := c.graph.Symbols.Get(ref)
					fmt.Fprintf(out, "s%d:%d", ref.InnerIndex, symbol.ImportItemStatus)
					if alias := symbol.NamespaceAlias; alias != nil {
						fmt.Fprintf(out, "=%d.%d/%s", alias.NamespaceRef.SourceIndex, alias.NamespaceRef.InnerIndex, alias.Alias)
					}
					if bound, ok := repr.Meta.ImportsToBind[ref]; ok {
						fmt.Fprintf(out, ">%d.%d", bound.SourceIndex, bound.Ref.InnerIndex)
						for _, dep := range bound.ReExports {
							fmt.Fprintf(out, "+%d.%d", dep.SourceIndex, dep.PartIndex)
						}
					}
				}
				writeMessages(c.log)
				fmt.Fprintln(out)
			}
		}
	}

	// The initial bit can already be set via a longer path. Revisit only
	// when the new distance is strictly shorter, including at UINT32_MAX.
	for _, source := range []string{"import '2'", "import('2')", "import('1')", "require('2')"} {
		for _, previous := range []uint32{0, 1, 2, 0xfffffffe, 0xffffffff} {
			for _, distance := range []uint32{0, 1, 2, 3, 0xfffffffd, 0xfffffffe, 0xffffffff} {
				for mask := 0; mask < 4; mask++ {
					c := context([]string{source, "alert(2)"}, false)
					root, child := &c.graph.Files[1], &c.graph.Files[2]
					root.IsLive, child.IsLive = true, mask&2 != 0
					root.DistanceFromEntryPoint = previous
					if mask&1 != 0 {
						root.EntryBits.SetBit(0)
					}
					record := &root.InputFile.Repr.(*graph.JSRepr).AST.ImportRecords[0]
					external := c.isExternalDynamicImport(record, 1)
					c.markFileReachableForCodeSplitting(1, 0, distance)
					fmt.Fprintf(out, "match\tdistance\t%s\t%d\t%d\t%d\t%t,%d,%x,%d,%x\n",
						source, previous, distance, mask, external, root.DistanceFromEntryPoint, root.EntryBits.String(),
						child.DistanceFromEntryPoint, child.EntryBits.String())
				}
			}
		}
	}

	// Only missing *re-exports* become probable TS types. The same syntax in
	// JavaScript, and imports used in a TS value position, must still fail.
	for _, target := range []string{"export const Type = 0", "export const Other = 1", "export {}", "alert(0)"} {
		for _, ts := range []bool{false, true} {
			options.TS.Parse = ts
			sources := []string{"export {Type} from '2'", "import {Type} from '2'; export {Type as T}", "import {Type} from '2'; alert(Type)"}
			if ts {
				sources = append(sources, "export type {Type} from '2'", "import {Type} from '2'; type T = Type")
			}
			for _, source := range sources {
				c := context([]string{source, target}, false)
				c.matchImportsWithExportsForFile(1)
				repr := c.graph.Files[1].InputFile.Repr.(*graph.JSRepr)
				fmt.Fprintf(out, "match\ttype\t%t\t%s\t%s\t%d/%d", ts, source, target, len(repr.AST.NamedImports), len(repr.Meta.ImportsToBind))
				for ref := range repr.Meta.IsProbablyTypeScriptType {
					fmt.Fprintf(out, "+%d", ref.InnerIndex)
				}
				writeMessages(c.log)
				fmt.Fprintln(out)
			}
		}
	}
	options.TS.Parse = false

	// Exercise both valid identifiers and names that must retain quotes.
	for _, kind := range []string{"import", "export"} {
		for _, alias := range []string{"", "a", "42", "a-b", "default", "π", "é!", "a b", "😀", "a\"b"} {
			for _, env := range []string{"", "es2015"} {
				options.OriginalTargetEnv = env
				source := fmt.Sprintf("%s {%q as x} from '2'", kind, alias)
				c := context([]string{source, "export {}"}, false)
				c.maybeForbidArbitraryModuleNamespaceIdentifier(kind, 1, logger.Loc{Start: int32(strings.IndexByte(source, '"'))}, alias)
				fmt.Fprintf(out, "match\tname\t%s\t%s\t%s\t%s\t", kind, alias, env, source)
				writeMessages(c.log)
				fmt.Fprintln(out)
			}
		}
	}
}
