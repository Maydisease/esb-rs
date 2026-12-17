//! Port of esbuild's "internal/helpers/dataurl_test.go".

use esbuild_helpers as helpers;

fn check(raw: &str, expected: &str) {
    match helpers::encode_string_as_percent_escaped_data_url("text/plain", raw.as_bytes()) {
        None => panic!("Failed to encode {raw:?}"),
        Some(url) => assert_eq!(url, expected, "Got {url:?} but expected {expected:?}"),
    }
}

#[test]
fn test_encode_data_url() {
    for i in 0..=0xFFu32 {
        let c = char::from_u32(i).unwrap();
        let always_escape = c == '\t' || c == '\r' || c == '\n' || c == '#';
        let trailing_escape = i <= 0x20 || c == '#';

        if trailing_escape {
            check(&format!("{c}"), &format!("data:text/plain,%{i:02X}"));
            check(&format!("foo{c}"), &format!("data:text/plain,foo%{i:02X}"));
        } else {
            check(&format!("{c}"), &format!("data:text/plain,{c}"));
            check(&format!("foo{c}"), &format!("data:text/plain,foo{c}"));
        }

        if always_escape {
            check(&format!("{c}foo"), &format!("data:text/plain,%{i:02X}foo"));
        } else {
            check(&format!("{c}foo"), &format!("data:text/plain,{c}foo"));
        }
    }

    // Test leading vs. trailing
    check(" \t ", "data:text/plain, %09%20");
    check(" \n ", "data:text/plain, %0A%20");
    check(" \r ", "data:text/plain, %0D%20");
    check(" # ", "data:text/plain, %23%20");
    check("\x08#\x08", "data:text/plain,\x08%23%08");

    // Only "%" symbols that could form an escape need to be escaped
    check("%, %3, %33, %333", "data:text/plain,%, %3, %2533, %25333");
}
