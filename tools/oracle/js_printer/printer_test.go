// T = original js_printer_test.go, P = an existing js_ast_text golden case,
// G = generated, D = the 10,000-deep case constructed iteratively on replay.
// Use transcript.sh <1-based TSV line> to print every field before hashing it.
package js_printer

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"hash/fnv"
	"os"
	"regexp"
	"sort"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/renamer"
	"github.com/evanw/esbuild/internal/sourcemap"
	"github.com/evanw/esbuild/internal/test"
)

var output *bufio.Writer
var row int
var transcript, _ = strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
var escapeTree = strings.NewReplacer("\\", "\\\\", "\n", "\\n")

func printerCases() {
	printerTests()
	parserCases()
	generatedCases()
	if err := output.Flush(); err != nil {
		panic(err)
	}
}

func parse(src string, opts config.Options) js_ast.AST {
	log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
	tree, ok := js_parser.Parse(log, test.SourceForTest(src), js_parser.OptionsFromConfig(&opts))
	for _, msg := range log.Done() {
		if msg.Kind == logger.Error {
			panic(fmt.Sprintf("parse error in %q: %s", src, msg.String(logger.OutputOptions{}, logger.TerminalInfo{})))
		}
	}
	if !ok {
		panic("parse failed: " + src)
	}
	return tree
}

func optionsFromConfig(opts config.Options) Options {
	return Options{
		ASCIIOnly: opts.ASCIIOnly, MinifySyntax: opts.MinifySyntax,
		MinifyWhitespace: opts.MinifyWhitespace, UnsupportedFeatures: opts.UnsupportedJSFeatures,
	}
}

func oracleExpectPrintedCommon(group, name, src, expected string, opts config.Options) {
	tree := parse(src, opts)
	optsPrint := optionsFromConfig(opts)
	if group == "TestBinaryOperatorVisitor" && len(src) > 10000 {
		// The full text dump indents by depth, so this one's size is quadratic.
		row++
		result := printTree(tree, optsPrint, "")
		if string(result.JS) != expected {
			panic("deep expression mismatch")
		}
		fmt.Fprintf(output, "D\t%d\t%016x\n", strings.Count(src, " || f()"), digest(result))
		return
	}
	dump := dumpTree(&tree)
	result := emit("T", group, src, dump, optsPrint, tree, "")
	if string(result.JS) != expected {
		panic(fmt.Sprintf("%s: want %q, got %q", name, expected, result.JS))
	}
}

func dumpTree(tree *js_ast.AST) string {
	dump, bad := DumpAST(tree)
	if len(bad) > 0 {
		panic(fmt.Sprintf("invalid AST dump: %v", bad))
	}
	return escapeTree.Replace(dump)
}

// Use length prefixes for every variable-length field. In particular, a
// different comment/import split must be observable, even with empty strings.
func digest(result PrintResult) uint64 {
	if transcript == row {
		fmt.Fprintf(traceOutput, "JS=%q\ncomments=%q\nimports=%q\nchunk=%+v\n", result.JS, result.ExtractedLegalComments, result.JSONMetadataImports, result.SourceMapChunk)
	}
	h := fnv.New64a()
	add := func(value []byte) { fmt.Fprintf(h, "%d:", len(value)); h.Write(value) }
	add(result.JS)
	for _, list := range [][]string{result.ExtractedLegalComments, result.JSONMetadataImports} {
		fmt.Fprintf(h, "%d:", len(list))
		for _, s := range list {
			add([]byte(s))
		}
	}
	chunk := result.SourceMapChunk
	add(chunk.Buffer.Data)
	fmt.Fprintf(h, "%d:%d:", chunk.Buffer.FirstNameOffset.GetIndex(), len(chunk.QuotedNames))
	for _, name := range chunk.QuotedNames {
		add(name)
	}
	s := chunk.EndState
	fmt.Fprintf(h, "%d,%d,%d,%d,%d,%d,%t,%d,%t", s.GeneratedLine, s.GeneratedColumn, s.SourceIndex, s.OriginalLine, s.OriginalColumn, s.OriginalName, s.HasOriginalName, chunk.FinalGeneratedColumn, chunk.ShouldIgnore)
	return h.Sum64()
}

// Options are encoded as a boolean mask, unsupported JS feature mask, indent,
// line limit, output format, legal comment mode, source map mode and renamer.
func emit(kind, name, src, dump string, opts Options, tree js_ast.AST, rename string) PrintResult {
	row++
	var mask int
	for i, yes := range []bool{opts.MinifyWhitespace, opts.MinifySyntax, opts.MinifyIdentifiers, opts.ASCIIOnly, opts.AddSourceMappings, opts.InputSourceMap != nil, opts.NeedsMetafile, opts.MetafileFormat == config.MinifiedMetafile, opts.MangledProps != nil, opts.RequireOrImportMetaForSource != nil, opts.ConstValues != nil} {
		if yes {
			mask |= 1 << i
		}
	}
	if opts.AddSourceMappings {
		opts.LineOffsetTables = sourcemap.GenerateLineOffsetTables(src, tree.ApproximateLineCount)
	}
	if transcript == row {
		fmt.Fprintf(traceOutput, "row=%d %s %s source=%q\n", row, kind, name, src)
	}
	result := printTree(tree, opts, rename)
	fmt.Fprintf(output, "%s\t%s\t%x,%x,%d,%d,%d,%d,%d,%s\t%016x", kind, name, mask, uint64(opts.UnsupportedFeatures), opts.Indent, opts.LineLimit, opts.OutputFormat, opts.LegalComments, opts.SourceMap, rename, digest(result))
	if kind != "P" && dump != "" {
		fmt.Fprintf(output, "\t%x\t%s", src, dump)
	}
	fmt.Fprintln(output)
	return result
}

func printTree(tree js_ast.AST, opts Options, rename string) PrintResult {
	symbols := ast.NewSymbolMap(1)
	symbols.SymbolsForSource[0] = append([]ast.Symbol(nil), tree.Symbols...)
	var r renamer.Renamer = renamer.NewNoOpRenamer(symbols)
	switch rename {
	case "min":
		reserved := renamer.ComputeReservedNames([]*js_ast.Scope{tree.ModuleScope}, symbols)
		first := renamer.AssignNestedScopeSlots(tree.ModuleScope, symbols.SymbolsForSource[0])
		min := renamer.NewMinifyRenamer(symbols, first, reserved)
		var top renamer.StableSymbolCountArray
		for i, sym := range tree.Symbols {
			min.AccumulateSymbolCount(&top, ast.Ref{InnerIndex: uint32(i)}, sym.UseCountEstimate+1, []uint32{0})
		}
		sort.Sort(top)
		min.AllocateTopLevelSymbolSlots(top)
		min.AssignNamesByFrequency(&ast.DefaultNameMinifierJS)
		r = min
	case "number":
		num := renamer.NewNumberRenamer(symbols, map[string]uint32{"longName": 1, "value": 1, "first": 1})
		for i := range tree.Symbols {
			num.AddTopLevelSymbol(ast.Ref{InnerIndex: uint32(i)})
		}
		r = num
	}
	return Print(tree, symbols, r, opts)
}

// Read just the source and options from js_ast_text, regenerate the complete
// tree with the pinned parser, and verify its text before referring to that row.
// The last "synthetic" fixture is deliberately not a printable tree (it has
// unresolved cross-source refs, unlowered TypeScript and lazy-export nodes).
func parserCases() {
	data, err := os.ReadFile("../../../../internal/js_ast_text/tests/golden/js_ast_text.tsv")
	if err != nil {
		panic(err)
	}
	for index, line := range strings.Split(strings.TrimSuffix(string(data), "\n"), "\n") {
		columns := strings.SplitN(line, "\t", 3)
		if columns[0] == "synthetic" {
			continue
		}
		source, err := hex.DecodeString(columns[1])
		if err != nil {
			panic(err)
		}
		src := string(source)
		cfg := config.Options{OmitRuntimeForTests: true}
		for _, item := range strings.Split(columns[0], ",") {
			key, value, _ := strings.Cut(item, "=")
			switch key {
			case "default":
			case "jsx":
				cfg.JSX.Parse = true
				cfg.JSX.Preserve = value == "preserve"
				cfg.JSX.AutomaticRuntime = value == "automatic"
				cfg.OmitJSXRuntimeForTests = cfg.JSX.AutomaticRuntime
			case "ts":
				cfg.TS.Parse = true
			case "ts_assign":
				cfg.TS.Config.UseDefineForClassFields = config.False
			case "ts_exp_dec":
				cfg.TS.Config.ExperimentalDecorators = config.True
			case "ts_no_ambig_lt":
				cfg.TS.NoAmbiguousLessThan = true
			case "module_type":
				if value == "esm" {
					cfg.ModuleTypeData.Type = js_ast.ModuleESM_MJS
				} else {
					cfg.ModuleTypeData.Type = js_ast.ModuleCommonJS_CJS
				}
			case "minify", "minify_id", "minify_syntax":
				cfg.MinifyWhitespace = key == "minify"
				cfg.MinifyIdentifiers = key != "minify_syntax"
				cfg.MinifySyntax = key != "minify_id"
			case "es":
				version, err := strconv.Atoi(value)
				if err != nil {
					panic(err)
				}
				cfg.UnsupportedJSFeatures = compat.UnsupportedJSFeatures(map[compat.Engine]compat.Semver{compat.ES: {Parts: []int{version}}})
			case "ascii":
				cfg.ASCIIOnly = true
			case "bundle":
				cfg.Mode = config.ModeBundle
			case "tree_shaking":
				cfg.TreeShaking = true
			case "keep_names":
				cfg.KeepNames = true
			case "mangle_props":
				cfg.MangleProps = regexp.MustCompile("_$")
			default:
				panic(item)
			}
		}
		tree := parse(src, cfg)
		if dumpTree(&tree) != columns[2] {
			panic(fmt.Sprintf("js_ast_text golden needs regeneration at row %d (%q)", index+1, src))
		}
		opts := optionsFromConfig(cfg)
		opts.MinifyIdentifiers = cfg.MinifyIdentifiers
		emit("P", strconv.Itoa(index+1), src, "", opts, tree, "")
		// The parser tests mostly use pretty-printing. Exercise the same
		// trees with late printer simplification, ASI and exact source maps.
		opts.MinifyWhitespace = true
		opts.MinifySyntax = true
		opts.AddSourceMappings = true
		opts.SourceMap = config.SourceMapExternalWithoutComment
		opts.LineLimit = 1 + index%61
		emit("P", strconv.Itoa(index+1), src, "", opts, tree, "")
	}
}
