// Generate with tools/run_oracle.sh runtime.
package main

import (
	"fmt"
	"sort"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/runtime"
)

// Store the complete source once per distinct result. Each case refers to
// the bytes returned by runtime.Source, without assuming which bits matter.
var sources = make(map[logger.Source]int)

func record(source logger.Source) int {
	if id, ok := sources[source]; ok {
		return id
	}
	id := len(sources)
	sources[source] = id
	if source.KeyPath != (logger.Path{Text: source.KeyPath.Text}) {
		panic("unexpected runtime path metadata")
	}
	fmt.Printf("source\t%d\t%d\t%s\t%s\t%s\t%s\t%x\n", id, source.Index, source.KeyPath.Text,
		source.PrettyPaths.Abs, source.PrettyPaths.Rel, source.IdentifierName, source.Contents)
	return id
}

func check(mask compat.JSFeature) {
	id := record(runtime.Source(mask))
	fmt.Printf("mask\t%016x\t%d\n", mask, id)
}

// The parser half of runtime_test.go's TestUnsupportedFeatures. Only
// record a parsed case after the real parser has accepted these exact bytes.
func checkFeature(key string, feature compat.JSFeature) {
	source := runtime.Source(feature)
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	js_parser.Parse(log, source, js_parser.OptionsFromConfig(&config.Options{
		UnsupportedJSFeatures: feature,
		TreeShaking:           true,
	}))
	if log.HasErrors() {
		msgs := "Internal error: failed to parse runtime:\n"
		for _, msg := range log.Done() {
			msgs += msg.String(logger.OutputOptions{IncludeSource: true}, logger.TerminalInfo{})
		}
		panic(msgs[:len(msgs)-1])
	}
	id := record(source)
	fmt.Printf("parsed\t%016x\t%d\t%s\n", feature, id, key)
}

func main() {
	// All combinations of the four features tested by runtime.Source.
	flags := []compat.JSFeature{compat.ForOf, compat.ConstAndLet, compat.ObjectExtensions, compat.ObjectAccessors}
	for bits := 0; bits < 1<<len(flags); bits++ {
		var mask compat.JSFeature
		for i, flag := range flags {
			if bits&(1<<i) != 0 {
				mask |= flag
			}
		}
		check(mask)
	}
	check(^compat.JSFeature(0))
	for i := 61; i < 64; i++ {
		check(1 << i)
	}

	var keys []string
	for key := range compat.StringToJSFeature {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for i, key := range keys {
		feature := compat.StringToJSFeature[key]
		checkFeature(key, feature)
		for _, other := range keys[:i] {
			check(feature | compat.StringToJSFeature[other])
		}
	}
}
