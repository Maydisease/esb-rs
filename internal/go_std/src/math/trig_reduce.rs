// Copyright 2018 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE-Go file.

use std::f64::consts::FRAC_PI_4;

use super::{BIAS, MASK, SHIFT};

// reduceThreshold is the maximum value of x where the reduction using Pi/4
// in 3 float64 parts still gives accurate results. This threshold
// is set by y*C being representable as a float64 without error
// where y is given by y = floor(x * (4 / Pi)) and C is the leading partial
// terms of 4/Pi. Since the leading terms (PI4A and PI4B in sin.go) have 30
// and 32 trailing zero bits, y should have less than 30 significant bits.
//
//	y < 1<<30  -> floor(x*4/Pi) < 1<<30 -> x < (1<<30 - 1) * Pi/4
//
// So, conservatively we can take x < 1<<29.
// Above this threshold Payne-Hanek range reduction must be used.
pub(super) const REDUCE_THRESHOLD: f64 = (1 << 29) as f64;

// trigReduce implements Payne-Hanek range reduction by Pi/4
// for x > 0. It returns the integer part mod 8 (j) and
// the fractional part (z) of x / (Pi/4).
// The implementation is based on:
// "ARGUMENT REDUCTION FOR HUGE ARGUMENTS: Good to the Last Bit"
// K. C. Ng et al, March 24, 1992
// The simulated multi-precision calculation of x*B uses 64-bit integer arithmetic.
pub(super) fn trig_reduce(x: f64) -> (u64, f64) {
    if x < FRAC_PI_4 {
        return (0, x);
    }
    // Extract out the integer and exponent such that,
    // x = ix * 2 ** exp.
    let mut ix = x.to_bits();
    let exp = ((ix >> SHIFT) & MASK) as i32 - BIAS - SHIFT as i32;
    ix &= !(MASK << SHIFT);
    ix |= 1 << SHIFT;
    // Use the exponent to extract the 3 appropriate uint64 digits from mPi4,
    // B ~ (z0, z1, z2), such that the product leading digit has the exponent -61.
    // Note, exp >= -53 since x >= PI4 and exp < 971 for maximum float64.
    let digit = (exp + 61) as usize / 64;
    let bitshift = (exp + 61) as u32 % 64;
    // Note: Go shifts by 64 produce zero. Use a double-width window here
    // so that the zero bitshift at a digit boundary works in Rust too.
    let window = |i: usize| {
        let pair = (u128::from(M_PI_4[i]) << 64) | u128::from(M_PI_4[i + 1]);
        (pair >> (64 - bitshift)) as u64
    };
    let z0 = window(digit);
    let z1 = window(digit + 1);
    let z2 = window(digit + 2);
    // Multiply mantissa by the digits and extract the upper two digits (hi, lo).
    let z2hi = ((u128::from(z2) * u128::from(ix)) >> 64) as u64;
    let product = u128::from(z1) * u128::from(ix);
    let (z1hi, z1lo) = ((product >> 64) as u64, product as u64);
    let z0lo = z0.wrapping_mul(ix);
    let (lo, c) = z1lo.overflowing_add(z2hi);
    let mut hi = z0lo.wrapping_add(z1hi).wrapping_add(u64::from(c));
    // The top 3 bits are j.
    let mut j = hi >> 61;
    // Extract the fraction and find its magnitude.
    hi = (hi << 3) | (lo >> 61);
    let lz = hi.leading_zeros();
    let e = BIAS as u64 - u64::from(lz + 1);
    // Clear implicit mantissa bit and shift into place.
    hi = hi.checked_shl(lz + 1).unwrap_or(0) | lo.checked_shr(64_u32.wrapping_sub(lz + 1)).unwrap_or(0);
    hi >>= 64 - SHIFT;
    // Include the exponent and convert to a float.
    hi |= e << SHIFT;
    let mut z = f64::from_bits(hi);
    // Map zeros to origin.
    if (j & 1) == 1 {
        j += 1;
        j &= 7;
        z -= 1.0;
    }
    // Multiply the fractional part by pi/4.
    (j, z * FRAC_PI_4)
}

// mPi4 is the binary digits of 4/pi as a uint64 array,
// that is, 4/pi = Sum mPi4[i]*2^(-64*i)
// 19 64-bit digits and the leading one bit give 1217 bits
// of precision to handle the largest possible float64 exponent.
const M_PI_4: [u64; 20] = [
    0x0000000000000001,
    0x45f306dc9c882a53,
    0xf84eafa3ea69bb81,
    0xb6c52b3278872083,
    0xfca2c757bd778ac3,
    0x6e48dc74849ba5c0,
    0x0c925dd413a32439,
    0xfc3bd63962534e7d,
    0xd1046bea5d768909,
    0xd338e04d68befc82,
    0x7323ac7306a673e9,
    0x3908bf177bf25076,
    0x3ff12fffbc0b301f,
    0xde5e2316b414da3e,
    0xda6cfd9e4f96136e,
    0x9e8c7ecd3cbfd45a,
    0xea4f758fd7cbe2f6,
    0x7a0e73ef14a525d4,
    0xd7f6bf623f1aba10,
    0xac06608df8f6d757,
];
