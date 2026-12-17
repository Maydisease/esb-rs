// Benchmark for the Go JS parser. "internal/js_parser/examples/bench.rs" is
// the same benchmark for the Rust port, and the two must be kept in sync.
package main

import (
	"fmt"
	"hash/fnv"
	"os"
	"runtime"
	"runtime/debug"
	"sort"
	"time"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/logger"
)

func main() {
	noGC := len(os.Args) == 3 && os.Args[2] == "--no-gc"
	if len(os.Args) != 2 && !noGC {
		fmt.Fprintln(os.Stderr, "usage: bench <file.js> [--no-gc]")
		os.Exit(1)
	}
	file := os.Args[1]
	bytes, err := os.ReadFile(file)
	if err != nil {
		panic(err)
	}
	source := logger.Source{
		Contents:    string(bytes),
		PrettyPaths: logger.PrettyPaths{Abs: file, Rel: file},
	}
	if noGC {
		// This is what the esbuild CLI does for a single build.
		debug.SetGCPercent(-1)
	}

	cases := []struct {
		name    string
		options config.Options
	}{
		{"default", config.Options{}},
		{"minify_syntax", config.Options{MinifySyntax: true}},
		{"es2017", config.Options{
			OriginalTargetEnv: "es2017",
			UnsupportedJSFeatures: compat.UnsupportedJSFeatures(map[compat.Engine]compat.Semver{
				compat.ES: {Parts: []int{2017}},
			}),
		}},
	}

	const runs = 30
	for _, c := range cases {
		times := make([]time.Duration, runs)
		for i := range times {
			if i == 0 || noGC {
				// Discard the previous case's large AST dump. With automatic GC
				// disabled, also reclaim each tree between runs, outside Parse.
				runtime.GC()
			}
			log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
			options := js_parser.OptionsFromConfig(&c.options)
			start := time.Now()
			tree, ok := js_parser.Parse(log, source, options)
			times[i] = time.Since(start)
			if !ok || log.HasErrors() {
				for _, msg := range log.Done() {
					fmt.Fprint(os.Stderr, msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
				}
				os.Exit(1)
			}

			// Hash the last complete AST outside the timed region.
			if i == runs-1 {
				text, _ := DumpAST(&tree)
				h := fnv.New64a()
				h.Write([]byte(text))
				stmts := 0
				for _, part := range tree.Parts {
					stmts += len(part.Stmts)
				}
				sort.Slice(times, func(i, j int) bool { return times[i] < times[j] })
				median := (times[runs/2-1] + times[runs/2]) / 2
				fmt.Printf("%-16s symbols=%d parts=%d stmts=%d imports=%d checksum=%016x min=%.2fms median=%.2fms\n",
					c.name, len(tree.Symbols), len(tree.Parts), stmts, len(tree.ImportRecords), h.Sum64(),
					float64(times[0].Microseconds())/1000, float64(median.Microseconds())/1000)
			}
		}
	}
}
