// Exercise public plugin hooks, including nested calls to build.Resolve and
// repeated builds. A single virtual import gives a deterministic event order.
package api

import (
	"errors"
	"fmt"
	"io"
	"strings"

	"github.com/evanw/esbuild/internal/logger"
)

func pluginCases(w io.Writer) {
	for _, mode := range []string{
		"ok", "hash", "bad-suffix", "bad-name", "bad-resolve-filter", "bad-load-filter",
		"no-resolve-filter", "no-load-filter", "start-throw", "start-error", "resolve-throw",
		"resolve-error", "load-throw", "load-error", "end-throw", "end-error", "namespace",
		"suffix", "pluginData", "watchFiles", "watchDirs", "external", "probes", "empty-load",
		"js-warning", "fallthrough", "bad-config",
	} {
		prev := logger.API
		if mode == "js-warning" {
			logger.API = logger.JSAPI
		}
		var trace strings.Builder
		event := func(format string, args ...interface{}) {
			fmt.Fprintf(&trace, format+"\n", args...)
		}
		disposed := make(chan struct{})
		p := Plugin{Name: "test", Setup: func(b PluginBuild) {
			event("setup %s", b.Resolve("x", ResolveOptions{}).Errors[0].Text)
			b.InitialOptions.Bundle = true
			b.InitialOptions.Plugins = nil
			b.InitialOptions.External = []string{"external-package"}
			if mode == "bad-config" {
				b.InitialOptions.TsconfigRaw = "{"
			}
			b.OnStart(func() (OnStartResult, error) {
				event("start")
				if mode == "bad-config" {
					r := b.Resolve("probe", ResolveOptions{Kind: ResolveEntryPoint})
					event("config %s %s", encodePublicMessages(r.Errors), encodePublicMessages(r.Warnings))
				}
				if mode == "probes" {
					for kind := ResolveNone; kind <= ResolveCSSURLToken; kind++ {
						r := b.Resolve("probe", ResolveOptions{
							Kind: kind, Importer: "importer", Namespace: "probe",
							With: map[string]string{"key": "attr"}, PluginData: "data",
						})
						event("result %s %s %s %t %t %v %s %s", r.Path, r.Namespace, r.Suffix, r.External, r.SideEffects, r.PluginData, encodePublicMessages(r.Errors), encodePublicMessages(r.Warnings))
					}
					for _, path := range []string{"missing", "external-package", "probe-error"} {
						r := b.Resolve(path, ResolveOptions{Kind: ResolveJSRequireCall, PluginName: "override"})
						event("result %s %t %t %s", r.Path, r.External, r.SideEffects, encodePublicMessages(r.Errors))
					}
				}
				result := OnStartResult{Warnings: []Message{{Text: "started"}}}
				switch mode {
				case "start-throw":
					return result, errors.New("start failed")
				case "start-error":
					result.Errors = []Message{{Text: "bad start"}}
				}
				return result, nil
			})
			b.OnResolve(OnResolveOptions{Filter: "^probe$", Namespace: "probe"}, func(a OnResolveArgs) (OnResolveResult, error) {
				event("probe %d %s %s %s %s %v", a.Kind, a.Path, a.Importer, a.Namespace, a.With["key"], a.PluginData)
				return OnResolveResult{Path: "found", Namespace: "inner", Suffix: "#suffix", SideEffects: SideEffectsFalse, PluginData: "returned", Warnings: []Message{{Text: "resolved"}}}, nil
			})
			b.OnResolve(OnResolveOptions{Filter: "^probe-error$"}, func(a OnResolveArgs) (OnResolveResult, error) {
				return OnResolveResult{PluginName: "override-name"}, errors.New("probe failed")
			})
			filter := "^virtual$"
			if mode == "bad-resolve-filter" {
				filter = "("
			}
			if mode == "no-resolve-filter" {
				filter = ""
			}
			b.OnResolve(OnResolveOptions{Filter: filter}, func(a OnResolveArgs) (OnResolveResult, error) {
				event("resolve %d %s %s %s %s", a.Kind, a.Path, a.Importer, a.Namespace, a.With["key"])
				result := OnResolveResult{Path: "value", Namespace: "memory", Suffix: "?query", PluginData: "to-load", WatchFiles: []string{"", "absent"}, WatchDirs: []string{"absent-dir"}}
				switch mode {
				case "hash":
					result.Suffix = "#"
				case "bad-suffix":
					result.Suffix = "é\n"
				case "resolve-throw":
					return OnResolveResult{PluginName: "override", Suffix: "bad"}, errors.New("resolve failed")
				case "resolve-error":
					result.Errors = []Message{{Text: "bad resolve"}}
				case "namespace":
					return OnResolveResult{Namespace: "ns", Suffix: "?also"}, nil
				case "suffix":
					return OnResolveResult{Suffix: "?"}, nil
				case "pluginData":
					return OnResolveResult{PluginData: false}, nil
				case "fallthrough":
					return OnResolveResult{}, nil
				case "watchFiles", "js-warning":
					return OnResolveResult{WatchFiles: []string{}}, nil
				case "watchDirs":
					return OnResolveResult{WatchDirs: []string{}}, nil
				case "external":
					return OnResolveResult{External: true}, nil
				}
				return result, nil
			})
			filter = "^value$"
			if mode == "bad-load-filter" {
				filter = "["
			}
			if mode == "no-load-filter" {
				filter = ""
			}
			b.OnLoad(OnLoadOptions{Filter: filter, Namespace: "memory"}, func(a OnLoadArgs) (OnLoadResult, error) {
				event("load %s %s %s %s %v", a.Path, a.Namespace, a.Suffix, a.With["key"], a.PluginData)
				contents := "const x: number = 123; export default x"
				result := OnLoadResult{Contents: &contents, Loader: LoaderTS, ResolveDir: ".", WatchFiles: []string{"absent"}, WatchDirs: []string{"absent-dir"}}
				switch mode {
				case "load-throw":
					return OnLoadResult{PluginName: "override"}, errors.New("load failed")
				case "load-error":
					result.Errors = []Message{{Text: "bad load"}}
				case "empty-load":
					contents = ""
				}
				return result, nil
			})
			b.OnEnd(func(r *BuildResult) (OnEndResult, error) {
				event("end %d %d %d", len(r.Errors), len(r.Warnings), len(r.OutputFiles))
				result := OnEndResult{Warnings: []Message{{Text: "ended"}}}
				switch mode {
				case "end-throw":
					return result, errors.New("end failed")
				case "end-error":
					result.Errors = []Message{{Text: "bad end", PluginName: "override"}}
				}
				return result, nil
			})
			b.OnDispose(func() { event("dispose"); close(disposed) })
		}}
		if mode == "bad-name" {
			p.Name = ""
		}
		second := Plugin{Name: "second", Setup: func(b PluginBuild) {
			event("second")
			b.OnResolve(OnResolveOptions{Filter: "^virtual$"}, func(a OnResolveArgs) (OnResolveResult, error) {
				event("fallback")
				return OnResolveResult{Path: "value", Namespace: "memory"}, nil
			})
			b.OnEnd(func(r *BuildResult) (OnEndResult, error) {
				event("second-end %d %d", len(r.Errors), len(r.Warnings))
				return OnEndResult{}, nil
			})
		}}
		ctx, err := Context(BuildOptions{
			LogLevel: LogLevelSilent, Format: FormatESModule,
			Plugins: []Plugin{p, second},
			Stdin:   &StdinOptions{Contents: `import x from "virtual" with { key: "attr" }; console.log(x)`},
		})
		if err != nil {
			event("context %s", encodePublicMessages(err.Errors))
		} else {
			one := func() {
				r := ctx.Rebuild()
				event("build %s %s", encodePublicMessages(r.Errors), encodePublicMessages(r.Warnings))
				for _, f := range r.OutputFiles {
					event("file %s %s %x", f.Path, f.Hash, f.Contents)
				}
			}
			one()
			if mode == "ok" {
				one()
			}
			ctx.Dispose()
			<-disposed
		}
		logger.API = prev
		fmt.Fprintf(w, "pluginCore\t%s\t%x\n", mode, trace.String())
	}
}
