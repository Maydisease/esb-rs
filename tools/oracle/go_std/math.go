package main

import (
	"bufio"
	"fmt"
	"math"
	"os"
	"strconv"
)

// The checked-in results are from Go 1.26.1 on arm64. To diff one block:
//
//	ORACLE_TRANSCRIPT=1 tools/run_oracle.sh go_std
//	ORACLE_TRANSCRIPT=1 cargo test -p esbuild_go_std --test math_golden -- --nocapture
//
// Hash little-endian binary64 values (including signed zeros and NaN payloads)
// with FNV-1a. Keep the inputs with the results so a drift in generation fails too.
func mathCases(out *bufio.Writer, r *rng) {
	trace, _ := strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
	id := 0
	block := func(kind string, params []uint64, generate func(func(float64, float64))) {
		id++
		h, n := uint64(14695981039346656037), 0
		generate(func(x, y float64) {
			var flags uint64
			for i, b := range [...]bool{math.Signbit(x), math.IsNaN(x), math.IsInf(x, 0), math.IsInf(x, 1), math.IsInf(x, -1)} {
				if b {
					flags |= 1 << i
				}
			}
			results := [...]float64{x, y, math.Mod(x, y), math.Log10(x), math.Pow(x, y),
				math.Log(x), math.Log2(x), math.Exp(x), math.Cbrt(x), math.Hypot(x, y),
				math.Min(x, y), math.Max(x, y), math.Trunc(x), math.Round(x), math.Floor(x), math.Ceil(x),
				math.Sqrt(x), math.Abs(x), math.Copysign(x, y), math.Atan(x), math.Atan2(x, y), math.Sin(x), math.Cos(x), float64(flags)}
			for _, f := range results {
				bits := math.Float64bits(f)
				if id == trace {
					fmt.Fprintf(os.Stderr, "%016x ", bits)
				}
				for i := 0; i < 8; i++ {
					h = (h ^ uint64(byte(bits))) * 1099511628211
					bits >>= 8
				}
			}
			if id == trace {
				fmt.Fprintln(os.Stderr)
			}
			n++
		})
		fmt.Fprintf(out, "math\t%d\t%s\t%d\t%016x", id, kind, n, h)
		for _, v := range params {
			fmt.Fprintf(out, "\t%016x", v)
		}
		fmt.Fprintln(out)
	}

	// Cross exceptional values, the cutoffs for Pow (including the odd
	// integer limit), and both sides of branch points in either argument.
	edge := []float64{0, math.Copysign(0, -1), 0.125, -0.75, 2, -2, 3, -3, 10, 255, 0.1, 1.5,
		1023, 1024, -1074, -1075, math.MaxFloat64, -math.MaxFloat64, math.Inf(-1), math.Inf(1),
		math.NaN(), math.Float64frombits(0xfff8000000000123), math.Float64frombits(0x7ff0000000000001),
		math.Float64frombits(0xfff0000000000456)}
	for _, x := range []float64{math.SmallestNonzeroFloat64, 0x1p-1022, 0x1p-28, 0.5, 0.66, math.Sqrt2 / 2,
		math.Pi / 4, 1, 2.41421356237309504880, 709.782712893384, 745.1332191019411,
		1 << 29, 1 << 52, 1 << 53, 1 << 63} {
		for _, v := range []float64{math.Nextafter(x, 0), x, math.Nextafter(x, math.Inf(1))} {
			edge = append(edge, v, -v)
		}
	}
	var params []uint64
	for _, x := range edge {
		params = append(params, math.Float64bits(x))
	}
	block("grid", params, func(emit func(float64, float64)) {
		for _, x := range edge {
			for _, y := range edge {
				emit(x, y)
			}
		}
	})

	// For each center record it and its two neighbors. Storing the centers
	// from Go avoids relying on the port for generating the same inputs.
	centers := []uint64{
		// Cbrt: changing B1 or B2 by 1, or rounding the last multiply
		// separately, very rarely affects the final Newton iteration.
		0x3ff2346f92627f73, 0x0001ec67c07359e7, 0x400543dcb9115d29,
		// Atan: rounding x*x before adding Q0 changes the last bit.
		0x3fe3080c49f9a98b,
	}
	for _, v := range []float64{0.66, 2.414213562373095, 0x1p-28, 709.782712893384, -745.1332191019411, 0x1p29} {
		for _, x := range []float64{v - 1, v, v + 1} {
			centers = append(centers, math.Float64bits(x))
		}
	}
	// Test both sides of ties at every fractional exponent.
	for i := 0; i < 52; i++ {
		x := math.Ldexp(1, i) + 0.5
		centers = append(centers, math.Float64bits(x), math.Float64bits(-x))
	}
	for p := 1.0; p <= 1e10; p *= 10 {
		centers = append(centers, math.Float64bits(p))
	}
	for i := -1074; i <= 1023; i++ {
		// All powers of two include every change of digit and bit shift
		// in trigReduce, as well as the subnormal/normal boundary.
		for _, x := range []float64{math.Ldexp(1, i), math.Ldexp(math.Sqrt2/2, i),
			float64(i) * math.Ln2, (float64(i) - 0.5) * math.Ln2} {
			centers = append(centers, math.Float64bits(x))
		}
	}
	// Octant boundaries and their neighbors, from small angles to the
	// last few multiples before Payne-Hanek reduction and out to 2**1023.
	for i := -1024; i <= 1024; i++ {
		centers = append(centers, math.Float64bits(float64(i)*(math.Pi/4)))
	}
	for i := 29; i <= 1023; i++ {
		centers = append(centers, math.Float64bits(math.Ldexp(math.Pi/4, i)))
	}
	base := float64(1<<29) * (4 / math.Pi)
	for i := int(base) - 16; i <= int(base)+16; i++ {
		centers = append(centers, math.Float64bits(float64(i)*(math.Pi/4)))
	}
	for len(centers) > 0 {
		group := centers
		if len(group) > 128 {
			group = group[:128]
		}
		block("neighbors", group, func(emit func(float64, float64)) {
			for _, bits := range group {
				x := math.Float64frombits(bits)
				emit(math.Nextafter(x, math.Inf(-1)), 3)
				emit(x, 3)
				emit(math.Nextafter(x, math.Inf(1)), 3)
			}
		})
		centers = centers[len(group):]
	}

	// Preserve the old four random distributions, then use all 64 bits
	// independently for each argument and exercise the full finite Exp range.
	for _, kind := range []string{"mixed", "bits", "finite"} {
		for j := 0; j < 256; j++ {
			block(kind, []uint64{r.state}, func(emit func(float64, float64)) {
				for i := 0; i < 1024; i++ {
					x, y := r.next(), r.next()
					switch kind {
					case "bits":
						emit(math.Float64frombits(x), math.Float64frombits(y))
					case "finite":
						emit(float64(int64(x))/0x1p53, float64(int64(y))/0x1p53)
					case "mixed":
						switch i % 4 {
						case 0:
							emit(math.Float64frombits(x), math.Float64frombits(y))
						case 1:
							emit(math.Float64frombits(x&math.MaxInt64), float64(int64(y))/0x1p63)
						case 2:
							emit(float64(x%10000)/100, float64(int64(y))/0x1p59)
						case 3:
							emit(float64(int64(x))/0x1p61, float64(int64(y%2048)-1024))
						}
					}
				}
			})
		}
	}
}
