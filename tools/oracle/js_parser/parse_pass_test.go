// Run UPDATE_PARSE_PASS=1 tools/run_oracle.sh js_parser to regenerate. To see
// one row, set ORACLE_TRANSCRIPT_TABLE=parse_pass and ORACLE_TRANSCRIPT=N.
// ORACLE_TRANSCRIPT_OUT defaults to tests/golden/parse_pass.transcript.
// Set ORACLE_TRANSCRIPT=all and supply ORACLE_TRANSCRIPT_OUT for JSON lines.
package js_parser

import (
	"bytes"
	"encoding/json"
	"fmt"
	"hash/fnv"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"sort"
	"strconv"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

var passMangle, passReserve = regexp.MustCompile("_$"), regexp.MustCompile("^keep")

func passOptions(input passInput) Options {
	c := config.Options{UnsupportedJSFeatures: input.unsupported}
	for _, option := range input.options {
		switch option {
		case 't':
			c.TS.Parse = true
		case 'e':
			c.TS.Config.ExperimentalDecorators = config.True
		case 'a':
			c.TS.Config.UseDefineForClassFields = config.False
		case 'v':
			c.TS.Config.PreserveValueImports = config.True
		case 'b':
			c.TS.Config.VerbatimModuleSyntax = config.True
		case 'n':
			c.TS.NoAmbiguousLessThan = true
		case 'j':
			c.JSX.Parse = true
		case 'k':
			c.JSX.Preserve = true
		case 'r':
			c.JSX.AutomaticRuntime = true
		case 'd':
			c.JSX.Development = true
		case 's':
			c.JSX.SideEffects = true
		case 'p':
			c.JSX.ImportSource = "preact"
		case 'l':
			c.JSX.ImportSource = "my-jsx-lib"
		case 'o':
			c.OmitJSXRuntimeForTests = true
		case 'D':
			c.IgnoreDCEAnnotations = true
		case 'm':
			c.MinifySyntax = true
		case 'w':
			c.MinifyWhitespace = true
		case 'u':
			c.ASCIIOnly = true
		case 'q':
			c.MangleProps, c.ReserveProps, c.MangleQuoted = passMangle, passReserve, true
		case 'x':
			c.UnsupportedJSFeatures, c.OriginalTargetEnv = ^compat.JSFeature(0), "es5"
		case 'i':
			c.OutputFormat = config.FormatIIFE
		case 'c':
			c.OutputFormat = config.FormatCommonJS
		case 'f':
			c.OutputFormat = config.FormatESModule
		case 'B':
			c.Mode = config.ModeBundle
		case 'S':
			c.TSAlwaysStrict = &config.TSAlwaysStrict{Value: true, Name: "alwaysStrict"}
		case 'N': // Set on source.KeyPath below
		default:
			panic("unknown parser option")
		}
	}
	return OptionsFromConfig(&c)
}

// This is the first part of Parse, stopping just before prepareForVisitPass.
// Recover outside the parsing function so all deferred scope pops have run.
func passTranscript(input passInput) (result string) {
	source := test.SourceForTest(input.text)
	source.Index = 37
	if strings.Contains(input.options, "N") {
		source.KeyPath.Text = "node_modules/pkg/test.js"
	}
	options := passOptions(input)
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	var p *parser
	var stmts []js_ast.Stmt
	var hashbang string
	var b strings.Builder
	defer func() {
		if r := recover(); r != nil {
			if _, ok := r.(js_lexer.LexerPanic); !ok {
				panic(fmt.Sprintf("input %q (%s): %v", input.text, input.options, r))
			}
			b.WriteString("error\n")
		}
		if p != nil {
			part := js_ast.Part{Stmts: stmts}
			passState(&b, p, &part)
			tree := js_ast.AST{
				ModuleScope: p.scopesInOrder[0].scope, Parts: []js_ast.Part{part}, Symbols: p.symbols,
				ExprComments: p.exprComments, MangledProps: p.mangledProps, ReservedProps: p.reservedProps,
				ImportRecords: p.importRecords, TopLevelAwaitKeyword: p.topLevelAwaitKeyword,
				ExportKeyword: p.esmExportKeyword, Hashbang: hashbang,
			}
			dump, invalid := DumpAST(&tree)
			if len(invalid) > 0 {
				panic(fmt.Sprintf("unrepresentable text %q in %q", invalid, input.text))
			}
			b.WriteString(dump)
		}
		for _, msg := range log.Done() {
			fmt.Fprintf(&b, "%d/%d:%s", msg.ID, msg.Kind, msg.String(logger.OutputOptions{}, logger.TerminalInfo{}))
			for _, data := range append([]logger.MsgData{msg.Data}, msg.Notes...) {
				if l := data.Location; l != nil {
					fmt.Fprintf(&b, ":%d,%d,%d,%x,%x", l.Line, l.Column, l.Length, l.LineText, l.Suggestion)
				}
			}
			b.WriteByte(';')
		}
		result = b.String()
	}()

	// Default options for JSX elements
	if len(options.jsx.Factory.Parts) == 0 {
		options.jsx.Factory = config.DefineExpr{Parts: defaultJSXFactory}
	}
	if len(options.jsx.Fragment.Parts) == 0 && options.jsx.Fragment.Constant == nil {
		options.jsx.Fragment = config.DefineExpr{Parts: defaultJSXFragment}
	}
	if len(options.jsx.ImportSource) == 0 {
		options.jsx.ImportSource = defaultJSXImportSource
	}
	p = newParser(log, source, js_lexer.NewLexer(log, source, options.ts), &options)

	// Consume a leading hashbang comment
	if p.lexer.Token == js_lexer.THashbang {
		hashbang = p.lexer.Identifier.String
		p.lexer.Next()
	}

	// Allow top-level await
	p.fnOrArrowDataParse.await = allowExpr
	p.fnOrArrowDataParse.isTopLevel = true

	// Parse the file in the first pass, but do not bind symbols
	stmts = p.parseStmtsUpTo(js_lexer.TEndOfFile, parseStmtOpts{isModuleScope: true, allowDirectivePrologue: true})
	return
}

func passState(b *strings.Builder, p *parser, part *js_ast.Part) {
	fmt.Fprintf(b, "token %d@%d+%d %t %d %d %t\n", p.lexer.Token, p.lexer.Loc().Start, p.lexer.Range().Len, p.lexer.PrevTokenWasAwaitKeyword, p.lexer.AwaitKeywordLoc.Start, p.lexer.FnOrArrowStartLoc.Start, p.options.jsx.Parse)
	fmt.Fprintf(b, "loc %d %d %d %d", p.latestArrowArgLoc.Start, p.forbidSuffixAfterAsLoc.Start, p.firstJSXElementLoc.Start, p.afterArrowBodyLoc.Start)
	for _, r := range []logger.Range{p.esmImportStatementKeyword, p.esmImportMeta, p.esmExportKeyword, p.enclosingClassKeyword, p.topLevelAwaitKeyword, p.liveTopLevelAwaitKeyword} {
		fmt.Fprintf(b, " %d+%d", r.Loc.Start, r.Len)
	}
	fmt.Fprintf(b, "\nflags %d %d", p.singleStmtDepth, p.parseExperimentalDecoratorNesting)
	for _, flag := range []bool{p.allowIn, p.hasTopLevelReturn, p.latestReturnHadSemicolon, p.hasNonLocalExportDeclareInsideNamespace, p.shouldFoldTypeScriptConstantExpressions, p.isFileConsideredToHaveESMExports, p.isFileConsideredESM, p.willWrapModuleInTryCatchForUsing, p.shouldAddKeyComment, p.suppressWarningsAboutWeirdCode} {
		if flag {
			b.WriteString(" 1")
		} else {
			b.WriteString(" 0")
		}
	}
	ctx := p.fnOrArrowDataParse
	fmt.Fprintf(b, "\nfn %d %d %d+%d %d", ctx.await, ctx.yield, ctx.asyncRange.Loc.Start, ctx.asyncRange.Len, ctx.needsAsyncLoc.Start)
	for _, flag := range []bool{ctx.allowSuperCall, ctx.allowSuperProperty, ctx.isTopLevel, ctx.isConstructor, ctx.isTypeScriptDeclare, ctx.isThisDisallowed, ctx.isReturnDisallowed, ctx.allowMissingBodyForTypeScript} {
		if flag {
			b.WriteString(" 1")
		} else {
			b.WriteString(" 0")
		}
	}
	if e := ctx.arrowArgErrors; e != nil {
		fmt.Fprintf(b, " deferred %d+%d %d+%d", e.invalidExprAwait.Loc.Start, e.invalidExprAwait.Len, e.invalidExprYield.Loc.Start, e.invalidExprYield.Len)
	}
	b.WriteString("\norder")
	// Scope IDs and namespace identities must survive discarded scopes and
	// shared namespace maps. Use the position in scopesInOrder, not addresses.
	indices := make(map[*js_ast.Scope]int)
	namespaces := make(map[uintptr]int)
	for i, s := range p.scopesInOrder {
		part.Scopes = append(part.Scopes, s.scope)
		indices[s.scope] = i + 1
		fmt.Fprintf(b, " %d", s.loc.Start)
		if ns := s.scope.TSNamespace; ns != nil {
			id := reflect.ValueOf(ns.ExportedMembers).Pointer()
			if namespaces[id] == 0 {
				namespaces[id] = i + 1
			}
		}
	}
	fmt.Fprintf(b, " current=%d decorator=%d\n", indices[p.currentScope], indices[ctx.decoratorScope])
	for _, name := range p.allocatedNames {
		fmt.Fprintf(b, "name %x\n", name)
	}
	if len(p.tsUseCounts) > 0 {
		b.WriteString("uses")
		for _, count := range p.tsUseCounts {
			fmt.Fprintf(b, " %d", count)
		}
		b.WriteByte('\n')
	}
	var entries []string
	for _, r := range p.legacyOctalLiterals {
		entries = append(entries, fmt.Sprintf("octal %d+%d", r.Loc.Start, r.Len))
	}
	for name := range p.lowerAllOfThesePrivateNames {
		entries = append(entries, fmt.Sprintf("private %x", name))
	}
	for name := range p.localTypeNames {
		entries = append(entries, fmt.Sprintf("type %x", name))
	}
	for name := range p.unrepresentableIdentifiers {
		entries = append(entries, fmt.Sprintf("unicode %x", name))
	}
	for i, links := range []map[ast.Ref]ast.Ref{p.privateGetters, p.privateSetters, p.hoistedRefForSloppyModeBlockFn} {
		for k, v := range links {
			entries = append(entries, fmt.Sprintf("map%d %d.%d %d.%d", i, k.SourceIndex, k.InnerIndex, v.SourceIndex, v.InnerIndex))
		}
	}
	for i, links := range []map[string]ast.LocRef{p.jsxRuntimeImports, p.jsxLegacyImports, p.runtimeImports} {
		for k, v := range links {
			entries = append(entries, fmt.Sprintf("runtime%d %x %d.%d@%d", i, k, v.Ref.SourceIndex, v.Ref.InnerIndex, v.Loc.Start))
		}
	}
	for ref := range p.isImportItem {
		entries = append(entries, fmt.Sprintf("item %d.%d", ref.SourceIndex, ref.InnerIndex))
	}
	for ref, items := range p.importItemsForNamespace {
		key := fmt.Sprintf("import %d.%d %d", ref.SourceIndex, ref.InnerIndex, items.importRecordIndex)
		entries = append(entries, key)
		for alias, v := range items.entries {
			entries = append(entries, fmt.Sprintf("%s %x %d.%d@%d", key, alias, v.Ref.SourceIndex, v.Ref.InnerIndex, v.Loc.Start))
		}
	}
	for loc, scopes := range p.scopesInOrderForEnum {
		var line strings.Builder
		fmt.Fprintf(&line, "enum %d", loc.Start)
		for _, s := range scopes {
			fmt.Fprintf(&line, " %d@%d", indices[s.scope], s.loc.Start)
		}
		entries = append(entries, line.String())
	}
	for ref, data := range p.refToTSNamespaceMemberData {
		key := fmt.Sprintf("member %d.%d", ref.SourceIndex, ref.InnerIndex)
		switch m := data.(type) {
		case *js_ast.TSNamespaceMemberProperty:
			entries = append(entries, key+" property")
		case *js_ast.TSNamespaceMemberNamespace:
			entries = append(entries, fmt.Sprintf("%s namespace %d", key, namespaces[reflect.ValueOf(m.ExportedMembers).Pointer()]))
		default:
			panic(fmt.Sprintf("unexpected member %T", m))
		}
	}
	sort.Strings(entries)
	for _, line := range entries {
		b.WriteString(line)
		b.WriteByte('\n')
	}
}

func writePassOracle(output string) {
	path := filepath.Join(filepath.Dir(output), "parse_pass.tsv")
	want, _ := strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
	var all *json.Encoder
	if os.Getenv("ORACLE_TRANSCRIPT_TABLE") == "parse_pass" && os.Getenv("ORACLE_TRANSCRIPT") == "all" {
		f, err := os.Create(os.Getenv("ORACLE_TRANSCRIPT_OUT"))
		if err != nil {
			panic(err)
		}
		defer f.Close()
		all = json.NewEncoder(f)
	}
	var out bytes.Buffer
	seen := make(map[passInput]bool)
	line, samples := 0, 0
	var previous string
	write := func(c passInput) {
		if seen[c] {
			return
		}
		seen[c] = true
		line++
		transcript := passTranscript(c)
		if all != nil {
			if err := all.Encode(transcript); err != nil {
				panic(err)
			}
		}
		if line == want && os.Getenv("ORACLE_TRANSCRIPT_TABLE") == "parse_pass" {
			dest := os.Getenv("ORACLE_TRANSCRIPT_OUT")
			if dest == "" {
				dest = filepath.Join(filepath.Dir(path), "parse_pass.transcript")
			}
			if err := os.WriteFile(dest, []byte(transcript), 0600); err != nil {
				panic(err)
			}
		}
		h := fnv.New64a()
		h.Write([]byte(transcript))
		// An equals sign repeats the preceding source, including invalid bytes.
		text := "="
		if line == 1 || c.text != previous {
			text = fmt.Sprintf("%x", c.text)
			previous = c.text
		}
		fmt.Fprintf(&out, "%s\t%x\t%s\t%016x", c.options, c.unsupported, text, h.Sum64())
		if samples < 240 && line%149 == 1 && len(transcript) <= 1800 {
			fmt.Fprintf(&out, "\t%q", transcript)
			samples++
		}
		out.WriteByte('\n')
	}
	// All original test configurations plus a matrix for every source.
	// Include the four language modes, both decorator modes, all output
	// formats, strictness, minification, property mangling and an ES5 target.
	cases := func(c passInput) {
		write(c)
		for _, opts := range []string{"", "t", "j", "tj", "jk", "tjrd", "temwqfB", "txuia", "tcSv"} {
			write(passInput{text: c.text, options: opts})
		}
	}
	passCorpus(cases)
	passEdges(cases)
	if output == os.DevNull {
		return
	}
	if os.Getenv("UPDATE_PARSE_PASS") == "1" {
		if err := os.WriteFile(path, out.Bytes(), 0644); err != nil {
			panic(err)
		}
	} else if data, err := os.ReadFile(path); err != nil || !bytes.Equal(data, out.Bytes()) {
		panic("parse_pass.tsv differs from Go; regenerate with UPDATE_PARSE_PASS=1 tools/run_oracle.sh js_parser")
	}
}
