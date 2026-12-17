// Additional oracle cases for api_impl.go (option validation, conversions,
// prettyPrintByteCount, formatMsgsImpl, analyzeMetafileImpl, stripDirPrefix).
package api

import (
	"encoding/hex"
	"fmt"
	"math"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

func oh(s string) string {
	return hex.EncodeToString([]byte(s))
}

func b2s(b bool) string {
	if b {
		return "1"
	}
	return "0"
}

func encodeMsgLocation(loc *logger.MsgLocation) string {
	if loc == nil {
		return ""
	}
	return strings.Join([]string{
		oh(loc.File.Abs),
		oh(loc.File.Rel),
		oh(loc.Namespace),
		fmt.Sprintf("%d", loc.Line),
		fmt.Sprintf("%d", loc.Column),
		fmt.Sprintf("%d", loc.Length),
		oh(loc.LineText),
		oh(loc.Suggestion),
	}, "/")
}

func encodeMsgData(d logger.MsgData) string {
	return oh(d.Text) + ":" + encodeMsgLocation(d.Location)
}

func encodeLogMsgs(msgs []logger.Msg) string {
	parts := make([]string, len(msgs))
	for i, m := range msgs {
		notes := make([]string, len(m.Notes))
		for j, n := range m.Notes {
			notes[j] = encodeMsgData(n)
		}
		parts[i] = strings.Join([]string{
			fmt.Sprintf("%d", m.Kind),
			fmt.Sprintf("%d", m.ID),
			oh(m.PluginName),
			encodeMsgData(m.Data),
			strings.Join(notes, "|"),
		}, ",")
	}
	return strings.Join(parts, ";")
}

// Used for functions whose Go implementation iterates a map and logs
// locationless errors (whose relative order in Go is random map order).
func encodeLogMsgsSorted(msgs []logger.Msg) string {
	parts := make([]string, len(msgs))
	for i, m := range msgs {
		notes := make([]string, len(m.Notes))
		for j, n := range m.Notes {
			notes[j] = encodeMsgData(n)
		}
		parts[i] = strings.Join([]string{
			fmt.Sprintf("%d", m.Kind),
			fmt.Sprintf("%d", m.ID),
			oh(m.PluginName),
			encodeMsgData(m.Data),
			strings.Join(notes, "|"),
		}, ",")
	}
	sort.Strings(parts)
	return strings.Join(parts, ";")
}

func emitValidateOracle(emit func(...string)) {
	emitPathTemplateCases(emit)
	emitEnumValidateCases(emit)
	emitFeaturesCases(emit)
	emitSupportedCases(emit)
	emitGlobalNameCases(emit)
	emitRegexCases(emit)
	emitExternalsCases(emit)
	emitAliasCases(emit)
	emitExtensionCases(emit)
	emitLoadersCases(emit)
	emitJSXExprCases(emit)
	emitDefinesCases(emit)
	emitLogOverridesCases(emit)
	emitPathCases(emit)
	emitOutputExtensionsCases(emit)
	emitBannerOrFooterCases(emit)
	emitKeepNamesCases(emit)
	emitConvertCases(emit)
	emitMangleCacheCases(emit)
	emitPrettyByteCountCases(emit)
	emitFormatMsgsCases(emit)
	emitAnalyzeMetafileCases(emit)
	emitStripDirPrefixCases(emit)
}

func emitPathTemplateCases(emit func(...string)) {
	run := func(tmpl string) {
		parts := validatePathTemplate(tmpl)
		enc := make([]string, len(parts))
		for i, p := range parts {
			enc[i] = fmt.Sprintf("%d:%s", p.Placeholder, oh(p.Data))
		}
		emit("path_template", oh(tmpl), strings.Join(enc, ";"))
	}

	hand := []string{
		"",
		"a",
		"foo/bar",
		`foo\bar\baz`,
		"[dir]",
		"[name]",
		"[hash]",
		"[ext]",
		"[dir]/[name]-[hash].[ext]",
		`[dir]\[name]\[hash]\[ext]`,
		"[dir][name][hash][ext]",
		"[",
		"foo[",
		"[name][",
		"[dir][hash][",
		"[[",
		"foo[[",
		"foo[x",
		"[]",
		"[unknown]",
		"[NAME]",
		"[dir ]",
		"[ dir]",
		"[dir]x[",
		"[[name]]",
		"[[[dir]]]",
		"[dir[name]]",
		"[na[name]me]",
		"[name][name][hash][hash]",
		"dir/[name]/sub/[ext]/[hash]/[dir]",
		"日本語/[name]-🚀-[hash]",
		strings.Repeat("a/", 64) + "[name]-[hash]",
		strings.Repeat("[", 32),
		strings.Repeat("[", 32) + "[name]",
	}
	for _, s := range hand {
		run(s)
	}

	// Generated combinations
	prefixes := []string{"", "out/", `a\b\`, "[", "[[", "[foo]", "pre-", "日本語/"}
	mids := []string{"[dir]", "[name]", "[hash]", "[ext]", "[bad]", "["}
	suffixes := []string{"", ".js", "/[hash]", "[", "[x", `\tail`}
	for i, p := range prefixes {
		for j, m := range mids {
			if (i+j)%2 == 0 {
				run(p + m + suffixes[(i*3+j)%len(suffixes)])
			}
			if (i*5+j)%3 == 0 {
				m2 := mids[(i+j+1)%len(mids)]
				run(p + m + "/" + m2 + suffixes[(i+j)%len(suffixes)])
			}
		}
	}
}

func emitEnumValidateCases(emit func(...string)) {
	for _, v := range []Platform{PlatformDefault, PlatformBrowser, PlatformNode, PlatformNeutral} {
		emit("val_platform", fmt.Sprintf("%d", v), fmt.Sprintf("%d", validatePlatform(v)))
	}
	for _, v := range []Format{FormatDefault, FormatIIFE, FormatCommonJS, FormatESModule} {
		emit("val_format", fmt.Sprintf("%d", v), fmt.Sprintf("%d", validateFormat(v)))
	}
	for _, v := range []SourceMap{SourceMapNone, SourceMapInline, SourceMapLinked, SourceMapExternal, SourceMapInlineAndExternal} {
		emit("val_sourcemap", fmt.Sprintf("%d", v), fmt.Sprintf("%d", validateSourceMap(v)))
	}
	for _, v := range []LegalComments{LegalCommentsDefault, LegalCommentsNone, LegalCommentsInline, LegalCommentsEndOfFile, LegalCommentsLinked, LegalCommentsExternal} {
		for _, bundle := range []bool{false, true} {
			emit("val_legal", fmt.Sprintf("%d", v), b2s(bundle), fmt.Sprintf("%d", validateLegalComments(v, bundle)))
		}
	}
	for _, v := range []StderrColor{ColorIfTerminal, ColorNever, ColorAlways} {
		emit("val_color", fmt.Sprintf("%d", v), fmt.Sprintf("%d", validateColor(v)))
	}
	for _, v := range []LogLevel{LogLevelSilent, LogLevelVerbose, LogLevelDebug, LogLevelInfo, LogLevelWarning, LogLevelError} {
		emit("val_loglevel", fmt.Sprintf("%d", v), fmt.Sprintf("%d", validateLogLevel(v)))
	}
	for _, v := range []LogStyle{LogStyleDefault, LogStyleClang, LogStyleVisualStudio} {
		emit("val_logstyle", fmt.Sprintf("%d", v), fmt.Sprintf("%d", validateLogStyle(v)))
	}
	for _, v := range []Charset{CharsetDefault, CharsetASCII, CharsetUTF8} {
		emit("val_ascii", fmt.Sprintf("%d", v), b2s(validateASCIIOnly(v)))
	}
	for _, v := range []Packages{PackagesDefault, PackagesBundle, PackagesExternal} {
		emit("val_extpkg", fmt.Sprintf("%d", v), b2s(validateExternalPackages(v)))
	}
	for _, v := range []TreeShaking{TreeShakingDefault, TreeShakingFalse, TreeShakingTrue} {
		for _, bundle := range []bool{false, true} {
			for _, f := range []Format{FormatDefault, FormatIIFE, FormatCommonJS, FormatESModule} {
				emit("val_treeshake", fmt.Sprintf("%d", v), b2s(bundle), fmt.Sprintf("%d", f), b2s(validateTreeShaking(v, bundle, f)))
			}
		}
	}
	for _, v := range []Loader{
		LoaderNone, LoaderBase64, LoaderBinary, LoaderCopy, LoaderCSS, LoaderDataURL,
		LoaderDefault, LoaderEmpty, LoaderFile, LoaderGlobalCSS, LoaderJS, LoaderJSON,
		LoaderJSX, LoaderLocalCSS, LoaderText, LoaderTS, LoaderTSX,
	} {
		emit("val_loader", fmt.Sprintf("%d", v), fmt.Sprintf("%d", validateLoader(v)))
	}
	for mask := uint8(0); mask < 8; mask++ {
		for _, flag := range []AbsPaths{AbsPaths(0), CodeAbsPath, LogAbsPath, MetafileAbsPath, CodeAbsPath | LogAbsPath} {
			emit("val_pathstyle", fmt.Sprintf("%d", mask), fmt.Sprintf("%d", flag), fmt.Sprintf("%d", extractPathStyle(AbsPaths(mask), flag)))
		}
	}
}

func emitFeaturesCases(emit func(...string)) {
	run := func(target Target, engines []Engine) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		jsF, cssF, prefixes, env := validateFeatures(log, target, engines)
		engEnc := make([]string, len(engines))
		for i, e := range engines {
			engEnc[i] = fmt.Sprintf("%d:%s", e.Name, oh(e.Version))
		}
		var ds []css_ast.D
		for d := range prefixes {
			ds = append(ds, d)
		}
		sort.Slice(ds, func(i, j int) bool { return ds[i] < ds[j] })
		prefEnc := make([]string, len(ds))
		for i, d := range ds {
			prefEnc[i] = fmt.Sprintf("%d:%d", d, prefixes[d])
		}
		emit("features",
			fmt.Sprintf("%d", target),
			strings.Join(engEnc, ";"),
			fmt.Sprintf("%d", jsF),
			fmt.Sprintf("%d", cssF),
			strings.Join(prefEnc, ","),
			oh(env),
			encodeLogMsgs(log.Done()),
		)
	}

	allTargets := []Target{
		DefaultTarget, ESNext, ES5, ES2015, ES2016, ES2017, ES2018, ES2019,
		ES2020, ES2021, ES2022, ES2023, ES2024, ES2025, ES2026,
	}
	for _, t := range allTargets {
		run(t, nil)
	}

	allEngines := []EngineName{
		EngineChrome, EngineDeno, EngineEdge, EngineFirefox, EngineHermes,
		EngineIE, EngineIOS, EngineNode, EngineOpera, EngineRhino, EngineSafari,
	}
	validVersions := []string{
		"0", "1", "10", "58", "80", "99", "120", "141",
		"0.0", "1.0", "14.1", "15.4", "16.2",
		"0.0.0", "1.2.3", "01.02.03", "18.12.0",
		"100-alpha", "100.1-beta.2", "100.1.2-rc.01.a",
		"9223372036854775807",
		"1.9223372036854775808.3",
		"1.2.9223372036854775808",
		"1.9223372036854775808-rc1",
	}
	for i, eng := range allEngines {
		run(DefaultTarget, []Engine{{Name: eng, Version: validVersions[i%len(validVersions)]}})
		run(DefaultTarget, []Engine{{Name: eng, Version: validVersions[(i+7)%len(validVersions)]}})
	}
	for _, v := range validVersions {
		run(DefaultTarget, []Engine{{Name: EngineChrome, Version: v}})
	}

	// Duplicate engine tie-breaking and ordering (tests CompareSemver(old, new) < 0 boundary!)
	dupPairs := [][2]string{
		{"9", "99"},
		{"99", "9"},
		{"99", "99"},
		{"1.0", "1"},
		{"1", "1.0"},
		{"1.0.0", "1"},
		{"1", "1.0.0"},
		{"1-alpha", "1"},
		{"1", "1-alpha"},
		{"1-alpha.1", "1-alpha.01"},
		{"1-alpha.01", "1-alpha.1"},
		{"1-alpha.2", "1-alpha.10"},
		{"1-alpha.10", "1-alpha.2"},
		{"1-alpha", "1-beta"},
		{"1-beta", "1-alpha"},
		{"80.0", "80.0.1"},
		{"80.0.1", "80.0"},
	}
	for _, pair := range dupPairs {
		run(DefaultTarget, []Engine{
			{Name: EngineChrome, Version: pair[0]},
			{Name: EngineChrome, Version: pair[1]},
		})
	}

	// Invalid versions
	invalidVersions := []string{
		"",
		"-1",
		"+1",
		"1.",
		".1",
		"1.2.",
		"1..2",
		"1.2.3.4",
		"1-",
		"1-a.",
		"1-.a",
		"1-a..b",
		"1-a-b",
		"1-a_b",
		"1+build",
		" 1",
		"1 ",
		"1\n",
		"v1",
		"abc",
		"9223372036854775808",
		"99999999999999999999999999999",
		"１",
		"1.日本語",
		"1-日本語",
		"\x00",
		"1\t2",
		`"quoted"`,
		strings.Repeat("9", 200),
		"1-" + strings.Repeat("a", 200),
	}
	for _, v := range invalidVersions {
		run(DefaultTarget, []Engine{{Name: EngineNode, Version: v}})
	}

	// Generated combinations of targets + multiple engines (valid + invalid)
	comboTargets := []Target{DefaultTarget, ESNext, ES5, ES2015, ES2020, ES2022, ES2026}
	comboVers := []string{"10", "58.1", "88.0.1", "120-beta.1", "bad", "15.4"}
	for ti, t := range comboTargets {
		for i := 0; i < 12; i++ {
			e1 := Engine{Name: allEngines[(ti+i)%len(allEngines)], Version: comboVers[(ti+i)%len(comboVers)]}
			e2 := Engine{Name: allEngines[(ti+i*3+1)%len(allEngines)], Version: comboVers[(ti+i*2+1)%len(comboVers)]}
			e3 := Engine{Name: allEngines[(ti+i*5+2)%len(allEngines)], Version: comboVers[(ti+i*3+2)%len(comboVers)]}
			run(t, []Engine{e1, e2, e3})
		}
	}
}

func emitSupportedCases(emit func(...string)) {
	run := func(m map[string]bool) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		jsf, jsm, cssf, cssm := validateSupported(log, m)
		keys := make([]string, 0, len(m))
		for k := range m {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		enc := make([]string, len(keys))
		for i, k := range keys {
			enc[i] = oh(k) + ":" + b2s(m[k])
		}
		emit("supported",
			strings.Join(enc, ";"),
			fmt.Sprintf("%d", jsf),
			fmt.Sprintf("%d", jsm),
			fmt.Sprintf("%d", cssf),
			fmt.Sprintf("%d", cssm),
			encodeLogMsgsSorted(log.Done()),
		)
	}

	run(nil)
	run(map[string]bool{})

	// Every JS feature and every CSS feature, both true and false
	jsNames := make([]string, 0, len(compat.StringToJSFeature))
	for k := range compat.StringToJSFeature {
		jsNames = append(jsNames, k)
	}
	sort.Strings(jsNames)
	for _, k := range jsNames {
		run(map[string]bool{k: true})
		run(map[string]bool{k: false})
	}

	cssNames := make([]string, 0, len(compat.StringToCSSFeature))
	for k := range compat.StringToCSSFeature {
		cssNames = append(cssNames, k)
	}
	sort.Strings(cssNames)
	for _, k := range cssNames {
		run(map[string]bool{k: true})
		run(map[string]bool{k: false})
	}

	// Invalid names and mixed combinations
	invalidNames := []string{
		"", "ARROW", "arrow ", " arrow", "unknown-feature", "es2020",
		"日本語", "\x00\n\t\"\\", strings.Repeat("x", 200),
	}
	for _, k := range invalidNames {
		run(map[string]bool{k: true})
		run(map[string]bool{k: false})
	}

	run(map[string]bool{
		"arrow":      false,
		"bigint":     true,
		"nesting":    false,
		"hwb":        true,
		"not-a-feat": true,
		"also-bad":   false,
	})
	allMix := map[string]bool{}
	for i, k := range jsNames {
		allMix[k] = i%2 == 0
	}
	for i, k := range cssNames {
		allMix[k] = i%2 == 1
	}
	run(allMix)
}

func emitGlobalNameCases(emit func(...string)) {
	run := func(text, path string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		res := validateGlobalName(log, text, path)
		ok := res != nil
		parts := make([]string, len(res))
		for i, p := range res {
			parts[i] = oh(p)
		}
		emit("global_name", oh(text), oh(path), b2s(ok), strings.Join(parts, ";"), encodeLogMsgs(log.Done()))
	}

	cases := [][2]string{
		{"", "(global name)"},
		{"foo", "(global name)"},
		{"foo.bar.baz", "(global name)"},
		{"this", "(define name)"},
		{"this.foo", "(define name)"},
		{"import.meta", "(define name)"},
		{"import.meta.env.MODE", "(define name)"},
		{`foo["bar"]['baz']`, "(global name)"},
		{"foo.class.default.return", "(pure name)"},
		{"$foo._bar123", "(global name)"},
		{"π.Δ.日本語", "(global name)"},
		{"  foo . bar  ", "(define name)"},
		{"123", "(global name)"},
		{"foo.", "(global name)"},
		{".foo", "(global name)"},
		{"foo..bar", "(global name)"},
		{"foo[]", "(global name)"},
		{"foo[1]", "(global name)"},
		{"foo['unclosed", "(global name)"},
		{"import", "(define name)"},
		{"import.foo", "(define name)"},
		{"class", "(pure name)"},
		{"foo bar", "(global name)"},
		{"\xff\xfe", "(global name)"},
		{"foo.\xff", "(define name)"},
		{strings.Repeat("a.", 50) + "z", "日本語パス"},
	}
	for _, c := range cases {
		run(c[0], c[1])
	}
}

func emitRegexCases(emit func(...string)) {
	run := func(what, value string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		re := validateRegex(log, what, value)
		emit("regex", oh(what), oh(value), b2s(re != nil), encodeLogMsgs(log.Done()))
	}

	cases := [][2]string{
		{"mangle props", ""},
		{"mangle props", "^_$"},
		{"mangle props", "[a-zA-Z0-9_]+"},
		{"reserve props", "(?i)^__"},
		{"mangle props", "("},
		{"reserve props", "["},
		{"mangle props", "*invalid"},
		{"mangle props", `\`},
		{"mangle props", "(?P<bad"},
		{"", "("},
		{"\"quoted\"\n\t", "(unclosed"},
		{"日本語", "[unclosed"},
		{"mangle props", strings.Repeat("(", 128)},
	}
	for _, c := range cases {
		run(c[0], c[1])
	}
}

type failingAbsFS struct {
	fs.FS
}

func (f failingAbsFS) Abs(path string) (string, bool) {
	if strings.Contains(path, "FAIL_ABS") {
		return "", false
	}
	return f.FS.Abs(path)
}

func makeTestFS(kind string) fs.FS {
	switch kind {
	case "unix":
		return failingAbsFS{fs.MockFS(nil, fs.MockUnix, "/project")}
	case "win":
		return failingAbsFS{fs.MockFS(nil, fs.MockWindows, `C:\project`)}
	case "star_cwd":
		return failingAbsFS{fs.MockFS(nil, fs.MockUnix, "/proj*dir")}
	default:
		panic("unknown fs kind: " + kind)
	}
}

func encodeExternalMatchers(m config.ExternalMatchers) string {
	var exact []string
	for k, v := range m.Exact {
		if v {
			exact = append(exact, oh(k))
		}
	}
	sort.Strings(exact)
	pats := make([]string, len(m.Patterns))
	for i, p := range m.Patterns {
		pats[i] = oh(p.Prefix) + ":" + oh(p.Suffix)
	}
	return strings.Join(exact, ",") + "|" + strings.Join(pats, ",")
}

func emitExternalsCases(emit func(...string)) {
	run := func(fsKind string, paths []string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		res := validateExternals(log, makeTestFS(fsKind), paths)
		inEnc := make([]string, len(paths))
		for i, p := range paths {
			inEnc[i] = oh(p)
		}
		emit("externals",
			fsKind,
			fmt.Sprintf("%d", len(paths)),
			strings.Join(inEnc, ";"),
			encodeExternalMatchers(res.PreResolve),
			encodeExternalMatchers(res.PostResolve),
			encodeLogMsgs(log.Done()),
		)
	}

	single := []string{
		"",
		"react",
		"react/dom",
		"@scope/pkg",
		".",
		"..",
		"./local",
		"../parent",
		"/abs/path",
		"*.png",
		"foo/*",
		"/abs/*.png",
		"./rel/*.css",
		"../up/*.js",
		"*",
		"**",
		"a*b*c",
		"./a*b*c",
		"./FAIL_ABS",
		"./FAIL_ABS/*",
		"/FAIL_ABS/x",
		`C:\abs\file.js`,
		`C:\abs\*.js`,
		"日本語/pkg",
		"./日本語/*.png",
	}
	for _, kind := range []string{"unix", "win"} {
		run(kind, nil)
		for _, p := range single {
			run(kind, []string{p})
		}
	}
	// Test cwd containing '*' for post-resolve wildcard guard
	run("star_cwd", []string{"./a/*.js", "/abs/*.js", "./a*b"})

	// Generated multi-path combinations
	for i := 0; i < len(single); i += 2 {
		batch := []string{
			single[i],
			single[(i+3)%len(single)],
			single[(i+7)%len(single)],
			single[(i+11)%len(single)],
		}
		run("unix", batch)
		if i%4 == 0 {
			run("win", batch)
		}
	}
}

func emitAliasCases(emit func(...string)) {
	run := func(fsKind string, m map[string]string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		valid := validateAlias(log, makeTestFS(fsKind), m)

		inKeys := make([]string, 0, len(m))
		for k := range m {
			inKeys = append(inKeys, k)
		}
		sort.Strings(inKeys)
		inEnc := make([]string, len(inKeys))
		for i, k := range inKeys {
			inEnc[i] = oh(k) + ":" + oh(m[k])
		}

		outKeys := make([]string, 0, len(valid))
		for k := range valid {
			outKeys = append(outKeys, k)
		}
		sort.Strings(outKeys)
		outEnc := make([]string, len(outKeys))
		for i, k := range outKeys {
			outEnc[i] = oh(k) + ":" + oh(valid[k])
		}

		emit("alias", fsKind, strings.Join(inEnc, ";"), strings.Join(outEnc, ";"), encodeLogMsgsSorted(log.Done()))
	}

	names := []string{
		"",
		"foo",
		"foo/bar",
		"foo/bar/baz",
		"@foo",
		"@foo/bar",
		"@foo/bar/baz",
		"./foo",
		"../foo",
		".",
		"..",
		"...",
		".foo",
		"/foo",
		"/",
		`C:\foo`,
		"C:/foo",
		"foo/",
		"@foo/",
		"foo//bar",
		"foo/./bar",
		"foo/../bar",
		"foo/.",
		"foo/..",
		"foo/bar..",
		"foo/..bar",
		"foo/.bar",
		`foo\bar`,
		"a/b/c/../d",
		"日本語/pkg",
		"foo\x00bar",
		strings.Repeat("a/", 30) + "b",
	}
	for _, kind := range []string{"unix", "win"} {
		run(kind, nil)
		for _, old := range names {
			run(kind, map[string]string{old: "replacement"})
		}
		run(kind, map[string]string{"foo": ""})
		run(kind, map[string]string{"/bad": ""})
	}

	// Generated multi-entry alias maps
	subs := []string{"./target.js", "other-pkg", "", "/abs/target.js", "日本語"}
	for i := 0; i < 24; i++ {
		m := map[string]string{}
		for j := 0; j < 4; j++ {
			k := names[(i*3+j*7)%len(names)]
			v := subs[(i+j)%len(subs)]
			m[k] = v
		}
		kind := "unix"
		if i%3 == 0 {
			kind = "win"
		}
		run(kind, m)
	}
}

func emitExtensionCases(emit func(...string)) {
	exts := []string{
		"", ".", "..", "...", ".a", ".js", ".module.css", "js", "a.", ".a.",
		".", "a", ".1", "..a", ".a..b", ".日本語", ".🚀", ".\x00", "." + strings.Repeat("x", 100),
	}
	for _, ext := range exts {
		emit("is_valid_ext", oh(ext), b2s(isValidExtension(ext)))
	}

	runOrder := func(order []string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		res := validateResolveExtensions(log, order)
		isNil := order == nil
		inEnc := make([]string, len(order))
		for i, s := range order {
			inEnc[i] = oh(s)
		}
		outEnc := make([]string, len(res))
		for i, s := range res {
			outEnc[i] = oh(s)
		}
		emit("resolve_exts", b2s(isNil), fmt.Sprintf("%d", len(order)), strings.Join(inEnc, ";"), strings.Join(outEnc, ";"), encodeLogMsgs(log.Done()))
	}

	runOrder(nil)
	runOrder([]string{})
	runOrder([]string{".js", ".ts"})
	runOrder([]string{".js", "", ".", "..", ".a.", "no-dot", ".jsx"})
	for _, ext := range exts {
		runOrder([]string{ext})
	}
}

func emitLoadersCases(emit func(...string)) {
	run := func(m map[string]Loader) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		res := validateLoaders(log, m)

		inKeys := make([]string, 0, len(m))
		for k := range m {
			inKeys = append(inKeys, k)
		}
		sort.Strings(inKeys)
		inEnc := make([]string, len(inKeys))
		for i, k := range inKeys {
			inEnc[i] = fmt.Sprintf("%s:%d", oh(k), m[k])
		}

		outKeys := make([]string, 0, len(res))
		for k := range res {
			outKeys = append(outKeys, k)
		}
		sort.Strings(outKeys)
		outEnc := make([]string, len(outKeys))
		for i, k := range outKeys {
			outEnc[i] = fmt.Sprintf("%s:%d", oh(k), res[k])
		}

		emit("loaders", strings.Join(inEnc, ";"), strings.Join(outEnc, ";"), encodeLogMsgsSorted(log.Done()))
	}

	run(nil)
	run(map[string]Loader{})
	allLoaders := []Loader{
		LoaderNone, LoaderBase64, LoaderBinary, LoaderCopy, LoaderCSS, LoaderDataURL,
		LoaderDefault, LoaderEmpty, LoaderFile, LoaderGlobalCSS, LoaderJS, LoaderJSON,
		LoaderJSX, LoaderLocalCSS, LoaderText, LoaderTS, LoaderTSX,
	}
	extPool := []string{
		"", ".js", ".ts", ".png", ".svg", ".module.css", ".custom.ext",
		".", "..", "png", ".png.", ".日本語",
	}
	for i, l := range allLoaders {
		run(map[string]Loader{extPool[i%len(extPool)]: l})
	}
	for _, ext := range extPool {
		run(map[string]Loader{ext: LoaderText})
	}
	// Generated multi-entry loader maps
	for i := 0; i < 24; i++ {
		m := map[string]Loader{}
		for j := 0; j < 4; j++ {
			ext := extPool[(i+j*3)%len(extPool)]
			ldr := allLoaders[(i*5+j*2)%len(allLoaders)]
			m[ext] = ldr
		}
		run(m)
	}
}

func encodeDefineConstant(c js_ast.E) string {
	if c == nil {
		return "none"
	}
	switch v := c.(type) {
	case *js_ast.EUndefined:
		return "undef"
	case *js_ast.ENull:
		return "null"
	case *js_ast.EBoolean:
		return "bool:" + b2s(v.Value)
	case *js_ast.ENumber:
		return fmt.Sprintf("num:%016x", math.Float64bits(v.Value))
	case *js_ast.EString:
		return "str:" + oh(helpers.UTF16ToString(v.Value))
	case *js_ast.EBigInt:
		return "bigint:" + oh(v.Value)
	default:
		return fmt.Sprintf("other:%T", c)
	}
}

func encodeDefineExpr(expr *config.DefineExpr) string {
	if expr == nil {
		return "nil"
	}
	parts := make([]string, len(expr.Parts))
	for i, p := range expr.Parts {
		parts[i] = oh(p)
	}
	idx := "none"
	if expr.InjectedDefineIndex.IsValid() {
		idx = fmt.Sprintf("%d", expr.InjectedDefineIndex.GetIndex())
	}
	return encodeDefineConstant(expr.Constant) + "/" + strings.Join(parts, ",") + "/" + idx
}

func emitJSXExprCases(emit func(...string)) {
	run := func(text, name string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		expr := validateJSXExpr(log, text, name)
		emit("jsx_expr", oh(text), oh(name), encodeDefineExpr(&expr), encodeLogMsgs(log.Done()))
	}

	texts := []string{
		"",
		"h",
		"React.createElement",
		"React.Fragment",
		"this",
		"this.h",
		"import.meta",
		"import.meta.h",
		"null",
		"true",
		"false",
		"0",
		"123",
		"-42.5",
		`"div"`,
		"123n",
		"{}",
		"[]",
		`{"a":1}`,
		"class",
		"import",
		"import.foo",
		"a.",
		".a",
		"a..b",
		"a()",
		"1 + 2",
		"日本語.要素",
		"\"bad\nstr\"",
	}
	for _, name := range []string{"factory", "fragment"} {
		for _, text := range texts {
			run(text, name)
		}
	}
}

func encodeDefineData(d config.DefineData) string {
	parts := make([]string, len(d.KeyParts))
	for i, p := range d.KeyParts {
		parts[i] = oh(p)
	}
	return fmt.Sprintf("%s#%d#%s", strings.Join(parts, "."), d.Flags, encodeDefineExpr(d.DefineExpr))
}

func emitDefinesCases(emit func(...string)) {
	run := func(
		apiKind logger.APIKind,
		defines map[string]string,
		pureFns []string,
		platform config.Platform,
		isBuildAPI bool,
		minify bool,
		drop Drop,
	) {
		prevAPI := logger.API
		logger.API = apiKind
		defer func() { logger.API = prevAPI }()

		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		processed, injected := validateDefines(log, defines, pureFns, platform, isBuildAPI, minify, drop)

		// Encode inputs
		dKeys := make([]string, 0, len(defines))
		for k := range defines {
			dKeys = append(dKeys, k)
		}
		sort.Strings(dKeys)
		dEnc := make([]string, len(dKeys))
		for i, k := range dKeys {
			dEnc[i] = oh(k) + ":" + oh(defines[k])
		}
		pEnc := make([]string, len(pureFns))
		for i, p := range pureFns {
			pEnc[i] = oh(p)
		}

		// Encode only non-default / interesting identifier_defines and dot_defines
		// (Wait: encode ALL of them? No, known globals has ~100 entries per case,
		// so let's encode all entries that differ from empty ProcessDefines(nil)!)
		base := config.ProcessDefines(nil)
		var diffIdents []string
		for k, v := range processed.IdentifierDefines {
			enc := encodeDefineData(v)
			if bv, ok := base.IdentifierDefines[k]; !ok || encodeDefineData(bv) != enc {
				diffIdents = append(diffIdents, oh(k)+"="+enc)
			}
		}
		sort.Strings(diffIdents)

		var diffDots []string
		for k, list := range processed.DotDefines {
			cur := make([]string, len(list))
			for i, d := range list {
				cur[i] = encodeDefineData(d)
			}
			sort.Strings(cur)
			bList := base.DotDefines[k]
			baseCur := make([]string, len(bList))
			for i, d := range bList {
				baseCur[i] = encodeDefineData(d)
			}
			sort.Strings(baseCur)
			if strings.Join(cur, "|") != strings.Join(baseCur, "|") {
				diffDots = append(diffDots, oh(k)+"="+strings.Join(cur, "|"))
			}
		}
		sort.Strings(diffDots)

		injEnc := make([]string, len(injected))
		for i, inj := range injected {
			kind := "other"
			switch inj.Data.(type) {
			case *js_ast.EObject:
				kind = "obj"
			case *js_ast.EArray:
				kind = "arr"
			}
			injEnc[i] = oh(inj.Name) + ":" + oh(inj.Source.Contents) + ":" + kind
		}

		emit("defines",
			fmt.Sprintf("%d", apiKind),
			strings.Join(dEnc, ";"),
			strings.Join(pEnc, ";"),
			fmt.Sprintf("%d", platform),
			b2s(isBuildAPI),
			b2s(minify),
			fmt.Sprintf("%d", drop),
			strings.Join(diffIdents, ";"),
			strings.Join(diffDots, ";"),
			strings.Join(injEnc, ";"),
			encodeLogMsgs(log.Done()),
		)
	}

	// Empty / browser NODE_ENV matrix
	for _, plat := range []config.Platform{config.PlatformBrowser, config.PlatformNode, config.PlatformNeutral} {
		for _, isBuild := range []bool{false, true} {
			for _, minify := range []bool{false, true} {
				for _, drop := range []Drop{0, DropConsole, DropDebugger, DropConsole | DropDebugger} {
					run(logger.GoAPI, nil, nil, plat, isBuild, minify, drop)
				}
			}
		}
	}

	// Browser NODE_ENV override subtleties (process vs process.env vs process.env.NODE_ENV)
	run(logger.GoAPI, map[string]string{"process": "{}"}, nil, config.PlatformBrowser, true, false, 0)
	run(logger.GoAPI, map[string]string{"process.env": "{}"}, nil, config.PlatformBrowser, true, false, 0)
	run(logger.GoAPI, map[string]string{"process.env": "{}"}, nil, config.PlatformBrowser, true, true, 0)
	run(logger.GoAPI, map[string]string{"process.env.NODE_ENV": `"custom"`}, nil, config.PlatformBrowser, true, true, 0)

	// Suspicious process.env.NODE_ENV warning across all 3 API kinds + non-suspicious (2 parts, literal)
	for _, apiKind := range []logger.APIKind{logger.GoAPI, logger.CLIAPI, logger.JSAPI} {
		run(apiKind, map[string]string{"process.env.NODE_ENV": "production"}, nil, config.PlatformBrowser, true, false, 0)
		run(apiKind, map[string]string{"process . env . NODE_ENV": "dev"}, nil, config.PlatformNode, false, false, 0)
		run(apiKind, map[string]string{"process.env.NODE_ENV": "a.b"}, nil, config.PlatformNode, false, false, 0)
		run(apiKind, map[string]string{"process.env.NODE_ENV": `"production"`}, nil, config.PlatformNode, false, false, 0)
	}

	// Various define values: primitives, chains, injected compound, invalid values, invalid keys
	run(logger.GoAPI, map[string]string{
		"A":         "1",
		"B":         "-2.5",
		"C":         "true",
		"D":         "false",
		"E":         "null",
		"F":         `"hello"`,
		"G":         "123n",
		"H":         "foo.bar",
		"I":         "this.x",
		"J":         "import.meta.url",
		"K":         `{"x": 1, "y": [2, 3]}`,
		"L":         `[1, "two", null]`,
		"M":         "not valid + expr",
		"N":         "",
		"123bad":    "1",
		"a.b":       "1",
		"a . b":     "2",
		"console":   "myConsole",
		"Object.is": "myIs",
	}, []string{"console", "foo.bar", "pureFn", "123badPure", "Object.is", "a.b"}, config.PlatformBrowser, true, true, DropConsole)

	// Generated combinations
	defKeys := []string{"X", "a.b", "c.b", "process.env.NODE_ENV", "console", "this.k", "bad key"}
	defVals := []string{"1", `"str"`, "true", "null", "ident", "a.b", `{"k":1}`, `[1,2]`, "1+2", ""}
	purePool := []string{"X", "a.b", "console", "f", "bad()"}
	for i := 0; i < 40; i++ {
		d := map[string]string{}
		for j := 0; j < 3; j++ {
			k := defKeys[(i+j*2)%len(defKeys)]
			v := defVals[(i*3+j*5)%len(defVals)]
			d[k] = v
		}
		p := []string{purePool[i%len(purePool)], purePool[(i+2)%len(purePool)]}
		plat := config.Platform(i % 3)
		drop := Drop(i % 4)
		run(logger.APIKind(i%3), d, p, plat, i%2 == 0, (i/2)%2 == 0, drop)
	}
}

func emitLogOverridesCases(emit func(...string)) {
	run := func(m map[string]LogLevel) {
		out := validateLogOverrides(m)
		inKeys := make([]string, 0, len(m))
		for k := range m {
			inKeys = append(inKeys, k)
		}
		sort.Strings(inKeys)
		inEnc := make([]string, len(inKeys))
		for i, k := range inKeys {
			inEnc[i] = fmt.Sprintf("%s:%d", oh(k), m[k])
		}

		outKeys := make([]uint8, 0, len(out))
		for k := range out {
			outKeys = append(outKeys, k)
		}
		sort.Slice(outKeys, func(i, j int) bool { return outKeys[i] < outKeys[j] })
		outEnc := make([]string, len(outKeys))
		for i, k := range outKeys {
			outEnc[i] = fmt.Sprintf("%d:%d", k, out[k])
		}
		emit("log_overrides", strings.Join(inEnc, ";"), strings.Join(outEnc, ";"))
	}

	run(nil)
	run(map[string]LogLevel{})
	run(map[string]LogLevel{"direct-eval": LogLevelSilent})
	run(map[string]LogLevel{"suspicious-define": LogLevelError})
	run(map[string]LogLevel{"package.json": LogLevelInfo})
	run(map[string]LogLevel{"tsconfig.json": LogLevelWarning})
	run(map[string]LogLevel{"unknown-id": LogLevelError, "": LogLevelDebug})
	run(map[string]LogLevel{
		"direct-eval":       LogLevelVerbose,
		"css-syntax-error":  LogLevelDebug,
		"empty-glob":        LogLevelInfo,
		"missing-source-map": LogLevelWarning,
		"package.json":      LogLevelError,
		"tsconfig.json":     LogLevelSilent,
		"nonexistent":       LogLevelError,
	})
}

func emitPathCases(emit func(...string)) {
	run := func(fsKind, relPath, pathKind string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		abs := validatePath(log, makeTestFS(fsKind), relPath, pathKind)
		emit("path", fsKind, oh(relPath), oh(pathKind), oh(abs), encodeLogMsgs(log.Done()))
	}

	for _, kind := range []string{"unix", "win"} {
		for _, p := range []string{"", "foo.js", "./a/b/../c.js", "/abs/file.js", "FAIL_ABS/x", "日本語/file.ts"} {
			run(kind, p, "outfile")
		}
	}
	run("unix", "FAIL_ABS", "entry point")
	run("win", `C:\foo\bar`, "outdir")
}

func emitOutputExtensionsCases(emit func(...string)) {
	run := func(m map[string]string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		js, css := validateOutputExtensions(log, m)
		keys := make([]string, 0, len(m))
		for k := range m {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		inEnc := make([]string, len(keys))
		for i, k := range keys {
			inEnc[i] = oh(k) + ":" + oh(m[k])
		}
		emit("out_exts", strings.Join(inEnc, ";"), oh(js), oh(css), encodeLogMsgsSorted(log.Done()))
	}

	run(nil)
	run(map[string]string{})
	run(map[string]string{".js": ".mjs"})
	run(map[string]string{".css": ".min.css"})
	run(map[string]string{".js": ".cjs", ".css": ".out.css"})
	run(map[string]string{".js": "bad"})
	run(map[string]string{".js": "."})
	run(map[string]string{".js": ".a."})
	run(map[string]string{".css": ""})
	run(map[string]string{".ts": ".js"})
	run(map[string]string{".ts": "bad"})
	run(map[string]string{"": ".js", ".html": ".."})
	run(map[string]string{".js": ".mjs", ".css": ".min.css", ".other": ".x"})
}

func emitBannerOrFooterCases(emit func(...string)) {
	run := func(name string, m map[string]string) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		js, css := validateBannerOrFooter(log, name, m)
		keys := make([]string, 0, len(m))
		for k := range m {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		inEnc := make([]string, len(keys))
		for i, k := range keys {
			inEnc[i] = oh(k) + ":" + oh(m[k])
		}
		emit("banner_footer", oh(name), strings.Join(inEnc, ";"), oh(js), oh(css), encodeLogMsgsSorted(log.Done()))
	}

	for _, name := range []string{"banner", "footer"} {
		run(name, nil)
		run(name, map[string]string{})
		run(name, map[string]string{"js": "/* js */"})
		run(name, map[string]string{"css": "/* css */"})
		run(name, map[string]string{"js": "// hi\xff\xfe", "css": "/* 日本語 */"})
		run(name, map[string]string{"html": "<!-- bad -->"})
		run(name, map[string]string{"": "empty", "JS": "caps", "js": "ok"})
	}
}

func emitKeepNamesCases(emit func(...string)) {
	run := func(keepNames bool, unsupported compat.JSFeature, origEnv string, mask compat.JSFeature) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		opts := config.Options{
			KeepNames:                         keepNames,
			UnsupportedJSFeatures:             unsupported,
			OriginalTargetEnv:                 origEnv,
			UnsupportedJSFeatureOverridesMask: mask,
		}
		validateKeepNames(log, &opts)
		emit("keep_names", b2s(keepNames), fmt.Sprintf("%d", unsupported), oh(origEnv), fmt.Sprintf("%d", mask), encodeLogMsgs(log.Done()))
	}

	envs := []string{"", `"es5"`, `"chrome50", "ie11"`}
	masks := []compat.JSFeature{0, compat.Arrow, compat.Arrow | compat.Bigint, compat.FunctionNameConfigurable}
	feats := []compat.JSFeature{0, compat.Arrow, compat.FunctionNameConfigurable, compat.FunctionNameConfigurable | compat.Arrow}
	for _, keep := range []bool{false, true} {
		for _, f := range feats {
			for _, env := range envs {
				for _, m := range masks {
					run(keep, f, env, m)
				}
			}
		}
	}
}

func encodePublicLocation(loc *Location) string {
	if loc == nil {
		return ""
	}
	return strings.Join([]string{
		oh(loc.File),
		oh(loc.Namespace),
		fmt.Sprintf("%d", loc.Line),
		fmt.Sprintf("%d", loc.Column),
		fmt.Sprintf("%d", loc.Length),
		oh(loc.LineText),
		oh(loc.Suggestion),
	}, "/")
}

func encodePublicMessages(msgs []Message) string {
	parts := make([]string, len(msgs))
	for i, m := range msgs {
		notes := make([]string, len(m.Notes))
		for j, n := range m.Notes {
			notes[j] = oh(n.Text) + ":" + encodePublicLocation(n.Location)
		}
		parts[i] = strings.Join([]string{
			oh(m.ID),
			oh(m.PluginName),
			oh(m.Text),
			encodePublicLocation(m.Location),
			strings.Join(notes, "|"),
		}, ",")
	}
	return strings.Join(parts, ";")
}

func emitConvertCases(emit func(...string)) {
	// 1. convertLocationToPublic & convertMessagesToPublic
	internalMsgs := []logger.Msg{
		{
			ID:         logger.MsgID_None,
			PluginName: "",
			Kind:       logger.Error,
			Data:       logger.MsgData{Text: "no loc error"},
		},
		{
			ID:         logger.MsgID_JS_DirectEval,
			PluginName: "my-plugin",
			Kind:       logger.Warning,
			Data: logger.MsgData{
				Text: "direct eval",
				Location: &logger.MsgLocation{
					File:       logger.PrettyPaths{Abs: "/abs/foo.js", Rel: "foo.js"},
					Namespace:  "file",
					Line:       10,
					Column:     4,
					Length:     6,
					LineText:   "eval(x)\xff",
					Suggestion: "indirect",
				},
			},
			Notes: []logger.MsgData{
				{Text: "note without loc"},
				{
					Text: "note with loc",
					Location: &logger.MsgLocation{
						File:      logger.PrettyPaths{Abs: "/abs/bar.js", Rel: "bar.js"},
						Namespace: "virtual",
						Line:      2,
						Column:    0,
						Length:    3,
						LineText:  "bar",
					},
				},
			},
		},
		{
			ID:   logger.MsgID_PackageJSON_InvalidSideEffects,
			Kind: logger.Warning,
			Data: logger.MsgData{Text: "pkg warn"},
		},
		{
			ID:   logger.MsgID_TSConfigJSON_Cycle,
			Kind: logger.Error,
			Data: logger.MsgData{Text: "tsconfig err"},
		},
		{
			ID:   logger.MsgID_None,
			Kind: logger.Info,
			Data: logger.MsgData{Text: "info msg"},
		},
	}

	for _, kind := range []logger.MsgKind{logger.Error, logger.Warning, logger.Info} {
		for _, style := range []logger.PathStyle{logger.RelPath, logger.AbsPath} {
			pub := convertMessagesToPublic(kind, internalMsgs, style)
			emit("conv_to_pub", fmt.Sprintf("%d", kind), fmt.Sprintf("%d", style), encodePublicMessages(pub))
		}
	}

	// 2. convertErrorsAndWarningsToInternal (exercises convertLocationToInternal, convertMessagesToInternal, sorting)
	errs := []Message{
		{ID: "direct-eval", PluginName: "p1", Text: "err b", Location: &Location{File: "b.js", Namespace: "", Line: 5, Column: 2, Length: 1, LineText: "x\xff", Suggestion: "y"}},
		{ID: "package.json", Text: "err no loc 1"},
		{ID: "tsconfig.json", Text: "err a", Location: &Location{File: "a.js", Namespace: "ns", Line: 10, Column: 1, Length: 2, LineText: "ab"}, Notes: []Note{{Text: "n1"}, {Text: "n2", Location: &Location{File: "n.js", Line: 1}}}},
		{ID: "unknown-id", Text: "err a early", Location: &Location{File: "a.js", Namespace: "", Line: 1, Column: 0}},
		{ID: "", Text: "same loc err", Location: &Location{File: "c.js", Line: 3, Column: 3}},
	}
	warns := []Message{
		{ID: "suspicious-define", Text: "warn no loc 1"},
		{ID: "", Text: "same loc warn", Location: &Location{File: "c.js", Line: 3, Column: 3}},
		{ID: "css-syntax-error", Text: "warn a", Location: &Location{File: "a.js", Line: 1, Column: 0}},
		{ID: "", Text: "err no loc 0"},
	}
	emit("conv_to_int", "both", encodeLogMsgs(convertErrorsAndWarningsToInternal(errs, warns)))
	emit("conv_to_int", "empty", encodeLogMsgs(convertErrorsAndWarningsToInternal(nil, nil)))
	emit("conv_to_int", "errs_only", encodeLogMsgs(convertErrorsAndWarningsToInternal(errs, nil)))
	emit("conv_to_int", "warns_only", encodeLogMsgs(convertErrorsAndWarningsToInternal(nil, warns)))
}

func emitMangleCacheCases(emit func(...string)) {
	run := func(m map[string]interface{}) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		cloned := cloneMangleCache(log, m)
		isNil := m == nil

		inKeys := make([]string, 0, len(m))
		for k := range m {
			inKeys = append(inKeys, k)
		}
		sort.Strings(inKeys)
		inEnc := make([]string, len(inKeys))
		for i, k := range inKeys {
			if s, ok := m[k].(string); ok {
				inEnc[i] = oh(k) + ":s:" + oh(s)
			} else {
				inEnc[i] = oh(k) + ":f:"
			}
		}

		outKeys := make([]string, 0, len(cloned))
		for k := range cloned {
			outKeys = append(outKeys, k)
		}
		sort.Strings(outKeys)
		outEnc := make([]string, len(outKeys))
		for i, k := range outKeys {
			if s, ok := cloned[k].(string); ok {
				outEnc[i] = oh(k) + ":s:" + oh(s)
			} else {
				outEnc[i] = oh(k) + ":f:"
			}
		}

		emit("mangle_cache", b2s(isNil), strings.Join(inEnc, ";"), b2s(cloned == nil), strings.Join(outEnc, ";"), encodeLogMsgsSorted(log.Done()))
	}

	run(nil)
	run(map[string]interface{}{})
	run(map[string]interface{}{"foo_": "a", "bar_": false})
	run(map[string]interface{}{"bad_": "__proto__"})
	run(map[string]interface{}{"__proto__": "ok"})
	run(map[string]interface{}{"a_": "x", "b_": "__proto__", "c_": false, "d_": "__proto__", "日本語_": ""})
}

func emitPrettyByteCountCases(emit func(...string)) {
	values := []int{
		-1025, -1024, -1023, -1, 0, 1, 2, 10, 512, 1022, 1023,
		1024, 1025, 1075, 1076, 1280, 1536, 1792, 2048, 2304, 2816,
		1024*10 - 1, 1024 * 10, 1024*100 + 512,
		1024*1024 - 52, 1024*1024 - 1, 1024 * 1024, 1024*1024 + 1,
		1024*1024*5/4, 1024*1024*3/2, 1024*1024*7/4,
		1024*1024*1024 - 1, 1024 * 1024 * 1024, 1024*1024*1024 + 1,
		1024*1024*1024*5/4, 1024*1024*1024*3/2, 1024*1024*1024*7/4,
		1024 * 1024 * 1024 * 10,
	}
	// Sweep around exact 1024 boundary and rounding steps
	for n := 1020; n <= 1130; n++ {
		values = append(values, n)
	}
	for _, n := range values {
		emit("pretty_bytes", fmt.Sprintf("%d", n), oh(prettyPrintByteCount(n)))
	}
}

func emitFormatMsgsCases(emit func(...string)) {
	msgs := []Message{
		{Text: "simple error"},
		{ID: "direct-eval", PluginName: "my-plugin", Text: "plugin warning", Location: &Location{
			File:       "src/app.js",
			Namespace:  "file",
			Line:       42,
			Column:     5,
			Length:     7,
			LineText:   "eval('x');",
			Suggestion: "(0, eval)",
		}},
		{ID: "package.json", Text: "unicode & tabs", Location: &Location{
			File:       "日本語/file.ts",
			Namespace:  "custom",
			Line:       100,
			Column:     6,
			Length:     4,
			LineText:   "0\t1\t23\t45\t678",
			Suggestion: "𝒷𝒶𝓇",
		}, Notes: []Note{
			{Text: "note without loc"},
			{Text: "note with loc", Location: &Location{
				File:       "other.js",
				Line:       1,
				Column:     2,
				Length:     3,
				LineText:   "let x = 1;",
				Suggestion: "const",
			}},
		}},
		{Text: "long line", Location: &Location{
			File:     "long.js",
			Line:     9,
			Column:   30,
			Length:   15,
			LineText: "012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI",
		}},
	}

	kinds := []MessageKind{ErrorMessage, WarningMessage}
	styles := []LogStyle{LogStyleDefault, LogStyleClang, LogStyleVisualStudio}
	widths := []int{0, 32, 80}
	for _, kind := range kinds {
		for _, style := range styles {
			for _, color := range []bool{false, true} {
				for _, w := range widths {
					opts := FormatMessagesOptions{
						TerminalWidth: w,
						Kind:          kind,
						Color:         color,
						LogStyle:      style,
					}
					formatted := formatMsgsImpl(msgs, opts)
					enc := make([]string, len(formatted))
					for i, s := range formatted {
						enc[i] = oh(s)
					}
					emit("format_msgs",
						fmt.Sprintf("%d", kind),
						fmt.Sprintf("%d", style),
						b2s(color),
						fmt.Sprintf("%d", w),
						strings.Join(enc, ";"),
					)
				}
			}
		}
	}
}

func emitAnalyzeMetafileCases(emit func(...string)) {
	run := func(meta string) {
		for _, color := range []bool{false, true} {
			for _, verbose := range []bool{false, true} {
				out := analyzeMetafileImpl(meta, AnalyzeMetafileOptions{Color: color, Verbose: verbose})
				emit("metafile", b2s(color), b2s(verbose), oh(meta), oh(out))
			}
		}
	}

	// Edge cases & invalid / degenerate metafiles
	edgeMetas := []string{
		"",
		"{",
		"null",
		"[]",
		"{}",
		`{"outputs": 123}`,
		`{"outputs": {}}`,
		`{"outputs": {"out.js.map": {"bytes": 100, "inputs": {"a.js": {"bytesInOutput": 50}}}}}`,
		`{"outputs": {"out.js": {"bytes": 100}}}`,
		`{"outputs": {"out.js": {"inputs": {"a.js": {"bytesInOutput": 50}}}}}`,
		`{"outputs": {"out.js": {"bytes": 100, "inputs": {"zero.js": {"bytesInOutput": 0}, "neg.js": {"bytesInOutput": -5}, "frac.js": {"bytesInOutput": 0.5}, "ok.js": {"bytesInOutput": 1}}}}}`,
		`{"outputs": {"zero.js": {"bytes": 0, "inputs": {"a.js": {"bytesInOutput": 10}, "b.js": {"bytesInOutput": 0.5}}}}}`,
		`{"outputs": {"neg.js": {"bytes": -10, "inputs": {"a.js": {"bytesInOutput": 5}}}}}`,
		// Ties in size (outputs and inputs) + unicode names
		`{"outputs": {
			"b.js": {"bytes": 200, "inputs": {"z.js": {"bytesInOutput": 100}, "a.js": {"bytesInOutput": 100}}},
			"a.js": {"bytes": 200, "inputs": {"日本語.js": {"bytesInOutput": 50}, "🚀.js": {"bytesInOutput": 50}}},
			"c.js.map": {"bytes": 9999, "inputs": {"x.js": {"bytesInOutput": 9999}}}
		}}`,
		// Duplicate keys in JSON (first wins)
		`{"outputs": {"out.js": {"bytes": 100, "bytes": 999, "inputs": {"a.js": {"bytesInOutput": 25}}}}}`,
		// Diamond & unequal-depth & cycle & duplicated imports
		`{
			"inputs": {
				"entry.js": {"imports": [{"path": "a.js"}, {"path": "b.js"}, {"path": "a.js"}]},
				"a.js": {"imports": [{"path": "shared.js"}, {"path": "deep1.js"}, {"path": "entry.js"}]},
				"b.js": {"imports": [{"path": "shared.js"}, {"path": "deep2.js"}]},
				"deep1.js": {"imports": [{"path": "deep2.js"}]},
				"deep2.js": {"imports": [{"path": "leaf.js"}, {"path": "a.js"}]},
				"shared.js": {"imports": []},
				"leaf.js": {"imports": []},
				"orphan.js": {"imports": [{"path": "leaf.js"}]}
			},
			"outputs": {
				"dist/out.js": {
					"bytes": 15360,
					"entryPoint": "entry.js",
					"inputs": {
						"entry.js": {"bytesInOutput": 1024},
						"a.js": {"bytesInOutput": 2048},
						"b.js": {"bytesInOutput": 2048},
						"shared.js": {"bytesInOutput": 4096},
						"deep1.js": {"bytesInOutput": 512},
						"deep2.js": {"bytesInOutput": 512},
						"leaf.js": {"bytesInOutput": 3000},
						"orphan.js": {"bytesInOutput": 100}
					}
				}
			}
		}`,
		// Multiple entry points + shared chunk (no entryPoint on chunk!) + missing-inputs entryPoint output
		`{
			"inputs": {
				"e1.js": {"imports": [{"path": "common.js"}, {"path": "only1.js"}]},
				"e2.js": {"imports": [{"path": "mid.js"}, {"path": "only2.js"}]},
				"mid.js": {"imports": [{"path": "common.js"}]},
				"common.js": {"imports": [{"path": "util.js"}]},
				"util.js": {"imports": []}
			},
			"outputs": {
				"dist/e1.js": {
					"bytes": 2097152,
					"entryPoint": "e1.js",
					"inputs": {
						"e1.js": {"bytesInOutput": 1048576},
						"only1.js": {"bytesInOutput": 524288},
						"common.js": {"bytesInOutput": 262144}
					}
				},
				"dist/e2.js": {
					"bytes": 500000,
					"entryPoint": "e2.js",
					"inputs": {
						"e2.js": {"bytesInOutput": 200000},
						"mid.js": {"bytesInOutput": 100000},
						"common.js": {"bytesInOutput": 100000},
						"util.js": {"bytesInOutput": 50000}
					}
				},
				"dist/chunk-ABC.js": {
					"bytes": 300000,
					"inputs": {
						"common.js": {"bytesInOutput": 200000},
						"util.js": {"bytesInOutput": 100000}
					}
				},
				"dist/e1.js.map": {
					"bytes": 999999,
					"inputs": {}
				}
			}
		}`,
	}
	for _, meta := range edgeMetas {
		run(meta)
	}

	// Generated multi-output, multi-input metafiles with shared/duplicated/deep imports
	for seed := 0; seed < 12; seed++ {
		numInputs := 4 + (seed % 5)
		numOutputs := 2 + (seed % 3)
		var sb strings.Builder
		sb.WriteString(`{"inputs":{`)
		for i := 0; i < numInputs; i++ {
			if i > 0 {
				sb.WriteByte(',')
			}
			fmt.Fprintf(&sb, `"src/mod_%d.js":{"imports":[`, i)
			firstImp := true
			for k := 0; k < 3; k++ {
				target := (i + 1 + ((seed + k) % 3)) % numInputs
				if target == i && seed%2 == 0 {
					continue
				}
				if !firstImp {
					sb.WriteByte(',')
				}
				firstImp = false
				fmt.Fprintf(&sb, `{"path":"src/mod_%d.js"}`, target)
				// Duplicate import edge occasionally
				if (seed+i+k)%5 == 0 {
					fmt.Fprintf(&sb, `,{"path":"src/mod_%d.js"}`, target)
				}
			}
			sb.WriteString(`]}`)
		}
		sb.WriteString(`},"outputs":{`)
		for o := 0; o < numOutputs; o++ {
			if o > 0 {
				sb.WriteByte(',')
			}
			outSize := 500 + ((seed*17 + o*31) % 50000)
			if o == 0 && seed%3 == 0 {
				outSize = 1024 * 1024 * (1 + seed%3)
			}
			fmt.Fprintf(&sb, `"out/bundle_%d.js":{"bytes":%d`, o, outSize)
			if o < numOutputs-1 || seed%2 == 0 {
				fmt.Fprintf(&sb, `,"entryPoint":"src/mod_%d.js"`, o%numInputs)
			}
			sb.WriteString(`,"inputs":{`)
			for i := 0; i < numInputs; i++ {
				if i > 0 {
					sb.WriteByte(',')
				}
				sz := ((seed*13 + o*7 + i*19) % 4) * (100 + i*250)
				if i == o%numInputs {
					sz += 50
				}
				fmt.Fprintf(&sb, `"src/mod_%d.js":{"bytesInOutput":%d}`, i, sz)
			}
			sb.WriteString(`}}`)
		}
		sb.WriteString(`}}`)
		run(sb.String())
	}
}

func emitStripDirPrefixCases(emit func(...string)) {
	cases := [][3]string{
		{"/foo/bar/baz", "", "/"},
		{"/foo/bar/baz", "/", "/"},
		{"/foo/bar/baz", "/foo", "/"},
		{"/foo/bar/baz", "/foo/", "/"},
		{"/foo/bar/baz", "/foo/bar", "/"},
		{"/foo/bar/baz", "/foo/bar/baz", "/"},
		{"/foo/bar//baz", "/foo/bar", "/"},
		{`C:\foo\bar\baz`, "", `\/`},
		{`C:\foo\bar\baz`, "C:", `\/`},
		{`C:\foo\bar\baz`, `C:\`, `\/`},
		{`C:\foo\bar\baz`, `C:\foo`, `\/`},
		{`C:\foo\bar\baz`, `C:\foo\bar`, `\/`},
		{`C:\foo\bar\baz`, `C:\foo\bar\baz`, `\/`},
		{`C:\foo\bar\\baz`, `C:\foo\bar`, `\/`},
		{`C:\foo\bar/baz`, `C:\foo\bar`, `\/`},
		{"/foo/bar", "/foo/ba", "/"},
		{"/foo/bar", "/fo", "/"},
		{`C:\foo\bar`, `C:\foo\ba`, `\/`},
		{`C:\foo\bar`, `C:\fo`, `\/`},
		{"C:/foo/bar", `C:\foo`, `\/`},
		{"", "", "/"},
		{"", "/", "/"},
		{"/", "/", "/"},
		{"/", "//", "/"},
		{"/a", "/a", "/"},
		{"/a/", "/a", "/"},
		{"/a/b", "/a", ""},
		{"/日本語/ファイル", "/日本語", "/"},
		{"/日本語/ファイル", "/日本語/", "/"},
		{"/日本語/ファイル", "/日本", "/"},
		{"/foo/bar", "/foo/bar/baz", "/"},
	}
	for _, c := range cases {
		res, ok := stripDirPrefix(c[0], c[1], c[2])
		emit("strip_dir", oh(c[0]), oh(c[1]), oh(c[2]), b2s(ok), oh(res))
	}
}


