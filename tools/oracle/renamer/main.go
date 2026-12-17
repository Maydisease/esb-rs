// Compare exact names, including symbols that are only reachable via links.
//
// A tree case contains files separated by "|". Each file is
// stable-index;parent-list;symbols;copies. Parents are earlier scope indices,
// "-" is the root and "!" marks direct eval. Symbols in inner-index order are
// placement/kind/scope (e.g. mO2), name, count, and an optional link (=s.i)
// or namespace alias (>s.i), separated by ":". "-" omits a use, "+" adds a
// declaration count. Copies like m2=0 put a parent's symbol into another scope.
// Member keys need only be unique: the renamer only reads their refs.
package main

import (
	"bufio"
	"fmt"
	"math/rand"
	"os"
	"sort"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/renamer"
)

var out = bufio.NewWriter(os.Stdout)

func number(s string) uint32 {
	n, err := strconv.ParseUint(s, 10, 32)
	if err != nil {
		panic(err)
	}
	return uint32(n)
}

func refText(r ast.Ref) string { return fmt.Sprintf("%d.%d", r.SourceIndex, r.InnerIndex) }

type forest struct {
	symbols ast.SymbolMap
	roots   []*js_ast.Scope
	stable  []uint32
	uses    map[ast.Ref]js_ast.SymbolUse
	decls   []ast.Ref
	refs    []ast.Ref
	top     []ast.Ref
}

func place(scope *js_ast.Scope, placement byte, r ast.Ref) {
	switch placement {
	case 'm':
		scope.Members[refText(r)] = js_ast.ScopeMember{Ref: r}
	case 'g':
		scope.Generated = append(scope.Generated, r)
	case 'l':
		scope.Label.Ref = r
	case 'd': // Detached
	default:
		panic("placement")
	}
}

func parse(input string) forest {
	files := strings.Split(input, "|")
	f := forest{symbols: ast.NewSymbolMap(len(files)), uses: make(map[ast.Ref]js_ast.SymbolUse)}
	for source, file := range files {
		fields := strings.Split(file, ";")
		f.stable = append(f.stable, number(fields[0]))
		var scopes []*js_ast.Scope
		for _, p := range strings.Split(fields[1], ",") {
			scope := &js_ast.Scope{Members: make(map[string]js_ast.ScopeMember), ContainsDirectEval: strings.HasSuffix(p, "!")}
			scope.Label.Ref = ast.InvalidRef
			if len(scopes) == 0 {
				f.roots = append(f.roots, scope)
			} else {
				scope.Parent = scopes[number(strings.TrimSuffix(p, "!"))]
				scope.Parent.Children = append(scope.Parent.Children, scope)
			}
			scopes = append(scopes, scope)
		}
		for inner, token := range strings.Fields(fields[2]) {
			parts := strings.Split(token, ":")
			r := ast.Ref{SourceIndex: uint32(source), InnerIndex: uint32(inner)}
			s := ast.Symbol{OriginalName: parts[1], Kind: ast.SymbolOther, Link: ast.InvalidRef}
			switch token[1] {
			case 'O':
			case 'U':
				s.Kind = ast.SymbolUnbound
			case 'F':
				s.Flags = ast.MustNotBeRenamed
			case 'J':
				s.Flags = ast.MustStartWithCapitalLetterForJSX
			case 'P':
				s.Kind = ast.SymbolPrivateField
			case 'S':
				s.Kind = ast.SymbolPrivateStaticGetSetPair
			case 'M':
				s.Kind = ast.SymbolMangledProp
			case 'L':
				s.Kind = ast.SymbolLabel
			default:
				panic("kind")
			}
			if len(parts) > 3 {
				link := strings.Split(parts[3][1:], ".")
				target := ast.Ref{SourceIndex: number(link[0]), InnerIndex: number(link[1])}
				if parts[3][0] == '=' {
					s.Link = target
				} else {
					s.NamespaceAlias = &ast.NamespaceAlias{NamespaceRef: target}
				}
			}
			if parts[2] != "-" {
				f.uses[r] = js_ast.SymbolUse{CountEstimate: number(strings.TrimSuffix(parts[2], "+"))}
				if strings.HasSuffix(parts[2], "+") {
					f.decls = append(f.decls, r)
				}
			}
			f.symbols.SymbolsForSource[source] = append(f.symbols.SymbolsForSource[source], s)
			f.refs = append(f.refs, r)
			id := number(parts[0][2:])
			place(scopes[id], token[0], r)
			if id == 0 && token[0] != 'd' {
				f.top = append(f.top, r)
			}
		}
		for _, copy := range strings.Fields(fields[3]) {
			parts := strings.Split(copy[1:], "=")
			place(scopes[number(parts[0])], copy[0], ast.Ref{SourceIndex: uint32(source), InnerIndex: number(parts[1])})
		}
	}
	return f
}

func (f forest) names(r renamer.Renamer) string {
	names := make([]string, len(f.refs))
	for i, ref := range f.refs {
		names[i] = r.NameForSymbol(ref)
	}
	return "[" + strings.Join(names, ",") + "]"
}

func keys(names, omit map[string]uint32) string {
	var list []string
	for k, v := range names {
		if v != 1 {
			panic("unexpected reserved name count")
		}
		if omit[k] == 0 {
			list = append(list, k)
		}
	}
	sort.Strings(list)
	if len(list) > 0 && list[0] == "" {
		list[0] = "<empty>"
	}
	return strings.Join(list, ",")
}

var words = renamer.ComputeReservedNames(nil, ast.SymbolMap{})

func tree(input string, histogram string) {
	f := parse(input)
	reserved := renamer.ComputeReservedNames(f.roots, f.symbols)
	noop := renamer.NewNoOpRenamer(f.symbols)
	var first ast.SlotCounts
	var slots []string
	for i, root := range f.roots {
		symbols := f.symbols.SymbolsForSource[i]
		counts := renamer.AssignNestedScopeSlots(root, symbols)
		first.UnionMax(counts)
		slots = append(slots, fmt.Sprint(counts))
		for _, symbol := range symbols {
			if slot := symbol.NestedScopeSlot; slot.IsValid() {
				slots = append(slots, strconv.Itoa(int(slot.GetIndex())))
			} else {
				slots = append(slots, "-")
			}
		}
	}
	min := renamer.NewMinifyRenamer(f.symbols, first, reserved)
	var top renamer.StableSymbolCountArray
	min.AccumulateSymbolUseCounts(&top, f.uses, f.stable)
	for _, r := range f.decls {
		min.AccumulateSymbolCount(&top, r, 1, f.stable)
	}
	sort.Sort(top)
	var order []string
	for _, s := range top {
		order = append(order, fmt.Sprintf("%d/%s/%d", s.StableSourceIndex, refText(s.Ref), s.Count))
	}
	min.AllocateTopLevelSymbolSlots(top)
	allocated := f.names(min)
	minifier := ast.DefaultNameMinifierJS
	if histogram != "" {
		var freq ast.CharFreq
		freq.Scan(histogram, 1)
		minifier = minifier.ShuffleByCharFreq(freq)
	}
	min.AssignNamesByFrequency(&minifier)
	// NumberRenamer updates the supplied reserved map. Record it before renaming.
	extra := keys(reserved, words)
	num := renamer.NewNumberRenamer(f.symbols, reserved)
	for _, r := range f.top {
		num.AddTopLevelSymbol(r)
	}
	numberedTop := f.names(num)
	ast.FollowAllSymbols(f.symbols)
	nested := make(map[uint32][]*js_ast.Scope)
	for source, root := range f.roots {
		nested[uint32(source)] = root.Children
	}
	num.AssignNamesByScope(nested)
	fmt.Fprintln(out, strings.Join([]string{"tree", input, extra, f.names(noop), strings.Join(order, ","), allocated, strings.Join(slots, ","), histogram, f.names(min), numberedTop, f.names(num)}, "\t"))
}

var names = []string{"a", "a", "a2", "a3", "b", "if", "let", "X", "x", "foo", "foo", "A", "$", "π", "你好", "1-a", "a-b", "🌳", "a�", ""}
var counts = []string{"-", "0", "0+", "1", "1", "1+", "2", "2", "3", "7+", "4294967295+", "4294967294"}

func randomTree(rng *rand.Rand) string {
	var files []string
	var previous, top []string
	for source, stable := range rng.Perm(1 + rng.Intn(3)) {
		var symbols, copies []string
		parents := make([]int, 1+rng.Intn(7))
		labels := make([]bool, len(parents))
		eval := make([]bool, len(parents))
		var scopes []string
		for i := range parents {
			p := "-"
			if i > 0 {
				parents[i] = rng.Intn(i)
				p = strconv.Itoa(parents[i])
			}
			eval[i] = (i == 0 || eval[parents[i]]) && rng.Intn(3) != 0
			if eval[i] {
				p += "!"
			}
			scopes = append(scopes, p)
		}
		n := rng.Intn(18)
		for i := 0; i < n; i++ {
			id := rng.Intn(len(parents))
			placement := "mmmgg"[rng.Intn(5)]
			k := "OOOUFJPMS"[rng.Intn(9)]
			if id > 0 && !labels[id] && rng.Intn(5) == 0 {
				k, placement, labels[id] = 'L', 'l', true
			} else if rng.Intn(12) == 0 {
				id, placement = 0, 'd'
			}
			name := names[rng.Intn(len(names))]
			if k == 'J' && name == "" {
				name = "jsx"
			}
			if k == 'P' || k == 'S' {
				name = "#" + name
			}
			token := fmt.Sprintf("%c%c%d:%s:%s", placement, k, id, name, counts[rng.Intn(len(counts))])
			// Cross-file links only point to top-level declarations. Nested
			// renaming in Go assumes there are no shared nested symbols.
			if len(top) > 0 && rng.Intn(9) == 0 {
				token += ":=" + top[rng.Intn(len(top))]
			} else if len(previous) > 0 && rng.Intn(6) == 0 {
				token += ":>" + previous[rng.Intn(len(previous))]
			}
			ref := fmt.Sprintf("%d.%d", source, i)
			previous = append(previous, ref)
			if id == 0 && placement != 'd' {
				top = append(top, ref)
			}
			symbols = append(symbols, token)
			if placement != 'l' && placement != 'd' && rng.Intn(3) == 0 {
				for child := id + 1; child < len(parents); child++ {
					if parents[child] == id {
						copies = append(copies, fmt.Sprintf("%c%d=%d", "mg"[rng.Intn(2)], child, i))
						break
					}
				}
			}
		}
		files = append(files, fmt.Sprintf("%d;%s;%s;%s", stable, strings.Join(scopes, ","), strings.Join(symbols, " "), strings.Join(copies, " ")))
	}
	return strings.Join(files, "|")
}

// Export names have their own collision counters. Interleave both methods
// on one renamer to check that their state is independent.
func exports(input []string) {
	r := renamer.ExportRenamer{}
	var renamed, minified []string
	for _, name := range input {
		renamed = append(renamed, r.NextRenamedName(name))
		minified = append(minified, r.NextMinifiedName())
	}
	fmt.Fprintf(out, "exports\t%s\t%s\t%s\n", strings.Join(input, ","), strings.Join(renamed, ","), strings.Join(minified, ","))
}

func invalid(name string, kind ast.SymbolKind) {
	sm := ast.NewSymbolMap(1)
	sm.SymbolsForSource[0] = []ast.Symbol{{OriginalName: name, Kind: kind, Link: ast.InvalidRef}}
	r := renamer.NewNumberRenamer(sm, make(map[string]uint32))
	r.AddTopLevelSymbol(ast.Ref{})
	fmt.Fprintf(out, "invalid\t%x\t%t\t%s\n", name, kind == ast.SymbolPrivateField, r.NameForSymbol(ast.Ref{}))
}

func main() {
	defer out.Flush()
	fmt.Fprintf(out, "words\t%s\n", keys(words, nil))
	tree("0;-;;", "")
	tree("1;-;mO0:a:1 mJ0:a:1 mO0:c:- gU0:b:2;|0;-;mO0:d:1 mO0:e:1:=0.0 mO0:f:1:>1.1;", "")
	tree("0;-!,0!,1!,0;gU0:a:2 mF1:b:0 gF2:c:1 gF3:d:1 mO0:hoist:2 gO0:gen:2 mO1:x:1 mO2:y:1 mO3:z:1;m1=4 g1=5 m2=6", "")
	tree("0;-,0,0,1;gO1:gen:2 mO1:b:2 mO1:a:2 mO2:a:2 lL1:a:1 lL2:b:2 lL3:c:0 mP3:#b:0 mM3:b:1;", "")
	tree("0;-;mU0:A:1 mJ0:jsx:42 mO0:foo:1;", "") // Go does not repeat the reserved-name check after JSX.
	tree("0;-,0;gJ1:name:4294967295+ mO1:y:1 gO0:w:4294967295+ mO0:z:1;", "")
	tree("0;-,0,1,1,0;mO0:x:1 mO0:x2:0 mO1:x:1 mO1:x:0 mO2:x:0 mO3:x:0 mO4:x:1 gO4:x:1;g1=0", "")
	tree("0;-,0;gO1::1 gO1:9%:1 gJ1:h-1:1 mP1:#:1 mP1:#3-π:1 mP1:🌲x:1 mF1:?:0 dO0:dead:-;", "")
	tree("0;-,0,1;mP1:#a:1 mP2:#a:1 mP2:#a2:0 gP2:#a:1 mO1:var:1 gO1:yield:1;", "")
	tree("0;-;mO0:x:1 gO0:y:1:=0.0 mO0:z:1:>0.1 mO0:w:2:>0.2;", "")
	// The shuffled alphabet generates "if" at index 55. Only labels and
	// regular identifiers skip the keyword, even when "f" itself is reserved.
	parents := []string{"-"}
	symbols := []string{"mU0:f:0"}
	for i := 1; i <= 60; i++ {
		parents = append(parents, strconv.Itoa(i-1))
		symbols = append(symbols, fmt.Sprintf("lL%d:label:1 mO%d:a:1 gP%d:#a:1 mM%d:prop:1", i, i, i, i))
	}
	tree("0;"+strings.Join(parents, ",")+";"+strings.Join(symbols, " ")+";", "fffi")
	rng := rand.New(rand.NewSource(5621))
	for i := 0; i < 2048; i++ {
		input := randomTree(rng)
		histogram := ""
		if i%2 == 1 {
			histogram = fmt.Sprintf("$$xXx%d%s", i, names[rng.Intn(len(names))])
		}
		tree(input, histogram)
	}
	exports([]string{"a", "a", "a", "a2", "a2", "a23", "a", "", "", "2", "π", "π"})
	var long []string
	for i := 0; i < 3600; i++ {
		long = append(long, strconv.Itoa(i))
	}
	exports(long)
	for i := 0; i < 128; i++ {
		var input []string
		for j := 0; j < 32; j++ {
			input = append(input, names[rng.Intn(len(names))])
		}
		exports(input)
	}
	for _, raw := range []string{"\xff", "x\x80y", "\xc0\x80", "a\xe2\x82", "\xed\xa0\x80", "a\xf0\x9f\x8c", "\x00", "π\xff中"} {
		invalid(raw, ast.SymbolOther)
		invalid("#"+raw, ast.SymbolPrivateField)
	}
}
