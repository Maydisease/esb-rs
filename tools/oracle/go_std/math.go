package main

import (
	"bufio"
	"fmt"
	"math"
)

// Record raw bits to distinguish signed zero, adjacent representable values,
// and the NaN from math.NaN() from NaNs produced by hardware operations.
// The checked-in results use the Go arm64 implementations of Log and Exp.
func mathCases(out *bufio.Writer, r *rng) {
	emit := func(x, y float64) {
		fmt.Fprintf(out, "math\t%016x\t%016x\t%016x\t%016x\t%016x\n",
			math.Float64bits(x), math.Float64bits(y),
			math.Float64bits(math.Mod(x, y)), math.Float64bits(math.Log10(x)), math.Float64bits(math.Pow(x, y)))
	}
	edge := []float64{
		0, math.Copysign(0, -1), 1, -1, 0.5, -0.5, 0.125, -0.75, 2, -2, 3, -3, 10, 255,
		0.1, 1.5, 1.0000000000000002, 0.9999999999999999, -1.0000000000000002, -0.9999999999999999,
		1023, 1024, -1074, -1075, 1<<53 - 1, 1 << 53, -(1 << 53) + 1, 1 << 63, -(1 << 63),
		math.SmallestNonzeroFloat64, -math.SmallestNonzeroFloat64, 0x1p-1022, math.MaxFloat64,
		math.Inf(-1), math.Inf(1), math.NaN(), math.Float64frombits(0xfff8000000000123),
		math.Float64frombits(0x7ff0000000000001),
	}
	for _, x := range edge {
		for _, y := range edge {
			emit(x, y)
		}
	}
	// The caller in js_ast estimates printed digit counts using floor(log10(x)).
	for p := 1.0; p <= 1e10; p *= 10 {
		emit(math.Nextafter(p, 0), 3)
		emit(p, 3)
		emit(math.Nextafter(p, math.Inf(1)), 3)
	}
	for i := 0; i < 4096; i++ {
		x, y := r.next(), r.next()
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
