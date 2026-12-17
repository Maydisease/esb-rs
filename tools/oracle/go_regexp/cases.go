// Cases exercising the parser's non-trivial branch and size boundaries.
package main

import (
	"fmt"
	"regexp"
	"regexp/syntax"
	"sort"
	"strings"
	"unicode"
)

func limits() {
	// The final unmatched ')' lets Go make its complete size check without
	// building a multi-million-state automaton. Just under or exactly at
	// the limit Go says "unexpected )". One above is "expression too large".
	const maxSize = (128 << 20) / (5 * 8)
	const maxRunes = (128 << 20) / 4
	letter, err := syntax.Parse(`\pL`, syntax.Perl)
	if err != nil {
		panic(err)
	}
	for delta := -1; delta <= 1; delta++ {
		size := maxSize + delta
		check("maxSize", strings.Repeat("x{1000}", size/1000)+fmt.Sprintf("x{%d})", size%1000))
		n := maxRunes + delta
		// Literals add one rune per push. The final dot prevents concat
		// and alternate from pushing that literal string a second time.
		check("maxRunes", strings.Repeat(`\pL`, n/len(letter.Rune))+strings.Repeat("x", n%len(letter.Rune))+".)")
	}

	for _, n := range []int{998, 999, 1000, 1001} {
		check("depth", strings.Repeat("(", n)+"a"+strings.Repeat(")", n))
		check("depth", strings.Repeat("(?:", n)+"x"+strings.Repeat(")*", n))
		check("depth", strings.Repeat("(?:", n)+"x"+strings.Repeat(")", n))
		// Mixed greedy and lazy operators cannot all be folded into
		// one repetition. Exercise a deep tree all the way to the engine.
		var nested strings.Builder
		nested.WriteString(strings.Repeat("(?:", n))
		nested.WriteString("x")
		for i := 0; i < n; i++ {
			nested.WriteString([]string{")*", ")+?", ")*?", ")+"}[i%4])
		}
		check("depth", nested.String(), "x", "xx", "y")
	}
	// Each optional concatenation adds two levels of syntax tree depth.
	for _, n := range []int{63, 64, 65, 498, 499, 500, 501} {
		check("depth", strings.Repeat("(?:a", n)+"x"+strings.Repeat(")?", n), strings.Repeat("a", n)+"x")
	}
	// Repeat bounds, nested products, leading zero rejection, parseInt's
	// 1e8 overflow threshold (including the check before another digit).
	for _, n := range []string{"", "-1", "0", "00", "01", "09", "0:", "1", "2", "3", "9", "10", "11", "999", "1000", "1001", "99999999", "100000000", "100000001", "999999990", "1000000000", "1000000010", strings.Repeat("9", 100)} {
		for _, f := range []string{"x{%s}", "x{%s,}", "x{1,%s}", "x{%s,2}", "x{%s", "x{0,%s", "{%s}?", "a*{%s}?"} {
			check("repeat", fmt.Sprintf(f, n))
		}
	}
	for _, f := range []string{"(x{3}){%d}", "(x{%d}){3}", "(?:a|b{%d}){3}", "(?:x{%d,}){3,}", "((x{%d}){0}){1000}"} {
		for _, n := range []int{0, 1, 2, 332, 333, 334, 999, 1000, 1001} {
			check("product", fmt.Sprintf(f, n))
		}
	}
	for _, n := range []int{499, 500, 501} {
		check("product", fmt.Sprintf("(?:x{%d}){2}", n))
		check("product", fmt.Sprintf("(?:x{2}){%d,}", n))
	}
	for _, n := range []int{99, 100, 101} {
		check("product", fmt.Sprintf("(?:(?:x{%d}){2}){5}", n))
	}
	for _, first := range []string{"", "(", "|", "a", "a?", "a*", "a*?", "a+?", "a{1,2}?", "a(?i)", "(a*)", "a*\\Q\\E"} {
		for _, op := range []string{"*", "??", "+", "{0}", "{2,}", "{1,2}?", "{1,0}", "{01}"} {
			check("repeat", first+op+"z")
		}
	}
}

func syntaxCases() {
	// Adjacent, equal and reversed endpoints. Include a class with only
	// the last rune left after negation, plus a hyphen just before EOF.
	for _, p := range []string{"[a-b]", "[a-a]", "[b-a]", "[a-", "[a-b", "[a-b]", "[a-b-c]",
		`[\x00-\x{10fffe}]`, `[^\x00-\x{10fffe}]`, `[^\x01-\x{10fffe}]`,
		`[^\x00-\x{10ffff}]`, `[^\x01-\x{10ffff}]`, `[\x{10ffff}-\x{10ffff}]`,
		`[a-bc-d]`, `[a-bd-e]`, `[a-bb-d]`, `[a-cb-d]`, `[a-zc-e]`} {
		check("syntax", p, "\x00", "\x01", "a", "b", "c", "d", "e", "\U0010fffe", "\U0010ffff")
	}
	for _, p := range []string{
		"(", "(?", "(?P", "(?P<", "(?P<x", "(?<", "(?<x", "(?<x>", "(?<x>)", "(?P<1>a)", "(?<1_2>a)", "(?<x>x)(?P<x>y)",
		"(?P<𐐀>abc)", "(?<x-y>x)", "(?P< >)", "(?P<:a>)", "(?P<" + strings.Repeat("n", 33) + ">abc)", "(?'name'expr)",
		"(?=a)", "(?!a)", "(?<=a)", "(?<!a)", "(?>a)", "(?#comment)", "(?P=name)", "(?🐈)", "(?i𐐀x)",
		"(?)", "(?:)", "(?-)", "(?-:)", "(?ii)", "(?i--m)", "(?i-)", "(?i-:x)", "(?i-i:a)", "(?--)", "(?m-i",
		"(?U)a*?", "(?U-mis:a??)", "(?i)(a(?-i)b)c", "(?misU)(?-misU:.)", "(?mi-s:.(?s:.))",
		"[", "[]", "[^", "[^]", "[]]", "[^]]", "[--]", "[---]", "[-a-b-]", "[a-]", "[x-", "[z-x", "[a-\\w]", "[a-\\]",
		"[[:x:]]", "[[:^x:]]", "[[:]]", "[[::]]", "[[:", "[[:a]", "[[:digit:]", "[[:^Digit:]]", "[abc&&def]", "[a--z]",
		"[\\p]", "[\\p{]", "[\\p{}]", "[\\p{^}]", "[\\P{Han}a]", "[^\\P{Han}]", "[abc\\", "a[\\b]q", "\\",
		`\p`, `\P`, `\p{`, `\p{}`, `\p{^_}`, `\p{^^Han}`, `\p{Han }`, `\p{_a-n y}`, `\p{---}`, `\p{__}`,
		`\p{UppER-caSe_ LeTTeR}`, `\p{XID_Start}`, `\p{Script=Han}`, `\p{Δ}`, `\p😀`, `\Pa`, `\p!`,
		`\Q`, `\Q.)*`, `\Q\Qabc\E`, `\Q\\E*\Q.\E`, `\Qab\E+\Qc`, `\Ea`, `\x{`, `\x{}`, `\x{0x41}`, `\x{000000000000000a}`,
		`\x{10fffF}`, `\x{110000a}`, `\x{123456789}`, `\x{🌎}`, `\xA`, `\x0🌎`, `\xéz`, `\xé`,
		`\08`, `\10`, `\17`, `\18`, `\77`, `\777`, `\7777`, `\400`, `\377`, `\0000`, `\888`, `\1x`, `\7/`,
		`a|a|a`, `\n|.`, `.|\n`, `.|\v`, `.|\f`, `.|[\x00-\n]`, `.|[\n-\r]`, `.|[\v-\r]`,
		`(?:a|b|)(?:c|d|)`, `ab|ac|ad|a|a|ef|eg`, `[ab]c|[ab]d|xz|x`, `[ab]{2}x|[ab]{2}y`,
		`[ab]{1,2}x|[ab]{1,2}y`, `a{2}x|a{2}?y`, `a(?i:b)c|a(?i:b)d`, `(a)bc|(a)bd`, `[Aa]|a|A`,
		`[\x{d7ff}-\x{e000}]`, `[^\x{d7ff}-\x{e000}]`, `[\x{d800}-\x{dfff}]`, `[^\x{d800}-\x{dfff}]`,
	} {
		check("syntax", p)
	}
	// Every ASCII code point as a literal, ordinary escape, escape in
	// a class, second hex digit, and second octal digit.
	for r := rune(0); r <= 128; r++ {
		for _, p := range []string{`\` + string(r), `[\` + string(r) + "]", `\x0` + string(r) + "!", `\1` + string(r) + "0!", `\x{` + string(r) + "}"} {
			check("escape", p, string(r))
		}
	}
	// Go's [:space:] includes vertical tab while \s does not.
	var ascii []string
	for r := rune(0); r <= 128; r++ {
		ascii = append(ascii, string(r))
	}
	for _, group := range strings.Fields("alnum alpha ascii blank cntrl digit graph lower print punct space upper word xdigit") {
		for _, n := range []string{"", "^"} {
			for _, flags := range []string{"", "(?i)"} {
				check("posix", flags+"[ [:"+n+group+":]]", ascii...)
				check("posix", flags+"[[:"+n+group+":]]", ascii...)
			}
		}
	}
	for _, g := range []string{`\d`, `\s`, `\w`, `\W`, `\S`, `\D`} {
		for _, p := range []string{g, "(?i)" + g, "[^" + g + "]", "(?i)[^" + g + "]"} {
			check("perl", p, ascii...)
		}
	}
}

func unicodeCases() {
	names := []string{"Ascii", "Assigned", "Any", "Todhri", "Garay", "Unsupported"}
	for n := range unicode.Scripts {
		names = append(names, n)
	}
	for n := range unicode.Categories {
		names = append(names, n)
	}
	for n := range unicode.CategoryAliases {
		names = append(names, n)
	}
	sort.Strings(names)
	// Include code points that first appeared in Unicode 15.1 and 16.0.
	inputs := []string{"\U0002ebf0", "\U000105c0", "\U00010d40", "\u1c89", "\u1c8a", "\u2ffc", "\u0378", "\U00011f02"}
	for _, n := range names {
		for _, f := range []string{`\p{%s}`, `(?i)\P{%s}`, `[\P{^%s}]`} {
			pattern := fmt.Sprintf(f, n)
			probes := inputs
			// Check both ends of each Go category and script range, plus
			// the code points immediately on either side. Repeat after
			// folding and complementing (but not for duplicate aliases).
			_, alias := unicode.CategoryAliases[n]
			if !alias && f[0] != '[' {
				if re, err := syntax.Parse(pattern, syntax.Perl); err == nil && re.Op == syntax.OpCharClass {
					prev := rune(-1)
					for i := 0; i < len(re.Rune); i += 2 {
						lo, hi := re.Rune[i], re.Rune[i+1]
						for _, r := range []rune{lo - 1, lo, hi, hi + 1} {
							if r > prev && r <= unicode.MaxRune {
								probes = append(probes, string(r))
								prev = r
							}
						}
					}
				}
			}
			check("unicode", pattern, probes...)
		}
	}
	// Test every non-trivial SimpleFold orbit in literal strings.
	var before, after []rune
	for r := rune(0); r <= unicode.MaxRune; r++ {
		if fold := unicode.SimpleFold(r); fold != r {
			before = append(before, r)
			after = append(after, fold)
		}
		if len(before) == 64 || r == unicode.MaxRune && len(before) > 0 {
			check("fold", "(?i)^"+regexp.QuoteMeta(string(before))+"$", string(after))
			before, after = before[:0], after[:0]
		}
	}
	// RuneSelf, minFold, surrogate holes, RuneError, maxFold, MaxRune.
	for _, r := range []rune{0, 1, 0x40, 0x41, 0x42, 0x7f, 0x80, 0x81, 0x7ff, 0x800, 0x801, 0xd7ff, 0xd800, 0xd801, 0xdffe, 0xdfff, 0xe000, 0xe001, 0xfffc, 0xfffd, 0xfffe, 0xffff, 0x10000, 0x10001, 0x1e942, 0x1e943, 0x1e944, 0x10fffe, 0x10ffff, 0x110000} {
		for _, f := range []string{`\x{%x}`, `(?i)\x{%x}`, `[^\x{%x}]`, `(?i)[\x00-\x{%x}]`, `(?i)[\x{%x}-\x{10FFFF}]`} {
			check("rune", fmt.Sprintf(f, r), string(r-1), string(r), string(r+1), string(unicode.SimpleFold(r)))
		}
	}
}
