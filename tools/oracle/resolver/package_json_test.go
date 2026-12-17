// Tests inside resolver, to check private map order, token ranges and diagnostics.
package resolver

import (
	"bufio"
	"fmt"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/cache"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/logger"
)

func pkgMapText(m *pjMap) string {
	if m == nil {
		return "-"
	}
	var sb strings.Builder
	fmt.Fprintf(&sb, "%s@%d", m.propertyKey, m.propertyKeyLoc.Start)
	var visit func(pjEntry)
	visit = func(e pjEntry) {
		fmt.Fprintf(&sb, "(%d:%d:%d:%x", e.kind, e.firstToken.Loc.Start, e.firstToken.Len, e.strData)
		for _, item := range e.arrData {
			visit(item)
		}
		for _, p := range e.mapData {
			fmt.Fprintf(&sb, "=%x:%d:%d", p.key, p.keyRange.Loc.Start, p.keyRange.Len)
			visit(p.value)
		}
		for _, k := range e.expansionKeys {
			fmt.Fprintf(&sb, "*%d", k.keyRange.Loc.Start)
		}
		sb.WriteByte(')')
	}
	visit(m.root)
	return sb.String()
}

func oraclePackage(out *bufio.Writer) {
	oracleBrowser(out)
	oraclePackageFiles(out)
	oracleGlobs(out)
	maps := []string{"null", "1", "-9.52e+8", "1e999", "true", "false", "[]", "{}", "\"\"",
		"[null,false,3,\"./a\"]", "{\".\":\"./a\",\"node\":true}", "{\"import\":null,\".\":\"./a\"}",
		"{\"default\":true,\"node\":null}", "{\"default\":\"./a\",\"require\":null,\"import\":{}}",
		"{\"import\":[],\"require\":[],\"default\":null}", "{\"require\":[],\"import\":[],\"node\":null}",
		"{\"import\":[],\"require\":[],\"default\":null,\"node\":null,\"browser\":null}",
		"{\"require\":{\"default\":null,\"import\":[]},\"\\u0064efault\":[],\"é\":\"\\ud800\"}",
		"{\"\\udc00\":\"\\udfff\",\"\":null}", "{\"./a*\":{},\"./a*\":false}"}
	// Equal bases, different bases, suffix lengths, prefix keys, and stable ties.
	for _, a := range []string{"./", "./*", "./a/", "./a*", "./a/*", "./a/*b", "./a/*bc", "./a/*xy", "./b/**", "./b/*.json"} {
		for _, b := range []string{"./*", "./a/", "./a*", "./a/*", "./a/*b", "./a/*bc", "./a/*xy", "./a/*xyz", "./b/", "./b/**"} {
			pair := expansionKeysArray{{key: a}, {key: b}}
			fmt.Fprintf(out, "pkgcmp\t%s\t%s\t%t\t%t\n", a, b, pair.Less(0, 1), pair.Less(1, 0))
			if a != b {
				maps = append(maps, fmt.Sprintf("{%q:1,%q:2}", a, b))
			}
		}
	}
	jsonCache := &cache.MakeCacheSet().JSONCache
	for _, contents := range maps {
		src := logger.Source{Contents: contents}
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		expr, ok := jsonCache.Parse(log, src, js_parser.JSONOptions{})
		var m *pjMap
		if ok {
			m = parseImportsExportsMap(src, log, expr, "exports", logger.Loc{Start: 7})
		}
		fmt.Fprintf(out, "pkgmap\t%x\t%s\t%s\n", contents, pkgMapText(m), oracleMessages(log.Done()))
	}
}

func oracleBrowser(out *bufio.Writer) {
	// Self scope, child, node_modules boundary, missing scope, non-browser, Windows.
	for _, mode := range []string{"self", "child", "nested", "missing", "node", "win"} {
		root, kind := "/pkg", fs.MockUnix
		if mode == "win" {
			root, kind = "C:\\pkg", fs.MockWindows
		}
		mock := fs.MockFS(nil, kind, root)
		platform := config.PlatformBrowser
		if mode == "node" {
			platform = config.PlatformNode
		}
		pkg := &packageJSON{browserMap: make(map[string]*string), source: logger.Source{KeyPath: logger.Path{Text: mock.Join(root, "package.json")}}}
		scope := &dirInfo{absPath: root, packageJSON: pkg}
		scope.enclosingBrowserScope = scope
		dir := scope
		if mode == "child" || mode == "nested" {
			parent := scope
			if mode == "nested" {
				parent = &dirInfo{parent: scope, absPath: "/pkg/node_modules", isNodeModules: true}
			}
			dir = &dirInfo{absPath: mock.Join(parent.absPath, "sub"), parent: parent, enclosingBrowserScope: scope}
		}
		if mode == "missing" {
			dir = &dirInfo{absPath: root}
		}
		for _, key := range []string{"a", "b.js", "c/index", "d/index.ts", "./e", "./f.js", "./g/index", "./h/index.ts", "./sub/i", "./node_modules/sub/i", "./\xff", "./disabled", "./empty", "../outside", "./pkg/index.js"} {
			value := "redirect/" + key
			if key == "./empty" {
				value = ""
			}
			pkg.browserMap[key] = &value
			if key == "./disabled" {
				pkg.browserMap[key] = nil
			}
		}
		for _, pathKind := range []browserPathKind{absolutePathKind, packagePathKind} {
			for _, path := range []string{".", "a", "b", "b.js", "c", "d", "e", "f", "f.js", "g", "h", "i", "\xff", "disabled", "empty", "../outside", "pkg", "./pkg", "unknown", "D:\\pkg\\b.js"} {
				input := path
				if pathKind == absolutePathKind && !strings.HasPrefix(path, "D:") {
					input = mock.Join(root, path)
				}
				r := resolverQuery{Resolver: &Resolver{fs: mock, options: config.Options{Platform: platform, ExtensionOrder: []string{".js", ".ts"}}}, debugLogs: &debugLogs{}}
				result, ok := r.checkBrowserMap(dir, input, pathKind)
				value := "-"
				if result != nil {
					value = oh(*result)
				}
				var notes []string
				for _, note := range r.debugLogs.notes {
					notes = append(notes, note.Text)
				}
				fmt.Fprintf(out, "pkgbrowser\t%s\t%d\t%x\t%t\t%s\t%s\n", mode, pathKind, input, ok, value, trailingHex(strings.Join(notes, "\n")))
			}
		}
	}
}

func pkgText(pkg *packageJSON) string {
	if pkg == nil {
		return "-"
	}
	var sb strings.Builder
	t := pkg.moduleTypeData
	src := pkg.source
	fmt.Fprintf(&sb, "%x,%x,%x,%x,%x,%d:%d:%d:%t", src.KeyPath.Text, src.PrettyPaths.Abs, src.PrettyPaths.Rel, pkg.name, pkg.tsconfig, t.Type, t.Range.Loc.Start, t.Range.Len, t.Source != nil)
	var keys []string
	for key := range pkg.mainFields {
		keys = append(keys, key)
	}
	sort.Strings(keys)
	for _, key := range keys {
		value := pkg.mainFields[key]
		fmt.Fprintf(&sb, ";%x=%x@%d", key, value.relPath, value.keyLoc.Start)
	}
	if pkg.browserMap != nil {
		sb.WriteString("|b")
		keys = keys[:0]
		for key := range pkg.browserMap {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		for _, key := range keys {
			value := "-"
			if target := pkg.browserMap[key]; target != nil {
				value = oh(*target)
			}
			fmt.Fprintf(&sb, ";%x=%s", key, value)
		}
	}
	if pkg.sideEffectsMap != nil {
		sb.WriteString("|s")
		keys = keys[:0]
		for key := range pkg.sideEffectsMap {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		for _, key := range keys {
			fmt.Fprintf(&sb, ";%x=%t", key, pkg.sideEffectsMap[key])
		}
	}
	if d := pkg.sideEffectsData; d != nil {
		fmt.Fprintf(&sb, "|d%t:%d:%d:%x", d.IsSideEffectsArrayInJSON, d.Range.Loc.Start, d.Range.Len, d.Source.KeyPath.Text)
	}
	for _, re := range pkg.sideEffectsRegexps {
		fmt.Fprintf(&sb, "|r%x:", re.String())
		for _, path := range []string{"/pkg/x.js", "/pkg/a/b/x.js", "/pkg/a.css", "/pkg/.css", "/pkg/dir/index.js", "/pkg/dir/é.ts", "/pkg/dir/.ts", "/pkg/\xff.js", "C:/pkg/a.css", "C:/pkg/dir/x.js"} {
			if re.MatchString(path) {
				sb.WriteByte('1')
			} else {
				sb.WriteByte('0')
			}
		}
	}
	fmt.Fprintf(&sb, "|i%s|e%s", pkgMapText(pkg.importsMap), pkgMapText(pkg.exportsMap))
	return sb.String()
}

func oraclePackageFiles(out *bufio.Writer) {
	samples := []string{
		"missing", "", "{", "[]", "false", "{/*comment*/}", "{\"main\":1,}", "null", "{}", "[1e999]",
		`{"name":"@user/pkg","tsconfig":"./base.json","type":"commonjs","main":"entry.cjs","module":"entry.mjs","browser":"main.web","custom":"custom.js"}`,
		`{"name":"\ud800","tsconfig":"\udfff","type":"module","main":"\udabc","module":"/","browser":"./foo","custom":"\u0000"}`,
		`{"name":{},"tsconfig":[],"type":null,"main":"","module":true,"browser":false,"custom":123}`,
		`{"name":"a","name":"b","main":"a","main":"b","type":"module","type":"bad"}`,
		`{"type":"./index.d.ts","browser":{"a":"b","b":true,"c":false,"d":0,"e":null,"f":[],"g":{},"h":""}}`,
		`{"type":".d.ts","browser":{"":"","./f":false,"./f":"first","x":"y","x":true}}`,
		`{"type":"x.d.t","browser":{}}`, `{"type":"file.d.tsx"}`, `{"type":"Module"}`,
		`{"browser":{"\ud800":"\udc00","./test":"./a","./b":false}}`,
		`{"sideEffects":true}`, `{"sideEffects":false}`, `{"sideEffects":[]}`, `{"sideEffects":null}`, `{"sideEffects":{}}`,
		`{"sideEffects":["",false,true,null,0,{},[],"x.js","./dir/x.js","dir\\x.js","./dir/?.ts","*.css"]}`,
		`{"sideEffects":["./dir/**","dir/**/x.js","**/*.js","./exact","./exact","a^$[]+|(){}.js","./\ud800"]}`,
		`{"sideEffects":["*.js","./*.js","./dir/**/**/x.js","./dir***.js","dir/*?","./../hi","foo/../hi"]}`,
		`{"imports":null,"exports":null}`, `{"imports":false,"exports":[] }`, `{"imports":"not an object","exports":"./a.js"}`,
		`{"imports":["./x"],"exports":7.5}`,
		`{"imports":{"#lib/*":"./lib/*","#dep":"dep","./bad":"./a"},"exports":{".":"./a","require":null}}`,
		`{"imports":{"#lib/*":"./lib/*","#dep":"dep"},"exports":{".":{"node":"./server","default":"./a","types":null},"./*":["./lib/*",null,"./default.js"]}}`,
		`{"exports":{"import":"./a","require":"./b","default":"./c","browser":"./web"}}`,
		"{\n  \"name\": \"\xff\", \"type\": \"\xfe\", \"exports\": { \"a\": \"./\xff\" }\n}",
	}
	for _, mode := range []string{"browser", "node", "neutral", "custom", "empty", "published", "win", "raw-abs", "raw-rel"} {
		root, kind := "/pkg", fs.MockUnix
		var options config.Options
		switch mode {
		case "node":
			options.Platform = config.PlatformNode
		case "neutral":
			options.Platform = config.PlatformNeutral
		case "custom":
			options.MainFields = []string{"custom", "custom", "missing"}
		case "empty":
			options.MainFields = []string{}
		case "published":
			root = "/node_modules/pkg"
			options.LogPathStyle = logger.AbsPath
		case "win":
			root, kind = "C:\\pkg", fs.MockWindows
		}
		cwd := root
		cases := samples
		if mode == "raw-abs" || mode == "raw-rel" {
			root = "/pkg/\xff"
			cases = []string{"missing"}
			if mode == "raw-abs" {
				options.LogPathStyle = logger.AbsPath
			}
		}
		for _, contents := range cases {
			files := map[string]string{}
			if contents != "missing" {
				files[fs.MockFS(nil, kind, root).Join(root, "package.json")] = contents
			}
			mock := fs.MockFS(files, kind, cwd)
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			r := resolverQuery{Resolver: &Resolver{fs: mock, options: options, caches: cache.MakeCacheSet(), log: log}, debugLogs: &debugLogs{}}
			pkg := r.parsePackageJSON(root)
			var notes []string
			for _, note := range r.debugLogs.notes {
				notes = append(notes, note.Text)
			}
			fmt.Fprintf(out, "pkgfile\t%s\t%x\t%s\t%s\t%x\n", mode, contents, pkgText(pkg), oracleMessages(log.Done()), strings.Join(notes, "\n"))
		}
	}
}

func oracleGlobs(out *bufio.Writer) {
	emit := func(pattern string) {
		re, wild := globstarToEscapedRegexp(pattern)
		fmt.Fprintf(out, "pkgglob\t%x\t%x\t%t\n", pattern, re, wild)
	}
	for _, before := range []string{"", "/", "a", "a/", "a/b", "a\\", "a?", "é", "./../", "//", "\xff/"} {
		for count := 0; count <= 5; count++ {
			for _, after := range []string{"", "x", "/", "/x", "//", "/x/**", "?", "*", "é", "\\", "\x00*", "***.js"} {
				emit(before + strings.Repeat("*", count) + after)
			}
		}
	}
	for i := 0; i < 256; i++ {
		emit(string([]byte{byte(i)}))
	}
	emit(strings.Repeat("*", 4096))
	emit("\\^$.+|()[]{}?*")
}
