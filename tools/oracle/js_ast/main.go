// Writes golden data for the Rust port of "internal/js_ast" by running the
// real Go implementation on generated inputs. See the logger oracle for the
// format.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"math"
	"os"
	"strings"

	"github.com/evanw/esbuild/internal/js_ast"
	"github.com/evanw/esbuild/internal/logger"
)

type rng struct{ state uint64 }

func (r *rng) next() uint64 {
	r.state ^= r.state << 13
	r.state ^= r.state >> 7
	r.state ^= r.state << 17
	return r.state
}

func main() {
	out := bufio.NewWriter(os.Stdout)
	defer out.Flush()
	r := &rng{state: 0xA54FF53A5F1D36F1}

	// Which numbers are inlined as constants
	// Note: 2^63 is left out because the Go code gives a different answer for it on arm64 and on x86
	floats := []float64{0, math.Copysign(0, -1), 1, -1, 0.5, 1.5, 123456.5, 1234567.5, 0.1234567, 0.123456, 1e21, 1e-7, 1e300, -1e300, 1.5e300,
		math.Inf(1), math.Inf(-1), math.NaN(), 9007199254740993, -9223372036854775808, 9223372036854774784, 1e19, 4294967296.5, 3.14159, 3.141592,
		0.000001, 0.0000012, 1e-10, 12345.67, 1234.567, 99999.99, 100000.5}
	for i := 0; i < 3000; i++ {
		bits := r.next()
		switch i % 3 {
		case 0:
			floats = append(floats, math.Float64frombits(bits))
		case 1:
			floats = append(floats, float64(bits%100000000)/float64(uint64(1)<<(bits>>32%20)))
		default:
			floats = append(floats, float64(bits%1000)*math.Pow(10, float64(int(bits>>20%30)-15)))
		}
	}
	for _, f := range floats {
		value := js_ast.ExprToConstValue(js_ast.Expr{Data: &js_ast.ENumber{Value: f}})
		fmt.Fprintf(out, "number\t%016x\t%d\n", math.Float64bits(f), value.Kind)
	}

	// Names that are made from paths
	pieces := []string{"/", "/", "\\", ".", "..", "index", "index.js", "foo", "Bar", "1", "23", "-", "_", " ", "$", "é", "世界", "🍕", ".min", ".js", "a.b.c",
		"node_modules", "C:", "@scope", "<stdin>", ""}
	for i := 0; i < 4000; i++ {
		var sb strings.Builder
		for j, n := 0, int(r.next()%7); j < n; j++ {
			sb.WriteString(pieces[r.next()%uint64(len(pieces))])
		}
		path := sb.String()
		fmt.Fprintf(out, "name\t%s\t%s\t%s\n", hex.EncodeToString([]byte(path)), js_ast.GenerateNonUniqueNameFromPath(path), js_ast.EnsureValidIdentifier(path))
	}

	// Everything else is a constant in a list, which is compared by number
	fmt.Fprintf(out, "enums\t%d\t%d\t%d\t%d\t%d\t%d\t%d\n", js_ast.ScopeClassStaticInit, js_ast.ImplicitStrictModeJSXAutomaticRuntime,
		js_ast.ExportsESMWithDynamicFallback, js_ast.ModuleESM_PackageJSON, js_ast.ConstValueString, js_ast.PropertyClassStaticBlock, js_ast.LocalAwaitUsing)
	_ = logger.Loc{}

	helperCases(out, r)
}
