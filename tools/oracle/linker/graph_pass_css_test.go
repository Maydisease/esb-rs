package linker

import (
	"fmt"
	"io"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/css_ast"
	"github.com/evanw/esbuild/internal/css_parser"
	"github.com/evanw/esbuild/internal/graph"
	"github.com/evanw/esbuild/internal/logger"
)

// Each source string is a file. Numeric paths are resolved to those indices.
// JS stubs 4 and 5 correspond to CSS files 6 and 7. Index zero is reserved
// for the runtime. No runtime helpers are needed for these graphs.
func graphPassCSSCase(out io.Writer, kind string, minify bool, sources []string) {
	options := config.Options{Mode: config.ModeBundle, MinifyIdentifiers: minify}
	files := make([]graph.InputFile, len(sources))
	reachable := make([]uint32, len(files))
	var encoded []string
	for i, text := range sources {
		encoded = append(encoded, fmt.Sprintf("%x", text))
		reachable[i] = uint32(i)
		if i == 0 || (kind == "order" && i < 6) {
			files[i] = graphPassJS(uint32(i), text, &options)
			if i == 4 || i == 5 {
				files[i].Repr.(*graph.JSRepr).CSSSourceIndex = ast.MakeIndex32(uint32(i + 2))
			}
		} else {
			name := fmt.Sprintf("file%d", i)
			source := logger.Source{Index: uint32(i), IdentifierName: name, PrettyPaths: logger.PrettyPaths{Abs: name, Rel: name}, Contents: text, KeyPath: logger.Path{Text: name, Namespace: "file"}}
			log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
			tree := css_parser.Parse(log, source, css_parser.OptionsFromConfig(config.LoaderLocalCSS, &options))
			files[i] = graph.InputFile{Repr: &graph.CSSRepr{AST: tree}, Source: source, Loader: config.LoaderLocalCSS}
		}
		records := *files[i].Repr.ImportRecords()
		for j := range records {
			r := &records[j]
			if target, err := strconv.Atoi(r.Path.Text); err == nil {
				r.SourceIndex = ast.MakeIndex32(uint32(target))
			} else if r.Path.Text == "empty" {
				r.Flags |= ast.WasLoadedWithEmptyLoader
			}
		}
	}
	entries := []graph.EntryPoint{{SourceIndex: 1}}
	c := linkerContext{
		graph:        graph.CloneLinkerGraph(files, reachable, entries, false),
		log:          logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil),
		options:      &options,
		mangledProps: make(map[ast.Ref]string),
	}
	var b strings.Builder
	switch kind {
	case "order":
		order := c.findImportedCSSFilesInJSOrder(1)
		for _, index := range order {
			fmt.Fprintf(&b, "%d,", index)
		}
		for _, entry := range c.findImportedFilesInCSSOrder(order) {
			fmt.Fprintf(&b, "|%d:%d:%x", entry.kind, entry.sourceIndex, entry.externalPath.Text)
			for _, names := range entry.layers {
				b.WriteByte('/')
				for _, name := range names {
					fmt.Fprintf(&b, ".%x", name)
				}
			}
			for _, cond := range entry.conditions {
				fmt.Fprintf(&b, "(%x,%x,%x)", css_ast.HashTokens(0, cond.Layers), css_ast.HashTokens(0, cond.Supports), css_ast.HashMediaQueries(0, cond.Queries))
			}
			for _, r := range entry.conditionImportRecords {
				fmt.Fprintf(&b, "@%d:%x", r.Kind, r.Path.Text)
			}
		}
		c.mangleLocalCSS(map[string]bool{"a": true, "file6_x": true, "file6_x2": true, "file7_x": true})
		for i, symbols := range c.graph.Symbols.SymbolsForSource {
			for j := range symbols {
				if name, ok := c.mangledProps[ast.Ref{SourceIndex: uint32(i), InnerIndex: uint32(j)}]; ok {
					fmt.Fprintf(&b, "#%d.%d=%x", i, j, name)
				}
			}
		}
	case "compose":
		c.scanImportsAndExports()
		for _, msg := range c.log.Done() {
			fmt.Fprintf(&b, "|%d.%d", msg.Kind, msg.ID)
			for _, data := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
				fmt.Fprintf(&b, "/%x", data.Text)
				if loc := data.Location; loc != nil {
					fmt.Fprintf(&b, "@%s:%d:%d:%d:%x", loc.File.Rel, loc.Line, loc.Column, loc.Length, loc.LineText)
				}
			}
		}
	}
	fmt.Fprintf(out, "css\t%s\t%t\t%s\t%s\n", kind, minify, strings.Join(encoded, ","), b.String())
}

func graphPassCSS(out io.Writer) {
	conditions := []string{
		"", " screen", " print", " screen, print", " layer", " layer(foo)", " layer(bar)",
		" supports(display:flex)", " supports(display: flex)", " supports(display:grid)",
		" supports(display:flex) screen", " layer(foo) screen", " layer(foo) supports(display:flex)",
		" layer(foo) supports(display:flex) screen", " layer(foo) supports(display:grid) screen",
		" layer(foo) supports(display:flex) print", " (width >= 1px)", " supports(background:url(image.svg))",
	}
	entries := []string{
		"import '2'; import '3'; import 'external'",
		"import '3'; import '2'; require('4')",
		"require('2'); import('3'); require('external')",
		"import('3'); require('4'); import('2')",
	}
	pre := []string{"", "@layer first;", "@layer a.b, c; @layer d;", "@layer foo, bar;"}
	post := []string{"", "@layer foo;", "@layer a.b, c;", "@layer bar { .q { display:block } }"}
	for i, a := range conditions {
		for j, b := range conditions {
			n := i*len(conditions) + j
			root := pre[i%4] + "@import '8'" + a + "; @import '9'" + b + "; @import 'empty';"
			leaf := "@import 'ext'" + b + ";" + post[j%4] + ".z{color:red}"
			nested := pre[j%4] + "@import '9'" + a + "; @import 'ext'" + a + ";"
			if n%3 == 0 {
				nested += "@import '6';"
			}
			other := "@import '9'" + a + "; @import '8'" + b + ";"
			root += ".x{composes:z from '9';color:red} :global(.file6_x3){display:block}"
			other += ".x{font-size:10px} :global(.b){color:blue}"
			graphPassCSSCase(out, "order", n%2 == 0, []string{
				"", entries[n%4], "import '3'; import '4'", "import '5'; import '2'", "", "", root, other, nested, leaf,
			})
		}
	}
	// Isolated duplicates and adjacency boundaries, including the empty order,
	// anonymous layers, non-UTF-8 names, and nested URL token renumbering.
	for i, a := range conditions {
		graphPassCSSCase(out, "order", false, []string{
			"", "import '4'", "", "", "", "",
			"@import '8'" + a + "; @import '8'" + a + ";", "", "@layer a.b, c; .\xff{color:red}", "",
		})
		graphPassCSSCase(out, "order", true, []string{
			"", "import '4'", "", "", "", "",
			"@layer a; @import '8'" + a + "; @import '9'; @import '8';", "",
			"@layer b; @import 'ext' supports(background:url(other.svg));" + post[i%4], "@layer c; .z{color:red}",
		})
	}
	graphPassCSSCase(out, "order", false, []string{"", "import 'external'", "", "", "", "", "", "", "", ""})
	for _, target := range []string{
		".y{color:blue}", ":global(.y){color:blue}", ".other{color:red}",
		".y{composes:z from '3';color:green}", ".y{composes:x from '1';color:green}",
		".y{composes:z; color:red} .z{color:green}",
	} {
		for _, root := range []string{
			".x{composes:y from '2';color:red}", ".x{composes:y from '2';background:red}",
			".local{composes:y from '2'} .x{composes:local;color:red}",
		} {
			graphPassCSSCase(out, "compose", false, []string{"", root, target, ".z{color:blue}"})
		}
	}
}
