package cache

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/logger"
)

type oracleRng struct{ state uint64 }

func (r *oracleRng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *oracleRng) intn(n int) int { return int(r.next() % uint64(n)) }

func oh(s string) string { return hex.EncodeToString([]byte(s)) }

func oracleReadResult(contents string, canonicalErr, origErr error, root string) string {
	norm := func(err error) string {
		if err == nil {
			return "ok"
		}
		s := err.Error()
		if root != "" {
			s = strings.ReplaceAll(s, root, "$ROOT")
		}
		return "err:" + oh(s)
	}
	if canonicalErr != nil {
		return fmt.Sprintf("err\t%s\t%s", norm(canonicalErr), norm(origErr))
	}
	return fmt.Sprintf("ok\t%s\t-", oh(contents))
}

func TestZZOracle(t *testing.T) {
	outPath := os.Getenv("ORACLE_OUT")
	if outPath == "" {
		t.Skip("ORACLE_OUT not set")
	}
	f, err := os.Create(outPath)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	out := bufio.NewWriter(f)
	defer out.Flush()

	r := &oracleRng{state: 0xC0FFEE123456789A}

	// 1. SourceIndexCache: interleaved Get, GetGlob, and LenHint across hundreds of paths & globs.
	namespaces := []string{"file", "dataurl", "plugin", ""}
	paths := []string{"/a.js", "/b.css", "/dir/c.ts", "/dir/d.json", "/e.js", "/f.css", "/café/世界.js", "/x/y/z.mjs"}
	suffixes := []string{"", "?query=1", "#hash"}

	for round := 0; round < 10; round++ {
		cs := MakeCacheSet()
		fmt.Fprintf(out, "sic-reset\t%d\n", cs.SourceIndexCache.LenHint())
		for i := 0; i < 60; i++ {
			switch r.intn(3) {
			case 0:
				ns := namespaces[r.intn(len(namespaces))]
				text := paths[r.intn(len(paths))]
				suf := suffixes[r.intn(len(suffixes))]
				kind := SourceIndexKind(r.intn(2))
				idx := cs.SourceIndexCache.Get(logger.Path{Text: text, Namespace: ns, IgnoredSuffix: suf}, kind)
				fmt.Fprintf(out, "sic-get\t%s\t%s\t%s\t%d\t%d\t%d\n",
					oh(text), oh(ns), oh(suf), kind, idx, cs.SourceIndexCache.LenHint())
			case 1:
				var parent, glob uint32
				switch r.intn(4) {
				case 0:
					parent, glob = 0, 0
				case 1:
					parent, glob = 0xffffffff, 0xffffffff
				case 2:
					parent, glob = uint32(r.intn(5)), uint32(r.intn(5))
				default:
					parent, glob = uint32(r.next()), uint32(r.next())
				}
				idx := cs.SourceIndexCache.GetGlob(parent, glob)
				fmt.Fprintf(out, "sic-glob\t%d\t%d\t%d\t%d\n",
					parent, glob, idx, cs.SourceIndexCache.LenHint())
			default:
				// Repeat an earlier-likely key to verify idempotence.
				text := paths[r.intn(3)]
				kind := SourceIndexKind(r.intn(2))
				idx := cs.SourceIndexCache.Get(logger.Path{Text: text, Namespace: "file"}, kind)
				fmt.Fprintf(out, "sic-get\t%s\t%s\t%s\t%d\t%d\t%d\n",
					oh(text), oh("file"), oh(""), kind, idx, cs.SourceIndexCache.LenHint())
			}
		}
	}

	// 2. FSCache on MockFS (Unix and Windows): reading twice, missing files, directories, binary contents.
	mockFiles := map[string]string{
		"/a.js":             "console.log(1)\n",
		"/dir/b.txt":        "hello\x00\xff\xfe\xed\xa0\x80world",
		"/dir/sub/c.js":     "",
		"/café/d.ts":        "export const x = 42;",
		"/dir/\xff.js":      "unix ff",
		"/dir/\xfe.js":      "unix fe",
		"/dir/\ufffd.js":    "unix replacement",
		"/\xed\xa0\x80/a":   "unix lone surrogate",
		"\\dir\\\xff.js":    "windows ff",
		"\\dir\\\xfe.js":    "windows fe",
		"\\dir\\\ufffd.js":  "windows replacement",
		"\\\xed\xa0\x80\\a": "windows lone surrogate",
	}
	mockQueries := []string{"/a.js", "/dir/b.txt", "/dir/sub/c.js", "/café/d.ts", "/missing.js", "/dir", "/dir/sub", "/"}
	for _, kind := range []fs.MockKind{fs.MockUnix, fs.MockWindows} {
		mfs := fs.MockFS(mockFiles, kind, "/")
		cs := MakeCacheSet()
		fmt.Fprintf(out, "mock-reset\t%d\n", int(kind))
		for i := 0; i < 200; i++ {
			q := mockQueries[r.intn(len(mockQueries))]
			contents, cerr, oerr := cs.FSCache.ReadFile(mfs, q)
			fmt.Fprintf(out, "mock-read\t%s\t%s\n", oh(q), oracleReadResult(contents, cerr, oerr, ""))
		}
		// Several different byte strings have the same lossy UTF-8 representation.
		for _, q := range []string{"/dir/\xff.js", "/dir/\xfe.js", "/dir/\ufffd.js", "/dir/\xff.js", "/\xed\xa0\x80/a", "/dir/\x80.js"} {
			contents, cerr, oerr := cs.FSCache.ReadFile(mfs, q)
			fmt.Fprintf(out, "mock-read\t%s\t%s\n", oh(q), oracleReadResult(contents, cerr, oerr, ""))
		}
	}

	// 3. FSCache on RealFS: reading twice, content change, mtime-only change, too-new file,
	// file disappearing, directory instead of file, missing -> created, binary bytes.
	root, err := os.MkdirTemp("", "esbuild-cache-oracle-*")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	// Resolve symlinks on macOS (/var -> /private/var) so paths match consistently.
	if resolved, err := filepath.EvalSymlinks(root); err == nil {
		root = resolved
	}

	rfs, err := fs.RealFS(fs.RealFSOptions{AbsWorkingDir: root})
	if err != nil {
		t.Fatal(err)
	}

	oldTime1 := time.Unix(1577836800, 0) // 2020-01-01 00:00:00 UTC
	oldTime2 := time.Unix(1577923200, 0) // 2020-01-02 00:00:00 UTC
	oldTime3 := time.Unix(1578009600, 0) // 2020-01-03 00:00:00 UTC

	cs := MakeCacheSet()
	platform := runtime.GOOS
	if platform == "darwin" {
		platform = "macos"
	}
	fmt.Fprintf(out, "real-start\t%s\n", platform)

	runRealRead := func(step, rel string) {
		full := filepath.Join(root, rel)
		contents, cerr, oerr := cs.FSCache.ReadFile(rfs, full)
		fmt.Fprintf(out, "real-read\t%s\t%s\t%s\n", step, oh(rel), oracleReadResult(contents, cerr, oerr, root))
	}

	// Scenario A: read a file twice with stable old mtime (cache hit).
	pA := filepath.Join(root, "a.js")
	if err := os.WriteFile(pA, []byte("version 1"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(pA, oldTime1, oldTime1); err != nil {
		t.Fatal(err)
	}
	runRealRead("A1-initial", "a.js")
	runRealRead("A2-cached", "a.js")

	// Scenario B: change contents and mtime -> cache miss, reads new contents.
	if err := os.WriteFile(pA, []byte("version 2 longer content"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(pA, oldTime2, oldTime2); err != nil {
		t.Fatal(err)
	}
	runRealRead("B1-changed-contents", "a.js")
	runRealRead("B2-cached-again", "a.js")

	// Scenario C: change mtime only (same contents) -> re-reads cleanly and returns same contents.
	if err := os.Chtimes(pA, oldTime3, oldTime3); err != nil {
		t.Fatal(err)
	}
	runRealRead("C1-mtime-only", "a.js")
	runRealRead("C2-after-mtime-only", "a.js")

	// Scenario D: file disappears -> returns error (does NOT serve stale cached contents).
	if err := os.Remove(pA); err != nil {
		t.Fatal(err)
	}
	runRealRead("D1-disappeared", "a.js")

	// Scenario E: directory instead of file (both fresh dir and previously-file path).
	dirPath := filepath.Join(root, "adir")
	if err := os.Mkdir(dirPath, 0755); err != nil {
		t.Fatal(err)
	}
	runRealRead("E1-directory", "adir")
	if err := os.Mkdir(pA, 0755); err != nil {
		t.Fatal(err)
	}
	runRealRead("E2-replaced-by-dir", "a.js")

	// Scenario F: missing file, then created with binary / invalid UTF-8 contents.
	runRealRead("F1-missing", "bin.dat")
	pF := filepath.Join(root, "bin.dat")
	if err := os.WriteFile(pF, []byte{0x00, 0xff, 0x80, 0xed, 0xa0, 0x80, 'o', 'k'}, 0644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(pF, oldTime1, oldTime1); err != nil {
		t.Fatal(err)
	}
	runRealRead("F2-created-binary", "bin.dat")
	runRealRead("F3-cached-binary", "bin.dat")

	// Scenario G: brand-new file (mtime == now, ModKeyUnusable) updated immediately -> never serves stale.
	pG := filepath.Join(root, "fresh.js")
	if err := os.WriteFile(pG, []byte("fresh1"), 0644); err != nil {
		t.Fatal(err)
	}
	runRealRead("G1-fresh-v1", "fresh.js")
	if err := os.WriteFile(pG, []byte("fresh2"), 0644); err != nil {
		t.Fatal(err)
	}
	runRealRead("G2-fresh-v2", "fresh.js")
}
