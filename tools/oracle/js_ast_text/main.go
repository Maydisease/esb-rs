package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"regexp"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func escapeDump(s string) string {
	var sb strings.Builder
	sb.Grow(len(s) + len(s)/16)
	for i := 0; i < len(s); i++ {
		switch s[i] {
		case '\\':
			sb.WriteString(`\\`)
		case '\n':
			sb.WriteString(`\n`)
		default:
			sb.WriteByte(s[i])
		}
	}
	return sb.String()
}

func parseOptions(header string) config.Options {
	opts := config.Options{OmitRuntimeForTests: true}
	if header == "default" || header == "" {
		return opts
	}
	for _, part := range strings.Split(header, ",") {
		switch {
		case part == "ts":
			opts.TS.Parse = true
		case part == "jsx=preserve":
			opts.JSX.Parse = true
			opts.JSX.Preserve = true
		case part == "jsx=transform":
			opts.JSX.Parse = true
		case part == "jsx=automatic":
			opts.JSX.Parse = true
			opts.JSX.AutomaticRuntime = true
			opts.OmitJSXRuntimeForTests = true
		case part == "minify":
			opts.MinifySyntax = true
			opts.MinifyIdentifiers = true
			opts.MinifyWhitespace = true
		case part == "minify_syntax":
			opts.MinifySyntax = true
		case part == "minify_id":
			opts.MinifyIdentifiers = true
		case strings.HasPrefix(part, "es="):
			ver, err := strconv.Atoi(part[3:])
			if err != nil {
				panic("invalid es version: " + part)
			}
			opts.UnsupportedJSFeatures = compat.UnsupportedJSFeatures(map[compat.Engine]compat.Semver{
				compat.ES: {Parts: []int{ver}},
			})
		case part == "ascii":
			opts.ASCIIOnly = true
		case part == "ts_assign":
			opts.TS.Config.UseDefineForClassFields = config.False
		case part == "ts_exp_dec":
			opts.TS.Config.ExperimentalDecorators = config.True
		case part == "ts_no_ambig_lt":
			opts.TS.NoAmbiguousLessThan = true
		case part == "bundle":
			opts.Mode = config.ModeBundle
		case part == "tree_shaking":
			opts.TreeShaking = true
		case part == "keep_names":
			opts.KeepNames = true
		case part == "mangle_props":
			opts.MangleProps = regexp.MustCompile("_$")
		case part == "module_type=esm":
			opts.ModuleTypeData.Type = js_ast.ModuleESM_MJS
		case part == "module_type=cjs":
			opts.ModuleTypeData.Type = js_ast.ModuleCommonJS_CJS
		default:
			panic("unknown option: " + part)
		}
	}
	return opts
}

// Extra hand-picked cases covering features and option combinations that don't
// appear in the extracted js_parser_test.go / ts_parser_test.go helpers.
var extraCorpus = []corpusCase{
	{"minify", "function add(a, b) { const sum = a + b; return sum; } console.log(add(1, 2));"},
	{"minify_id", "export function f(alpha, beta) { let gamma = alpha * beta; return gamma; }"},
	{"bundle", "import def, { a, b as c } from './x'; import * as ns from './y'; import './z'; export { a, c as d }; export { p as q } from './w'; export * from './u'; export * as all from './v'; export default def(ns.k);"},
	{"bundle,tree_shaking", "import { used, unused } from './m'; /* @__PURE__ */ used(); /* @__PURE__ */ new used(1); /* @__PURE__ */ used`a${1}b`;"},
	{"bundle", "import('./dir/' + name + '.js'); require('./r/' + x + '.json');"},
	{"bundle", "import x from './a.json' with { type: 'json' }; import y from './b.json' assert { type: 'json' }; console.log(x, y);"},
	{"bundle", "import.defer('./a'); import.source('./b'); import(dyn, { with: { type: 'json' } });"},
	{"bundle", "try { require('./opt'); } catch { require.resolve('./opt2'); }"},
	{"mangle_props", "const o = { foo_: 1, bar: 2, /* @__KEY__ */ baz_: 3 }; console.log(o.foo_, o.bar, o['baz_']);"},
	{"keep_names", "const f = function() {}; class C {} export default () => {};"},
	{"default", "#!/usr/bin/env node\n'use strict';\n/*! legal comment */\n// normal\nconst x = /* expr */ 1;\n//# sourceMappingURL=out.js.map\n"},
	{"default", "await Promise.resolve(1); if (false) await 2;"},
	{"default", "using a = getA(); await using b = getB();"},
	{"default", "async function* gen(x = 1, ...r) { yield; yield x; yield* r; for await (const v of r) {} }"},
	{"es=2017", "async function f(xs) { for await (const x of xs) console.log(x); }"},
	{"es=2015", "class C extends B { static { this.x = 1; } #a = 1; static #b() {} get #c() { return 1; } set #c(v) {} accessor d = 2; }"},
	{"ts", "namespace N { export let a = 1; export namespace M { export const b = 2; } } namespace N { export let c = a + M.b; }"},
	{"ts", "enum E { A = 1, B = A + 1, C = 'hi', D = '' } enum E { F = A } console.log(E.A, E.C, E.F);"},
	{"ts", "export const enum CE { X = 10, Y = 'yes' } console.log(CE.X, CE.Y);"},
	{"ts", "import x = require('./x'); export = x;"},
	{"ts", "declare class DC { x: number; } interface I {} type T = number;"},
	{"ts,ts_exp_dec", "@dec class C { constructor(@p public a: number) {} @m method(@q b: string) {} @f field = 1; }"},
	{"ts", "@dec class C { @acc accessor x = 1; @meth m() {} @fld y = 2; }"},
	{"jsx=preserve", "const el = <Comp a={1} b='hi' {...props}>text{/* comment */}{}<child />{...rest}</Comp>; const frag = <>hello</>;"},
	{"jsx=automatic", "const el = <div id='a'>{x}<span>hi</span></div>; const frag = <><a /></>;"},
	{"default", "outer: for (let i = 0; i < 10; i++) { if (i === 1) continue outer; if (i === 5) break outer; }"},
	{"default", "with (obj) { a = 1; } do { x(); } while (y); while (z) w(); switch (k) { case 1: break; default: return; }"},
	{"default", "try { throw new Error(); } catch ({ message: m = 'x', ...rest }) {} finally { debugger; }"},
	{"default", "try {} catch {}"},
	{"default", "function f() { return [new.target, import.meta, typeof x, delete a.b, /abc/gi, 123n, `a${1}b`, tag`raw\\n${2}end`]; }"},
	{"module_type=esm", "export const a = 1;"},
	{"module_type=cjs", "exports.a = 1; module.exports.b = 2;"},
	{"default", "import {} from './empty'; import './bare';"},
	{"default", "let [a, , [b = 1], ...c] = arr; let { x, [k]: y = 2, 'q': z, ...r } = obj;"},
	{"default", "const o = { a, [k]: 1, ...s, get g() {}, set g(v) {}, async *m() {} };"},
	{"default", "a?.b?.c?.[0]?.(1, 2); (a?.b).c; eval('1');"},

	// Names with lone surrogates, which Go keeps as bytes that aren't UTF-8
	{"ts", "enum E { '\\uD800' = 1, '\\uD800_' = 'x', A = E['\\uD800'] } console.log(E['\\uD800'], E['\\uD800_'], E.A)"},
	{"ts", "export enum F { '\\uDFFF' = 2, 'a\\uD83D' = '\\uDE00' } namespace N { export enum G { '\\uD83D' = 3 } } console.log(F['\\uDFFF'], N.G['\\uD83D'])"},
	{"ts,minify_syntax", "const enum H { '\\uD800' = 1, '\\uD801' = 2 } console.log(H['\\uD800'] + H['\\uD801'])"},
}

func main() {
	out := bufio.NewWriterSize(os.Stdout, 1<<20)
	defer out.Flush()

	// Limit extracted corpus to a deterministic subset that keeps golden file
	// fast and reasonable in size while still covering every syntax feature,
	// OR include all valid ones. Let's check total count and invalid UTF-8 first!
	allCases := make([]corpusCase, 0, len(extractedCorpus)+len(extraCorpus))
	allCases = append(allCases, extraCorpus...)
	allCases = append(allCases, extractedCorpus...)

	emitted := 0
	skippedParseErr := 0
	skippedInvalidUTF8 := 0
	var invalidUTF8Samples []string

	for _, c := range allCases {
		opts := parseOptions(c.opts)
		log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
		tree, ok := js_parser.Parse(log, test.SourceForTest(c.src), js_parser.OptionsFromConfig(&opts))
		log.Done()
		if !ok {
			skippedParseErr++
			continue
		}
		dumped, badUTF8 := DumpAST(&tree)
		if len(badUTF8) > 0 {
			skippedInvalidUTF8++
			if len(invalidUTF8Samples) < 20 {
				invalidUTF8Samples = append(invalidUTF8Samples, fmt.Sprintf("opts=%s src=%q bad=%v", c.opts, c.src, badUTF8))
			}
			continue
		}
		fmt.Fprintf(out, "%s\t%s\t%s\n", c.opts, hex.EncodeToString([]byte(c.src)), escapeDump(dumped))
		emitted++
	}

	for _, sc := range syntheticCases() {
		dumped, badUTF8 := DumpAST(&sc.tree)
		if len(badUTF8) > 0 {
			fmt.Fprintf(os.Stderr, "synthetic case %s had invalid UTF-8: %v\n", sc.name, badUTF8)
			os.Exit(1)
		}
		fmt.Fprintf(out, "synthetic\t%s\t%s\n", hex.EncodeToString([]byte(sc.name)), escapeDump(dumped))
		emitted++
	}

	if skippedInvalidUTF8 > 0 {
		fmt.Fprintf(os.Stderr, "NOTE: %d cases skipped due to invalid UTF-8 in Go string fields:\n", skippedInvalidUTF8)
		for _, s := range invalidUTF8Samples {
			fmt.Fprintf(os.Stderr, "  %s\n", s)
		}
	}
	fmt.Fprintf(os.Stderr, "Emitted %d cases (skipped %d parse errors, %d invalid UTF-8)\n", emitted, skippedParseErr, skippedInvalidUTF8)
}
