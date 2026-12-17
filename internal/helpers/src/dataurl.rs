use go_std::{base64, utf8};

/// Returns the shorter of either a base64-encoded or percent-escaped data URL
pub fn encode_string_as_shortest_data_url(mime_type: &str, text: &[u8]) -> String {
    let encoded = base64::std_encode_to_string(text);
    let url = format!("data:{mime_type};base64,{encoded}");
    if let Some(percent_url) = encode_string_as_percent_escaped_data_url(mime_type, text) {
        if percent_url.len() < url.len() {
            return percent_url;
        }
    }
    url
}

/// See "scripts/dataurl-escapes.html" for how this was derived
pub fn encode_string_as_percent_escaped_data_url(mime_type: &str, text: &[u8]) -> Option<String> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut sb = Vec::new();
    let n = text.len();
    let mut i = 0;
    let mut run_start = 0;
    sb.extend_from_slice(b"data:");
    sb.extend_from_slice(mime_type.as_bytes());
    sb.push(b',');

    // Scan for trailing characters that need to be escaped
    let mut trailing_start = n;
    while trailing_start > 0 {
        let c = text[trailing_start - 1];
        if c > 0x20 || c == b'\t' || c == b'\n' || c == b'\r' {
            break;
        }
        trailing_start -= 1;
    }

    while i < n {
        let (c, width) = utf8::decode_rune(&text[i..]);

        // We can't encode invalid UTF-8 data
        if c == utf8::RUNE_ERROR && width == 1 {
            return None;
        }

        // Escape this character if needed
        if c == '\t'
            || c == '\n'
            || c == '\r'
            || c == '#'
            || i >= trailing_start
            || (c == '%' && i + 2 < n && is_hex(text[i + 1]) && is_hex(text[i + 2]))
        {
            if run_start < i {
                sb.extend_from_slice(&text[run_start..i]);
            }
            sb.push(b'%');
            sb.push(HEX[(c as u32 >> 4) as usize]);
            sb.push(HEX[(c as u32 & 15) as usize]);
            run_start = i + width;
        }

        i += width;
    }

    if run_start < n {
        sb.extend_from_slice(&text[run_start..]);
    }

    // Every rune was checked above, so this is valid UTF-8
    Some(String::from_utf8(sb).expect("data URL is valid UTF-8"))
}

fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}
