// Writes golden data for the Rust port of "internal/logger" by running the
// real Go implementation on generated inputs. Every line is self-describing:
// the kind of case, then the inputs, then the expected outputs. Strings are
// hex-encoded so they can contain arbitrary bytes.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/logger"
)

type rng struct{ state uint64 }

func (r *rng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *rng) intn(n int) int { return int(r.next() % uint64(n)) }

func (r *rng) pick(items []string) string { return items[r.intn(len(items))] }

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

var codePieces = []string{
	"a", "b", "foo", "bar", " ", " ", "  ", "\t", "\t", "\n", "\r\n", "\r", "\u2028", "\u2029",
	"=", "=>", "==", "\"", "'", "`", "\\", "${", "}", "0", "12", "3.5_e", "\\012", "/*", "*/", "//",
	"é", "世界", "😀", "\uFEFF", "\xFF", "\x80", "\xE2\x82", "\xED\xA0\x80", ";", "(", ")", ".",
}

func randomCode(r *rng, maxPieces int) string {
	var sb strings.Builder
	n := r.intn(maxPieces + 1)
	for i := 0; i < n; i++ {
		sb.WriteString(r.pick(codePieces))
	}
	return sb.String()
}

var textPieces = []string{
	"The", "quick", "brown", "fox", "jumps", "over", "a", "lazy", "dog.", "\"quoted\"", "  ", " ", " ", " ",
	"https://esbuild.github.io/api/#target.", "(https://example.com/a?b=c)", "https://x.y", "\n", "naïve", "世界",
	"supercalifragilisticexpialidocious-and-then-some-more-text-to-be-long", "https://",
}

func randomText(r *rng, maxPieces int) string {
	var sb strings.Builder
	n := 1 + r.intn(maxPieces)
	for i := 0; i < n; i++ {
		if i > 0 && r.intn(3) != 0 {
			sb.WriteByte(' ')
		}
		sb.WriteString(r.pick(textPieces))
	}
	return sb.String()
}

func randomLineText(r *rng) string {
	switch r.intn(8) {
	case 0:
		return ""
	case 1:
		// A really long line
		return strings.Repeat(randomCode(r, 6)+"x", 20+r.intn(40))
	case 2:
		// Multiple lines
		return randomCode(r, 10) + "\n" + randomCode(r, 10)
	default:
		return randomCode(r, 14)
	}
}

func randomData(r *rng, fields *[]string) logger.MsgData {
	data := logger.MsgData{Text: randomText(r, 14), DisableMaximumWidth: r.intn(4) == 0}
	*fields = append(*fields, h(data.Text), b(data.DisableMaximumWidth))
	if r.intn(4) == 0 {
		*fields = append(*fields, "0")
		return data
	}
	loc := &logger.MsgLocation{
		File:     logger.PrettyPaths{Abs: r.pick([]string{"/abs/dir/file.js", "C:\\dir\\file.ts", ""}), Rel: r.pick([]string{"dir/file.js", "file.ts", "<stdin>"})},
		LineText: randomLineText(r),
		Line:     r.pick2([]int{-1, 0, 1, 2, 9, 10, 123, 99999}),
	}
	n := len(loc.LineText)
	switch r.intn(6) {
	case 0:
		loc.Column = -1 + r.intn(3)
	case 1:
		loc.Column = n + r.intn(3)
	default:
		loc.Column = r.intn(n + 1)
	}
	switch r.intn(6) {
	case 0:
		loc.Length = -1
	case 1:
		loc.Length = 0
	case 2:
		loc.Length = n + 2
	default:
		loc.Length = r.intn(n + 1)
	}
	if r.intn(3) == 0 {
		loc.Suggestion = r.pick([]string{"with", "\"use strict\"", "世界"})
	}
	data.Location = loc
	*fields = append(*fields, "1", h(loc.File.Abs), h(loc.File.Rel), fmt.Sprint(loc.Line), fmt.Sprint(loc.Column),
		fmt.Sprint(loc.Length), h(loc.LineText), h(loc.Suggestion))
	return data
}

func (r *rng) pick2(items []int) int { return items[r.intn(len(items))] }

// The logger writes directly to "os.Stderr", so swap it out for a file
func captureStderr(fn func()) string {
	file, err := os.CreateTemp("", "esbuild-oracle-stderr")
	if err != nil {
		panic(err)
	}
	defer os.Remove(file.Name())
	old := os.Stderr
	os.Stderr = file
	fn()
	os.Stderr = old
	file.Close()
	data, err := os.ReadFile(file.Name())
	if err != nil {
		panic(err)
	}
	return string(data)
}

func main() {
	defer out.Flush()
	r := &rng{state: 0x2545F4914F6CDD1D}

	// PlatformIndependentPathDirBaseExt
	paths := []string{
		"", "/", "\\", "a", "a.js", "/a.js", "/a/b.js", "/a/b/", "/a/b//", "a/b.c.d", "c:/", "c:\\x.y", "z:/a", "Z:/a",
		"C:\\a\\b.module.css", "a.module.css", ".css", ".module.css", "x/.module.css", "a.b.css", "//", "a//", "/a/.b",
		"dir.with.dots/file", "c:/a/", "c:", "c:a", "世界/文件.名", "a\\b/c\\d.e",
	}
	for i := 0; i < 400; i++ {
		var sb strings.Builder
		for j, n := 0, r.intn(10); j < n; j++ {
			sb.WriteString(r.pick([]string{"/", "\\", ".", ":", "a", "b", "C", "z", "css", "module", ".css", "é"}))
		}
		paths = append(paths, sb.String())
	}
	for _, path := range paths {
		dir, base, ext := logger.PlatformIndependentPathDirBaseExt(path)
		emit("dirbaseext", h(path), h(dir), h(base), h(ext))
	}

	// Msg.String
	for i := 0; i < 2500; i++ {
		options := logger.OutputOptions{
			LogStyle:      logger.LogStyle(r.pick2([]int{0, 0, 0, 1, 2})),
			IncludeSource: r.intn(5) != 0,
			PathStyle:     logger.PathStyle(r.intn(2)),
		}
		info := logger.TerminalInfo{
			UseColorEscapes: r.intn(2) == 0,
			Width:           r.pick2([]int{0, 1, 2, 3, 5, 12, 20, 40, 80, 80, 101, 120, 200}),
		}
		msg := logger.Msg{
			Kind: logger.MsgKind(r.intn(6)),
			ID:   logger.MsgID(r.intn(int(logger.MsgID_END) + 1)),
		}
		if r.intn(5) == 0 {
			msg.PluginName = r.pick([]string{"my-plugin", "插件"})
		}
		fields := []string{"format", fmt.Sprint(int(options.LogStyle)), b(info.UseColorEscapes), fmt.Sprint(info.Width),
			b(options.IncludeSource), fmt.Sprint(int(options.PathStyle)), fmt.Sprint(int(msg.Kind)), fmt.Sprint(int(msg.ID)),
			h(msg.PluginName)}
		msg.Data = randomData(r, &fields)
		noteCount := r.pick2([]int{0, 0, 1, 2, 3})
		fields = append(fields, fmt.Sprint(noteCount))
		for j := 0; j < noteCount; j++ {
			msg.Notes = append(msg.Notes, randomData(r, &fields))
		}
		fields = append(fields, h(msg.String(options, info)))
		emit(fields...)
	}

	// LineColumnTracker
	for i := 0; i < 600; i++ {
		contents := randomCode(r, 40)
		source := logger.Source{Contents: contents, PrettyPaths: logger.PrettyPaths{Abs: "/a.js", Rel: "a.js"}}
		tracker := logger.MakeLineColumnTracker(&source)
		count := 1 + r.intn(8)
		fields := []string{"tracker", h(contents), fmt.Sprint(count)}
		var results []string
		for j := 0; j < count; j++ {
			offset := r.intn(len(contents) + 1)
			length := r.intn(4)
			loc := tracker.MsgLocationOrNil(logger.Range{Loc: logger.Loc{Start: int32(offset)}, Len: int32(length)})
			fields = append(fields, fmt.Sprint(offset), fmt.Sprint(length))
			results = append(results, fmt.Sprint(loc.Line), fmt.Sprint(loc.Column), fmt.Sprint(loc.Length), h(loc.LineText))
		}
		emit(append(fields, results...)...)
	}

	// Source helpers
	for i := 0; i < 1500; i++ {
		contents := randomCode(r, 16)
		source := logger.Source{Contents: contents}
		loc := logger.Loc{Start: int32(r.intn(len(contents) + 1))}
		before := source.RangeOfOperatorBefore(loc, "=")
		after := source.RangeOfOperatorAfter(loc, "=>")
		emit("srcrange", h(contents), fmt.Sprint(loc.Start),
			fmt.Sprint(source.RangeOfString(loc).Len),
			fmt.Sprint(source.RangeOfNumber(loc).Len),
			fmt.Sprint(source.RangeOfLegacyOctalEscape(loc).Len),
			fmt.Sprint(source.LocBeforeWhitespace(loc).Start),
			fmt.Sprint(before.Loc.Start), fmt.Sprint(before.Len),
			fmt.Sprint(after.Loc.Start), fmt.Sprint(after.Len))
	}
	for i := 0; i < 1000; i++ {
		prefix := randomCode(r, 6)
		comment := r.pick([]string{"/*", "/*", "/*", "//", "x"}) + randomCode(r, 14) + "*/"
		source := logger.Source{Contents: prefix + comment + randomCode(r, 3)}
		rng := logger.Range{Loc: logger.Loc{Start: int32(len(prefix))}, Len: int32(len(comment))}
		emit("comment", h(source.Contents), fmt.Sprint(rng.Loc.Start), fmt.Sprint(rng.Len), h(source.CommentTextWithoutIndent(rng)))
	}

	// GenerateStringInJSTable + RemapStringInJSLoc
	stringCases := []struct{ outer, inner string }{
		{`x = "abc";`, "abc"},
		{`x = "a\nb\tc";`, "a\nb\tc"},
		{`x = "\x41\u0042\u{43}\u{00044}e";`, "ABCDe"},
		{"x = \"a\\\nb\\\r\nc\";", "abc"},
		{"x = `a\nb\r\nc`;", "a\nb\nc"},
		{`x = '{\n  "a": [1, 2],\n  "b": "\u4e16\u754c"\n}';`, "{\n  \"a\": [1, 2],\n  \"b\": \"世界\"\n}"},
		{"x = \"世界\\\\é\\\"\";", "世界\\é\""},
		{`x = "\r\n\u2028y";`, "\r\n\u2028y"},
	}
	for _, c := range stringCases {
		loc := logger.Loc{Start: 4}
		table := logger.GenerateStringInJSTable(c.outer, loc, c.inner)
		var remapped []string
		for i := 0; i <= len(c.inner); i++ {
			remapped = append(remapped, fmt.Sprint(logger.RemapStringInJSLoc(table, logger.Loc{Start: int32(i)}).Start))
		}
		emit("stringinjs", h(c.outer), fmt.Sprint(loc.Start), h(c.inner), strings.Join(remapped, ","))

		// Also check messages that are remapped through the log wrapper
		outerSource := logger.Source{Contents: c.outer, PrettyPaths: logger.PrettyPaths{Abs: "/outer.js", Rel: "outer.js"}}
		innerSource := logger.Source{Contents: c.inner, PrettyPaths: logger.PrettyPaths{Abs: "/inner.json", Rel: "inner.json"}}
		outerTracker := logger.MakeLineColumnTracker(&outerSource)
		innerTracker := logger.MakeLineColumnTracker(&innerSource)
		deferLog := logger.NewDeferLog(logger.DeferLogAll, nil)
		log := logger.NewStringInJSLog(deferLog, &outerTracker, table)
		for i := 0; i < len(c.inner); i++ {
			log.AddError(&innerTracker, logger.Range{Loc: logger.Loc{Start: int32(i)}, Len: int32(r.intn(2))}, "x")
		}
		var locs []string
		for _, msg := range deferLog.Peek() {
			loc := msg.Data.Location
			locs = append(locs, fmt.Sprintf("%s:%d:%d:%d:%s", loc.File.Rel, loc.Line, loc.Column, loc.Length, h(loc.LineText)))
		}
		emit("stringinjslog", h(c.outer), fmt.Sprint(loc.Start), h(c.inner), strings.Join(locs, ","))
	}

	// Message sorting
	for i := 0; i < 300; i++ {
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		count := r.intn(12)
		fields := []string{"sort", fmt.Sprint(count)}
		for j := 0; j < count; j++ {
			msg := logger.Msg{Kind: logger.MsgKind(r.intn(3)), Data: logger.MsgData{Text: r.pick([]string{"a", "b", "c"}), UserDetail: j}}
			fields = append(fields, fmt.Sprint(int(msg.Kind)), h(msg.Data.Text))
			if r.intn(4) != 0 {
				msg.Data.Location = &logger.MsgLocation{
					File:   logger.PrettyPaths{Abs: r.pick([]string{"/a", "/b"}), Rel: r.pick([]string{"a", "b"})},
					Line:   1 + r.intn(3),
					Column: r.intn(3),
				}
				fields = append(fields, "1", h(msg.Data.Location.File.Abs), h(msg.Data.Location.File.Rel),
					fmt.Sprint(msg.Data.Location.Line), fmt.Sprint(msg.Data.Location.Column))
			} else {
				fields = append(fields, "0")
			}
			log.AddMsg(msg)
		}
		var order []string
		for _, msg := range log.Done() {
			order = append(order, fmt.Sprint(msg.Data.UserDetail.(int)))
		}
		emit(append(fields, strings.Join(order, ","))...)
	}

	// Message IDs
	for id := logger.MsgID_None; id <= logger.MsgID_END; id++ {
		name := logger.MsgIDToString(id)
		emit("msgid", fmt.Sprint(int(id)), h(name), fmt.Sprint(int(logger.StringToMaximumMsgID(name))))
	}

	// OutputOptionsForArgs
	argCases := [][]string{
		{}, {"--color=false"}, {"--color=true"}, {"--color"}, {"--log-level=info"}, {"--log-level=warning"},
		{"--log-level=error"}, {"--log-level=silent"}, {"--log-level=debug"}, {"--log-style=default"},
		{"--log-style=clang"}, {"--log-level=clang"}, {"--log-level=visualstudio"}, {"--color=false", "--log-level=error", "--color"},
	}
	for _, args := range argCases {
		options := logger.OutputOptionsForArgs(args)
		emit("args", h(strings.Join(args, "\x00")), b(options.IncludeSource), fmt.Sprint(int(options.Color)),
			fmt.Sprint(int(options.LogLevel)), fmt.Sprint(int(options.LogStyle)))
	}

	// NewStderrLog
	for i := 0; i < 150; i++ {
		options := logger.OutputOptions{
			MessageLimit:  r.pick2([]int{0, 1, 2, 3, 4, 6}),
			LogLevel:      logger.LogLevel(r.pick2([]int{1, 2, 3, 3, 3, 4, 5, 6})),
			IncludeSource: r.intn(2) == 0,
			Color:         logger.ColorNever,
			Overrides:     map[logger.MsgID]logger.LogLevel{},
		}
		fields := []string{"stderrlog", fmt.Sprint(options.MessageLimit), fmt.Sprint(int(options.LogLevel)), b(options.IncludeSource)}
		overrideCount := r.intn(3)
		fields = append(fields, fmt.Sprint(overrideCount))
		for j := 0; j < overrideCount; j++ {
			id := logger.MsgID(1 + r.intn(4))
			level := logger.LogLevel(1 + r.intn(6))
			options.Overrides[id] = level
			fields = append(fields, fmt.Sprint(int(id)), fmt.Sprint(int(level)))
		}
		count := r.intn(10)
		fields = append(fields, fmt.Sprint(count))
		type item struct {
			id   logger.MsgID
			kind logger.MsgKind
			text string
		}
		var items []item
		for j := 0; j < count; j++ {
			it := item{id: logger.MsgID(r.intn(5)), kind: logger.MsgKind(r.pick2([]int{0, 0, 1, 1, 1, 2, 4, 5})), text: fmt.Sprintf("message %d", j)}
			items = append(items, it)
			fields = append(fields, fmt.Sprint(int(it.id)), fmt.Sprint(int(it.kind)))
		}
		var hasErrors bool
		var order []string
		stderr := captureStderr(func() {
			log := logger.NewStderrLog(options)
			for _, it := range items {
				log.AddID(it.id, it.kind, nil, logger.Range{}, it.text)
			}
			hasErrors = log.HasErrors()
			for _, msg := range log.Done() {
				order = append(order, fmt.Sprintf("%d:%d:%s", int(msg.ID), int(msg.Kind), msg.Data.Text))
			}
		})
		emit(append(fields, h(stderr), b(hasErrors), h(strings.Join(order, ",")))...)
	}

	// PrintSummary
	for i := 0; i < 60; i++ {
		count := r.pick2([]int{0, 1, 2, 3, 5, 19, 20, 21, 22, 30})
		fields := []string{"summary", fmt.Sprint(count)}
		var table logger.SummaryTable
		seen := map[string]bool{}
		for j := 0; j < count; j++ {
			entry := logger.SummaryTableEntry{
				Dir:         r.pick([]string{"", "out/", "dist/assets/", strings.Repeat("very/long/", 3+r.intn(8)), "世界/"}),
				Base:        r.pick([]string{"a.js", "b.css", "chunk-ABCDEF.js", strings.Repeat("name", 1+r.intn(20)) + ".js", "文件.js"}),
				Bytes:       r.pick2([]int{0, 1, 100, 1023, 1024, 500000, 1048575, 1048576, 9999999}),
				IsSourceMap: r.intn(4) == 0,
			}

			// Go's "sort.Sort" isn't stable, so entries that compare as equal could
			// come out in any order. That can't happen for real output files because
			// their paths are unique, so don't generate entries like that here.
			if seen[entry.Dir+entry.Base] {
				entry.Base = fmt.Sprintf("%d-%s", j, entry.Base)
			}
			seen[entry.Dir+entry.Base] = true
			entry.Size = r.pick([]string{"1b", "100b", "1.2kb", "10.5mb", "123.4kb"})
			table = append(table, entry)
			fields = append(fields, h(entry.Dir), h(entry.Base), h(entry.Size), fmt.Sprint(entry.Bytes), b(entry.IsSourceMap))
		}
		stderr := captureStderr(func() {
			logger.PrintSummary(logger.ColorNever, table, nil)
		})
		emit(append(fields, h(stderr))...)
	}

	// Import attributes
	for i := 0; i < 50; i++ {
		attrs := map[string]string{}
		for j, n := 0, r.intn(5); j < n; j++ {
			attrs[r.pick([]string{"type", "a", "b", "世界", strings.Repeat("k", 200)})] = r.pick([]string{"json", "", "x", strings.Repeat("v", 300)})
		}
		keys := make([]string, 0, len(attrs))
		for k := range attrs {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		fields := []string{"attrs", fmt.Sprint(len(keys))}
		for _, k := range keys {
			fields = append(fields, h(k), h(attrs[k]))
		}
		var decoded []string
		for _, attr := range logger.EncodeImportAttributes(attrs).DecodeIntoArray() {
			decoded = append(decoded, h(attr.Key)+"="+h(attr.Value))
		}
		emit(append(fields, strings.Join(decoded, ","))...)
	}
}
