package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"path"
	"strings"
)

func pathCases(out *bufio.Writer, r *rng) {
	hexStr := func(s string) string {
		return hex.EncodeToString([]byte(s))
	}

	emitOne := func(p string) {
		dir, file := path.Split(p)
		fmt.Fprintf(out, "path\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%t\n",
			hexStr(p),
			hexStr(path.Clean(p)),
			hexStr(path.Dir(p)),
			hexStr(path.Base(p)),
			hexStr(path.Ext(p)),
			hexStr(dir),
			hexStr(file),
			path.IsAbs(p))
	}

	fixed := []string{
		"", ".", "..", "...", "/", "//", "///", "////",
		"./", "../", "/.", "/..", "/../", "/../..", "/../../a",
		"a", "a/", "/a", "/a/", "a/.", "a/..", "a/../", "a/../..",
		"a/b", "a/b/", "a//b", "a/./b", "a/../b", "a/../../b",
		"..", "../..", "../../a", "../a/..", "../a/../..",
		".hidden", "a/.hidden", "a/b.", "a/b..", "a/b.c.d", "a.b/c",
		"a.b/c/", "a.b/", "a.b/.", "a.b/..",
		"café/世界/😀.ts", "/日本語/../../テスト/.ext",
		"\xff", "/\xff/..\x80/a.\xfe", "a/\xed\xa0\x80/b.js", "\x00/a/\x00.txt",
		"C:\\foo\\bar", "a\\b/c\\d.e",
		strings.Repeat("a/", 500) + strings.Repeat("../", 500) + "end.js",
		"/" + strings.Repeat("dir/", 400) + strings.Repeat("../", 450) + "leaf.tar.gz",
		strings.Repeat("/", 256),
		strings.Repeat("..", 128) + "/" + strings.Repeat(".", 128),
	}
	for _, p := range fixed {
		emitOne(p)
	}

	pieces := []string{
		"", "/", "//", "///", ".", "..", "...", "a", "bb", "c.d", ".e", "f.",
		"dir", "file.tar.gz", "café", "世界", "\xff", "\x80", "\xed\xa0\x80", "\\",
	}
	for i := 0; i < 3000; i++ {
		var sb strings.Builder
		n := int(r.next()%12) + 1
		for j := 0; j < n; j++ {
			sb.WriteString(pieces[r.next()%uint64(len(pieces))])
		}
		emitOne(sb.String())
	}

	// Join cases (0..=6 elements, including all-empty, leading/trailing empty, dots, invalid UTF-8)
	emitJoin := func(elems []string) {
		var encoded []string
		for _, e := range elems {
			encoded = append(encoded, hexStr(e))
		}
		fmt.Fprintf(out, "pathj\t%d\t%s\t%s\n", len(elems), strings.Join(encoded, ","), hexStr(path.Join(elems...)))
	}
	emitJoin(nil)
	emitJoin([]string{""})
	emitJoin([]string{"", "", ""})
	emitJoin([]string{"/", ""})
	emitJoin([]string{"", "/"})
	emitJoin([]string{"a", "", "b"})
	emitJoin([]string{"", "a", "..", "..", "b"})
	emitJoin([]string{"\xff", "\x80/..", "c.js"})
	for i := 0; i < 1500; i++ {
		n := int(r.next() % 6)
		elems := make([]string, n)
		for j := 0; j < n; j++ {
			if r.next()%4 == 0 {
				elems[j] = ""
				continue
			}
			var sb strings.Builder
			k := int(r.next()%4) + 1
			for m := 0; m < k; m++ {
				sb.WriteString(pieces[r.next()%uint64(len(pieces))])
			}
			elems[j] = sb.String()
		}
		emitJoin(elems)
	}
}
