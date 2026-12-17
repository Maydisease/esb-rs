// Golden transcripts for internal/graph. The fixtures are constructed at the
// scan/link boundary, so no parser or resolver behavior is under test here.
package graph

import (
	"bufio"
	"fmt"
	"hash/fnv"
	"math/rand"
	"os"
	"strconv"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

func TestZZOracle(t *testing.T) {
	file, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	out := bufio.NewWriter(file)
	defer func() {
		if err := out.Flush(); err != nil {
			t.Fatal(err)
		}
	}()

	// ORACLE_TRANSCRIPT=N ORACLE_TRANSCRIPT_OUT=/tmp/graph.txt tools/run_oracle.sh graph
	want, _ := strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
	line := 0
	emit := func(key, transcript string) {
		line++
		if line == want {
			if err := os.WriteFile(os.Getenv("ORACLE_TRANSCRIPT_OUT"), []byte(transcript+"\n"), 0600); err != nil {
				t.Fatal(err)
			}
		}
		if line > 128 && len(transcript) > 128 {
			h := fnv.New64a()
			h.Write([]byte(transcript))
			transcript = fmt.Sprintf("fnv:%016x", h.Sum64())
		}
		fmt.Fprintf(out, "%s\t%s\n", key, transcript)
	}
	emit("kinds", fmt.Sprint(HasSideEffects, NoSideEffects_PackageJSON, NoSideEffects_EmptyAST,
		NoSideEffects_PureData, NoSideEffects_PureData_FromPlugin, WrapNone, WrapCJS, WrapESM))
	for n := 0; n <= 2; n++ {
		records := make([]ast.ImportRecord, n)
		for _, repr := range []InputFileRepr{
			&JSRepr{AST: js_ast.AST{ImportRecords: records}},
			&CSSRepr{AST: css_ast.AST{ImportRecords: records}},
			&CopyRepr{},
		} {
			count := -1
			if list := repr.ImportRecords(); list != nil {
				count = len(*list)
			}
			emit(fmt.Sprintf("input\t%d\t%T", n, repr), strconv.Itoa(count))
		}
	}
	cloneCases(emit)
	operationCases(emit)
	invalidCases(emit)
}

// Source 0 is the runtime. Files 1-3 are JS, 4 is CSS with stub 3,
// 5 is a copy, 6 is empty, and 7 is a stale cache slot.
const enumKey = "\xed\xa0\x80"
const sourceText = "a\r\nπ\xff\nz"

func ref(i, j uint32) ast.Ref { return ast.Ref{SourceIndex: i, InnerIndex: j} }

func fixture(targets []uint32) []InputFile {
	files := make([]InputFile, 8)
	for i := range files {
		id := uint32(i)
		files[i].Source = logger.Source{Index: id, Contents: sourceText}
		switch id {
		case 4:
			files[i].Repr = &CSSRepr{JSSourceIndex: ast.MakeIndex32(3), AST: css_ast.AST{
				Symbols:       []ast.Symbol{{OriginalName: "c\xff", Link: ast.InvalidRef}},
				ImportRecords: []ast.ImportRecord{{Kind: ast.ImportAt, SourceIndex: ast.MakeIndex32(5)}},
			}}
		case 5:
			files[i].Repr = &CopyRepr{URLForCode: "./\xfe.png"}
		case 6:
		default:
			r := ref(id, 2)
			scope := &js_ast.Scope{Generated: []ast.Ref{r}}
			repr := &JSRepr{AST: js_ast.AST{
				ModuleScope: scope, ExportsRef: ref(id, 0), ModuleRef: ref(id, 1),
				ExportsKind: js_ast.ExportsKind(id % 4), UsesExportsRef: id == 2, UsesModuleRef: id == 3,
				Symbols: []ast.Symbol{
					{OriginalName: "exports", Link: ast.InvalidRef},
					{OriginalName: "module", Link: ast.InvalidRef},
					{OriginalName: "x\xff", Link: ast.InvalidRef, UseCountEstimate: id + 1},
				},
				NamedExports:                    map[string]js_ast.NamedExport{"__helper": {Ref: r, AliasLoc: logger.Loc{Start: int32(10 + i)}}},
				NamedImports:                    map[ast.Ref]js_ast.NamedImport{r: {Alias: "π", LocalPartsWithUses: []uint32{2, 0}}},
				TopLevelSymbolToPartsFromParser: map[ast.Ref][]uint32{r: {2, 0}, ref(id, 0): {0}},
				Parts: []js_ast.Part{{
					Stmts:  []js_ast.Stmt{{Data: &js_ast.SEmpty{}, Loc: logger.Loc{Start: int32(i + 1)}}},
					Scopes: []*js_ast.Scope{scope}, ImportRecordIndices: []uint32{0},
					DeclaredSymbols:          []js_ast.DeclaredSymbol{{Ref: r, IsTopLevel: true}},
					SymbolUses:               map[ast.Ref]js_ast.SymbolUse{r: {CountEstimate: ^uint32(0) - 1}},
					SymbolCallUses:           map[ast.Ref]js_ast.SymbolCallUse{r: {CallCountEstimate: 3, SingleArgNonSpreadCallCountEstimate: 1}},
					ImportSymbolPropertyUses: map[ast.Ref]map[string]js_ast.SymbolUse{r: {enumKey: {CountEstimate: 5}}},
					Dependencies:             []js_ast.Dependency{{SourceIndex: id, PartIndex: 1}},
					CanBeRemovedIfUnused:     id == 0, ForceTreeShaking: id == 1, IsLive: id == 2,
				}, {}, {}},
			}}
			if id != 0 {
				// The shared key checks that merges use reachable order.
				repr.AST.TSEnums = map[ast.Ref]map[string]js_ast.TSEnumValue{
					r:              {enumKey: {String: []uint16{0xdc00, uint16(i)}}},
					ast.InvalidRef: {"n": {Number: float64(i)}},
				}
				repr.AST.ConstValues = map[ast.Ref]js_ast.ConstValue{
					r:              {Kind: js_ast.ConstValueNumber, Number: float64(-i)},
					ast.InvalidRef: {Kind: js_ast.ConstValueString, String: []uint16{0xd800, uint16(i)}},
				}
			}
			if id == 3 {
				repr.CSSSourceIndex = ast.MakeIndex32(4)
			}
			if id == 1 {
				repr.AST.ImportRecords = []ast.ImportRecord{
					{Kind: ast.ImportStmt, SourceIndex: ast.MakeIndex32(3), AssertOrWith: &ast.ImportAssertOrWith{}},
					{Kind: ast.ImportDynamic, AssertOrWith: &ast.ImportAssertOrWith{Keyword: ast.WithKeyword}},
				}
			}
			files[i].Repr = repr
		}
	}
	for j, target := range targets {
		js := files[1+j%2].Repr.(*JSRepr)
		record := ast.ImportRecord{Kind: ast.ImportDynamic, SourceIndex: ast.MakeIndex32(target)}
		if j%3 != 2 {
			record.AssertOrWith = &ast.ImportAssertOrWith{Keyword: ast.AssertOrWithKeyword(j % 2)}
		}
		js.AST.ImportRecords = append(js.AST.ImportRecords, record)
	}
	return files
}

func entries(ids []uint32) []EntryPoint {
	result := make([]EntryPoint, len(ids))
	for j, id := range ids {
		result[j] = EntryPoint{SourceIndex: id, OutputPath: string([]byte{'/', 0xff, byte(id)}), OutputPathWasAutoGenerated: j%2 == 0}
	}
	return result
}

func cloneCases(emit func(string, string)) {
	rng := rand.New(rand.NewSource(73))
	for n := 0; n < 576; n++ {
		reach := []uint32{0, 1, 2, 3, 4, 5, 6}
		rng.Shuffle(len(reach), func(i, j int) { reach[i], reach[j] = reach[j], reach[i] })
		users := make([]uint32, n%5)
		for j := range users {
			users[j] = uint32(1 + rng.Intn(3))
		}
		targets := make([]uint32, rng.Intn(10))
		for j := range targets {
			targets[j] = uint32(rng.Intn(4))
		}
		for _, split := range []bool{false, true} {
			g := CloneLinkerGraph(fixture(targets), reach, entries(users), split)
			emit(fmt.Sprintf("clone\t%t\t%v\t%v\t%v", split, reach, users, targets), describe(&g))
		}
	}

	// BitSet byte boundaries including 0 and the first 64-bit boundary.
	for _, n := range []int{0, 1, 2, 7, 8, 9, 15, 16, 17, 31, 32, 33, 63, 64, 65} {
		files := make([]InputFile, n+1)
		reach := make([]uint32, n+1)
		for i := range reach {
			reach[i] = uint32(i)
		}
		g := CloneLinkerGraph(files, reach, entries(reach[1:]), false)
		emit(fmt.Sprintf("bits\t%d", n), fmt.Sprintf("%x", g.Files[0].EntryBits.String()))
	}
}

func describe(g *LinkerGraph) string {
	var b strings.Builder
	for _, ep := range g.EntryPoints() {
		fmt.Fprintf(&b, "%d:%x:%t,", ep.SourceIndex, ep.OutputPath, ep.OutputPathWasAutoGenerated)
	}
	fmt.Fprintf(&b, "|%v|%v", g.ReachableFiles, g.StableSourceIndices)
	for i := range g.Files {
		f := &g.Files[i]
		fmt.Fprintf(&b, "|%d:%t:%t:%d:%x", f.InputFile.Source.Index, f.IsEntryPoint(), f.IsUserSpecifiedEntryPoint(), f.DistanceFromEntryPoint, f.EntryBits.String())
		symbols := g.Symbols.SymbolsForSource[i]
		fmt.Fprintf(&b, ":%d", len(symbols))
		if len(symbols) > 0 {
			last := symbols[len(symbols)-1]
			fmt.Fprintf(&b, ":%x:%d", last.OriginalName, last.UseCountEstimate)
		}
		switch repr := f.InputFile.Repr.(type) {
		case *JSRepr:
			tree := &repr.AST
			r := ref(uint32(i), 2)
			ex := repr.Meta.ResolvedExports["__helper"]
			fmt.Fprintf(&b, ":J%d:%d:%t:%t:%d:%v:%d:%d:%v:%v:%v", repr.CSSSourceIndex.GetIndex(),
				tree.ExportsKind, tree.UsesExportsRef, tree.UsesModuleRef, len(repr.Meta.ResolvedExports),
				ex.Ref, ex.SourceIndex, ex.NameLoc.Start, tree.ModuleScope.Generated, tree.NamedImports[r].LocalPartsWithUses, repr.TopLevelSymbolToParts(r))
			if m, ok := g.TSEnums[r]; ok {
				fmt.Fprintf(&b, ":%v:%d:%.0f", m[enumKey].String, g.ConstValues[r].Kind, g.ConstValues[r].Number)
			}
		case *CSSRepr:
			fmt.Fprintf(&b, ":C%d", repr.JSSourceIndex.GetIndex())
		case *CopyRepr:
			fmt.Fprintf(&b, ":U%x", repr.URLForCode)
		default:
			b.WriteString(":-")
		}
		if repr := f.InputFile.Repr; repr != nil && repr.ImportRecords() != nil {
			b.WriteByte('/')
			for _, rec := range *repr.ImportRecords() {
				a := "-"
				if rec.AssertOrWith != nil {
					a = fmt.Sprint(int(rec.AssertOrWith.Keyword))
				}
				fmt.Fprintf(&b, "%d.%d.%s,", rec.Kind, rec.SourceIndex.GetIndex(), a)
			}
		}
	}
	fmt.Fprintf(&b, "|%d:%d:%.0f:%v", len(g.TSEnums), len(g.ConstValues), g.TSEnums[ast.InvalidRef]["n"].Number, g.ConstValues[ast.InvalidRef].String)
	f := &g.Files[1]
	for _, offset := range []int32{6, 0, 3, 5, 8} {
		loc := f.LineColumnTracker().MsgLocationOrNil(logger.Range{Loc: logger.Loc{Start: offset}})
		fmt.Fprintf(&b, "|%d:%d:%x", loc.Line, loc.Column, loc.LineText)
	}
	return b.String()
}

func operationCases(emit func(string, string)) {
	for src := uint32(0); src < 4; src++ {
		for _, mode := range []string{"local", "exports", "module", "other", "generated", "runtime", "missing", "reexport"} {
			for additions := 0; additions <= 2; additions++ {
				for _, count := range []uint32{0, 1, 2, ^uint32(0) - 1, ^uint32(0)} {
					g := CloneLinkerGraph(fixture(nil), []uint32{0, 1, 2, 3}, nil, false)
					emit(fmt.Sprintf("use\t%d\t%s\t%d\t%d", src, mode, additions, count), exercise(&g, src, mode, additions, count))
				}
			}
		}
	}
}

func exercise(g *LinkerGraph, src uint32, mode string, additions int, count uint32) string {
	var b strings.Builder
	target := src
	switch mode {
	case "other", "generated", "reexport":
		target = (src + 1) % 4
	case "runtime", "missing":
		target = 0
	}
	old := ref(target, 2)
	fresh := g.GenerateNewSymbol(target, ast.SymbolConst, "\xff\x00")
	local := g.GenerateNewSymbol(target, ast.SymbolHoisted, "")
	for _, r := range []ast.Ref{fresh, local} {
		symbol := g.Symbols.Get(r)
		fmt.Fprintf(&b, "%v:%d:%x:%v,", r, symbol.Kind, symbol.OriginalName, symbol.Link)
	}

	for j := 0; j < additions; j++ {
		part := js_ast.Part{
			DeclaredSymbols: []js_ast.DeclaredSymbol{
				{Ref: old, IsTopLevel: true}, {Ref: fresh, IsTopLevel: true}, {Ref: local},
				// Duplicate declarations in a single part are possible.
				{Ref: old, IsTopLevel: j != 0},
			},
		}
		fmt.Fprintf(&b, "+%d", g.AddPartToFile(target, part))
	}
	to := g.Files[target].InputFile.Repr.(*JSRepr)
	fmt.Fprintf(&b, "|%v:%d:%d:%v:%v:%v", to.AST.ModuleScope.Generated, len(to.AST.Parts),
		len(to.Meta.TopLevelSymbolToPartsOverlay), to.TopLevelSymbolToParts(old), to.TopLevelSymbolToParts(fresh), to.TopLevelSymbolToParts(local))

	r := old
	switch mode {
	case "exports":
		r = ref(src, 0)
	case "module":
		r = ref(src, 1)
	case "generated":
		r = fresh
	case "missing":
		r = ast.Ref{}
	case "reexport":
		r = ref(src, 2) // The import source needn't be the symbol's own file.
	}
	partIndex := uint32(0)
	if additions == 2 {
		partIndex = g.AddPartToFile(src, js_ast.Part{})
	}
	for repeat := 0; repeat < 2; repeat++ {
		switch mode {
		case "runtime":
			g.GenerateRuntimeSymbolImportAndUse(src, partIndex, "__helper", count)
		case "missing":
			g.GenerateRuntimeSymbolImportAndUse(src, partIndex, "missing", count)
		default:
			g.GenerateSymbolImportAndUse(src, partIndex, r, count, target)
		}
		from := g.Files[src].InputFile.Repr.(*JSRepr)
		part := &from.AST.Parts[partIndex]
		binding := from.Meta.ImportsToBind[r]
		fmt.Fprintf(&b, "|%d:%d:%d:%t:%t:%d:%v:%d:%v", partIndex, len(part.SymbolUses), part.SymbolUses[r].CountEstimate,
			from.AST.UsesExportsRef, from.AST.UsesModuleRef, len(from.Meta.ImportsToBind), binding.Ref, binding.SourceIndex, part.Dependencies)
	}
	return b.String()
}

// The zero-count guard must run before even looking up the source or runtime.
// For malformed graphs compare whether Go panics, independent of panic wording.
func invalidCases(emit func(string, string)) {
	for _, kind := range []string{"source", "runtime", "part", "target", "css", "add", "symbol"} {
		for _, count := range []uint32{0, 1, 2} {
			func() {
				defer func() { emit(fmt.Sprintf("guard\t%s\t%d", kind, count), fmt.Sprint(recover() != nil)) }()
				g := CloneLinkerGraph(fixture(nil), []uint32{1, 4}, nil, false)
				switch kind {
				case "source":
					g.GenerateSymbolImportAndUse(^uint32(0), 0, ast.Ref{}, count, 1)
				case "runtime":
					g.GenerateRuntimeSymbolImportAndUse(1, 0, "__helper", count)
				case "part":
					g.GenerateSymbolImportAndUse(1, ^uint32(0), ast.Ref{}, count, 1)
				case "target":
					g.GenerateSymbolImportAndUse(1, 0, ast.Ref{}, count, 4)
				case "css":
					g.GenerateSymbolImportAndUse(4, 0, ast.Ref{}, count, 1)
				case "add":
					g.AddPartToFile(4, js_ast.Part{})
				case "symbol":
					g.GenerateNewSymbol(4, ast.SymbolConst, "")
				}
			}()
		}
	}
}
