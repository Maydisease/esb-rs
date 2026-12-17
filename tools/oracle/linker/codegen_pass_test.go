package linker

import (
	"fmt"
	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
	"io"
	"os"
	"strings"
	"sync"
	"testing"
)

// Run this suite independently of the graph oracle. From the Rust workspace:
// python3 -c 'import pathlib,json; p=pathlib.Path.cwd(); print(json.dumps({"Replace":{str(p/"reference/esbuild/internal/linker"/("zz_"+f.name.replace("_test.go","_oracle_test.go"))):str(f) for f in (p/"tools/oracle/linker").glob("codegen*_test.go")}}))' > target/overlay-codegen.json
// (cd reference/esbuild && ORACLE_OUT="$PWD/../../internal/linker/tests/golden/linker_codegen.tsv" go test -overlay="$PWD/../../target/overlay-codegen.json" ./internal/linker -run '^TestZZOracleCodegen$' -count=1)
func TestZZOracleCodegen(t *testing.T) {
	out := os.Getenv("ORACLE_OUT")
	if out == "" {
		t.Skip("ORACLE_OUT is unset")
	}
	var buf strings.Builder
	codegenPaths(&buf)
	codegenErrors(&buf)
	codegenOrder(&buf)
	codegenLegal(&buf)
	codegenCSS(&buf)
	codegenChunkJS(&buf)
	codegenJS(&buf)
	if err := os.WriteFile(out, []byte(buf.String()), 0644); err != nil {
		t.Fatal(err)
	}
}

func codegenPaths(w io.Writer) {
	mock := fs.MockFS(nil, fs.MockUnix, "/")
	for _, public := range []string{"", ".", "/", "//", "https://cdn", "https://cdn/", "../前缀/"} {
		c := linkerContext{fs: mock, options: &config.Options{AbsOutputDir: "/out", PublicPath: public}, log: logger.NewDeferLog(logger.DeferLogAll, nil), uniqueKeyPrefix: "KEY", uniqueKeyPrefixBytes: []byte("KEY")}
		c.graph.Files = make([]graph.LinkerFile, 3)
		for i := range c.graph.Files {
			c.graph.Files[i].InputFile = graph.InputFile{UniqueKeyForAdditionalFile: fmt.Sprintf("KEYA%08d", i), AdditionalFiles: []graph.OutputFile{{AbsPath: fmt.Sprintf("/out/图%d\\a b\xff.png", i)}}}
		}
		for i := 0; i < 2; i++ {
			c.chunks = append(c.chunks, chunkInfo{uniqueKey: fmt.Sprintf("KEYC%08d", i), finalRelPath: fmt.Sprintf("dir/%d.js", i)})
		}
		for _, from := range []string{"", ".", "js", "js/sub", "./js", "/js", "a\\b", "a/../c"} {
			for _, to := range []string{"", "x", "./", "./.", "././a", "../x", "/x", "//x", "a/b", "x\\z", "/a b", "💡", "a/\xff.js", ".///././/x/y", "js/test.js", "js/sub/y", "js", "./a/../../b"} {
				fmt.Fprintf(w, "path\t%x\t%x\t%x\t%x\t%x\n", public, from, to, joinWithPublicPath(public, to), c.pathBetweenChunks(from, to))
			}
		}
		inputs := []string{"", "x", "KEY", "KEYA", "KEYC0", "KEYC0000000", "KEYC00000000", "KEYC000000001", "KEYC00000002", "KEYC00000003", "KEYA00000001", "KEYA00000002", "KEYA00000003", "KEYA00000004", "KEYA99999999", "KEYX00000000", "KEYC00000000KEYA00000000", "KEYC00000009KEYC00000001", "a💡\r\nxKEYA00000002\xffKEYC00000001!\u2028KEYC00000000"}
		for j := 0; j < 8; j++ {
			for _, b := range []byte{'/', ':', 'a', 0xff} {
				inputs = append(inputs, "KEYA"+strings.Repeat("0", j)+string([]byte{b})+strings.Repeat("0", 7-j)+"KEYC00000001")
			}
		}
		for _, input := range inputs {
			pieces := c.breakOutputIntoPieces([]byte(input))
			j, shifts := c.substituteFinalPaths(pieces, func(p string) string { return c.pathBetweenChunks("dir", p) })
			fmt.Fprintf(w, "pieces\t%x\t%x\t%d\t%x\t", public, input, c.accurateFinalByteCount(pieces, "dir"), j.Done())
			for _, s := range shifts {
				fmt.Fprintf(w, "%d:%d>%d:%d,", s.Before.Lines, s.Before.Columns, s.After.Lines, s.After.Columns)
			}
			fmt.Fprintln(w)
		}
	}
}

func codegenOrder(w io.Writer) {
	for n := 0; n < 144; n++ {
		options := config.Options{CodeSplitting: n&1 != 0, AbsOutputBase: "/src", AbsOutputDir: "/out", OutputExtensionJS: ".mjs", OutputExtensionCSS: ".css",
			EntryPathTemplate: []config.PathTemplate{{Data: ".", Placeholder: config.DirPlaceholder}, {Data: "/", Placeholder: config.NamePlaceholder}, {Data: "-", Placeholder: config.HashPlaceholder}, {Data: ".", Placeholder: config.ExtPlaceholder}},
			ChunkPathTemplate: []config.PathTemplate{{Data: "dyn/", Placeholder: config.NamePlaceholder}, {Data: "-", Placeholder: config.HashPlaceholder}},
		}
		if n%5 == 0 {
			options.AbsOutputFile = "/out/fixed.foo"
		}
		if n%3 == 0 {
			options.PublicPath = "https://a/b"
		}
		paths := []string{"/src/runtime.js", "/src/lib/a.js", "/src/δ/b.js", "/src/common.js", "/src/dyn/index.js", "/src/theme.css"}
		files := make([]graph.InputFile, len(paths))
		for i, p := range paths {
			files[i].Source = logger.Source{Index: uint32(i), KeyPath: logger.Path{Text: p, Namespace: "file"}, PrettyPaths: logger.PrettyPaths{Rel: p[1:]}}
			if i == 5 {
				files[i].Repr = &graph.CSSRepr{}
				continue
			}
			tree := js_ast.AST{Parts: make([]js_ast.Part, 5), ModuleScope: &js_ast.Scope{}}
			for j := range tree.Parts {
				tree.Parts[j].IsLive = (j+n+i)%4 != 0
			}
			if i == 1 || i == 2 || i == 3 {
				target := uint32(3)
				if i == 3 {
					target = 1
				}
				tree.ImportRecords = []ast.ImportRecord{{SourceIndex: ast.MakeIndex32(target), Kind: ast.ImportStmt}, {SourceIndex: ast.MakeIndex32(4), Kind: ast.ImportDynamic}}
				tree.Parts[1].ImportRecordIndices = []uint32{0}
				tree.Parts[2].ImportRecordIndices = []uint32{1}
				for k := 0; k < n%3; k++ {
					tree.Parts[1].Stmts = append(tree.Parts[1].Stmts, js_ast.Stmt{Data: &js_ast.SImport{ImportRecordIndex: 0}})
				}
			}
			files[i].Repr = &graph.JSRepr{AST: tree}
		}
		if n%7 == 0 {
			files[3].Source.KeyPath = logger.Path{Namespace: "virtual", Text: "\xffraw"}
		}
		entries := []graph.EntryPoint{{SourceIndex: 1}, {SourceIndex: 2}, {SourceIndex: 5}}
		if n%4 == 0 {
			entries[1].OutputPath = "custom\xff/alt\xfe"
		} else if n%4 == 1 {
			entries[1].OutputPath = "../other/index.ts"
		}
		c := linkerContext{graph: graph.CloneLinkerGraph(files, []uint32{0, 1, 2, 3, 4, 5}, entries, options.CodeSplitting), fs: fs.MockFS(nil, fs.MockUnix, "/"), options: &options, uniqueKeyPrefix: "KEY", uniqueKeyPrefixBytes: []byte("KEY")}
		for i := range c.graph.Files {
			f := &c.graph.Files[i]
			f.DistanceFromEntryPoint = uint32((i + n) % 3)
			f.IsLive = i != 2 || n%6 != 0
			if i == 5 {
				f.EntryBits.SetBit(2)
				continue
			}
			r := f.InputFile.Repr.(*graph.JSRepr)
			if i == 3 {
				r.Meta.Wrap = graph.WrapKind((n / 3) % 3)
			}
			if i == 4 && options.CodeSplitting {
				f.EntryBits.SetBit(3)
			} else if i == 2 {
				f.EntryBits.SetBit(1)
			} else {
				f.EntryBits.SetBit(0)
				if (i == 0 || i == 3) && n&2 != 0 {
					f.EntryBits.SetBit(1)
				}
			}
		}
		c.computeChunks()
		fmt.Fprintf(w, "order\t%d", n)
		for j := range c.chunks {
			chunk := &c.chunks[j]
			fmt.Fprintf(w, "\t%x:%d:%t:%d:%s:%x:", chunk.entryBits.String(), chunk.sourceIndex, chunk.isEntryPoint, chunk.entryPointBit, chunk.uniqueKey, config.TemplateToString(chunk.finalTemplate))
			if js, ok := chunk.chunkRepr.(*chunkReprJS); ok {
				for _, i := range js.filesInChunkInOrder {
					fmt.Fprintf(w, "%d,", i)
				}
				fmt.Fprint(w, "/")
				for _, p := range js.partsInChunkInOrder {
					fmt.Fprintf(w, "%d.%d-%d,", p.sourceIndex, p.partIndexBegin, p.partIndexEnd)
				}
			} else {
				fmt.Fprint(w, "css")
			}
			chunk.intermediateOutput = c.breakOutputIntoPieces([]byte(fmt.Sprintf("x%dKEYA00000000\xff", n)))
			hash := make(chan []byte, 1)
			c.generateIsolatedHash(chunk, hash)
			fmt.Fprintf(w, ":%x", <-hash)
		}
		fmt.Fprint(w, "\t")
		for _, f := range c.graph.Files {
			fmt.Fprintf(w, "%d,", f.EntryPointChunkIndex)
		}
		fmt.Fprintln(w)
	}
}

func codegenLegal(w io.Writer) {
	paths := []string{"x", "node_modules/a/dist.js", "/p/node_modules/a/node_modules/β/lib.js", "c:\\dir\\node_modules\\pkg\\lib.js", "node_modules", "/node_modules/", "x/node_modules/d.js", "node_modules/x\xff/</script>", "", "/", "node_module/x", "node_modulesx/x", "node_modules//x"}
	c := linkerContext{}
	for i, path := range paths {
		namespace := "file"
		if i == 6 {
			namespace = "dataurl"
		}
		c.graph.Files = append(c.graph.Files, graph.LinkerFile{InputFile: graph.InputFile{Source: logger.Source{KeyPath: logger.Path{Text: path, Namespace: namespace}}}})
	}
	for n := 0; n < 120; n++ {
		var list []legalCommentEntry
		for i := range paths {
			if (i+n/5)%4 == 0 {
				continue
			}
			comments := []string{"/*! Copy\nrights </SCRIPT> */", "// © </style>", "raw"}
			if i%3 == 0 {
				comments = []string{"// License", "/*\xff*/", "// License"}
			}
			list = append(list, legalCommentEntry{sourceIndex: uint32(i), comments: comments})
		}
		var chunk chunkInfo
		var j helpers.Joiner
		c.maybeAppendLegalComments(config.LegalComments(n%5), list, &chunk, &j, []string{"", "/script", "/style"}[n/5%3])
		fmt.Fprintf(w, "legal\t%d\t%x\t%x\n", n, j.Done(), chunk.externalLegalComments)
	}
}

func codegenErrors(w io.Writer) {
	for i := 0; i < 3; i++ {
		c := linkerContext{options: &config.Options{}, log: logger.NewDeferLog(logger.DeferLogAll, nil), fs: fs.MockFS(nil, fs.MockWindows, "C:\\")}
		c.graph.Files = make([]graph.LinkerFile, 2)
		c.graph.Files[1].InputFile.Source.PrettyPaths.Rel = "one\n雪.js"
		if i == 2 {
			c.pathBetweenChunks("C:\\from", "D:\\dest")
		} else {
			var wg sync.WaitGroup
			wg.Add(1)
			func() { defer c.recoverInternalError(&wg, uint32(i)); panic("test printing error") }()
			wg.Wait()
		}
		msgs := c.log.Done()
		fmt.Fprintf(w, "error\t%d\t%x\t%d\n", i, msgs[0].Data.Text, len(msgs[0].Notes))
	}
}
