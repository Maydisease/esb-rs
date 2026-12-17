//! Compare type skipping, speculative scans, and diagnostics against Go.
use esbuild_js_parser::skip_ts_for_test;

fn unhex(input: &str) -> Vec<u8> {
    (0..input.len()).step_by(2).map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap()).collect()
}

fn decode(input: &str) -> Vec<u8> {
    if let Some((depth, parts)) = input.split_once('*') {
        let depth = depth.parse().unwrap();
        let mut parts = parts.split(',').map(unhex);
        let mut bytes = parts.next().unwrap().repeat(depth);
        bytes.extend(parts.next().unwrap());
        bytes.extend(parts.next().unwrap().repeat(depth));
        assert!(parts.next().is_none());
        bytes
    } else {
        unhex(input)
    }
}

#[test]
fn ts_types_golden() {
    let mut count = 0;
    for (i, line) in include_str!("golden/ts_types.tsv").lines().enumerate() {
        let fields: Vec<_> = line.split('\t').collect();
        let &[op, flags, level, input, hash, ref full @ ..] = fields.as_slice() else { panic!("bad row {}", i + 1) };
        let bytes = decode(input);
        let source = test_util::source_for_test_bytes(&bytes);
        let transcript = skip_ts_for_test(op, flags.parse().unwrap(), level.parse().unwrap(), &source);
        if let [expected] = full {
            assert_eq!(transcript, *expected, "row {} {op} {flags} {level}", i + 1);
        }
        let actual =
            transcript.bytes().fold(0xcbf29ce484222325u64, |h, c| (h ^ u64::from(c)).wrapping_mul(0x100000001b3));
        assert_eq!(
            format!("{actual:016x}"),
            hash,
            "row {} {op} {flags} {level} {}\n{transcript}",
            i + 1,
            go_std::strconv::quote(&bytes)
        );
        count += 1;
    }
    assert!(count > 0);
}
