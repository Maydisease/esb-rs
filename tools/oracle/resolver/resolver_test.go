package resolver

import (
	"archive/zip"
	"bufio"
	"bytes"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"unicode/utf8"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/cache"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/logger"
)

func oracleResolver(out *bufio.Writer) {
	for _, cwd := range []string{"/home/app", "C:\\home\\app"} {
		kind := fs.MockUnix
		if cwd[0] == 'C' {
			kind = fs.MockWindows
		}
		f := fs.MockFS(nil, kind, cwd)
		for _, path := range []string{
			"", ".", "..", "...", "./", "../", ".\\x", "..\\x", "/x", "//", "pkg", "@s/pkg", "/home/app",
			"/home/app/a.js", "C:\\home\\app\\a.js", "D:\\x", "a\\b", "🦀/a", "a\x00b",
		} {
			for _, ns := range []string{"", "file", "dataurl"} {
				for _, disabled := range []bool{false, true} {
					p := logger.Path{Text: path, Namespace: ns, IgnoredSuffix: "?q#i"}
					if disabled {
						p.Flags = logger.PathDisabled
						p.ImportAttributes = logger.EncodeImportAttributes(map[string]string{"type": "json", "mode": "test"})
					}
					pp := MakePrettyPaths(f, p)
					fmt.Fprintf(out, "pretty\t%x\t%x\t%s\t%t\t%t\t%x\t%x\n", cwd, path, ns, disabled, IsPackagePath(path), pp.Abs, pp.Rel)
				}
			}
		}
	}
	oracleCore(out)
	oracleSymlinks(out)
	oracleVirtualZip(out)
}

// Compare both paths and all source metadata. tsconfig overrides and option
// mutations are also checked separately by oracleDirectories.
func coreResult(f fs.FS, r *ResolveResult) string {
	if r == nil {
		return "-"
	}
	var s strings.Builder
	p := r.PathPair
	fmt.Fprintf(&s, "%t,%t", p.IsExternal, r.PluginData != nil)
	for _, path := range []logger.Path{p.Primary, p.Secondary} {
		fmt.Fprintf(&s, "|%x,%s,%x,%d,%d", path.Text, path.Namespace, path.IgnoredSuffix, path.Flags, len(path.ImportAttributes.DecodeIntoArray()))
		if utf8.ValidString(path.Text) {
			pp := MakePrettyPaths(f, path)
			fmt.Fprintf(&s, ",%x,%x", pp.Abs, pp.Rel)
		}
	}
	if d := r.DifferentCase; d != nil {
		fmt.Fprintf(&s, "|C%x,%x,%x", d.Dir, d.Query, d.Actual)
	}
	location := func(source *logger.Source, span logger.Range) {
		fmt.Fprintf(&s, ",%d,%d", span.Loc.Start, span.Len)
		if source != nil {
			fmt.Fprintf(&s, ",%x,%x,%x,%x,%x", source.KeyPath.Text, source.KeyPath.Namespace, source.PrettyPaths.Abs, source.PrettyPaths.Rel, source.Contents)
		}
	}
	if a := r.PrimarySideEffectsData; a != nil {
		fmt.Fprintf(&s, "|S%t,%x", a.IsSideEffectsArrayInJSON, a.PluginName)
		location(a.Source, a.Range)
	}
	fmt.Fprintf(&s, "|M%d", r.ModuleTypeData.Type)
	location(r.ModuleTypeData.Source, r.ModuleTypeData.Range)
	if t := r.TSConfig; t != nil {
		fmt.Fprintf(&s, "|T%d,%d,%d,%d,%d,%d", t.ExperimentalDecorators, t.ImportsNotUsedAsValues, t.PreserveValueImports, t.Target, t.UseDefineForClassFields, t.VerbatimModuleSyntax)
	}
	jsx := r.TSConfigJSX
	fmt.Fprintf(&s, "|J%d,%x,%x", jsx.JSX, strings.Join(jsx.JSXFactory, "."), strings.Join(jsx.JSXFragmentFactory, "."))
	if jsx.JSXImportSource != nil {
		fmt.Fprintf(&s, ",%x", *jsx.JSXImportSource)
	}
	if a := r.TSAlwaysStrict; a != nil {
		fmt.Fprintf(&s, "|A%t,%x", a.Value, a.Name)
		location(&a.Source, a.Range)
	}
	return s.String()
}

// A script shares one resolver across operations, including repeated misses.
// ORACLE_TRANSCRIPT=core:N ORACLE_TRANSCRIPT_OUT=/tmp/expected retrieves a
// complete transcript for the Nth operation, counting all scripts from 1.
func oracleCore(out *bufio.Writer) {
	tree := map[string]string{
		"/p/package.json":                   `{"type":"module","sideEffects":["./src/keep.js","*.css","./src/**/live*.js"],"browser":{"./src/hide.js":false,"./src/old.js":"./src/keep.js","./src/miss.js":"./missing.js","disabled":false,"dual":false,"swap":"./src/keep.js","redirect":"pkg"}}`,
		"/p/tsconfig.json":                  `{"compilerOptions":{"target":"ES2020","jsx":"react-jsxdev","jsxFactory":"h.x","jsxFragmentFactory":"h.F","jsxImportSource":"preact","strict":true,"verbatimModuleSyntax":true}}`,
		"/p/src/node_modules/near/index.js": "",
		"/p/node_modules/pkg/package.json":  `{"type":"commonjs","sideEffects":false,"module":"m.js","main":"c.js"}`,
		"/p/node_modules/dual/package.json": `{"module":"m.js","main":"c.js"}`,
		"/p/src/sub/package.json":           `{"sideEffects":false,"type":"commonjs"}`,
		"/p/src/sub/c.js":                   "",
	}
	for _, name := range []string{
		"src/keep.js", "src/zero.js", "src/hide.js", "src/miss.js", "src/Case.js", "src/a.css",
		"src/index.js", "src/a.ts", "src/a.js", "src/.hidden.js", "src/\xff.js", "src/δ.js",
		"src/deep/live1.js", "src/deep/deeper/live-2.js", "src/deep/deeper/dead.js", "src/deep/file.css",
		"src/deep/.x.js", "src/deep/[a]+(x).js", "src/deep/a$.js", "src/deep/c^{}.js", "src/deep/a|b.js",
		"src/deep/ñ.js", "src/deep/literal*.js", "node_modules/pkg/m.js", "node_modules/pkg/c.js",
		"node_modules/dual/m.js", "node_modules/dual/c.js", "node_modules/pkg/sub.js", "index.js", "x", "xy",
		"src/post.js", "src/z.txt",
	} {
		tree["/p/"+name] = ""
	}
	count := 0
	tree["/p/bad/config.json"] = `{"extends":"./missing"}`
	for _, style := range []fs.MockKind{fs.MockUnix, fs.MockWindows} {
		osPath := func(s string) string {
			if style == fs.MockWindows {
				return "C:" + strings.ReplaceAll(s, "/", "\\")
			}
			return s
		}
		cwd := osPath("/p")
		src := osPath("/p/src")
		files := map[string]string{}
		var keys []string
		for k, v := range tree {
			key := osPath(k)
			files[key] = v
			keys = append(keys, key)
		}
		sort.Strings(keys)
		fmt.Fprintf(out, "core-tree\t%x", cwd)
		for _, k := range keys {
			fmt.Fprintf(out, "\t%x=%x", k, files[k])
		}
		fmt.Fprintln(out)
		for _, profile := range []string{"plain", "alias", "external", "debug", "info", "none", "ts-debug", "huge"} {
			f := fs.MockFS(files, style, cwd)
			options := config.Options{ExtensionOrder: []string{".ts", ".js", ".css", ".json"}, ExtensionToLoader: map[string]config.Loader{".ts": config.LoaderTS, ".js": config.LoaderJS, ".css": config.LoaderCSS, ".json": config.LoaderJSON}}
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			log.Level = logger.LevelVerbose
			switch profile {
			case "alias":
				options.PackageAliases = map[string]string{"": "", "a": "pkg", "ab": "./x", "a/sub": "./src/keep.js", "a/sub/z": "./xy", "remote": "https://example.org", "home": "./src", "sub": "./src/sub"}
			case "external":
				options.ExternalSettings.PreResolve = config.ExternalMatchers{Exact: map[string]bool{"exact": false, "./keep.js": true}, Patterns: []config.WildcardPattern{{Prefix: "ab", Suffix: "bc"}, {Prefix: "x", Suffix: "y"}, {Prefix: "./deep/", Suffix: ".js"}}}
				options.ExternalSettings.PostResolve = config.ExternalMatchers{Exact: map[string]bool{osPath("/p/src/absent"): true}, Patterns: []config.WildcardPattern{{Prefix: src, Suffix: "post.js"}, {Prefix: cwd, Suffix: "m.js"}}}
			case "none":
				log.Level = logger.LevelNone
			case "ts-debug":
				log.Level = logger.LevelDebug
				options.TSConfigPath = osPath("/p/bad/config.json")
			case "huge":
				log.Level = logger.LevelInfo
			case "debug":
				log.Level = logger.LevelDebug
			case "info":
				log.Level = logger.LevelInfo
			}
			res := NewResolver(config.BuildCall, f, log, cache.MakeCacheSet(), &options)
			fmt.Fprintln(out, "core-script\t"+profile)
			previous := 0
			emit := func(op, dir, spec string, kind ast.ImportKind) {
				count++
				var text string
				var meta DebugMeta
				var warning *logger.Msg
				switch op {
				case "glob", "empty", "literal":
					pattern := helpers.ParseGlobPattern(spec)
					if op == "empty" {
						pattern = nil
					}
					if op == "literal" {
						pattern = []helpers.GlobPart{{Prefix: spec}}
					}
					var results map[string]ResolveResult
					results, warning = res.ResolveGlob(dir, pattern, kind, spec)
					if results == nil {
						text = "-"
					} else {
						var paths []string
						for p := range results {
							paths = append(paths, p)
						}
						sort.Strings(paths)
						text = "glob"
						for _, p := range paths {
							v := results[p]
							text += fmt.Sprintf("\n%x=%s", p, coreResult(f, &v))
						}
					}
				default:
					var result *ResolveResult
					if op == "probe" {
						result, meta = res.ProbeResolvePackageAsRelative(dir, spec, kind)
					} else {
						result, meta = res.Resolve(dir, spec, kind)
					}
					text = coreResult(f, result)
				}
				msgs := log.Peek()
				added := msgs[previous:]
				previous = len(msgs)
				if warning != nil {
					added = append(added, *warning)
				}
				text += fmt.Sprintf("\n%x,%x,%x,%d\n%s\n%s", meta.ModifiedImportPath, meta.suggestionText, meta.suggestionMessage, meta.suggestionRange, oracleMessages([]logger.Msg{{Notes: meta.notes}}), oracleMessages(added))
				if os.Getenv("ORACLE_TRANSCRIPT") == fmt.Sprintf("core:%d", count) {
					if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(text), 0644); err != nil {
						panic(err)
					}
				}
				digest := fnv.New64a()
				digest.Write([]byte(text))
				fmt.Fprintf(out, "core\t%d\t%s\t%x\t%x\t%d\t%016x\n", count, op, dir, spec, kind, digest.Sum64())
			}
			switch profile {
			case "alias":
				for _, s := range []string{
					"a", "a/", "a//", "a/sub", "a/sub/", "a/sub/z", "a/sub/zz", "a/sub/z/", "a/su", "a/sup", "aa", "ab",
					"abc", "home/keep", "sub/c", "remote/x", "./a", "pkg", "a/\xff",
				} {
					emit("resolve", src, s, ast.ImportStmt)
				}
				emit("resolve", "", "a", ast.ImportRequire)
			case "external":
				for _, s := range []string{
					"exact", "xy", "x", "xzy", "abc", "abbc", "abxbc", "ab", "./absent", "./post", "./post.js",
					"./keep.js", "pkg", "./deep/live1.js",
				} {
					for _, k := range []ast.ImportKind{ast.ImportStmt, ast.ImportEntryPoint} {
						emit("resolve", src, s, k)
					}
				}
				emit("glob", src, "./**/*.js", ast.ImportDynamic)
			case "huge":
				emit("resolve", src, "./"+strings.Repeat("q", 8192), ast.ImportStmt)
				emit("resolve", src, "./keep.js?"+strings.Repeat("x", 8192), ast.ImportStmt)
			case "debug", "info", "none", "ts-debug":
				for _, s := range []string{"./keep", "./nope", "./sub/none", "pkg", "http://test", "*"} {
					emit("resolve", src, s, ast.ImportStmt)
				}
				emit("glob", src, "./a*", ast.ImportDynamic)
				emit("glob", src, "bad*", ast.ImportDynamic)
			default:
				for _, s := range []string{
					"", "./keep.js", "./zero.js", "./Case.js", "./case.js", "./case.js?query", "./case.js#hash", "./a",
					"./a.css", "./a.js", "./sub/c.js", "./deep/live1", "./deep/deeper/live-2", "./deep/deeper/dead",
					"./deep/file.css", "./old.js", "./hide.js", "./miss.js", "disabled", "dual", "swap", "redirect",
					"pkg", "pkg?a#b", "pkg#", "pkg?", "pkg/sub", "./\xff.js", "./δ.js", "./z.txt", "./missing",
					"./missing", "./none/a", "./none/a", "?", "#", "?#", "?a", "#a", "x?", "xy?", "./?", "./keep.js?x#y",
					"./keep.js#x?y", "data:,", "data:text/javascript,a", "data:text/css,body{}",
					"data:application/json,1", "data:image/png;base64,", "data:broken", "http://", "https://", "//", "/",
					"./*", "a*b", "*", "near", "../x", "..", ".",
				} {
					emit("resolve", src, s, ast.ImportStmt)
				}
				for _, s := range []string{"./a", "a", "keep.js", "pkg", "#foo", "//foo", "https://example.org/a", "data:image/png,1"} {
					for _, k := range []ast.ImportKind{ast.ImportAt, ast.ImportURL, ast.ImportComposesFrom} {
						emit("resolve", src, s, k)
					}
				}
				for _, s := range []string{"a", "./a", "./a.css", "data:text/css,hi", "http://host"} {
					emit("resolve", "", s, ast.ImportStmt)
				}
				emit("resolve", osPath("/p/none"), "pkg", ast.ImportStmt)
				for _, s := range []string{
					"keep", "Case.js", "case.js", "missing", "sub", "pkg", "a", "deep/live1", "../node_modules/pkg",
					"../node_modules/dual",
				} {
					emit("probe", src, s, ast.ImportStmt)
				}
				for _, s := range []string{osPath("/p/src/keep"), osPath("/p/src/hide.js"), osPath("/p/src/missing"), osPath("/p/src/Case.js") + "?x", "/p/src/keep.js", "C:/p/src/a.js"} {
					emit("abs", cwd, s, ast.ImportEntryPoint)
				}
				for _, s := range []string{"", "*", "*.js", "./", "./*", "./**", "./***", "./**/", "./**/*.js", "./**/*.css", "./**/**/live*.js", "./deep/*.js", "./deep/**/live*", "./a*", "./*.*", "./a.js", "./no*", "./missing/*.js", "./sub/../*.js", "../*.js", "../node_modules/**/*.js", "./deep/[a]+(x)*", "./deep/a$*", "./deep/c^{}*", "./deep/a|b*", "./deep/ñ*", "./δ*", "./deep/*/*", "./**\\*.js", ".\\*.js", "..\\*.js", "deep/*.js", "/p/src/*.js", osPath("/p/src") + "/*.js"} {
					for _, k := range []ast.ImportKind{ast.ImportDynamic, ast.ImportEntryPoint} {
						emit("glob", src, s, k)
					}
				}
				emit("empty", src, "", ast.ImportStmt)
				emit("literal", src, "./deep/literal*.js", ast.ImportStmt)
				emit("literal", src, "./deep/*/a.js", ast.ImportStmt)
			}
		}
	}
}

// RealFS is required for symlinks. Relativize the paths so the temporary
// directory name isn't part of the golden data.
func oracleSymlinks(out *bufio.Writer) {
	if runtime.GOOS == "windows" {
		return
	}
	check := func(err error) {
		if err != nil {
			panic(err)
		}
	}
	root, err := os.MkdirTemp("", "resolver-links-*")
	check(err)
	defer os.RemoveAll(root)
	root, err = filepath.EvalSymlinks(root)
	check(err)
	check(os.MkdirAll(root+"/real/dir", 0755))
	check(os.WriteFile(root+"/real/dir/a.js", nil, 0644))
	check(os.WriteFile(root+"/real/package.json", []byte(`{"type":"module","sideEffects":false}`), 0644))
	check(os.WriteFile(root+"/package.json", []byte(`{"type":"commonjs"}`), 0644))
	check(os.Symlink("real", root+"/link"))
	check(os.Symlink("real/dir/a.js", root+"/file.js"))
	check(os.Symlink("../..", root+"/real/dir/loop"))
	check(os.Symlink("missing", root+"/broken.js"))
	for _, preserve := range []bool{false, true} {
		f, err := fs.RealFS(fs.RealFSOptions{AbsWorkingDir: root})
		check(err)
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		opts := config.Options{PreserveSymlinks: preserve, ExtensionOrder: []string{".js"}}
		res := NewResolver(config.BuildCall, f, log, cache.MakeCacheSet(), &opts)
		describe := func(r *ResolveResult) string {
			if r == nil {
				return "-"
			}
			return fmt.Sprintf("%s,%d,%t", MakePrettyPaths(f, r.PathPair.Primary).Rel, r.ModuleTypeData.Type, r.PrimarySideEffectsData != nil)
		}
		for _, spec := range []string{"./file", "./link/dir/a", "./real/dir/a", "./broken.js", "./**/*.js"} {
			var text string
			if strings.Contains(spec, "*") {
				matches, _ := res.ResolveGlob(root, helpers.ParseGlobPattern(spec), ast.ImportDynamic, spec)
				var entries []string
				for k, v := range matches {
					entries = append(entries, k+"="+describe(&v))
				}
				sort.Strings(entries)
				text = strings.Join(entries, "|")
			} else {
				r, _ := res.Resolve(root, spec, ast.ImportStmt)
				text = describe(r)
			}
			fmt.Fprintf(out, "real-links\tunix\t%t\t%s\t%s\n", preserve, spec, text)
		}
		if msgs := log.Done(); len(msgs) != 0 {
			panic(oracleMessages(msgs))
		}
	}
}

// Exercise a real Yarn virtual path, preserving the virtual name in the
// resolution result while reading the package and its files from the zip.
func oracleVirtualZip(out *bufio.Writer) {
	if runtime.GOOS == "windows" {
		return
	}
	check := func(err error) {
		if err != nil {
			panic(err)
		}
	}
	root, err := os.MkdirTemp("", "resolver-pnp-*")
	check(err)
	defer os.RemoveAll(root)
	root, err = filepath.EvalSymlinks(root)
	check(err)
	const manifest = `{"packageRegistryData":[[null,[[null,{"packageLocation":"./","packageDependencies":[["dep","1"]]}]]],["dep",[["1",{"packageLocation":"./.yarn/__virtual__/dep-virtual-42/0/cache/dep.zip/node_modules/dep/","packageDependencies":[]}]]]]}`
	var buf bytes.Buffer
	archive := zip.NewWriter(&buf)
	for _, pair := range [][2]string{
		{"package.json", `{"exports":{".":"./index.js","./sub":"./sub.js"},"type":"module","sideEffects":false}`},
		{"index.js", "export default 42"},
		{"sub.ts", "export const answer = 42"},
	} {
		w, err := archive.CreateHeader(&zip.FileHeader{Name: "node_modules/dep/" + pair[0], Method: zip.Store})
		check(err)
		_, err = w.Write([]byte(pair[1]))
		check(err)
	}
	check(archive.Close())
	check(os.MkdirAll(root+"/.yarn/cache", 0755))
	check(os.MkdirAll(root+"/.yarn/__virtual__/dep-virtual-42", 0755))
	check(os.WriteFile(root+"/.yarn/cache/dep.zip", buf.Bytes(), 0644))
	check(os.WriteFile(root+"/.pnp.data.json", []byte(manifest), 0644))
	f, err := fs.RealFS(fs.RealFSOptions{AbsWorkingDir: root})
	check(err)
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	res := NewResolver(config.BuildCall, f, log, cache.MakeCacheSet(), &config.Options{})
	fmt.Fprintf(out, "pnp-zip\tunix\t%x\t%x\n", manifest, buf.Bytes())
	for _, s := range []string{"dep", "dep/sub", "dep"} {
		r, _ := res.Resolve(root, s, ast.ImportStmt)
		if r == nil {
			panic("failed to resolve " + s)
		}
		p := r.PathPair.Primary
		data, err, _ := f.ReadFile(p.Text)
		check(err)
		fmt.Fprintf(out, "pnp-zip-result\t%s\t%s\t%d\t%t\t%x\n", s, MakePrettyPaths(f, p).Rel, r.ModuleTypeData.Type, r.PrimarySideEffectsData != nil, data)
	}
	if msgs := log.Done(); len(msgs) != 0 {
		panic(oracleMessages(msgs))
	}
}
