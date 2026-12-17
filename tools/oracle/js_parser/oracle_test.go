// Golden data for the standalone parsers. This runs inside js_parser to
// exercise isValidJSON too. Regenerate it with tools/run_oracle.sh js_parser.
package js_parser

import (
	"bufio"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func oracleUTF16(b *strings.Builder, text []uint16) {
	for i, c := range text {
		if i > 0 {
			b.WriteByte('.')
		}
		fmt.Fprintf(b, "%x", c)
	}
}

// Based on tools/oracle/js_ast/helpers.go. Include end locations, line
// layout and the locations and flags of individual properties.
func oracleExpr(b *strings.Builder, expr js_ast.Expr) {
	fmt.Fprintf(b, "%d:", expr.Loc.Start)
	switch e := expr.Data.(type) {
	case nil:
		b.WriteString("missing")
	case *js_ast.ENull:
		b.WriteString("null")
	case *js_ast.EBoolean:
		fmt.Fprintf(b, "bool(%t)", e.Value)
	case *js_ast.ENumber:
		fmt.Fprintf(b, "num(%016x)", math.Float64bits(e.Value))
	case *js_ast.EBigInt:
		fmt.Fprintf(b, "big(%s)", e.Value)
	case *js_ast.EString:
		b.WriteString("str(")
		oracleUTF16(b, e.Value)
		b.WriteByte(')')
	case *js_ast.EArray:
		fmt.Fprintf(b, "array(%d,%t", e.CloseBracketLoc.Start, e.IsSingleLine)
		for _, item := range e.Items {
			b.WriteByte(',')
			oracleExpr(b, item)
		}
		b.WriteByte(')')
	case *js_ast.EObject:
		fmt.Fprintf(b, "object(%d,%t", e.CloseBraceLoc.Start, e.IsSingleLine)
		for _, p := range e.Properties {
			fmt.Fprintf(b, ",%d:prop(%d,%d,", p.Loc.Start, p.Kind, p.Flags)
			oracleExpr(b, p.Key)
			b.WriteByte(',')
			oracleExpr(b, p.ValueOrNil)
			b.WriteByte(')')
		}
		b.WriteByte(')')
	default:
		panic(fmt.Sprintf("unexpected JSON expression %T", e))
	}
}

func oracleEmit(out *bufio.Writer, kind, options string, source logger.Source, result string, log logger.Log) {
	var messages, locations strings.Builder
	for _, msg := range log.Done() {
		messages.WriteString(msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
		fmt.Fprintf(&locations, "%d/%d", msg.ID, msg.Kind)
		for _, data := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
			if l := data.Location; l != nil {
				fmt.Fprintf(&locations, ":%d,%d,%d,%x,%x", l.Line, l.Column, l.Length, l.LineText, l.Suggestion)
			}
		}
		locations.WriteByte(';')
	}
	// Keep the existing standalone parser rows unchanged. In the new
	// parser rows, spell out an empty final column to avoid trailing tabs.
	if locations.Len() == 0 && kind != "json" && kind != "map" && kind != "global" {
		locations.WriteByte('-')
	}
	fmt.Fprintf(out, "%s\t%s\t%s\t%x\t%x\t%s\t%x\t%s\n", kind, options, source.KeyPath.Namespace, source.KeyPath.Text, source.Contents, result, messages.String(), locations.String())
}

func oracleJSON(out *bufio.Writer) {
	emit := func(text string, flavor js_lexer.JSONFlavor, flags int, path string) {
		options := JSONOptions{Flavor: flavor, IsForDefine: flags&1 != 0}
		if flags&2 != 0 {
			options.UnsupportedJSFeatures = compat.ObjectExtensions
		}
		if flags&4 != 0 {
			options.ErrorSuffix = " in custom input"
		}
		log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
		source := test.SourceForTest(text)
		source.KeyPath.Text = path
		expr, ok := ParseJSON(log, source, options)
		var result strings.Builder
		fmt.Fprintf(&result, "%t/%t/", ok, isValidJSON(expr))
		oracleExpr(&result, expr)
		oracleEmit(out, "json", fmt.Sprintf("%d,%d", flavor, flags), source, result.String(), log)
	}
	for _, flavor := range []js_lexer.JSONFlavor{js_lexer.JSON, js_lexer.TSConfigJSON, js_lexer.NotJSON} {
		for flags := 0; flags < 8; flags++ {
			for _, input := range []string{
				"", "  ", "null", "true", "false", "-0", "--0", "- 1", "-0n", "0n", "0xffn", "123_456n", "[1n]", `{"n":2n}`,
				"01", "08", "0xff", "0o17", "0b01", ".125", "-1.", "+1", "1.e3", "1_000", "1e+", "1e999", "1e-999",
				"1.7976931348623157e308", "-1.7976931348623159e308", "5e-324", "-2.4703282292062327e-324", "9007199254740993",
				"true false", "undefined", "NaN", "'string'", "`template`", "#!test\n[]", "/*", "//comment\n{}", "[/*c*/0,]", "//",
				"[]", "[\n]", "[0\n,1]", "[0,\n1]", "[0,1\n]", "[1,\n]", "[1,]", "[,1]", "[1,,2]", "[1 2]", "[", "[0", "[1,",
				"{}", "{\n}", "{x:0}", "{1:0}", `{"a"}`, `{"a":}`, `{"a":0,}`, `{"x":0 "y":1}`, `{"x":0}{}`, `{"x":0,`,
				"{\n\"x\":1}", "{\"x\":1\n,\"y\":2}", "{\"x\":1,\n\"y\":2}", "{\"x\":1\n}", "{\"x\":1,\n}",
				`{"__proto__":0}`, `[{"__pr\u006fto__":0}]`, `{"x":0,"\u0078":1,"x":2}`, `{"a":{"a":0,"a":1},"a":0}`,
				`{"\ud800":1,"\ud800":2,"\udc00":3}`, `{"🚀":1,"\ud83d\ude80":2}`, `{"\n":1,"\u000a":2}`,
				"\"\xff\"", "\"\xc0\x80\"", "\"\xed\xa0\x80\"", "\"\xf0\x90\"", "[\xff]", "{\"x\":\x80}", "\"\\", "\"\\u{110000}\"",
				`"\ud800"`, `"\udfff"`, `"\ud800\udc00"`, `"\udfff\ud800"`, `"\u0000\u1234\uFEFF"`, "\"a\u2028b\u2029c\"",
			} {
				emit(input, flavor, flags, "<stdin>")
			}
		}
		for c := 0; c < 256; c++ {
			emit("\"\\"+string([]byte{byte(c)})+"\"", flavor, 0, "<stdin>")
			emit("\""+string([]byte{byte(c)})+"\"", flavor, 0, "<stdin>")
		}
		for _, path := range []string{"/node_modules/a/package.json", `C:\lib\node_modules\x\tsconfig.json`, "/x/node_modules2/a", "/p/a"} {
			emit("{\"x\":1,\r\n \"x\":2,\n \"x\":3}", flavor, 0, path)
		}
		for _, depth := range []int{1, 16, 128, 256} {
			emit(strings.Repeat("[", depth)+"true"+strings.Repeat("]", depth), flavor, 0, "<stdin>")
			emit(strings.Repeat(`{"x":`, depth)+"null"+strings.Repeat("}", depth), flavor, 0, "<stdin>")
			emit(strings.Repeat("[", depth)+"?", flavor, 0, "<stdin>")
		}
		for _, input := range []string{`{"name":"x","a":[null,1,true,false,-0.001e-4],"b":{"v":"\ud800\u1234"}}`, `[0,{"a":"b","c":["\uD800",true]}]`} {
			for i := 0; i < len(input); i++ {
				emit(input[:i], flavor, 0, "<stdin>")
			}
		}
	}
}

func TestZZOracle(t *testing.T) {
	writeStmtDeepOracle(os.Getenv("ORACLE_OUT"))
	f, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	out := bufio.NewWriter(f)
	oracleJSON(out)
	oracleSourceMaps(out)
	oracleGlobalNames(out)
	oracleCases(out)
	oracleScopes(out)
	oracleDefine(out)
	oracleParser(out)
	oracleDeferred(out)
	oracleLiterals(out)
	oracleUsage(out)
	oracleStmtHelpers(out)
	if err := out.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
}

func oracleSourceMaps(out *bufio.Writer) {
	emit := func(input, path string) {
		log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
		source := test.SourceForTest(input)
		if path != "" {
			source.KeyPath = logger.Path{Namespace: "file", Text: path}
		}
		sm := ParseSourceMap(log, source)
		var b strings.Builder
		if sm == nil {
			b.WriteString("nil")
		} else {
			for _, s := range sm.Sources {
				fmt.Fprintf(&b, "s(%x)", s)
			}
			for _, c := range sm.SourcesContent {
				if c.Value == nil {
					b.WriteString("null")
				} else {
					fmt.Fprintf(&b, "c(%x,", c.Quoted)
					oracleUTF16(&b, c.Value)
					b.WriteByte(')')
				}
			}
			for _, s := range sm.Names {
				fmt.Fprintf(&b, "n(%x)", s)
			}
			for _, m := range sm.Mappings {
				fmt.Fprintf(&b, "m(%d,%d,%d,%d,%d,%d)", m.GeneratedLine, m.GeneratedColumn, m.SourceIndex, m.OriginalLine, m.OriginalColumn, m.OriginalName.GetIndex())
			}
		}
		oracleEmit(out, "map", "", source, b.String(), log)
	}
	for _, input := range []string{
		"", "[]", "true", "  \"text\"", "null", "0", "{}", "[", "{}{}", "{invalid}", "\xff",
		`{"sections":0}`, `{"sections":null}`, `{"sections":[null,3,{},{"offset":null}]}`, `{"sections":[{"map":false}]}`,
		`{"sections":[{"url":"external.map"}, {"offset":{}}, {"map":{}}]}`,
		`{"version":3,"sources":["x"],"mappings":"AAAA","sections":[]}`,
		`{"version":3,"sources":["x"],"mappings":"AAAA","sections":[],"sections":null}`,
		`{"version":2,"sources":["x"],"mappings":"AAAA"}`, `{"version":"3","sources":["x"],"mappings":"AAAA"}`,
		`{"version":3,"sources":[],"mappings":"!"}`, `{"version":3,"sources":4,"mappings":"!"}`,
		`{"version":3,"sources":["x"],"mappings":false}`, `{"version":3,"sources":["x"],"mappings":""}`,
		`{"version":3,"sources":["x"],"mappings":"AAAA","names":4,"sourcesContent":{},"sourceRoot":null}`,
		`{"version":3,"version":0,"sources":["x"],"sources":3,"mappings":"AAAA","mappings":null}`,
		`{"version":3,"sources":["\ud800","😀",null],"sourcesContent":["","a\nb\u0041","x\udfff"],"names":["\udfff","🚀",null],"mappings":"AAAAA,CCAAC;ACCCC"}`,
		"{\"version\":3,\"sources\":[\"\xff\"],\"sourcesContent\":[\"\x80\"],\"names\":[\"\xff\"],\"mappings\":\"AAAAA\"}",
		`{"version":3,"sources":["a"],"mappings":"AAAA,AA\u0021"}`,
		`{"version":3,"sources":["a"],"mappings":"AAAA\ud800"}`,
		`{"version":3,"sources":["a"],"mappings":"AAAA!"}`,
		`{"version":3,"sources":["a"],"mappings":"AAAAA"}`,
		`{"version":3,"sources":["a"],"mappings":"AAAA",}`,
	} {
		emit(input, "")
	}

	for _, m := range []string{
		"A", "A;", "A,A;A", "A,AAAA", ";;", ";A;AAAA", ";AAAA;CACA", "AAAA", "AAAAA", "AAAA,", "AAAA;", "AAAAC,CAAAA", "AACA,AAAD",
		"DAAA", "ADAA", "AEAA", "AADA", "AAAD", "AAAAD", "AAAAE", "AAAAAA", "A!", "AA", "AAA", "AAAA!", "!!", ",", ",AAAA",
		"IAAA,DAAC,FAAC", "IAAA,DACC,AAAC,FAAA", "AAAA,AACC,AAAC", "CAAA,AAAA,DAAA,AAAA", "AAAAC,CAACD", "AAAA;CACAA;AACC",
		"g", "Ag", "AAg", "AAAg", "AAAAg", "AAAAg!", "gggggggggggggggggggAAAA", "//////D", "ggggggCAAA", "//////BAAA,CAAA",
		"AAAA,-", "AAAA,;", "AAAA,,AAAA", "AAAA😀", "ŁAAA", "AAAAŁ", "AAAA\\", "AAAA\"", "AAAA\n",
	} {
		emit(fmt.Sprintf(`{"version":3,"sources":["s","t"],"names":["n","m"],"mappings":%q}`, m), "")
	}

	for i := 0; i < 7; i++ {
		for _, ch := range "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/;,:!? " {
			m := strings.Repeat("A", i) + string(ch) + "AAAA"
			emit(fmt.Sprintf(`{"version":3,"sources":["a","b"],"names":["a","b"],"mappings":%q}`, m), "")
		}
	}
	for _, count := range []int{2, 19, 20, 21, 40, 41, 83, 132} {
		// The Go Less method uses <= for columns. Equal positions reverse
		// when sorting is necessary, even across sort.Stable's block boundaries.
		m := "CAAA" + strings.Repeat(",AAAC", count) + ",DAAC"
		emit(fmt.Sprintf(`{"version":3,"sources":["a"],"mappings":%q}`, m), "")
	}
	for _, left := range []string{"", `,"sourcesContent":[]`, `,"sourcesContent":["one"]`, `,"sourcesContent":[null,"two","extra"]`} {
		for _, right := range []string{"", `,"sourcesContent":[null]`, `,"sourcesContent":["",2]`, `,"sourcesContent":["x","y","z"]`} {
			// Note: Stay at MaxInt32 here to exercise wrapping on the next
			// line. Converting 1e100 to int32 differs on arm64 and x86.
			for _, offset := range []string{`{}`, `{"line":0,"column":1}`, `{"line":3.5,"column":4.9}`, `{"line":-1,"column":-1}`, `{"line":null,"column":"x"}`, `{"line":2147483647,"column":1}`} {
				emit(fmt.Sprintf(`{"sections":[null,{"offset":{"line":2,"column":7},"map":{"version":3,"sources":["a","b"],"names":["x"],"mappings":"CAAAA;ACAA"%s}},{"map":{"version":1}},{"offset":%s,"map":{"version":3,"sources":["c","d"],"names":[null,"y"],"mappings":"AAAAA,CCAAC;AACA"%s}}]}`, left, offset, right), "")
			}
		}
	}
	for _, m := range []string{"DAAA", "ADAA", "AAAAD", "AAAAE", "AEAA", ";DAAA", ";AAAA", ";CAAAA", "AAAA,C", "AAAA,DAAA"} {
		emit(fmt.Sprintf(`{"sections":[{"map":{"version":3,"sources":["s"],"names":["n"],"mappings":"AAAAA"}},{"offset":{"column":4},"map":{"version":3,"sources":["t"],"names":["m"],"mappings":%q}}]}`, m), "")
	}

	paths := []string{"", "/a b/out/app.js.map", `C:\a\b\app.js.map`, "relative/file.js.map", "/dir/#foo%file.map"}
	for _, base := range paths {
		for _, root := range []string{"", "src", "../src", "../src/", "a/b/c", "/", "https://example.org/lib/", "webpack:///", "file:///a b/", `C:\src`, "with%XY"} {
			for _, group := range [][]interface{}{
				{nil, false, 0, "", ".", "..", "./a", "../b.js", "a/../b.js", "././", "../../../../../x", "/a//b", "///host", "//host/path"},
				{"a b", "a%20b", "a%2fb", "a%2Fb a", "a%XY", "x?abc#hello world", "a#%zz", "x?%xy", "a#", "x?", "?x", "#foo", "a\\b", "中文/文件.ts", "é.js", "a\x00b", "a\r\nb"},
				{"data:text/plain,hello world", "HTTPS://HOST:8080/a/../b", "http://user:p%40ss@host/a", "file:/C:/app.js", "webpack:///./index", "node:fs", "//x:abc/path", "c:/dir/b", `C:\dir\b`},
			} {
				data, _ := json.Marshal(struct {
					Version    int           `json:"version"`
					Sources    []interface{} `json:"sources"`
					SourceRoot string        `json:"sourceRoot"`
					Mappings   string        `json:"mappings"`
				}{3, group, root, "AAAA"})
				emit(string(data), base)
			}
		}
		for _, path := range []string{
			"://oops", "bad:", "//", "http://", "http:///a", "file:", "//x:80", "//host:bad", "//user:p:a@host/a", "//%20name@h/a",
			"//name@host:abc", "//a@b@host/xx", "//bad user@host/x", "http://[::1]:80/a", "http://[fe80::1%25en0]/a", "//[fe80::1%25x%20y]/a",
			"//[v2.foo]/a", "//[127.0.0.1]/a", "//[::1%25]/a", "//[::1%25x%00]/a", "//b[c]/a", "//[::1]z/a", "//[bad/a", "//%80/a", "//%41/a", "//a b/a", "//例子.测试/foo", "//[::ffff:127.0.0.1]/a",
			"a%3Ab c", "1:x", "./x:y", "*", "%2A", "%2a", "%2E%2E/x", "a#x#z", "a#\n", "a#%FF", "x?abc ?", "a#%2f[xx]!", "/☃/x/", "x?a b+c", "x?a#xx' yy", "x#%41%2f",
		} {
			data, _ := json.Marshal(path)
			emit(fmt.Sprintf(`{"version":3,"sources":[%s],"mappings":"AAAA"}`, data), base)
		}
	}
}

func oracleGlobalNames(out *bufio.Writer) {
	emit := func(input string) {
		log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
		source := test.SourceForTest(input)
		names, ok := ParseGlobalName(log, source)
		var b strings.Builder
		fmt.Fprintf(&b, "%t", ok)
		for _, s := range names {
			fmt.Fprintf(&b, "/%x", s)
		}
		oracleEmit(out, "global", "", source, b.String(), log)
	}
	for _, first := range []string{"", " ", "this", "self", "globalThis", "$", "a", "_", "a0", "π", "中文", "𐐀", "import", "import.meta", "import . meta", `\u0061`, `\u0074his`, "default", "new", "null", "return", "0", "1n", "'id'", "undefined", "super", "await", "async", "#x"} {
		for _, suffix := range []string{"", ".", ".a", ".π", ".true", ".import.meta", ".this", ".default", ".class", ".null", " . a", "\n.a", `.\u{61}`, `.\u0069f`, ".#x", ".1", ".+", "[]", "[", "[0]", "[name]", "['']", "[\"x\"", "['x'] ['y'].z", `["\ud800"]`, `["\uD83D\uDE00"]`, `['\x61']`, `["\uZ"]`, "[`x`]", "()", "?.a", "/*.*/.a", "//x\n.a", "/x/", " x", ";", "[\"\xff\"]", ".\xff"} {
			emit(first + suffix)
		}
	}
	for _, input := range []string{"\xff", "#!\xff\nx", "import.foo", "import.0", "import.true", `import.m\u0065ta`, "import['meta']", "this['a'][0]", "this[\"x\"][\"y\"][false]", "a" + strings.Repeat(".b[\"c\"]", 300)} {
		emit(input)
	}
}
