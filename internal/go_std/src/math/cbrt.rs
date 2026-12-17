// Copyright 2009 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE-Go file.

// The go code is a modified version of the original C code from
// http://www.netlib.org/fdlibm/s_cbrt.c and came with this notice.
//
// ====================================================
// Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
//
// Developed at SunSoft, a Sun Microsystems, Inc. business.
// Permission to use, copy, modify, and distribute this
// software is freely granted, provided that this notice
// is preserved.
// ====================================================

// Cbrt returns the cube root of x.
//
// Special cases are:
//
//	Cbrt(±0) = ±0
//	Cbrt(±Inf) = ±Inf
//	Cbrt(NaN) = NaN
pub fn cbrt(mut x: f64) -> f64 {
    const B1: u64 = 715094163; // (682-0.03306235651)*2**20
    const B2: u64 = 696219795; // (664-0.03306235651)*2**20
    const C: f64 = f64::from_bits(0x3fe1_5f15_f15f_15f1); // 19/35
    const D: f64 = f64::from_bits(0xbfe6_91de_2532_c834); // -864/1225
    const E: f64 = f64::from_bits(0x3ff6_a0ea_0ea0_ea0f); // 99/70
    const F: f64 = f64::from_bits(0x3ff9_b6db_6db6_db6e); // 45/28
    const G: f64 = f64::from_bits(0x3fd6_db6d_b6db_6db7); // 5/14

    // special cases
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    let mut sign = false;
    if x < 0.0 {
        x = -x;
        sign = true;
    }

    // rough cbrt to 5 bits
    let mut t = f64::from_bits(x.to_bits() / 3 + (B1 << 32));
    if x < f64::MIN_POSITIVE {
        // subnormal number
        t = (1_u64 << 54) as f64; // set t= 2**54
        t *= x;
        t = f64::from_bits(t.to_bits() / 3 + (B2 << 32));
    }

    // new cbrt to 23 bits
    let mut r = t * t / x;
    let mut s = r.mul_add(t, C);
    t *= G + F / (s + E + D / s);

    // chop to 22 bits, make larger than cbrt(x)
    t = f64::from_bits((t.to_bits() & (0xffffffffc << 28)) + (1 << 30));

    // one step newton iteration to 53 bits with error less than 0.667ulps
    s = t * t; // t*t is exact
    r = x / s;
    let w = t + t;
    r = (r - t) / (w + r); // r-s is exact
    t = t.mul_add(r, t);

    // restore the sign bit
    if sign {
        t = -t;
    }
    t
}
