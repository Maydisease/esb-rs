# Task "go_math": the rest of Go's `math` package that esbuild's output depends on

esbuild computes CSS colors, gradients and `calc()` values with Go's `math` functions, and the digits
that come out end up in the output. Rust's `f64` methods call the platform's C library, which can
differ from Go in the last bit. `internal/go_std/src/math.rs` already has Go-compatible `pow`, `log10`
and `mod` (read it first, including how it handles what the Go compiler does on arm64, such as fused
multiply-add). Add the rest, ported from the Go standard library source
(`$(go env GOROOT)/src/math`, keep the license headers): find every `math.` function used in
`reference/esbuild/internal` and `reference/esbuild/pkg` (not in tests), at least `Sin`, `Cos`,
`Atan2`, `Cbrt`, `Log2`, `Exp`, `Log`, `Hypot`, `Trunc`, `Round`, `Floor`, `Ceil`, `Sqrt`, `Abs`,
`Signbit`, `Copysign`, `IsNaN`, `IsInf`, `Inf`, `NaN`, `MaxInt*` where the standard library's result
isn't already guaranteed to be identical (say which ones are and why).

Then remove the TODO in `internal/helpers/src/float.rs`: make it use these functions instead of the
platform math library, and extend the `helpers` oracle to cover its functions with the new inputs.

The oracle compares results bit for bit with Go for hundreds of thousands of inputs per function:
random bit patterns, values near every branch point and table boundary in the Go source, exact
multiples of pi/4, subnormals, huge and tiny values, signed zeros, infinities and NaNs. The golden
data was generated on arm64; write down in the report which results could differ on another
processor and why. Keep the golden file under 3 MB (store a hash per block of results, like
`js_lexer` does for transcripts, with a way to print one block when it differs).

Files you may touch: `internal/go_std/**`, `tools/oracle/go_std/**`, `internal/helpers/src/float.rs`,
`internal/helpers/tests/**`, `tools/oracle/helpers/**`. Build directory name: `agent-go_math`. Accept
with `tools/accept.sh go_std helpers`.
