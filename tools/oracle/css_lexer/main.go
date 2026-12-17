// Writes golden data for the Rust port of "internal/css_lexer" by running the
// real Go implementation on generated inputs. See the logger oracle for the
// format.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"strings"

	"github.com/evanw/esbuild/internal/css_lexer"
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

var pieces = []string{
	"a", "b", "div", "color", "url", "URL", "Url", "u", "-", "--", "--x", "-a", "_", "é", "世界", "\x00", "\uFEFF",
	" ", " ", "  ", "\t", "\n", "\n", "\r\n", "\r", "\f", "\u2028",
	"/", "//", "/*", "*/", "/* c */", "/*! legal */", "/* @license x */", "/*  @preserve\n    two\n   */", "/*# sourceMappingURL=a.css.map */",
	"/*@ sourceMappingURL=b c*/", "/*# sourceMappingURL=*/", "/*#", "*", "!",
	"\"", "'", "\"str\"", "'s\\'t'", "\"a\\\nb\"", "\"a\\\r\nb\"", "\\", "\\\n", "\\41", "\\41 ", "\\000041", "\\0000410", "\\0", "\\d800", "\\110000", "\\g", "\\\"",
	"#", "#id", "#1", "#-", "@", "@media", "@-x", "@1",
	"(", ")", "[", "]", "{", "}", ",", ":", ";", "+", ".", "<", "<!--", "-->", "->", ">", "~", "&", "|", "=", "^", "$", "?", "%",
	"0", "1", "12", ".5", "1.5", "+1", "-1", "+.5", "-.5", "1e3", "1e+3", "1E-3", "1e", "1ex", "1e-x", "1px", "10%", "1.", "+", "1\\70x", "1-x", "1--x",
	"url(", "url(a)", "url( a )", "url(a b)", "url(\"a\")", "url( 'a')", "url(a\\)b)", "url(a(b)", "url(a\\\nb)", "url(\x01)", "url(a", "url( ", "URL(x)", "urls(x)", "rgb(",
	"\xFF", "\x80", "\xE2\x82", "\xED\xA0\x80", "\x7F", "\x0B",
}

func randomCSS(r *rng, maxPieces int) string {
	var sb strings.Builder
	for i, n := 0, r.intn(maxPieces+1); i < n; i++ {
		sb.WriteString(r.pick(pieces))
	}
	return sb.String()
}

func main() {
	defer out.Flush()
	r := &rng{state: 0x6A09E667F3BCC909}

	for i := 0; i < 6000; i++ {
		contents := randomCSS(r, 1+r.intn(14))
		options := css_lexer.Options{RecordAllComments: r.intn(2) == 0}
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		source := logger.Source{Contents: contents, PrettyPaths: logger.PrettyPaths{Abs: "/a.css", Rel: "a.css"}}
		result := css_lexer.Tokenize(log, source, options)

		var tokens []string
		for _, t := range result.Tokens {
			tokens = append(tokens, fmt.Sprintf("%d:%d:%d:%d:%d:%s:%s", t.Kind, t.Range.Loc.Start, t.Range.Len, t.UnitOffset, t.Flags,
				h(t.DecodedText(contents)), h(t.Kind.String())))
		}
		var comments []string
		for _, c := range result.AllComments {
			comments = append(comments, fmt.Sprintf("%d:%d", c.Loc.Start, c.Len))
		}
		var legal []string
		for _, c := range result.LegalComments {
			legal = append(legal, fmt.Sprintf("%d:%d:%s", c.Loc.Start, c.TokenIndexAfter, h(c.Text)))
		}
		var msgs strings.Builder
		for _, msg := range log.Done() {
			msgs.WriteString(fmt.Sprintf("[%d:%d]", msg.Kind, msg.ID))
			msgs.WriteString(msg.String(logger.OutputOptions{IncludeSource: true}, logger.TerminalInfo{}))
		}
		flag := "0"
		if options.RecordAllComments {
			flag = "1"
		}
		emit("tokenize", h(contents), flag, strings.Join(tokens, ","), strings.Join(comments, ","), strings.Join(legal, ","),
			fmt.Sprintf("%d:%d:%s", result.SourceMapComment.Range.Loc.Start, result.SourceMapComment.Range.Len, h(result.SourceMapComment.Text)),
			fmt.Sprint(result.ApproximateLineCount), h(msgs.String()))
	}

	for i := 0; i < 2000; i++ {
		// Note: "RangeOfIdentifier" loops forever in Go if the identifier runs up
		// to the end of the file, so make sure that it never does
		contents := randomCSS(r, 6) + ";"
		loc := logger.Loc{Start: int32(r.intn(len(contents)))}
		ident := css_lexer.RangeOfIdentifier(logger.Source{Contents: contents}, loc)
		would := "0"
		if css_lexer.WouldStartIdentifierWithoutEscapes(contents[loc.Start:]) {
			would = "1"
		}
		emit("ident", h(contents), fmt.Sprint(loc.Start), fmt.Sprint(ident.Len), would)
	}

	for c := rune(-1); c < 0x100; c++ {
		if c >= 0 {
			emit("name", fmt.Sprint(c), fmt.Sprint(css_lexer.IsNameStart(c)), fmt.Sprint(css_lexer.IsNameContinue(c)))
		}
	}
}
