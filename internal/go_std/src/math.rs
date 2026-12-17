// Copyright 2009-2010, 2017 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE-Go file.

//! Go's math operations used in constant folding. These are ports of Go
//! 1.26.1's bits.go, frexp.go, ldexp.go, mod.go, log.go, log10.go, exp_arm64.s
//! and pow.go. The submodules contain atan.go, atan2.go, cbrt.go, sin.go,
//! trig_reduce.go, hypot.go and the arm64 elementary operations.
//!
//! Note: Go's math functions can round differently on different processors. Use
//! the fused operations from the arm64 reference on all targets, including
//! the targets where mul_add is emulated in software.

mod atan;
mod basic;
mod cbrt;
mod sin;
mod trig_reduce;

pub use atan::{atan, atan2};
pub use basic::{ceil, floor, hypot, max, min, round, sqrt, trunc};
pub use cbrt::cbrt;
pub use sin::{cos, sin};

use std::f64::consts::{FRAC_1_SQRT_2, LOG10_E, LOG2_E};

/// The NaN returned by Go's math.NaN(), including the low payload bit.
pub const NAN: f64 = f64::from_bits(0x7ff8_0000_0000_0001);

const MASK: u64 = 0x7ff;
const SHIFT: u32 = 52;
const BIAS: i32 = 1023;

// Return a normal number y and exponent exp satisfying x == y × 2**exp.
// Assumes x is finite and non-zero.
fn normalize(x: f64) -> (f64, i32) {
    if x.abs() < f64::MIN_POSITIVE {
        return (x * (1_u64 << 52) as f64, -52);
    }
    (x, 0)
}

// Break f into a normalized fraction and an integral power of two.
// Return frac and exp satisfying f == frac × 2**exp, with the absolute
// value of frac in the interval [½, 1).
fn frexp(f: f64) -> (f64, i32) {
    if f == 0.0 || !f.is_finite() {
        return (f, 0); // correctly return -0
    }
    let (f, exp) = normalize(f);
    let bits = f.to_bits();
    let exp = exp + ((bits >> SHIFT) & MASK) as i32 - BIAS + 1;
    let bits = (bits & !(MASK << SHIFT)) | (((BIAS - 1) as u64) << SHIFT);
    (f64::from_bits(bits), exp)
}

// The inverse of frexp. Return frac × 2**exp.
fn ldexp(frac: f64, exp: i32) -> f64 {
    if frac == 0.0 || !frac.is_finite() {
        return frac; // correctly return -0
    }
    let (frac, e) = normalize(frac);
    let bits = frac.to_bits();
    let mut exp = exp + e + ((bits >> SHIFT) & MASK) as i32 - BIAS;
    if exp < -1075 {
        return 0.0_f64.copysign(frac); // underflow
    }
    if exp > 1023 {
        return f64::INFINITY.copysign(frac); // overflow
    }
    let mut m = 1.0;
    if exp < -1022 {
        // denormal
        exp += 53;
        m = 1.0 / (1_u64 << 53) as f64;
    }
    let bits = (bits & !(MASK << SHIFT)) | (((exp + BIAS) as u64) << SHIFT);
    m * f64::from_bits(bits)
}

/// Go's math.Mod returns the floating-point remainder of x/y.
/// The magnitude of the result is less than y and its sign agrees with that of x.
pub fn modulo(x: f64, y: f64) -> f64 {
    if y == 0.0 || x.is_infinite() || x.is_nan() || y.is_nan() {
        return NAN;
    }
    let y = y.abs();
    let (yfr, yexp) = frexp(y);
    let mut r = x.abs();
    while r >= y {
        let (rfr, mut rexp) = frexp(r);
        if rfr < yfr {
            rexp -= 1;
        }
        r -= ldexp(y, rexp - yexp);
    }
    r.copysign(x)
}

// The original logarithm and exponential approximations are from FreeBSD's
// /usr/src/lib/msun/src/e_log.c and e_exp.c, with these notices:
//
// Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
// Developed at SunPro, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this
// software is freely granted, provided that this notice
// is preserved.
//
// Copyright (C) 2004 by Sun Microsystems, Inc. All rights reserved.
// Permission to use, copy, modify, and distribute this
// software is freely granted, provided that this notice
// is preserved.

// Ln2 is split into two floating point numbers where n*Ln2Hi is always
// exact for |n| < 2000.
const LN2_HI: f64 = f64::from_bits(0x3fe6_2e42_fee0_0000);
const LN2_LO: f64 = f64::from_bits(0x3dea_39ef_3579_3c76);

/// Log returns the natural logarithm of x.
///
/// Special cases are:
///
/// ```text
/// Log(+Inf) = +Inf
/// Log(0) = -Inf
/// Log(x < 0) = NaN
/// Log(NaN) = NaN
/// ```
pub fn log(x: f64) -> f64 {
    const L1: f64 = f64::from_bits(0x3fe5_5555_5555_5593);
    const L2: f64 = f64::from_bits(0x3fd9_9999_9997_fa04);
    const L3: f64 = f64::from_bits(0x3fd2_4924_9422_9359);
    const L4: f64 = f64::from_bits(0x3fcc_71c5_1d8e_78af);
    const L5: f64 = f64::from_bits(0x3fc7_4664_96cb_03de);
    const L6: f64 = f64::from_bits(0x3fc3_9a09_d078_c69f);
    const L7: f64 = f64::from_bits(0x3fc2_f112_df3e_5244);

    // special cases
    if x.is_nan() || x == f64::INFINITY {
        return x;
    }
    if x < 0.0 {
        return NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }

    // Reduce x = 2**k * (1+f), where sqrt(2)/2 < 1+f < sqrt(2).
    let (mut f1, mut ki) = frexp(x);
    if f1 < FRAC_1_SQRT_2 {
        f1 *= 2.0;
        ki -= 1;
    }
    let f = f1 - 1.0;
    let k = f64::from(ki);

    // Approximate log(1+f) = 2s + s*R by a polynomial of degree 14.
    let s = f / (2.0 + f);
    let s2 = s * s;
    let s4 = s2 * s2;
    let odd = s4.mul_add(s4.mul_add(s4.mul_add(L7, L5), L3), L1);
    let even = s4.mul_add(s4.mul_add(L6, L4), L2);
    let r = s2.mul_add(odd, s4 * even);
    let half_f = 0.5 * f;
    let correction = s.mul_add(half_f.mul_add(f, r), k * LN2_LO);
    k.mul_add(LN2_HI, -(half_f.mul_add(f, -correction) - f))
}

/// Go's math.Log10 returns the decimal logarithm of x.
pub fn log10(x: f64) -> f64 {
    if x.is_nan() {
        return quiet_nan(x);
    }
    if x < 0.0 {
        return NAN;
    }
    log(x) * LOG10_E
}

/// Log2 returns the binary logarithm of x.
/// The special cases are the same as for [log].
pub fn log2(x: f64) -> f64 {
    let (frac, exp) = frexp(x);
    // Make sure exact powers of two give an exact answer.
    // Don't depend on Log(0.5)*(1/Ln2)+exp being exactly exp-1.
    if frac == 0.5 {
        return f64::from(exp - 1);
    }
    if frac.is_nan() {
        return quiet_nan(frac);
    }
    if frac < 0.0 {
        return NAN;
    }
    log(frac).mul_add(LOG2_E, f64::from(exp))
}

// Note: arm64 floating-point arithmetic quiets signaling NaNs while
// preserving their sign and payload. Rust doesn't guarantee the latter.
#[inline]
fn quiet_nan(x: f64) -> f64 {
    f64::from_bits(x.to_bits() | (1_u64 << 51))
}

/// Exp returns e**x, the base-e exponential of x.
/// This is the arm64 assembly implementation of the method in exp.go.
pub fn exp(x: f64) -> f64 {
    const OVERFLOW: f64 = f64::from_bits(0x4086_2e42_fefa_39ef);
    const UNDERFLOW: f64 = f64::from_bits(0xc087_4910_d52d_3051);
    const P1: f64 = f64::from_bits(0x3fc5_5555_5555_5555);
    const P2: f64 = f64::from_bits(0xbf66_c16c_16be_bd93);
    const P3: f64 = f64::from_bits(0x3f11_566a_af25_de2c);
    const P4: f64 = f64::from_bits(0xbebb_bd41_c5d2_6bf1);
    const P5: f64 = f64::from_bits(0x3e66_3769_72be_a4d0);
    const NEAR_ZERO: f64 = 1.0 / (1 << 28) as f64;

    if x.is_nan() {
        return x;
    }
    if x > OVERFLOW {
        return f64::INFINITY;
    }
    if x < UNDERFLOW {
        return 0.0;
    }
    if x.abs() < NEAR_ZERO {
        return 1.0 + x;
    }

    // Argument reduction, x = k*ln2 + r, |r| <= 0.5*ln2.
    // Computed as r = hi - lo for extra precision.
    let k = LOG2_E.mul_add(x, 0.5_f64.copysign(x)) as i32;
    let hi = (-f64::from(k)).mul_add(LN2_HI, x);
    let lo = f64::from(k) * LN2_LO;
    let r = hi - lo;

    // Approximate exp(r) by a rational function on [0, 0.34658].
    let t = r * r;
    let p = t.mul_add(t.mul_add(t.mul_add(t.mul_add(P5, P4), P3), P2), P1);
    let c = (-t).mul_add(p, r);
    let y = 1.0 - ((lo - (r * c) / (2.0 - c)) - hi);
    // Inline Ldexp(y, k), skipping unnecessary checks for Inf/NaN/Zero.
    // Note: exp_arm64.s scales denormals by 2**-52 instead of Ldexp's
    // 2**-53. At the underflow boundary the intermediate can be subnormal.
    let bits = y.to_bits();
    let fraction = bits & ((1_u64 << SHIFT) - 1);
    let mut exponent = (bits >> SHIFT) as i32 + k;
    let mut m = 1.0;
    if exponent < 1 {
        exponent += 52;
        m = f64::EPSILON;
    }
    f64::from_bits(((exponent as u64) << SHIFT) | fraction) * m
}

fn is_odd_int(x: f64) -> bool {
    // Any number outside this range will be truncated before the decimal
    // point and therefore will always be an even integer. Without this
    // check the conversion may overflow on some architectures (Go #57465).
    x.abs() < (1_u64 << 53) as f64 && x.trunc() == x && (x as i64 & 1) == 1
}

// Special cases taken from FreeBSD's /usr/src/lib/msun/src/e_pow.c
// updated by IEEE Std. 754-2008 "Section 9.2.1 Special values".

/// Go's math.Pow returns x**y, the base-x exponential of y.
///
/// Special cases in order:
///
/// ```text
/// Pow(x, ±0) = 1 for any x
/// Pow(1, y) = 1 for any y
/// Pow(x, 1) = x for any x
/// Pow(NaN, y) = NaN
/// Pow(x, NaN) = NaN
/// Pow(±0, y) = ±Inf for y an odd integer < 0
/// Pow(±0, -Inf) = +Inf
/// Pow(±0, +Inf) = +0
/// Pow(±0, y) = +Inf for finite y < 0 and not an odd integer
/// Pow(±0, y) = ±0 for y an odd integer > 0
/// Pow(±0, y) = +0 for finite y > 0 and not an odd integer
/// Pow(-1, ±Inf) = 1
/// Pow(x, +Inf) = +Inf for |x| > 1
/// Pow(x, -Inf) = +0 for |x| > 1
/// Pow(x, +Inf) = +0 for |x| < 1
/// Pow(x, -Inf) = +Inf for |x| < 1
/// Pow(+Inf, y) = +Inf for y > 0
/// Pow(+Inf, y) = +0 for y < 0
/// Pow(-Inf, y) = Pow(-0, -y)
/// Pow(x, y) = NaN for finite x < 0 and finite non-integer y
/// ```
pub fn pow(x: f64, y: f64) -> f64 {
    if y == 0.0 || x == 1.0 {
        return 1.0;
    }
    if y == 1.0 {
        return x;
    }
    if x.is_nan() || y.is_nan() {
        return NAN;
    }
    if x == 0.0 {
        let magnitude = if y < 0.0 { f64::INFINITY } else { 0.0 };
        if x.is_sign_negative() && is_odd_int(y) {
            return -magnitude;
        }
        return magnitude;
    }
    if y.is_infinite() {
        if x == -1.0 {
            return 1.0;
        }
        return if (x.abs() < 1.0) == (y > 0.0) { 0.0 } else { f64::INFINITY };
    }
    if x.is_infinite() {
        if x.is_sign_negative() {
            return pow(1.0 / x, -y); // Pow(-0, -y)
        }
        return if y < 0.0 { 0.0 } else { f64::INFINITY };
    }
    if y.abs() == 0.5 {
        let root = sqrt(x);
        // Note: preserve the arm64 hardware NaN rather than dividing by it.
        return if y > 0.0 || x < 0.0 { root } else { 1.0 / root };
    }

    let mut yi = y.abs().trunc();
    let mut yf = y.abs() - yi;
    if yf != 0.0 && x < 0.0 {
        return NAN;
    }
    if yi >= (1_u64 << 63) as f64 {
        // yi is a large even int that will lead to overflow (or underflow to 0)
        // for all x except -1 (x == 1 was handled earlier).
        if x == -1.0 {
            return 1.0;
        }
        return if (x.abs() < 1.0) == (y > 0.0) { 0.0 } else { f64::INFINITY };
    }

    // ans = a1 * 2**ae (= 1 for now).
    let mut a1 = 1.0;
    let mut ae = 0;

    // ans *= x**yf
    if yf != 0.0 {
        if yf > 0.5 {
            yf -= 1.0;
            yi += 1.0;
        }
        a1 = exp(yf * log(x));
    }

    // ans *= x**yi
    // by multiplying in successive squarings
    // of x according to bits of yi.
    // accumulate powers of two into exp.
    let (mut x1, mut xe) = frexp(x);
    let mut i = yi as i64;
    while i != 0 {
        if !(-(1 << 12)..=(1 << 12)).contains(&xe) {
            // Catch xe before it overflows the left shift below. Since i != 0
            // it has at least one bit still set, so ae will accumulate xe on
            // at least one more iteration. The lower bound on ae exceeds the
            // size of a float64 exp, so ldexp will produce 0 or infinity.
            ae += xe;
            break;
        }
        if (i & 1) == 1 {
            a1 *= x1;
            ae += xe;
        }
        x1 *= x1;
        xe <<= 1;
        if x1 < 0.5 {
            x1 += x1;
            xe -= 1;
        }
        i >>= 1;
    }

    // ans = a1*2**ae
    // if y < 0 { ans = 1 / ans }
    // but in the opposite order
    if y < 0.0 {
        a1 = 1.0 / a1;
        ae = -ae;
    }
    ldexp(a1, ae)
}

#[cfg(test)]
mod tests;
