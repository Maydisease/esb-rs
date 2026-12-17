//! Regenerate these cases with tools/run_oracle.sh cli_helpers.

use esbuild_cli_helpers::{make_error_with_note, parse_loader, LoaderNone};
use go_std::strconv::quote_str;

const GOLDEN: &str = include_str!("golden/cli_helpers.tsv");

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn loader_values_and_diagnostics() {
    let mut seen = [false; 17];
    let mut errors = 0;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<_> = line.split('\t').collect();
        let context = format!("golden line {}", i + 1);
        match f[0] {
            "ok" => {
                let loader = parse_loader(unhex(f[1])).unwrap();
                assert_eq!(loader as u16, f[2].parse::<u16>().unwrap(), "{context}");
                seen[loader as usize] = true;
            }
            "err" => {
                let err = parse_loader(unhex(f[1])).unwrap_err();
                assert_eq!(LoaderNone as u16, f[2].parse::<u16>().unwrap(), "{context}");
                assert_eq!(err.text, f[3], "{context}");
                assert_eq!(err.note, f[4], "{context}");
                seen[LoaderNone as usize] = true;
                errors += 1;
            }
            "make" => continue,
            _ => panic!("unknown case: {context}"),
        }
    }
    assert!(seen.iter().all(|value| *value));
    assert!(errors > 1000);
}

#[test]
fn error_with_note() {
    let mut count = 0;
    for line in GOLDEN.lines().filter(|s| s.starts_with("make\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let error =
            make_error_with_note(String::from_utf8(unhex(f[1])).unwrap(), String::from_utf8(unhex(f[2])).unwrap());
        assert_eq!(quote_str(&error.text), f[3], "{line}");
        assert_eq!(quote_str(&error.note), f[4], "{line}");
        count += 1;
    }
    assert_eq!(count, 20);
}
