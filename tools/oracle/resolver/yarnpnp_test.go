package resolver

import (
	"bufio"
	"encoding/json"
	"fmt"
	"os"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/cache"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/logger"
)

func yarnOracle(out *bufio.Writer) {
	yarnReadError(out)
	yarnRaw(out)
	yarnManifests(out)
	bare := func(specifier string) {
		ident, subpath, ok := parseBareIdentifier(specifier)
		fmt.Fprintf(out, "yarn-bare\t%x\t%t\t%x\t%s\n", specifier, ok, ident, trailingHex(subpath))
	}
	for _, s := range []string{"", "@", "@/", "@/a", "@//", "@//x", "@scope", "@scope/", "@scope/pkg", "@scope/pkg/a", "@scope/pkg//a", ".", "./", "/", "//", "\\", "foo/bar", "foo/", "\xff", "x/\x00", "@\xfe/\xc0/\xff", "@🙂/🐱/你好", strings.Repeat("@", 4096) + "/x/y"} {
		bare(s)
	}
	for i := 0; i < 256; i++ {
		b := string([]byte{byte(i)})
		for _, s := range []string{b + "/x", "@" + b, "@p/" + b + "/x"} {
			bare(s)
		}
	}
	for status := pnpErrorGeneric; status <= pnpSkipped; status++ {
		fmt.Fprintf(out, "yarn-status\t%d\t%t\n", status, status.isError())
	}
}

// Use distinct original and canonical errors, even in ignore-missing-files mode.
type yarnFailFS struct{ fs.FS }

func (yarnFailFS) ReadFile(path string) (string, error, error) {
	return "", fmt.Errorf("permission denied"), fmt.Errorf("open %s: permission denied", path)
}

func yarnReadError(out *bufio.Writer) {
	file := "/app/.pnp.data.json"
	for _, mode := range []pnpDataMode{pnpIgnoreErrorsAboutMissingFiles, pnpReportErrorsAboutMissingFiles} {
		r := resolverQuery{Resolver: &Resolver{fs: yarnFailFS{fs.MockFS(nil, fs.MockUnix, "/app")}, caches: cache.MakeCacheSet(), log: logger.NewDeferLog(logger.DeferLogAll, nil)}, debugLogs: &debugLogs{}}
		_, source := r.extractYarnPnPDataFromJSON(file, mode)
		fmt.Fprintf(out, "yarn-read-error\t%x\t%d\t%x\t%s\t%x\n", file, mode, source.KeyPath.Text, oracleMessages(r.log.Done()), yarnNotes(r))
	}
}

func yarnNotes(r resolverQuery) string {
	var notes []string
	for _, note := range r.debugLogs.notes {
		notes = append(notes, note.Text)
	}
	return strings.Join(notes, "\n")
}

func yarnResolve(out *bufio.Writer, r resolverQuery, m *pnpData, imported, importer string) {
	r.debugLogs = &debugLogs{}
	v := r.resolveToUnqualified(imported, importer, m)
	fmt.Fprintf(out, "yarn-resolve\t%x\t%x\t%d\t%x\t%x\t%x\t%x\t%d\t%d\t%x\n",
		imported, importer, v.status, v.pkgDirPath, v.pkgIdent, v.pkgSubpath, v.errorIdent, v.errorRange.Loc.Start, v.errorRange.Len, yarnNotes(r))
}

// Paths in the resolver can contain arbitrary bytes that can't be represented
// by JSON. Include a dangling locator to exercise GET_PACKAGE's failure path.
func yarnRaw(out *bufio.Writer) {
	r := resolverQuery{Resolver: &Resolver{fs: fs.MockFS(nil, fs.MockUnix, "/"), caches: cache.MakeCacheSet(), log: logger.NewDeferLog(logger.DeferLogAll, nil), options: config.Options{}}}
	m := &pnpData{absPath: "/a/\xff", absDirPath: "/a", packageLocatorsByLocations: map[string]pnpPackageLocatorByLocation{
		"./":     {},
		"./bad/": {locator: pnpIdentAndReference{ident: "bad"}},
	}, packageRegistryData: map[string]map[string]pnpPackage{
		"":     {"": {packageLocation: "./", packageDependencies: map[string]pnpIdentAndReference{"\xff": {reference: "\xfe"}}}},
		"\xff": {"\xfe": {packageLocation: "./\xfd/"}},
	}}
	fmt.Fprintln(out, "yarn-raw")
	for _, specifier := range []string{"@\x80", "\xff", "\xff/\x80", "x", ""} {
		for _, parent := range []string{"/a", "\x01", "/a/bad/file", "/a/\x80/file", "/b/file", "/a/bad\\file"} {
			yarnResolve(out, r, m, specifier, parent)
		}
	}
}

// Record all the compiled tables, not just the entries used by the queries.
// Sorting the complete records makes this independent of Go map iteration.
func yarnDump(m *pnpData) string {
	var records []string
	put := func(format string, args ...interface{}) {
		records = append(records, fmt.Sprintf(format, args...))
	}
	target := func(t pnpIdentAndReference) string {
		return fmt.Sprintf("%x:%x:%d:%d", t.ident, t.reference, t.span.Loc.Start, t.span.Len)
	}
	put("H:%t:%x", m.enableTopLevelFallback, m.invalidIgnorePatternData)
	if m.ignorePatternData != nil {
		put("I:%x", m.ignorePatternData.String())
	}
	for ident, refs := range m.fallbackExclusionList {
		put("X:%x", ident)
		for ref := range refs {
			put("E:%x:%x", ident, ref)
		}
	}
	for ident, t := range m.fallbackPool {
		put("F:%x:%s", ident, target(t))
	}
	for ident, refs := range m.packageRegistryData {
		put("R:%x", ident)
		for ref, p := range refs {
			put("P:%x:%x:%x:%t:%d:%d", ident, ref, p.packageLocation, p.discardFromLookup, p.packageDependenciesRange.Loc.Start, p.packageDependenciesRange.Len)
			for name, t := range p.packageDependencies {
				put("D:%x:%x:%x:%s", ident, ref, name, target(t))
			}
		}
	}
	for loc, entry := range m.packageLocatorsByLocations {
		put("L:%x:%t:%s", loc, entry.discardFromLookup, target(entry.locator))
	}
	sort.Strings(records)
	return strings.Join(records, "|")
}

func yarnManifest(out *bufio.Writer, dir, contents string, missing bool, mode pnpDataMode, style logger.PathStyle) (resolverQuery, *pnpData) {
	kind, cwd, file := fs.MockUnix, "/", dir+".pnp.data.json"
	if !strings.HasPrefix(dir, "/") {
		kind, cwd = fs.MockWindows, `D:\`
	}
	files := make(map[string]string)
	if !missing {
		files[file] = contents
	}
	r := resolverQuery{Resolver: &Resolver{fs: fs.MockFS(files, kind, cwd), caches: cache.MakeCacheSet(), log: logger.NewDeferLog(logger.DeferLogAll, nil), options: config.Options{LogPathStyle: style}}, debugLogs: &debugLogs{}}
	expr, source := r.extractYarnPnPDataFromJSON(file, mode)
	m := compileYarnPnPData(file, dir, expr, source)
	fmt.Fprintf(out, "yarn-manifest\t%x\t%x\t%x\t%t\t%d\t%d\t%x\t%x\t%x\t%t\t%s\t%x\t%s\n", dir, file, contents, missing, mode, style, source.KeyPath.Text, source.PrettyPaths.Abs, source.PrettyPaths.Rel, expr.Data != nil, oracleMessages(r.log.Done()), yarnNotes(r), yarnDump(m))
	return r, m
}

func yarnManifests(out *bufio.Writer) {
	const dir = "/path/to/project/"
	// Replay the exact test vectors and JSON re-marshalling used by TestYarnPnP.
	fixture, err := os.ReadFile("testExpectations.json")
	if err != nil {
		panic(err)
	}
	var expectations []pnpTestExpectation
	if err := json.Unmarshal(fixture, &expectations); err != nil {
		panic(err)
	}
	for _, e := range expectations {
		b, err := json.Marshal(e.Manifest)
		if err != nil {
			panic(err)
		}
		r, m := yarnManifest(out, dir, string(b), false, pnpReportErrorsAboutMissingFiles, logger.RelPath)
		for _, test := range e.Tests {
			yarnResolve(out, r, m, test.Imported, test.Importer)
			fmt.Fprintf(out, "yarn-upstream\t%s\t%x\t%x\t%x\n", test.It, test.Imported, test.Importer, test.Expected)
		}
	}
	for _, mode := range []pnpDataMode{pnpIgnoreErrorsAboutMissingFiles, pnpReportErrorsAboutMissingFiles} {
		for _, style := range []logger.PathStyle{logger.AbsPath, logger.RelPath} {
			yarnManifest(out, dir, "", true, mode, style)
			yarnManifest(out, "/project/\xff/", "", true, mode, style)
			yarnManifest(out, `D:\project\`, "", true, mode, style)
		}
	}
	for _, text := range []string{"", " ", "{", "}", "true", "[]", "null", "{}", "\xff", `{"x":1,}`, `{"packageRegistryData":[],"packageRegistryData":null}`, `{"enableTopLevelFallback":1,"ignorePatternData":{},"fallbackExclusionList":null,"fallbackPool":false,"packageRegistryData":{}}`,
		`{"fallbackExclusionList":[null,[],[null],[null,["",null,"x"]],["a",["1"]],["a",["2"]],["b",["x"],0],[1,[]],["c",1]]}`,
		`{"fallbackPool":[{},[],["a"],["a",null],["b","1"],["c",["x","y"]],["d",1],["e",null,"bad"],[null,"2"],["f",[]],["g",["x"]],["h",["x","y","z"]],["i",[null,"y"]],["j",["a",0]],["a","2"]]}`,
		`{"packageRegistryData":[{},[],["z"],["x",[]],["y",[],true],[1,[]],["y",true],["pkg",[false,[],["a"],["b",{}],["c",{},{}],[42,{}],["d",{"packageLocation":"./"}],["e",{"packageLocation":5,"packageDependencies":[]}],["f",{"packageLocation":"./","packageDependencies":false}],["g",{"packageLocation":"./","discardFromLookup":1,"packageDependencies":[null,[],["x"],["x","1"],["y",null,2],["z",true],[false,"x"],["v",["p","r"]],["v",null]]}]]]]}`,
		`{"ignorePatternData":"\ud800","packageRegistryData":[["\ud800",[[null,{"packageLocation":"./\udfff/","packageDependencies":[["\ud800","\udfff"]]}]]]]}`,
		"{\"ignorePatternData\":\"\xff\",\"fallbackPool\":[[\"\xfe\",null]]}",
	} {
		yarnManifest(out, dir, text, false, pnpIgnoreErrorsAboutMissingFiles, logger.RelPath)
	}
	const top = `[null,[[null,{"packageLocation":"./","packageDependencies":[["dep","v"],["peer",null],["self",["dep","v"]],["bad","other"],["badAlias",["dep","other"]],["@s/pkg","1"],["slash","1"]]}]]]`
	const deps = `["dep",[["v",{"packageLocation":"./.yarn/__virtual__/dep-virtual-ab/0/cache/dep.zip/node_modules/dep/","packageDependencies":[]}]]],["@s/pkg",[["1",{"packageLocation":"./cache/scoped/","packageDependencies":[]}]]],["slash",[["1",{"packageLocation":"./b\\c/","packageDependencies":[]}]]]`
	const workspace = `["ws",[["local",{"packageLocation":"./ws/","packageDependencies":[["peer",null],["dep",null]]}],["excluded",{"packageLocation":"./no/","packageDependencies":[]}],["discard",{"packageLocation":"./discard/","packageDependencies":[],"discardFromLookup":true}],["external",{"packageLocation":"../other/","packageDependencies":[["dep","v"]]}]]]`
	const fallback = `"enableTopLevelFallback":true,"fallbackPool":[["alias",["dep","v"]],["dep","wrong"],["peer","v"],["null",null]],"fallbackExclusionList":[["ws",["excluded"]]],`
	for _, text := range []string{
		"{" + fallback + `"packageRegistryData":[` + top + "," + workspace + "," + deps + "]}",
		"{" + fallback + `"packageRegistryData":[` + workspace + "," + deps + "]}",
		`{"packageRegistryData":[` + top + "," + workspace + "," + deps + "]}",
	} {
		r, m := yarnManifest(out, dir, text, false, pnpReportErrorsAboutMissingFiles, logger.RelPath)
		for _, parent := range []string{dir, dir + "ws/src/main.js", dir + "no/file", dir + "discard/sub/", "/path/to/other/index"} {
			for _, specifier := range []string{"dep/sub", "@s/pkg/sub", "alias", "peer", "null", "bad", "badAlias", "missing", "self"} {
				yarnResolve(out, r, m, specifier, parent)
			}
		}
	}
	for _, pattern := range []string{`^ws(/|$)`, `^\.\/ws`, `[`, `(?:`, `^ws(?!x)`, `(?!\.)^ws`, `(?!(?:^|\/)\.)^ws`, `(?!\.{1,2}(?:\/|$))^ws`, `(?!(?:^|\/)\.{1,2}(?:\/|$))^ws`, `(?!\.)(?!\.)^ws`, `^w\w$`, `^ws\b`, `^ws\d`, `\Qws\E`, ""} {
		encoded, _ := json.Marshal(pattern)
		text := `{"ignorePatternData":` + string(encoded) + `,"packageRegistryData":[` + top + "," + deps + "]}"
		r, m := yarnManifest(out, dir, text, false, pnpReportErrorsAboutMissingFiles, logger.RelPath)
		for _, parent := range []string{dir + "ws", dir + "ws/a.js", dir + "not-ws/a.js", dir + `.\ws`} {
			yarnResolve(out, r, m, "dep", parent)
		}
	}
	// Flipping discardFromLookup changes which locator must win when two
	// package records have the same location.
	for _, first := range []bool{false, true} {
		for _, second := range []bool{false, true} {
			text := fmt.Sprintf(`{"packageRegistryData":[["x",[["first",{"packageLocation":"./","packageDependencies":[["x","first"]],"discardFromLookup":%t}],["second",{"packageLocation":"./","packageDependencies":[],"discardFromLookup":%t}]]]]}`, first, second)
			r, m := yarnManifest(out, dir, text, false, pnpReportErrorsAboutMissingFiles, logger.RelPath)
			yarnResolve(out, r, m, "x", dir)
		}
	}
	text := `{"packageRegistryData":[` + top + "," + strings.ReplaceAll(deps, "./.yarn/", "../../C:/.yarn/") + "]}"
	r, m := yarnManifest(out, `D:\project\`, text, false, pnpReportErrorsAboutMissingFiles, logger.AbsPath)
	for _, parent := range []string{`D:\project\main.js`, `C:\other\main.js`, `D:/project/ws/index.js`} {
		for _, specifier := range []string{"dep/sub", "slash", "@s/pkg"} {
			yarnResolve(out, r, m, specifier, parent)
		}
	}
}
