package js_parser

import (
	"bufio"
	"fmt"
	"regexp"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/config"
	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/js_lexer"
	"github.com/evanw/esbuild/internal/logger"
	"github.com/evanw/esbuild/internal/test"
)

func oracleLiteralStream(log logger.Log, source logger.Source, flags int, result *strings.Builder) {
	defer func() {
		if r := recover(); r != nil {
			if _, ok := r.(js_lexer.LexerPanic); !ok {
				panic(r)
			}
			result.WriteString("error")
		}
	}()
	cfg := config.Options{}
	if flags&1 != 0 {
		cfg.MangleProps = regexp.MustCompile(".*")
	}
	if flags&2 != 0 {
		cfg.MangleProps = regexp.MustCompile("_$")
	}
	if flags&4 != 0 {
		cfg.ReserveProps = regexp.MustCompile("^keep")
	}
	if flags&8 != 0 {
		cfg.UnsupportedJSFeatures = compat.Bigint
	}
	opts := OptionsFromConfig(&cfg)
	p := newParser(log, source, js_lexer.NewLexer(log, source, opts.ts), &opts)
	if flags>>4 != 0 {
		p.lexer.LegacyOctalLoc.Start = p.lexer.Loc().Start + int32(flags>>4) - 2
	}
	for p.lexer.Token != js_lexer.TEndOfFile {
		var x js_ast.Expr
		switch p.lexer.Token {
		case js_lexer.TStringLiteral, js_lexer.TNoSubstitutionTemplateLiteral:
			x = p.parseStringLiteral()
		case js_lexer.TBigIntegerLiteral:
			x = p.parseBigIntOrStringIfUnsupported()
			fmt.Fprintf(result, "@%d.%d", p.lexer.Token, p.lexer.Loc().Start)
			p.lexer.Next()
		default:
			p.lexer.Unexpected()
		}
		fmt.Fprintf(result, "%d:", x.Loc.Start)
		switch e := x.Data.(type) {
		case *js_ast.EString:
			fmt.Fprintf(result, "s%d.%t.%t.", e.LegacyOctalLoc.Start, e.PreferTemplate, e.HasPropertyKeyComment)
			oracleUTF16(result, e.Value)
		case *js_ast.EBigInt:
			fmt.Fprintf(result, "b%s", e.Value)
		case *js_ast.ENameOfSymbol:
			name := p.loadNameFromRef(e.Ref)
			fmt.Fprintf(result, "k%d.%d.%t.%x", e.Ref.SourceIndex, e.Ref.InnerIndex, e.HasPropertyKeyComment, name)
			for _, dead := range []bool{true, false, true, false} {
				p.isControlFlowDead = dead
				r := p.symbolForMangledProp(name)
				s := p.symbols[r.InnerIndex]
				fmt.Fprintf(result, "=%d.%d.%d.%d.%x", r.SourceIndex, r.InnerIndex, s.Kind, s.UseCountEstimate, s.OriginalName)
			}
		default:
			panic("unexpected literal")
		}
		result.WriteByte(';')
	}
	var names []string
	for name := range p.reservedProps {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		fmt.Fprintf(result, "r%x.%t", name, p.reservedProps[name])
	}
}

func oracleLiterals(out *bufio.Writer) {
	emit := func(flags int, text string) {
		source := test.SourceForTest(text)
		log := logger.NewDeferLog(logger.DeferLogAll, nil)
		var result strings.Builder
		oracleLiteralStream(log, source, flags, &result)
		oracleEmit(out, "literals", fmt.Sprint(flags), source, result.String(), log)
	}
	for _, text := range []string{
		"", "''", " \"\"", "`x`", "`a\r\nb`", "`a${x}`", "'x' 'y' `z`", "'π 🕊'", "'\xff'", "'\xed\xa0\x80'",
		"'\\ud800'", "'\\udfff'", "'\\ud800\\udf00'", "'\\u{110000}'", "'\\u'", "'\\xG0'", "'\\0'", "'\\00'", "'\\377'", "'\\400'", "'\\8'", "'\\9'", "'\\007' 'next'", "`\\1`", "'x' /*", "/*", "'x' #", "'unterminated",
	} {
		emit(0, text)
	}
	for _, flags := range []int{16, 32, 48} {
		emit(flags, "  'x'")
	}
	for _, flags := range []int{0, 1, 2, 4, 5, 6} {
		for _, text := range []string{
			"'x_'", "/* @__KEY__ */'x_'", "/* #__KEY__ */`x_`", "/* @__KEY__ */ 'keep_'", "/* @__KEY__ */'keep'", "/* @__KEY__ */''",
			"/* @__KEY__ */'__proto__'", "/* @__KEY__ */'constructor'", "/* @__KEY__ */'prototype'", "/* @__KEY__ */'prototype_'",
			"/* @__KEY__ */'x_' /* @__KEY__ */ 'π_' /* @__KEY__ */'x_'", "/* @__KEY__ */'\\u0078_'", "/* @__KEY__ */'\\12_'", "/* @__KEY__ */'a_' /*", "/* @__KEY__ */'\\u{}'",

			// Names with lone surrogates, which Go keeps as bytes that aren't UTF-8
			"/* @__KEY__ */'\\ud800_'", "/* @__KEY__ */'\\udfff_'", "/* @__KEY__ */'_\\ud800\\ud800_'", "/* @__KEY__ */'\\ud83d_' /* @__KEY__ */'\\ude00_'",
			"/* @__KEY__ */'\\ud800' /* @__KEY__ */'\\ud800'", "/* @__KEY__ */'a\\udc00b_' /* @__KEY__ */'a\\ufffdb_'",
		} {
			emit(flags, text)
		}
	}
	for _, flags := range []int{0, 8} {
		for _, text := range []string{"0n", "1n", "9n", "10n", "1000n", "1_2_3n", "0xF_Fn", "0Xabn", "0o007n", "0O77n", "0b1_0n", "0B11n", "000n", "08n", "0xn", "1_n", "1n 2n 3n", "1n/*", "1234567890123456789012345678901234567890n"} {
			emit(flags, text)
		}
		for _, prefix := range []string{"0x", "0o", "0b"} {
			digit := map[string]string{"0x": "f", "0o": "7", "0b": "1"}[prefix]
			group := map[string]int{"0x": 7, "0o": 9, "0b": 29}[prefix]
			for _, n := range []int{1, group - 1, group, group + 1, 2*group - 1, 2 * group, 2*group + 1, 127, 128, 129, 1024} {
				emit(flags, prefix+strings.Repeat(digit, n)+"n")
			}
			emit(flags, prefix+"000000n")
		}
	}
	for _, n := range []uint64{1, 9, 10, 100000000, 1000000000, 1000000000000000000, 1 << 29, 1 << 32, 1 << 63} {
		for _, x := range []uint64{n - 1, n, n + 1} {
			emit(8, fmt.Sprintf("0x%xn 0o%on 0b%bn", x, x, x))
		}
	}
}
