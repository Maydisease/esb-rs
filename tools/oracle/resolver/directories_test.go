// Directory caching and tsconfig inheritance through the public resolver API.
// Set ORACLE_TRANSCRIPT=dirs:<case name> and ORACLE_TRANSCRIPT_OUT=<file>
// to inspect the complete diagnostic transcript, including the debug notes.
package resolver

import (
	"bufio"
	"fmt"
	"hash/fnv"
	"os"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/cache"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/logger"
)

func directoryConfig(c *config.TSConfig, strict *config.TSAlwaysStrict) string {
	if c == nil {
		return "-"
	}
	text := fmt.Sprintf("%d,%d,%d,%d,%d,%d", c.ExperimentalDecorators, c.ImportsNotUsedAsValues,
		c.PreserveValueImports, c.Target, c.UseDefineForClassFields, c.VerbatimModuleSyntax)
	if strict != nil {
		text += fmt.Sprintf(":%s:%t:%x:%d:%d", strict.Name, strict.Value, strict.Source.KeyPath.Text,
			strict.Range.Loc.Start, strict.Range.Len)
	}
	return text
}

func oracleDirectories(out *bufio.Writer) {
	const (
		simple   = `{"compilerOptions":{"strict":true,"target":"es5","jsx":"react","jsxFactory":"h","jsxFragmentFactory":"x.Frag","jsxImportSource":"preact","experimentalDecorators":true}}`
		advanced = `{"compilerOptions":{"alwaysStrict":false,"target":"es2022","jsx":"react-jsxdev","verbatimModuleSyntax":true,"useDefineForClassFields":false,"preserveValueImports":true,"importsNotUsedAsValues":"error"}}`
		wild     = `{"compilerOptions":{"paths":{"lib/*":["${configDir}/missing/*","${configDir}/*"]}}}`
		bare     = `{"compilerOptions":{"paths":{"lib/*":["missing/*","*","./not-found/*"]}}}`
		pnp      = `{"packageRegistryData":[[null,[[null,{"packageLocation":"./","packageDependencies":[["cfg","1"]]}]]],["cfg",[["1",{"packageLocation":"./config/","packageDependencies":[]}]]]]}`
		file     = "/app/src/tsconfig.json"
		base     = "/app/src/base.json"
		pkg      = "/app/node_modules/cfg/"
	)

	for _, kind := range []fs.MockKind{fs.MockUnix, fs.MockWindows} {
		absolute := func(s string) string {
			if kind == fs.MockWindows && s != "" {
				return "C:" + strings.ReplaceAll(s, "/", "\\")
			}
			return s
		}
		emit := func(name, mode, raw, override string, files map[string]string, imports ...string) {
			cwd := absolute("/app/src")
			input := map[string]string{absolute("/app/src/file.ts"): ""}
			// A root key creates a MockFS directory with zero child entries.
			if name == "empty-root" {
				cwd = absolute("/")
				input = map[string]string{cwd: ""}
			}
			name = fmt.Sprintf("%s-%d", name, kind)
			for path, contents := range files {
				input[absolute(path)] = contents
			}
			paths := make([]string, 0, len(input))
			for path := range input {
				paths = append(paths, path)
			}
			sort.Strings(paths)
			var tree []string
			for _, path := range paths {
				tree = append(tree, fmt.Sprintf("%x:%x", path, input[path]))
			}
			if len(imports) == 0 {
				imports = []string{"./file"}
			}
			mock := fs.MockFS(input, kind, cwd)
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			log.Level = logger.LevelVerbose
			options := config.Options{
				ExtensionOrder: []string{".ts", ".js"}, TSConfigPath: absolute(override), TSConfigRaw: raw,
			}
			call := config.BuildCall
			if mode == "transform" {
				call = config.TransformCall
			}
			res := NewResolver(call, mock, log, cache.MakeCacheSet(), &options)

			var status strings.Builder
			j := options.JSX
			fmt.Fprintf(&status, "%s,%t,%t,%x,%x,%x", directoryConfig(&options.TS.Config, options.TSAlwaysStrict),
				j.AutomaticRuntime, j.Development, j.ImportSource, strings.Join(j.Factory.Parts, "."), strings.Join(j.Fragment.Parts, "."))
			var queries []string
			for _, path := range imports {
				queries = append(queries, oh(path))
				result, _ := res.Resolve(cwd, path, ast.ImportStmt)
				if result == nil {
					status.WriteString("|-")
					continue
				}
				jsx := result.TSConfigJSX
				source := "-"
				if jsx.JSXImportSource != nil {
					source = oh(*jsx.JSXImportSource)
				}
				fmt.Fprintf(&status, "|%x,%s,%d,%s,%x,%x", result.PathPair.Primary.Text, directoryConfig(result.TSConfig, result.TSAlwaysStrict),
					jsx.JSX, source, strings.Join(jsx.JSXFactory, "."), strings.Join(jsx.JSXFragmentFactory, "."))
			}
			transcript := oracleMessages(log.Done())
			if os.Getenv("ORACLE_TRANSCRIPT") == "dirs:"+name {
				if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(transcript), 0644); err != nil {
					panic(err)
				}
			}
			if len(transcript) > 700 {
				h := fnv.New64a()
				h.Write([]byte(transcript))
				transcript = fmt.Sprintf("#%016x", h.Sum64())
			}
			fmt.Fprintf(out, "directories\t%s\t%x\t%s\t%x\t%x\t%s\t%s\t%s\t%s\n", name, cwd, mode, raw, options.TSConfigPath,
				strings.Join(tree, ","), strings.Join(queries, ","), status.String(), transcript)
		}
		test := func(name string, files map[string]string, imports ...string) {
			emit(name, "build", "", "", files, imports...)
		}
		test("empty-root", nil)
		test("one-entry", nil, "./file", "./file", "./missing/foo/bar", "./missing/foo/bar")
		test("two-entries", map[string]string{file: simple})
		test("three-entries", map[string]string{file: simple, "/app/src/jsconfig.json": advanced})
		test("jsconfig", map[string]string{"/app/jsconfig.json": simple})
		test("invalid-json", map[string]string{file: "{", "/app/tsconfig.json": simple})
		test("invalid-utf8", map[string]string{file: "\xff"})
		test("relative", map[string]string{file: `{"extends":"./base"}`, base: simple})
		test("relative-json", map[string]string{file: `{"extends":"./base.json"}`, base: simple})
		test("extra-suffix", map[string]string{file: `{"extends":"./base.json"}`, base + ".json": simple})
		test("directory-and-file", map[string]string{file: `{"extends":"./base"}`, base: simple, "/app/src/base/tsconfig.json": advanced})
		test("file-wins", map[string]string{file: `{"extends":"./base"}`, base: simple, "/app/src/base": advanced})
		test("broken-wins", map[string]string{file: `{"extends":"./base"}`, base: simple, "/app/src/base": "{"})
		test("empty-extends", map[string]string{file: `{"extends":""}`})
		test("dot", map[string]string{file: `{"extends":"."}`})
		test("dot-slash", map[string]string{file: `{"extends":"./."}`})
		test("parent", map[string]string{file: `{"extends":".."}`, "/app/tsconfig.json": simple})
		test("cycle", map[string]string{file: `{"extends":"./base"}`, base: `{"extends":"./tsconfig","compilerOptions":{"target":"ES5"}}`})
		test("diamond", map[string]string{file: `{"extends":["./a","./b","./a"]}`, "/app/src/a.json": `{"extends":"./base"}`,
			"/app/src/b.json": `{"extends":["./base","./advanced"]}`, base: simple, "/app/src/advanced.json": advanced})
		test("missing", map[string]string{file: `{"extends":["./unknown","./base","./missing"]}`, base: simple})
		test("node", map[string]string{file: simple, pkg + "tsconfig.json": "{", pkg + "index.js": ""}, "cfg", "./file", "cfg/index.js", "cfg")
		test("nested-scope", map[string]string{"/app/package.json": `{"browser":{"./src/file.ts":"./other.ts"}}`, "/app/other.ts": "", "/app/tsconfig.json": simple, file: advanced}, "./file.ts", "../other.ts")
		test("inner-scope", map[string]string{"/app/package.json": `{"browser":{"./src/file.ts":"./other.ts"}}`, "/app/other.ts": "", "/app/src/package.json": `{"browser":{"./file.ts":"./local.ts"}}`, "/app/src/local.ts": ""}, "./file.ts")
		test("package", map[string]string{file: `{"extends":"cfg"}`, pkg + "tsconfig.json": simple})
		test("package-file", map[string]string{file: `{"extends":"cfg"}`, "/app/node_modules/cfg.json": simple})
		test("package-tsconfig", map[string]string{file: `{"extends":"cfg"}`, pkg + "package.json": `{"tsconfig":"config/custom"}`, pkg + "config/custom.json": simple})
		test("package-exports", map[string]string{file: `{"extends":"cfg"}`, pkg + "package.json": `{"tsconfig":"custom.json","exports":{"import":"./custom.json","require":"./require.json"}}`,
			pkg + "custom.json": simple, pkg + "require.json": advanced})
		test("package-star", map[string]string{file: `{"extends":"cfg/nested"}`, pkg + "package.json": `{"exports":{"./*":"./configs/*.json"}}`, pkg + "configs/nested.json": simple})
		test("package-fallback", map[string]string{file: `{"extends":"cfg"}`, pkg + "package.json": `{"exports":"./missing.json"}`, pkg + "tsconfig.json": advanced})
		test("package-blocked", map[string]string{file: `{"extends":"cfg"}`, pkg + "package.json": `{"exports":null}`})
		test("package-nested", map[string]string{file: `{"extends":"cfg"}`, pkg + "tsconfig.json": `{"extends":"missing"}`})
		test("package-scope", map[string]string{file: `{"extends":"@app/config/base"}`, "/app/node_modules/@app/config/base.json": simple})
		test("package-array", map[string]string{file: `{"extends":["cfg","./base","cfg"]}`, pkg + "tsconfig.json": advanced, base: simple})
		test("bare-path", map[string]string{file: bare}, "lib/file")
		test("config-dir", map[string]string{file: `{"extends":"../base"}`, "/app/base.json": wild}, "lib/file", "./file")
		test("inherit-bare", map[string]string{file: `{"extends":"./base","compilerOptions":{"baseUrl":"."}}`, base: bare}, "lib/file")
		test("inherit-mixed", map[string]string{file: `{"extends":["./base","./advanced"]}`, base: bare, "/app/src/advanced.json": advanced}, "lib/file", "./file")
		test("pnp", map[string]string{file: `{"extends":"cfg"}`, "/app/.pnp.data.json": pnp, "/app/config/package.json": `{"exports":"./base.json"}`, "/app/config/base.json": simple})
		test("pnp-missing", map[string]string{file: `{"extends":"cfg"}`, "/app/.pnp.data.json": pnp, "/app/config/package.json": `{"exports":"./missing.json"}`})
		test("pnp-file", map[string]string{file: `{"extends":"cfg/base"}`, "/app/.pnp.data.json": pnp, "/app/config/base.json": simple})
		test("pnp-broken", map[string]string{file: `{"extends":"cfg"}`, "/app/.pnp.data.json": "{", pkg + "tsconfig.json": simple})
		test("pnp-cached", map[string]string{"/app/src/child/tsconfig.json": `{"extends":"cfg"}`, "/app/src/child/file.js": "", "/app/.pnp.data.json": pnp, "/app/config/package.json": `{"exports":"./base.json"}`, "/app/config/base.json": simple}, "./child/file.js", "./child/file.js")
		for _, mode := range []string{"build", "transform"} {
			emit("raw-"+mode, mode, `{"extends":"./base"}`, "", map[string]string{base: simple, file: "{"})
			emit("path-"+mode, mode, simple, "/app/src/custom.json", map[string]string{base: simple, file: "{", "/app/src/custom.json": `{"extends":["./base","./second"]}`, "/app/src/second.json": advanced})
		}
		emit("override-missing", "build", "", "/app/src/not-found.json", map[string]string{file: simple})
		emit("override-error", "build", "", "/app/src/custom.json", map[string]string{"/app/src/custom.json": "{"})
		emit("raw-invalid", "build", "{", "", nil)
		emit("raw-bare", "build", bare, "", nil, "lib/file")
		emit("raw-override", "build", advanced, "", map[string]string{pkg + "index.js": "", file: "{"}, "cfg/index.js", "./file")
	}
}
