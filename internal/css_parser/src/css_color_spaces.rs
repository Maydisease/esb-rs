//! Port of esbuild's "internal/css_parser/css_color_spaces.go".

#![allow(clippy::excessive_precision)] // Keep the reference matrix coefficients.

// Wrap float64 math to avoid compiler optimizations that break determinism
// Note: Go explicitly rounds after each F64 operation, including in matrix
// products and interpolation. Do not fuse them with mul_add. The elementary
// functions themselves use the arm64 operations in go_std::math.
pub(crate) use helpers::{lerp, max2, max3, min2, min3, new_f64, F64};

// Reference: https://drafts.csswg.org/css-color/#color-conversion-code

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ColorSpace {
    #[default]
    A98Rgb,
    DisplayP3,
    Hsl,
    Hwb,
    Lab,
    Lch,
    Oklab,
    Oklch,
    ProphotoRgb,
    Rec2020,
    Srgb,
    SrgbLinear,
    Xyz,
    XyzD50,
    XyzD65,
}

impl ColorSpace {
    pub(crate) fn is_polar(self) -> bool {
        matches!(self, Self::Hsl | Self::Hwb | Self::Lch | Self::Oklch)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[allow(clippy::enum_variant_names)]
pub(crate) enum HueMethod {
    #[default]
    ShorterHue,
    LongerHue,
    IncreasingHue,
    DecreasingHue,
}

pub(crate) fn lin_srgb(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let f = |val: F64| {
        let abs = val.abs();
        if abs.value() < 0.04045 {
            val.div_const(12.92)
        } else {
            abs.add_const(0.055).div_const(1.055).pow_const(2.4).with_sign_from(val)
        }
    };
    (f(r), f(g), f(b))
}

pub(crate) fn gam_srgb(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let f = |val: F64| {
        let abs = val.abs();
        if abs.value() > 0.0031308 {
            abs.pow_const(1.0 / 2.4).mul_const(1.055).sub_const(0.055).with_sign_from(val)
        } else {
            val.mul_const(12.92)
        }
    };
    (f(r), f(g), f(b))
}

pub(crate) fn lin_srgb_to_xyz(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let m = [
        506752.0 / 1228815.0,
        87881.0 / 245763.0,
        12673.0 / 70218.0,
        87098.0 / 409605.0,
        175762.0 / 245763.0,
        12673.0 / 175545.0,
        7918.0 / 409605.0,
        87881.0 / 737289.0,
        1001167.0 / 1053270.0,
    ];
    multiply_matrices(m, r, g, b)
}

pub(crate) fn xyz_to_lin_srgb(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let m = [
        12831.0 / 3959.0,
        -329.0 / 214.0,
        -1974.0 / 3959.0,
        -851781.0 / 878810.0,
        1648619.0 / 878810.0,
        36519.0 / 878810.0,
        705.0 / 12673.0,
        -2585.0 / 12673.0,
        705.0 / 667.0,
    ];
    multiply_matrices(m, x, y, z)
}

pub(crate) fn lin_p3(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    lin_srgb(r, g, b)
}

pub(crate) fn gam_p3(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    gam_srgb(r, g, b)
}

pub(crate) fn lin_p3_to_xyz(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let m = [
        608311.0 / 1250200.0,
        189793.0 / 714400.0,
        198249.0 / 1000160.0,
        35783.0 / 156275.0,
        247089.0 / 357200.0,
        198249.0 / 2500400.0,
        0.0,
        32229.0 / 714400.0,
        5220557.0 / 5000800.0,
    ];
    multiply_matrices(m, r, g, b)
}

pub(crate) fn xyz_to_lin_p3(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let m = [
        446124.0 / 178915.0,
        -333277.0 / 357830.0,
        -72051.0 / 178915.0,
        -14852.0 / 17905.0,
        63121.0 / 35810.0,
        423.0 / 17905.0,
        11844.0 / 330415.0,
        -50337.0 / 660830.0,
        316169.0 / 330415.0,
    ];
    multiply_matrices(m, x, y, z)
}

pub(crate) fn lin_prophoto(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let f = |val: F64| {
        const ET2: f64 = 16.0 / 512.0;
        let abs = val.abs();
        if abs.value() <= ET2 {
            val.div_const(16.0)
        } else {
            abs.pow_const(1.8).with_sign_from(val)
        }
    };
    (f(r), f(g), f(b))
}

pub(crate) fn gam_prophoto(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let f = |val: F64| {
        const ET: f64 = 1.0 / 512.0;
        let abs = val.abs();
        if abs.value() >= ET {
            abs.pow_const(1.0 / 1.8).with_sign_from(val)
        } else {
            val.mul_const(16.0)
        }
    };
    (f(r), f(g), f(b))
}

pub(crate) fn lin_prophoto_to_xyz(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let m = [
        0.7977604896723027,
        0.13518583717574031,
        0.0313493495815248,
        0.2880711282292934,
        0.7118432178101014,
        0.00008565396060525902,
        0.0,
        0.0,
        0.8251046025104601,
    ];
    multiply_matrices(m, r, g, b)
}

pub(crate) fn xyz_to_lin_prophoto(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let m = [
        1.3457989731028281,
        -0.25558010007997534,
        -0.05110628506753401,
        -0.5446224939028347,
        1.5082327413132781,
        0.02053603239147973,
        0.0,
        0.0,
        1.2119675456389454,
    ];
    multiply_matrices(m, x, y, z)
}

pub(crate) fn lin_a98rgb(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let f = |val: F64| val.abs().pow_const(563.0 / 256.0).with_sign_from(val);
    (f(r), f(g), f(b))
}

pub(crate) fn gam_a98rgb(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let f = |val: F64| val.abs().pow_const(256.0 / 563.0).with_sign_from(val);
    (f(r), f(g), f(b))
}

pub(crate) fn lin_a98rgb_to_xyz(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let m = [
        573536.0 / 994567.0,
        263643.0 / 1420810.0,
        187206.0 / 994567.0,
        591459.0 / 1989134.0,
        6239551.0 / 9945670.0,
        374412.0 / 4972835.0,
        53769.0 / 1989134.0,
        351524.0 / 4972835.0,
        4929758.0 / 4972835.0,
    ];
    multiply_matrices(m, r, g, b)
}

pub(crate) fn xyz_to_lin_a98rgb(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let m = [
        1829569.0 / 896150.0,
        -506331.0 / 896150.0,
        -308931.0 / 896150.0,
        -851781.0 / 878810.0,
        1648619.0 / 878810.0,
        36519.0 / 878810.0,
        16779.0 / 1248040.0,
        -147721.0 / 1248040.0,
        1266979.0 / 1248040.0,
    ];
    multiply_matrices(m, x, y, z)
}

pub(crate) fn lin_2020(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let f = |val: F64| {
        // Note: Go rounds alpha - 1 only after subtraction.
        const ALPHA: f64 = 1.09929682680944;
        // Note: Go evaluates beta * 4.5 as an exact decimal constant.
        let abs = val.abs();
        if abs.value() < 0.0812428582986315 {
            val.div_const(4.5)
        } else {
            abs.add_const(0.09929682680944).div_const(ALPHA).pow_const(1.0 / 0.45).with_sign_from(val)
        }
    };
    (f(r), f(g), f(b))
}

pub(crate) fn gam_2020(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let f = |val: F64| {
        // Note: Go rounds alpha - 1 only after subtraction.
        const ALPHA: f64 = 1.09929682680944;
        const BETA: f64 = 0.018053968510807;
        let abs = val.abs();
        if abs.value() > BETA {
            abs.pow_const(0.45).mul_const(ALPHA).sub_const(0.09929682680944).with_sign_from(val)
        } else {
            val.mul_const(4.5)
        }
    };
    (f(r), f(g), f(b))
}

pub(crate) fn lin_2020_to_xyz(r: F64, g: F64, b: F64) -> (F64, F64, F64) {
    let m = [
        63426534.0 / 99577255.0,
        20160776.0 / 139408157.0,
        47086771.0 / 278816314.0,
        26158966.0 / 99577255.0,
        472592308.0 / 697040785.0,
        8267143.0 / 139408157.0,
        0.0,
        19567812.0 / 697040785.0,
        295819943.0 / 278816314.0,
    ];
    multiply_matrices(m, r, g, b)
}

pub(crate) fn xyz_to_lin_2020(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let m = [
        30757411.0 / 17917100.0,
        -6372589.0 / 17917100.0,
        -4539589.0 / 17917100.0,
        -19765991.0 / 29648200.0,
        47925759.0 / 29648200.0,
        467509.0 / 29648200.0,
        792561.0 / 44930125.0,
        -1921689.0 / 44930125.0,
        42328811.0 / 44930125.0,
    ];
    multiply_matrices(m, x, y, z)
}

pub(crate) fn d65_to_d50(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let m = [
        1.0479297925449969,
        0.022946870601609652,
        -0.05019226628920524,
        0.02962780877005599,
        0.9904344267538799,
        -0.017073799063418826,
        -0.009243040646204504,
        0.015055191490298152,
        0.7518742814281371,
    ];
    multiply_matrices(m, x, y, z)
}

pub(crate) fn d50_to_d65(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let m = [
        0.955473421488075,
        -0.02309845494876471,
        0.06325924320057072,
        -0.0283697093338637,
        1.0099953980813041,
        0.021041441191917323,
        0.012314014864481998,
        -0.020507649298898964,
        1.330365926242124,
    ];
    multiply_matrices(m, x, y, z)
}

// Note: Go evaluates the D50 ratios as rational constants before rounding.
const D50_X: f64 = 3457.0 / 3585.0;
const D50_Z: f64 = 2958.0 / 3585.0;

pub(crate) fn xyz_to_lab(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    const EPSILON: f64 = 216.0 / 24389.0;
    const KAPPA: f64 = 24389.0 / 27.0;

    let x = x.div_const(D50_X);
    let z = z.div_const(D50_Z);

    let f0 = if x.value() > EPSILON { x.cbrt() } else { x.mul_const(KAPPA).add_const(16.0).div_const(116.0) };
    let f1 = if y.value() > EPSILON { y.cbrt() } else { y.mul_const(KAPPA).add_const(16.0).div_const(116.0) };
    let f2 = if z.value() > EPSILON { z.cbrt() } else { z.mul_const(KAPPA).add_const(16.0).div_const(116.0) };

    (f1.mul_const(116.0).sub_const(16.0), f0.sub(f1).mul_const(500.0), f1.sub(f2).mul_const(200.0))
}

pub(crate) fn lab_to_xyz(l: F64, a: F64, b: F64) -> (F64, F64, F64) {
    const KAPPA: f64 = 24389.0 / 27.0;
    const EPSILON: f64 = 216.0 / 24389.0;

    let f1 = l.add_const(16.0).div_const(116.0);
    let f0 = a.div_const(500.0).add(f1);
    let f2 = f1.sub(b.div_const(200.0));
    let f0_3 = f0.cubed();
    let f2_3 = f2.cubed();

    let x = if f0_3.value() > EPSILON { f0_3 } else { f0.mul_const(116.0).sub_const(16.0).div_const(KAPPA) };
    let y = if l.value() > KAPPA * EPSILON { l.add_const(16.0).div_const(116.0).cubed() } else { l.div_const(KAPPA) };
    let z = if f2_3.value() > EPSILON { f2_3 } else { f2.mul_const(116.0).sub_const(16.0).div_const(KAPPA) };

    (x.mul_const(D50_X), y, z.mul_const(D50_Z))
}

pub(crate) fn lab_to_lch(l: F64, a: F64, b: F64) -> (F64, F64, F64) {
    let mut hue = b.atan2(a).mul_const(180.0 / std::f64::consts::PI);
    if hue.value() < 0.0 {
        hue = hue.add_const(360.0);
    }
    (l, a.squared().add(b.squared()).sqrt(), hue)
}

pub(crate) fn lch_to_lab(l: F64, c: F64, h: F64) -> (F64, F64, F64) {
    (l, h.mul_const(std::f64::consts::PI / 180.0).cos().mul(c), h.mul_const(std::f64::consts::PI / 180.0).sin().mul(c))
}

pub(crate) fn xyz_to_oklab(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let xyz_to_lms = [
        0.8190224432164319,
        0.3619062562801221,
        -0.12887378261216414,
        0.0329836671980271,
        0.9292868468965546,
        0.03614466816999844,
        0.048177199566046255,
        0.26423952494422764,
        0.6335478258136937,
    ];
    let lms_to_oklab = [
        0.2104542553,
        0.7936177850,
        -0.0040720468,
        1.9779984951,
        -2.4285922050,
        0.4505937099,
        0.0259040371,
        0.7827717662,
        -0.8086757660,
    ];
    let (l, m, s) = multiply_matrices(xyz_to_lms, x, y, z);
    multiply_matrices(lms_to_oklab, l.cbrt(), m.cbrt(), s.cbrt())
}

pub(crate) fn oklab_to_xyz(l: F64, a: F64, b: F64) -> (F64, F64, F64) {
    let lms_to_xyz = [
        1.2268798733741557,
        -0.5578149965554813,
        0.28139105017721583,
        -0.04057576262431372,
        1.1122868293970594,
        -0.07171106666151701,
        -0.07637294974672142,
        -0.4214933239627914,
        1.5869240244272418,
    ];
    let oklab_to_lms = [
        0.99999999845051981432,
        0.39633779217376785678,
        0.21580375806075880339,
        1.0000000088817607767,
        -0.1055613423236563494,
        -0.063854174771705903402,
        1.0000000546724109177,
        -0.089484182094965759684,
        -1.2914855378640917399,
    ];
    let (l, m, s) = multiply_matrices(oklab_to_lms, l, a, b);
    multiply_matrices(lms_to_xyz, l.cubed(), m.cubed(), s.cubed())
}

pub(crate) fn oklab_to_oklch(l: F64, a: F64, b: F64) -> (F64, F64, F64) {
    lab_to_lch(l, a, b)
}

pub(crate) fn oklch_to_oklab(l: F64, c: F64, h: F64) -> (F64, F64, F64) {
    lch_to_lab(l, c, h)
}

fn multiply_matrices(a: [f64; 9], b0: F64, b1: F64, b2: F64) -> (F64, F64, F64) {
    (
        b0.mul_const(a[0]).add(b1.mul_const(a[1])).add(b2.mul_const(a[2])),
        b0.mul_const(a[3]).add(b1.mul_const(a[4])).add(b2.mul_const(a[5])),
        b0.mul_const(a[6]).add(b1.mul_const(a[7])).add(b2.mul_const(a[8])),
    )
}

fn delta_eok(l1: F64, a1: F64, b1: F64, l2: F64, a2: F64, b2: F64) -> F64 {
    let dl_sq = l1.sub(l2).squared();
    let da_sq = a1.sub(a2).squared();
    let db_sq = b1.sub(b2).squared();
    dl_sq.add(da_sq).add(db_sq).sqrt()
}

pub(crate) fn gamut_mapping_xyz_to_srgb(x: F64, y: F64, z: F64) -> (F64, F64, F64) {
    let (l, a, b) = xyz_to_oklab(x, y, z);
    let (origin_l, mut origin_c, origin_h) = oklab_to_oklch(l, a, b);

    if origin_l.value() >= 1.0 || origin_l.value() <= 0.0 {
        return (origin_l, origin_l, origin_l);
    }

    let oklch_to_srgb = |l, c, h| {
        let (l, a, b) = oklch_to_oklab(l, c, h);
        let (x, y, z) = oklab_to_xyz(l, a, b);
        let (r, g, b) = xyz_to_lin_srgb(x, y, z);
        gam_srgb(r, g, b)
    };

    let srgb_to_oklab = |r, g, b| {
        let (r, g, b) = lin_srgb(r, g, b);
        let (x, y, z) = lin_srgb_to_xyz(r, g, b);
        xyz_to_oklab(x, y, z)
    };

    let in_gamut = |r: F64, g: F64, b: F64| {
        r.value() >= 0.0
            && r.value() <= 1.0
            && g.value() >= 0.0
            && g.value() <= 1.0
            && b.value() >= 0.0
            && b.value() <= 1.0
    };

    let (mut r, mut g, mut b) = oklch_to_srgb(origin_l, origin_c, origin_h);
    if in_gamut(r, g, b) {
        return (r, g, b);
    }

    const JND: f64 = 0.02;
    const EPSILON: f64 = 0.0001;
    let mut min = new_f64(0.0);
    let mut max = origin_c;

    let clip = |x: F64| {
        if x.value() < 0.0 {
            return new_f64(0.0);
        }
        if x.value() > 1.0 {
            return new_f64(1.0);
        }
        x
    };

    while max.sub(min).value() > EPSILON {
        let chroma = min.add(max).div_const(2.0);
        origin_c = chroma;
        (r, g, b) = oklch_to_srgb(origin_l, origin_c, origin_h);
        if in_gamut(r, g, b) {
            min = chroma;
            continue;
        }

        let (clipped_r, clipped_g, clipped_b) = (clip(r), clip(g), clip(b));
        let (l1, a1, b1) = srgb_to_oklab(clipped_r, clipped_g, clipped_b);
        let (l2, a2, b2) = srgb_to_oklab(r, g, b);
        let e = delta_eok(l1, a1, b1, l2, a2, b2);
        if e.value() < JND {
            return (clipped_r, clipped_g, clipped_b);
        }
        max = chroma;
    }
    (r, g, b)
}

fn hsl_to_rgb(hue: F64, sat: F64, light: F64) -> (F64, F64, F64) {
    let hue = hue.div_const(360.0);
    let hue = hue.sub(hue.floor());
    let hue = hue.mul_const(360.0);

    let sat = sat.div_const(100.0);
    let light = light.div_const(100.0);

    let f = |n: f64| {
        let k = hue.div_const(30.0).add_const(n);
        let k = k.div_const(12.0);
        let k = k.sub(k.floor());
        let k = k.mul_const(12.0);
        let a = min2(light, light.neg().add_const(1.0)).mul(sat);
        light.sub(max2(new_f64(-1.0), min3(k.sub_const(3.0), k.neg().add_const(9.0), new_f64(1.0))).mul(a))
    };
    (f(0.0), f(8.0), f(4.0))
}

pub(crate) fn rgb_to_hsl(red: F64, green: F64, blue: F64) -> (F64, F64, F64) {
    let max = max3(red, green, blue);
    let min = min3(red, green, blue);
    let (mut hue, mut sat, light) = (new_f64(go_std::math::NAN), new_f64(0.0), min.add(max).div_const(2.0));
    let d = max.sub(min);

    if d.value() != 0.0 {
        let div = min2(light, light.neg().add_const(1.0));
        if div.value() != 0.0 {
            sat = max.sub(light).div(div);
        }
        if max == red {
            hue = green.sub(blue).div(d);
            if green.value() < blue.value() {
                hue = hue.add_const(6.0);
            }
        } else if max == green {
            hue = blue.sub(red).div(d).add_const(2.0);
        } else if max == blue {
            hue = red.sub(green).div(d).add_const(4.0);
        }
        hue = hue.mul_const(60.0);
    }
    (hue, sat.mul_const(100.0), light.mul_const(100.0))
}

fn hwb_to_rgb(hue: F64, white: F64, black: F64) -> (F64, F64, F64) {
    let white = white.div_const(100.0);
    let black = black.div_const(100.0);
    if white.add(black).value() >= 1.0 {
        let gray = white.div(white.add(black));
        return (gray, gray, gray);
    }
    let delta = white.add(black).neg().add_const(1.0);
    let (r, g, b) = hsl_to_rgb(hue, new_f64(100.0), new_f64(50.0));
    let r = delta.mul(r).add(white);
    let g = delta.mul(g).add(white);
    let b = delta.mul(b).add(white);
    (r, g, b)
}

pub(crate) fn rgb_to_hwb(red: F64, green: F64, blue: F64) -> (F64, F64, F64) {
    let (h, _, _) = rgb_to_hsl(red, green, blue);
    let white = min3(red, green, blue);
    let black = max3(red, green, blue).neg().add_const(1.0);
    (h, white.mul_const(100.0), black.mul_const(100.0))
}

pub(crate) fn xyz_to_color_space(x: F64, y: F64, z: F64, color_space: ColorSpace) -> (F64, F64, F64) {
    use ColorSpace::*;
    match color_space {
        A98Rgb => {
            let (a, b, c) = xyz_to_lin_a98rgb(x, y, z);
            gam_a98rgb(a, b, c)
        }
        DisplayP3 => {
            let (a, b, c) = xyz_to_lin_p3(x, y, z);
            gam_p3(a, b, c)
        }
        Hsl => {
            let (a, b, c) = xyz_to_lin_srgb(x, y, z);
            let (a, b, c) = gam_srgb(a, b, c);
            rgb_to_hsl(a, b, c)
        }
        Hwb => {
            let (a, b, c) = xyz_to_lin_srgb(x, y, z);
            let (a, b, c) = gam_srgb(a, b, c);
            rgb_to_hwb(a, b, c)
        }
        Lab => {
            let (a, b, c) = d65_to_d50(x, y, z);
            xyz_to_lab(a, b, c)
        }
        Lch => {
            let (a, b, c) = d65_to_d50(x, y, z);
            let (a, b, c) = xyz_to_lab(a, b, c);
            lab_to_lch(a, b, c)
        }
        Oklab => xyz_to_oklab(x, y, z),
        Oklch => {
            let (a, b, c) = xyz_to_oklab(x, y, z);
            oklab_to_oklch(a, b, c)
        }
        ProphotoRgb => {
            let (a, b, c) = d65_to_d50(x, y, z);
            let (a, b, c) = xyz_to_lin_prophoto(a, b, c);
            gam_prophoto(a, b, c)
        }
        Rec2020 => {
            let (a, b, c) = xyz_to_lin_2020(x, y, z);
            gam_2020(a, b, c)
        }
        Srgb => {
            let (a, b, c) = xyz_to_lin_srgb(x, y, z);
            gam_srgb(a, b, c)
        }
        SrgbLinear => xyz_to_lin_srgb(x, y, z),
        Xyz | XyzD65 => (x, y, z),
        XyzD50 => d65_to_d50(x, y, z),
    }
}

pub(crate) fn color_space_to_xyz(v0: F64, v1: F64, v2: F64, color_space: ColorSpace) -> (F64, F64, F64) {
    use ColorSpace::*;
    match color_space {
        A98Rgb => {
            let (a, b, c) = lin_a98rgb(v0, v1, v2);
            lin_a98rgb_to_xyz(a, b, c)
        }
        DisplayP3 => {
            let (a, b, c) = lin_p3(v0, v1, v2);
            lin_p3_to_xyz(a, b, c)
        }
        Hsl => {
            let (a, b, c) = hsl_to_rgb(v0, v1, v2);
            let (a, b, c) = lin_srgb(a, b, c);
            lin_srgb_to_xyz(a, b, c)
        }
        Hwb => {
            let (a, b, c) = hwb_to_rgb(v0, v1, v2);
            let (a, b, c) = lin_srgb(a, b, c);
            lin_srgb_to_xyz(a, b, c)
        }
        Lab => {
            let (a, b, c) = lab_to_xyz(v0, v1, v2);
            d50_to_d65(a, b, c)
        }
        Lch => {
            let (a, b, c) = lch_to_lab(v0, v1, v2);
            let (a, b, c) = lab_to_xyz(a, b, c);
            d50_to_d65(a, b, c)
        }
        Oklab => oklab_to_xyz(v0, v1, v2),
        Oklch => {
            let (a, b, c) = oklch_to_oklab(v0, v1, v2);
            oklab_to_xyz(a, b, c)
        }
        ProphotoRgb => {
            let (a, b, c) = lin_prophoto(v0, v1, v2);
            let (a, b, c) = lin_prophoto_to_xyz(a, b, c);
            d50_to_d65(a, b, c)
        }
        Rec2020 => {
            let (a, b, c) = lin_2020(v0, v1, v2);
            lin_2020_to_xyz(a, b, c)
        }
        Srgb => {
            let (a, b, c) = lin_srgb(v0, v1, v2);
            lin_srgb_to_xyz(a, b, c)
        }
        SrgbLinear => lin_srgb_to_xyz(v0, v1, v2),
        Xyz | XyzD65 => (v0, v1, v2),
        XyzD50 => d50_to_d65(v0, v1, v2),
    }
}
