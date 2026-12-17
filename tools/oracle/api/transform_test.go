// Public Transform, including exact output bytes, diagnostic locations and cache updates.
package api

import (
	"fmt"
	"io"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/logger"
)

func transformCases(w io.Writer) {
	run := func(profile, input string, opts TransformOptions) {
		result := Transform(input, opts)
		cache := encodeCache(result.MangleCache)
		fmt.Fprintf(w, "transformCore\t%s\t%d\t%d\t%d\t%d\t%s\t%s\t%x\t%x\t%x\t%s\t%s\t%s\n",
			profile, opts.Loader, opts.Format, opts.Sourcemap, opts.LegalComments, oh(opts.Sourcefile), oh(input),
			result.Code, result.Map, result.LegalComments, encodePublicMessages(result.Errors),
			encodePublicMessages(result.Warnings), cache)
	}

	for _, item := range []struct {
		loader Loader
		file   string
		input  string
	}{
		{LoaderNone, "", "/*! hi */ let π = a?.b ?? 1"},
		{LoaderBase64, "file.bin", "\x00\xffhi\xc0\x81"},
		{LoaderBinary, "file.bin", "\x00\xffhi\xc0\x81"},
		{LoaderCopy, "raw.bin", "\x00\xffhi\xc0\x81"},
		{LoaderCSS, "style.css", "/*! hi */ a { color: #ff0000 }"},
		{LoaderDataURL, "file.bin", "\x00\xffhi\xc0\x81"},
		{LoaderDefault, "default.ts", "export const n: number = 1"},
		{LoaderEmpty, "file.empty", "ignored"},
		{LoaderFile, "file.bin", "\x00\xffhi\xc0\x81"},
		{LoaderGlobalCSS, "global.css", "/*! hi */ .a { color: blue }"},
		{LoaderJS, "src/entry.js", "/*! js */ export const ab = 'α'"},
		{LoaderJSON, "data.json", "{\"name\":\"π\",\"x\":123}"},
		{LoaderJSX, "jsx.jsx", "export default <a b={0}/>"},
		{LoaderLocalCSS, "foo.module.css", "/*! hi */ .local { color: red }"},
		{LoaderText, "text.txt", "\xef\xbb\xbfπ\x00\xff"},
		{LoaderTS, "src/test.ts", "/*! ts */ export let x: number = 123"},
		{LoaderTSX, "test.tsx", "const n: number = 1; export default <i>{n}</i>"},
	} {
		for _, format := range []Format{FormatDefault, FormatIIFE, FormatCommonJS, FormatESModule} {
			opts := TransformOptions{Loader: item.loader, Sourcefile: item.file, Format: format}
			run("plain", item.input, opts)
			opts.Sourcemap = SourceMapExternal
			opts.LegalComments = LegalCommentsExternal
			opts.MinifyIdentifiers, opts.MinifyWhitespace, opts.MinifySyntax = true, true, true
			opts.Target = ES2017
			opts.Charset = CharsetUTF8
			opts.SourceRoot, opts.SourcesContent = "https://example.test/", SourcesContentExclude
			opts.Banner, opts.Footer = "/* banner */", "/* footer */"
			run("minify", item.input, opts)
		}
		run("plain", "", TransformOptions{Loader: item.loader, Sourcefile: item.file})
	}

	// The output uses the mock Unix file system while the asset basename
	// recognizes both slash styles. Compare paths one byte shorter, equal
	// (the first output wins) and one byte longer than the hashed asset path.
	for n := 3; n <= 5; n++ {
		run("plain", "123", TransformOptions{Loader: LoaderFile, Sourcefile: strings.Repeat("a", n) + "\\asset.txt"})
	}

	for _, loader := range []Loader{LoaderNone, LoaderCSS} {
		input := "/*! legal */ let a = 0"
		if loader == LoaderCSS {
			input = "/*! legal */ .red {color:red}"
		}
		for sm := SourceMapNone; sm <= SourceMapInlineAndExternal; sm++ {
			for legal := LegalCommentsDefault; legal <= LegalCommentsExternal; legal++ {
				run("plain", input, TransformOptions{Loader: loader, Sourcemap: sm, LegalComments: legal})
			}
		}
	}

	run("plain", "\xff\x00", TransformOptions{})
	run("plain", "let =", TransformOptions{Sourcefile: "dir/invalid.js"})
	run("plain", "{\"a\":1, \"a\":2}", TransformOptions{Loader: LoaderJSON})
	run("plain", "a {color:", TransformOptions{Loader: LoaderCSS})
	run("plain", "/*\xff*/ const x = '\\uD800'", TransformOptions{Sourcemap: SourceMapExternal})
	run("mangle", "foo.long_ + foo['a_'] + foo.keep_ + foo.used_ + foo.reserved_ + foo['\\uD800_']", TransformOptions{
		MangleProps: "_$", ReserveProps: "^reserved", MangleQuoted: MangleQuotedTrue,
		MangleCache: map[string]interface{}{"keep_": false, "used_": "z"},
	})
	run("cache-error", "let x = 1", TransformOptions{MangleCache: map[string]interface{}{"invalid_": "__proto__"}})
	run("parse-error", "const =", TransformOptions{MangleCache: map[string]interface{}{}})
	run("keep", "class Foo {}", TransformOptions{KeepNames: true, Target: ES5})
	run("jsx", "export default <><p>hi</p></>", TransformOptions{Loader: LoaderJSX, JSXFactory: "h", JSXFragment: "null"})
	run("jsx-auto", "export default <p/>", TransformOptions{Loader: LoaderJSX, JSX: JSXAutomatic, JSXDev: true, JSXImportSource: "lib", JSXSideEffects: true})
	run("jsx-preserve", "<h1>x</h1>", TransformOptions{Loader: LoaderJSX, JSX: JSXPreserve})
	run("tsconfig", "class A { x: number }", TransformOptions{Loader: LoaderTS, TsconfigRaw: "{\"compilerOptions\":{\"useDefineForClassFields\":false}}"})
	run("define", "debugger; debug: foo(); console.log('x'); pure(); alert(OBJ.x + X)", TransformOptions{
		Define: map[string]string{"OBJ": "{\"x\":2}", "X": "3"}, Pure: []string{"pure"}, Drop: DropConsole | DropDebugger,
		DropLabels: []string{"debug"}, TreeShaking: TreeShakingTrue, MinifySyntax: true,
	})
	run("global", "export let x = y ?? z", TransformOptions{Format: FormatIIFE, GlobalName: "window.app", Platform: PlatformNeutral,
		LineLimit: 16, Supported: map[string]bool{"nullish-coalescing": false}})
	run("override", "({x: 1, x: 2})", TransformOptions{LogOverride: map[string]LogLevel{"duplicate-object-key": LogLevelError}})
	run("invalid", "", TransformOptions{GlobalName: "1", MangleProps: "(", JSXFactory: "-", Supported: map[string]bool{"invalid": true}})
	run("timer", "let x = 1", TransformOptions{})

	previous := logger.API
	defer func() { logger.API = previous }()
	logger.API = logger.CLIAPI
	for _, legal := range []LegalComments{LegalCommentsInline, LegalCommentsLinked, LegalCommentsExternal} {
		run("cli", "/*! notice */ foo()", TransformOptions{LegalComments: legal})
	}
}

func encodeCache(entries map[string]interface{}) string {
	cache := "-"
	if entries != nil {
		parts := []string{}
		for k, v := range entries {
			value := "-"
			if s, ok := v.(string); ok {
				value = oh(s)
			}
			parts = append(parts, oh(k)+"="+value)
		}
		sort.Strings(parts)
		cache = strings.Join(parts, ",")
	}
	return cache
}
