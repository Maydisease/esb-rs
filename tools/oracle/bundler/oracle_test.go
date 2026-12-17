package bundler

import (
	"bufio"
	"fmt"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/graph"
	"os"
	"testing"
)

func TestZZOracle(t *testing.T) {
	file, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	out := bufio.NewWriter(file)
	oracleAncestor(out)
	oracleOptions(out)
	oracleLoaders(out)
	oraclePipeline(out)
	defer func() {
		if err := out.Flush(); err != nil {
			t.Fatal(err)
		}
	}()
	for i := 0; i < 256; i++ {
		for _, s := range []string{string([]byte{byte(i)}), "a|" + string([]byte{byte(i)}) + "?b"} {
			fmt.Fprintf(out, "sanitize\t%x\t%x\n", s, sanitizeFilePathForVirtualModulePath(s))
		}
		data := []byte{byte(i), byte(i * 3), byte(i * 11), byte(i * 37), byte(i * 97), 0, 0xff, 1}
		for _, n := range []int{4, 5, 6, 8} {
			fmt.Fprintf(out, "hash\t%x\t%s\n", data[:n], HashForFileName(data[:n]))
		}
	}
	for _, kind := range []fs.MockKind{fs.MockUnix, fs.MockWindows} {
		mock := fs.MockFS(nil, kind, "")
		for _, base := range []string{"/src", "/src/project/nested", "C:\\src"} {
			options := config.Options{AbsOutputBase: base}
			for _, path := range []string{"/src/index.js", "/src/a/index.jsx", "/src/a/index1.js", "/src/a/😀.json", "/else/a.js", "./src/a.js", "D:\\test\\a.js", "virtual:?/a*.js", "/src/../raw\xff.js", "/src/.hidden", ""} {
				for _, custom := range []string{"", "x/out.js", "/foo/a.css"} {
					for _, ns := range []string{"file", "v"} {
						for _, avoid := range []bool{false, true} {
							input := graph.InputFile{}
							input.Source.KeyPath.Text = path
							input.Source.KeyPath.Namespace = ns
							dir, name := PathRelativeToOutbase(&input, &options, mock, avoid, custom)
							fmt.Fprintf(out, "path\t%d\t%x\t%x\t%x\t%s\t%t\t%x\t%x\n", kind, base, path, custom, ns, avoid, dir, name)
						}
					}
				}
			}
		}
	}
}
