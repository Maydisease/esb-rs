#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DataURL<'a> {
    mime_type: &'a [u8],
    data: &'a [u8],
    is_base64: bool,
}

impl<'a> DataURL<'a> {
    pub fn mime_type(&self) -> &'a [u8] {
        self.mime_type
    }

    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    pub fn is_base64(&self) -> bool {
        self.is_base64
    }
}

// Note: Go returns `(DataURL, bool)`; Rust returns `Option<DataURL>` borrowing
// from the input bytes to avoid allocating.
pub fn parse_data_url<'a>(url: &'a (impl AsRef<[u8]> + ?Sized)) -> Option<DataURL<'a>> {
    let url = url.as_ref();
    if url.starts_with(b"data:") {
        if let Some(comma) = url.iter().position(|&b| b == b',') {
            let mut parsed =
                DataURL { mime_type: &url[b"data:".len()..comma], data: &url[comma + 1..], is_base64: false };
            if let Some(stripped) = parsed.mime_type.strip_suffix(b";base64") {
                parsed.mime_type = stripped;
                parsed.is_base64 = true;
            }
            return Some(parsed);
        }
    }
    None
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MIMEType {
    #[default]
    MIMETypeUnsupported,
    MIMETypeTextCSS,
    MIMETypeTextJavaScript,
    MIMETypeApplicationJSON,
}

pub use MIMEType::*;

impl DataURL<'_> {
    pub fn decode_mime_type(&self) -> MIMEType {
        // Remove things like ";charset=utf-8"
        let mut mime_type = self.mime_type;
        if let Some(semicolon) = mime_type.iter().position(|&b| b == b';') {
            mime_type = &mime_type[..semicolon];
        }

        // Hard-code a few supported types
        match mime_type {
            b"text/css" => MIMETypeTextCSS,
            b"text/javascript" => MIMETypeTextJavaScript,
            b"application/json" => MIMETypeApplicationJSON,
            _ => MIMETypeUnsupported,
        }
    }

    // Note: Returns raw bytes (`Vec<u8>`) because decoded data URLs can contain
    // arbitrary binary/non-UTF-8 bytes, matching Go's arbitrary-byte `string`.
    pub fn decode_data(&self) -> Result<Vec<u8>, String> {
        // Try to read base64 data
        if self.is_base64 {
            return match base64_std_decode(self.data) {
                Ok(bytes) => Ok(bytes),
                Err(offset) => Err(format!("could not decode base64 data: illegal base64 data at input byte {offset}")),
            };
        }

        // Try to read percent-escaped data
        match url_path_unescape(self.data) {
            Ok(content) => Ok(content),
            Err(err) => Err(format!("could not decode percent-escaped data: {err}")),
        }
    }
}

// Note: Local port of Go's `encoding/base64.StdEncoding.DecodeString` (ignoring
// `\r`/`\n`, non-strict padding, exact `CorruptInputError` byte offset) until
// `go_std::base64` provides a decoder.
const BASE64_STD_DECODE_MAP: [u8; 256] = {
    let mut map = [0xffu8; 256];
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut i = 0;
    while i < alphabet.len() {
        map[alphabet[i] as usize] = i as u8;
        i += 1;
    }
    map
};

fn base64_std_decode(src: &[u8]) -> Result<Vec<u8>, usize> {
    let mut dst = Vec::with_capacity((src.len() / 4) * 3);
    let mut si = 0;
    while si < src.len() {
        let (next_si, err) = base64_decode_quantum(&mut dst, src, si);
        si = next_si;
        if let Some(offset) = err {
            return Err(offset);
        }
    }
    Ok(dst)
}

fn base64_decode_quantum(dst: &mut Vec<u8>, src: &[u8], mut si: usize) -> (usize, Option<usize>) {
    let mut dbuf = [0u8; 4];
    let mut dlen = 4usize;
    let mut err = None;

    let mut j = 0usize;
    while j < dbuf.len() {
        if src.len() == si {
            if j == 0 {
                return (si, None);
            }
            return (si, Some(si - j));
        }
        let input = src[si];
        si += 1;

        let out = BASE64_STD_DECODE_MAP[input as usize];
        if out != 0xff {
            dbuf[j] = out;
            j += 1;
            continue;
        }

        if input == b'\n' || input == b'\r' {
            continue;
        }

        if input != b'=' {
            return (si, Some(si - 1));
        }

        // We've reached the end and there's padding
        match j {
            0 | 1 => {
                // incorrect padding
                return (si, Some(si - 1));
            }
            2 => {
                // "==" is expected, the first "=" is already consumed.
                // skip over newlines
                while si < src.len() && (src[si] == b'\n' || src[si] == b'\r') {
                    si += 1;
                }
                if si == src.len() {
                    // not enough padding
                    return (si, Some(src.len()));
                }
                if src[si] != b'=' {
                    // incorrect padding
                    return (si, Some(si - 1));
                }
                si += 1;
            }
            _ => {}
        }

        // skip over newlines
        while si < src.len() && (src[si] == b'\n' || src[si] == b'\r') {
            si += 1;
        }
        if si < src.len() {
            // trailing garbage
            err = Some(si);
        }
        dlen = j;
        break;
    }

    // Convert 4x 6bit source bytes into 3 bytes
    let val = ((dbuf[0] as u32) << 18) | ((dbuf[1] as u32) << 12) | ((dbuf[2] as u32) << 6) | (dbuf[3] as u32);
    match dlen {
        4 => {
            dst.push((val >> 16) as u8);
            dst.push((val >> 8) as u8);
            dst.push(val as u8);
        }
        3 => {
            dst.push((val >> 16) as u8);
            dst.push((val >> 8) as u8);
        }
        2 => {
            dst.push((val >> 16) as u8);
        }
        _ => {}
    }

    (si, err)
}

// Note: Local port of Go's `net/url.PathUnescape` until `internal/go_url` is
// ported. Leaves '+' untouched and quotes invalid escapes using Go's `%q`.
fn url_path_unescape(s: &[u8]) -> Result<Vec<u8>, String> {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < s.len() {
        if s[i] == b'%' {
            n += 1;
            if i + 2 >= s.len() || !s[i + 1].is_ascii_hexdigit() || !s[i + 2].is_ascii_hexdigit() {
                let bad = &s[i..s.len().min(i + 3)];
                return Err(format!("invalid URL escape {}", go_std::strconv::quote(bad)));
            }
            i += 3;
        } else {
            i += 1;
        }
    }

    if n == 0 {
        return Ok(s.to_vec());
    }

    let mut t = Vec::with_capacity(s.len() - 2 * n);
    let mut i = 0usize;
    while i < s.len() {
        if s[i] == b'%' {
            t.push((unhex(s[i + 1]) << 4) | unhex(s[i + 2]));
            i += 3;
        } else {
            t.push(s[i]);
            i += 1;
        }
    }
    Ok(t)
}

fn unhex(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    }
}
