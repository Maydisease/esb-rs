use esbuild_js_printer::{can_escape_identifier, quote_identifier};

fn bytes(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn identifiers_and_json() {
    let mut count = 0;
    for (line, row) in include_str!("golden/js_printer.tsv").lines().enumerate() {
        if !row.starts_with("H\ti\t") {
            continue;
        }
        let parts: Vec<_> = row.split('\t').collect();
        let flags = parts[2].parse::<usize>().unwrap();
        let name = bytes(parts[3]);
        let unsupported = if flags & 1 != 0 { compat::UNICODE_ESCAPES } else { Default::default() };
        let ascii = flags & 2 != 0;
        if parts[4] != "-" {
            let mut js = vec![b':'];
            quote_identifier(&mut js, &name, unsupported);
            assert_eq!(js, bytes(parts[4]), "line {}", line + 1);
        }
        assert_eq!(can_escape_identifier(&name, unsupported, ascii), parts[5] == "true", "line {}", line + 1);
        assert_eq!(helpers::quote_for_json(&name, ascii), bytes(parts[6]), "line {}", line + 1);
        count += 1;
    }
    assert!(count >= 1000);
}

#[test]
#[should_panic(expected = "Cannot encode identifier: Unicode escapes are unsupported")]
fn unsupported_unicode_escape() {
    quote_identifier(&mut Vec::new(), "𐐀", compat::UNICODE_ESCAPES);
}
