use std::fmt::Write;

pub fn unhex(s: &str) -> Vec<u8> {
    if s == "-" {
        return Vec::new();
    }
    assert!(s.len() % 2 == 0, "odd hex length: {s}");
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

pub fn hex(bytes: impl AsRef<[u8]>) -> String {
    let mut out = String::new();
    for byte in bytes.as_ref() {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

// Include all the diagnostic fields, including notes, locations, and suggestions.
// Message text can contain newlines, and line_text may not be valid UTF-8.
pub fn messages(msgs: &[logger::Msg]) -> String {
    if msgs.is_empty() {
        return "-".into();
    }
    let mut out = String::new();
    for msg in msgs {
        write!(out, "|{},{},{}", msg.kind as u8, msg.id.0, hex(&msg.plugin_name)).unwrap();
        for data in std::iter::once(&msg.data).chain(&msg.notes) {
            write!(out, ";{},{}", hex(&data.text), data.disable_maximum_width).unwrap();
            if let Some(loc) = &data.location {
                write!(
                    out,
                    ",{},{},{},{},{},{},{},{}",
                    hex(&loc.file.abs),
                    hex(&loc.file.rel),
                    hex(&loc.namespace),
                    loc.line,
                    loc.column,
                    loc.length,
                    hex(&loc.line_text),
                    hex(&loc.suggestion)
                )
                .unwrap();
            }
        }
    }
    out
}
