// Run with tools/run_oracle.sh sourcemap. This lives in the Go package to
// access encodeVLQ, appendMappingToBuffer and the fields of LineOffsetTable.
// Each TSV line contains a case kind, inputs, then the actual Go results.
// Byte strings are hex except for the ASCII VLQ and mapping alphabets.
package sourcemap

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"math"
	"math/rand"
	"os"
	"strings"
	"testing"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/logger"
)

func TestZZOracle(t *testing.T) {
	f, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	w := bufio.NewWriter(f)
	r := rand.New(rand.NewSource(157))
	oracleVLQ(w, r)
	oracleFind(w, r)
	oracleOffsets(w, r)
	oraclePieces(w, r)
	oracleTables(w, r)
	oracleChunks(w, r)
	if err := w.Flush(); err != nil {
		t.Fatal(err)
	}
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
}

func oracleDecode(data []byte, start int) (result string) {
	// The byte decoder expects a terminator, the UTF-16 decoder validates it.
	defer func() {
		if recover() != nil {
			result = "panic"
		}
	}()
	value, end := DecodeVLQ(data, start)
	return fmt.Sprintf("%d,%d", value, end)
}

func oracleDecode16(data []uint16) string {
	value, end, ok := DecodeVLQUTF16(data)
	if !ok {
		return "-"
	}
	return fmt.Sprintf("%d,%d", value, end)
}

func oracleVLQ(w *bufio.Writer, r *rand.Rand) {
	// A negative signed VLQ never shifts down to zero in Go. Only pass
	// values for which the real encoder terminates. MinInt wraps to 1.
	encode := func(value int) {
		data := encodeVLQ([]byte("p:"), value)
		units := make([]uint16, len(data)-2)
		for i, c := range data[2:] {
			units[i] = uint16(c)
		}
		fmt.Fprintf(w, "vlq\t%d\t%s\t%s\t%s\n", value, data, oracleDecode(data, 2), oracleDecode16(units))
	}
	encode(math.MinInt)
	for value := -514; value <= 514; value++ {
		encode(value)
	}
	// Both signs at every digit transition, as well as signed integer limits.
	for bit := 10; bit <= 62; bit++ {
		for delta := -2; delta <= 2; delta++ {
			if n := (1 << bit) + delta; n < (1 << 62) {
				encode(n)
				encode(-n)
			}
		}
	}
	for i := 0; i < 1000; i++ {
		encode(int(int32(r.Uint32())))
	}

	decode := func(s string, start int, high uint16) {
		var text strings.Builder
		var units []uint16
		for _, b := range []byte(s[start:]) {
			u := high | uint16(b)
			units = append(units, u)
			fmt.Fprintf(&text, "%04x", u)
		}
		fmt.Fprintf(w, "decode\t%x\t%d\t%s\t%s\t%s\n", s, start, text.String(), oracleDecode([]byte(s), start), oracleDecode16(units))
	}
	for _, s := range []string{"", "B", "!", "g", "g,", "g+A", "///", "/;", "A?", "++//A", "ggggggC",
		strings.Repeat("/", 100) + "P", strings.Repeat("g", 100) + "B"} {
		decode(s, 0, 0)
	}
	for i := 0; i < 256; i++ {
		decode("!"+string([]byte{byte(i), 'A'}), 1, 0)
		decode("!/"+string([]byte{byte(i), 'A'}), 1, 0xd800)
	}
	for i := 0; i < 400; i++ {
		s := []byte{'x', 'y'}
		for n := r.Intn(20); n > 0; n-- {
			s = append(s, base64[32+r.Intn(32)])
		}
		s = append(s, base64[r.Intn(32)], ',')
		decode(string(s), 2, 0)
	}
}

// Mappings are space-separated, each with six comma-separated fields.
// GetIndex returns MaxUint32 for an absent name.
func oracleMap(sm *SourceMap) string {
	var parts []string
	for _, m := range sm.Mappings {
		parts = append(parts, fmt.Sprintf("%d,%d,%d,%d,%d,%d", m.GeneratedLine, m.GeneratedColumn,
			m.SourceIndex, m.OriginalLine, m.OriginalColumn, m.OriginalName.GetIndex()))
	}
	return strings.Join(parts, " ")
}

func oracleFind(w *bufio.Writer, r *rand.Rand) {
	check := func(sm SourceMap, line, column int32) {
		index := -1
		if m := sm.Find(line, column); m != nil {
			for i := range sm.Mappings {
				if &sm.Mappings[i] == m {
					index = i
					break
				}
			}
		}
		fmt.Fprintf(w, "find\t%s\t%d\t%d\t%d\n", oracleMap(&sm), line, column, index)
	}
	sm := SourceMap{Mappings: []Mapping{
		{GeneratedLine: math.MinInt32, GeneratedColumn: math.MinInt32},
		{GeneratedLine: 0, GeneratedColumn: 2}, {GeneratedLine: 0, GeneratedColumn: 2, SourceIndex: 1},
		{GeneratedLine: 0, GeneratedColumn: 9}, {GeneratedLine: 3, GeneratedColumn: 0},
		{GeneratedLine: math.MaxInt32, GeneratedColumn: math.MaxInt32},
	}}
	for _, line := range []int32{math.MinInt32, -1, 0, 1, 3, math.MaxInt32} {
		for _, col := range []int32{math.MinInt32, -1, 0, 1, 2, 3, 8, 9, math.MaxInt32} {
			check(sm, line, col)
		}
	}
	for i := 0; i < 500; i++ {
		sm := SourceMap{}
		var line, column int32
		for n := r.Intn(12); n > 0; n-- {
			if r.Intn(3) == 0 {
				line += int32(r.Intn(2) + 1)
				column = 0
			}
			column += int32(r.Intn(5))
			sm.Mappings = append(sm.Mappings, Mapping{GeneratedLine: line, GeneratedColumn: column,
				SourceIndex: int32(n), OriginalName: ast.MakeIndex32(uint32(n))})
		}
		check(sm, int32(r.Intn(int(line)+2)), int32(r.Intn(16)))
	}
}

var oracleChars = []string{"a", "abc", " ", "\x00", "\t", "\r", "\n", "\r\n", "\u2028", "\u2029",
	"é", "中", "😀", "\U0010ffff", "\ufeff", "\ufffd", "\x80", "\xff", "\xc0\x80", "\xed\xa0\x80", "\xf0\x9f"}

func oracleText(r *rand.Rand, n int) string {
	var s strings.Builder
	for ; n > 0; n-- {
		s.WriteString(oracleChars[r.Intn(len(oracleChars))])
	}
	return s.String()
}

func oracleOffset(a LineColumnOffset) string { return fmt.Sprintf("%d,%d", a.Lines, a.Columns) }

func oracleOffsets(w *bufio.Writer, r *rand.Rand) {
	check := func(a, b LineColumnOffset, text string) {
		sum, bytes, str := a, a, a
		sum.Add(b)
		bytes.AdvanceBytes([]byte(text))
		str.AdvanceString(text)
		fmt.Fprintf(w, "offset\t%s\t%s\t%x\t%t\t%s\t%s\t%s\n", oracleOffset(a), oracleOffset(b), text, a.ComesBefore(b), oracleOffset(sum), oracleOffset(bytes), oracleOffset(str))
	}
	check(LineColumnOffset{}, LineColumnOffset{}, "")
	check(LineColumnOffset{math.MaxInt, math.MaxInt}, LineColumnOffset{0, 1}, "x\n")
	for i := 0; i < 400; i++ {
		check(LineColumnOffset{r.Intn(5) - 1, r.Intn(10) - 1}, LineColumnOffset{r.Intn(4) - 1, r.Intn(10) - 1}, oracleText(r, r.Intn(16)))
	}
}

func oracleState(s SourceMapState) string {
	return fmt.Sprintf("%d,%d,%d,%d,%d,%d,%t", s.GeneratedLine, s.GeneratedColumn, s.SourceIndex, s.OriginalLine, s.OriginalColumn, s.OriginalName, s.HasOriginalName)
}

func oracleRandomState(r *rand.Rand) SourceMapState {
	number := func() int {
		if r.Intn(6) == 0 {
			return int(int32(r.Uint32()))
		}
		return r.Intn(1000)
	}
	return SourceMapState{r.Intn(4), number(), number(), number(), number(), number(), r.Intn(2) == 0}
}

func oracleBuffer(r *rand.Rand) MappingsBuffer {
	var buf MappingsBuffer
	var prev SourceMapState
	for n := 1 + r.Intn(10); n > 0; n-- {
		if r.Intn(3) == 0 {
			buf.Data = append(buf.Data, strings.Repeat(";", 1+r.Intn(3))...)
			prev.GeneratedColumn = 0
		}
		var last byte
		if len(buf.Data) > 0 {
			last = buf.Data[len(buf.Data)-1]
		}
		next := oracleRandomState(r)
		next.GeneratedColumn = prev.GeneratedColumn + r.Intn(60)
		omit := r.Intn(4) == 0
		if omit {
			next.HasOriginalName = false
		}
		var name ast.Index32
		buf.Data, name = appendMappingToBuffer(buf.Data, last, prev, next, omit)
		if !buf.FirstNameOffset.IsValid() {
			buf.FirstNameOffset = name
		}
		if omit {
			prev.GeneratedColumn = next.GeneratedColumn
		} else {
			if !next.HasOriginalName {
				next.OriginalName = prev.OriginalName
			}
			prev = next
		}
	}
	return buf
}

func oracleResult(f func() string) (s string) {
	defer func() {
		if err := recover(); err != nil {
			s = "panic"
			if msg, ok := err.(string); ok {
				s += ":" + msg
			}
		}
	}()
	return f()
}

func oracleAppend(w *bufio.Writer, prefix string, prev, start SourceMapState, buf MappingsBuffer) {
	result := oracleResult(func() string {
		j := helpers.Joiner{}
		j.AddBytes([]byte(prefix))
		AppendSourceMapChunk(&j, prev, start, buf)
		return hex.EncodeToString(j.Done())
	})
	fmt.Fprintf(w, "append\t%x\t%s\t%s\t%s\t%d\t%s\n", prefix, oracleState(prev), oracleState(start), buf.Data, buf.FirstNameOffset.GetIndex(), result)
}

func oraclePieces(w *bufio.Writer, r *rand.Rand) {
	finalize := func(prefix, mappings, suffix string, shifts ...SourceMapShift) {
		p := SourceMapPieces{[]byte(prefix), []byte(mappings), []byte(suffix)}
		var items []string
		for _, s := range shifts {
			items = append(items, oracleOffset(s.Before)+":"+oracleOffset(s.After))
		}
		result := oracleResult(func() string { return hex.EncodeToString(p.Finalize(shifts)) })
		fmt.Fprintf(w, "finalize\t%x\t%s\t%x\t%s\t%t\t%s\n", prefix, mappings, suffix, strings.Join(items, " "), p.HasContent(), result)
	}
	zero := SourceMapShift{}
	shift := func(line, col, delta int) SourceMapShift {
		return SourceMapShift{LineColumnOffset{line, col}, LineColumnOffset{line, col + delta}}
	}
	finalize("", "", "")
	finalize("prefix", "", "", zero)
	finalize("", "", "suffix", zero)
	finalize("", "AAAA", "", zero)
	finalize("", ";", "", zero, shift(0, 0, 1))
	finalize("\xff", "AAAAA,E,EAAC,MAAA,IAAA;CAAA;QAAA", "\x00", zero,
		shift(0, 2, 17), shift(0, 3, 20), shift(0, 4, 18), shift(0, 10, -1), shift(1, 4, 1), shift(2, 1, 5))
	finalize("", ";AAAA", "", zero, SourceMapShift{After: LineColumnOffset{1, 0}})
	finalize("", "g", "", zero, zero)
	var empty SourceMapState
	for _, data := range []string{"", ";;", "g", "AA", "AAA", "A", "A;AAAA", "A,AAAA", ";;AAAA", "AAAAA", "AAAA,CAAAA"} {
		buf := MappingsBuffer{Data: []byte(data)}
		if len(data) == 5 || len(data) == 10 {
			buf.FirstNameOffset = ast.MakeIndex32(uint32(len(data) - 1))
		}
		oracleAppend(w, "AAAA", SourceMapState{GeneratedColumn: 17, OriginalName: 5}, SourceMapState{GeneratedColumn: 23, OriginalName: 99}, buf)
	}
	oracleAppend(w, "", empty, SourceMapState{GeneratedLine: -1}, MappingsBuffer{Data: []byte("AAAA")})
	oracleAppend(w, "", empty, empty, MappingsBuffer{Data: []byte("AAAA"), FirstNameOffset: ast.MakeIndex32(1)})
	for i := 0; i < 700; i++ {
		buf := oracleBuffer(r)
		prefix := []string{"", "AAAA", ";", "\"", "ABC\x00"}[r.Intn(5)]
		prev, start := oracleRandomState(r), oracleRandomState(r)
		if i%2 == 0 {
			start.GeneratedLine = 0
		}
		oracleAppend(w, prefix, prev, start, buf)
		shifts := []SourceMapShift{zero}
		line, col := 0, 0
		for n := r.Intn(9); n > 0; n-- {
			if r.Intn(4) == 0 {
				line += r.Intn(3) + 1
				col = 0
			}
			col += r.Intn(20)
			shifts = append(shifts, shift(line, col, r.Intn(90)-30))
		}
		finalize(prefix, string(buf.Data), "\"}", shifts...)
	}
}

// Each line records the absolute start, the relative first non-ASCII byte,
// and every column entry (including inside code points and at EOF).
func oracleTables(w *bufio.Writer, r *rand.Rand) {
	check := func(text string, approximate int32) {
		result := oracleResult(func() string {
			var rows []string
			for _, line := range GenerateLineOffsetTables(text, approximate) {
				columns := "-"
				if line.columnsForNonASCII != nil {
					var values []string
					for _, n := range line.columnsForNonASCII {
						values = append(values, fmt.Sprint(n))
					}
					columns = strings.Join(values, ",")
				}
				rows = append(rows, fmt.Sprintf("%d:%d:%s", line.byteOffsetToStartOfLine, line.byteOffsetToFirstNonASCII, columns))
			}
			return strings.Join(rows, " ")
		})
		fmt.Fprintf(w, "tables\t%x\t%d\t%s\n", text, approximate, result)
	}
	check("", -1)
	check("", 0)
	check(strings.Repeat("a", 2048)+"😀\r\n\u2029", 1)
	for _, ending := range []string{"", "\n", "\r", "\r\n", "\u2028", "\u2029", "\r\r\n\n"} {
		for _, text := range oracleChars {
			check(text+ending, 0)
			check("abc"+text+ending+"😀x"+ending+"z", 20)
		}
	}
	for i := 0; i < 256; i++ {
		check(string([]byte{byte(i)}), 0)
	}
	for i := 0; i < 600; i++ {
		check(oracleText(r, r.Intn(40)), int32(r.Intn(10)))
	}
}

// A step gives the original byte offset, name, and length of the generated
// output at AddSourceMapping. GenerateChunk sees the whole output.
type oracleStep struct {
	loc    int32
	name   string
	length int
}

func oracleChunk(w *bufio.Writer, text string, input *SourceMap, ascii bool, output string, steps ...oracleStep) {
	maps := "-"
	var names, script []string
	if input != nil {
		maps = oracleMap(input)
		for _, name := range input.Names {
			names = append(names, fmt.Sprintf("x%x", name))
		}
	}
	for _, step := range steps {
		script = append(script, fmt.Sprintf("%d,%x,%d", step.loc, step.name, step.length))
	}
	result := oracleResult(func() string {
		b := MakeChunkBuilder(input, GenerateLineOffsetTables(text, 0), ascii)
		data := []byte(output)
		for _, step := range steps {
			b.AddSourceMapping(logger.Loc{Start: step.loc}, step.name, data[:step.length])
		}
		chunk := b.GenerateChunk(data)
		var quoted []string
		for _, name := range chunk.QuotedNames {
			quoted = append(quoted, hex.EncodeToString(name))
		}
		return fmt.Sprintf("ok\t%s\t%d\t%s\t%s\t%d\t%t", chunk.Buffer.Data, chunk.Buffer.FirstNameOffset.GetIndex(), strings.Join(quoted, " "), oracleState(chunk.EndState), chunk.FinalGeneratedColumn, chunk.ShouldIgnore)
	})
	fmt.Fprintf(w, "chunk\t%x\t%s\t%s\t%t\t%x\t%s\t%s\n", text, maps, strings.Join(names, " "), ascii, output, strings.Join(script, " "), result)
}

func oracleChunks(w *bufio.Writer, r *rand.Rand) {
	oracleChunk(w, "", nil, false, "")
	oracleChunk(w, "", nil, false, "\r\n\n\u2028😀")
	oracleChunk(w, "abc", nil, false, "\n\nabc\r\n\n  😀x", oracleStep{1, "a", 2}, oracleStep{2, "b", 10})
	oracleChunk(w, "abc", nil, false, "xyza", oracleStep{0, "", 0}, oracleStep{0, "other", 0}, oracleStep{0, "", 2}, oracleStep{0, "x", 3}, oracleStep{1, "x", 3})
	// The printer can split a CRLF or a multi-byte code point between updates.
	oracleChunk(w, "abc", nil, false, "\r\n😀", oracleStep{0, "", 1}, oracleStep{1, "", 3}, oracleStep{2, "", 6})
	// Missing locations, invalid indices, and outputs that shrink.
	oracleChunk(w, "", nil, false, "", oracleStep{-1, "", 0})
	oracleChunk(w, "", nil, false, "", oracleStep{-2, "", 0})
	oracleChunk(w, "", nil, false, "", oracleStep{math.MaxInt32, "", 0})
	oracleChunk(w, "é", nil, false, "", oracleStep{3, "", 0})
	oracleChunk(w, "abc", nil, false, "abc", oracleStep{0, "", 2}, oracleStep{1, "", 1})
	oracleChunk(w, "abc", &SourceMap{Mappings: []Mapping{{OriginalName: ast.MakeIndex32(1)}}}, false, "", oracleStep{0, "", 0})
	for _, text := range []string{"a\r\nb\rc\n", "aé😀中\xff", "x\u2028y\u2029", "\xe2\x80"} {
		for i := 0; i <= len(text); i++ {
			oracleChunk(w, text, nil, false, text, oracleStep{int32(i), "name", i})
		}
	}

	names := []string{"", "", "x", "x", "alpha", "\t\r\n\"\\", "😀", "早", "\u2028", "\ufeff", "\xed\xa0\x80", "\xff", "\x00"}
	nested := &SourceMap{
		Names: []string{"outer", "", "😀", "\xed\xa0\x80"},
		Mappings: []Mapping{
			{OriginalName: ast.MakeIndex32(0), SourceIndex: 2, OriginalLine: 7},
			{GeneratedColumn: 1, OriginalLine: math.MaxInt32, OriginalColumn: 41},
			{GeneratedColumn: 2, OriginalName: ast.MakeIndex32(1)},
			{GeneratedLine: 2, OriginalName: ast.MakeIndex32(2)},
			{GeneratedLine: 2, GeneratedColumn: 1, OriginalName: ast.MakeIndex32(3)},
		},
	}
	for _, ascii := range []bool{false, true} {
		oracleChunk(w, "abc\nx\nyz", nested, ascii, "a\nb\n\ncd", oracleStep{0, "a", 0}, oracleStep{1, "b", 1}, oracleStep{2, "c", 2}, oracleStep{4, "d", 3}, oracleStep{6, "e", 5}, oracleStep{7, "f", 6})
	}
	// Reuse distant names in both directions after intervening nameless
	// mappings. Cross the 1- and 2-digit VLQ boundaries for name deltas.
	var wide []oracleStep
	for i := 0; i <= 514; i++ {
		wide = append(wide, oracleStep{int32(i), fmt.Sprintf("n%d", i), i})
	}
	for _, index := range []int{0, 514, 2, 18, 3, 515, 4} {
		wide = append(wide, oracleStep{0, "", len(wide)}, oracleStep{1, fmt.Sprintf("n%d", index), len(wide) + 1})
	}
	oracleChunk(w, strings.Repeat("a", 515), nil, false, strings.Repeat("x", len(wide)), wide...)

	for trial := 0; trial < 1500; trial++ {
		text := oracleText(r, r.Intn(25))
		var locations []int32
		for i := range text {
			locations = append(locations, int32(i))
		}
		locations = append(locations, int32(len(text)))
		var input *SourceMap
		if trial%3 == 0 {
			input = &SourceMap{Names: nested.Names}
			for line := range GenerateLineOffsetTables(text, 0) {
				for col, n := 0, r.Intn(4); n > 0; n-- {
					var name ast.Index32
					if r.Intn(2) == 0 {
						name = ast.MakeIndex32(uint32(r.Intn(len(input.Names))))
					}
					input.Mappings = append(input.Mappings, Mapping{
						GeneratedLine: int32(line), GeneratedColumn: int32(col), SourceIndex: int32(r.Intn(10)),
						OriginalLine: int32(r.Intn(2000)), OriginalColumn: int32(r.Intn(30000)), OriginalName: name})
					col += r.Intn(4)
				}
			}
		}
		var output strings.Builder
		var steps []oracleStep
		for n := r.Intn(32); n > 0; n-- {
			output.WriteString(oracleText(r, r.Intn(4)))
			loc := locations[r.Intn(len(locations))]
			name := names[r.Intn(len(names))]
			if len(steps) > 0 && r.Intn(4) == 0 {
				prev := steps[len(steps)-1]
				loc = prev.loc
				if r.Intn(2) == 0 {
					name = prev.name
				}
			}
			steps = append(steps, oracleStep{loc, name, output.Len()})
		}
		output.WriteString(oracleText(r, r.Intn(5)))
		oracleChunk(w, text, input, trial%2 == 0, output.String(), steps...)
	}
}
