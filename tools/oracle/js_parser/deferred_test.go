package js_parser

import (
	"bufio"
	"fmt"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/helpers"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func oracleDeferred(out *bufio.Writer) {
	run := func(script, text string, f func(*parser) string) {
		source := test.SourceForTest(text)
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		options := Options{}
		p := newParser(log, source, js_lexer.NewLexer(log, source, options.ts), &options)
		oracleEmit(out, "deferred", script, source, f(p), log)
	}
	r := func(start, length int32) logger.Range {
		return logger.Range{Loc: logger.Loc{Start: start}, Len: length}
	}
	// Test the > 0 threshold on every deferred range, including when the
	// destination already has an error that the incoming one would replace.
	for _, n := range []int32{-1, 0, 1, 2} {
		for _, old := range []int{0, 1, 2} {
			for _, extra := range []int{0, 1, 2} {
				run(fmt.Sprintf("merge/%d/%d/%d", n, old, extra), "a=(?) ... ()", func(p *parser) string {
					to := deferredErrors{invalidExprDefaultValue: r(1, 1), invalidExprAfterQuestion: r(3, 1), arraySpreadFeature: r(6, 3), invalidParens: []logger.Range{r(2, 1), r(4, 1)}[:old]}
					from := deferredErrors{invalidExprDefaultValue: r(0, n), invalidExprAfterQuestion: r(2, n), arraySpreadFeature: r(5, n), invalidParens: []logger.Range{r(10, 1), r(11, 1)}[:extra]}
					from.mergeInto(&to)
					var b strings.Builder
					for _, x := range append([]logger.Range{to.invalidExprDefaultValue, to.invalidExprAfterQuestion, to.arraySpreadFeature}, to.invalidParens...) {
						fmt.Fprintf(&b, "%d:%d,", x.Loc.Start, x.Len)
					}
					p.logDeferredArrowArgErrors(&to)
					return b.String()
				})
			}
		}
		for _, unsupported := range []bool{false, true} {
			for _, text := range []string{"a= ? ... await yield", "a= π ... await yield", "a= \xff ... await yield"} {
				run(fmt.Sprintf("log/%d/%t", n, unsupported), text, func(p *parser) string {
					if unsupported {
						p.options.unsupportedJSFeatures = compat.ArraySpread
					}
					p.options.originalTargetEnv = "es5"
					p.logExprErrors(&deferredErrors{invalidExprDefaultValue: r(1, n), invalidExprAfterQuestion: r(3, n), arraySpreadFeature: r(5, n)})
					p.logArrowArgErrors(&deferredArrowArgErrors{invalidExprAwait: r(9, n), invalidExprYield: r(15, n)})
					return ""
				})
			}
		}
	}
	for _, op := range []string{"&&", "||"} {
		for _, token := range []string{op, "??"} {
			run("nullish/"+op, "  "+token+" y", func(p *parser) string { p.logNullishCoalescingErrorPrecedenceError(op); return "" })
		}
	}
	for _, text := range []string{"0", "1", "01", "08", "09", "0o7", "0x7", "077 77 077 77 0o77", "008 08 80 00 010", "1 01 1 01"} {
		run("octal/", text, func(p *parser) string {
			var b strings.Builder
			for p.lexer.Token != js_lexer.TEndOfFile {
				num := &js_ast.ENumber{Value: p.lexer.Number}
				p.checkForLegacyOctalLiteral(num)
				if x, ok := p.legacyOctalLiterals[num]; ok {
					fmt.Fprintf(&b, "%d:%d,", x.Loc.Start, x.Len)
				}
				p.lexer.Next()
			}
			fmt.Fprintf(&b, "/%d", len(p.legacyOctalLiterals))
			return b.String()
		})
	}
	for _, script := range []string{"-", "a", "d", "dd", "i", "id", "di", "did", "ii", "p", "n", "s", "t", "u", "z", "j", "jd", "nj", "ri", "aidi", "w"} {
		for _, suppress := range []bool{false, true} {
			run(fmt.Sprintf("assign/%t/%s", suppress, script), "a /*comment*/ .\n π['key'] = 1", func(p *parser) string {
				p.suppressWarningsAboutWeirdCode = suppress
				id := p.storeNameInRef(js_lexer.MaybeSubstring{String: "a", Start: ast.MakeIndex32(0)})
				expr := js_ast.Expr{Data: &js_ast.EIdentifier{Ref: id}}
				for _, k := range script {
					switch k {
					case '-':
						expr.Data = nil
					case 'a':
					case 'd':
						expr.Data = &js_ast.EDot{Target: expr, Name: "π"}
					case 'i', 'w', 'j':
						var index js_ast.E = &js_ast.EString{Value: helpers.StringToUTF16("key'\nπ")}
						if k == 'w' {
							index = &js_ast.EString{Value: []uint16{0xd800}}
						}
						if k == 'j' {
							index = &js_ast.ENumber{}
						}
						expr.Data = &js_ast.EIndex{Target: expr, Index: js_ast.Expr{Data: index}}
					case 'p':
						expr.Data = &js_ast.EPrivateIdentifier{Ref: p.storeNameInRef(js_lexer.MaybeSubstring{String: "#private"})}
					case 'n':
						expr.Data = &js_ast.ENumber{}
					case 's':
						expr.Data = &js_ast.EString{Value: helpers.StringToUTF16("foo\n'π")}
					case 't':
						expr.Data = &js_ast.EString{Value: []uint16{0xd800}}
					case 'u':
						expr.Data = &js_ast.EString{Value: []uint16{0xdfff}}
					case 'z':
						expr.Data = &js_ast.EString{}
					case 'r':
						expr.Data = &js_ast.EIdentifier{Ref: p.storeNameInRef(js_lexer.MaybeSubstring{String: "longName"})}
					}
				}
				p.logAssignToDefine(r(0, 1), "fallback", expr)
				return fmt.Sprintf("%t/%s", defineValueCanBeUsedInAssignTarget(expr.Data), p.keyNameForError(expr))
			})
		}
	}
	for _, text := range []string{"type: 'json'", "'type': \"json\"", "with { type:\n'json' }", "assert { x:'y', type: 'json' }"} {
		for _, alias := range []string{"x", "default", "π", "a\"b"} {
			run("json/"+alias, text, func(p *parser) string {
				entry := ast.AssertOrWithEntry{Key: helpers.StringToUTF16("type"), Value: helpers.StringToUTF16("json"), KeyLoc: logger.Loc{Start: int32(strings.Index(text, "type"))}, ValueLoc: logger.Loc{Start: int32(strings.Index(text, "json") - 1)}}
				if text[0] == '\'' {
					entry.KeyLoc.Start = 0
				}
				record := ast.ImportRecord{AssertOrWith: &ast.ImportAssertOrWith{Entries: []ast.AssertOrWithEntry{{Key: helpers.StringToUTF16("x")}, entry}}}
				notes := p.notesForAssertTypeJSON(&record, alias)
				p.log.AddErrorWithNotes(&p.tracker, r(0, 1), "bad import", notes)
				return ""
			})
		}
	}
}
