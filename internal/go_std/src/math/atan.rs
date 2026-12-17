// Copyright 2009 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE-Go file.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use super::NAN;

// The original C code, the long comment, and the constants below were
// from http://netlib.sandia.gov/cephes/cmath/atan.c, available from
// http://www.netlib.org/cephes/cmath.tgz.
// The go code is a version of the original C.
//
// atan.c
// Inverse circular tangent (arctangent)
//
// SYNOPSIS:
// double x, y, atan();
// y = atan( x );
//
// DESCRIPTION:
// Returns radian angle between -pi/2 and +pi/2 whose tangent is x.
//
// Range reduction is from three intervals into the interval from zero to 0.66.
// The approximant uses a rational function of degree 4/5 of the form
// x + x**3 P(x)/Q(x).
//
// ACCURACY:
//                      Relative error:
// arithmetic   domain    # trials  peak     rms
//    DEC       -10, 10   50000     2.4e-17  8.3e-18
//    IEEE      -10, 10   10^6      1.8e-16  5.0e-17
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

// xatan evaluates a series valid in the range [0, 0.66].
fn xatan(x: f64) -> f64 {
    const P0: f64 = f64::from_bits(0xbfec_007f_a1f7_2594);
    const P1: f64 = f64::from_bits(0xc030_2854_5b6b_807a);
    const P2: f64 = f64::from_bits(0xc052_c08c_3688_0273);
    const P3: f64 = f64::from_bits(0xc05e_b8bf_2d05_ba25);
    const P4: f64 = f64::from_bits(0xc050_3669_fd28_ec8e);
    const Q0: f64 = f64::from_bits(0x4038_dbc4_5b14_603c);
    const Q1: f64 = f64::from_bits(0x4064_a0dd_43b8_fa25);
    const Q2: f64 = f64::from_bits(0x407b_0e18_d2e2_be3b);
    const Q3: f64 = f64::from_bits(0x407e_563f_13b0_49ea);
    const Q4: f64 = f64::from_bits(0x4068_519e_fbbd_62ec);
    let z = x * x;
    let p = P0.mul_add(z, P1).mul_add(z, P2).mul_add(z, P3).mul_add(z, P4);
    // Note: Go arm64 also fuses x*x + Q0, even though z is used elsewhere.
    let q = x.mul_add(x, Q0).mul_add(z, Q1).mul_add(z, Q2).mul_add(z, Q3).mul_add(z, Q4);
    let z = z * p / q;
    x.mul_add(z, x)
}

// satan reduces its argument (known to be positive)
// to the range [0, 0.66] and calls xatan.
fn satan(x: f64) -> f64 {
    const MORE_BITS: f64 = f64::from_bits(0x3c91_a626_3314_5c07); // pi/2 = PIO2 + Morebits
    const TAN_3_PI_8: f64 = f64::from_bits(0x4003_504f_333f_9de6); // tan(3*pi/8)
    if x <= 0.66 {
        return xatan(x);
    }
    if x > TAN_3_PI_8 {
        return FRAC_PI_2 - xatan(1.0 / x) + MORE_BITS;
    }
    FRAC_PI_4 + xatan((x - 1.0) / (x + 1.0)) + 0.5 * MORE_BITS
}

// Atan returns the arctangent, in radians, of x.
//
// Special cases are:
//
//	Atan(±0) = ±0
//	Atan(±Inf) = ±Pi/2
pub fn atan(x: f64) -> f64 {
    if x == 0.0 {
        return x;
    }
    if x > 0.0 {
        return satan(x);
    }
    // Note: preserve the arm64 quieted NaN through the two negations.
    if x.is_nan() {
        return super::quiet_nan(x);
    }
    -satan(-x)
}

// Atan2 returns the arc tangent of y/x, using
// the signs of the two to determine the quadrant
// of the return value.
//
// Special cases are (in order):
//
//	Atan2(y, NaN) = NaN
//	Atan2(NaN, x) = NaN
//	Atan2(+0, x>=0) = +0
//	Atan2(-0, x>=0) = -0
//	Atan2(+0, x<=-0) = +Pi
//	Atan2(-0, x<=-0) = -Pi
//	Atan2(y>0, 0) = +Pi/2
//	Atan2(y<0, 0) = -Pi/2
//	Atan2(+Inf, +Inf) = +Pi/4
//	Atan2(-Inf, +Inf) = -Pi/4
//	Atan2(+Inf, -Inf) = 3Pi/4
//	Atan2(-Inf, -Inf) = -3Pi/4
//	Atan2(y, +Inf) = 0
//	Atan2(y>0, -Inf) = +Pi
//	Atan2(y<0, -Inf) = -Pi
//	Atan2(+Inf, x) = +Pi/2
//	Atan2(-Inf, x) = -Pi/2
pub fn atan2(y: f64, x: f64) -> f64 {
    // special cases
    if y.is_nan() || x.is_nan() {
        return NAN;
    }
    if y == 0.0 {
        if x >= 0.0 && !x.is_sign_negative() {
            return 0.0_f64.copysign(y);
        }
        return PI.copysign(y);
    }
    if x == 0.0 {
        return FRAC_PI_2.copysign(y);
    }
    if x.is_infinite() {
        if x == f64::INFINITY {
            if y.is_infinite() {
                return FRAC_PI_4.copysign(y);
            }
            return 0.0_f64.copysign(y);
        }
        if y.is_infinite() {
            return (3.0 * FRAC_PI_4).copysign(y);
        }
        return PI.copysign(y);
    }
    if y.is_infinite() {
        return FRAC_PI_2.copysign(y);
    }

    // Call atan and determine the quadrant.
    let q = atan(y / x);
    if x < 0.0 {
        if q <= 0.0 {
            return q + PI;
        }
        return q - PI;
    }
    q
}
