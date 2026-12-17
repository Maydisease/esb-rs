package linker

import (
	"fmt"
	"io"
	"strings"

	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/logger"
)

// Exercise the same substitution both for content and for the byte counts
// used by the metafile. Include invalid UTF-8 and multi-unit source map shifts.
func graphPassPaths(out io.Writer) {
	for _, prefix := range []string{"", "/public/", "https://host/x", "."} {
		for _, dir := range []string{".", "sub", "sub/a", "/abs"} {
			for _, target := range []string{"", "x", "./x", "../x", "sub/x", "sub/a/z", "a\\b", ".///././/a", "a/☃😀.js", "a/\xff.js", "/abs/x"} {
				options := config.Options{AbsOutputDir: "/out", PublicPath: prefix}
				c := linkerContext{options: &options, fs: fs.MockFS(nil, fs.MockUnix, "/"), log: logger.NewDeferLog(logger.DeferLogAll, nil),
					chunks: []chunkInfo{{uniqueKey: "KEYC00000000", finalRelPath: target}},
					graph:  graph.LinkerGraph{Files: []graph.LinkerFile{{InputFile: graph.InputFile{UniqueKeyForAdditionalFile: "asset", AdditionalFiles: []graph.OutputFile{{AbsPath: "/out/assets/a\\b\xff.png"}}}}}},
				}
				intermediate := intermediateOutput{pieces: []outputPiece{
					{data: []byte("α😀\r\nz"), kind: outputPieceChunkIndex},
					{data: []byte{0xff, 0xc2}, kind: outputPieceAssetIndex},
					{data: []byte("\nend")},
				}}
				count := c.accurateFinalByteCount(intermediate, dir)
				j, shifts := c.substituteFinalPaths(intermediate, func(path string) string { return c.pathBetweenChunks(dir, path) })
				var state strings.Builder
				fmt.Fprintf(&state, "%d/%x", count, j.Done())
				for _, s := range shifts {
					fmt.Fprintf(&state, "@%d.%d/%d.%d", s.Before.Lines, s.Before.Columns, s.After.Lines, s.After.Columns)
				}
				for _, m := range c.log.Done() {
					fmt.Fprintf(&state, "!%x", m.Data.Text)
				}
				fmt.Fprintf(out, "paths\t%x\t%x\t%x\t%s\n", prefix, dir, target, state.String())
			}
		}
	}
}
