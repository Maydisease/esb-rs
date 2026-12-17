use super::*;

impl Printer<'_> {
    pub(super) fn print_number(&mut self, value: f64, level: L) {
        let abs_value = value.abs();
        if value.is_nan() {
            self.print_space_before_identifier();
            if self.with_nesting != 0 {
                // "with (x) NaN" really means "x.NaN" so avoid identifiers when "with" is present
                let wrap = level >= LMultiply;
                if wrap {
                    self.print("(");
                }
                if self.options.minify_whitespace {
                    self.print("0/0");
                } else {
                    self.print("0 / 0");
                }
                if wrap {
                    self.print(")");
                }
            } else {
                self.print("NaN");
            }
        } else if value.is_infinite() {
            // "with (x) Infinity" really means "x.Infinity" so avoid identifiers when "with" is present
            let wrap = ((self.options.minify_syntax || self.with_nesting != 0) && level >= LMultiply)
                || (value == f64::NEG_INFINITY && level >= LPrefix);
            if wrap {
                self.print("(");
            }
            if value == f64::NEG_INFINITY {
                self.print_space_before_operator(UnOpNeg);
                self.print("-");
            } else {
                self.print_space_before_identifier();
            }
            if !self.options.minify_syntax && self.with_nesting == 0 {
                self.print("Infinity");
            } else if self.options.minify_whitespace {
                self.print("1/0");
            } else {
                self.print("1 / 0");
            }
            if wrap {
                self.print(")");
            }
        } else if !value.is_sign_negative() {
            self.print_space_before_identifier();
            self.print_non_negative_float(abs_value);
        } else if level >= LPrefix {
            // Expressions such as "(-1).toString" need to wrap negative numbers.
            // Instead of testing for "value < 0" we test for "signbit(value)" and
            // "!isNaN(value)" because we need this to be true for "-0" and "-0 < 0"
            // is false.
            self.print("(-");
            self.print_non_negative_float(abs_value);
            self.print(")");
        } else {
            self.print_space_before_operator(UnOpNeg);
            self.print("-");
            self.print_non_negative_float(abs_value);
        }
    }
}

// Convert an integer to a byte slice without any allocations
// Note: borrow the printer's buffer independently of the output.
pub(super) fn small_int_to_bytes(bytes: &mut [u8; 64], mut n: isize) -> &[u8] {
    let was_negative = n < 0;
    if was_negative {
        // This assumes that -math.MinInt isn't a problem. This is fine because
        // these integers are floating-point exponents which never go up that high.
        n = -n;
    }
    let mut start = bytes.len();
    // Write out the number from the end to the front
    loop {
        start -= 1;
        bytes[start] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    // Stick a negative sign on the front if needed
    if was_negative {
        start -= 1;
        bytes[start] = b'-';
    }
    &bytes[start..]
}

fn parse_small_int(mut bytes: &[u8]) -> isize {
    let was_negative = bytes[0] == b'-';
    if was_negative {
        bytes = &bytes[1..];
    }
    // Parse the integer without any error checking. This doesn't need to handle
    // integer overflow because these integers are floating-point exponents which
    // never go up that high.
    let mut n = 0;
    for c in bytes {
        n = n * 10 + (c - b'0') as isize;
    }
    if was_negative {
        -n
    } else {
        n
    }
}

impl Printer<'_> {
    fn print_non_negative_float(&mut self, abs_value: f64) {
        // We can avoid the slow call to strconv.FormatFloat() for integers less than
        // 1000 because we know that exponential notation will always be longer than
        // the integer representation. This is not the case for 1000 which is "1e3".
        if abs_value < 1000.0 {
            let as_int = abs_value as i64;
            if abs_value == as_int as f64 {
                self.js.extend_from_slice(small_int_to_bytes(&mut self.int_to_bytes_buffer, as_int as isize));
                // Integers always need a space before "." to avoid making a decimal point
                self.need_space_before_dot = self.js.len() as isize;
                return;
            }
        }

        // Format this number into a byte slice so we can mutate it in place without
        // further reallocation
        let mut result = go_std::strconv::format_float_g(abs_value).into_bytes();

        // Simplify the exponent
        // "e+05" => "e5"
        // "e-05" => "e-5"
        if let Some(e) = result.iter().rposition(|&c| c == b'e') {
            let mut from = e + 1;
            let mut to = from;
            match result[from] {
                // Strip off the leading "+"
                b'+' => from += 1,
                // Skip past the leading "-"
                b'-' => {
                    to += 1;
                    from += 1;
                }
                _ => {}
            }
            // Strip off leading zeros
            while from < result.len() && result[from] == b'0' {
                from += 1;
            }
            result.drain(to..from);
        }

        let dot = result.iter().position(|&c| c == b'.');
        if dot == Some(1) && result[0] == b'0' {
            // Simplify numbers starting with "0."
            let mut after_dot = 2;
            // Strip off the leading zero when minifying
            // "0.5" => ".5"
            if self.options.minify_whitespace {
                result.remove(0);
                after_dot -= 1;
            }
            // Try using an exponent
            // "0.001" => "1e-3"
            if result[after_dot] == b'0' {
                let mut i = after_dot + 1;
                while result[i] == b'0' {
                    i += 1;
                }
                let remaining = result.len() - i;
                let exponent = small_int_to_bytes(
                    &mut self.int_to_bytes_buffer,
                    after_dot as isize - i as isize - remaining as isize,
                );
                // Only switch if it's actually shorter
                if result.len() > remaining + 1 + exponent.len() {
                    result.drain(..i);
                    result.push(b'e');
                    result.extend_from_slice(exponent);
                }
            }
        } else if let Some(dot) = dot {
            // Try to get rid of a "." and maybe also an "e"
            if let Some(e) = result.iter().rposition(|&c| c == b'e') {
                let integer = dot;
                let fraction = e - dot - 1;
                let exponent = parse_small_int(&result[e + 1..]) - fraction as isize;

                // Handle small exponents by appending zeros instead
                if (0..=2).contains(&exponent) {
                    // "1.2e1" => "12"
                    // "1.2e2" => "120"
                    // "1.2e3" => "1200"
                    if result.len() >= integer + fraction + exponent as usize {
                        result.truncate(e);
                        result.remove(dot);
                        result.resize(integer + fraction + exponent as usize, b'0');
                    }
                } else {
                    // "1.2e4" => "12e3"
                    let exponent = small_int_to_bytes(&mut self.int_to_bytes_buffer, exponent);
                    if result.len() >= integer + fraction + 1 + exponent.len() {
                        result.truncate(e + 1);
                        result.remove(dot);
                        result.extend_from_slice(exponent);
                    }
                }
            }
        } else if result.last() == Some(&b'0') {
            // Simplify numbers ending with "0" by trying to use an exponent
            // "1000" => "1e3"
            let mut i = result.len() - 1;
            while i > 0 && result[i - 1] == b'0' {
                i -= 1;
            }
            let exponent = small_int_to_bytes(&mut self.int_to_bytes_buffer, (result.len() - i) as isize);
            // Only switch if it's actually shorter
            if result.len() > i + 1 + exponent.len() {
                result.truncate(i);
                result.push(b'e');
                result.extend_from_slice(exponent);
            }
        }

        // Numbers in this range can potentially be printed with one fewer byte as
        // hex. This compares against 0xFFFF_FFFF_FFFF_F800 instead of comparing
        // against 0xFFFF_FFFF_FFFF_FFFF because 0xFFFF_FFFF_FFFF_FFFF when converted
        // to float64 rounds up to 0x1_0000_0000_0000_0180, which can no longer fit
        // into uint64. In Go, the result of converting float64 to uint64 outside of
        // the uint64 range is implementation-dependent and is different on amd64 vs.
        // arm64. The float64 value 0xFFFF_FFFF_FFFF_F800 is the biggest value that
        // is below the float64 value 0x1_0000_0000_0000_0180, so we use that instead.
        if self.options.minify_whitespace
            && (1_000_000_000_000.0..=0xFFFF_FFFF_FFFF_F800u64 as f64).contains(&abs_value)
        {
            let as_int = abs_value as u64;
            if abs_value == as_int as f64 {
                let hex = format!("{as_int:x}");
                if 2 + hex.len() < result.len() {
                    result.clear();
                    result.extend_from_slice(b"0x");
                    result.extend_from_slice(hex.as_bytes());
                }
            }
        }
        self.print_bytes(&result);

        // We'll need a space before "." if it could be parsed as a decimal point
        if !result.iter().any(|c| matches!(c, b'.' | b'e' | b'x')) {
            self.need_space_before_dot = self.js.len() as isize;
        }
    }
}
