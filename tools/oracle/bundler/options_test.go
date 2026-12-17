package bundler

import (
	"bufio"
	"fmt"
	"os"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/xxhash"
)

func oracleOptions(out *bufio.Writer) {
	loaders := func(m map[string]config.Loader) string {
		var entries []string
		for ext, loader := range m {
			entries = append(entries, fmt.Sprintf("%s=%d", ext, loader))
		}
		sort.Strings(entries)
		return strings.Join(entries, ",")
	}
	template := func(parts []config.PathTemplate) string {
		var entries []string
		for _, part := range parts {
			entries = append(entries, fmt.Sprintf("%s=%d", part.Data, part.Placeholder))
		}
		return strings.Join(entries, ",")
	}
	fmt.Fprintf(out, "options-loaders\t%s\n", loaders(DefaultExtensionToLoaderMap()))

	// Every combination of supplied and omitted defaults. Set ProfilerNames
	// to the opposite of the expected result to catch accidental preservation.
	for flags := 0; flags < 128; flags++ {
		o := config.Options{MinifyIdentifiers: flags&1 != 0, ProfilerNames: flags&1 != 0}
		if flags&2 != 0 {
			o.ExtensionToLoader = map[string]config.Loader{".x": config.LoaderEmpty}
		}
		if flags&4 != 0 {
			o.OutputExtensionJS = ".custom-js"
		}
		if flags&8 != 0 {
			o.OutputExtensionCSS = ".custom-css"
		}
		if flags&16 != 0 {
			o.EntryPathTemplate = []config.PathTemplate{{Data: "entry", Placeholder: config.ExtPlaceholder}}
		}
		if flags&32 != 0 {
			o.ChunkPathTemplate = []config.PathTemplate{{Data: "chunk", Placeholder: config.DirPlaceholder}}
		}
		if flags&64 != 0 {
			o.AssetPathTemplate = []config.PathTemplate{{Data: "asset"}}
		}
		applyOptionDefaults(&o)
		fmt.Fprintf(out, "options-defaults\t%d\t%t\t%s\t%s\t%s\t%s\t%s\t%s\n", flags,
			o.ProfilerNames, loaders(o.ExtensionToLoader), o.OutputExtensionJS, o.OutputExtensionCSS,
			template(o.EntryPathTemplate), template(o.ChunkPathTemplate), template(o.AssetPathTemplate))
	}

	// Exercise each bit on its own, the zero value, all bits, and a combination
	// with unrelated pre-existing features. Include both inline override masks.
	features := []compat.JSFeature{0, ^compat.JSFeature(0), compat.AsyncAwait | compat.Class | compat.Arrow}
	for i := 0; i < 64; i++ {
		features = append(features, 1<<i)
	}
	for _, override := range features {
		for _, platform := range []config.Platform{config.PlatformBrowser, config.PlatformNode, config.PlatformNeutral} {
			for flags := 0; flags < 4; flags++ {
				o := config.Options{
					Platform:                          platform,
					UnsupportedJSFeatures:             compat.ArraySpread,
					UnsupportedCSSFeatures:            compat.HWB,
					UnsupportedJSFeatureOverrides:     override,
					UnsupportedJSFeatureOverridesMask: compat.Bigint,
				}
				if flags&1 != 0 {
					o.UnsupportedJSFeatureOverridesMask |= compat.InlineScript
				}
				if flags&2 != 0 {
					o.UnsupportedCSSFeatureOverridesMask |= compat.InlineStyle
				}
				applyOptionDefaults(&o)
				fmt.Fprintf(out, "options-features\t%d\t%d\t%d\t%d\t%d\t%d\t%d\t%d\n",
					override, platform, flags, o.UnsupportedJSFeatures, o.UnsupportedCSSFeatures,
					o.UnsupportedJSFeatureOverrides, o.UnsupportedJSFeatureOverridesMask, o.UnsupportedCSSFeatureOverridesMask)
			}
		}
	}
	for _, override := range []compat.JSFeature{0, compat.Arrow, compat.ArraySpread, ^compat.JSFeature(0)} {
		for _, implies := range []compat.JSFeature{0, compat.Arrow, compat.Arrow | compat.Class} {
			for _, implied := range []compat.JSFeature{0, compat.AsyncAwait, ^compat.JSFeature(0)} {
				o := config.Options{
					UnsupportedJSFeatures:             compat.ConstAndLet,
					UnsupportedJSFeatureOverrides:     override,
					UnsupportedJSFeatureOverridesMask: compat.DynamicImport,
				}
				fixInvalidUnsupportedJSFeatureOverrides(&o, implies, implied)
				fmt.Fprintf(out, "options-fix\t%d\t%d\t%d\t%d\t%d\t%d\n", override, implies, implied,
					o.UnsupportedJSFeatures, o.UnsupportedJSFeatureOverrides, o.UnsupportedJSFeatureOverridesMask)
			}
		}
	}

	// Exercise every branch of runtime.Source with both minifiers toggled,
	// then compare the full parsed AST (including scopes, symbols and parts).
	var cache runtimeCache
	for flags := 0; flags < 64; flags++ {
		o := config.Options{MinifySyntax: flags&1 != 0, MinifyIdentifiers: flags&2 != 0}
		for bit, feature := range []compat.JSFeature{compat.ForOf, compat.ConstAndLet, compat.ObjectExtensions, compat.ObjectAccessors} {
			if flags&(4<<bit) != 0 {
				o.UnsupportedJSFeatures |= feature
			}
		}
		source, ast, ok := cache.parseRuntime(&o)
		tree, _ := DumpAST(&ast)
		fmt.Fprintf(out, "options-runtime\t%d\t%d\t%t\t%x\t%x\n", flags, o.UnsupportedJSFeatures, ok,
			xxhash.Sum64([]byte(source.Contents)), xxhash.Sum64([]byte(tree)))
		// ORACLE_TRANSCRIPT=runtime-N ORACLE_TRANSCRIPT_OUT=/tmp/runtime.txt tools/run_oracle.sh bundler
		if os.Getenv("ORACLE_TRANSCRIPT") == fmt.Sprintf("runtime-%d", flags) {
			if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(tree), 0600); err != nil {
				panic(err)
			}
		}
	}
}
