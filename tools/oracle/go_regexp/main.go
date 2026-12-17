// Run tools/run_oracle.sh go_regexp with Go 1.26.1.
//
// The first row lists common inputs. Each remaining row is a source tag,
// pattern, Go result (!error or +one bit per input), and optional extra
// inputs. Byte strings are hex ('-' for empty). A decimal count before
// '*' repeats the following bytes. A comma joins the pieces. An '@' in a
// large diagnostic stands for the complete pattern. Separate "dump" rows
// contain hex pattern and syntax tree pairs for the in-crate parser test.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"os"
	"regexp"
	"regexp/syntax"
	"strings"
	"unicode"
	"unicode/utf8"
)

var out = bufio.NewWriter(os.Stdout)

func h(s string) string { return hex.EncodeToString([]byte(s)) }

// Compact long homogeneous prefixes in limit cases and adversarial inputs.
func encoded(s string) string {
	if s == "" {
		return "-"
	}
	if len(s) > 128 {
		for width := 1; width <= 16; width++ {
			n := 1
			for (n+1)*width <= len(s) && s[n*width:(n+1)*width] == s[:width] {
				n++
			}
			if n*width > 128 {
				run := fmt.Sprintf("%d*%s", n, h(s[:width]))
				if n*width == len(s) {
					return run
				}
				return run + "," + encoded(s[n*width:])
			}
		}
	}
	return h(s)
}

var common = []string{
	"", "a", "b", "s", "S", "k", "K", "A", "Z", "0", "9", "_", "/", "-",
	" ", "\n", "\r", "\r\n", "\v", "\t", "\f", "\x00", "\x7f", "ab", "aa", "abc", "abcd", "a\n", "\na", "a\nb",
	"ſ", "K", "Σ", "σ", "ς", "中", "ä", "😀", "\u00a0", "١", "９", "é_a", "a中", "\U0010ffff",
	"\ufffd", "\xff", "\x80", "\xed\xa0\x80", "\xf0\x9f\x92", "\xc0\xaf", "\xe2\x82", "a\xffb", "\x80中\xff",
	"src/main.ts", "src/main.tsx", "src/main.tsx\n", "app.css", "a_", "_private", "index.js", "node_modules/pkg/file.js",
}

// Generate matching candidates by walking the pattern's own syntax tree.
// Try different alternatives, lengths, ends of ranges and case folds.
// Assertions may rule out a candidate. Always ask regexp for the verdict.
func candidate(re *syntax.Regexp, variant int) string {
	switch re.Op {
	case syntax.OpLiteral:
		if variant != 0 && re.Flags&syntax.FoldCase != 0 {
			return strings.Map(unicode.SimpleFold, string(re.Rune))
		}
		return string(re.Rune)
	case syntax.OpCharClass:
		if len(re.Rune) > 0 {
			return string(re.Rune[[]int{0, len(re.Rune) - 1, len(re.Rune) / 2}[variant]])
		}
	case syntax.OpAnyChar, syntax.OpAnyCharNotNL:
		return []string{"x", "🌎", "\n"}[variant]
	case syntax.OpCapture:
		return candidate(re.Sub[0], variant)
	case syntax.OpStar, syntax.OpQuest, syntax.OpPlus, syntax.OpRepeat:
		n := 1
		if re.Op == syntax.OpRepeat {
			n = re.Min
			if variant != 0 && re.Max != re.Min {
				n++
			}
		} else if variant == 0 && re.Op != syntax.OpPlus {
			n = 0
		} else if variant == 2 && re.Op != syntax.OpQuest {
			n = 2
		}
		if n > 0 {
			sub := candidate(re.Sub[0], variant)
			if len(sub)*n <= 4096 {
				return strings.Repeat(sub, n)
			}
		}
	case syntax.OpConcat:
		var b strings.Builder
		for _, sub := range re.Sub {
			b.WriteString(candidate(sub, variant))
		}
		return b.String()
	case syntax.OpAlternate:
		return candidate(re.Sub[variant%len(re.Sub)], variant)
	}
	return ""
}

func check(tag, pattern string, extra ...string) {
	if !utf8.ValidString(pattern) {
		panic("compile takes &str")
	}
	fmt.Fprintf(out, "%s\t%s\t", tag, encoded(pattern))
	re, err := regexp.Compile(pattern)
	if err != nil {
		msg := err.Error()
		if len(pattern) > 128 && strings.HasSuffix(msg, pattern+"`") {
			fmt.Fprintln(out, "!"+h(strings.TrimSuffix(msg, pattern+"`"))+"@60")
		} else {
			fmt.Fprintln(out, "!"+h(msg))
		}
		return
	}
	if re.String() != pattern {
		panic("Regexp.String changed the pattern")
	}

	if len(pattern) <= 256 {
		tree, err := syntax.Parse(pattern, syntax.Perl)
		if err != nil {
			panic(err)
		}
		for i := 0; i < 3; i++ {
			s := candidate(tree, i)
			if len(s) > 0 && len(s) <= 4096 {
				extra = append(extra, s)
				if i == 0 {
					extra = append(extra, s[:len(s)-1], "!"+s+"!")
				}
			}
		}
	}
	out.WriteByte('+')
	for _, inputs := range [][]string{common, extra} {
		for _, text := range inputs {
			if re.MatchString(text) {
				out.WriteByte('1')
			} else {
				out.WriteByte('0')
			}
		}
	}
	for _, s := range extra {
		fmt.Fprintf(out, "\t%s", encoded(s))
	}
	out.WriteByte('\n')
}

func main() {
	defer out.Flush()
	fmt.Fprint(out, "inputs")
	for _, s := range common {
		fmt.Fprintf(out, "\t%s", encoded(s))
	}
	fmt.Fprintln(out)
	stdlib()
	limits()
	syntaxCases()
	unicodeCases()
	esbuild()
	adversarial()
	runeBoundaries()
	combinations()
}
