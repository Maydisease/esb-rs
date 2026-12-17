package main

import (
	"fmt"
	"math"
	"os"
	"strconv"

	"github.com/evanw/esbuild/internal/helpers"
)

// ORACLE_TRANSCRIPT=N prints the raw bits in float block N, as in go_std.
// Use a separate stream so the other helper cases stay unchanged.
func floatBlocks() {
	trace, _ := strconv.Atoi(os.Getenv("ORACLE_TRANSCRIPT"))
	r := rng{state: 0xD1B54A32D192ED03}
	edge := []float64{0, math.Copysign(0, -1), math.Inf(-1), math.Inf(1), math.NaN(),
		math.Float64frombits(0x7ff0000000000042), math.Float64frombits(0xfff800000000abcd),
		math.SmallestNonzeroFloat64, math.MaxFloat64, -math.MaxFloat64, -2, 3, -3, 1.5, 2.5,
		1.0 / 3, 2.4, 1.0 / 2.4, 0.04045, 0.0031308, 255}
	for _, v := range []float64{0x1p-1022, 0.5, 0.66, math.Pi / 4, 1, 2.414213562373095, 1 << 29, 1 << 52, 1 << 53, 1 << 63} {
		for _, x := range []float64{math.Nextafter(v, 0), v, math.Nextafter(v, math.Inf(1))} {
			edge = append(edge, x, -x)
		}
	}
	for id := 1; id <= 321; id++ {
		seed := r.state
		h := uint64(14695981039346656037)
		record := func(a, b, c float64) {
			x, y, z := helpers.NewF64(a), helpers.NewF64(b), helpers.NewF64(c)
			// Use the ordinary arithmetic methods and their constant variants on
			// the same finite CSS values. The math calls below also take arbitrary
			// bit patterns, including signaling NaNs.
			row := []helpers.F64{x, y, z, x.Sin(), x.Cos(), x.Log2(), x.Cbrt(), x.Pow(y), x.PowConst(b), x.Atan2(y),
				x.Round(), x.Floor(), x.Ceil(), x.Sqrt(), x.Abs(), x.Neg(), x.WithSignFrom(y),
				helpers.Min2(x, y), helpers.Max2(x, y), helpers.Min3(x, y, z), helpers.Max3(x, y, z)}
			if id != 1 && !math.IsNaN(a) && !math.IsNaN(b) && !math.IsNaN(c) {
				row = append(row, x.Add(y), x.Sub(y), x.Mul(y), x.Div(y),
					x.AddConst(b), x.SubConst(b), x.MulConst(b), x.DivConst(b),
					x.Squared(), x.Cubed(), helpers.Lerp(x, y, z))
			}
			for _, f := range row {
				v := math.Float64bits(f.Value())
				if id == trace {
					fmt.Fprintf(os.Stderr, "%016x ", v)
				}
				for j := 0; j < 8; j++ {
					h = (h ^ uint64(byte(v))) * 1099511628211
					v >>= 8
				}
			}
			if id == trace {
				fmt.Fprintln(os.Stderr)
			}
		}
		if id == 1 {
			for _, a := range edge {
				for j, b := range edge {
					record(a, b, edge[len(edge)-1-j])
				}
			}
			fmt.Fprintf(out, "floatblock\t%d\t%016x\tgrid", id, h)
			for _, v := range edge {
				fmt.Fprintf(out, "\t%016x", math.Float64bits(v))
			}
			fmt.Fprintln(out)
		} else {
			for i := 0; i < 1024; i++ {
				a, b, c := r.next(), r.next(), r.next()
				if i%5 == 0 {
					// Finite values in common CSS channel, exponent and angle ranges.
					record(float64(a%36001)/100, float64(int64(b))/0x1p60, float64(c%256)/255)
				} else {
					record(math.Float64frombits(a), math.Float64frombits(b), math.Float64frombits(c))
				}
			}
			fmt.Fprintf(out, "floatblock\t%d\t%016x\trandom\t%016x\n", id, h, seed)
		}
	}
}
