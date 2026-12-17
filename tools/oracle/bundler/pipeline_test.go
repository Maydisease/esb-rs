package bundler

import (
	"bufio"
	"fmt"
	"os"
	"regexp"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/cache"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/resolver"
	"github.com/evanw/esbuild/internal/sourcemap"
	"github.com/evanw/esbuild/internal/xxhash"
)

// Keep input paths and contents on each row. The randomized prefix is the only
// part of a scan that is normalized. The fixtures give Go a deterministic order
// for discovering new dependencies, even when parsing different files in parallel.
func oraclePipeline(out *bufio.Writer) {
	n := 0
	run := func(mode string, entries string, files map[string]string) {
		n++
		var input []string
		for name, text := range files {
			input = append(input, fmt.Sprintf("%x:%x", name, text))
		}
		sort.Strings(input)
		transcript := pipeline(mode, entries, files)
		if os.Getenv("ORACLE_TRANSCRIPT") == fmt.Sprintf("scan-%d", n) {
			if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(transcript), 0600); err != nil {
				panic(err)
			}
		}
		expected := fmt.Sprintf("%x", []byte(transcript))
		if len(transcript) > 4000 || n > 130 {
			expected = fmt.Sprintf("#%x", xxhash.Sum64([]byte(transcript)))
		}
		fmt.Fprintf(out, "scan\t%d\t%s\t%s\t%s\t%s\n", n, mode, entries, strings.Join(input, ","), expected)
	}
	one := func(mode, name, text string, extra ...string) {
		files := map[string]string{"/p/" + name: text}
		for i := 0; i < len(extra); i += 2 {
			files["/p/"+extra[i]] = extra[i+1]
		}
		run(mode, name, files)
	}
	for _, mode := range []string{"std", "ascii", "exclude", "nomap", "pass", "split"} {
		for _, f := range []struct{ name, text string }{
			{"x.js", "export const x='🚀';\r\nconsole.log(x)"}, {"x.ts", "const a: number = 1; console.log(a)"},
			{"x.tsx", "const view = <div>Hello</div>"}, {"x.jsx", "export default <div />"}, {"x.json", "{\"x\":[0,1,true,null]}"},
			{"x.module.css", ".foo { color: red }"}, {"x.css", "a { color: red }"}, {"x.gcss", "a { color: blue }"},
			{"x.txt", "\xef\xbb\xbf雪\n"}, {"x.copy", "\x00\xffJPEG"}, {"x.asset", "\x00\xffJPEG"}, {"x.bytes", "\x00\xff"},
			{"x.b64", "hi!"}, {"x.url", "\xff\x80..."}, {"x.empty", "!!!"}, {"index.mjs", "export default 1"},
			{"x.cts", "export = 42"}, {"x.mts", "export const n: number = 42"}, {"x.cjs", "module.exports = 123"},
		} {
			one(mode, f.name, f.text)
		}
		one(mode, "x.js", "import './a.css'; import './b.css';", "a.css", "@import './b.css'; .a { color: red; }", "b.css", ".b{}")
		one(mode, "x.js", "export {x} from './a'; import('./b.js');", "a.ts", "export const x = 3", "b.js", "export default '雪'")
		one(mode, "x.js", "// hi\n//# sourceMappingURL=x.js.map", "x.js.map", `{"version":3,"sources":["a.ts","absent.ts"],"mappings":"AAAA"}`, "a.ts", "let x: number = 1")
		one(mode, "x.js", "let x = 1;\n//# sourceMappingURL=data:application/json,"+`{"version":3,"sources":["a.ts"],"sourcesContent":["let 😎 = 1"],"mappings":"AAAA"}`)
	}
	for _, mode := range []string{"std", "split", "min", "nometafile", "abs", "ascii"} {
		run(mode, "a.js,b.js", map[string]string{"/p/a.js": "import './dep.js'", "/p/b.js": "require('./dep.js')", "/p/dep.js": "export const x = 1"})
		run(mode, "a.js,sub/b.js", map[string]string{"/p/a.js": "export default 100", "/p/sub/b.js": "export default 200"})
		one(mode, "x.js", "import('./lib/'+name+'.js')", "lib/1.js", "export default 1", "lib/2.js", "export default 2")
		one(mode, "x.js", "require('./lib/'+name+'.js')", "lib/1.js", "module.exports=1")
		one(mode, "x.js", "import './a.json'; import x from './a.json' with { type:'json' }; import y from './a.json' with { type:'text' }; console.log(x,y)", "a.json", "{}")
		one(mode, "x.js", "import a from './a.copy'; import b from './b.asset'; console.log(a,b)", "a.copy", "\x01", "b.asset", "hello")
		one(mode, "x.js", "import './a.js'; require('./a.js')", "a.js", "import './b.js'", "b.js", "await 1; import './a.js'")
		one(mode, "x.js", "await 0; require('./a.js')", "a.js", "await 1")
		one(mode, "x.js", "require('./a.js')", "a.js", "await 1")
		one(mode, "x.js", "import './a.js'; import './b.js'; require('./a.js')", "a.js", "import './b.js';import './c.js'", "b.js", "import './a.js'; import './c.js'", "c.js", "await 0")
		one(mode, "x.js", "import 'pkg';require('pkg')", "node_modules/pkg/package.json", `{"module":"./es.js","main":"./cjs.js","sideEffects":false}`, "node_modules/pkg/es.js", "export default 3", "node_modules/pkg/cjs.js", "module.exports=3")
		one(mode, "x.js", "import './lib/file.js'", "lib/file.js", "hello()", "lib/package.json", `{"sideEffects":["*.css"]}`)
		one(mode, "x.js", "import './a.txt';import './empty.js'; import './x.js'", "a.txt", "hello", "empty.js", "")
		one(mode, "x.js", "import 'absent'; import './x.css'; require('fs'); import 'local.js'", "local.js", "")
		one(mode, "x.js", "import './a.js' assert {type:'json'}", "a.js", "export default 2")
		one(mode, "x.js", "import './a.json' with { type:'invalid' }", "a.json", "{}")
		one(mode, "x.module.css", "@import './a.js'; .foo{composes: x from './a.js';background:url('./a.js')}", "a.js", "foo()")
		one(mode, "x.css", "@import './a.css' layer(x) supports(display:flex) screen and (min-width: 1px); a {background:url('./a.css')}", "a.css", "b{}")
		one(mode, "x.module.css", "@import './a.css'; .foo{composes:x from './a.css';background:url('./a.asset')} @media (0px < width < 1px) { b {} } @keyframes a {from{opacity:0}}", "a.css", ".x{color:red}", "a.asset", "abc")
	}
	one("inject", "x.js", "console.log(foo)", "inject.js", "export let foo=1")
	one("inject", "x.js", "console.log(foo)")
	one("plugin", "x.js", "import 'virtual'; import 'outside';")
	one("plugin", "x.js", "import x from 'virtual';console.log(x)")
	one("stdout", "x.js", "import './x.css'", "x.css", "a{}")
	one("out", "x.copy", "data")
	one("custom", "x.copy", "data")
	one("custom", "x.asset", "data")
	one("overwrite", "x.js", "one()")
	one("namespace", "x.js", "export const n = 1")
	one("stdin", "x.js", "import './x.js'")
	one("transform", "x.ts", "const n: number=1")
	one("std", "x.js", "import('./nothing/'+name+'.js')")
	one("std", "x.js", "import './x.js'; export default 1")
	one("std", "x.js", "import './b.js';", "b.js", "import './a.js';", "a.js", "import './b.js'")
	run("std", "absent.js", nil)
	run("std", "*.js", map[string]string{"/p/a.js": "console.log('a')", "/p/b.js": "console.log('b')"})
	run("std", "none/*.js", map[string]string{"/p/test.js": "x()"})
	for _, size := range []int{255, 256, 257} {
		files := map[string]string{}
		var source strings.Builder
		for i := 2; i < size; i++ {
			name := fmt.Sprintf("mod%d.js", i)
			files["/p/"+name] = ""
			fmt.Fprintf(&source, "import './%s';", name)
		}
		files["/p/main.js"] = source.String()
		run("nomap", "main.js", files)
	}
	// Exercise the same data through JS, CSS and URL edges, including suffix
	// preservation, synthesized CSS stubs and the two forms of asset imports.
	for _, mode := range []string{"std", "ascii", "split", "min", "nometafile"} {
		for _, suffix := range []string{"", "#icon"} {
			for _, fixture := range []struct{ ext, body string }{
				{"js", "export default '雪'"}, {"ts", "export const x: number = 1"},
				{"tsx", "export const x = <i/>"}, {"jsx", "export default <i/>"},
				{"css", "a{color:red}"}, {"module.css", ".x{color:red}"}, {"gcss", ".x{}"},
				{"json", `{"hello":"world"}`}, {"txt", "\xef\xbb\xbf中文"}, {"copy", "\x00\xff\xf8"},
				{"asset", "\xff\x00\xf9"}, {"url", "<svg>\n</svg>"}, {"bytes", "a\x00b"}, {"b64", "a\xffc"}, {"empty", "/*discard*/"},
			} {
				dep := "data." + fixture.ext
				path := "./" + dep + suffix
				for _, stmt := range []string{"import '%s'", "export {default} from '%s'", "const x = require('%s')", "import('%s')"} {
					one(mode, "index.js", fmt.Sprintf(stmt, path), dep, fixture.body)
				}
				one(mode, "index.css", fmt.Sprintf("@import '%s';", path), dep, fixture.body)
				one(mode, "index.css", fmt.Sprintf("a{background:url('%s')}", path), dep, fixture.body)
			}
		}
	}
	one("std", "entry.js", "import './a.js'; import './b.js';", "a.js", "import './b.js'", "b.js", "await foo()")
	one("std", "entry.js", "import './a.js'; require('./a.js');", "a.js", "import './b.js'; import './c.js'", "b.js", "await foo()", "c.js", "await bar()")
	one("std", "entry.js", "import './a.js'; import './b.js'; require('./a.js');", "a.js", "import './b.js';import './c.js'", "b.js", "await foo()", "c.js", "await bar()")
	one("std", "entry.js", "import './a.js'; import './b.js'", "a.js", "import './b.js'", "b.js", "import './a.js'; await foo()")
	one("plugin", "entry.js", "import 'virtual'; import 'virtual' with { type:'a', 'a-b':'c' };")
	one("std", "entry.js", "import './x.copy' with { type: 'raw', 'a-b':'c' }; import './x.copy'", "x.copy", "hello")
	one("std", "entry.js", "import './a.js'; import './a.js' with { type:'text' }", "a.js", "export {}")
	one("std", "entry.js", "import './a.js' with {};", "a.js", "export const x = 1")
	one("std", "entry.js", "import './a.js';", "a.js", "import './b.js'", "b.js", "export let b=1;", "tsconfig.json", `{"compilerOptions":{"alwaysStrict":true}}`)
	one("std", "entry.ts", "import './dep.js'; namespace A {export const x=1};namespace A {export const y=x}", "dep.js", "let x")
	one("std", "entry.css", "@import './a.css'; @layer foo { @media (color), not screen, (width >= 100px) and (color) { a{color:red} } } @supports (display:grid) { .x{} } @scope (.foo) to (.bar) { h1 {color: red} }", "a.css", "a{}")
	for _, drive := range []string{"a", "z", "A", "Z", "C"} {
		name := drive + ":\\p\\main.js"
		run("windows", name, map[string]string{name: "import './shared.js'", drive + ":\\p\\shared.js": "export default 1"})
	}
	run("windows", "C:\\", nil)
	run("windows", "C:", nil)
	run("windows", "C:\\a", map[string]string{"C:\\a": "test()"})
	run("windows", "C:\\p\\a.js,C:\\p\\b.js", map[string]string{"C:\\p\\a.js": "foo()", "C:\\p\\b.js": "bar()"})

	for _, letter := range []byte{'@', 'A', 'B', 'Y', 'Z', '[', '`', 'a', 'b', 'y', 'z', '{'} {
		for _, rest := range []string{":", ":\\", ":\\a", ":/a"} {
			run("volume", string(letter)+rest, nil)
		}
	}

	for _, level := range []string{"verbose", "debug", "info"} {
		run(level, "absent/dir/file.js", map[string]string{"/p/x.js": "export default 1"})
		one(level, "x.js", "import './missing.js'")
	}

}

func pipeline(mode, entries string, files map[string]string) string {
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	switch mode {
	case "verbose":
		log.Level = logger.LevelVerbose
	case "debug":
		log.Level = logger.LevelDebug
	case "info":
		log.Level = logger.LevelInfo
	}
	mock := fs.MockFS(files, fs.MockUnix, "/p")
	if mode == "windows" || mode == "volume" {
		mock = fs.MockFS(files, fs.MockWindows, "C:\\p")
	}
	o := config.Options{Mode: config.ModeBundle, AbsOutputDir: "/out", OutputFormat: config.FormatESModule, NeedsMetafile: true, SourceMap: config.SourceMapInline, ExtensionOrder: []string{".tsx", ".ts", ".jsx", ".js", ".css", ".json"}, ExtensionToLoader: DefaultExtensionToLoaderMap()}
	for k, v := range map[string]config.Loader{".gcss": config.LoaderGlobalCSS, ".copy": config.LoaderCopy, ".asset": config.LoaderFile, ".bytes": config.LoaderBinary, ".b64": config.LoaderBase64, ".url": config.LoaderDataURL, ".empty": config.LoaderEmpty} {
		o.ExtensionToLoader[k] = v
	}
	var inputs []EntryPoint
	for _, s := range strings.Split(entries, ",") {
		inputs = append(inputs, EntryPoint{InputPath: s})
	}
	call := config.BuildCall
	switch mode {
	case "min":
		o.MetafileFormat = config.MinifiedMetafile
		o.MinifyIdentifiers = true
	case "nomap":
		o.SourceMap = config.SourceMapNone
	case "exclude":
		o.ExcludeSourcesContent = true
	case "ascii":
		o.ASCIIOnly = true
	case "pass":
		o.Mode = config.ModePassThrough
	case "split":
		o.CodeSplitting = true
	case "nometafile":
		o.NeedsMetafile = false
	case "abs":
		o.LogPathStyle = logger.AbsPath
		o.MetafilePathStyle = logger.AbsPath
	case "stdout":
		o.WriteToStdout = true
	case "out":
		o.AbsOutputFile = "/out/custom.zip"
	case "custom":
		inputs[0].OutputPath = "other/name.xyz"
	case "namespace":
		inputs[0].InputPathInFileNamespace = true
	case "stdin", "transform":
		o.Stdin = &config.StdinInfo{Contents: files["/p/"+entries], AbsResolveDir: "/p", Loader: config.LoaderJS, SourceFile: "stdin.js"}
		inputs = nil
		if mode == "transform" {
			call = config.TransformCall
			o.Stdin.Loader = config.LoaderTS
			o.Mode = config.ModePassThrough
		}
	case "inject":
		o.InjectPaths = []string{"/p/inject.js"}
	case "volume":
		// Even directories and incomplete paths can be plugin entry points.
		o.Plugins = []config.Plugin{{Name: "volume", OnResolve: []config.OnResolve{{Filter: regexp.MustCompile(".*"), Callback: func(a config.OnResolveArgs) config.OnResolveResult {
			return config.OnResolveResult{Path: logger.Path{Namespace: "v", Text: "input"}}
		}}}, OnLoad: []config.OnLoad{{Filter: regexp.MustCompile(".*"), Namespace: "v", Callback: func(a config.OnLoadArgs) config.OnLoadResult {
			text := "export default 1"
			return config.OnLoadResult{Contents: &text, Loader: config.LoaderJS}
		}}}}}
	case "plugin":
		o.Plugins = []config.Plugin{{Name: "example", OnResolve: []config.OnResolve{{Filter: regexp.MustCompile("^(virtual|outside)$"), Callback: func(a config.OnResolveArgs) config.OnResolveResult {
			if a.Path == "outside" {
				return config.OnResolveResult{External: true, Path: logger.Path{Namespace: "file", Text: "/p/outside.js"}, IsSideEffectFree: true}
			}
			return config.OnResolveResult{Path: logger.Path{Namespace: "v", Text: "virtual"}, PluginData: "plugin-data", IsSideEffectFree: true}
		}}}, OnLoad: []config.OnLoad{{Filter: regexp.MustCompile(".*"), Namespace: "v", Callback: func(a config.OnLoadArgs) config.OnLoadResult {
			text := "export default '" + a.PluginData.(string) + "'"
			return config.OnLoadResult{Contents: &text, Loader: config.LoaderJS}
		}}}}}
	}
	b := ScanBundle(call, log, mock, cache.MakeCacheSet(), inputs, o, nil)
	var sb strings.Builder
	fmt.Fprintf(&sb, "B %x %d\n", b.options.AbsOutputBase, b.options.MetafileFormat)
	printEntries := func(dst *strings.Builder, ep []graph.EntryPoint) {
		for _, e := range ep {
			fmt.Fprintf(dst, "E %d %x %t\n", e.SourceIndex, e.OutputPath, e.OutputPathWasAutoGenerated)
		}
	}
	printEntries(&sb, b.entryPoints)
	var inputsForLink []graph.InputFile
	for i, s := range b.files {
		f := s.inputFile
		inputsForLink = append(inputsForLink, f)
		p := f.Source.KeyPath
		fmt.Fprintf(&sb, "F %d %d %x:%x:%x %x %x %x %d %d %t %x %x\n", i, f.Source.Index, p.Namespace, p.Text, p.IgnoredSuffix, f.Source.PrettyPaths.Abs, f.Source.PrettyPaths.Rel, f.Source.IdentifierName, f.Loader, f.SideEffects.Kind, f.OmitFromSourceMapsAndMetafile, xxhash.Sum64([]byte(f.Source.Contents)), xxhash.Sum64([]byte(s.jsonMetadataChunk)))
		switch r := f.Repr.(type) {
		case *graph.JSRepr:
			// The runtime is covered separately by options-runtime.
			tree := ""
			if i != 0 {
				tree, _ = DumpAST(&r.AST)
				tree = strings.ReplaceAll(tree, b.uniqueKeyPrefix, "<prefix>")
			}
			fmt.Fprintf(&sb, "J %d %t %x\n", r.CSSSourceIndex.GetIndex(), r.Meta.IsAsyncOrHasAsyncDependency, xxhash.Sum64([]byte(tree)))
		case *graph.CSSRepr:
			fmt.Fprintf(&sb, "C %d %d %d %d %d\n", r.JSSourceIndex.GetIndex(), len(r.AST.Rules), len(r.AST.LocalScope), len(r.AST.GlobalScope), css_ast.HashRules(0, r.AST.Rules))
		case *graph.CopyRepr:
			fmt.Fprintf(&sb, "U %x\n", strings.ReplaceAll(r.URLForCode, b.uniqueKeyPrefix, "<prefix>"))
		}
		if f.Repr != nil {
			if ptr := f.Repr.ImportRecords(); ptr != nil {
				for _, r := range *ptr {
					fmt.Fprintf(&sb, "R %d %d %d %x %x %d %d %d %d\n", r.Kind, r.Phase, r.Flags, r.Path.Text, r.Path.Namespace, r.SourceIndex.GetIndex(), r.CopySourceIndex.GetIndex(), r.Range.Loc.Start, r.Range.Len)
				}
			}
		}
		for _, a := range f.AdditionalFiles {
			fmt.Fprintf(&sb, "A %x %x %x %t\n", a.AbsPath, a.Contents, a.JSONMetadataChunk, a.CanBeMerged)
		}
	}
	if !log.HasErrors() {
		fmt.Fprintf(&sb, "DFS %v\n", findReachableFiles(inputsForLink, b.entryPoints))
		out, meta := b.Compile(log, nil, map[string]interface{}{}, func(opts *config.Options, t *helpers.Timer, l logger.Log, fs fs.FS, res *resolver.Resolver, files []graph.InputFile, ep []graph.EntryPoint, prefix string, reach []uint32, data func() []DataForSourceMap) []graph.OutputFile {
			var record strings.Builder
			fmt.Fprintf(&record, "L %d %t %v\n", len(files), prefix == b.uniqueKeyPrefix, reach)
			printEntries(&record, ep)
			for i, d := range data() {
				fmt.Fprintf(&record, "M %d %d", i, len(d.LineOffsetTables))
				for _, q := range d.QuotedContents {
					fmt.Fprintf(&record, " %x", q)
				}
				if len(d.LineOffsetTables) > 0 {
					cb := sourcemap.MakeChunkBuilder(nil, d.LineOffsetTables, false)
					contents := []byte(files[i].Source.Contents)
					for j := 0; j <= len(contents); j++ {
						cb.AddSourceMapping(logger.Loc{Start: int32(j)}, "", contents[:j])
					}
					fmt.Fprintf(&record, " :%x", cb.GenerateChunk(contents).Buffer.Data)
				}
				record.WriteByte('\n')
			}
			path := fmt.Sprintf("/out/%d.js", ep[0].SourceIndex)
			if mode == "overwrite" {
				path = "/p/x.js"
			}
			result := []graph.OutputFile{{AbsPath: path, Contents: []byte(record.String()), JSONMetadataChunk: `{"bytes":42}`}}
			for _, i := range reach {
				result = append(result, files[i].AdditionalFiles...)
			}
			return result
		})
		for _, f := range out {
			fmt.Fprintf(&sb, "O %x %x\n", f.AbsPath, f.Contents)
		}
		fmt.Fprintf(&sb, "JSON %x\n", meta)
	}
	data := func(d logger.MsgData) {
		fmt.Fprintf(&sb, " %x %t", d.Text, d.DisableMaximumWidth)
		if l := d.Location; l != nil {
			fmt.Fprintf(&sb, " @%x:%x:%x:%d:%d:%d:%x:%x", l.File.Abs, l.File.Rel, l.Namespace, l.Line, l.Column, l.Length, l.LineText, l.Suggestion)
		}
		sb.WriteByte('\n')
	}
	for _, m := range log.Done() {
		fmt.Fprintf(&sb, "D %d %d %x", m.Kind, m.ID, m.PluginName)
		data(m.Data)
		for _, note := range m.Notes {
			sb.WriteString("N")
			data(note)
		}
	}
	return sb.String()
}
