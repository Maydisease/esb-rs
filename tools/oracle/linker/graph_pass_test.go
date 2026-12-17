package linker

import (
	"bufio"
	"fmt"
	"io"
	"os"
	"regexp"
	"sort"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/logger"
)

// The graph and codegen passes share a package. To run this pass in isolation
// without copying any test files into the reference checkout, run from the root:
//
//	mkdir -p target/agent-linker_graph_pass
//	export ORACLE_OUT="$PWD/target/agent-linker_graph_pass/replay.tsv"
//	python3 -c 'import json,pathlib as p; r=p.Path.cwd(); print(json.dumps({"Replace": {str(r/"reference/esbuild/internal/linker"/("zz_"+f.name)):str(f) for f in (r/"tools/oracle/linker").glob("graph_pass*_test.go")}}))' > "$ORACLE_OUT.json"
//	(cd reference/esbuild && go test -overlay="$ORACLE_OUT.json" ./internal/linker -run '^TestZZOracle$' -count=1)
//	cmp "$ORACLE_OUT" internal/linker/tests/golden/linker.tsv
func TestZZOracle(t *testing.T) {
	f, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	out := bufio.NewWriter(f)
	graphPassCycles(out)
	graphPassMangle(out)
	graphPassCSS(out)
	graphPassMatch(out)
	graphPassScan(out)
	graphPassPipeline(out)
	graphPassPaths(out)
	if err := out.Flush(); err != nil {
		t.Fatal(err)
	}
}

func graphPassCycles(out io.Writer) {
	// Enumerate the six directed edges on three vertices. A static import
	// participates in initialization, but a dynamic import does not.
	for mask := 0; mask < 729; mask++ {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		if mask&1 != 0 {
			log.AddError(nil, logger.Range{}, "prior error")
		}
		c := linkerContext{log: wrappedLog(log), chunks: make([]chunkInfo, 3)}
		n := mask
		for i := range c.chunks {
			for j := range c.chunks {
				if i == j {
					continue
				}
				if n%3 != 0 {
					kind := ast.ImportStmt
					if n%3 == 2 {
						kind = ast.ImportDynamic
					}
					c.chunks[i].crossChunkImports = append(c.chunks[i].crossChunkImports, chunkImport{chunkIndex: uint32(j), importKind: kind})
				}
				n /= 3
			}
		}
		c.enforceNoCyclicChunkImports()
		fmt.Fprintf(out, "cycle\t%d\t%t\t%t\n", mask, c.log.HasErrors(), log.HasErrors())
	}
}

func graphPassJS(index uint32, text string, options *config.Options) graph.InputFile {
	name := fmt.Sprintf("file%d", index)
	source := logger.Source{Index: index, Contents: text, IdentifierName: name, PrettyPaths: logger.PrettyPaths{Rel: name, Abs: name}, KeyPath: logger.Path{Text: name, Namespace: "file"}}
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	tree, ok := js_parser.Parse(log, source, js_parser.OptionsFromConfig(options))
	if !ok {
		panic(fmt.Sprint(text, log.Done()))
	}
	return graph.InputFile{Source: source, Repr: &graph.JSRepr{AST: tree}, Loader: config.LoaderJS}
}

func graphPassMangle(out io.Writer) {
	for mask := 0; mask < 64; mask++ {
		o := config.Options{Mode: config.ModeBundle, MangleProps: regexp.MustCompile("_$"), ReserveProps: regexp.MustCompile("^keep"), MangleQuoted: mask&1 != 0, MinifyIdentifiers: mask&2 != 0}
		a := "x.foo_; x.bar_; x.keep_; x.a; x.b; x['\\ud800_']; x['\\udfff_'];" + strings.Repeat("x.foo_;", mask>>4)
		b := "x.bar_; x.zz_; x.cached_; x.never_; x.c; x['\\ud800_'];"
		files := []graph.InputFile{graphPassJS(0, "x.runtime_;", &o), graphPassJS(1, a, &o), graphPassJS(2, b, &o)}
		reachable := []uint32{0, 1, 2}
		if mask&4 != 0 {
			reachable = []uint32{0, 2, 1}
		}
		c := linkerContext{options: &o, graph: graph.CloneLinkerGraph(files, reachable, nil, false)}
		var cache map[string]interface{}
		if mask&8 != 0 {
			cache = map[string]interface{}{"cached_": "d", "never_": false, "escaped_": "\xff"}
		}
		c.mangleProps(cache)
		var entries []string
		for r, name := range c.mangledProps {
			entries = append(entries, fmt.Sprintf("%d.%d=%x", r.SourceIndex, r.InnerIndex, name))
		}
		for k, v := range cache {
			if v == false {
				entries = append(entries, fmt.Sprintf("!%x", k))
			} else {
				entries = append(entries, fmt.Sprintf("%x:%x", k, v.(string)))
			}
		}
		for _, i := range reachable {
			for name, r := range files[i].Repr.(*graph.JSRepr).AST.MangledProps {
				target := ast.FollowSymbols(c.graph.Symbols, r)
				entries = append(entries, fmt.Sprintf("%d/%x>%d.%d", i, name, target.SourceIndex, target.InnerIndex))
			}
		}
		sort.Strings(entries)
		fmt.Fprintf(out, "mangle\t%d\t%x\t%x\t%s\n", mask, a, b, strings.Join(entries, ","))
	}
}
