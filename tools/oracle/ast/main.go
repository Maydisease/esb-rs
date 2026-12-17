// Writes golden data for the Rust port of "internal/ast" by running the real
// Go implementation on generated inputs. See the logger oracle for the format.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
)

type rng struct{ state uint64 }

func (r *rng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *rng) intn(n int) int { return int(r.next() % uint64(n)) }

var out = bufio.NewWriter(os.Stdout)

func h(s string) string { return hex.EncodeToString([]byte(s)) }

func b(v bool) string {
	if v {
		return "1"
	}
	return "0"
}

func emit(fields ...string) {
	out.WriteString(strings.Join(fields, "\t"))
	out.WriteByte('\n')
}

func main() {
	defer out.Flush()
	r := &rng{state: 0x853C49E6748FEA9B}

	for kind := ast.ImportEntryPoint; kind <= ast.ImportURL; kind++ {
		emit("importkind", fmt.Sprint(int(kind)), kind.StringForMetafile(), b(kind.IsFromCSS()), b(kind.MustResolveToCSS()))
	}

	for kind := ast.SymbolUnbound; kind <= ast.SymbolOther; kind++ {
		for _, flags := range []ast.SymbolFlags{0, ast.MustNotBeRenamed} {
			symbol := ast.Symbol{Kind: kind, Flags: flags}
			emit("symbolkind", fmt.Sprint(int(kind)), fmt.Sprint(int(flags)), b(kind.IsPrivate()), b(kind.IsHoisted()),
				b(kind.IsHoistedOrFunction()), b(kind.IsFunction()), b(kind.IsUnboundOrInjected()), fmt.Sprint(int(symbol.SlotNamespace())))
		}
	}

	for _, index := range []uint32{0, 1, 2, 12345, 0x7FFFFFFF, 0xFFFFFFFE} {
		i := ast.MakeIndex32(index)
		emit("index32", fmt.Sprint(index), b(i.IsValid()), fmt.Sprint(i.GetIndex()), b(ast.Index32{}.IsValid()))
	}

	// Name minification
	alphabet := "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$-. \xFF\xE4"
	for i := 0; i < 300; i++ {
		var freq ast.CharFreq
		fields := []string{"minifier", b(i%2 == 0)}
		scans := r.intn(4)
		fields = append(fields, fmt.Sprint(scans))
		for j := 0; j < scans; j++ {
			var sb strings.Builder
			for k, n := 0, r.intn(60); k < n; k++ {
				// Skew the distribution so that there are both ties and clear winners
				c := alphabet[r.intn(len(alphabet))]
				if r.intn(3) == 0 {
					c = alphabet[r.intn(8)*7]
				}
				sb.WriteByte(c)
			}
			delta := int32(r.intn(5)) - 1
			freq.Scan(sb.String(), delta)
			fields = append(fields, h(sb.String()), fmt.Sprint(delta))
		}
		if i%7 == 0 {
			var other ast.CharFreq
			other.Scan("zzzzZZ99__$$", 3)
			freq.Include(&other)
			fields = append(fields, "1")
		} else {
			fields = append(fields, "0")
		}
		minifier := ast.DefaultNameMinifierJS
		if i%2 != 0 {
			minifier = ast.DefaultNameMinifierCSS
		}
		shuffled := minifier.ShuffleByCharFreq(freq)
		var names []string
		for _, n := range []int{0, 1, 25, 26, 51, 52, 53, 54, 63, 64, 100, 3000, 3455, 3456, 3457, 123456, 99999999, r.intn(1 << 30)} {
			names = append(names, fmt.Sprintf("%d=%s/%s", n, minifier.NumberToMinifiedName(n), shuffled.NumberToMinifiedName(n)))
		}
		var counts []string
		for _, count := range freq {
			counts = append(counts, fmt.Sprint(count))
		}
		emit(append(fields, strings.Join(counts, ","), strings.Join(names, ","))...)
	}

	// Symbol merging
	for i := 0; i < 400; i++ {
		sourceCount := 1 + r.intn(3)
		symbols := ast.NewSymbolMap(sourceCount)
		fields := []string{"merge", fmt.Sprint(sourceCount)}
		var refs []ast.Ref
		for s := 0; s < sourceCount; s++ {
			count := 1 + r.intn(6)
			fields = append(fields, fmt.Sprint(count))
			for j := 0; j < count; j++ {
				symbol := ast.Symbol{
					OriginalName:     fmt.Sprintf("s%d_%d", s, j),
					Link:             ast.InvalidRef,
					UseCountEstimate: uint32(r.intn(5)),
					Flags:            ast.SymbolFlags(r.intn(4)),
				}
				fields = append(fields, fmt.Sprint(symbol.UseCountEstimate), fmt.Sprint(int(symbol.Flags)))
				symbols.SymbolsForSource[s] = append(symbols.SymbolsForSource[s], symbol)
				refs = append(refs, ast.Ref{SourceIndex: uint32(s), InnerIndex: uint32(j)})
			}
		}
		mergeCount := r.intn(8)
		fields = append(fields, fmt.Sprint(mergeCount))
		var results []string
		for j := 0; j < mergeCount; j++ {
			old := refs[r.intn(len(refs))]
			new := refs[r.intn(len(refs))]

			fields = append(fields, fmt.Sprintf("%d:%d", old.SourceIndex, old.InnerIndex), fmt.Sprintf("%d:%d", new.SourceIndex, new.InnerIndex))

			// Merging in a way that creates a cycle isn't something that ever
			// happens. Note that the Rust test has to make these same calls
			// because following symbols also updates their links.
			if ast.FollowSymbols(symbols, old) == ast.FollowSymbols(symbols, new) && old != new {
				new = old
			}
			result := ast.MergeSymbols(symbols, old, new)
			results = append(results, fmt.Sprintf("%d:%d", result.SourceIndex, result.InnerIndex))
		}
		if r.intn(2) == 0 {
			ast.FollowAllSymbols(symbols)
			fields = append(fields, "1")
		} else {
			fields = append(fields, "0")
		}
		var state []string
		for _, ref := range refs {
			symbol := symbols.Get(ref)
			followed := ast.FollowSymbols(symbols, ref)
			state = append(state, fmt.Sprintf("%s/%d/%d/%d:%d/%d:%d", symbol.OriginalName, symbol.UseCountEstimate, int(symbol.Flags),
				int32(symbol.Link.SourceIndex), int32(symbol.Link.InnerIndex), followed.SourceIndex, followed.InnerIndex))
		}
		emit(append(fields, strings.Join(results, ","), strings.Join(state, ","))...)
	}

	var counts ast.SlotCounts = [4]uint32{1, 5, 0, 7}
	counts.UnionMax(ast.SlotCounts{3, 2, 0, 9})
	emit("slotcounts", fmt.Sprint(counts[0]), fmt.Sprint(counts[1]), fmt.Sprint(counts[2]), fmt.Sprint(counts[3]))
	emit("keyword", ast.AssertKeyword.String(), ast.WithKeyword.String())
}
