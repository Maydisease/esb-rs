// Writes golden data for the Rust port of "internal/js_lexer" by running the
// real Go implementation on generated inputs. See the logger oracle for the
// format.
//
// The JS lexer is driven by the parser, which calls different methods
// depending on context (regular expressions, templates, JSX, and so on). So
// each case here is a source file plus a script of lexer operations. The
// expected result is a transcript of the lexer state after every operation.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"hash/fnv"
	"math"
	"os"
	"strings"
	"unicode/utf8"

	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
)

type rng struct{ state uint64 }

func (r *rng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *rng) intn(n int) int { return int(r.next() % uint64(n)) }

func (r *rng) pick(items []string) string { return items[r.intn(len(items))] }

var out = bufio.NewWriter(os.Stdout)

func h(s string) string { return hex.EncodeToString([]byte(s)) }

func emit(fields ...string) {
	out.WriteString(strings.Join(fields, "\t"))
	out.WriteByte('\n')
}

var jsPieces = []string{
	// Identifiers and keywords
	"a", "b", "foo", "$", "_", "async", "await", "of", "let", "static", "yield", "var", "function", "return", "if", "in", "instanceof",
	"typeof", "class", "import", "export", "default", "new", "this", "null", "true", "false", "é", "ünï", "世界", "a\u200Cb", "\u0061b",
	"\\u0061", "\\u{62}c", "x\\u0079", "\\u0076ar", "#priv", "#\\u0061", "#", "\\u", "\\u{", "\\u{110000}", "\\uD800", "\\u0020",
	// Whitespace and newlines
	" ", " ", " ", "  ", "\t", "\n", "\n", "\r\n", "\r", "\u2028", "\u2029", "\u00A0", "\uFEFF", "\v", "\f",
	// Numbers
	"0", "1", "42", "123456789", "1234567890", "0.5", ".5", "5.", "1e3", "1E-3", "1e+3", "1e", "0x1F", "0XfF", "0b101", "0o17", "017", "08", "09.5",
	"0_1", "1_000", "1__0", "1_", "1_.5", "1._5", "0x_1", "0b2", "0o8", "0xG", "1n", "0n", "0x1Fn", "017n", "1.5n", "1e3n", "1_0n", "9007199254740993",
	"1.7976931348623157e308", "1e309", "5e-324", "1e-400", "0.1", "0.30000000000000004", "123abc", "1.e", "..", "...", ".",
	// Strings
	"''", "\"\"", "'abc'", "\"abc\"", "'a\\nb'", "'\\x41'", "'\\u0041'", "'\\u{1F600}'", "'\\u{110000}'", "'\\u{}'", "'\\u{", "'\\xZZ'", "'\\0'", "'\\01'",
	"'\\08'", "'\\8'", "'\\377'", "'\\400'", "'\\\n'", "'\\\r\n'", "'\\\u2028'", "'é'", "'世界'", "'😀'", "'\xFF'", "'\xE2\x82'", "'", "\"", "'\n'", "'\\",
	"'\\uD800'", "'\\uD83D\\uDE00'", "'\\v\\b\\f\\t\\r'", "'\\a'", "'&amp;'", "\"a&lt;b\"", "\"&#65;&#x41;&#-5;&bogus;&;\"",
	// Templates
	"`", "`a`", "`a${", "}b`", "}c${", "`\\u{110000}`", "`\\xZ`", "`a\r\nb\rc`", "`$`", "`$${", "`\\`", "${", "}",
	// Punctuation
	"(", ")", "[", "]", "{", "}", ",", ":", ";", "@", "~", "?", "?.", "??", "??=", "?.5", "%", "%=", "&", "&=", "&&", "&&=", "|", "|=", "||", "||=",
	"^", "^=", "+", "+=", "++", "-", "-=", "--", "-->", "*", "*=", "**", "**=", "/", "/=", "=", "==", "===", "=>", "<", "<=", "<<", "<<=", "<!--",
	"<!-", ">", ">=", ">>", ">>=", ">>>", ">>>=", "!", "!=", "!==", "<===", ">===", "<==", ">==", "<=>", ">=>", "<<==", ">>>==",
	// Comments
	"//", "// c", "//\n", "/**/", "/* c */", "/* a\n b */", "/*", "/*/", "/*!legal*/", "//! legal", "/* @license x */", "// @preserve",
	"/* @__PURE__ */", "/*#__PURE__*/", "/* @__KEY__ */", "/* #__NO_SIDE_EFFECTS__ */", "/* @__PURE__x */", "//# sourceMappingURL=a.js.map",
	"//@ sourceMappingURL=b.map c", "/*# sourceMappingURL=c.map */", "// # sourceMappingURL=no", "//# sourceMappingURL=", "/* @jsx h */",
	"/* @jsxFrag Frag */", "// @jsxRuntime automatic", "/* @jsxImportSource preact */", "/* @jsx */", "/* @jsxx h */", "/* @jsx\u00A0h\xFF */",
	"// \xFF\xE2\x82 @license",
	// Regular expressions and JSX-ish
	"/a/g", "/[/]/", "/a/gg", "/a/x", "/\\//", "/[a\\]]/dgimsuvy", "/\n/", "<div>", "</div>", "<a.b:c-d e=\"f\">", "text & more", "{'}'}", "a-b",
	// Garbage
	"\x00", "\xFF", "\x80", "\xE2\x82", "\xED\xA0\x80", "\\", "\x7F",
}

var jsonPieces = []string{
	"{", "}", "[", "]", ",", ":", " ", "\n", "\t", "\"a\"", "\"\"", "\"a\\nb\"", "\"\\u0041\"", "\"\\u{41}\"", "\"\\x41\"", "\"\\v\"", "\"\\0\"", "\"\\/\"",
	"\"\\q\"", "\"\x01\"", "\"\\\n\"", "'a'", "0", "1", "-1", "-", "-.5", "1.5", ".5", "1.", "1e3", "0x10", "010", "1_0", "true", "false", "null", "abc",
	"// c", "/* c */", "\"é\"", "\"\xFF\"", "\"", "-a", "+1", "NaN",
}

func randomSource(r *rng, pieces []string, maxPieces int) string {
	var sb strings.Builder
	if r.intn(12) == 0 {
		sb.WriteString(r.pick([]string{"#!/usr/bin/env node\n", "#!", "#! \xFFx\r", " #!x\n"}))
	}
	for i, n := 0, r.intn(maxPieces+1); i < n; i++ {
		sb.WriteString(r.pick(pieces))
		if r.intn(3) == 0 {
			sb.WriteByte(' ')
		}
	}
	return sb.String()
}

func ranges(items []logger.Range) string {
	parts := make([]string, len(items))
	for i, item := range items {
		parts[i] = fmt.Sprintf("%d,%d", item.Loc.Start, item.Len)
	}
	return "[" + strings.Join(parts, " ") + "]"
}

func u16s(items []uint16) string {
	parts := make([]string, len(items))
	for i, item := range items {
		parts[i] = fmt.Sprintf("%x", item)
	}
	return "[" + strings.Join(parts, " ") + "]"
}

// Text that ends up as a string in the Rust port is only compared when it's valid UTF-8
func span(s logger.Span) string {
	if !utf8.ValidString(s.Text) {
		return fmt.Sprintf("%d,%d,invalid", s.Range.Loc.Start, s.Range.Len)
	}
	return fmt.Sprintf("%d,%d,%s", s.Range.Loc.Start, s.Range.Len, h(s.Text))
}

func state(op byte, lexer *js_lexer.Lexer) string {
	id := "-"
	ids := "-"
	if lexer.Token >= js_lexer.TPrivateIdentifier || lexer.Token == js_lexer.TBigIntegerLiteral {
		// Invalid UTF-8 (only possible via an escaped lone surrogate) becomes U+FFFD in the Rust port
		id = h(string([]rune(lexer.Identifier.String)))
		if lexer.Identifier.Start.IsValid() {
			ids = fmt.Sprint(lexer.Identifier.Start.GetIndex())
		} else {
			ids = "none"
		}
	}
	r := lexer.Range()
	return fmt.Sprintf("%c tok=%d r=%d,%d raw=%s nl=%t cb=%d id=%s ids=%s num=%016x oct=%t,%d c=%s lc=%s bq=%d,%d html=%d,%d nlc=%d",
		op, lexer.Token, r.Loc.Start, r.Len, h(lexer.Raw()), lexer.HasNewlineBefore, lexer.HasCommentBefore, id, ids,
		math.Float64bits(lexer.Number), lexer.IsLegacyOctalLiteral, lexer.LegacyOctalLoc.Start,
		ranges(lexer.CommentsBeforeToken), ranges(lexer.LegalCommentsBeforeToken),
		lexer.PreviousBackslashQuoteInJSX.Loc.Start, lexer.PreviousBackslashQuoteInJSX.Len,
		lexer.LegacyHTMLCommentRange.Loc.Start, lexer.LegacyHTMLCommentRange.Len, lexer.ApproximateNewlineCount)
}

func isLess(t js_lexer.T) bool {
	return t == js_lexer.TLessThan || t == js_lexer.TLessThanEquals || t == js_lexer.TLessThanLessThan || t == js_lexer.TLessThanLessThanEquals
}

func isGreater(t js_lexer.T) bool {
	switch t {
	case js_lexer.TGreaterThan, js_lexer.TGreaterThanEquals, js_lexer.TGreaterThanGreaterThan, js_lexer.TGreaterThanGreaterThanEquals,
		js_lexer.TGreaterThanGreaterThanGreaterThan, js_lexer.TGreaterThanGreaterThanGreaterThanEquals:
		return true
	}
	return false
}

func isTemplate(t js_lexer.T) bool {
	switch t {
	case js_lexer.TNoSubstitutionTemplateLiteral, js_lexer.TTemplateHead, js_lexer.TTemplateMiddle, js_lexer.TTemplateTail:
		return true
	}
	return false
}

// Returns false if the Go code crashed in a way that isn't a syntax error
func run(r *rng, mode int, contents, script, compact string) bool {
	log := logger.NewDeferLog(logger.DeferLogAll, nil)
	source := logger.Source{Contents: contents, PrettyPaths: logger.PrettyPaths{Abs: "/a.js", Rel: "a.js"}}
	var lexer js_lexer.Lexer
	var transcript strings.Builder
	var ops []byte
	hasLexer := false
	panicked := false
	crashed := false
	jsx := 0

	func() {
		defer func() {
			if r := recover(); r != nil {
				if _, ok := r.(js_lexer.LexerPanic); ok {
					panicked = true
				} else {
					crashed = true
				}
			}
		}()

		switch mode {
		case 0:
			lexer = js_lexer.NewLexer(log, source, config.TSOptions{})
		case 1:
			lexer = js_lexer.NewLexer(log, source, config.TSOptions{Parse: true})
		case 2:
			lexer = js_lexer.NewLexerJSON(log, source, js_lexer.JSON, "")
		case 3:
			lexer = js_lexer.NewLexerJSON(log, source, js_lexer.TSConfigJSON, " in tsconfig")
		case 4:
			lexer = js_lexer.NewLexerGlobalName(log, source)
		}
		hasLexer = true
		transcript.WriteString(state('0', &lexer) + "\n")

		lastOp := byte('N')
		var saved []js_lexer.Lexer
		for step := 0; step < len(script) || (script == "" && step < 250 && lexer.Token != js_lexer.TEndOfFile); step++ {
			op := byte('N')
			t := lexer.Token
			isString := t == js_lexer.TStringLiteral || isTemplate(t)
			switch {
			case script != "":
				op = script[step]
			case mode <= 1 && r.intn(60) == 0:
				op = "eUYab;x"[r.intn(7)]
			case (t == js_lexer.TSlash || t == js_lexer.TSlashEquals) && r.intn(3) == 0:
				op = 'R'
			case t == js_lexer.TCloseBrace && mode <= 1 && r.intn(3) == 0:
				op = 'T'
			case isLess(t) && r.intn(3) == 0:
				op = "Ll"[r.intn(2)]
			case isGreater(t) && r.intn(3) == 0:
				op = "Gg"[r.intn(2)]
			case isString && lastOp != 'S' && lastOp != 'K' && r.intn(2) == 0:
				op = 'S'
				if isTemplate(t) && r.intn(2) == 0 {
					op = 'K'
				}
			case mode <= 1 && jsx > 0:
				jsx--
				op = "JJC"[r.intn(3)]
			case mode <= 1 && r.intn(25) == 0:
				jsx = 1 + r.intn(6)
				op = 'J'
			}
			ops = append(ops, op)
			lastOp = op
			extra := ""

			switch op {
			case '[':
				saved = append(saved, lexer)
				lexer.IsLogDisabled = true
			case ']', '!', 'A', 'B':
				index := len(saved) - 1
				if op == 'A' || op == 'B' {
					index = 0
				}
				if op == ']' || op == 'A' {
					lexer = saved[index]
				} else {
					lexer.IsLogDisabled = saved[index].IsLogDisabled
				}
				saved = saved[:index]
				extra = fmt.Sprintf(" disabled=%t", lexer.IsLogDisabled)
			case 'p', 'q':
				failed := false
				func() {
					old := lexer
					lexer.IsLogDisabled = true
					defer func() {
						lexer = old
						if r := recover(); r != nil {
							if _, ok := r.(js_lexer.LexerPanic); !ok {
								panic(r)
							}
							failed = true
						}
					}()
					if op == 'p' {
						lexer.Next()
					} else {
						lexer.StringLiteral()
					}
				}()
				extra = fmt.Sprintf(" failed=%t", failed)
			case 'N':
				lexer.Next()
			case 'J':
				lexer.NextInsideJSXElement()
			case 'C':
				lexer.NextJSXElementChild()
			case 'R':
				lexer.ScanRegExp()
			case 'T':
				lexer.RescanCloseBraceAsTemplateToken()
			case 'L':
				lexer.ExpectLessThan(false)
			case 'l':
				lexer.ExpectLessThan(true)
			case 'G':
				lexer.ExpectGreaterThan(false)
			case 'g':
				lexer.ExpectGreaterThan(true)
			case 'S':
				extra = " str=" + u16s(lexer.StringLiteral())
			case 'K':
				cooked, raw := lexer.CookedAndRawTemplateContents()
				if cooked == nil {
					extra = " cooked=nil rawt=" + h(raw)
				} else {
					extra = " cooked=" + u16s(cooked) + " rawt=" + h(raw)
				}
			case ';':
				lexer.ExpectOrInsertSemicolon()
			case 'x':
				extra = fmt.Sprintf(" kw=%t,%t idkw=%t", lexer.IsContextualKeyword("of"), lexer.IsContextualKeyword("async"), lexer.IsIdentifierOrKeyword())
				lexer.ExpectContextualKeyword("of")
			case 'e':
				lexer.Expect(js_lexer.TSemicolon)
			case 'U':
				lexer.Unexpected()
			case 'Y':
				lexer.SyntaxError()
			case 'a', 'b':
				lexer.PrevTokenWasAwaitKeyword = true
				lexer.AwaitKeywordLoc = lexer.Loc()
				if op == 'a' {
					lexer.FnOrArrowStartLoc = logger.Loc{Start: 0}
				}
				lexer.Expect(js_lexer.TSemicolon)
			}
			transcript.WriteString(state(op, &lexer) + extra + "\n")
		}
	}()

	if crashed {
		return false
	}

	if hasLexer {
		r := lexer.Range()
		transcript.WriteString(fmt.Sprintf("end panic=%t tok=%d r=%d,%d all=%s jsx=%s frag=%s runtime=%s import=%s smap=%s nlc=%d oct=%d\n",
			panicked, lexer.Token, r.Loc.Start, r.Len, ranges(lexer.AllComments), span(lexer.JSXFactoryPragmaComment),
			span(lexer.JSXFragmentPragmaComment), span(lexer.JSXRuntimePragmaComment), span(lexer.JSXImportSourcePragmaComment),
			span(lexer.SourceMappingURL), lexer.ApproximateNewlineCount, lexer.LegacyOctalLoc.Start))
	} else {
		transcript.WriteString(fmt.Sprintf("end panic=%t no lexer\n", panicked))
	}
	transcript.WriteString("msgs=")
	for _, msg := range log.Done() {
		transcript.WriteString(fmt.Sprintf("[%d:%d]", msg.Kind, msg.ID))
		transcript.WriteString(msg.String(logger.OutputOptions{IncludeSource: true}, logger.TerminalInfo{}))
	}

	// The transcripts are long, so only a hash of each one is stored. To see
	// the transcript for a case that fails in the Rust test, run this with
	// "ORACLE_TRANSCRIPT" set to the golden line number of the case.
	caseNumber++
	if fmt.Sprint(caseNumber) == os.Getenv("ORACLE_TRANSCRIPT") {
		fmt.Fprintf(os.Stderr, "%s\n", transcript.String())
	}
	hash := fnv.New64a()
	hash.Write([]byte(transcript.String()))
	if compact == "" {
		compact = h(contents)
	}
	emit("lex", fmt.Sprint(mode), compact, string(ops), fmt.Sprintf("%016x", hash.Sum64()))
	return true
}

var caseNumber = 0

func main() {
	defer out.Flush()
	r := &rng{state: 0xBB67AE8584CAA73B}

	count := 0
	for count < 6000 {
		mode := []int{0, 0, 0, 0, 1, 1, 2, 3, 4}[r.intn(9)]
		pieces := jsPieces
		if mode == 2 || mode == 3 {
			pieces = jsonPieces
			if r.intn(4) == 0 {
				pieces = jsPieces
			}
		}
		if run(r, mode, randomSource(r, pieces, 1+r.intn(24)), "", "") {
			count++
		}
	}

	snapshotCases()

	for i := 0; i < 3000; i++ {
		contents := randomSource(r, jsPieces, 5)
		loc := logger.Loc{Start: int32(r.intn(len(contents) + 1))}
		source := logger.Source{Contents: contents}
		ident := js_lexer.RangeOfIdentifier(source, loc)
		emit("ident", h(contents), fmt.Sprint(loc.Start), fmt.Sprint(ident.Len))
	}

	for i := 0; i < 2000; i++ {
		// Go strings can hold invalid UTF-8, including UTF-8 encoded surrogates
		text := randomSource(r, []string{"a", "B", "_", "$", "1", "é", "世", "𐐀", "\u200C", "\u200D", " ", "-", "\xFF", "\xED\xA0\x80", "ª", "·", "\u0300", "ⅰ"}, 5)
		emit("isident", h(text), fmt.Sprint(js_ast.IsIdentifier(text)), fmt.Sprint(js_ast.IsIdentifierES5AndESNext(text)),
			h(js_ast.ForceValidIdentifier("", text)), h(js_ast.ForceValidIdentifier("#", text)))
	}

	// Every code point, as runs that have the same classification
	classify := func(c rune) int {
		bits := 0
		if c >= 0xD800 && c <= 0xDFFF {
			return bits
		}
		if js_ast.IsIdentifierStart(c) {
			bits |= 1
		}
		if js_ast.IsIdentifierContinue(c) {
			bits |= 2
		}
		if js_ast.IsIdentifierStartES5AndESNext(c) {
			bits |= 4
		}
		if js_ast.IsIdentifierContinueES5AndESNext(c) {
			bits |= 8
		}
		if js_ast.IsWhitespace(c) {
			bits |= 16
		}
		return bits
	}
	start := rune(0)
	for c := rune(1); c <= 0x110000; c++ {
		if c == 0x110000 || classify(c) != classify(start) {
			emit("chars", fmt.Sprint(start), fmt.Sprint(c-1), fmt.Sprint(classify(start)))
			start = c
		}
	}

	for _, word := range []string{"break", "case", "with", "let", "static", "yield", "implements", "interface", "package", "private", "protected",
		"public", "of", "async", "await", "undefined", "", "Break", "instanceof", "instanceoff"} {
		_, isKeyword := js_lexer.Keywords[word]
		emit("word", h(word), fmt.Sprint(int(js_lexer.Keywords[word])), fmt.Sprint(isKeyword), fmt.Sprint(js_lexer.StrictModeReservedWords[word]))
	}
}
