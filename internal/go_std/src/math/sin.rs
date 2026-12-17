// Copyright 2011 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE-Go file.

use std::f64::consts::FRAC_2_PI;

use super::trig_reduce::{trig_reduce, REDUCE_THRESHOLD};
use super::NAN;

// The original C code, the long comment, and the constants
// below were from http://netlib.sandia.gov/cephes/cmath/sin.c,
// available from http://www.netlib.org/cephes/cmath.tgz.
// The go code is a simplified version of the original C.
//
//      sin.c
//
//      Circular sine
//
// SYNOPSIS:
//
// double x, y, sin();
// y = sin( x );
//
// DESCRIPTION:
//
// Range reduction is into intervals of pi/4.  The reduction error is nearly
// eliminated by contriving an extended precision modular arithmetic.
//
// Two polynomial approximating functions are employed.
// Between 0 and pi/4 the sine is approximated by
//      x  +  x**3 P(x**2).
// Between pi/4 and pi/2 the cosine is represented as
//      1  -  x**2 Q(x**2).
//
// ACCURACY:
//
//                      Relative error:
// arithmetic   domain      # trials      peak         rms
//    DEC       0, 10       150000       3.0e-17     7.8e-18
//    IEEE -1.07e9,+1.07e9  130000       2.1e-16     5.4e-17
//
// Partial loss of accuracy begins to occur at x = 2**30 = 1.074e9.  The loss
// is not gradual, but jumps suddenly to about 1 part in 10e7.  Results may
// be meaningless for x > 2**49 = 5.6e14.
//
//      cos.c
//
//      Circular cosine
//
// SYNOPSIS:
//
// double x, y, cos();
// y = cos( x );
//
// DESCRIPTION:
//
// Range reduction is into intervals of pi/4.  The reduction error is nearly
// eliminated by contriving an extended precision modular arithmetic.
//
// Two polynomial approximating functions are employed.
// Between 0 and pi/4 the cosine is approximated by
//      1  -  x**2 Q(x**2).
// Between pi/4 and pi/2 the sine is represented as
//      x  +  x**3 P(x**2).
//
// ACCURACY:
//
//                      Relative error:
// arithmetic   domain      # trials      peak         rms
//    IEEE -1.07e9,+1.07e9  130000       2.1e-16     5.4e-17
//    DEC        0,+1.07e9   17000       3.0e-17     7.2e-18
//
// Cephes Math Library Release 2.8:  June, 2000
// Copyright 1984, 1987, 1989, 1992, 2000 by Stephen L. Moshier
//
// The readme file at http://netlib.sandia.gov/cephes/ says:
//    Some software in this archive may be from the book _Methods and
// Programs for Mathematical Functions_ (Prentice-Hall or Simon & Schuster
// International, 1989) or from the Cephes Mathematical Library, a
// commercial product. In either event, it is copyrighted by the author.
// What you see here may be used freely but it comes with no support or
// guarantee.
//
//   The two known misprints in the book are repaired here in the
// source listings for the gamma function and the incomplete beta
// integral.
//
//   Stephen L. Moshier
//   moshier@na-net.ornl.gov

// sin coefficients
const SIN: [f64; 6] = [
    f64::from_bits(0x3de5d8fd1fd19ccd), // 1.58962301576546568060e-10
    f64::from_bits(0xbe5ae5e5a9291f5d), // -2.50507477628578072866e-8
    f64::from_bits(0x3ec71de3567d48a1), // 2.75573136213857245213e-6
    f64::from_bits(0xbf2a01a019bfdf03), // -1.98412698295895385996e-4
    f64::from_bits(0x3f8111111110f7d0), // 8.33333333332211858878e-3
    f64::from_bits(0xbfc5555555555548), // -1.66666666666666307295e-1
];

// cos coefficients
const COS: [f64; 6] = [
    f64::from_bits(0xbda8fa49a0861a9b), // -1.13585365213876817300e-11
    f64::from_bits(0x3e21ee9d7b4e3f05), // 2.08757008419747316778e-9
    f64::from_bits(0xbe927e4f7eac4bc6), // -2.75573141792967388112e-7
    f64::from_bits(0x3efa01a019c844f5), // 2.48015872888517045348e-5
    f64::from_bits(0xbf56c16c16c14f91), // -1.38888888888730564116e-3
    f64::from_bits(0x3fa555555555554b), // 4.16666666666665929218e-2
];

// Note: the two functions in sin.go use identical range reduction and
// polynomials. Keep each in one place, with arm64's fused operations.
#[inline]
fn reduce(x: f64) -> (u64, f64) {
    const PI4A: f64 = f64::from_bits(0x3fe921fb40000000); // Pi/4 split into three parts
    const PI4B: f64 = f64::from_bits(0x3e64442d00000000);
    const PI4C: f64 = f64::from_bits(0x3ce8469898cc5170);
    if x >= REDUCE_THRESHOLD {
        return trig_reduce(x);
    }
    let mut j = (x * (2.0 * FRAC_2_PI)) as u64; // integer part of x/(Pi/4), as integer for tests on the phase angle
    let mut y = j as f64; // integer part of x/(Pi/4), as float

    // map zeros to origin
    if (j & 1) == 1 {
        j += 1;
        y += 1.0;
    }
    j &= 7; // octant modulo 2Pi radians (360 degrees)

    // Extended precision modular arithmetic
    let z = (-y).mul_add(PI4C, (-y).mul_add(PI4B, (-y).mul_add(PI4A, x)));
    (j, z)
}

#[inline]
fn polynomial(zz: f64, c: &[f64; 6]) -> f64 {
    c[0].mul_add(zz, c[1]).mul_add(zz, c[2]).mul_add(zz, c[3]).mul_add(zz, c[4]).mul_add(zz, c[5])
}

// Cos returns the cosine of the radian argument x.
//
// Special cases are:
//
//	Cos(±Inf) = NaN
//	Cos(NaN) = NaN
pub fn cos(x: f64) -> f64 {
    // special cases
    if !x.is_finite() {
        return NAN;
    }
    // make argument positive
    let mut sign = false;
    let x = x.abs();
    let (mut j, z) = reduce(x);
    if j > 3 {
        j -= 4;
        sign = !sign;
    }
    if j > 1 {
        sign = !sign;
    }
    let zz = z * z;
    let mut y = if j == 1 || j == 2 {
        (z * zz).mul_add(polynomial(zz, &SIN), z)
    } else {
        (zz * zz).mul_add(polynomial(zz, &COS), (-0.5_f64).mul_add(zz, 1.0))
    };
    if sign {
        y = -y;
    }
    y
}

// Sin returns the sine of the radian argument x.
//
// Special cases are:
//
//	Sin(±0) = ±0
//	Sin(±Inf) = NaN
//	Sin(NaN) = NaN
pub fn sin(mut x: f64) -> f64 {
    // special cases
    if x == 0.0 || x.is_nan() {
        return x; // return ±0 || NaN()
    }
    if x.is_infinite() {
        return NAN;
    }
    // make argument positive but save the sign
    let mut sign = false;
    if x < 0.0 {
        x = -x;
        sign = true;
    }
    let (mut j, z) = reduce(x);
    // reflect in x axis
    if j > 3 {
        sign = !sign;
        j -= 4;
    }
    let zz = z * z;
    let mut y = if j == 1 || j == 2 {
        (zz * zz).mul_add(polynomial(zz, &COS), (-0.5_f64).mul_add(zz, 1.0))
    } else {
        (z * zz).mul_add(polynomial(zz, &SIN), z)
    };
    if sign {
        y = -y;
    }
    y
}
