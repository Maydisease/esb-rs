package js_parser

import (
	"bufio"
	"fmt"
	"hash/fnv"
	"os"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func oracleUsage(out *bufio.Writer) {
	for flags := 0; flags < 128; flags++ {
		source := test.SourceForTest("require")
		source.Index = uint32(flags & 1)
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		cfg := config.Options{TS: config.TSOptions{Parse: flags&2 != 0}, JSX: config.JSXOptions{Development: flags&4 != 0}}
		if flags&8 != 0 {
			cfg.Mode = config.ModeBundle
		}
		if flags&16 != 0 {
			cfg.OutputFormat = config.FormatCommonJS
		}
		options := OptionsFromConfig(&cfg)
		p := newParser(log, source, js_lexer.NewLexer(log, source, options.ts), &options)
		p.moduleScope = p.currentScope
		p.requireRef = p.newSymbol(ast.SymbolUnbound, "require")
		p.isControlFlowDead = flags&32 != 0
		part := js_ast.Part{SymbolUses: make(map[ast.Ref]js_ast.SymbolUse)}
		if flags&64 != 0 {
			p.currentPart = &part
		}
		r := p.newSymbol(ast.SymbolOther, "x")
		var b strings.Builder
		count := func() {
			use, ok := part.SymbolUses[r]
			fmt.Fprintf(&b, "%d/%t/%d,", p.symbols[r.InnerIndex].UseCountEstimate, ok, use.CountEstimate)
		}
		for _, op := range "+-++-.+s+n?--+" {
			id := js_ast.Expr{Data: &js_ast.EIdentifier{Ref: r}}
			switch op {
			case '+':
				p.recordUsage(r)
			case '-':
				p.ignoreUsage(r)
			case '.':
				p.ignoreUsageOfIdentifierInDotChain(js_ast.Expr{Data: &js_ast.EDot{Target: id}})
			case 's', 'n':
				idx := js_ast.Expr{Data: &js_ast.ENumber{}}
				if op == 's' {
					idx.Data = &js_ast.EString{}
				}
				p.ignoreUsageOfIdentifierInDotChain(js_ast.Expr{Data: &js_ast.EIndex{Target: id, Index: idx}})
			case '?':
				p.ignoreUsageOfIdentifierInDotChain(js_ast.Expr{Data: &js_ast.ENull{}})
			}
			count()
		}
		put := func(e js_ast.Expr) {
			part.Stmts = append(part.Stmts, js_ast.Stmt{Loc: e.Loc, Data: &js_ast.SExpr{Value: e}})
		}
		for i := int32(1); i <= 2; i++ {
			loc := logger.Loc{Start: i}
			put(p.valueToSubstituteForRequire(loc))
			put(p.callRuntime(loc, "__helper", []js_ast.Expr{{Data: &js_ast.ENull{}}}))
			for _, what := range []JSXImport{JSXImportJSX, JSXImportJSXS, JSXImportFragment, JSXImportCreateElement} {
				put(p.importJSXSymbol(loc, what))
			}
			fmt.Fprintf(&b, "%d/%d/%d,", p.makePromiseRef().InnerIndex, p.makeRegExpRef().InnerIndex, p.makeBigIntRef().InnerIndex)
		}
		for _, n := range p.tsUseCounts {
			fmt.Fprintf(&b, "t%d", n)
		}
		for _, imports := range []map[string]ast.LocRef{p.runtimeImports, p.jsxLegacyImports, p.jsxRuntimeImports} {
			b.WriteByte('|')
			for _, s := range p.symbols {
				if it, ok := imports[s.OriginalName]; ok {
					fmt.Fprintf(&b, "%s=%d.%d,", s.OriginalName, it.Loc.Start, it.Ref.InnerIndex)
				}
			}
		}
		dump, _ := DumpAST(&js_ast.AST{ModuleScope: p.moduleScope, Symbols: p.symbols, Parts: []js_ast.Part{part}, ImportRecords: p.importRecords})
		b.WriteString(dump)
		// ORACLE_TRANSCRIPT=usage:42 tools/run_oracle.sh js_parser
		// writes the full transcript next to js_parser.tsv.
		if os.Getenv("ORACLE_TRANSCRIPT") == fmt.Sprintf("usage:%d", flags) {
			if err := os.WriteFile(strings.TrimSuffix(os.Getenv("ORACLE_OUT"), ".tmp")+".transcript", []byte(b.String()), 0644); err != nil {
				panic(err)
			}
		}
		h := fnv.New64a()
		h.Write([]byte(b.String()))
		oracleEmit(out, "usage", fmt.Sprint(flags), source, fmt.Sprintf("%016x", h.Sum64()), log)
	}

	for _, feature := range []compat.JSFeature{compat.DefaultArgument, compat.RestArgument, compat.ArraySpread, compat.ForOf, compat.ObjectAccessors, compat.ObjectExtensions, compat.Destructuring, compat.NewTarget, compat.ConstAndLet, compat.Class, compat.Generator, compat.AsyncAwait, compat.AsyncGenerator, compat.ForAwait, compat.NestedRestBinding, compat.ImportAttributes, compat.TopLevelAwait, compat.ImportDefer, compat.ImportSource, compat.Bigint, compat.ImportMeta, compat.Arrow} {
		for flags := 0; flags < 12; flags++ {
			cfg := config.Options{}
			if flags&1 != 0 {
				cfg.UnsupportedJSFeatures = feature
			}
			if flags&2 != 0 {
				cfg.OutputFormat = config.FormatIIFE
				cfg.OriginalTargetEnv = "es5"
				cfg.UnsupportedJSFeatureOverridesMask = compat.Arrow
			}
			log := logger.NewDeferLog(logger.DeferLogAll, nil)
			source := test.SourceForTest("const")
			if flags == 11 {
				source.KeyPath.Text = "/node_modules/p.js"
			}
			opts := OptionsFromConfig(&cfg)
			p := newParser(log, source, js_lexer.NewLexer(log, source, opts.ts), &opts)
			p.fnOrArrowDataVisit.tryBodyCount = int32(flags/4) - 1
			result := p.markSyntaxFeature(feature, logger.Range{Len: 5})
			oracleEmit(out, "feature", fmt.Sprintf("%d,%d", feature, flags), source, fmt.Sprint(result), log)
		}
	}
}
