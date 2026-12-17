// Copyright 2009-2010, 2016 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE-Go file.

//! Go 1.26.1's dim_arm64.s, floor_arm64.s, Round and Sqrt intrinsics,
//! and hypot.go. Abs, Signbit, Copysign and Float64bits are bit operations
//! on f64. IsNaN, IsInf and Inf map to IEEE predicates and infinities.

use super::{quiet_nan, NAN};

// Note: Go's arm64 FMAXD and FMIND take y as the first hardware operand.
// A signaling NaN takes priority over a quiet one, then the first NaN wins.
fn min_max_nan(x: f64, y: f64) -> f64 {
    let signaling = |v: f64| v.is_nan() && (v.to_bits() & (1 << 51)) == 0;
    if signaling(y) || (!signaling(x) && y.is_nan()) {
        quiet_nan(y)
    } else {
        quiet_nan(x)
    }
}

/// Max returns the larger of x or y.
/// +Inf wins over NaN, and +0 wins over -0.
#[inline]
pub fn max(x: f64, y: f64) -> f64 {
    if x == f64::INFINITY || y == f64::INFINITY {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return min_max_nan(x, y);
    }
    if x == 0.0 && x == y {
        return if x.is_sign_negative() { y } else { x };
    }
    if x > y {
        x
    } else {
        y
    }
}

/// Min returns the smaller of x or y.
/// -Inf wins over NaN, and -0 wins over +0.
#[inline]
pub fn min(x: f64, y: f64) -> f64 {
    if x == f64::NEG_INFINITY || y == f64::NEG_INFINITY {
        return f64::NEG_INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return min_max_nan(x, y);
    }
    if x == 0.0 && x == y {
        return if x.is_sign_negative() { x } else { y };
    }
    if x < y {
        x
    } else {
        y
    }
}

// Note: use the same IEEE operations as Go arm64 (FRINTM, FRINTP, FRINTZ,
// FRINTA, FSQRT). Only NaN bits need to be handled explicitly.

/// Floor returns the greatest integer value less than or equal to x.
#[inline]
pub fn floor(x: f64) -> f64 {
    if x.is_nan() {
        quiet_nan(x)
    } else {
        x.floor()
    }
}

/// Ceil returns the least integer value greater than or equal to x.
#[inline]
pub fn ceil(x: f64) -> f64 {
    if x.is_nan() {
        quiet_nan(x)
    } else {
        x.ceil()
    }
}

/// Trunc returns the integer value of x.
#[inline]
pub fn trunc(x: f64) -> f64 {
    if x.is_nan() {
        quiet_nan(x)
    } else {
        x.trunc()
    }
}

/// Round returns the nearest integer, rounding half away from zero.
#[inline]
pub fn round(x: f64) -> f64 {
    if x.is_nan() {
        quiet_nan(x)
    } else {
        x.round()
    }
}

/// Sqrt returns the square root of x.
#[inline]
pub fn sqrt(x: f64) -> f64 {
    if x.is_nan() {
        return quiet_nan(x);
    }
    if x < 0.0 {
        // Note: arm64 hardware NaN, distinct from math.NaN().
        return f64::from_bits(0x7ff8_0000_0000_0000);
    }
    x.sqrt()
}

/// Hypot returns Sqrt(p*p + q*q), taking care to avoid
/// unnecessary overflow and underflow.
///
/// Hypot(±Inf, q) = Hypot(p, ±Inf) = +Inf
/// Hypot(NaN, q) = Hypot(p, NaN) = NaN
pub fn hypot(p: f64, q: f64) -> f64 {
    let (mut p, mut q) = (p.abs(), q.abs());
    // special cases
    if p == f64::INFINITY || q == f64::INFINITY {
        return f64::INFINITY;
    }
    if p.is_nan() || q.is_nan() {
        return NAN;
    }
    if p < q {
        std::mem::swap(&mut p, &mut q);
    }
    if p == 0.0 {
        return 0.0;
    }
    q /= p;
    p * q.mul_add(q, 1.0).sqrt()
}
