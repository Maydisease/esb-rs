package main

import (
	"strings"
)

func esbuild() {
	// scripts/plugin-tests.js, scripts/js-api-tests.js and plugin and
	// property mangling examples in CHANGELOG-2020..2024.md.
	for _, pattern := range []string{
		`.*`, `^.*$`, `\.tsx?$`, `(?i)\.c(pp|xx)?$`, `\.custom$`, `^test$`, `^fib\((\d+)\)$`,
		`^http:\/\/`, `^plugin:`, `^virtual$`, `\.wasm$`, `^react$`, `^env$`, `^example$`,
		`_$`, `_`, `.`, `^__.*__$`, `x(?=y)`, `x(?!y)`, `x(?<=y)`, `x(?<!y)`, `(x)\1`,
		// pkg/api/api_impl.go:versionRegex.
		`^([0-9]+)(?:\.([0-9]+))?(?:\.([0-9]+))?(-[A-Za-z0-9]+(?:\.[A-Za-z0-9]+)*)?$`,
		// internal/resolver/testExpectations.json:ignorePatternData.
		`^not-a-workspace(/|$)`,
	} {
		check("esbuild", pattern, "in.CpP", "example.CXX", "fib(34)", "http://example.test", "foo_", "__proto__", "virtual",
			"1.2.3-alpha.4", "1.2.3-", "not-a-workspace", "not-a-workspace/src/a.js", "not-a-workspace2")
	}

	// Exact patterns produced by resolver.go ResolveGlob and package_json.go
	// globstarToEscapedRegexp. Globstars match zero or more path segments,
	// consuming the slash on their right. A slashless "*.css" in sideEffects
	// is prefixed with "**/" (bundler_dce_test.go).
	for _, p := range []string{
		`^\./[^/]*\.js$`, `^\./src/(?:[^/]*(?:/|$))*[^/]*\.tsx$`, `^\.\./assets/(?:[^/]*(?:/|$))*[^/]*\.png$`,
		`^\./data/[^/]*-part-[^/]*\.json$`, `^\./\[\+\]/(?:[^/]*(?:/|$))*[^/]*$`, `^\.\\src\\[^/]*\.tsx$`,
		`^/app/node_modules/pkg/(?:[^/]*(?:/|$))*[^/]*\.css$`, `^/app/node_modules/pkg/assets/[^/]*\.css$`,
		`^/app/node_modules/pkg/src/(?:[^/]*(?:/|$))*file.\.js$`, `^/app/node_modules/pkg/(?:[^/]*(?:/|$))*$`,
	} {
		check("glob", p, "./a.js", "./a/b.js", "./src/a.tsx", "./src/a/b.tsx", "./src/.tsx", "../assets/images/🍀.png",
			"./data/foo-part-01.json", "./[+]/nested/a", `.\src\file.tsx`, "/app/node_modules/pkg/a.css",
			"/app/node_modules/pkg/assets/file.css", "/app/node_modules/pkg/assets/a/b.css",
			"/app/node_modules/pkg/src/file0.js", "/app/node_modules/pkg/src/dir/file中.js", "/app/node_modules/pkg/src/file\n.js")
	}
}

func adversarial() {
	// Ambiguous alternatives and nullable loops would be expensive for a
	// backtracking engine. Include both long successes and late failures.
	a := strings.Repeat("a", 100000)
	for _, p := range []string{
		`^(a+)+$`, `^(a|aa)*b$`, `^((a*)*)*b$`, `(a?)*aab$`, `(?:a|a?)+b\z`,
		`(?:a?){30}a{30}`, `^(?:a|aa|aaa|aaaa|aaaaa)*z$`, `\ba+\b`, `(?m)^b$`,
		`^(.*a){5}b$`, `^([^/]*/?)*\.tsx?$`, `(?i)^a+K$`, `^\x{fffd}+$`,
	} {
		check("long", p, a, a+"b", a+"!", a+"k", a+".tsx", a+"\nb", strings.Repeat("\xff", 100000))
	}
	// regexp/all_test.go TestSwitchBacktrack.
	check("long", "a|b", strings.Repeat("\x00", 256*1024+1), "\x00")
	// Decode every invalid leading byte, trailing byte, truncated sequence
	// and adjacent valid prefix as Go utf8.DecodeRuneInString would.
	var inputs []string
	for i := 0; i < 256; i++ {
		b := string([]byte{byte(i)})
		inputs = append(inputs, b, b+"\x80", b+"\x80\x80", b+"\x80\x80\x80", "a"+b+"z")
	}
	for _, s := range []string{"\xc2\x80", "\xdf\xbf", "\xe0\xa0\x80", "\xed\x9f\xbf", "\xed\xa0\x80", "\xf0\x90\x80\x80", "\xf4\x8f\xbf\xbf", "\xf4\x90\x80\x80"} {
		for i := 0; i <= len(s); i++ {
			inputs = append(inputs, s[:i], s[:i]+"a"+s[i:], s[:i]+s)
		}
	}
	for _, p := range []string{`^.$`, `^..$`, `^...$`, `^....$`, `^\x{fffd}$`, `^\x{fffd}{2}$`, `^\x{fffd}{3}$`, `^\x{fffd}{4}$`,
		`\x{fffd}`, `^[^\x{fffd}]+$`, `\b`, `\B`, `^a.z$`, `^a\x{fffd}z$`, `^\b.*\b$`, `^[\x{80}-\x{10ffff}]$`} {
		check("bytes", p, inputs...)
	}
}

func combinations() {
	// A private fixed PRNG keeps the corpus identical across Go versions.
	state := uint32(0x4fefbb32)
	next := func(n int) int {
		state ^= state << 13
		state ^= state >> 17
		state ^= state << 5
		return int(state % uint32(n))
	}
	pick := func(items ...string) string { return items[next(len(items))] }
	atom := func() string {
		return pick("a", "xyz", "K", "K", "σ", "中", "😀", ".", `\x{fffd}`, `\w`, `\d`, `\s`, `\W`, `\D`, `\p{Han}`, `\p{Greek}`,
			`[a-c]`, `[[:^digit:]]`, `[^A-Z]`, `[Aa]`, `[a-z\d_]`, `\Q.*\E`, `\777`, `\x41`, `(?-i:Ab)`, `\b`, `\B`, `(?:a|aa)`, `(a*)`, `[\x00-\xff]`)
	}
	repeat := func() string {
		return pick("", "", "", "*", "?", "+", "??", "*?", "+?", "{2}", "{1,3}", "{0,}", "{1,2}?", "{0}")
	}
	seen := map[string]bool{}
	for len(seen) < 4600 {
		a, b, c := atom(), atom(), atom()
		flags := pick("", "(?i)", "(?s)", "(?m)", "(?U)", "(?is-m)", "(?mi-sU)")
		p := pick(a+repeat()+b+c, "(?:"+a+"|"+b+")"+repeat()+c, a+b+"|"+a+c, a+"|"+b+"|"+c,
			"(?P<g>"+a+repeat()+")"+b+repeat(), "(?i:"+a+")(?-i:"+b+")"+c, "(?:"+a+repeat()+b+repeat()+")"+repeat())
		p = flags + pick("", "^", `\A`) + p + pick("", "$", `\z`)
		if next(5) == 0 {
			p += pick("[", "(", ")", `\`, `\x0G`, `(?P<a-b>`, "{2,1}", "{1001}", "(?=x)", "[z-a]", "++", `\p{Bad}`)
		}
		if seen[p] {
			continue
		}
		seen[p] = true
		check("mixed", p, pick("a", "𐐀", "_", "0", "\xff")+pick("\r\n", "k", "é", "xyz", "\x80"))
	}
}

// A nullable word assertion must only match between runes. Unanchored
// searches must not match a spurious \B inside a multibyte character.
// Two adjacent pluses require two whole runes even if one byte suffices
// to decide membership in their shared character class.
func runeBoundaries() {
	inputs := []string{"a☃b", "a�b", "a\xffb", "a\xf0\x9fb", "aéb", "a🌍b", "a/b", "☃", "�", "🌍",
		"a☃/b", "a☃☃b", "a☃/☃b", "é/ø", "☃/", "/☃", "\xff/", "\x80\x80", "a\x80b", "a\u0080b", "\u0080", "\u0081"}
	for _, pattern := range []string{
		`\B|☃`, `\B|\x{fffd}`, `(?:\B|.)`, `\B|x`, `\B|[a-z]x`, `\B|☃x`, `\B|é`, `\B|éx`,
		`\B|(?:☃\B)`, `\B|(?:\B☃)`, `\B|\b☃\b`, `^\B.$`, `^a.*\B.*b$`, `^a.*\b.*b$`,
		`^[^/]+[^/]+$`, `^[^/]*[^/]*$`, `^[^/]*\B[^/]*$`, `^a[^/]+\B[^/]+b$`,
		`^[^/]{2}$`, `^[^/]{1,}[^/]{1,}$`, `^[^/]*[^/]+$`, `^..$`, `^.*.$`,
		`^[\x{7f}-\x{10ffff}]*$`, `^[\x{80}-\x{10ffff}]*$`, `^[\x{81}-\x{10ffff}]*$`,
		`^[\x{80}-\x{10fffe}]*$`, `^[\x00-\x7f]*$`, `^[\x00-\x{80}]*$`, `^[\x00-\x{81}]*$`,
	} {
		check("bytes", pattern, inputs...)
	}
}
