use crate::decode_wtf8_rune;

const HEX_CHARS: &[u8; 16] = b"0123456789ABCDEF";
const FIRST_ASCII: u32 = 0x20;
const LAST_ASCII: u32 = 0x7E;
const FIRST_HIGH_SURROGATE: u32 = 0xD800;
const FIRST_LOW_SURROGATE: u32 = 0xDC00;
const LAST_LOW_SURROGATE: u32 = 0xDFFF;

// Lookup table for single-byte ASCII characters that never need escaping.
// Matches `can_print_without_escape` for bytes < 0x80.
const SAFE_ASCII: [bool; 256] = {
    let mut table = [false; 256];
    let mut c = FIRST_ASCII as usize;
    while c <= LAST_ASCII as usize {
        table[c] = c != b'\\' as usize && c != b'"' as usize;
        c += 1;
    }
    table
};

#[inline]
fn skip_safe_ascii(text: &[u8], mut i: usize) -> usize {
    let n = text.len();
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use core::arch::wasm32::*;
        let min_v = u8x16_splat(0x20);
        let max_v = u8x16_splat(0x7E);
        let bs_v = u8x16_splat(b'\\');
        let qt_v = u8x16_splat(b'"');
        while i + 16 <= n {
            // SAFETY: `i + 16 <= n` guarantees 16 readable bytes at `text.as_ptr().add(i)`.
            let v = unsafe { v128_load(text.as_ptr().add(i) as *const v128) };
            let bad =
                v128_or(v128_or(u8x16_lt(v, min_v), u8x16_gt(v, max_v)), v128_or(u8x16_eq(v, bs_v), u8x16_eq(v, qt_v)));
            let mask = u8x16_bitmask(bad);
            if mask != 0 {
                return i + mask.trailing_zeros() as usize;
            }
            i += 16;
        }
    }
    while i < n && SAFE_ASCII[text[i] as usize] {
        i += 1;
    }
    i
}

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
    // Note: Single-pass quoting with an ASCII fast path avoids scanning large
    // source-map `sourcesContent` buffers twice while producing byte-for-byte
    // identical output to Go's two-pass implementation.
    let n = text.len();
    let mut bytes = Vec::with_capacity(n.saturating_add(n >> 4).saturating_add(2));
    let mut i = 0;
    bytes.push(quote_char);

    // Note: "decode_wtf8_rune" returns a width of zero for a multi-byte
    // sequence that's cut off by the end of the text. The Go code doesn't
    // account for that and loops forever. Treating the width as one byte in
    // that case is the only deliberate difference here.
    while i < n {
        // Fast path: scan a contiguous run of safe ASCII bytes in one memcpy
        let ascii_start = i;
        i = skip_safe_ascii(text, i);
        if i > ascii_start {
            bytes.extend_from_slice(&text[ascii_start..i]);
            if i == n {
                break;
            }
        }

        let b = text[i];
        if b < 0x80 {
            i += 1;
            match b {
                0x08 => bytes.extend_from_slice(b"\\b"),
                0x0C => bytes.extend_from_slice(b"\\f"),
                0x0A => bytes.extend_from_slice(b"\\n"),
                0x0D => bytes.extend_from_slice(b"\\r"),
                0x09 => bytes.extend_from_slice(b"\\t"),
                0x5C => bytes.extend_from_slice(b"\\\\"),
                0x22 => {
                    if quote_char == b'"' {
                        bytes.extend_from_slice(b"\\\"");
                    } else {
                        bytes.push(b'"');
                    }
                }
                0x7F if !ascii_only => {
                    // Matches `can_print_without_escape`: 0x7F > LAST_ASCII (0x7E) so it is
                    // only escaped when `ascii_only` is true.
                    bytes.push(0x7F);
                }
                _ => {
                    bytes.extend_from_slice(&[
                        b'\\',
                        b'u',
                        b'0',
                        b'0',
                        HEX_CHARS[(b >> 4) as usize],
                        HEX_CHARS[(b & 15) as usize],
                    ]);
                }
            }
            continue;
        }

        let (mut c, mut width) = decode_wtf8_rune(&text[i..]);

        // Fast path: a run of non-ASCII characters that don't need escaping
        if can_print_without_escape(c, ascii_only) {
            let start = i;
            i += width.max(1);
            while i < n {
                if SAFE_ASCII[text[i] as usize] {
                    i += 1;
                    continue;
                }
                if text[i] < 0x80 {
                    break;
                }
                (c, width) = decode_wtf8_rune(&text[i..]);
                if !can_print_without_escape(c, ascii_only) {
                    break;
                }
                i += width.max(1);
            }
            bytes.extend_from_slice(&text[start..i]);
            continue;
        }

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

    bytes.push(quote_char);
    bytes
}
