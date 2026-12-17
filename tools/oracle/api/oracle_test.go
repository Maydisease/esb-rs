// Writes golden data for the Rust port of "pkg/api" types, constants, methods,
// engine conversion table, and favicon data by running the real Go package.
// This is a test inside the Go package because convertEngineName and
// favicon_ico_gz are not exported.
// Generate with: tools/run_oracle.sh api pkg/api
package api

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"strings"
	"testing"
)

func TestZZOracle(t *testing.T) {
	outPath := os.Getenv("ORACLE_OUT")
	if outPath == "" {
		t.Fatal("ORACLE_OUT is not set")
	}
	f, err := os.Create(outPath)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	w := bufio.NewWriter(f)
	defer w.Flush()

	emit := func(fields ...string) {
		w.WriteString(strings.Join(fields, "\t"))
		w.WriteByte('\n')
	}
	oh := func(s string) string { return hex.EncodeToString([]byte(s)) }
	b2s := func(b bool) string {
		if b {
			return "1"
		}
		return "0"
	}

	// 1. Every enum constant and bit-flag constant with its exact numeric value.
	emitConst := func(typeName, constName string, value uint64) {
		emit("const", typeName, constName, fmt.Sprintf("%d", value))
	}

	// SourceMap
	emitConst("SourceMap", "SourceMapNone", uint64(SourceMapNone))
	emitConst("SourceMap", "SourceMapInline", uint64(SourceMapInline))
	emitConst("SourceMap", "SourceMapLinked", uint64(SourceMapLinked))
	emitConst("SourceMap", "SourceMapExternal", uint64(SourceMapExternal))
	emitConst("SourceMap", "SourceMapInlineAndExternal", uint64(SourceMapInlineAndExternal))

	// SourcesContent
	emitConst("SourcesContent", "SourcesContentInclude", uint64(SourcesContentInclude))
	emitConst("SourcesContent", "SourcesContentExclude", uint64(SourcesContentExclude))

	// LegalComments
	emitConst("LegalComments", "LegalCommentsDefault", uint64(LegalCommentsDefault))
	emitConst("LegalComments", "LegalCommentsNone", uint64(LegalCommentsNone))
	emitConst("LegalComments", "LegalCommentsInline", uint64(LegalCommentsInline))
	emitConst("LegalComments", "LegalCommentsEndOfFile", uint64(LegalCommentsEndOfFile))
	emitConst("LegalComments", "LegalCommentsLinked", uint64(LegalCommentsLinked))
	emitConst("LegalComments", "LegalCommentsExternal", uint64(LegalCommentsExternal))

	// JSX
	emitConst("JSX", "JSXTransform", uint64(JSXTransform))
	emitConst("JSX", "JSXPreserve", uint64(JSXPreserve))
	emitConst("JSX", "JSXAutomatic", uint64(JSXAutomatic))

	// Target
	emitConst("Target", "DefaultTarget", uint64(DefaultTarget))
	emitConst("Target", "ESNext", uint64(ESNext))
	emitConst("Target", "ES5", uint64(ES5))
	emitConst("Target", "ES2015", uint64(ES2015))
	emitConst("Target", "ES2016", uint64(ES2016))
	emitConst("Target", "ES2017", uint64(ES2017))
	emitConst("Target", "ES2018", uint64(ES2018))
	emitConst("Target", "ES2019", uint64(ES2019))
	emitConst("Target", "ES2020", uint64(ES2020))
	emitConst("Target", "ES2021", uint64(ES2021))
	emitConst("Target", "ES2022", uint64(ES2022))
	emitConst("Target", "ES2023", uint64(ES2023))
	emitConst("Target", "ES2024", uint64(ES2024))
	emitConst("Target", "ES2025", uint64(ES2025))
	emitConst("Target", "ES2026", uint64(ES2026))

	// Loader
	emitConst("Loader", "LoaderNone", uint64(LoaderNone))
	emitConst("Loader", "LoaderBase64", uint64(LoaderBase64))
	emitConst("Loader", "LoaderBinary", uint64(LoaderBinary))
	emitConst("Loader", "LoaderCopy", uint64(LoaderCopy))
	emitConst("Loader", "LoaderCSS", uint64(LoaderCSS))
	emitConst("Loader", "LoaderDataURL", uint64(LoaderDataURL))
	emitConst("Loader", "LoaderDefault", uint64(LoaderDefault))
	emitConst("Loader", "LoaderEmpty", uint64(LoaderEmpty))
	emitConst("Loader", "LoaderFile", uint64(LoaderFile))
	emitConst("Loader", "LoaderGlobalCSS", uint64(LoaderGlobalCSS))
	emitConst("Loader", "LoaderJS", uint64(LoaderJS))
	emitConst("Loader", "LoaderJSON", uint64(LoaderJSON))
	emitConst("Loader", "LoaderJSX", uint64(LoaderJSX))
	emitConst("Loader", "LoaderLocalCSS", uint64(LoaderLocalCSS))
	emitConst("Loader", "LoaderText", uint64(LoaderText))
	emitConst("Loader", "LoaderTS", uint64(LoaderTS))
	emitConst("Loader", "LoaderTSX", uint64(LoaderTSX))

	// Platform
	emitConst("Platform", "PlatformDefault", uint64(PlatformDefault))
	emitConst("Platform", "PlatformBrowser", uint64(PlatformBrowser))
	emitConst("Platform", "PlatformNode", uint64(PlatformNode))
	emitConst("Platform", "PlatformNeutral", uint64(PlatformNeutral))

	// Format
	emitConst("Format", "FormatDefault", uint64(FormatDefault))
	emitConst("Format", "FormatIIFE", uint64(FormatIIFE))
	emitConst("Format", "FormatCommonJS", uint64(FormatCommonJS))
	emitConst("Format", "FormatESModule", uint64(FormatESModule))

	// Packages
	emitConst("Packages", "PackagesDefault", uint64(PackagesDefault))
	emitConst("Packages", "PackagesBundle", uint64(PackagesBundle))
	emitConst("Packages", "PackagesExternal", uint64(PackagesExternal))

	// StderrColor
	emitConst("StderrColor", "ColorIfTerminal", uint64(ColorIfTerminal))
	emitConst("StderrColor", "ColorNever", uint64(ColorNever))
	emitConst("StderrColor", "ColorAlways", uint64(ColorAlways))

	// LogLevel
	emitConst("LogLevel", "LogLevelSilent", uint64(LogLevelSilent))
	emitConst("LogLevel", "LogLevelVerbose", uint64(LogLevelVerbose))
	emitConst("LogLevel", "LogLevelDebug", uint64(LogLevelDebug))
	emitConst("LogLevel", "LogLevelInfo", uint64(LogLevelInfo))
	emitConst("LogLevel", "LogLevelWarning", uint64(LogLevelWarning))
	emitConst("LogLevel", "LogLevelError", uint64(LogLevelError))

	// LogStyle
	emitConst("LogStyle", "LogStyleDefault", uint64(LogStyleDefault))
	emitConst("LogStyle", "LogStyleClang", uint64(LogStyleClang))
	emitConst("LogStyle", "LogStyleVisualStudio", uint64(LogStyleVisualStudio))

	// Charset
	emitConst("Charset", "CharsetDefault", uint64(CharsetDefault))
	emitConst("Charset", "CharsetASCII", uint64(CharsetASCII))
	emitConst("Charset", "CharsetUTF8", uint64(CharsetUTF8))

	// TreeShaking
	emitConst("TreeShaking", "TreeShakingDefault", uint64(TreeShakingDefault))
	emitConst("TreeShaking", "TreeShakingFalse", uint64(TreeShakingFalse))
	emitConst("TreeShaking", "TreeShakingTrue", uint64(TreeShakingTrue))

	// Drop
	emitConst("Drop", "DropNone", uint64(Drop(0)))
	emitConst("Drop", "DropConsole", uint64(DropConsole))
	emitConst("Drop", "DropDebugger", uint64(DropDebugger))

	// MangleQuoted
	emitConst("MangleQuoted", "MangleQuotedFalse", uint64(MangleQuotedFalse))
	emitConst("MangleQuoted", "MangleQuotedTrue", uint64(MangleQuotedTrue))

	// AbsPaths
	emitConst("AbsPaths", "AbsPathsNone", uint64(AbsPaths(0)))
	emitConst("AbsPaths", "CodeAbsPath", uint64(CodeAbsPath))
	emitConst("AbsPaths", "LogAbsPath", uint64(LogAbsPath))
	emitConst("AbsPaths", "MetafileAbsPath", uint64(MetafileAbsPath))

	// SideEffects
	emitConst("SideEffects", "SideEffectsTrue", uint64(SideEffectsTrue))
	emitConst("SideEffects", "SideEffectsFalse", uint64(SideEffectsFalse))

	// ResolveKind
	emitConst("ResolveKind", "ResolveNone", uint64(ResolveNone))
	emitConst("ResolveKind", "ResolveEntryPoint", uint64(ResolveEntryPoint))
	emitConst("ResolveKind", "ResolveJSImportStatement", uint64(ResolveJSImportStatement))
	emitConst("ResolveKind", "ResolveJSRequireCall", uint64(ResolveJSRequireCall))
	emitConst("ResolveKind", "ResolveJSDynamicImport", uint64(ResolveJSDynamicImport))
	emitConst("ResolveKind", "ResolveJSRequireResolve", uint64(ResolveJSRequireResolve))
	emitConst("ResolveKind", "ResolveCSSImportRule", uint64(ResolveCSSImportRule))
	emitConst("ResolveKind", "ResolveCSSComposesFrom", uint64(ResolveCSSComposesFrom))
	emitConst("ResolveKind", "ResolveCSSURLToken", uint64(ResolveCSSURLToken))

	// MessageKind
	emitConst("MessageKind", "ErrorMessage", uint64(ErrorMessage))
	emitConst("MessageKind", "WarningMessage", uint64(WarningMessage))

	// EngineName
	engineNames := []struct {
		name  string
		value EngineName
	}{
		{"EngineChrome", EngineChrome},
		{"EngineDeno", EngineDeno},
		{"EngineEdge", EngineEdge},
		{"EngineFirefox", EngineFirefox},
		{"EngineHermes", EngineHermes},
		{"EngineIE", EngineIE},
		{"EngineIOS", EngineIOS},
		{"EngineNode", EngineNode},
		{"EngineOpera", EngineOpera},
		{"EngineRhino", EngineRhino},
		{"EngineSafari", EngineSafari},
	}
	for _, e := range engineNames {
		emitConst("EngineName", e.name, uint64(e.value))
		c := convertEngineName(e.value)
		emit("engine", e.name, fmt.Sprintf("%d", e.value), fmt.Sprintf("%d", c), c.String(), b2s(c.IsBrowser()))
	}

	// 2. Bit-flag combinations for Drop and AbsPaths (including high bits / boundaries).
	flagVals := []uint8{0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 15, 0x80, 0xF8, 0xFC, 0xFF}
	for _, av := range flagVals {
		for _, bv := range flagVals {
			a := Drop(av)
			b := Drop(bv)
			emit("flags", "Drop",
				fmt.Sprintf("%d", av),
				fmt.Sprintf("%d", bv),
				fmt.Sprintf("%d", uint8(a|b)),
				fmt.Sprintf("%d", uint8(a&b)),
				fmt.Sprintf("%d", uint8(a&^b)),
				b2s((a&DropConsole) != 0),
				b2s((a&DropDebugger) != 0),
			)
		}
	}
	for _, av := range flagVals {
		for _, bv := range flagVals {
			a := AbsPaths(av)
			b := AbsPaths(bv)
			emit("flags", "AbsPaths",
				fmt.Sprintf("%d", av),
				fmt.Sprintf("%d", bv),
				fmt.Sprintf("%d", uint8(a|b)),
				fmt.Sprintf("%d", uint8(a&b)),
				fmt.Sprintf("%d", uint8(a&^b)),
				b2s((a&CodeAbsPath) != 0),
				b2s((a&LogAbsPath) != 0),
				b2s((a&MetafileAbsPath) != 0),
			)
		}
	}

	// 3. favicon_ico_gz exact length and bytes.
	emit("favicon", fmt.Sprintf("%d", len(favicon_ico_gz)), hex.EncodeToString(favicon_ico_gz))

	// 4. ContextError.Error() across boundaries (0, 1, 2, 3..10 errors) and diverse UTF-8 texts.
	emitContextError := func(texts []string, isNil bool) {
		var ce ContextError
		if !isNil {
			ce.Errors = make([]Message, len(texts))
			for i, text := range texts {
				ce.Errors[i] = Message{Text: text}
			}
		}
		hexTexts := make([]string, len(texts))
		for i, text := range texts {
			hexTexts[i] = oh(text)
		}
		emit("context_error", fmt.Sprintf("%d", len(texts)), strings.Join(hexTexts, ","), oh(ce.Error()))
	}

	// Boundary: 0 errors (nil slice and empty non-nil slice)
	emitContextError(nil, true)
	emitContextError([]string{}, false)

	// Boundary: 1 error with every ASCII byte (0x00..0x7f) and edge-case UTF-8 strings
	singleTexts := []string{
		"",
		" ",
		"\t\n\r",
		"Context creation failed",
		"Invalid option: \"outfile\"",
		"Cannot use both \"outfile\" and \"outdir\"",
		"line 1\nline 2\r\nline 3",
		"\x1b[31mred error\x1b[0m",
		"中文错误",
		"日本語エラー",
		"🎉🚀✨",
		"e\u0301",
		"\uFFFD",
		"\ufeffBOM error",
		"\u2028\u2029",
		strings.Repeat("a", 1024),
		strings.Repeat("エラー", 256),
	}
	for b := 0; b < 128; b++ {
		singleTexts = append(singleTexts, string([]byte{byte(b)}))
	}
	for _, s := range singleTexts {
		emitContextError([]string{s}, false)
	}

	// Boundary: 2 errors (pairs verifying only Errors[0].Text is returned, even if empty)
	pairSamples := []string{
		"",
		"first error",
		"second error",
		"Context creation failed",
		"\x00",
		"line\nbreak",
		"\"quoted\" \\path\\",
		"中文",
		"🔥",
		"\uFFFD",
		"a",
		"b",
		"   ",
		"error with\ttab",
		strings.Repeat("x", 64),
		"end",
	}
	for _, a := range pairSamples {
		for _, b := range pairSamples {
			emitContextError([]string{a, b}, false)
		}
	}

	// Multi-error cases: 3..10 errors
	for n := 3; n <= 10; n++ {
		for offset := 0; offset < len(pairSamples); offset++ {
			texts := make([]string, n)
			for i := 0; i < n; i++ {
				texts[i] = pairSamples[(offset+i)%len(pairSamples)]
			}
			emitContextError(texts, false)
		}
	}

	// 5. Option validation, conversion, summary, formatting, metafile, stripDirPrefix
	emitValidateOracle(emit)
	buildOptionsCases(w)
	publicBuildCases(w)
	t.Setenv("npm_config_user_agent", "yarn/1.2")
	streamCases(w)
	transformCases(w)
	pluginCases(w)
}
