//! Numeric token helpers from "internal/css_ast/css_ast.go".

use crate::Token;
use css_lexer::{TDimension, TNumber, TPercentage};
use go_std::{go_flags, strings};

go_flags! {
    pub struct PercentageFlags(u8);
    const ALLOW_PERCENTAGE_BELOW_0 = 1 << 0;
    const ALLOW_PERCENTAGE_ABOVE_100 = 1 << 1;
    const ALLOW_ANY_PERCENTAGE = ALLOW_PERCENTAGE_BELOW_0.0 | ALLOW_PERCENTAGE_ABOVE_100.0;
}

impl<'a> Token<'a> {
    // Note: As with other Go (value, ok) pairs, None indicates a parse failure
    // or a token of the wrong kind in both percentage helpers.
    pub fn number_or_fraction_for_percentage(
        &self,
        percent_reference_range: f64,
        flags: PercentageFlags,
    ) -> Option<f64> {
        match self.kind {
            TNumber => parse_float(self.text),
            TPercentage => {
                let f = parse_float(self.percentage_value())?;
                if !flags.has(ALLOW_PERCENTAGE_BELOW_0) && f < 0.0 {
                    return Some(0.0);
                }
                if !flags.has(ALLOW_PERCENTAGE_ABOVE_100) && f > 100.0 {
                    return Some(percent_reference_range);
                }
                Some(f / 100.0 * percent_reference_range)
            }
            _ => None,
        }
    }

    pub fn clamped_fraction_for_percentage(&self) -> Option<f64> {
        if self.kind == TPercentage {
            let f = parse_float(self.percentage_value())?;
            if f < 0.0 {
                return Some(0.0);
            }
            if f > 100.0 {
                return Some(1.0);
            }
            return Some(f / 100.0);
        }
        None
    }

    // https://drafts.csswg.org/css-values-3/#lengths
    // For zero lengths the unit identifier is optional
    // (i.e. can be syntactically represented as the <number> 0).
    pub fn turn_length_into_number_if_zero(&mut self) -> bool {
        if self.kind == TDimension && self.dimension_value() == b"0" {
            self.kind = TNumber;
            self.text = b"0";
            return true;
        }
        false
    }

    pub fn turn_length_or_percentage_into_number_if_zero(&mut self) -> bool {
        if self.kind == TPercentage && self.percentage_value() == b"0" {
            self.kind = TNumber;
            self.text = b"0";
            return true;
        }
        self.turn_length_into_number_if_zero()
    }

    pub fn percentage_value(&self) -> &'a [u8] {
        &self.text[..self.text.len() - 1]
    }

    pub fn dimension_value(&self) -> &'a [u8] {
        &self.text[..self.unit_offset as usize]
    }

    pub fn dimension_unit(&self) -> &'a [u8] {
        &self.text[self.unit_offset as usize..]
    }

    pub fn dimension_unit_is_safe_length(&self) -> bool {
        // These units can be reasonably expected to be supported everywhere.
        // Information used: https://developer.mozilla.org/en-US/docs/Web/CSS/length
        unit_matches(self.dimension_unit(), &[b"cm", b"em", b"in", b"mm", b"pc", b"pt", b"px"])
    }

    pub fn is_zero(&self) -> bool {
        self.kind == TNumber && self.text == b"0"
    }

    pub fn is_one(&self) -> bool {
        self.kind == TNumber && self.text == b"1"
    }

    pub fn is_angle(&self) -> bool {
        self.kind == TDimension && unit_matches(self.dimension_unit(), &[b"deg", b"grad", b"rad", b"turn"])
    }
}

fn unit_matches(unit: &[u8], candidates: &[&[u8]]) -> bool {
    if unit.is_ascii() {
        return candidates.iter().any(|candidate| unit.eq_ignore_ascii_case(candidate));
    }
    // Go's simple lowercase maps e.g. "İn" to "in". Invalid UTF-8 always
    // introduces a replacement character, which can't match any of these units.
    std::str::from_utf8(unit).is_ok_and(|s| candidates.contains(&strings::to_lower(s).as_bytes()))
}

// strconv.ParseFloat(text, 64) reports an error on overflow, but accepts
// explicit infinities. Its NaN has a different payload and can't have a sign.
fn parse_float(text: &[u8]) -> Option<f64> {
    let s = std::str::from_utf8(text).ok()?;
    if let Ok(f) = s.parse::<f64>() {
        if f.is_finite() {
            return Some(f);
        }
        if f.is_nan() {
            return s.eq_ignore_ascii_case("nan").then_some(f64::from_bits(0x7ff8_0000_0000_0001));
        }
        return s.trim_start_matches(['+', '-']).starts_with(['i', 'I']).then_some(f);
    }

    // The CSS lexer only generates decimal numbers. The public token helpers
    // also accept Go's digit separators and hexadecimal floating-point syntax.
    let unsigned = s.strip_prefix(['+', '-']).unwrap_or(s);
    let hex = unsigned.starts_with("0x") || unsigned.starts_with("0X");
    if s.contains('_') {
        let digit = |b: u8| b.is_ascii_digit() || (hex && b.is_ascii_hexdigit());
        let bytes = unsigned.as_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'_'
                && (i == 0 || !(digit(bytes[i - 1]) || (hex && i == 2)) || !bytes.get(i + 1).is_some_and(|&n| digit(n)))
            {
                return None;
            }
        }
        return parse_float(s.replace('_', "").as_bytes());
    }
    if hex {
        return parse_hex_float(&unsigned[2..], s.starts_with('-'));
    }
    None
}

// Keep the first 16 significant hex digits and a sticky bit. The exponent
// accounts for every omitted digit and every digit after the radix point.
fn parse_hex_float(text: &str, negative: bool) -> Option<f64> {
    let (digits, power) = text.split_once(['p', 'P'])?;
    let exponent = power.strip_prefix(['+', '-']).unwrap_or(power);
    if exponent.is_empty() || !exponent.as_bytes().iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut exp = 0i64;
    for c in exponent.bytes() {
        if exp < 10_000 {
            exp = exp * 10 + i64::from(c - b'0');
        }
    }
    if power.starts_with('-') {
        exp = -exp;
    }
    let mut mantissa = 0u64;
    let mut dot = false;
    if digits.is_empty() || digits == "." {
        return None;
    }
    for c in digits.bytes() {
        if c == b'.' && !dot {
            dot = true;
            continue;
        }
        let digit = u64::from((c as char).to_digit(16)?);
        if dot {
            exp -= 4;
        }
        if mantissa < (1 << 60) {
            mantissa = (mantissa << 4) | digit;
        } else {
            mantissa |= u64::from(digit != 0);
            exp += 4;
        }
    }

    // Normalize, then round to nearest (ties to even) just once, including
    // for subnormal results.
    let sign = u64::from(negative) << 63;
    if mantissa == 0 {
        return Some(f64::from_bits(sign));
    }
    let shift = mantissa.leading_zeros();
    mantissa <<= shift;
    exp += 63 - i64::from(shift);
    if exp < -1075 {
        return Some(f64::from_bits(sign));
    }
    if exp > 1023 {
        return None;
    }
    let discarded = 11 + (-1022 - exp).max(0);
    let halfway = 1u64 << (discarded - 1);
    let remainder = mantissa & (halfway | (halfway - 1));
    let mut significand = mantissa.checked_shr(discarded as u32).unwrap_or(0);
    if remainder > halfway || (remainder == halfway && (significand & 1) != 0) {
        significand += 1;
    }
    // The implicit leading bit adds one to the biased exponent for normal
    // numbers. Rounding may carry into the exponent, including at overflow.
    let bits = (((exp + 1022).max(0) as u64) << 52) + significand;
    let value = f64::from_bits(sign | bits);
    value.is_finite().then_some(value)
}
