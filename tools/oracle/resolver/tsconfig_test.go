// Differential tests for tsconfig_json.go. Strings are hex so byte paths,
// invalid UTF-8, empty strings, and a missing option remain distinguishable.
package resolver

import (
	"bufio"
	"fmt"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/cache"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/logger"
)

func tsDump(result *TSConfigJSON) string {
	if result == nil {
		return "-"
	}
	var out strings.Builder
	optional := func(s *string) string {
		if s == nil {
			return "-"
		}
		return oh(*s)
	}
	factory := func(parts []string) string {
		if parts == nil {
			return "-"
		}
		return oh(strings.Join(parts, "."))
	}
	strict := func(s *config.TSAlwaysStrict) string {
		if s == nil {
			return "-"
		}
		return fmt.Sprintf("%s:%t:%x:%d:%d", s.Name, s.Value, s.Source.KeyPath.Text, s.Range.Loc.Start, s.Range.Len)
	}
	fmt.Fprintf(&out, "%x,%s,%x", result.AbsPath, optional(result.BaseURL), result.BaseURLForPaths)
	if paths := result.Paths; paths != nil {
		fmt.Fprintf(&out, "@%x", paths.Source.KeyPath.Text)
		keys := make([]string, 0, len(paths.Map))
		for key := range paths.Map {
			keys = append(keys, key)
		}
		sort.Strings(keys)
		for _, key := range keys {
			fmt.Fprintf(&out, ";%x", key)
			for _, path := range paths.Map[key] {
				fmt.Fprintf(&out, "=%x:%d", path.Text, path.Loc.Start)
			}
		}
	}
	tk := result.tsTargetKey
	fmt.Fprintf(&out, ",%s:%x:%d:%d,%s,%s,%s", tk.LowerValue, tk.Source.KeyPath.Text, tk.Range.Loc.Start, tk.Range.Len, strict(result.TSStrict), strict(result.TSAlwaysStrict), strict(result.TSAlwaysStrictOrStrict()))
	j := result.JSXSettings
	fmt.Fprintf(&out, ",%d,%s,%s,%s", j.JSX, factory(j.JSXFactory), factory(j.JSXFragmentFactory), optional(j.JSXImportSource))
	s := result.Settings
	fmt.Fprintf(&out, ",%d,%d,%d,%d,%d,%d", s.ExperimentalDecorators, s.ImportsNotUsedAsValues, s.PreserveValueImports, s.Target, s.UseDefineForClassFields, s.VerbatimModuleSyntax)
	return out.String()
}

func oracleTSConfig(out *bufio.Writer) {
	source := func(path, contents string) logger.Source {
		return logger.Source{
			KeyPath:     logger.Path{Text: path, Namespace: "file"},
			PrettyPaths: logger.PrettyPaths{Abs: path, Rel: "tsconfig.json"},
			Contents:    contents,
		}
	}
	bases := map[string]string{
		"a":      `{"compilerOptions":{"baseUrl":"../base","target":"es5","jsx":"react","jsxFactory":"Pre.act","jsxFragmentFactory":"Pre.Frag","jsxImportSource":"preact","experimentalDecorators":true}}`,
		"b":      `{"compilerOptions":{"target":"ES2022","jsx":"react-jsxdev","useDefineForClassFields":false,"jsxImportSource":""}}`,
		"paths":  `{"compilerOptions":{"paths":{"@src/*":["${configDir}/src/*","./rel/*"]},"strict":true,"alwaysStrict":false,"importsNotUsedAsValues":"error","preserveValueImports":false,"verbatimModuleSyntax":true}}`,
		"more":   `{"compilerOptions":{"paths":{"other":["other"]},"alwaysStrict":true,"importsNotUsedAsValues":"remove","preserveValueImports":true,"verbatimModuleSyntax":false}}`,
		"raw":    `{"compilerOptions":{"jsxImportSource":"\ud800"}}`,
		"empty":  "{}",
		"broken": "{",
	}
	for _, name := range []string{"a", "b", "paths", "more", "raw", "empty", "broken"} {
		fmt.Fprintf(out, "ts-base\t%s\t%x\n", name, bases[name])
	}
	emit := func(kind fs.MockKind, path, contents string, inherit bool) {
		fileDir, configDir := "/work/lib", "/root/project"
		if kind == fs.MockWindows {
			fileDir, configDir = `C:\work\lib`, `C:\root\project`
		}
		mock := fs.MockFS(nil, kind, fileDir)
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		jsonCache := &cache.MakeCacheSet().JSONCache
		var calls strings.Builder
		var extends func(string, logger.Range) *TSConfigJSON
		if inherit {
			extends = func(name string, r logger.Range) *TSConfigJSON {
				fmt.Fprintf(&calls, "%x:%d:%d;", name, r.Loc.Start, r.Len)
				if base, ok := bases[name]; ok {
					return ParseTSConfigJSON(log, source("/base/"+name+".json", base), jsonCache, mock, "/base/dir", configDir, nil)
				}
				return nil
			}
		}
		result := ParseTSConfigJSON(log, source(path, contents), jsonCache, mock, fileDir, configDir, extends)
		fmt.Fprintf(out, "ts\t%d\t%x\t%x\t%x\t%t\t%x\t%s\t%s\t%s\n", kind, path, fileDir, configDir, inherit, contents, calls.String(), tsDump(result), oracleMessages(log.Done()))
	}
	test := func(contents string) { emit(fs.MockUnix, "/work/lib/tsconfig.json", contents, true) }
	options := func(body string) { test(`{"compilerOptions":{` + body + `}}`) }
	for _, input := range []string{
		"", "{}", "[]", "null", "true", "1", "{", "{incomplete", "\xff", "{\"compilerOptions\": {\"jsxFactory\":\"a\xffb\"}}",
		`{"compilerOptions":null}`, `{"compilerOptions":[1]}`, `{"compilerOptions":true}`, `{"compilerOptions":"foo"}`,
		"\ufeff{ // comment\n \"compilerOptions\": { /* jsx */ \"jsx\": \"React\", }, }",
		`{"extends":"a"}`, `{"extends":"unknown"}`, `{"extends":null}`, `{"extends":{}}`, `{"extends":["a",null,"b",{},true,"missing","empty"]}`,
		`{"extends":["b","a"]}`, `{"extends":["a","broken"]}`, `{"extends":["a","a","b","b"]}`, `{"extends":["\ud800","\u0061"]}`,
		`{"extends":["raw","a"]}`, `{"extends":["a","raw","empty"]}`, `{"extends":"raw","compilerOptions":{"jsxImportSource":"override"}}`,
		`{"extends":"a","compilerOptions":{"target":"bad","jsxFactory":"","jsxFragmentFactory":"bad-expression","jsx":"something","experimentalDecorators":false}}`,
	} {
		test(input)
	}
	emit(fs.MockUnix, "/work/lib/tsconfig.json", `{"extends":["a","b"]}`, false)
	emit(fs.MockUnix, "/work/node_modules/foo/tsconfig.json", `{"compilerOptions":{"target":"es4","jsxFactory":"@oops"}}`, true)
	for _, target := range []string{"", "es2", "es3", "es4", "ES5", "eS6", "es7", "es2014", "es2015", "es2016", "es2017", "es2018", "es2019", "es2020", "Es2021", "ES2022", "es2023", "es2024", "es2025", "es2026", "es2027", "esnext", "ESNext", "Next", "es999999999999999999999", "es2022 ", "\u0130"} {
		options(fmt.Sprintf(`"target":%q`, target))
	}
	for _, mode := range []string{"", "React", "react-native", "REACT-JSX", "REACT-JSXDEV", "preserve", "react-jsx-dev", "unknown"} {
		for _, dev := range []bool{false, true} {
			options(fmt.Sprintf(`"jsx":%q,"jsxDev":%t`, mode, dev))
		}
	}
	for _, name := range []string{"jsxFactory", "jsxFragmentFactory", "jsxImportSource"} {
		for _, value := range []string{"", "a", "_", "React.createElement", "foo.bar.baz", "default.𐐀π", "$x._", "foo.1", ".a", "a.", "a..b", "a-b", "a b", "\u200d", "a\u200d", "@scope/module", `\ud800`} {
			options(fmt.Sprintf(`"%s":"%s"`, name, value))
		}
	}
	for _, name := range []string{"baseUrl", "jsx", "jsxFactory", "jsxFragmentFactory", "jsxImportSource", "target", "experimentalDecorators", "useDefineForClassFields"} {
		for _, value := range []string{"true", "false", "null", "{}", "[]", "123", `"wrong"`} {
			options(fmt.Sprintf(`"%s":%s`, name, value))
		}
	}
	for _, path := range []string{"", ".", "..", "./src", "../lib", "//host/root", "/absolute", "C:/work", `D:\\root`, "before${configDir}", "${configDir", "${configDir}", "${configDir}/", "${configDir}a", "${configDir}sub/../src", "${configDir}/../src", `${configDir}\\src`, `\udfff`} {
		body := `{"compilerOptions":{"baseUrl":"` + path + `"}}`
		test(body)
		emit(fs.MockWindows, `C:\work\lib\tsconfig.json`, body, true)
	}

	for _, name := range []string{"alwaysStrict", "baseUrl", "experimentalDecorators", "importsNotUsedAsValues", "jsx", "jsxFactory", "jsxFragmentFactory", "jsxImportSource", "paths", "preserveValueImports", "strict", "target", "useDefineForClassFields", "verbatimModuleSyntax", "jsxDev", "targetES5", "Paths"} {
		test(fmt.Sprintf(`{"unknown":true,"%s":null,"baseUrl":"/"}`, name))
	}
	for _, name := range []string{"alwaysStrict", "strict", "importsNotUsedAsValues", "paths", "preserveValueImports", "verbatimModuleSyntax"} {
		for _, value := range []string{"true", "false", "null", "{}", "[]", "123", `"wrong"`} {
			options(fmt.Sprintf(`"%s":%s`, name, value))
		}
	}
	for _, imports := range []string{"remove", "preserve", "error", "ERROR", "", "\\ud800"} {
		for _, strict := range []bool{true, false} {
			for _, always := range []bool{true, false} {
				options(fmt.Sprintf(`"strict":%t,"alwaysStrict":%t,"importsNotUsedAsValues":"%s","preserveValueImports":%t,"verbatimModuleSyntax":%t`, strict, always, imports, always, strict))
			}
		}
	}
	for _, input := range []string{
		`{"extends":["paths","a","empty"]}`,
		`{"extends":["a","paths","empty","b"]}`,
		`{"extends":["paths","more","missing","empty"]}`,
		`{"extends":["paths","more","paths"]}`,
		`{"extends":"paths","compilerOptions":{"baseUrl":"${configDir}/project","target":"es3","strict":false,"alwaysStrict":true,"importsNotUsedAsValues":"Remove","verbatimModuleSyntax":false,"preserveValueImports":true}}`,
		`{"extends":"paths","compilerOptions":{"paths":{},"alwaysStrict":false}}`,
		`{"extends":"paths","compilerOptions":{"paths":"bad","strict":null}}`,
		`{"extends":"more","compilerOptions":{"paths":{"*":["generated/*"]}}}`,
		`{"extends":"paths","extends":"more","target":"ES3","strict":true}`,
		`{"strict":true,"compilerOptions":{"target":"es5","target":"ES2022","strict":true,"strict":false,"baseUrl":"foo","baseUrl":"/tmp"}}`,
		`{"compilerOptions":{"strict":false},"compilerOptions":{"alwaysStrict":true}}`,
		`{"compilerOptions":{"\u0073trict":  true, "always\u0053trict":false,"\u0074arget":"ES6"}}`,
		`{"compilerOptions":{"strict":true, "paths":{"a":["first","second"], "a":["third"]}}}`,
		`{"compilerOptions":{"paths":{"*":["*","generated/*"],"empty":[],"invalid":[1,null,[],false],"other":[1,"",true,"ok",[],{}]}}}`,
		`{"compilerOptions":{"paths":{"a**":["bad"],"*b*":"bad","**":"bad","b":["**","a*b*","ok","ok*"]}}}`,
		`{"compilerOptions":{"paths":{"a":true,"b":false,"c":"bad","d":1,"e":null,"f":{}}}}`,
		`{"compilerOptions":{"paths":{"":[":","./",".","..","/","..\\","./dir","*"],"\ud800":["\ud800","\udfff","*/\ud800"]}}}`,
		`{"compilerOptions":{"target":"es4","jsxFactory":"oops.","jsxFragmentFactory":"#1","importsNotUsedAsValues":"nope","paths":{"*":["**"]}},"jsx":"React","target":"es6"}`,
		"{\n  \"compilerOptions\": {\n    \"strict\":\n   false,\n    \"alwaysStrict\": /*comment*/ true,\n    \"paths\":{\n     \"*\": [\"α😀*\", \"x**\"]\n    },\n  },\n  \"strict\":true\n}",
		`{"compilerOptions":{"paths":{"odd":["` + strings.Repeat("x", 8192) + `*"]}}}`,
	} {
		test(input)
	}
	for _, path := range []string{"${configDir", "${configDir}", "${configDir}*", "${configDir}/*", "${configDir}/../foo/*", `${configDir}\\src\\*`, "${CONFIGDIR}/abc", "x${configDir}", "${configDir}/${configDir}/*"} {
		body := `{"extends":"a","compilerOptions":{"paths":{"alias/*":["` + path + `"]}}}`
		test(body)
		emit(fs.MockWindows, `C:\work\lib\tsconfig.json`, body, true)
	}

	// Also check applyExtendedConfig on target ranges that are impossible to
	// construct via parsing, including both sides of the zero-length boundary.
	for _, length := range []int32{-1, 0, 1, 2, 2147483647} {
		derived := TSConfigJSON{tsTargetKey: tsTargetKey{LowerValue: "before"}}
		base := TSConfigJSON{tsTargetKey: tsTargetKey{LowerValue: "after", Range: logger.Range{Len: length}}}
		derived.applyExtendedConfig(base)
		fmt.Fprintf(out, "ts-extend\t%d\t%s\n", length, tsDump(&derived))
	}
	noBase := func(text string, preinit bool) {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		src := source("/tsconfig.json", "[\n   \"text\"\n]")
		var tracker *logger.LineColumnTracker
		if preinit {
			t := logger.MakeLineColumnTracker(&src)
			tracker = &t
		}
		valid := isValidTSConfigPathNoBaseURLPattern(text, log, &src, &tracker, logger.Loc{Start: 5})
		fmt.Fprintf(out, "ts-path\t%x\t%t\t%t\t%t\t%s\n", text, preinit, valid, tracker != nil, oracleMessages(log.Done()))
	}
	for _, text := range []string{"", ".", "..", "...", "/", "\\", "//", "\\\\", "./", ".\\", "../", "..\\", "./a", ".\\a", "../a", "..\\a", "..a", ".a", "../..", ".../a", "./.", "foo", "foo/bar", "@", "@/pkg", "*", "a", "a:", "a:/", "A:\\", "a:/.", "A:foo", "z:\\foo", "Z:/foo", "@:/", "[:/", "_:/", "\x60:/", "{:/", "1:/", "/foo", "\\host\\foo", "./\x00", "..\\\xff", "\x00", "\xff", "é:/", "漢字"} {
		noBase(text, false)
		noBase(text, true)
	}
	// Exercise the four ASCII letter boundaries with both path separators,
	// together with every other possible first byte.
	for start := 0; start < 256; start++ {
		noBase(string([]byte{byte(start), ':', '/'}), false)
		noBase(string([]byte{byte(start), ':', '\\'}), false)
	}
}
