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

// Write each MockFS once and resolve each import with a fresh cache so the
// verbose transcript is independent of the order in which the cases run.
func oracleFiles(out *bufio.Writer) {
	var tree map[string]string
	setTree := func(files map[string]string) {
		tree = files
		names := make([]string, 0, len(files))
		for name := range files {
			names = append(names, name)
		}
		sort.Strings(names)
		fmt.Fprint(out, "files-tree")
		for _, name := range names {
			fmt.Fprintf(out, "\t%x=%x", name, files[name])
		}
		fmt.Fprintln(out)
	}

	order := []string{".tsx", ".ts", ".jsx", ".js", ".css", ".json"}
	count := 0
	emit := func(path string, kind ast.ImportKind, platform config.Platform, exts, fields []string) {
		count++
		opts := config.Options{
			Platform: platform, MainFields: fields, ExtensionOrder: exts,
			ExtensionToLoader: map[string]config.Loader{
				".tsx": config.LoaderTSX, ".ts": config.LoaderTS, ".js": config.LoaderJS,
				".jsx": config.LoaderJSX, ".css": config.LoaderCSS, ".json": config.LoaderJSON,
				".module.css": config.LoaderLocalCSS,
			},
		}
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		log.Level = logger.LevelVerbose
		caches := cache.MakeCacheSet()
		resolver := NewResolver(config.BuildCall, fs.MockFS(tree, fs.MockUnix, "/app"), log, caches, &opts)
		result, meta := resolver.Resolve("/app", path, kind)
		fieldList := strings.Join(fields, ",")
		if fields == nil {
			fieldList = "~"
		}
		describe := func(p logger.Path) string {
			return fmt.Sprintf("%x,%s,%x,%d", p.Text, p.Namespace, p.IgnoredSuffix, p.Flags)
		}
		pair := "-"
		if result != nil {
			pair = describe(result.PathPair.Primary) + "|" + describe(result.PathPair.Secondary)
			if d := result.DifferentCase; d != nil {
				pair += fmt.Sprintf("|%x,%x,%x", d.Dir, d.Query, d.Actual)
			}
		}
		messages := append(log.Done(), logger.Msg{Kind: logger.Error, Notes: meta.notes})
		transcript := oracleMessages(messages)
		// ORACLE_TRANSCRIPT=files:N ORACLE_TRANSCRIPT_OUT=<file> prints all
		// serialized message fields for a given files-case number.
		if os.Getenv("ORACLE_TRANSCRIPT") == fmt.Sprintf("files:%d", count) {
			if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(transcript), 0644); err != nil {
				panic(err)
			}
		}
		hash := fnv.New64a()
		hash.Write([]byte(transcript))
		fmt.Fprintf(out, "files-case\t%d\t%x\t%d\t%d\t%s\t%s\t%s\t%x\n", count, path, kind, platform, strings.Join(exts, ","), fieldList, pair, hash.Sum64())
	}

	files := map[string]string{}
	for _, name := range []string{
		"a.ts", "a.tsx", "a.js", "a.jsx", "a.css", "a.module.css", "a.other", "a.json",
		"both.ts", "both.tsx", "only.tsx", "m.mts", "c.cts", "double.js.ts", "double.ts",
		"raw", "raw.ts", "name.JS", "\xff.ts", "dir.js", "dir/index.js", "dir/index.css", "dir/index.tsx",
		"entry/index.JS", "entry/other.js", "json.json", "node_modules/pkg/x.js", "node_modules/pkg/x.ts",
		"node_modules/pkg/index.js", "node_modules/pkg/index.ts", "node_modules/pkg/index.css",
		"node_modules/ts/index.ts", "node_modules/ts/index.css",
	} {
		files["/app/"+name] = ""
	}
	setTree(files)
	for _, path := range []string{"./a", "./a.js", "./both.js", "./both.jsx", "./only.js", "./m.mjs", "./c.cjs",
		"./double.js", "./raw", "./name", "./\xff.js", "./dir", "./dir/", "./dir/.", "./dir/../dir",
		"./entry", "./json", "./missing", "pkg", "pkg/x", "ts", "a", "./a?test", "./missing/no.js"} {
		for _, kind := range []ast.ImportKind{ast.ImportStmt, ast.ImportAt, ast.ImportComposesFrom, ast.ImportURL} {
			for _, exts := range [][]string{order, {".ts", ".js", ".tsx", ".module.css", ".css"}, {".ts", ".other", ".css"}, nil} {
				emit(path, kind, config.PlatformBrowser, exts, nil)
			}
		}
	}

	files = map[string]string{}
	for name, manifest := range map[string]string{
		"dual":      `{"module":"es","main":"cjs","custom":"alt"}`,
		"implicit":  `{"module":"es"}`,
		"both":      `{"browser":"web","module":"es","main":"cjs"}`,
		"broken":    `{"module":"missing","main":"cjs"}`,
		"nomain":    `{"module":"es","main":"missing"}`,
		"nested":    `{"main":"./sub"}`,
		"field":     `{"main":"./cjs","browser":{"./cjs.js":"./alt.js"}}`,
		"fieldoff":  `{"main":"./cjs","browser":{"./cjs.js":false}}`,
		"indexoff":  `{"browser":{"./index.js":false}}`,
		"indexfile": `{"browser":{"./index.js":"./alt.js"}}`,
		"indexdir":  `{"browser":{"./index.js":"./sub"}}`,
		"indexmiss": `{"browser":{"./index.js":"./missing"}}`,
	} {
		dir := "/app/node_modules/" + name + "/"
		files[dir+"package.json"] = manifest
		for _, file := range []string{"es.js", "cjs.js", "alt.js", "web.js", "sub/index.JS"} {
			files[dir+file] = ""
		}
		if name == "implicit" || name == "nomain" || strings.HasPrefix(name, "index") {
			files[dir+"index.js"] = ""
		}
	}
	setTree(files)
	for _, path := range []string{"dual", "dual?q", "implicit", "both", "broken", "nomain", "nested", "field", "fieldoff", "indexoff", "indexfile", "indexdir", "indexmiss"} {
		for _, kind := range []ast.ImportKind{ast.ImportStmt, ast.ImportRequire, ast.ImportRequireResolve} {
			for _, platform := range []config.Platform{config.PlatformBrowser, config.PlatformNode, config.PlatformNeutral} {
				emit(path, kind, platform, order, nil)
			}
		}
	}
	for _, path := range []string{"dual", "implicit", "both", "broken"} {
		for _, fields := range [][]string{{}, {"custom", "main"}, {"module", "main"}, {"never", "absent"}} {
			emit(path, ast.ImportRequire, config.PlatformBrowser, order, fields)
		}
	}

	setTree(map[string]string{
		"/app/tsconfig.json": `{"compilerOptions":{"baseUrl":"./src","paths":{
            "short":["d.ts"],"equal":[".d.ts","ok"],"over":["x.D.TS","ok"],"exact":["missing"],
            "abs":["/lib/file.js"],"/absolute/*":["/lib/*"],"f/*":["*.D.TS","*"],"a*":["one"],
            "ab*":["two"],"ab*z":["three"],"ab*yz":["four"],"ab*xxyz":["five"],"abc*":["six"],
            "w*":["file*"],"*":["fallback"]
        }}}`,
		"/app/src/d.ts": "", "/app/src/.d.ts": "", "/app/src/x.D.TS": "", "/app/src/x.ts": "", "/app/src/ok.ts": "",
		"/app/src/one.ts": "", "/app/src/two.ts": "", "/app/src/three.ts": "", "/app/src/four.ts": "",
		"/app/src/five.ts": "", "/app/src/six.ts": "", "/app/src/fallback.ts": "",
		"/app/src/file.js": "", "/app/src/filex.js": "", "/lib/file.ts": "",
	})
	for _, path := range []string{"short", "equal", "over", "exact", "abs", "/absolute/file", "f/x", "a", "ab", "abz", "abyz", "abxyz", "abxxyz", "abcxxyz", "w", "wx", "other"} {
		emit(path, ast.ImportStmt, config.PlatformBrowser, order, nil)
	}
}
