//! Compares this crate against output captured from Go's real standard
//! library. Regenerate the data with:
//!
//!   tools/run_oracle.sh go_std

use esbuild_go_std::{base64, math, strconv, strings, utf8};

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
    let mut math_cases = 0;
    for line in golden.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields[0] == "math" {
            let bits = |i: usize| u64::from_str_radix(fields[i], 16).unwrap();
            let (x, y) = (f64::from_bits(bits(1)), f64::from_bits(bits(2)));
            assert_eq!(math::modulo(x, y).to_bits(), bits(3), "Mod({x:?}, {y:?})");
            assert_eq!(math::log10(x).to_bits(), bits(4), "Log10({x:?})");
            assert_eq!(math::pow(x, y).to_bits(), bits(5), "Pow({x:?}, {y:?})");
            math_cases += 1;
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
        if fields[0] == "fmtg" {
            let value = f64::from_bits(u64::from_str_radix(fields[1], 16).unwrap());
            assert_eq!(strconv::format_float_g(value), fields[2], "format_float_g({value:e})");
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
    assert!(math_cases >= 5500);
}
