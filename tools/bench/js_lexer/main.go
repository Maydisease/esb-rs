// Benchmark for the Go JS lexer. "internal/js_lexer/examples/bench.rs" is
// the same benchmark for the Rust port, and the two must be kept in sync.
//
// The lexer needs help from a parser to tell regular expressions and
// template literals apart from other tokens. This uses a small heuristic for
// that instead. It doesn't have to be right every time. It just has to make
// both implementations do the same realistic work.
package main

import (
	"fmt"
	"os"
	"runtime/debug"
	"sort"
	"time"

	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
)

func regexAllowed(prev js_lexer.T) bool {
	switch prev {
	case js_lexer.TIdentifier, js_lexer.TNumericLiteral, js_lexer.TStringLiteral, js_lexer.TBigIntegerLiteral,
		js_lexer.TCloseParen, js_lexer.TCloseBracket, js_lexer.TCloseBrace, js_lexer.TThis, js_lexer.TSuper,
		js_lexer.TTrue, js_lexer.TFalse, js_lexer.TNull, js_lexer.TNoSubstitutionTemplateLiteral,
		js_lexer.TTemplateTail, js_lexer.TPlusPlus, js_lexer.TMinusMinus, js_lexer.TPrivateIdentifier:
		return false
	}
	return true
}

type result struct {
	tokens   int
	checksum uint64
	end      int32
	ok       bool
}

func lex(source logger.Source) (res result) {
	log := logger.NewDeferLog(logger.DeferLogNoVerboseOrDebug, nil)
	var lexer js_lexer.Lexer
	defer func() {
		if r := recover(); r != nil {
			if _, isLexerPanic := r.(js_lexer.LexerPanic); !isLexerPanic {
				panic(r)
			}
			res.end = lexer.Range().End()
		}
	}()

	lexer = js_lexer.NewLexer(log, source, config.TSOptions{})
	prev := js_lexer.TEndOfFile
	var braces []bool

	for lexer.Token != js_lexer.TEndOfFile {
		t := lexer.Token
		switch t {
		case js_lexer.TSlash, js_lexer.TSlashEquals:
			if regexAllowed(prev) {
				lexer.ScanRegExp()
				t = js_lexer.TStringLiteral
			}

		case js_lexer.TOpenBrace:
			braces = append(braces, false)

		case js_lexer.TCloseBrace:
			if n := len(braces); n > 0 {
				isTemplate := braces[n-1]
				braces = braces[:n-1]
				if isTemplate {
					lexer.RescanCloseBraceAsTemplateToken()
					t = lexer.Token
				}
			}
		}

		switch t {
		case js_lexer.TTemplateHead, js_lexer.TTemplateMiddle:
			braces = append(braces, true)
			res.checksum += uint64(len(lexer.StringLiteral()))

		case js_lexer.TStringLiteral, js_lexer.TNoSubstitutionTemplateLiteral, js_lexer.TTemplateTail:
			if lexer.Token == t {
				res.checksum += uint64(len(lexer.StringLiteral()))
			}

		case js_lexer.TIdentifier:
			res.checksum += uint64(len(lexer.Identifier.String))

		case js_lexer.TNumericLiteral:
			res.checksum += uint64(lexer.Number)
		}

		res.tokens++
		res.checksum = res.checksum*31 + uint64(t) + uint64(lexer.Range().Len)
		prev = t
		lexer.Next()
	}

	res.end = lexer.Range().End()
	res.ok = true
	return
}

func main() {
	bytes, err := os.ReadFile(os.Args[1])
	if err != nil {
		panic(err)
	}
	source := logger.Source{Contents: string(bytes), PrettyPaths: logger.PrettyPaths{Abs: os.Args[1], Rel: os.Args[1]}}
	if len(os.Args) > 2 && os.Args[2] == "--no-gc" {
		// This is what the esbuild CLI does for a single build
		debug.SetGCPercent(-1)
	}

	var times []time.Duration
	var res result
	for i := 0; i < 30; i++ {
		start := time.Now()
		res = lex(source)
		times = append(times, time.Since(start))
	}
	sort.Slice(times, func(i, j int) bool { return times[i] < times[j] })
	mb := float64(len(bytes)) / (1024 * 1024)
	fmt.Printf("tokens=%d checksum=%d end=%d/%d ok=%t\n", res.tokens, res.checksum, res.end, len(bytes), res.ok)
	fmt.Printf("min=%.2fms median=%.2fms (%.0f MB/s at min)\n", float64(times[0].Microseconds())/1000,
		float64(times[len(times)/2].Microseconds())/1000, mb/times[0].Seconds())
}
