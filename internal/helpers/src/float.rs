/// This wraps float64 math operations. Why does this exist? The Go compiler
/// contains some optimizations to take advantage of "fused multiply and add"
/// (FMA) instructions on certain processors. These instructions lead to
/// different output on those processors, which means esbuild's output is no
/// longer deterministic across all platforms. So the Go code forces all
/// floating-point math through this wrapper type.
///
/// Rust never fuses floating-point operations on its own, so the wrapper
/// isn't needed for that here. It's kept so that code using it ports over
/// unchanged.
///
/// TODO: "sin", "cos", "log2", "cbrt", "pow", and "atan2" currently call the
/// platform's math library. Go implements these in pure Go on the platforms
/// esbuild ships for, and the results can differ in the last bit. They need
/// to be replaced with ports of Go's implementations (in "go_std") before the
/// CSS color code that depends on them can match Go's output exactly.
#[derive(Clone, Copy, PartialEq, PartialOrd, Default, Debug)]
pub struct F64 {
    value: f64,
}

#[inline]
pub fn new_f64(a: f64) -> F64 {
    F64 { value: a }
}

// Go's "math.Min", which differs from "f64::min" for NaN and negative zero
fn go_min(x: f64, y: f64) -> f64 {
    if x == f64::NEG_INFINITY || y == f64::NEG_INFINITY {
        return f64::NEG_INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 && x == y {
        if x.is_sign_negative() {
            return x;
        }
        return y;
    }
    if x < y {
        x
    } else {
        y
    }
}

// Go's "math.Max", which differs from "f64::max" for NaN and negative zero
fn go_max(x: f64, y: f64) -> f64 {
    if x == f64::INFINITY || y == f64::INFINITY {
        return f64::INFINITY;
    }
    if x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    if x == 0.0 && x == y {
        if x.is_sign_negative() {
            return y;
        }
        return x;
    }
    if x > y {
        x
    } else {
        y
    }
}

impl F64 {
    #[inline]
    pub fn value(self) -> f64 {
        self.value
    }

    #[inline]
    pub fn is_nan(self) -> bool {
        self.value.is_nan()
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn neg(self) -> F64 {
        new_f64(-self.value)
    }

    #[inline]
    pub fn abs(self) -> F64 {
        new_f64(self.value.abs())
    }

    pub fn sin(self) -> F64 {
        new_f64(self.value.sin())
    }

    pub fn cos(self) -> F64 {
        new_f64(self.value.cos())
    }

    pub fn log2(self) -> F64 {
        new_f64(self.value.log2())
    }

    #[inline]
    pub fn round(self) -> F64 {
        new_f64(self.value.round())
    }

    #[inline]
    pub fn floor(self) -> F64 {
        new_f64(self.value.floor())
    }

    #[inline]
    pub fn ceil(self) -> F64 {
        new_f64(self.value.ceil())
    }

    #[inline]
    pub fn squared(self) -> F64 {
        self.mul(self)
    }

    #[inline]
    pub fn cubed(self) -> F64 {
        self.mul(self).mul(self)
    }

    #[inline]
    pub fn sqrt(self) -> F64 {
        new_f64(self.value.sqrt())
    }

    pub fn cbrt(self) -> F64 {
        new_f64(self.value.cbrt())
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn add(self, b: F64) -> F64 {
        new_f64(self.value + b.value)
    }

    #[inline]
    pub fn add_const(self, b: f64) -> F64 {
        new_f64(self.value + b)
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn sub(self, b: F64) -> F64 {
        new_f64(self.value - b.value)
    }

    #[inline]
    pub fn sub_const(self, b: f64) -> F64 {
        new_f64(self.value - b)
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn mul(self, b: F64) -> F64 {
        new_f64(self.value * b.value)
    }

    #[inline]
    pub fn mul_const(self, b: f64) -> F64 {
        new_f64(self.value * b)
    }

    #[inline]
    #[allow(clippy::should_implement_trait)]
    pub fn div(self, b: F64) -> F64 {
        new_f64(self.value / b.value)
    }

    #[inline]
    pub fn div_const(self, b: f64) -> F64 {
        new_f64(self.value / b)
    }

    pub fn pow(self, b: F64) -> F64 {
        new_f64(self.value.powf(b.value))
    }

    pub fn pow_const(self, b: f64) -> F64 {
        new_f64(self.value.powf(b))
    }

    pub fn atan2(self, b: F64) -> F64 {
        new_f64(self.value.atan2(b.value))
    }

    #[inline]
    pub fn with_sign_from(self, b: F64) -> F64 {
        new_f64(self.value.copysign(b.value))
    }
}

pub fn min2(a: F64, b: F64) -> F64 {
    new_f64(go_min(a.value, b.value))
}

pub fn max2(a: F64, b: F64) -> F64 {
    new_f64(go_max(a.value, b.value))
}

pub fn min3(a: F64, b: F64, c: F64) -> F64 {
    new_f64(go_min(go_min(a.value, b.value), c.value))
}

pub fn max3(a: F64, b: F64, c: F64) -> F64 {
    new_f64(go_max(go_max(a.value, b.value), c.value))
}

pub fn lerp(a: F64, b: F64, t: F64) -> F64 {
    b.sub(a).mul(t).add(a)
}
