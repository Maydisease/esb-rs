use go_std::utf8;

use crate::decode_wtf8_rune;

const HEX_CHARS: &[u8; 16] = b"0123456789ABCDEF";
const FIRST_ASCII: u32 = 0x20;
const LAST_ASCII: u32 = 0x7E;
const FIRST_HIGH_SURROGATE: u32 = 0xD800;
const FIRST_LOW_SURROGATE: u32 = 0xDC00;
const LAST_LOW_SURROGATE: u32 = 0xDFFF;

#[inline]
fn can_print_without_escape(c: u32, ascii_only: bool) -> bool {
    if c <= LAST_ASCII {
        c >= FIRST_ASCII && c != '\\' as u32 && c != '"' as u32
    } else {
        !ascii_only && c != 0xFEFF && !(FIRST_HIGH_SURROGATE..=LAST_LOW_SURROGATE).contains(&c)
    }
}

pub fn quote_single(text: &[u8], ascii_only: bool) -> Vec<u8> {
    internal_quote(text, ascii_only, b'\'')
}

pub fn quote_for_json(text: &[u8], ascii_only: bool) -> Vec<u8> {
    internal_quote(text, ascii_only, b'"')
}

fn internal_quote(text: &[u8], ascii_only: bool, quote_char: u8) -> Vec<u8> {
    // Estimate the required length
    let mut len_estimate = 2;
    for (_, c) in utf8::runes(text) {
        if can_print_without_escape(c as u32, ascii_only) {
            len_estimate += utf8::rune_len(c);
        } else {
            match c {
                '\x08' | '\x0C' | '\n' | '\r' | '\t' | '\\' => len_estimate += 2,
                '"' => {
                    if quote_char == b'"' {
                        len_estimate += 2;
                    }
                }
                '\'' => {
                    if quote_char == b'\'' {
                        len_estimate += 2;
                    }
                }
                _ => {
                    if c as u32 <= 0xFFFF {
                        len_estimate += 6;
                    } else {
                        len_estimate += 12;
                    }
                }
            }
        }
    }

    // Preallocate the array
    let mut bytes = Vec::with_capacity(len_estimate);
    let mut i = 0;
    let n = text.len();
    bytes.push(quote_char);

    // Note: "decode_wtf8_rune" returns a width of zero for a multi-byte
    // sequence that's cut off by the end of the text. The Go code doesn't
    // account for that and loops forever. Treating the width as one byte in
    // that case is the only deliberate difference here.
    while i < n {
        let (mut c, mut width) = decode_wtf8_rune(&text[i..]);

        // Fast path: a run of characters that don't need escaping
        if can_print_without_escape(c, ascii_only) {
            let start = i;
            i += width.max(1);
            while i < n {
                (c, width) = decode_wtf8_rune(&text[i..]);
                if !can_print_without_escape(c, ascii_only) {
                    break;
                }
                i += width.max(1);
            }
            bytes.extend_from_slice(&text[start..i]);
            continue;
        }

        match c {
            0x08 => {
                bytes.extend_from_slice(b"\\b");
                i += 1;
            }

            0x0C => {
                bytes.extend_from_slice(b"\\f");
                i += 1;
            }

            0x0A => {
                bytes.extend_from_slice(b"\\n");
                i += 1;
            }

            0x0D => {
                bytes.extend_from_slice(b"\\r");
                i += 1;
            }

            0x09 => {
                bytes.extend_from_slice(b"\\t");
                i += 1;
            }

            0x5C => {
                bytes.extend_from_slice(b"\\\\");
                i += 1;
            }

            0x22 => {
                if quote_char == b'"' {
                    bytes.extend_from_slice(b"\\\"");
                } else {
                    bytes.push(b'"');
                }
                i += 1;
            }

            0x27 => {
                if quote_char == b'\'' {
                    bytes.extend_from_slice(b"\\'");
                } else {
                    bytes.push(b'\'');
                }
                i += 1;
            }

            _ => {
                i += width.max(1);
                if c <= 0xFFFF {
                    bytes.extend_from_slice(&[
                        b'\\',
                        b'u',
                        HEX_CHARS[(c >> 12) as usize],
                        HEX_CHARS[((c >> 8) & 15) as usize],
                        HEX_CHARS[((c >> 4) & 15) as usize],
                        HEX_CHARS[(c & 15) as usize],
                    ]);
                } else {
                    c -= 0x10000;
                    let lo = FIRST_HIGH_SURROGATE + ((c >> 10) & 0x3FF);
                    let hi = FIRST_LOW_SURROGATE + (c & 0x3FF);
                    bytes.extend_from_slice(&[
                        b'\\',
                        b'u',
                        HEX_CHARS[(lo >> 12) as usize],
                        HEX_CHARS[((lo >> 8) & 15) as usize],
                        HEX_CHARS[((lo >> 4) & 15) as usize],
                        HEX_CHARS[(lo & 15) as usize],
                        b'\\',
                        b'u',
                        HEX_CHARS[(hi >> 12) as usize],
                        HEX_CHARS[((hi >> 8) & 15) as usize],
                        HEX_CHARS[((hi >> 4) & 15) as usize],
                        HEX_CHARS[(hi & 15) as usize],
                    ]);
                }
            }
        }
    }

    bytes.push(quote_char);
    bytes
}
