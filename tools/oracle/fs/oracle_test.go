// Writes golden data for the Rust port of "internal/fs" by running the real
// Go implementation on generated inputs. See the logger oracle for the
// format. This is a test inside the Go package (instead of a program of its
// own) because most of what it checks isn't exported.
package fs

import (
	"archive/zip"
	"bufio"
	"bytes"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"sort"
	"strings"
	"testing"
	"time"
)

type oracleRng struct{ state uint64 }

func (r *oracleRng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *oracleRng) intn(n int) int { return int(r.next() % uint64(n)) }

func (r *oracleRng) pick(items []string) string { return items[r.intn(len(items))] }

var oracleOut *bufio.Writer

func oh(s string) string { return hex.EncodeToString([]byte(s)) }

func oemit(fields ...string) {
	oracleOut.WriteString(strings.Join(fields, "\t"))
	oracleOut.WriteByte('\n')
}

func oracleErr(err error) string {
	if err == nil {
		return "ok"
	}
	return "err:" + err.Error()
}

var unixPieces = []string{"/", "/", "/", "a", "b", "..", "..", ".", "//", "a.js", ".x", "é", "c.d.e", "x.", "node_modules"}
var windowsPieces = []string{"\\", "\\", "/", "a", "b", "..", "..", ".", "\\\\", "a.js", ".x", "É", "é", "c.d.e", "C:", "c:", "D:\\", "D:",
	"\\\\host\\share", "\\\\host", "\\\\.\\x", "\\\\Host\\Share\\", "CON", "nul", "COM1", "A", "B"}

func oracleRandomPath(r *oracleRng, pieces []string, max int) string {
	var sb strings.Builder
	for i, n := 0, r.intn(max+1); i < n; i++ {
		sb.WriteString(r.pick(pieces))
	}
	return sb.String()
}

func oracleEntries(fs FS, entries DirEntries, root string) string {
	var parts []string
	for _, key := range entries.SortedKeys() {
		entry, _ := entries.Get(key)
		symlink := strings.ReplaceAll(entry.Symlink(fs), root, "$ROOT")
		parts = append(parts, fmt.Sprintf("%s:%d:%s", oh(key), entry.Kind(fs), oh(symlink)))
	}
	return strings.Join(parts, ",")
}

func oracleMock(r *oracleRng, kind MockKind, cwd string, files map[string]string, pieces []string) {
	fs := MockFS(files, kind, cwd)
	var keys []string
	for k := range files {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	fields := []string{"mockfiles", fmt.Sprint(int(kind)), oh(cwd), fmt.Sprint(len(keys))}
	for _, k := range keys {
		fields = append(fields, oh(k), oh(files[k]))
	}
	oemit(fields...)

	dirs := []string{cwd}
	for _, k := range keys {
		for dir := fs.Dir(k); ; dir = fs.Dir(dir) {
			dirs = append(dirs, dir, dir+"/", dir+"\\", strings.ToUpper(dir))
			if fs.Dir(dir) == dir {
				break
			}
		}
	}
	dirs = append(dirs, "/missing", "C:\\missing", "", "relative")
	for _, dir := range dirs {
		entries, err, _ := fs.ReadDirectory(dir)
		oemit("mock", "readdir", oh(dir), oracleErr(err), oracleEntries(fs, entries, "\x00"), fmt.Sprint(entries.PeekEntryCount()))
		for _, query := range []string{"index.js", "INDEX.js", "src", "Src", "missing"} {
			entry, diff := entries.Get(query)
			result := "nil"
			if entry != nil {
				result = fmt.Sprintf("%s:%d", oh(entry.base), entry.Kind(fs))
			}
			different := "nil"
			if diff != nil {
				different = fmt.Sprintf("%s:%s:%s", oh(diff.Dir), oh(diff.Query), oh(diff.Actual))
			}
			oemit("mock", "get", oh(dir), oh(query), result, different)
		}
	}
	for _, k := range append(keys, "/missing.txt", "C:/src/index.js", "/src/index.js", "/SRC/index.js") {
		contents, err, _ := fs.ReadFile(k)
		oemit("mock", "readfile", oh(k), oracleErr(err), oh(contents))
	}
	for i := 0; i < 400; i++ {
		p := oracleRandomPath(r, pieces, 6)
		abs, absOK := fs.Abs(p)
		oemit("mock", "paths", oh(p), fmt.Sprint(fs.IsAbs(p)), fmt.Sprint(absOK), oh(abs), oh(fs.Dir(p)), oh(fs.Base(p)), oh(fs.Ext(p)))

		parts := []string{}
		fields := []string{"mock", "join"}
		for j, n := 0, r.intn(4); j < n; j++ {
			part := oracleRandomPath(r, pieces, 3)
			parts = append(parts, part)
			fields = append(fields, oh(part))
		}
		oemit(append(fields, "=", oh(fs.Join(parts...)))...)

		a := oracleRandomPath(r, pieces, 5)
		b := oracleRandomPath(r, pieces, 5)
		rel, ok := fs.Rel(a, b)
		oemit("mock", "rel", oh(a), oh(b), fmt.Sprint(ok), oh(rel))
	}
}

func TestZZOracle(t *testing.T) {
	file, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	oracleOut = bufio.NewWriter(file)
	defer oracleOut.Flush()
	r := &oracleRng{state: 0x3C6EF372FE94F82B}

	// The fork of Go's "filepath" package, for both kinds of paths
	for _, isWindows := range []bool{false, true} {
		fp := goFilepath{cwd: "/cwd/dir", isWindows: false, pathSeparator: '/'}
		pieces := unixPieces
		flag := "0"
		if isWindows {
			fp = goFilepath{cwd: "C:\\cwd\\dir", isWindows: true, pathSeparator: '\\'}
			pieces = windowsPieces
			flag = "1"
		}
		for i := 0; i < 5000; i++ {
			p := oracleRandomPath(r, pieces, 7)
			abs, _ := fp.abs(p)
			oemit("fp", flag, oh(p), fmt.Sprint(fp.isAbs(p)), oh(abs), oh(fp.clean(p)), oh(fp.base(p)), oh(fp.dir(p)), oh(fp.ext(p)),
				fmt.Sprint(fp.volumeNameLen(p)))

			parts := []string{}
			fields := []string{"fpjoin", flag}
			for j, n := 0, r.intn(4); j < n; j++ {
				part := oracleRandomPath(r, pieces, 3)
				parts = append(parts, part)
				fields = append(fields, oh(part))
			}
			oemit(append(fields, "=", oh(fp.join(parts)))...)

			a := oracleRandomPath(r, pieces, 5)
			b := oracleRandomPath(r, pieces, 5)
			if r.intn(3) == 0 {
				b = a + oracleRandomPath(r, pieces, 3)
			}
			rel, err := fp.rel(a, b)
			oemit("fprel", flag, oh(a), oh(b), oracleErr(err), oh(rel))
		}
	}

	// The mock file system
	oracleMock(r, MockUnix, "/", map[string]string{
		"/README.md":           "// README.md",
		"/package.json":        "// package.json",
		"/src/index.js":        "// src/index.js",
		"/src/util.js":         "// src/util.js",
		"/src/Nested/Deep/x.É": "binary \xFF\x00",
	}, unixPieces)
	oracleMock(r, MockUnix, "/project", map[string]string{}, unixPieces)
	oracleMock(r, MockWindows, "C:\\", map[string]string{
		"C:\\README.md":       "// README.md",
		"C:\\package.json":    "// package.json",
		"C:\\src\\index.js":   "// src/index.js",
		"C:\\src\\util.js":    "// src/util.js",
		"D:\\other\\file.txt": "// other/file.txt",
	}, windowsPieces)
	oracleMock(r, MockWindows, "D:\\work", map[string]string{"D:\\work\\a\\b.txt": "b"}, windowsPieces)

	// Yarn's virtual paths
	virtualPieces := []string{"/", "/", "/", "\\", "__virtual__", "$$virtual", "__virtual__/x", "0", "1", "2", "3", "-1", "+1", "abc", "..", ".",
		"pkg.zip", "node_modules", "99999999999999999999", ""}
	for i := 0; i < 4000; i++ {
		p := oracleRandomPath(r, virtualPieces, 12)
		prefix, suffix, ok := ParseYarnPnPVirtualPath(p)
		oemit("virtual", oh(p), fmt.Sprint(ok), oh(prefix), oh(suffix))
	}

	// The real file system, including zip archives
	root, err := os.MkdirTemp("", "esbuild-oracle")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	root, err = filepath.EvalSymlinks(root)
	if err != nil {
		t.Fatal(err)
	}

	var archive bytes.Buffer
	writer := zip.NewWriter(&archive)
	add := func(name string, method uint16, contents string) {
		w, err := writer.CreateHeader(&zip.FileHeader{Name: name, Method: method})
		if err != nil {
			t.Fatal(err)
		}
		w.Write([]byte(contents))
	}
	add("dir/", zip.Store, "")
	add("dir/a.txt", zip.Deflate, strings.Repeat("compressible text ", 500))
	add("dir/Sub/B.TXT", zip.Store, "stored \xFF\x00 bytes")
	add("empty/", zip.Store, "")
	add("top.txt", zip.Deflate, "top")
	add("Dir/other.txt", zip.Deflate, "")
	add("node_modules/@Scope/Pkg/index.js", zip.Deflate, "module.exports = 1")
	writer.Close()
	archiveBytes := archive.Bytes()

	// The same archive with a corrupted byte in the contents of a stored file
	corrupted := append([]byte{}, archiveBytes...)
	if i := bytes.Index(corrupted, []byte("stored \xFF\x00 bytes")); i != -1 {
		corrupted[i] = 'S'
	}

	setup := func(kind string, rel string, contents string) {
		path := filepath.Join(root, rel)
		switch kind {
		case "mkdir":
			err = os.MkdirAll(path, 0755)
		case "file":
			err = os.WriteFile(path, []byte(contents), 0644)
		case "symlink":
			err = os.Symlink(contents, path)
		}
		if err != nil {
			t.Fatal(err)
		}
		oemit("real-setup", kind, oh(rel), oh(strings.ReplaceAll(contents, root, "$ROOT")))
	}
	setup("mkdir", "src/nested", "")
	setup("mkdir", "empty", "")
	setup("file", "src/index.js", "// index")
	setup("file", "src/Util.JS", "// util \xFF")
	setup("file", "src/nested/deep.txt", "deep")
	setup("file", "top.txt", "top")
	setup("symlink", "link-to-file", "src/index.js")
	setup("symlink", "link-to-dir", "src/nested")
	setup("symlink", "link-to-link", "link-to-dir")
	setup("symlink", "link-absolute", root+"/top.txt")
	setup("symlink", "link-broken", "does-not-exist")
	setup("symlink", "link-loop-a", "link-loop-b")
	setup("symlink", "link-loop-b", "link-loop-a")
	setup("symlink", "src/link-up", "../empty")
	setup("file", "pkg.zip", string(archiveBytes))
	setup("file", "corrupted.zip", string(corrupted))
	setup("file", "not-a.zip", "this is not a zip archive")
	setup("file", "truncated.zip", string(archiveBytes[:len(archiveBytes)/2]))
	setup("mkdir", "real.zip/inside", "")
	setup("file", "real.zip/inside/file.txt", "inside a directory named like an archive")

	// What the real file system does depends on the platform, so the Rust test
	// only checks the rest of this when it's run in the same kind of place
	_, caseErr := os.Stat(root + "/SRC")
	oemit("real-platform", runtime.GOOS, fmt.Sprint(caseErr == nil))

	fs, err := RealFS(RealFSOptions{AbsWorkingDir: root})
	if err != nil {
		t.Fatal(err)
	}
	// The temporary directory is different every time, so take it out of the results
	parent := filepath.Dir(root)
	clean := func(text string) string {
		return strings.ReplaceAll(strings.ReplaceAll(text, root, "$ROOT"), parent, "$PARENT")
	}
	oemit("real", "cwd", oh(clean(fs.Cwd())))

	// Every one of these is done twice to also check what comes out of the caches
	for pass := 0; pass < 2; pass++ {
		for _, rel := range []string{"", "src", "src/", "src/nested", "empty", "missing", "top.txt", "top.txt/x", "link-to-dir", "link-broken",
			"link-loop-a", "SRC", "pkg.zip", "pkg.zip/", "pkg.zip/dir", "pkg.zip/DIR", "pkg.zip/dir/", "pkg.zip/dir/sub", "pkg.zip/empty",
			"pkg.zip/missing", "pkg.zip/node_modules", "pkg.zip/node_modules/@scope", "pkg.zip/node_modules/@Scope/Pkg", "corrupted.zip",
			"not-a.zip", "truncated.zip", "real.zip", "real.zip/inside", "__virtual__/hash/0/src", "src/__virtual__/hash/1/empty",
			"__virtual__/hash/0/pkg.zip/dir", "pkg.zip/__virtual__/hash/0/dir"} {
			path := root + "/" + rel
			entries, canonical, original := fs.ReadDirectory(path)
			oemit("real", "readdir", oh(rel), clean(oracleErr(canonical)), clean(oracleErr(original)), oracleEntries(fs, entries, root))
		}
		for _, rel := range []string{"top.txt", "src/index.js", "src/Util.JS", "src/util.js", "missing.txt", "src", "top.txt/x", "link-to-file",
			"link-broken", "link-loop-a", "link-to-dir/deep.txt", "pkg.zip", "pkg.zip/top.txt", "pkg.zip/dir/a.txt", "pkg.zip/DIR/SUB/b.txt",
			"pkg.zip/dir/Sub/B.TXT", "pkg.zip/missing.txt", "pkg.zip/dir", "pkg.zip/Dir/other.txt", "corrupted.zip/dir/Sub/B.TXT",
			"corrupted.zip/top.txt", "not-a.zip/top.txt", "truncated.zip/top.txt", "real.zip/inside/file.txt",
			"__virtual__/hash/0/top.txt", "src/__virtual__/hash/1/top.txt", "__virtual__/hash/0/pkg.zip/top.txt"} {
			path := root + "/" + rel
			contents, canonical, original := fs.ReadFile(path)
			oemit("real", "readfile", oh(rel), clean(oracleErr(canonical)), clean(oracleErr(original)), oh(contents))

			// The size of a directory depends on the file system
			if rel == "src" {
				continue
			}
			opened, canonical, original := fs.OpenFile(path)
			result := ""
			if opened != nil {
				length := opened.Len()
				start := length / 3
				part, err := opened.Read(start, length)
				_, eofErr := opened.Read(length, length+1)
				result = fmt.Sprintf("%d:%s:%s:%s", length, clean(oracleErr(err)), oh(string(part)), clean(oracleErr(eofErr)))
				opened.Close()
			}
			oemit("real", "openfile", oh(rel), clean(oracleErr(canonical)), clean(oracleErr(original)), result)
		}
	}

	for _, rel := range []string{"", "src", "link-to-file", "link-to-dir", "link-to-link", "link-absolute", "link-broken", "link-loop-a",
		"src/link-up", "src/link-up/../top.txt", "link-to-dir/deep.txt", "link-to-dir/../index.js", "top.txt/x", "missing", "src/./nested/../index.js"} {
		path := root + "/" + rel
		result, ok := fs.EvalSymlinks(path)
		oemit("real", "evalsymlinks", oh(rel), fmt.Sprint(ok), oh(clean(result)))
	}

	for _, p := range []string{"", ".", "a/b", "/abs/path", root + "/src/../top.txt", "./x/", "x.y.z", "__virtual__/hash/0", root + "/__virtual__/hash/1",
		root + "/a/__virtual__/hash/1/b"} {
		abs, absOK := fs.Abs(p)
		rel, relOK := fs.Rel(root, p)
		if fs.IsAbs(p) && !strings.HasPrefix(p, root) {
			// This depends on how deeply nested the temporary directory is
			rel = ""
		}
		oemit("real", "paths", oh(clean(p)), fmt.Sprint(fs.IsAbs(p)), fmt.Sprint(absOK), oh(clean(abs)), oh(clean(fs.Dir(p))), oh(fs.Base(p)), oh(fs.Ext(p)),
			oh(clean(fs.Join(root, p, "x"))), fmt.Sprint(relOK), oh(rel))
	}

	// A working directory that isn't absolute is an error
	_, err = RealFS(RealFSOptions{AbsWorkingDir: "relative/path"})
	oemit("real", "relative-cwd", oracleErr(err))

	for _, rel := range []string{"new/deep/dir/", "new/deep", "src/./nested/more", "top.txt", "top.txt/sub", "link-to-dir/via-link"} {
		err := MkdirAll(fs, root+"/"+rel, 0755)
		info, statErr := os.Stat(root + "/" + rel)
		oemit("real", "mkdirall", oh(rel), clean(oracleErr(err)), fmt.Sprint(statErr == nil && info.IsDir()))
	}

	// Watch mode. This is a script of operations that the Rust test replays.
	watch, err := RealFS(RealFSOptions{AbsWorkingDir: root, WantWatchData: true})
	if err != nil {
		t.Fatal(err)
	}
	var watchData WatchData
	op := func(args ...string) {
		path := ""
		if len(args) > 1 {
			path = root + "/" + args[1]
		}
		result := ""
		var err error
		switch args[0] {
		case "write":
			err = os.WriteFile(path, []byte(args[2]), 0644)
		case "mkdir":
			err = os.Mkdir(path, 0755)
		case "remove":
			err = os.Remove(path)
		case "oldtime":
			// Files that were just written are too new to have a usable modification key
			old := time.Now().Add(-time.Hour)
			err = os.Chtimes(path, old, old)
		case "readdir":
			_, canonical, _ := watch.ReadDirectory(path)
			result = clean(oracleErr(canonical))
		case "get":
			entries, _, _ := watch.ReadDirectory(path)
			entry, _ := entries.Get(args[2])
			result = fmt.Sprint(entry != nil)
		case "sortedkeys":
			entries, _, _ := watch.ReadDirectory(path)
			result = strings.Join(entries.SortedKeys(), ",")
		case "readfile":
			_, canonical, _ := watch.ReadFile(path)
			result = clean(oracleErr(canonical))
		case "modkey":
			_, modErr := watch.ModKey(path)
			result = clean(oracleErr(modErr))
		case "snapshot":
			watchData = watch.WatchData()
			result = fmt.Sprint(len(watchData.Paths))
		case "check":
			var keys []string
			for key := range watchData.Paths {
				keys = append(keys, key)
			}
			sort.Strings(keys)
			var parts []string
			for _, key := range keys {
				parts = append(parts, clean(key)+"="+clean(watchData.Paths[key]()))
			}
			result = strings.Join(parts, ",")
		}
		if err != nil {
			t.Fatal(err)
		}
		fields := []string{"watch"}
		for _, arg := range args {
			fields = append(fields, oh(arg))
		}
		oemit(append(fields, "=", oh(result))...)
	}

	op("mkdir", "w")
	op("mkdir", "w/listed")
	op("mkdir", "w/queried")
	op("mkdir", "w/untouched")
	op("write", "w/listed/a.txt", "a")
	op("write", "w/queried/Present.txt", "present")
	op("write", "w/queried/other.txt", "other")
	op("write", "w/new-file.txt", "new")
	op("write", "w/old-file.txt", "old")
	op("write", "w/old-same.txt", "old")
	op("write", "w/key-only.txt", "key")
	op("write", "w/becomes-dir", "file")

	// These are too new to have a usable modification key when the snapshot
	// is taken, so they are compared by their contents instead
	op("write", "w/fresh-same.txt", "fresh")
	op("write", "w/fresh-changed.txt", "fresh")
	op("write", "w/fresh-removed.txt", "fresh")
	op("write", "w/fresh-key.txt", "only the key was asked for")
	op("write", "w/fresh-empty-key.txt", "")
	op("oldtime", "w/old-file.txt")
	op("oldtime", "w/old-same.txt")
	op("oldtime", "w/key-only.txt")

	op("sortedkeys", "w/listed")
	op("get", "w/queried", "present.txt")
	op("get", "w/queried", "absent.txt")
	op("get", "w/queried", "stays-absent.txt")
	op("readdir", "w/untouched")
	op("readdir", "w/no-such-dir")
	op("readdir", "w/becomes-dir")
	op("readfile", "w/new-file.txt")
	op("readfile", "w/old-file.txt")
	op("readfile", "w/old-same.txt")
	op("readfile", "w/no-such-file.txt")
	op("readfile", "w/stays-missing.txt")
	op("modkey", "w/key-only.txt")
	op("modkey", "w/new-file.txt")
	op("modkey", "w/no-such-key.txt")
	op("readdir", "w/old-same.txt")
	op("readfile", "w/fresh-same.txt")
	op("readfile", "w/fresh-changed.txt")
	op("readfile", "w/fresh-removed.txt")
	op("modkey", "w/fresh-key.txt")
	op("modkey", "w/fresh-empty-key.txt")
	op("snapshot")

	// Nothing has changed yet
	op("check")

	// Changes that shouldn't be noticed
	op("write", "w/queried/unrelated.txt", "x")
	op("write", "w/untouched/unrelated.txt", "x")
	op("check")

	// Changes that should be noticed
	op("write", "w/listed/b.txt", "b")
	op("remove", "w/queried/Present.txt")
	op("mkdir", "w/no-such-dir")
	op("remove", "w/becomes-dir")
	op("mkdir", "w/becomes-dir")
	op("write", "w/new-file.txt", "NEW")
	op("write", "w/old-file.txt", "changed")
	op("write", "w/no-such-file.txt", "now it exists")
	op("write", "w/key-only.txt", "a different key")
	op("write", "w/no-such-key.txt", "x")
	op("write", "w/fresh-changed.txt", "FRESH")
	op("remove", "w/fresh-removed.txt")
	op("write", "w/fresh-same.txt", "fresh")
	op("check")

	// More changes
	op("write", "w/queried/absent.txt", "x")
	op("write", "w/queried/Present.txt", "present")
	op("remove", "w/listed/b.txt")
	op("check")
}
