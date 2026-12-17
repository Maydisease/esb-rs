//! Port of the parts of Go's "strconv" package used for quoting strings and
//! formatting numbers in esbuild.

use crate::isprint_table::PRINT_RANGES;
use crate::utf8;

const LOWER_HEX: &[u8; 16] = b"0123456789abcdef";

/// Go's "strconv.IsPrint".
pub fn is_print(c: char) -> bool {
    let r = c as u32;
    if r <= 0xFF {
        if (0x20..0x7F).contains(&r) {
            // All the ASCII is printable from space through DEL-1.
            return true;
        }
        if (0xA1..=0xFF).contains(&r) {
            // Similarly for ¡ through ÿ, except for the soft hyphen.
            return r != 0xAD;
        }
        return false;
    }
    let i = PRINT_RANGES.partition_point(|&(_, hi)| hi < r);
    i < PRINT_RANGES.len() && PRINT_RANGES[i].0 <= r
}

/// Go's "strconv.Quote", which is what "%q" does for a string. The input is
/// a Go string, so it may contain bytes that aren't valid UTF-8. The result
/// is always valid UTF-8 because those bytes are escaped.
pub fn quote(s: &[u8]) -> String {
    let mut buf = Vec::with_capacity(3 * s.len() / 2);
    buf.push(b'"');
    let mut s = s;
    while !s.is_empty() {
        let (r, width) = utf8::decode_rune(s);
        if width == 1 && r == utf8::RUNE_ERROR {
            buf.extend_from_slice(b"\\x");
            buf.push(LOWER_HEX[(s[0] >> 4) as usize]);
            buf.push(LOWER_HEX[(s[0] & 0xF) as usize]);
        } else {
            append_escaped_rune(&mut buf, r);
        }
        s = &s[width..];
    }
    buf.push(b'"');
    String::from_utf8(buf).expect("quoted output is valid UTF-8")
}

/// "%q" for text that is already known to be valid UTF-8.
#[inline]
pub fn quote_str(s: &str) -> String {
    quote(s.as_bytes())
}

fn append_escaped_rune(buf: &mut Vec<u8>, r: char) {
    if r == '"' || r == '\\' {
        buf.push(b'\\');
        buf.push(r as u8);
        return;
    }
    if is_print(r) {
        utf8::append_rune(buf, r);
        return;
    }
    match r {
        '\x07' => buf.extend_from_slice(b"\\a"),
        '\x08' => buf.extend_from_slice(b"\\b"),
        '\x0C' => buf.extend_from_slice(b"\\f"),
        '\n' => buf.extend_from_slice(b"\\n"),
        '\r' => buf.extend_from_slice(b"\\r"),
        '\t' => buf.extend_from_slice(b"\\t"),
        '\x0B' => buf.extend_from_slice(b"\\v"),
        _ => {
            let r = r as u32;
            if r < 0x20 || r == 0x7F {
                buf.extend_from_slice(b"\\x");
                buf.push(LOWER_HEX[(r >> 4) as usize]);
                buf.push(LOWER_HEX[(r & 0xF) as usize]);
            } else if r < 0x10000 {
                buf.extend_from_slice(b"\\u");
                for shift in [12, 8, 4, 0] {
                    buf.push(LOWER_HEX[(r >> shift & 0xF) as usize]);
                }
            } else {
                buf.extend_from_slice(b"\\U");
                for shift in [28, 24, 20, 16, 12, 8, 4, 0] {
                    buf.push(LOWER_HEX[(r >> shift & 0xF) as usize]);
                }
            }
        }
    }
}

/// Go's "strconv.FormatInt" returns the string representation of a signed
/// integer in the given base, for 2 <= base <= 36. The result uses the
/// lower-case letters 'a' to 'z' for digit values >= 10.
pub fn format_int(value: i64, radix: isize) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    // Note: Rust's decimal integer formatter has the same output as Go's.
    if radix == 10 {
        return value.to_string();
    }
    assert!((2..=36).contains(&radix), "strconv: illegal AppendInt/FormatInt base");
    let base = radix as u64;
    let mut buf = [0; 64 + 1]; // +1 for sign of 64bit value in base 2
    let mut i = buf.len();
    let mut u = value.unsigned_abs();
    if base.is_power_of_two() {
        // Use shifts and masks instead of / and %.
        let shift = base.trailing_zeros();
        let mask = base - 1;
        while u >= base {
            i -= 1;
            buf[i] = DIGITS[(u & mask) as usize];
            u >>= shift;
        }
    } else {
        while u >= base {
            i -= 1;
            let q = u / base;
            buf[i] = DIGITS[(u - q * base) as usize];
            u = q;
        }
    }
    i -= 1;
    buf[i] = DIGITS[u as usize];
    if value < 0 {
        i -= 1;
        buf[i] = b'-';
    }
    std::str::from_utf8(&buf[i..]).unwrap().to_owned()
}

/// The shortest decimal digits that identify a number (which must be finite
/// and not negative), and where the decimal point goes: the number is
/// "0.d1d2d3... * 10^dp". This is the "decimalSlice" that Go's "strconv"
/// formats a number from when it's asked for the shortest representation.
///
/// The formatting code in the Rust standard library finds the same digits
/// except in one case: when the number is exactly halfway between the two
/// candidates with the fewest digits. Rust rounds that up and Go rounds it
/// to even, which is detected and corrected here. For example, the number
/// 1053.74566650390625 is "1053.7456665039062" in Go and "...063" in Rust.
pub fn shortest_digits(value: f64) -> (Vec<u8>, i32) {
    if value == 0.0 {
        return (Vec::new(), 0);
    }
    let parse = |text: &str| -> (Vec<u8>, i32) {
        let (mantissa, exponent) = text.split_once('e').unwrap();
        (mantissa.bytes().filter(|&c| c != b'.').collect(), exponent.parse::<i32>().unwrap() + 1)
    };
    let (mut digits, mut dp) = parse(&format!("{value:e}"));

    // A tie is only possible when the exact value has one more digit than
    // the shortest representation and that digit is a 5. That needs 16 or
    // more digits (with fewer, the neighbors are too far away to be read
    // back as the same number), so this is rare and cheap to rule out.
    let n = digits.len();
    if n >= 16 {
        let (rounded, _) = parse(&format!("{value:.n$e}"));
        if rounded[n] == b'5' {
            // A number of this type has at most 767 significant digits, so
            // this is the exact value
            let (exact, exact_dp) = parse(&format!("{value:.800e}"));
            if exact[n] == b'5' && exact[n + 1..].iter().all(|&c| c == b'0') {
                // Round half to even
                digits = exact[..n].to_vec();
                dp = exact_dp;
                if (digits[n - 1] - b'0') % 2 == 1 {
                    let mut i = n;
                    loop {
                        if i == 0 {
                            digits.insert(0, b'1');
                            dp += 1;
                            break;
                        }
                        i -= 1;
                        if digits[i] == b'9' {
                            digits[i] = b'0';
                        } else {
                            digits[i] += 1;
                            break;
                        }
                    }
                    while digits.last() == Some(&b'0') {
                        digits.pop();
                    }
                }
            }
        }
    }
    (digits, dp)
}

/// Go's "strconv.FormatFloat(value, 'g', -1, 64)": the shortest text that
/// parses back to the same number. It's in exponent form (e.g. "1e+06") when
/// the decimal exponent is less than -4 or at least 6.
#[allow(clippy::manual_range_contains)] // This is written the way the Go code is
pub fn format_float_g(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "+Inf" } else { "-Inf" }.to_string();
    }

    let (digits, dp) = shortest_digits(value.abs());
    let nd = digits.len() as i32;

    let mut out = String::new();
    if value.is_sign_negative() {
        out.push('-');
    }

    // %e is used if the exponent from the conversion is less than -4 or
    // greater than or equal to the precision. If precision was the shortest
    // possible, use precision 6 for this decision.
    let exp = dp - 1;
    if exp < -4 || exp >= 6 {
        // First digit
        out.push(if nd > 0 { digits[0] as char } else { '0' });

        // .moredigits
        if nd > 1 {
            out.push('.');
            out.push_str(std::str::from_utf8(&digits[1..]).unwrap());
        }

        // e±dd (at least two digits)
        out.push('e');
        out.push(if exp < 0 { '-' } else { '+' });
        let exp = exp.abs();
        if exp < 10 {
            out.push('0');
        }
        out.push_str(&exp.to_string());
        return out;
    }

    // %f with as many digits after the decimal point as there are
    // Integer, padded with zeros as needed
    if dp > 0 {
        for i in 0..dp {
            out.push(if i < nd { digits[i as usize] as char } else { '0' });
        }
    } else {
        out.push('0');
    }

    // Fraction
    let precision = (nd - dp).max(0);
    if precision > 0 {
        out.push('.');
        for i in 0..precision {
            let j = dp + i;
            out.push(if j >= 0 && j < nd { digits[j as usize] as char } else { '0' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_matches_go() {
        // Expected values are the output of Go's fmt.Sprintf("%q", input)
        assert_eq!(quote(b"abc"), r#""abc""#);
        assert_eq!(quote(b"a\"b\\c"), r#""a\"b\\c""#);
        assert_eq!(quote(b"\x07\x08\x0C\n\r\t\x0B"), r#""\a\b\f\n\r\t\v""#);
        assert_eq!(quote(b"\x00\x1F\x7F"), r#""\x00\x1f\x7f""#);
        assert_eq!(quote(b"\xFF\x80"), r#""\xff\x80""#);
        assert_eq!(quote(b"\xED\xA0\x80"), r#""\xed\xa0\x80""#);
        assert_eq!(
            quote("caf\u{E9} \u{4E16}\u{754C} \u{1F600}".as_bytes()),
            "\"caf\u{E9} \u{4E16}\u{754C} \u{1F600}\""
        );
        assert_eq!(quote("\u{AD}\u{2028}\u{FEFF}".as_bytes()), r#""\u00ad\u2028\ufeff""#);
        assert_eq!(quote("\u{E0001}".as_bytes()), r#""\U000e0001""#);
        assert_eq!(quote("\u{FFFD}".as_bytes()), "\"\u{FFFD}\"");
    }
}
