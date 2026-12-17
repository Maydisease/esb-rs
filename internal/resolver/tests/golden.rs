use esbuild_resolver::{
    parse_data_url, MIMETypeApplicationJSON, MIMETypeTextCSS, MIMETypeTextJavaScript, MIMETypeUnsupported,
};

fn unhex(s: &str) -> Vec<u8> {
    assert!(s.len() % 2 == 0, "odd hex length: {s}");
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn golden() {
    let data = include_str!("golden/resolver.tsv");
    let mut count = 0usize;
    for (line_no, line) in data.lines().enumerate() {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields[0] != "dataurl" {
            continue;
        }
        let url = unhex(fields[1]);
        let expected_ok = fields[2] == "1";

        let parsed = parse_data_url(&url);
        if !expected_ok {
            assert!(parsed.is_none(), "line {}: expected None for {:?}", line_no + 1, String::from_utf8_lossy(&url));
            count += 1;
            continue;
        }

        let parsed = parsed
            .unwrap_or_else(|| panic!("line {}: expected Some for {:?}", line_no + 1, String::from_utf8_lossy(&url)));
        let expected_mime = unhex(fields[3]);
        let expected_data = unhex(fields[4]);
        let expected_is_base64 = fields[5] == "1";
        let expected_mime_enum = match fields[6].parse::<u8>().unwrap() {
            0 => MIMETypeUnsupported,
            1 => MIMETypeTextCSS,
            2 => MIMETypeTextJavaScript,
            3 => MIMETypeApplicationJSON,
            other => panic!("unexpected MIME enum {other}"),
        };

        assert_eq!(parsed.mime_type(), expected_mime.as_slice(), "line {}: mime_type", line_no + 1);
        assert_eq!(parsed.data(), expected_data.as_slice(), "line {}: data", line_no + 1);
        assert_eq!(parsed.is_base64(), expected_is_base64, "line {}: is_base64", line_no + 1);
        assert_eq!(parsed.decode_mime_type(), expected_mime_enum, "line {}: decode_mime_type", line_no + 1);

        let expected_status = fields[7];
        let expected_payload = unhex(fields[8]);
        match (expected_status, parsed.decode_data()) {
            ("ok", Ok(actual)) => {
                assert_eq!(actual, expected_payload, "line {}: decoded data", line_no + 1);
            }
            ("err", Err(actual)) => {
                let expected_err = String::from_utf8(expected_payload).unwrap();
                assert_eq!(actual, expected_err, "line {}: decode error", line_no + 1);
            }
            (status, result) => {
                panic!(
                    "line {}: expected {status} ({:?}), got {result:?}",
                    line_no + 1,
                    String::from_utf8_lossy(&expected_payload)
                );
            }
        }
        count += 1;
    }
    assert!(count >= 1000, "expected at least 1000 golden cases, got {count}");
}
