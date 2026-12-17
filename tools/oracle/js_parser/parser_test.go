package js_parser

import (
	"bufio"
	"fmt"
	"math"
	"regexp"
	"strings"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

// Exercise Options.Equal as an incremental cache would, including options
// deliberately ignored by the Go comparison.
func oracleOptions(out *bufio.Writer) {
	files := func(name, alias string, loc int32, copy bool) config.Options {
		f := config.InjectedFile{DefineName: name, IsCopyLoader: copy}
		if alias != "" {
			f.Exports = []config.InjectableExport{{Alias: alias, Loc: logger.Loc{Start: loc}}}
		}
		return config.Options{InjectedFiles: []config.InjectedFile{f}}
	}
	re := regexp.MustCompile("x")
	items := []config.Options{
		{}, {OriginalTargetEnv: "es5"}, {UnsupportedJSFeatures: compat.ConstAndLet},
		{UnsupportedJSFeatureOverrides: compat.ConstAndLet}, {UnsupportedJSFeatureOverridesMask: compat.ConstAndLet},
		{ModuleTypeData: js_ast.ModuleTypeData{Type: js_ast.ModuleESM_MJS}}, {TS: config.TSOptions{Parse: true}},
		{Mode: config.ModeBundle}, {Platform: config.PlatformNode}, {OutputFormat: config.FormatIIFE},
		{LogPathStyle: logger.AbsPath}, {CodePathStyle: logger.AbsPath},
		{ASCIIOnly: true}, {KeepNames: true}, {MinifySyntax: true}, {MinifyIdentifiers: true}, {MinifyWhitespace: true},
		{OmitRuntimeForTests: true}, {OmitJSXRuntimeForTests: true}, {IgnoreDCEAnnotations: true},
		{TreeShaking: true}, {DropDebugger: true}, {MangleQuoted: true}, {JSX: config.JSXOptions{Parse: true}},
		{JSX: config.JSXOptions{Development: true, ImportSource: "x", Preserve: true, AutomaticRuntime: true, SideEffects: true}},
		{TSAlwaysStrict: &config.TSAlwaysStrict{}}, {TSAlwaysStrict: &config.TSAlwaysStrict{Value: true}},
		{TSAlwaysStrict: &config.TSAlwaysStrict{Name: "a"}}, {TSAlwaysStrict: &config.TSAlwaysStrict{Name: "a"}},
		{TSAlwaysStrict: &config.TSAlwaysStrict{Source: test.SourceForTest("abc")}},
		{MangleProps: re}, {ReserveProps: re}, {MangleProps: regexp.MustCompile("y")}, {ReserveProps: regexp.MustCompile("y")},
		{DropLabels: []string{"x"}}, {DropLabels: []string{"x", "y"}}, {DropLabels: []string{"y", "x"}},
		files("a", "", 0, false), files("a", "x", 0, false), files("b", "x", 0, false), files("a", "x", 1, false),
		files("a", "y", 0, false), files("a", "x", 0, true), {InjectedFiles: []config.InjectedFile{{Source: test.SourceForTest("x")}}},
	}
	for _, e := range []js_ast.E{&js_ast.ENull{}, &js_ast.EUndefined{}, &js_ast.EBoolean{}, &js_ast.EBoolean{Value: true}, &js_ast.ENumber{}, &js_ast.ENumber{Value: math.Copysign(0, -1)}, &js_ast.ENumber{Value: math.NaN()}, &js_ast.EString{Value: []uint16{0xd800}}, &js_ast.EString{Value: []uint16{0xd801}}, &js_ast.EBigInt{Value: "0x1"}, &js_ast.EBigInt{Value: "1"}} {
		items = append(items, config.Options{JSX: config.JSXOptions{Fragment: config.DefineExpr{Constant: e}}})
	}
	for _, s := range []string{"a", "b", "a"} {
		items = append(items, config.Options{JSX: config.JSXOptions{Factory: config.DefineExpr{Parts: []string{"UI", s}}}})
	}
	all := []Options{OptionsForYarnPnP()}
	for i := range items {
		all = append(all, OptionsFromConfig(&items[i]))
	}
	for i := range all {
		var b strings.Builder
		for j := range all {
			if all[i].Equal(&all[j]) {
				b.WriteByte('1')
			} else {
				b.WriteByte('0')
			}
		}
		oracleEmit(out, "options", fmt.Sprint(i), test.SourceForTest(""), b.String(), logger.NewDeferLog(logger.DeferLogAll, nil))
	}
}

func oracleParser(out *bufio.Writer) {
	oracleOptions(out)
	for flags := 0; flags < 32; flags++ {
		for _, input := range []string{"", "x", "abc a x z", "π 变量 𐐀", "a \\u0061 \\u{10400} x", "a /*\xff*/ b", "a\nb\n$foo", strings.Repeat("x", 257)} {
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			source := test.SourceForTest(input)
			if flags&1 != 0 {
				source.KeyPath.Text = "/dir/node_modules/x/file.js"
			}
			cfg := config.Options{MinifyWhitespace: flags&2 != 0}
			if flags&4 != 0 {
				cfg.MangleProps = regexp.MustCompile("x")
			}
			if flags&8 != 0 {
				cfg.ReserveProps = regexp.MustCompile("y")
			}
			if flags&16 != 0 {
				cfg.DropLabels = []string{"a", "b", "a"}
			}
			options := OptionsFromConfig(&cfg)
			p := newParser(log, source, js_lexer.NewLexer(log, source, options.ts), &options)
			var b strings.Builder
			fmt.Fprintf(&b, "%t/%t/%t/%t/%t/%d/%d/%d/%d/%d/%d", p.allowIn, p.exprComments != nil, p.shouldAddKeyComment, p.suppressWarningsAboutWeirdCode, p.options.defines != nil, len(p.dropLabelsMap), p.firstJSXElementLoc.Start, p.afterArrowBodyLoc.Start, len(p.scopesInOrder), p.scopesInOrder[0].loc.Start, p.currentScope.Kind)
			for _, r := range []struct{ s, i uint32 }{{p.promiseRef.SourceIndex, p.promiseRef.InnerIndex}, {p.regExpRef.SourceIndex, p.regExpRef.InnerIndex}, {p.bigIntRef.SourceIndex, p.bigIntRef.InnerIndex}, {p.importMetaRef.SourceIndex, p.importMetaRef.InnerIndex}, {p.superCtorRef.SourceIndex, p.superCtorRef.InnerIndex}, {p.weakMapRef.SourceIndex, p.weakMapRef.InnerIndex}, {p.weakSetRef.SourceIndex, p.weakSetRef.InnerIndex}} {
				fmt.Fprintf(&b, "/%x.%x", r.s, r.i)
			}
			for p.lexer.Token != js_lexer.TEndOfFile {
				r := p.storeNameInRef(p.lexer.Identifier)
				p.lexer.Next()
				fmt.Fprintf(&b, "/%x.%x=%x", r.SourceIndex, r.InnerIndex, p.loadNameFromRef(r))
			}
			oracleEmit(out, "init", fmt.Sprint(flags), source, b.String(), log)
		}
	}
	for _, t := range []js_ast.ModuleType{js_ast.ModuleUnknown, js_ast.ModuleESM_MJS, js_ast.ModuleESM_MTS, js_ast.ModuleESM_PackageJSON} {
		for n := 0; n < 81; n++ {
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			source := test.SourceForTest("export import.meta await import")
			cfg := config.Options{ModuleTypeData: js_ast.ModuleTypeData{Type: t, Source: &source, Range: logger.Range{Len: 1}}}
			options := OptionsFromConfig(&cfg)
			p := newParser(log, source, js_lexer.NewLexer(log, source, options.ts), &options)
			p.esmExportKeyword = logger.Range{Len: int32(n%3) - 1}
			p.esmImportMeta = logger.Range{Loc: logger.Loc{Start: 7}, Len: int32(n/3%3) - 1}
			p.topLevelAwaitKeyword = logger.Range{Loc: logger.Loc{Start: 19}, Len: int32(n/9%3) - 1}
			p.esmImportStatementKeyword = logger.Range{Loc: logger.Loc{Start: 25}, Len: int32(n/27%3) - 1}
			why, notes := p.whyESModule()
			log.AddErrorWithNotes(&p.tracker, logger.Range{}, "test", notes)
			oracleEmit(out, "esm", fmt.Sprintf("%d,%d", t, n), source, fmt.Sprint(why), log)
		}
	}
}
