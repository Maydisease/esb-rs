// Usage: tools/bench/go_regexp/run.sh
//
// Generate the inputs once. Both matchers read the same bytes. Compile the
// regexps and warm up their caches before timing a pass over 100,000 inputs.
package main

import (
	"bufio"
	"fmt"
	"math/rand/v2"
	"os"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"
)

const rounds = 31

func corpus(name string, mixed bool) []string {
	rng := rand.New(rand.NewPCG(1, 2))
	choose := func(xs ...string) string { return xs[rng.IntN(len(xs))] }
	inputs := make([]string, 100000)
	for i := range inputs {
		part := choose("lib", "app", "button", "view", "café", "组件", "user", "main")
		bad := mixed && i%10 == 0
		if bad {
			part += []string{"\xff", "\xed\xa0\x80", "\xe2\x82", "\x80"}[(i/10)%4]
		}
		switch name {
		case "runes":
			part = choose("ab界", "é🚲日x", "abcd", "abcde", "kKẞß", "éq😄")
			if bad {
				part = []string{"ab\xe2\x82", "a\xed\xa0\x80", "é\xffx", "🚲\x80日x"}[(i/10)%4]
			}
			inputs[i] = part
		case "mangle":
			inputs[i] = part + strconv.Itoa(i) + choose("", "_", "Props", "Key", "Value_")
		default:
			dir := choose("/app/", "/app/src/", "/app/src/ui/", "/app/node_modules/pkg/dist/", "/other/")
			ext := choose(".js", ".ts", ".tsx", ".jsx", ".css", ".module.css", ".d.ts", ".css.map")
			inputs[i] = dir + part + strconv.Itoa(i) + ext
		}
	}
	// Match the contiguous layout of the borrowed slices in the Rust driver.
	return strings.Split(strings.Join(inputs, "\n"), "\n")
}

func run(re *regexp.Regexp, inputs []string) (matches int, checksum uint64) {
	for _, s := range inputs {
		checksum *= 31
		if re.MatchString(s) {
			matches++
			checksum++
		}
	}
	return
}

func main() {
	file, err := os.Create(os.Args[1])
	if err != nil {
		panic(err)
	}
	out := bufio.NewWriter(file)
	for _, test := range []struct{ name, pattern string }{
		{"plugin", `\.tsx?$`},
		// globstarToEscapedRegexp("/app/**/*.css") in resolver/package_json.go.
		{"sideEffects", `^/app/(?:[^/]*(?:/|$))*[^/]*\.css$`},
		{"mangle", `_$`},
		{"runes", `^.{4}$`},
	} {
		re := regexp.MustCompile(test.pattern)
		for _, kind := range []string{"valid", "mixed"} {
			label := test.name + "/" + kind
			inputs := corpus(test.name, kind == "mixed")
			matches, checksum := run(re, inputs)
			var times []time.Duration
			for range rounds {
				start := time.Now()
				n, hash := run(re, inputs)
				times = append(times, time.Since(start))
				if n != matches || hash != checksum {
					panic("inconsistent match results")
				}
			}
			sort.Slice(times, func(i, j int) bool { return times[i] < times[j] })
			fmt.Printf("%-18s matches=%d checksum=%016x min=%6.2fms median=%6.2fms\n",
				label, matches, checksum, times[0].Seconds()*1000, times[rounds/2].Seconds()*1000)
			// Only the header is UTF-8. The inputs can contain arbitrary bytes except LF.
			fmt.Fprintln(out, label, test.pattern, rounds, len(inputs), matches, checksum)
			for _, input := range inputs {
				fmt.Fprintln(out, input)
			}
		}
	}
	if err := out.Flush(); err != nil {
		panic(err)
	}
	if err := file.Close(); err != nil {
		panic(err)
	}
}
