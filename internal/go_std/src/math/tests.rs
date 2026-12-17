// Copyright 2009, 2018, 2021 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE-Go file.

//! The corresponding tests from math/all_test.go, huge_test.go and const_test.go.
//! Note: the tables below are the upstream test literals rounded to binary64.
//! The independent golden test compares raw bits against the Go implementation.

use super::*;
use std::f64::consts::{E, FRAC_PI_2, FRAC_PI_4, LN_10, PI, SQRT_2};

const INF: f64 = f64::INFINITY;

const VF: [f64; 10] = [
    4.9790119248836735,
    7.738872474578105,
    -0.2768800571920016,
    -5.010603618271075,
    9.636293707198417,
    2.9263772392439646,
    5.229083431459307,
    2.7279399104360103,
    1.825308091680855,
    -8.685924768575601,
];

// The expected results below were computed by the high precision calculators
// at https://keisan.casio.com/. More exact input values (array vf[], above)
// were obtained by printing them with "%.26f". The answers were calculated
// to 26 digits (by using the "Digit number" drop-down control of each calculator).
fn tolerance(a: f64, b: f64, e: f64) {
    // Multiplying by e here can underflow denormal values to zero.
    // Check a==b so that at least if a and b are small and identical
    // we say they match.
    if a != b {
        let e = if b != 0.0 { (e * b).abs() } else { e };
        assert!((a - b).abs() < e, "{a:?} != {b:?} within {e:e}");
    }
}

fn alike(a: f64, b: f64) {
    if !(a.is_nan() && b.is_nan()) {
        assert_eq!(a.to_bits(), b.to_bits(), "{a:?} != {b:?}");
    }
}

#[test]
fn test_nan() {
    assert!(NAN.is_nan());
    assert!((NAN as f32).is_nan());
}

#[test]
fn test_atan() {
    let expected = [
        1.3725902621296215,
        1.442290609645298,
        -0.27011324359471756,
        -1.373807768454338,
        1.4673921193587667,
        1.2415173565870168,
        1.3818396865615168,
        1.219430584463967,
        1.0696031952318783,
        -1.4561721938838086,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, atan(x), 4e-16);
    }
    for (x, want) in [(-INF, -FRAC_PI_2), (-0.0, -0.0), (0.0, 0.0), (INF, FRAC_PI_2), (NAN, NAN)] {
        alike(want, atan(x));
    }
}

#[test]
fn test_atan2() {
    let expected = [
        1.1088291730037005,
        0.9121818318871581,
        1.5984772603216204,
        2.0352918654092087,
        0.8039181913904472,
        1.2861075249894662,
        1.0889904479131696,
        1.3044821793397925,
        1.3902530903455392,
        2.2859857424479144,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, atan2(10.0, x), 4e-16);
    }
    for (x, y, want) in [
        (-INF, -INF, -3.0 * FRAC_PI_4),
        (-INF, -PI, -FRAC_PI_2),
        (-INF, 0.0, -FRAC_PI_2),
        (-INF, PI, -FRAC_PI_2),
        (-INF, INF, -FRAC_PI_4),
        (-INF, NAN, NAN),
        (-PI, -INF, -PI),
        (-PI, 0.0, -FRAC_PI_2),
        (-PI, INF, -0.0),
        (-PI, NAN, NAN),
        (-0.0, -INF, -PI),
        (-0.0, -PI, -PI),
        (-0.0, -0.0, -PI),
        (-0.0, 0.0, -0.0),
        (-0.0, PI, -0.0),
        (-0.0, INF, -0.0),
        (-0.0, NAN, NAN),
        (0.0, -INF, PI),
        (0.0, -PI, PI),
        (0.0, -0.0, PI),
        (0.0, 0.0, 0.0),
        (0.0, PI, 0.0),
        (0.0, INF, 0.0),
        (0.0, NAN, NAN),
        (PI, -INF, PI),
        (PI, 0.0, FRAC_PI_2),
        (PI, INF, 0.0),
        (1.0, INF, 0.0),
        (-1.0, INF, -0.0),
        (PI, NAN, NAN),
        (INF, -INF, 3.0 * FRAC_PI_4),
        (INF, -PI, FRAC_PI_2),
        (INF, 0.0, FRAC_PI_2),
        (INF, PI, FRAC_PI_2),
        (INF, INF, FRAC_PI_4),
        (INF, NAN, NAN),
        (NAN, NAN, NAN),
    ] {
        alike(want, atan2(x, y));
    }
}

#[test]
fn test_cbrt() {
    let expected = [
        1.7075799841925094,
        1.9779982212970353,
        -0.6517742901777991,
        -1.711183888654402,
        2.1279920909827936,
        1.430353677046074,
        1.7357021059106155,
        1.397263346255433,
        1.2221149580905388,
        -2.055600373050007,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, cbrt(x), 4e-16);
    }
    for (x, want) in [(-INF, -INF), (-0.0, -0.0), (0.0, 0.0), (INF, INF), (NAN, NAN)] {
        alike(want, cbrt(x));
    }
}

#[test]
fn test_ceil() {
    let expected = [5.0, 8.0, -0.0, -5.0, 10.0, 3.0, 6.0, 3.0, 2.0, -8.0];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, ceil(x));
    }
    for (x, want) in [
        (-INF, -INF),
        (-0.0, -0.0),
        (0.0, 0.0),
        (INF, INF),
        (NAN, NAN),
        (4503599627370495.0, 4503599627370495.0),
        (4503599627370495.5, 4503599627370496.0),
        (4503599627370496.0, 4503599627370496.0),
        (-4503599627370496.0, -4503599627370496.0),
        (-4503599627370495.5, -4503599627370495.0),
        (-4503599627370495.0, -4503599627370495.0),
        (9007199254740992.0, 9007199254740992.0),
        (-9007199254740992.0, -9007199254740992.0),
    ] {
        alike(want, ceil(x));
    }
}

#[test]
fn test_copysign() {
    let expected = [
        -4.9790119248836735,
        -7.738872474578105,
        -0.2768800571920016,
        -5.010603618271075,
        -9.636293707198417,
        -2.9263772392439646,
        -5.229083431459307,
        -2.7279399104360103,
        -1.825308091680855,
        -8.685924768575601,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, x.copysign(-1.0));
        alike(-want, x.copysign(1.0));
    }
    for (x, want) in [(-INF, -INF), (INF, -INF), (NAN, NAN)] {
        alike(want, x.copysign(-1.0));
    }
}

#[test]
fn test_cos() {
    let expected = [
        0.2634752140995199,
        0.11485512608482198,
        0.9619129732564077,
        0.2938141150061715,
        -0.9777138189897924,
        -0.9769304134430322,
        0.4940088096948647,
        -0.9156586902101893,
        -0.25177293138931034,
        -0.7392413515956766,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, cos(x), 4e-16);
    }
    for (x, want) in [(-INF, NAN), (INF, NAN), (NAN, NAN)] {
        alike(want, cos(x));
    }
}

#[test]
fn test_exp() {
    let expected = [
        145.33071302642136,
        2295.882257569445,
        0.7581454257485166,
        0.006666877842179101,
        15310.493273896034,
        18.65990751799933,
        186.62167355098714,
        15.301332413189378,
        6.204706343064688,
        0.00016894712385826522,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, exp(x), 4e-16);
    }
    for (x, want) in [
        (-INF, 0.0),
        (-2000.0, 0.0),
        (2000.0, INF),
        (INF, INF),
        (NAN, NAN),
        // Smallest float64 that overflows Exp(x)
        (709.7827128933841, INF),
        // Issue 18912
        (1488522230.0, INF),
        (1488522200.0, INF),
        (1.0, E),
        // near zero
        (3.725290298461915e-09, 1.0000000037252903),
        // denormal
        (-740.0, 4.2e-322),
    ] {
        alike(want, exp(x));
    }
}

#[test]
fn test_abs() {
    let expected = [
        4.9790119248836735,
        7.738872474578105,
        0.2768800571920016,
        5.010603618271075,
        9.636293707198417,
        2.9263772392439646,
        5.229083431459307,
        2.7279399104360103,
        1.825308091680855,
        8.685924768575601,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, x.abs());
    }
    for (x, want) in [(-INF, INF), (-0.0, 0.0), (0.0, 0.0), (INF, INF), (NAN, NAN)] {
        alike(want, x.abs());
    }
}

#[test]
fn test_floor() {
    let expected = [4.0, 7.0, -1.0, -6.0, 9.0, 2.0, 5.0, 2.0, 1.0, -9.0];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, floor(x));
    }
    for (x, want) in [
        (-INF, -INF),
        (-0.0, -0.0),
        (0.0, 0.0),
        (INF, INF),
        (NAN, NAN),
        (4503599627370495.0, 4503599627370495.0),
        (4503599627370495.5, 4503599627370495.0),
        (4503599627370496.0, 4503599627370496.0),
        (-4503599627370496.0, -4503599627370496.0),
        (-4503599627370495.5, -4503599627370496.0),
        (-4503599627370495.0, -4503599627370495.0),
        (9007199254740992.0, 9007199254740992.0),
        (-9007199254740992.0, -9007199254740992.0),
    ] {
        alike(want, floor(x));
    }
}

#[test]
fn test_max() {
    let expected = [5.0, 8.0, -0.0, -5.0, 10.0, 3.0, 6.0, 3.0, 2.0, -8.0];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, max(x, want));
    }
    for (x, y, want) in [
        (-INF, -INF, -INF),
        (-INF, INF, INF),
        (-INF, NAN, NAN),
        (-0.0, -0.0, -0.0),
        (-0.0, 0.0, 0.0),
        (0.0, -0.0, 0.0),
        (0.0, 0.0, 0.0),
        (INF, -INF, INF),
        (INF, INF, INF),
        (INF, NAN, INF),
        (NAN, -INF, NAN),
        (NAN, -0.0, NAN),
        (NAN, 0.0, NAN),
        (NAN, INF, INF),
        (NAN, NAN, NAN),
    ] {
        alike(want, max(x, y));
        // Repeat with the negative NaN from SSE2 DIVSD 0/0 (vffdim2SC).
        let sse = |v: f64| if v.is_nan() { f64::from_bits(0xfff8000000000000) } else { v };
        alike(want, max(sse(x), sse(y)));
    }
}

#[test]
fn test_min() {
    let expected = [4.0, 7.0, -1.0, -6.0, 9.0, 2.0, 5.0, 2.0, 1.0, -9.0];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, min(x, want));
    }
    for (x, y, want) in [
        (-INF, -INF, -INF),
        (-INF, INF, -INF),
        (-INF, NAN, -INF),
        (-0.0, -0.0, -0.0),
        (-0.0, 0.0, -0.0),
        (0.0, -0.0, -0.0),
        (0.0, 0.0, 0.0),
        (INF, -INF, -INF),
        (INF, INF, INF),
        (INF, NAN, NAN),
        (NAN, -INF, -INF),
        (NAN, -0.0, NAN),
        (NAN, 0.0, NAN),
        (NAN, INF, NAN),
        (NAN, NAN, NAN),
    ] {
        alike(want, min(x, y));
        // Repeat with the negative NaN from SSE2 DIVSD 0/0 (vffdim2SC).
        let sse = |v: f64| if v.is_nan() { f64::from_bits(0xfff8000000000000) } else { v };
        alike(want, min(sse(x), sse(y)));
    }
}

#[test]
fn test_modulo() {
    let expected = [
        0.041976150232653,
        2.2611275254218954,
        0.032317941087942614,
        4.989396381728925,
        0.3637062928015826,
        1.220868282268106,
        4.770916568540693,
        1.8161802686919692,
        0.8734595415957247,
        1.3140752314243986,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, modulo(10.0, x));
    }
    for (x, y, want) in [
        (-INF, -INF, NAN),
        (-INF, -PI, NAN),
        (-INF, 0.0, NAN),
        (-INF, PI, NAN),
        (-INF, INF, NAN),
        (-INF, NAN, NAN),
        (-PI, -INF, -PI),
        (-PI, 0.0, NAN),
        (-PI, INF, -PI),
        (-PI, NAN, NAN),
        (-0.0, -INF, -0.0),
        (-0.0, 0.0, NAN),
        (-0.0, INF, -0.0),
        (-0.0, NAN, NAN),
        (0.0, -INF, 0.0),
        (0.0, 0.0, NAN),
        (0.0, INF, 0.0),
        (0.0, NAN, NAN),
        (PI, -INF, PI),
        (PI, 0.0, NAN),
        (PI, INF, PI),
        (PI, NAN, NAN),
        (INF, -INF, NAN),
        (INF, -PI, NAN),
        (INF, 0.0, NAN),
        (INF, PI, NAN),
        (INF, INF, NAN),
        (INF, NAN, NAN),
        (NAN, -INF, NAN),
        (NAN, -PI, NAN),
        (NAN, 0.0, NAN),
        (NAN, PI, NAN),
        (NAN, INF, NAN),
        (NAN, NAN, NAN),
    ] {
        alike(want, modulo(x, y));
    }
    // Verify precision of result for extreme inputs.
    assert_eq!(modulo(5.9790119248836734e200, 1.1258465975523544), 0.6447968302508578);
}

#[test]
fn test_hypot() {
    for t in [
        0.9999053120693634,
        0.9999996205708529,
        -0.2700150509731868,
        -0.9999111094306172,
        0.9999999914679847,
        0.9942724943612523,
        0.9999425760098314,
        0.9914940950977288,
        0.9493650129623968,
        -0.9999999429137403,
    ] {
        let x: f64 = 1e200 * t;
        tolerance((x * SQRT_2).abs(), hypot(x, x), 4e-16);
    }
    for (x, y, want) in [
        (-INF, -INF, INF),
        (-INF, 0.0, INF),
        (-INF, INF, INF),
        (-INF, NAN, INF),
        (-0.0, -0.0, 0.0),
        (-0.0, 0.0, 0.0),
        (0.0, -0.0, 0.0),
        (0.0, 0.0, 0.0),
        (0.0, -INF, INF),
        (0.0, INF, INF),
        (0.0, NAN, NAN),
        (INF, -INF, INF),
        (INF, 0.0, INF),
        (INF, INF, INF),
        (INF, NAN, INF),
        (NAN, -INF, INF),
        (NAN, 0.0, NAN),
        (NAN, INF, INF),
        (NAN, NAN, NAN),
    ] {
        alike(want, hypot(x, y));
    }
}

#[test]
fn test_log() {
    let expected = [
        1.605231462693063,
        2.046256001870877,
        -1.2841708730962658,
        1.6115563905281545,
        2.265536564487202,
        1.073765220891838,
        1.6542360106073546,
        1.0035467127723465,
        0.6017487901457805,
        2.1617038728473528,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, log(x.abs()));
    }
    for (x, want) in [(-INF, NAN), (-PI, NAN), (-0.0, -INF), (0.0, -INF), (1.0, 0.0), (INF, INF), (NAN, NAN)] {
        alike(want, log(x));
    }
    assert_eq!(log(10.0), LN_10);
}

#[test]
fn test_log10() {
    let expected = [
        0.6971431664250829,
        0.8886776901739321,
        -0.5577083240065893,
        0.6998900476822995,
        0.9839100285068423,
        0.4663303102929515,
        0.7184255711724233,
        0.4358347996891777,
        0.26133617905227036,
        0.938816063486494,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, log10(x.abs()), 4e-16);
    }
    for (x, want) in [(-INF, NAN), (-PI, NAN), (-0.0, -INF), (0.0, -INF), (1.0, 0.0), (INF, INF), (NAN, NAN)] {
        alike(want, log10(x));
    }
    assert_eq!(log10(E), LOG10_E);
}

#[test]
fn test_log2() {
    let expected = [
        2.315859470706219,
        2.9521233862883918,
        -1.852666950270033,
        2.3249844127278863,
        3.268478366538305,
        1.5491157592596971,
        2.3865580889631732,
        1.4478118658170853,
        0.8681399954042511,
        3.1186794572273424,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, log2(x.abs()), 4e-16);
    }
    for (x, want) in [(-INF, NAN), (-PI, NAN), (-0.0, -INF), (0.0, -INF), (1.0, 0.0), (INF, INF), (NAN, NAN)] {
        alike(want, log2(x));
    }
    assert_eq!(log2(E), LOG2_E);
    for i in -1074..=1023 {
        assert_eq!(log2(ldexp(1.0, i)), f64::from(i));
    }
}

#[test]
fn test_pow() {
    let expected = [
        95282.23263164841,
        54811599.3529999,
        0.528591217158944,
        9.758799195728648e-06,
        4328064329.346045,
        844.0676180503455,
        169466.33276191194,
        534.4904014755194,
        66.88182138451415,
        2.0609869004248745e-09,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, pow(10.0, x), 1e-14);
    }
    for (x, y, want) in [
        (-INF, -PI, 0.0),
        (-INF, -3.0, -0.0),
        (-INF, -0.0, 1.0),
        (-INF, 0.0, 1.0),
        (-INF, 1.0, -INF),
        (-INF, 3.0, -INF),
        (-INF, PI, INF),
        (-INF, 0.5, INF),
        (-INF, NAN, NAN),
        (-PI, -INF, 0.0),
        (-PI, -PI, NAN),
        (-PI, -0.0, 1.0),
        (-PI, 0.0, 1.0),
        (-PI, 1.0, -PI),
        (-PI, PI, NAN),
        (-PI, INF, INF),
        (-PI, NAN, NAN),
        (-1.0, -INF, 1.0),
        (-1.0, INF, 1.0),
        (-1.0, NAN, NAN),
        (-0.5, -INF, INF),
        (-0.5, INF, 0.0),
        (-0.0, -INF, INF),
        (-0.0, -PI, INF),
        (-0.0, -0.5, INF),
        (-0.0, -3.0, -INF),
        (-0.0, 3.0, -0.0),
        (-0.0, PI, 0.0),
        (-0.0, 0.5, 0.0),
        (-0.0, INF, 0.0),
        (0.0, -INF, INF),
        (0.0, -PI, INF),
        (0.0, -3.0, INF),
        (0.0, -0.0, 1.0),
        (0.0, 0.0, 1.0),
        (0.0, 3.0, 0.0),
        (0.0, PI, 0.0),
        (0.0, INF, 0.0),
        (0.0, NAN, NAN),
        (0.5, -INF, INF),
        (0.5, INF, 0.0),
        (1.0, -INF, 1.0),
        (1.0, INF, 1.0),
        (1.0, NAN, 1.0),
        (PI, -INF, 0.0),
        (PI, -0.0, 1.0),
        (PI, 0.0, 1.0),
        (PI, 1.0, PI),
        (PI, INF, INF),
        (PI, NAN, NAN),
        (INF, -PI, 0.0),
        (INF, -0.0, 1.0),
        (INF, 0.0, 1.0),
        (INF, 1.0, INF),
        (INF, PI, INF),
        (INF, NAN, NAN),
        (NAN, -PI, NAN),
        (NAN, -0.0, 1.0),
        (NAN, 0.0, 1.0),
        (NAN, 1.0, NAN),
        (NAN, PI, NAN),
        (NAN, NAN, NAN),
        // Issue #7394 overflow checks
        (2.0, 4294967296.0, INF),
        (2.0, -4294967296.0, 0.0),
        (-2.0, 4294967297.0, -INF),
        (0.5, 35184372088832.0, 0.0),
        (0.5, -35184372088832.0, INF),
        (1.0000000000000002, 9.223372036854776e+18, INF),
        (0.9999999999999999, 9.223372036854776e+18, 0.0),
        (-0.9999999999999999, 9.223372036854776e+18, 0.0),
        (-1.0000000000000002, 9.223372036854776e+18, INF),
        // Issue #57465
        (-0.0, 1e+19, 0.0),
        (-0.0, -1e+19, INF),
        (-0.0, 9007199254740991.0, -0.0),
        (-0.0, -9007199254740991.0, -INF),
    ] {
        alike(want, pow(x, y));
    }
}

#[test]
fn test_round() {
    let expected = [5.0, 8.0, -0.0, -5.0, 10.0, 3.0, 5.0, 3.0, 2.0, -9.0];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, round(x));
    }
    for (x, want) in [
        (0.0, 0.0),
        (1.390671161567e-309, 0.0),
        (0.49999999999999994, 0.0),
        (0.5, 1.0),
        (0.5000000000000001, 1.0),
        (-1.5, -2.0),
        (-2.5, -3.0),
        (NAN, NAN),
        (INF, INF),
        (2251799813685249.5, 2251799813685250.0),
        (2251799813685250.5, 2251799813685251.0),
        (4503599627370495.5, 4503599627370496.0),
        (4503599627370497.0, 4503599627370497.0),
    ] {
        alike(want, round(x));
    }
}

#[test]
fn test_signbit() {
    let expected = [false, false, true, true, false, false, false, false, false, true];
    for (x, want) in VF.into_iter().zip(expected) {
        assert_eq!(want, x.is_sign_negative());
    }
    for (x, want) in [(-INF, true), (-0.0, true), (0.0, false), (INF, false), (NAN, false)] {
        assert_eq!(want, x.is_sign_negative());
    }
}

#[test]
fn test_sin() {
    let expected = [
        -0.9646661658600928,
        0.9933822527164654,
        -0.27335587039794396,
        0.955862576850428,
        -0.20994210667799693,
        0.21355787807998605,
        -0.8694568971167362,
        0.4019566681155578,
        0.96778633541688,
        -0.6734405869050345,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        tolerance(want, sin(x), 4e-16);
    }
    for (x, want) in [(-INF, NAN), (-0.0, -0.0), (0.0, 0.0), (INF, NAN), (NAN, NAN)] {
        alike(want, sin(x));
    }
}

#[test]
fn test_sqrt() {
    let expected = [
        2.2313699659365485,
        2.7818829009464263,
        0.5261939349631479,
        2.238437762876394,
        3.104238023605538,
        1.7106657298385224,
        2.286718922705479,
        1.651647635071116,
        1.3510396336454586,
        2.947189299752495,
    ];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, sqrt(x.abs()));
    }
    for (x, want) in
        [(-INF, NAN), (-PI, NAN), (-0.0, -0.0), (0.0, 0.0), (INF, INF), (NAN, NAN), (1e-323, 3.1434555694052576e-162)]
    {
        alike(want, sqrt(x));
    }
}

#[test]
fn test_trunc() {
    let expected = [4.0, 7.0, -0.0, -5.0, 9.0, 2.0, 5.0, 2.0, 1.0, -8.0];
    for (x, want) in VF.into_iter().zip(expected) {
        alike(want, trunc(x));
    }
    for (x, want) in [
        (-INF, -INF),
        (-0.0, -0.0),
        (0.0, 0.0),
        (INF, INF),
        (NAN, NAN),
        (4503599627370495.0, 4503599627370495.0),
        (4503599627370495.5, 4503599627370495.0),
        (4503599627370496.0, 4503599627370496.0),
        (-4503599627370496.0, -4503599627370496.0),
        (-4503599627370495.5, -4503599627370495.0),
        (-4503599627370495.0, -4503599627370495.0),
        (9007199254740992.0, 9007199254740992.0),
        (-9007199254740992.0, -9007199254740992.0),
    ] {
        alike(want, trunc(x));
    }
}

// Check that math functions of high angle values return accurate results.
// Since (vf[i] + large) - large != vf[i], testing for Trig(vf[i] + large)
// == Trig(vf[i]), where large is a multiple of 2*Pi, is misleading.
// Note: Go rounds the untyped constant 100000 * Pi only once.
const LARGE: f64 = 314159.26535897935;

#[test]
fn test_large_sin_and_cos() {
    for (x, (s, c)) in VF.into_iter().zip([
        (-0.9646661658548936, 0.26347521411855596),
        (0.9933822527198507, 0.1148551260555431),
        (-0.273355870362469, 0.961912973266489),
        (0.9558625768536894, 0.2938141149955612),
        (-0.2099421066862689, -0.9777138189880162),
        (0.213557878070309, -0.9769304134451476),
        (-0.8694568970959221, 0.4940088097314977),
        (0.40195666809886327, -0.9156586902175179),
        (0.9677863354045287, -0.251772931436787),
        (-0.6734405869313197, -0.739241351571731),
    ]) {
        tolerance(s, sin(x + LARGE), 1e-14);
        tolerance(c, cos(x + LARGE), 1e-14);
    }
}

#[test]
fn test_trig_reduce() {
    use super::trig_reduce::{trig_reduce, REDUCE_THRESHOLD};
    // For the private reducer, also check the octant directly. The public
    // Sin and Cos only call this function above the reduction threshold.
    let below = f64::from_bits(FRAC_PI_4.to_bits() - 1);
    let above = f64::from_bits(FRAC_PI_4.to_bits() + 1);
    // At the rounded value of Pi/4 the Go reducer returns the previous float.
    assert_eq!(trig_reduce(below), (0, below));
    assert_eq!(trig_reduce(FRAC_PI_4), (0, below));
    assert_eq!(trig_reduce(above), (2, -below));
    // All of the standard inputs and all of the large inputs.
    let inputs = VF.into_iter().chain(VF.map(|x| x + LARGE)).chain([
        PI,
        f64::from_bits(REDUCE_THRESHOLD.to_bits() - 1),
        below,
        FRAC_PI_4,
        above,
    ]);
    for x in inputs {
        let (j, z) = trig_reduce(x);
        let reduced = (j as f64).mul_add(FRAC_PI_4, z);
        tolerance(sin(x), sin(reduced), 1e-14);
        tolerance(cos(x), cos(reduced), 1e-14);
    }
}

// Results for trigHuge[i] calculated with https://github.com/robpike/ivy
// using 4096 bits of working precision. Values requiring less than
// 102 decimal digits were confirmed via https://keisan.casio.com/
#[test]
fn test_huge_sin_and_cos() {
    for (x, s, c) in [
        (268435456.0, -0.9861982118369756, -0.16556897949057875),
        (536870912.0, 0.3265676630185633, -0.9451738260608966),
        (1073741824.0, -0.6173264150460421, 0.7867071229411882),
        (34359738368.0, -0.6444303510232912, -0.764663012496353),
        (1.329227995784916e+36, 0.377820109360752, -0.9258790228548379),
        (1.7668470647783843e+72, -0.35197227524865776, 0.9360104259335379),
        (3.1217485503159922e+144, 0.9591707089436872, -0.2828277764019379),
        (1.8919697882131776e+69, 0.9892603263702362, -0.14616431394103618),
        (2.514859209672214e+105, -0.6071848823564695, -0.7945605821067141),
        (f64::MAX, 0.00496195478918406, -0.9999876894265599),
    ] {
        tolerance(c, cos(x), 1e-14);
        tolerance(c, cos(-x), 1e-14);
        tolerance(s, sin(x), 1e-14);
        tolerance(-s, sin(-x), 1e-14);
    }
}

#[test]
fn test_frexp_and_ldexp() {
    for (x, frac, exp) in [
        (4.9790119248836735, 0.6223764906104592, 3),
        (7.738872474578105, 0.9673590593222631, 3),
        (-0.2768800571920016, -0.5537601143840032, -1),
        (-5.010603618271075, -0.6263254522838844, 3),
        (9.636293707198417, 0.6022683566999011, 4),
        (2.9263772392439646, 0.7315943098109912, 2),
        (5.229083431459307, 0.6536354289324133, 3),
        (2.7279399104360103, 0.6819849776090026, 2),
        (1.825308091680855, 0.9126540458404275, 1),
        (-8.685924768575601, -0.5428702980359751, 4),
    ] {
        let (f, e) = frexp(x);
        alike(frac, f);
        assert_eq!(exp, e);
        alike(x, ldexp(frac, exp));
    }
    for (x, frac, exp) in [(-INF, -INF, 0), (-0.0, -0.0, 0), (0.0, 0.0, 0), (INF, INF, 0), (NAN, NAN, 0)] {
        let (f, e) = frexp(x);
        alike(frac, f);
        assert_eq!(exp, e);
        alike(x, ldexp(frac, exp));
    }
    for (x, frac, exp) in [
        (f64::MIN_POSITIVE, 0.5, -1021),
        (2.225073858507201e-308, 0.9999999999999998, -1022),
        (5e-324, 0.5, -1073),
        (f64::MAX, 0.9999999999999999, 1024),
        (-f64::MIN_POSITIVE, -0.5, -1021),
        (-2.225073858507201e-308, -0.9999999999999998, -1022),
        (-5e-324, -0.5, -1073),
        (-f64::MAX, -0.9999999999999999, 1024),
    ] {
        let (f, e) = frexp(x);
        alike(frac, f);
        assert_eq!(exp, e);
        alike(x, ldexp(frac, exp));
    }
    // Note: ldexp takes i32 here. Use the upstream 32-bit large shift cases.
    for (frac, exp, want) in [
        (0.0, 0, 0.0),
        (0.0, -1075, 0.0),
        (0.0, 1024, 0.0),
        (-0.0, 0, -0.0),
        (-0.0, -1075, -0.0),
        (-0.0, 1024, -0.0),
        (INF, 0, INF),
        (INF, -1024, INF),
        (-INF, 0, -INF),
        (-INF, -1024, -INF),
        (NAN, -1024, NAN),
        (10.0, 1 << 24, INF),
        (10.0, -(1 << 24), 0.0),
        (f64::MIN_POSITIVE, -52, 5e-324),
        (2.225073858507201e-308, -51, 1e-323),
        (5e-324, 1074, 1.0),
        (f64::MAX, -2097, 1e-323),
        (1.0, -1075, 0.0),
        (-1.0, -1075, -0.0),
        (1.0, 1024, INF),
        (-1.0, 1024, -INF),
        (1.0000000000000002, -1075, 5e-324),
        (1.0, -1075, 0.0),
    ] {
        alike(want, ldexp(frac, exp));
    }
}

#[test]
fn test_integer_limits() {
    assert_eq!(usize::MAX.wrapping_add(1), 0);
    assert_eq!(u8::MAX.wrapping_add(1), 0);
    assert_eq!(u16::MAX.wrapping_add(1), 0);
    assert_eq!(u32::MAX.wrapping_add(1), 0);
    assert_eq!(u64::MAX.wrapping_add(1), 0);
    assert_eq!(isize::MAX.wrapping_add(1), isize::MIN);
    assert_eq!(i8::MAX.wrapping_add(1), i8::MIN);
    assert_eq!(i16::MAX.wrapping_add(1), i16::MIN);
    assert_eq!(i32::MAX.wrapping_add(1), i32::MIN);
    assert_eq!(i64::MAX.wrapping_add(1), i64::MIN);
}
