// Benchmark for the Go JS printer. "internal/js_printer/examples/bench.rs" is
// the same benchmark for the Rust port, and the two must be kept in sync.
package main

import (
	"fmt"
	"hash/fnv"
	"os"
	"runtime/debug"
	"sort"
	"time"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/js_printer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/renamer"
	"github.com/evanw/esbuild/internal/sourcemap"
)

func checksum(js []byte, sm []byte) uint64 {
	h := fnv.New64a()
	h.Write(js)
	h.Write([]byte{0})
	h.Write(sm)
	return h.Sum64()
}

func main() {
	if len(os.Args) < 2 {
		fmt.Fprintf(os.Stderr, "usage: bench <file.js> [--no-gc] [--dump <ast.txt>]\n")
		os.Exit(1)
	}
	file := os.Args[1]
	noGC := false
	dumpPath := ""
	for i := 2; i < len(os.Args); i++ {
		switch os.Args[i] {
		case "--no-gc":
			noGC = true
		case "--dump":
			i++
			dumpPath = os.Args[i]
		default:
			fmt.Fprintf(os.Stderr, "unknown arg: %s\n", os.Args[i])
			os.Exit(1)
		}
	}

	bytes, err := os.ReadFile(file)
	if err != nil {
		panic(err)
	}
	source := logger.Source{
		Contents:    string(bytes),
		PrettyPaths: logger.PrettyPaths{Abs: file, Rel: file},
	}
	log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
	tree, ok := js_parser.Parse(log, source, js_parser.OptionsFromConfig(&config.Options{}))
	if !ok {
		for _, msg := range log.Done() {
			fmt.Fprintln(os.Stderr, msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
		}
		os.Exit(1)
	}
	log.Done()

	if dumpPath != "" {
		text, _ := DumpAST(&tree)
		if err := os.WriteFile(dumpPath, []byte(text), 0644); err != nil {
			panic(err)
		}
	}

	symbols := ast.NewSymbolMap(1)
	symbols.SymbolsForSource[0] = tree.Symbols
	r := renamer.NewNoOpRenamer(symbols)
	lineOffsetTables := sourcemap.GenerateLineOffsetTables(source.Contents, tree.ApproximateLineCount)

	if noGC {
		// This is what the esbuild CLI does for a single build
		debug.SetGCPercent(-1)
	}

	type benchCase struct {
		name    string
		options js_printer.Options
	}
	cases := []benchCase{
		{
			name:    "default",
			options: js_printer.Options{},
		},
		{
			name: "minify_whitespace",
			options: js_printer.Options{
				MinifyWhitespace: true,
			},
		},
		{
			name: "minify_whitespace+sourcemap",
			options: js_printer.Options{
				MinifyWhitespace:  true,
				SourceMap:         config.SourceMapLinkedWithComment,
				AddSourceMappings: true,
				LineOffsetTables:  lineOffsetTables,
			},
		},
	}

	const runs = 30
	for _, c := range cases {
		times := make([]time.Duration, 0, runs)
		var res js_printer.PrintResult
		for i := 0; i < runs; i++ {
			start := time.Now()
			res = js_printer.Print(tree, symbols, r, c.options)
			times = append(times, time.Since(start))
		}
		sort.Slice(times, func(i, j int) bool { return times[i] < times[j] })
		sum := checksum(res.JS, res.SourceMapChunk.Buffer.Data)
		mb := float64(len(res.JS)) / (1024 * 1024)
		fmt.Printf("%-28s js=%d sm=%d checksum=%016x min=%.2fms median=%.2fms (%.0f MB/s at min)\n",
			c.name, len(res.JS), len(res.SourceMapChunk.Buffer.Data), sum,
			float64(times[0].Microseconds())/1000,
			float64(times[len(times)/2].Microseconds())/1000,
			mb/times[0].Seconds())
	}
}
