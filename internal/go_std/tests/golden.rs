//! Compares this crate against output captured from Go's real standard
//! library. Regenerate the data with:
//!
//!   tools/run_oracle.sh go_std

use esbuild_go_std::{base32, base64, http, strconv, strings, utf8};

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/go_std.tsv");
    let mut count = 0;
    let mut folds = 0;
    let mut floats = 0;
    let mut integers = 0;
    let mut invalid_bases = 0;
    for line in golden.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if matches!(fields[0], "math" | "path" | "pathj" | "sniff" | "base32") {
            // Replayed by math_golden.rs, path_golden.rs and bundler_helpers_match_go.
            continue;
        }
        if matches!(fields[0], "fmti" | "fmti-panic") {
            let value = fields[1].parse().unwrap();
            let base = fields[2].parse().unwrap();
            if fields[0] == "fmti" {
                assert_eq!(strconv::format_int(value, base), fields[3], "format_int({value}, {base})");
                integers += 1;
            } else {
                let err = std::panic::catch_unwind(|| strconv::format_int(value, base)).unwrap_err();
                assert_eq!(err.downcast_ref::<&str>(), Some(&fields[3]), "format_int({value}, {base})");
                invalid_bases += 1;
            }
            continue;
        }
        if matches!(fields[0], "fmtg" | "fmtgr") {
            // For the finite round-trip cases the decimal recovers the original input exactly.
            let (value, expected) = if fields[0] == "fmtgr" {
                (fields[1].parse::<f64>().unwrap(), fields[1])
            } else {
                (f64::from_bits(u64::from_str_radix(fields[1], 16).unwrap()), fields[2])
            };
            assert_eq!(strconv::format_float_g(value), expected, "format_float_g({value:e})");
            floats += 1;
            continue;
        }
        if fields[0] == "fold" {
            let a = String::from_utf8(unhex(fields[1])).unwrap();
            let b = String::from_utf8(unhex(fields[2])).unwrap();
            assert_eq!(strings::equal_fold(&a, &b).to_string(), fields[3], "equal_fold({a:?}, {b:?})");
            assert_eq!(strings::equal_fold(&b, &a).to_string(), fields[3], "equal_fold({b:?}, {a:?})");
            assert_eq!(strings::to_lower(&a).into_bytes(), unhex(fields[4]), "to_lower({a:?})");
            assert_eq!(strings::to_upper(&a).into_bytes(), unhex(fields[5]), "to_upper({a:?})");
            folds += 1;
            continue;
        }
        assert_eq!(fields.len(), 5, "malformed line: {line:?}");
        let input = unhex(fields[0]);

        assert_eq!(strconv::quote(&input).into_bytes(), unhex(fields[1]), "%q of {input:x?}");

        let runes: Vec<String> = utf8::runes(&input).map(|(i, c)| format!("{}:{}", i, c as u32)).collect();
        assert_eq!(runes.join(","), fields[2], "range over {input:x?}");

        let (last, width) = utf8::decode_last_rune(&input);
        assert_eq!(format!("{}:{}", last as u32, width), fields[3], "last rune of {input:x?}");

        assert_eq!(base64::std_encode_to_string(&input), fields[4], "base64 of {input:x?}");
        count += 1;
    }
    assert!(count > 3000);
    assert!(folds >= 4000);
    assert!(floats >= 43000);
    assert!(integers >= 2800);
    assert!(invalid_bases >= 6);
}

#[test]
fn bundler_helpers_match_go() {
    let mut sniffs = 0;
    let mut encodings = 0;
    let mut digests = 0;
    for line in include_str!("golden/go_std.tsv").lines() {
        if let Some(row) = line.strip_prefix("sniff\t") {
            let (hex, expected) = row.split_once('\t').unwrap();
            assert_eq!(http::detect_content_type(&unhex(hex)), expected, "DetectContentType({hex})");
            sniffs += 1;
        } else if let Some(row) = line.strip_prefix("base32\t") {
            let (hex, rest) = row.split_once('\t').unwrap();
            let (expected, kind) = rest.split_once('\t').unwrap();
            let input = unhex(hex);
            assert_eq!(base32::std_encode_to_string(&input), expected, "base32 of {kind} {hex}");
            encodings += 1;
            if kind == "xxhash" {
                assert_eq!(input.len(), 8);
                digests += 1;
            }
        }
    }
    assert!(sniffs >= 1000);
    assert!(encodings >= 640);
    assert!(digests >= 256);
}
