use go_std::math;

/// This wraps float64 math operations. Why does this exist? The Go compiler
/// contains some optimizations to take advantage of "fused multiply and add"
/// (FMA) instructions on certain processors. These instructions lead to
/// different output on those processors, which means esbuild's output is no
/// longer deterministic across all platforms. From the Go specification itself
/// (https://go.dev/ref/spec#Floating_point_operators):
///
/// An implementation may combine multiple floating-point operations into a
/// single fused operation, possibly across statements, and produce a result
/// that differs from the value obtained by executing and rounding the
/// instructions individually. An explicit floating-point type conversion
/// rounds to the precision of the target type, preventing fusion that would
/// discard that rounding.
///
/// For instance, some architectures provide a "fused multiply and add" (FMA)
/// instruction that computes x*y + z without rounding the intermediate result
/// x*y.
///
/// Therefore we need to add explicit type conversions such as "float64(x)" to
/// prevent optimizations that break correctness. Rather than adding them on a
/// case-by-case basis as real correctness issues are discovered, we instead
/// preemptively force them to be added everywhere by using this wrapper type
/// for all floating-point math.
///
/// Note: Rust doesn't fuse these operations implicitly. The math functions
/// themselves use Go's arm64 rounding, including its explicit fused steps.
#[derive(Clone, Copy, PartialEq, PartialOrd, Default, Debug)]
pub struct F64 {
    value: f64,
}

#[inline]
pub fn new_f64(a: f64) -> F64 {
    F64 { value: a }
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
        new_f64(math::sin(self.value))
    }

    pub fn cos(self) -> F64 {
        new_f64(math::cos(self.value))
    }

    pub fn log2(self) -> F64 {
        new_f64(math::log2(self.value))
    }

    #[inline]
    pub fn round(self) -> F64 {
        new_f64(math::round(self.value))
    }

    #[inline]
    pub fn floor(self) -> F64 {
        new_f64(math::floor(self.value))
    }

    #[inline]
    pub fn ceil(self) -> F64 {
        new_f64(math::ceil(self.value))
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
        new_f64(math::sqrt(self.value))
    }

    pub fn cbrt(self) -> F64 {
        new_f64(math::cbrt(self.value))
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
        new_f64(math::pow(self.value, b.value))
    }

    pub fn pow_const(self, b: f64) -> F64 {
        new_f64(math::pow(self.value, b))
    }

    pub fn atan2(self, b: F64) -> F64 {
        new_f64(math::atan2(self.value, b.value))
    }

    #[inline]
    pub fn with_sign_from(self, b: F64) -> F64 {
        new_f64(self.value.copysign(b.value))
    }
}

pub fn min2(a: F64, b: F64) -> F64 {
    new_f64(math::min(a.value, b.value))
}

pub fn max2(a: F64, b: F64) -> F64 {
    new_f64(math::max(a.value, b.value))
}

pub fn min3(a: F64, b: F64, c: F64) -> F64 {
    new_f64(math::min(math::min(a.value, b.value), c.value))
}

pub fn max3(a: F64, b: F64, c: F64) -> F64 {
    new_f64(math::max(math::max(a.value, b.value), c.value))
}

pub fn lerp(a: F64, b: F64, t: F64) -> F64 {
    b.sub(a).mul(t).add(a)
}
