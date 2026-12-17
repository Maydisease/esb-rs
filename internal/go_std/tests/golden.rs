//! Compares this crate against output captured from Go's real standard
//! library. Regenerate the data with:
//!
//!   (cd tools/oracle/go_std && go run . > ../../../internal/go_std/tests/golden/strings.tsv)

use esbuild_go_std::{base64, strconv, strings, utf8};

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn strings_match_go() {
    let golden = include_str!("golden/strings.tsv");
    let mut count = 0;
    let mut folds = 0;
    let mut floats = 0;
    for line in golden.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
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
    assert!(floats >= 3000);
}
