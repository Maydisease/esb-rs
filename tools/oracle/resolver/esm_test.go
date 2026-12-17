// ESM resolution, including the ordered debug log, token ranges and failure details.
package resolver

import (
	"bufio"
	"fmt"
	"strings"

	"github.com/evanw/esbuild/internal/cache"
	"github.com/evanw/esbuild/internal/js_parser"
	"github.com/evanw/esbuild/internal/logger"
)

func esmNotes(logs *debugLogs) string {
	var lines []string
	for _, note := range logs.notes {
		lines = append(lines, note.Text)
	}
	return trailingHex(strings.Join(lines, "\n"))
}

func oracleESM(out *bufio.Writer) {
	oracleESMMaps(out)
	oracleESMReverse(out)
	for status := pjStatusUndefined; status <= pjStatusUnsupportedDirectoryImportMissingIndex; status++ {
		for _, path := range []string{"", "/", "\\", "x/", "x\\", "a+b", "%", "%2", "%zz", "abc%2f", "%2F", "%5c", "%5C", "%25", "%5C%2F%2f%5c", "%ff", "\xff", "%00", "%2f%XX", "abc%20d", "a%252f", "é/%c3%a9"} {
			r := resolverQuery{debugLogs: &debugLogs{}}
			p, s, d := r.esmHandlePostConditions(path, status, pjDebug{token: logger.Range{Len: 17}})
			fmt.Fprintf(out, "esmpost\t%d\t%s\t%t\t%s\t%d\t%d\t%s\n", status, oh(path), status.isUndefined(), oh(p), s, d.token.Len, esmNotes(r.debugLogs))
		}
	}
}

func esmParse(caches *cache.CacheSet, text string) (pjEntry, string) {
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	source := logger.Source{Contents: text}
	expr, ok := caches.JSONCache.Parse(log, source, js_parser.JSONOptions{})
	if !ok {
		panic(text)
	}
	m := parseImportsExportsMap(source, log, expr, "exports", logger.Loc{})
	if m == nil {
		panic("null root")
	}
	return m.root, oracleMessages(log.Done())
}

func esmConditions(keys string) map[string]bool {
	result := make(map[string]bool)
	for _, key := range strings.Fields(keys) {
		result[strings.TrimPrefix(key, "!")] = !strings.HasPrefix(key, "!")
	}
	return result
}

func oracleESMMaps(out *bufio.Writer) {
	caches := cache.MakeCacheSet()
	emit := func(mode, text, subpath, keys string, pattern, internal bool) {
		root, messages := esmParse(caches, text)
		r := resolverQuery{debugLogs: &debugLogs{}}
		conditions := esmConditions(keys)
		var p string
		var s pjStatus
		var d pjDebug
		switch mode {
		case "imports":
			p, s, d = r.esmPackageImportsResolve(subpath, root, conditions)
		case "exports":
			p, s, d = r.esmPackageExportsResolve("/pkg", subpath, root, conditions)
		case "target":
			p, s, d = r.esmPackageTargetResolve("/pkg", root, subpath, pattern, internal, conditions)
		}
		var unmatched strings.Builder
		for _, key := range d.unmatchedConditions {
			fmt.Fprintf(&unmatched, "|%x,%d,%d", key.Text, key.Range.Loc.Start, key.Range.Len)
		}
		fmt.Fprintf(out, "esmmap\t%s\t%s\t%s\t%s\t%t\t%t\t%s\t%d\t%d\t%d\t%t\t%s\t%s\t%s\t%s\n",
			mode, oh(text), oh(subpath), keys, pattern, internal, oh(p), s, d.token.Loc.Start, d.token.Len, d.isBecauseOfNullLiteral, oh(d.invalidBecause), unmatched.String(), esmNotes(r.debugLogs), messages)
	}
	for _, sep := range []string{"/", "\\"} {
		for _, prefix := range []string{"", "a", ".", "..", "node_modules", "a/b", "b\\z", "\xff"} {
			for _, segment := range []string{"", ".", "..", "...", "node_module", "node_modules", "node_moduless", "Node_Modules", "\x00"} {
				for _, suffix := range []string{"", "/y", "\\.."} {
					path := prefix + sep + segment + suffix
					fmt.Fprintf(out, "esmsegment\t%s\t%s\n", oh(path), trailingHex(findInvalidSegment(path)))
				}
			}
		}
	}
	for _, text := range []string{
		`"./index"`, `[]`, `{}`, `[null]`, `[true,"../bad","./ok"]`, `[{"node":"./node"},null,"../bad"]`, `["../bad",null]`,
		`{"node":{"require":"./1"}}`, `{"node":{"require":"./1"},"default":"./2"}`, `{"node":{},"import":{"require":"./3"}}`,
		`{"node":[],"import":"./2"}`, `{"node":[{}]}`, `{"node":{"./key":"./value"}}`, `{"nest":"./1","node":"./2","import":"./3"}`,
		`{"\ud800":"./ok"}`, `{"node":null}`, `{"default":null,"require":"./r"}`, `{"./x":"./x","node":"./node"}`,
		`{".":null}`, `{".":{},"./x":"./x"}`, `{".":"./x","./x":42}`, `{".":false}`, `{"./x":"./x"}`, `false`, `0`, `-1.1e9`,
	} {
		for _, keys := range []string{"", "node import !require", "require"} {
			for _, subpath := range []string{".", "./x"} {
				emit("exports", text, subpath, keys, false, false)
			}
			emit("target", text, "", keys, false, false)
		}
	}
	for _, text := range []string{
		`{"./a*end":"./long/*","./a*":"./short/*","./":"./fallback/","./aXend":"./exact"}`,
		`{"./a*end":"./x/*"}`, `{"./abc*bc":"./x/*"}`, `{"./*":"./*/part/*","./x/":"./x/","./x/*":"./y/*"}`,
		`{"./x/":"./x/"}`, `{"./x/":"./bad"}`, `{"./x/*":"./one/*.js"}`, `{"./x/*":"./no-star"}`,
		`{"./a*":"./xx","./*end":"./z","./*d":"./q","./x/":"./r/"}`, `{"./*":"./\ud800/*"}`, `{"./x/*":"./a/**"}`,
		`{"./x/*":"./x/*","./x/":"./prefix/"}`, `{"./x/":"./p/","./x/*":"./star/*"}`,
	} {
		for _, path := range []string{"./", "./aend", "./aXend", "./aXYend", "./abc", "./abcbc", "./abcXbc", "./abcXYbc", "./x", "./x/", "./x/a", "./x/*", "./x/a/../b", "./x/\\node_modules", "./x/\xff", "./x/你", "./x/%2f", "./x/../", "./x/a/b/c", "./d"} {
			emit("exports", text, path, "", false, false)
		}
	}
	for _, text := range []string{
		`{"#a":"pkg","#b":null,"#dir/":"pkg/","#p*":"pkg*","#local/*":"./pkg/*"}`,
		`{"#a":{"require":"./y"},"#b":{"node":{}},"#dir/":"bad","#p*":"./a/*/*"}`,
		`{"#*":"pkg-*","#p*end":"./x/*"}`, `"x"`, `[]`, `false`, `{"#a":{},"#b":[]}`,
	} {
		for _, path := range []string{"#a", "#b", "#", "#dir/", "#dir/a", "#p", "#p1", "#pend", "#p1end", "#p12end", "#local/hi", "#other"} {
			emit("imports", text, path, "node", false, true)
		}
	}
	for _, text := range []string{
		`""`, `"pkg"`, `"pkg/"`, `"pkg/*"`, `"pkg/*more*"`, `"/"`, `"../"`, `"../bad"`, `"./"`, `"./a"`, `"./a/"`, `"./*"`,
		`"./*/"`, `"./*x"`, `"./**"`, `"./*/*"`, `"./x/.."`, `"./node_modules/p"`, `"./x\\."`, `"./a//b"`, `"./a%2fb"`, `"./\ud800"`,
	} {
		for _, path := range []string{"", "a", "../bad", "a/./b", "x\\node_modules", "x/..", "x/\xff"} {
			for _, pattern := range []bool{false, true} {
				for _, internal := range []bool{false, true} {
					emit("target", text, path, "", pattern, internal)
				}
			}
		}
	}
}

func oracleESMReverse(out *bufio.Writer) {
	longName := "@org/" + strings.Repeat("x", 4096) + "/\xff"
	pkg, sub, ok := esmParsePackageName(longName)
	fmt.Fprintf(out, "esmname\t%s\t%s\t%s\t%t\n", oh(longName), oh(pkg), oh(sub), ok)
	for _, name := range []string{"", ".", "..", "a", ".a", ".aaa", "a.b", "@", "@a", "@a/", "@a/b", "@/c", "@//", "@a/b/", "@a/%", "@%/b", "%", "\\", "a\\b", "a%20b", "á", "\xff", "a\x00", "/", "x", "node_modules"} {
		for _, subpath := range []string{"", "/", "//", "/x", "/é", "/a/b", "/a%", "/foo\\bar", "/\xff"} {
			input := name + subpath
			pkg, sub, ok := esmParsePackageName(input)
			fmt.Fprintf(out, "esmname\t%s\t%s\t%s\t%t\n", oh(input), oh(pkg), oh(sub), ok)
		}
	}
	caches := cache.MakeCacheSet()
	r := resolverQuery{}
	for _, text := range []string{
		`{"./a":"./x","./b":"./x","./z":"./y"}`, `{"./pre/":"./x/","./sub/":"./x/y/"}`,
		`{"./a*":"./x/*.js","./b*":"./x/*","./pre/":"./x/"}`, `{"./c*":"./x","./d*":"./x/*/*"}`,
		`{"./x*":"./x/*end","./y*":"./x/*z"}`, `{"./a*.js":"./x/*.js"}`,
		`{"./a*":{"node":"./x/*","default":"./y/*"}}`, `{"./a":[null,{"browser":"./x"},"./y"]}`,
		`{"node":"./x"}`, `[]`, `"x"`, `{"./\ud800*":"./x/*"}`,
	} {
		root, _ := esmParse(caches, text)
		for _, key := range []string{"", "node !browser", "browser"} {
			conditions := esmConditions(key)
			for _, query := range []string{"", "./x", "./x/", "./x/y", "./x/y/z", "./x/*", "./x/.js", "./x/a.js", "./x/aa.js", "./x/end", "./x/aend", "./x/\xff", "./x/*/*", "./y", "./y/a", "./z"} {
				ok, path, token := r.esmPackageExportsReverseResolve(query, root, conditions)
				fmt.Fprintf(out, "esmreverse\texports\t%s\t%s\t%s\t%t\t%s\t%d\t%d\n", oh(text), oh(query), key, ok, oh(path), token.Loc.Start, token.Len)
			}
		}
	}
	// Some pattern matches are hidden by the prior exact-match pass. Exercise
	// the target algorithm independently too, in particular the no-star case.
	for _, text := range []string{`"./x"`, `"./x/*"`, `"./x/*z"`, `"./x/*/*"`, `[false,null,"./x/*"]`, `{"node":"./x/*","default":"./y"}`} {
		root, _ := esmParse(caches, text)
		for _, query := range []string{"", "./x", "./x/z", "./x/az", "./x/aaz", "./x/a", "./x/", "./y", "./x/*", "./x/foo/*"} {
			for kind := esmReverseExact; kind <= esmReversePrefix; kind++ {
				ok, path, token := r.esmPackageTargetReverseResolve(query, "./key*", root, kind, esmConditions("node"))
				fmt.Fprintf(out, "esmreverse\t%d\t%s\t%s\tnode\t%t\t%s\t%d\t%d\n", kind, oh(text), oh(query), ok, oh(path), token.Loc.Start, token.Len)
			}
		}
	}
}
