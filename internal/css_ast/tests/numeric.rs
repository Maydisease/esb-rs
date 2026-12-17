//! Replay numericCases from tools/oracle/css_ast/oracle_test.go.

use css_lexer::{TDimension, TIdent, TNumber, TPercentage, TString, TWhitespace};
use esbuild_css_ast::{PercentageFlags, Token};
use std::fmt::Write;

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn bits(f: Option<f64>) -> String {
    f.map_or_else(|| "-".to_string(), |v| format!("{:016x}", v.to_bits()))
}

fn rewritten(changed: bool, token: &Token) -> String {
    let mut s = format!("{changed}:{}:", token.kind as u8);
    for byte in token.text {
        write!(s, "{byte:02x}").unwrap();
    }
    write!(s, ":{}", token.unit_offset).unwrap();
    s
}

#[test]
fn numeric_golden() {
    let mut count = 0;
    for (i, line) in include_str!("golden/css_ast.tsv").lines().enumerate() {
        if !line.starts_with("numeric\t") {
            continue;
        }
        count += 1;
        let fields: Vec<_> = line.split('\t').collect();
        assert_eq!(fields.len(), 18, "line {}", i + 1);
        let kind = [TDimension, TIdent, TNumber, TPercentage, TString, TWhitespace]
            .into_iter()
            .find(|&k| k as u8 == fields[1].parse::<u8>().unwrap())
            .unwrap();
        let text = unhex(fields[2]);
        let unit_offset = fields[3].parse().unwrap();
        let scale = f64::from_bits(u64::from_str_radix(fields[4], 16).unwrap());
        let flags = PercentageFlags(fields[5].parse().unwrap());
        let token = || Token { kind, text: &text, unit_offset, ..Default::default() };
        let mut t = token();
        let context = format!("line {}: {line}", i + 1);
        for (actual, expected) in
            [kind.is_numeric(), t.is_zero(), t.is_one(), t.is_angle(), t.dimension_unit_is_safe_length()]
                .into_iter()
                .zip(&fields[6..11])
        {
            assert_eq!(actual, expected.parse::<bool>().unwrap(), "{context}");
        }
        if kind == TPercentage {
            assert_eq!(t.percentage_value(), unhex(fields[11]), "{context}");
        }
        assert_eq!(t.dimension_value(), unhex(fields[12]), "{context}");
        assert_eq!(t.dimension_unit(), unhex(fields[13]), "{context}");
        assert_eq!(bits(t.number_or_fraction_for_percentage(scale, flags)), fields[14], "{context}");
        assert_eq!(bits(t.clamped_fraction_for_percentage()), fields[15], "{context}");
        assert_eq!(rewritten(t.turn_length_into_number_if_zero(), &t), fields[16], "{context}");
        let mut t = token();
        assert_eq!(rewritten(t.turn_length_or_percentage_into_number_if_zero(), &t), fields[17], "{context}");
    }
    assert!(count >= 1000);
}

#[test]
fn maximum_unit_offset() {
    let mut text = vec![b'0'; u16::MAX as usize];
    text.extend_from_slice(b"PT");
    let mut t = Token { kind: TDimension, text: &text, unit_offset: u16::MAX, ..Default::default() };
    assert_eq!(t.dimension_value().len(), u16::MAX as usize);
    assert_eq!(t.dimension_unit(), b"PT");
    assert!(t.dimension_unit_is_safe_length());
    assert!(!t.turn_length_into_number_if_zero());
}
