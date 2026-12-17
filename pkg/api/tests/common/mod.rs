//! Encoding shared with the public API Go oracles.
use esbuild_api::*;

pub fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

pub fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in bytes.as_ref() {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}

fn location(loc: &Option<Box<Location>>) -> String {
    let Some(loc) = loc else { return String::new() };
    format!(
        "{}/{}/{}/{}/{}/{}/{}",
        hex(&loc.file),
        hex(&loc.namespace),
        loc.line,
        loc.column,
        loc.length,
        hex(&loc.line_text),
        hex(&loc.suggestion)
    )
}

pub fn messages(msgs: &[Message]) -> String {
    msgs.iter()
        .map(|msg| {
            let notes = msg
                .notes
                .iter()
                .map(|note| format!("{}:{}", hex(&note.text), location(&note.location)))
                .collect::<Vec<_>>()
                .join("|");
            format!(
                "{},{},{},{},{}",
                hex(&msg.id),
                hex(&msg.plugin_name),
                hex(&msg.text),
                location(&msg.location),
                notes
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

#[allow(dead_code)] // Only used in tests with mangle caches.
pub fn cache(entries: Option<&MangleCache>) -> String {
    let Some(entries) = entries else { return "-".into() };
    let mut parts = entries
        .iter()
        .map(|(k, v)| format!("{}={}", hex(k), v.as_ref().map(hex).unwrap_or_else(|| "-".into())))
        .collect::<Vec<_>>();
    parts.sort();
    parts.join(",")
}
