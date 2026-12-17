// Writes golden data for the Rust port of "internal/compat" (and the part of
// "internal/css_ast" that it depends on) by running the real Go
// implementation on generated inputs. See the logger oracle for the format.
package main

import (
	"bufio"
	"fmt"
	"os"
	"sort"
	"strings"

	"github.com/evanw/esbuild/internal/ast"
	"github.com/evanw/esbuild/internal/compat"
	"github.com/evanw/esbuild/internal/css_ast"
)

type rng struct{ state uint64 }

func (r *rng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func (r *rng) intn(n int) int { return int(r.next() % uint64(n)) }

var out = bufio.NewWriter(os.Stdout)

func emit(fields ...string) {
	out.WriteString(strings.Join(fields, "\t"))
	out.WriteByte('\n')
}

func semverFields(v compat.Semver) string {
	parts := make([]string, len(v.Parts))
	for i, part := range v.Parts {
		parts[i] = fmt.Sprint(part)
	}
	return strings.Join(parts, ".") + "|" + v.PreRelease
}

func randomSemver(r *rng) compat.Semver {
	var v compat.Semver
	for i, n := 0, r.intn(4); i < n; i++ {
		v.Parts = append(v.Parts, []int{0, 1, 2, 10, 11}[r.intn(5)])
	}
	if r.intn(3) == 0 {
		v.PreRelease = []string{"-alpha", "-alpha.1", "-alpha.01", "-beta", "-1", "-1.2", "-alpha.beta", "-rc.10", "-rc.9", "-", "-x.", "-99999999999999999999"}[r.intn(12)]
	}
	return v
}

func main() {
	defer out.Flush()
	r := &rng{state: 0xA0761D6478BD642F}

	// Every known engine version boundary is interesting, so sample versions densely
	engines := []compat.Engine{compat.Chrome, compat.Deno, compat.Edge, compat.ES, compat.Firefox, compat.Hermes, compat.IE,
		compat.IOS, compat.Node, compat.Opera, compat.Rhino, compat.Safari}
	for _, engine := range engines {
		emit("engine", fmt.Sprint(int(engine)), engine.String(), fmt.Sprint(engine.IsBrowser()))
	}

	for i := 0; i < 4000; i++ {
		constraints := map[compat.Engine]compat.Semver{}
		var keys []string
		for j, n := 0, r.intn(4); j < n; j++ {
			engine := engines[r.intn(len(engines))]
			var version compat.Semver
			switch {
			case engine == compat.ES:
				version.Parts = []int{2015 + r.intn(12)}
				if r.intn(8) == 0 {
					version.Parts = []int{5}
				}
			case r.intn(4) == 0:
				version.Parts = []int{r.intn(4), r.intn(12), r.intn(20)}
			default:
				version.Parts = []int{r.intn(150)}
				if r.intn(2) == 0 {
					version.Parts = append(version.Parts, r.intn(25))
					if r.intn(2) == 0 {
						version.Parts = append(version.Parts, r.intn(3))
					}
				}
			}
			if r.intn(10) == 0 {
				version.PreRelease = "-beta"
			}
			constraints[engine] = version
		}
		for engine, version := range constraints {
			keys = append(keys, fmt.Sprintf("%d=%s", int(engine), semverFields(version)))
		}
		sort.Strings(keys)

		prefixes := compat.CSSPrefixData(constraints)
		var prefixKeys []string
		for property, prefix := range prefixes {
			prefixKeys = append(prefixKeys, fmt.Sprintf("%05d=%d", int(property), int(prefix)))
		}
		sort.Strings(prefixKeys)

		emit("unsupported", strings.Join(keys, ","), fmt.Sprint(uint64(compat.UnsupportedJSFeatures(constraints))),
			fmt.Sprint(uint16(compat.UnsupportedCSSFeatures(constraints))), strings.Join(prefixKeys, ","))
	}

	var jsNames []string
	for name := range compat.StringToJSFeature {
		jsNames = append(jsNames, name)
	}
	sort.Strings(jsNames)
	for _, name := range jsNames {
		emit("jsfeature", name, fmt.Sprint(uint64(compat.StringToJSFeature[name])))
	}

	var cssNames []string
	for name := range compat.StringToCSSFeature {
		cssNames = append(cssNames, name)
	}
	sort.Strings(cssNames)
	for _, name := range cssNames {
		emit("cssfeature", name, fmt.Sprint(uint16(compat.StringToCSSFeature[name])))
	}

	emit("prefixes", fmt.Sprint(int(compat.NoPrefix)), fmt.Sprint(int(compat.KhtmlPrefix)), fmt.Sprint(int(compat.MozPrefix)),
		fmt.Sprint(int(compat.MsPrefix)), fmt.Sprint(int(compat.OPrefix)), fmt.Sprint(int(compat.WebkitPrefix)))

	for kind := ast.SymbolUnbound; kind <= ast.SymbolOther; kind++ {
		emit("symbolfeature", fmt.Sprint(int(kind)), fmt.Sprint(uint64(compat.SymbolFeature(kind))))
	}

	for i := 0; i < 3000; i++ {
		a := randomSemver(r)
		b := randomSemver(r)
		features := compat.JSFeature(r.next())
		overrides := compat.JSFeature(r.next())
		mask := compat.JSFeature(r.next())
		emit("semver", semverFields(a), semverFields(b), a.String(), fmt.Sprint(compat.CompareSemver(a, b)),
			fmt.Sprint(uint64(features)), fmt.Sprint(uint64(overrides)), fmt.Sprint(uint64(mask)),
			fmt.Sprint(uint64(features.ApplyOverrides(overrides, mask))),
			fmt.Sprint(uint16(compat.CSSFeature(features).ApplyOverrides(compat.CSSFeature(overrides), compat.CSSFeature(mask)))))
	}

	var declarations []string
	for name := range css_ast.KnownDeclarations {
		declarations = append(declarations, name)
	}
	sort.Strings(declarations)
	for _, name := range declarations {
		emit("declaration", name, fmt.Sprint(int(css_ast.KnownDeclarations[name])))
	}

	// Note: Typos that are one character away from more than one property are
	// left out because which one Go suggests is random
	for _, typo := range []string{"backgroud", "bakground", "colr", "widht", "heigth", "z-indx", "marginn", "--colr", "nope",
		"border-radus", "font-wieght", "text-algin", "disply", "postion", "x", ""} {
		corrected, ok := css_ast.MaybeCorrectDeclarationTypo(typo)
		emit("typo", typo, fmt.Sprint(ok), corrected)
	}
}
