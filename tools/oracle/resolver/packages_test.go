package resolver

import (
	"bufio"
	"fmt"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/cache"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/logger"
)

// Record the whole filesystem once. Keep maps on separate lines because
// diagnostics include the original source line and byte offsets.
func oraclePackages(out *bufio.Writer) {
	files := map[string]string{
		"/app/src/main.js": "",
		"/app/package.json": `{
  "name":"self",
  "exports":{"./item":"./src/main.js"},
  "imports":{
    "#local":"./src/main.js",
    "#dep":"@scope/dep",
    "#builtin":"node:fs",
    "#missing":"does-not-exist",
    "#recursive":"#local",
    "#bad":"./../bad",
    "#external":"shadow/private",
    "#by-kind":{"import":"./src/main.js","require":"./cjs.js","default":"./default.js"}
  }
}`,
		"/app/cjs.js":     "",
		"/app/default.js": "",
		"/app/node_modules/@scope/dep/package.json": `{
  "exports":{
    ".":{"import":"./esm.js","require":"./cjs.js","default":"./fallback.js"},
    "./platform":{"custom":"./user.js","node":"./node.js","browser":"./browser.js","default":"./fallback.js"},
    "./style":{"style":"./style.css","default":"./esm.js"},
    "./types":{"types":"./types.d.ts","custom":"./user.js","development":"./development.js"},
    "./import":{"import":"./esm.js"},
    "./require":{"require":"./cjs.js"},
    "./cond":{"types":"./types.d.ts","require":"./cjs.js","x":"./x.js","y":"./y.js"},
    "./odd":{"\ud800":"./a"},
    "./private":null,
    "./bad":"bad",
    "./escape":"./../outside.js",
    "./empty":false,
    "./invalid":"./%2f.js",
    "./invalid-url":"./%gg.js",
    "./unknown":"./missing.js",
    "./nowhere":"./none/missing.js",
    "./dir":"./dir",
    "./alias":"./internal.js",
    "./lib/*":"./src/*",
    "./assets/":"./public/",
    "./mapped/*":"./mapped/*.js"
  }
}`,
		"/app/node_modules/@scope/dep/dir/index.js":        "",
		"/app/node_modules/@scope/dep/public/logo.js":      "",
		"/app/node_modules/@scope/dep/public/dir/index.js": "",
		"/app/node_modules/@scope/dep/mapped/abc.js":       "",
		"/app/node_modules/@scope/dep/src/dir/index.js":    "",
		"/app/node_modules/@scope/dep/src/dir/index.css":   "",
		"/app/node_modules/@scope/dep/src/sub/other":       "",
		"/app/node_modules/@scope/dep/src/Camel.js":        "",
		"/app/node_modules/@scope/dep/src/rewrite.ts":      "",
		"/app/node_modules/@scope/dep/src/rewrite.tsx":     "",
		"/app/node_modules/@scope/dep/src/jsx.tsx":         "",
		"/app/node_modules/@scope/dep/src/esm.mts":         "",
		"/app/node_modules/@scope/dep/src/cjs.cts":         "",
		"/app/node_modules/@scope/dep/src/component.js":    "",
		"/app/node_modules/@scope/dep/src/component.css":   "",
		"/app/node_modules/@scope/dep/src/é.js":            "",
		"/app/node_modules/@scope/dep/src/\xff.js":         "",
		"/app/node_modules/shadow/package.json":            `{"exports":{".":"./main.js"}}`,
		"/node_modules/shadow/private.js":                  "",
		"/app/node_modules/mixed/package.json":             `{"exports":{".":"./index.js","require":"./a"}}`,
		"/app/node_modules/invalid/package.json":           `{"exports":true}`,
		"/app/node_modules/invalid/package-other.json":     "",
		"/app/node_modules/.hidden/index.js":               "",
		"/app/node_modules/b%ad/index.js":                  "",
		"/app/node_modules/fs/index.js":                    "",
		"/app/node_modules/fallback/index.js":              "",
		"/global/fallback/index.js":                        "",
		"/global/from-global/index.js":                     "",
		"/app/node_modules/web/package.json":               `{"browser":{"./a":false,"./b":"./c.js","./d":"./bogus"}}`,
		"/app/node_modules/web/c.js":                       "",
		"/app/node_modules/web/d.js":                       "",
	}
	for _, base := range []string{"esm.js", "cjs.js", "fallback.js", "user.js", "node.js", "browser.js", "internal.js", "style.css"} {
		files["/app/node_modules/@scope/dep/"+base] = ""
	}
	keys := make([]string, 0, len(files))
	for k := range files {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		fmt.Fprintf(out, "pkgtree\t%x\t%s\n", k, trailingHex(files[k]))
	}

	oldAPI := logger.API
	defer func() { logger.API = oldAPI }()
	run := func(profile string, kind ast.ImportKind, specifiers ...string) {
		for _, spec := range specifiers {
			options := config.Options{
				ExtensionOrder:    []string{".ts", ".tsx", ".js", ".css"},
				ExtensionToLoader: map[string]config.Loader{".ts": config.LoaderTS, ".tsx": config.LoaderTSX, ".js": config.LoaderJS, ".css": config.LoaderCSS},
				AbsNodePaths:      []string{"/global"},
			}
			logger.API = logger.GoAPI
			switch profile {
			case "node", "old-esm", "old-require", "converted", "node-verbose":
				options.Platform = config.PlatformNode
				if profile == "old-esm" {
					options.OutputFormat = config.FormatESModule
					options.UnsupportedJSFeatures = compat.NodeColonPrefixImport
				}
				if profile == "old-require" || profile == "converted" {
					options.UnsupportedJSFeatures = compat.NodeColonPrefixRequire
				}
				if profile == "converted" {
					options.OutputFormat = config.FormatCommonJS
				}
			case "neutral":
				options.Platform = config.PlatformNeutral
			case "external":
				options.ExternalPackages = true
			case "custom":
				options.Conditions = []string{"style", "custom"}
			case "abs":
				options.LogPathStyle = logger.AbsPath
			case "cli":
				logger.API = logger.CLIAPI
			case "js":
				logger.API = logger.JSAPI
			}
			f := fs.MockFS(files, fs.MockUnix, "/app")
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			if strings.HasSuffix(profile, "-verbose") {
				log.Level = logger.LevelVerbose
			}
			r := NewResolver(config.BuildCall, f, log, cache.MakeCacheSet(), &options)
			res, meta := r.Resolve("/app/src", spec, kind)
			var result strings.Builder
			if res == nil {
				result.WriteString("-")
				src := &logger.Source{
					PrettyPaths: logger.PrettyPaths{Abs: "/app/src/main.js", Rel: "src/main.js"},
					Contents:    "// π\nimport \"" + spec + "\"",
				}
				if profile == "no-source" {
					src = nil
				}
				meta.LogErrorMsg(log, src, logger.Range{Loc: logger.Loc{Start: 13}, Len: int32(len(spec) + 2)}, "resolve failed", "replace", []logger.MsgData{{Text: "caller note"}})
			} else {
				p := res.PathPair
				fmt.Fprintf(&result, "%x,%s,%d,%x,%x,%t,%t", p.Primary.Text, p.Primary.Namespace, p.Primary.Flags, p.Primary.IgnoredSuffix, p.Secondary.Text, p.IsExternal, res.PrimarySideEffectsData != nil)
				if diff := res.DifferentCase; diff != nil {
					fmt.Fprintf(&result, ",%x,%x,%x", diff.Dir, diff.Query, diff.Actual)
				}
			}
			fmt.Fprintf(out, "pkgresolve\t%s\t%d\t%x\t%s\t%s\n", profile, kind, spec, result.String(), oracleMessages(log.Done()))
		}
	}
	run("browser", ast.ImportStmt, "#", "#none", "#local", "#dep", "#builtin", "#missing", "#recursive", "#bad", "#external", "#by-kind",
		"self/item", "self/missing", "shadow/private", "@scope", "@scope/dep", "@scope/dep/platform", "@scope/dep/style", "@scope/dep/types", "@scope/dep/require",
		"@scope/dep/cond", "@scope/dep/odd", "@scope/dep/private", "@scope/dep/bad", "@scope/dep/escape", "@scope/dep/empty",
		"@scope/dep/invalid", "@scope/dep/invalid-url", "@scope/dep/unknown", "@scope/dep/nowhere", "@scope/dep/dir", "@scope/dep/internal",
		"@scope/dep/src/component.js", "@scope/dep/alias", "@scope/dep/lib/component", "@scope/dep/lib/dir", "@scope/dep/lib/sub",
		"@scope/dep/lib/absent", "@scope/dep/lib/camel.js", "@scope/dep/lib/rewrite.js", "@scope/dep/lib/rewrite.jsx",
		"@scope/dep/lib/jsx.jsx", "@scope/dep/lib/esm.mjs", "@scope/dep/lib/cjs.cjs", "@scope/dep/lib/é.js", "@scope/dep/lib/\xff.js",
		"@scope/dep/assets/logo", "@scope/dep/assets/dir", "@scope/dep/assets/missing", "@scope/dep/mapped/abc", "@scope/dep/mapped/none",
		"invalid", "mixed", "b%ad", "fs", "fs/", "fallback", "from-global", "web/a", "web/b", "web/d")
	run("node", ast.ImportStmt, "#builtin", "@scope/dep/platform", "web/a", "fs/", "node", "node:", "node:x", "node:fs/", "node:\xff")
	run("external", ast.ImportStmt, "#local", "#dep", "@scope/dep", "uninstalled")
	run("neutral", ast.ImportStmt, "@scope/dep/platform", "@scope/dep/types")
	run("custom", ast.ImportAt, "@scope/dep/platform", "@scope/dep/style", "@scope/dep/types")
	run("browser", ast.ImportAt, "@scope/dep/lib/component", "@scope/dep/lib/dir", "@scope/dep")
	run("abs", ast.ImportDynamic, "@scope/dep/lib/dir", "@scope/dep/lib/component", "@scope/dep/internal")
	for _, mode := range []string{"cli", "js", "no-source"} {
		run(mode, ast.ImportDynamic, "@scope/dep/cond")
	}
	for _, kind := range []ast.ImportKind{ast.ImportEntryPoint, ast.ImportRequire, ast.ImportRequireResolve, ast.ImportDynamic, ast.ImportComposesFrom, ast.ImportURL} {
		run("browser", kind, "#by-kind", "@scope/dep", "@scope/dep/import")
	}
	for _, mode := range []string{"old-esm", "old-require", "converted"} {
		for _, kind := range []ast.ImportKind{ast.ImportEntryPoint, ast.ImportStmt, ast.ImportDynamic, ast.ImportRequire, ast.ImportRequireResolve, ast.ImportURL} {
			run(mode, kind, "node:fs", "node:unknown", "node:")
		}
	}
	names := make([]string, 0, len(BuiltInNodeModules))
	for name := range BuiltInNodeModules {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		run("node", ast.ImportStmt, name, "node:"+name)
	}

	run("node-verbose", ast.ImportStmt, "node:fs", "fs", "#builtin")
	run("browser-verbose", ast.ImportStmt, "@scope/dep/lib/dir", "@scope/dep/assets/logo", "shadow/private")

	// Make the zip and virtual directory names visible to MockFS. They're
	// supposed to survive package resolution all the way to the final path.
	add := func(name, contents string) {
		files[name] = contents
		fmt.Fprintf(out, "pkgtree\t%x\t%s\n", name, trailingHex(contents))
	}
	const zip = "./.yarn/__virtual__/dep-virtual-42/0/cache/dep.zip/node_modules/dep/"
	add("/app/"+zip[2:]+"package.json", `{"exports":{".":"./index.js","./sub":"./src/sub.js"}}`)
	add("/app/"+zip[2:]+"index.js", "")
	add("/app/"+zip[2:]+"src/sub.ts", "")
	add("/app/.cache/legacy/package.json", `{"browser":{"./blocked":false,"./swap":"./new.js","./old":"./absent"}}`)
	add("/app/.cache/legacy/new.js", "")
	add("/app/.cache/legacy/old.js", "")
	add("/app/.cache/legacy/index.js", "")
	const manifest = `{
  "ignorePatternData":"[",
  "enableTopLevelFallback":true,
  "fallbackPool":[["alternate",["dep","v"]]],
  "packageRegistryData":[
    [null,[[null,{"packageLocation":"./","packageDependencies":[["dep","v"],["peer",null],["bad","unknown"],["legacy","v"],["gone","v"]]}]]],
    ["dep",[["v",{"packageLocation":"` + zip + `","packageDependencies":[]}]]],
    ["legacy",[["v",{"packageLocation":"./.cache/legacy/","packageDependencies":[]}]]],
    ["gone",[["v",{"packageLocation":"./missing/","packageDependencies":[]}]]]
  ]
}`
	add("/app/.pnp.data.json", manifest)
	run("pnp", ast.ImportStmt, "@bad", "missing", "peer", "bad", "gone", "legacy", "legacy/old", "legacy/missing", "legacy/swap", "legacy/blocked", "dep", "dep/missing", "alternate/sub")
	run("pnp-verbose", ast.ImportStmt, "dep/sub", "peer", "legacy/swap")
	add("/app/.pnp.data.json", strings.Replace(manifest, `"["`, `"^src($|/)"`, 1))
	run("pnp", ast.ImportStmt, "dep", "fs", "from-global")
}
