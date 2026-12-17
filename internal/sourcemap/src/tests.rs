// Tests that need access to package-private functions and fields.
use super::*;
#[path = "../tests/common/mod.rs"]
mod common;

#[test]
fn encode_vlq_matches_go() {
    for (line, f) in common::cases("vlq") {
        let mut bytes = b"p:".to_vec();
        encode_vlq(&mut bytes, f[0].parse().unwrap());
        assert_eq!(bytes, f[1].as_bytes(), "line {line}");
    }
}

#[test]
fn encode_vlq_terminates_on_signed_overflow() {
    let first = 1isize << (isize::BITS - 2);
    for value in [first, -first, isize::MAX, -isize::MAX] {
        let mut encoded = Vec::new();
        encode_vlq(&mut encoded, value);
        let mut bits = 0usize;
        for &digit in encoded.iter().rev() {
            bits = (bits << 5) | (base64_index(digit).unwrap() & 31) as usize;
        }
        assert_eq!(bits >> 1, value.unsigned_abs());
        assert_eq!(bits & 1, usize::from(value < 0));
        assert!(base64_index(*encoded.last().unwrap()).unwrap() < 32);
    }
}

#[test]
fn line_offset_tables_match_go() {
    for (line, f) in common::cases("tables") {
        let contents = common::unhex(f[0]);
        let count = f[1].parse().unwrap();
        let result = std::panic::catch_unwind(|| generate_line_offset_tables(&contents, count));
        if f[2] == "panic" {
            assert!(result.is_err(), "line {line}");
            continue;
        }
        let expected: Vec<_> = f[2]
            .split_whitespace()
            .map(|entry| {
                let mut fields = entry.split(':');
                let start = fields.next().unwrap().parse().unwrap();
                let first = fields.next().unwrap().parse().unwrap();
                let columns = fields.next().unwrap();
                LineOffsetTable {
                    byte_offset_to_start_of_line: start,
                    byte_offset_to_first_non_ascii: first,
                    columns_for_non_ascii: (columns != "-")
                        .then(|| columns.split(',').map(|n| n.parse().unwrap()).collect()),
                }
            })
            .collect();
        assert_eq!(result.unwrap(), expected, "line {line}");
    }
}
