use go_std::utf8;

const RUNE_ERROR: u32 = utf8::RUNE_ERROR as u32;

pub fn contains_non_bmp_code_point(text: &[u8]) -> bool {
    utf8::runes(text).any(|(_, c)| c as u32 > 0xFFFF)
}

/// This does "contains_non_bmp_code_point(utf16_to_string(text))" without any allocations
pub fn contains_non_bmp_code_point_utf16(text: &[u16]) -> bool {
    let n = text.len();
    if n > 0 {
        for (i, &c) in text[..n - 1].iter().enumerate() {
            // Check for a high surrogate
            if (0xD800..=0xDBFF).contains(&c) {
                // Check for a low surrogate
                let c2 = text[i + 1];
                if (0xDC00..=0xDFFF).contains(&c2) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn string_to_utf16(text: &[u8]) -> Vec<u16> {
    let mut decoded = Vec::with_capacity(text.len());
    for (_, c) in utf8::runes(text) {
        let mut c = c as u32;
        if c <= 0xFFFF {
            decoded.push(c as u16);
        } else {
            c -= 0x10000;
            decoded.push((0xD800 + ((c >> 10) & 0x3FF)) as u16);
            decoded.push((0xDC00 + (c & 0x3FF)) as u16);
        }
    }
    decoded
}

/// The result is WTF-8, which means it isn't valid UTF-8 if the text
/// contains a lone surrogate. That's why this returns bytes.
pub fn utf16_to_string(text: &[u16]) -> Vec<u8> {
    let mut temp = [0u8; utf8::UTF_MAX];
    let mut b = Vec::with_capacity(text.len());
    let n = text.len();
    let mut i = 0;
    while i < n {
        let mut r1 = text[i] as u32;
        if (0xD800..=0xDBFF).contains(&r1) && i + 1 < n {
            let r2 = text[i + 1] as u32;
            if (0xDC00..=0xDFFF).contains(&r2) {
                r1 = (((r1 - 0xD800) << 10) | (r2 - 0xDC00)) + 0x10000;
                i += 1;
            }
        }
        let width = encode_wtf8_rune(&mut temp, r1);
        b.extend_from_slice(&temp[..width]);
        i += 1;
    }
    b
}

/// On failure this returns the lone surrogate that was encountered. On
/// success the result is always valid UTF-8, so it's returned as a string.
pub fn utf16_to_string_with_validation(text: &[u16]) -> Result<String, u16> {
    let mut temp = [0u8; utf8::UTF_MAX];
    let mut b = Vec::with_capacity(text.len());
    let n = text.len();
    let mut i = 0;
    while i < n {
        let mut r1 = text[i] as u32;
        if (0xD800..=0xDBFF).contains(&r1) {
            if i + 1 < n {
                let r2 = text[i + 1] as u32;
                if (0xDC00..=0xDFFF).contains(&r2) {
                    r1 = (((r1 - 0xD800) << 10) | (r2 - 0xDC00)) + 0x10000;
                    i += 1;
                } else {
                    return Err(r1 as u16);
                }
            } else {
                return Err(r1 as u16);
            }
        } else if (0xDC00..=0xDFFF).contains(&r1) {
            return Err(r1 as u16);
        }
        let width = encode_wtf8_rune(&mut temp, r1);
        b.extend_from_slice(&temp[..width]);
        i += 1;
    }
    Ok(String::from_utf8(b).expect("text without lone surrogates is valid UTF-8"))
}

/// Does "utf16_to_string(text) == str" without a temporary allocation
pub fn utf16_equals_string(text: &[u16], str: impl AsRef<[u8]>) -> bool {
    let str = str.as_ref();
    if text.len() > str.len() {
        // Strings can't be equal if UTF-16 encoding is longer than UTF-8 encoding
        return false;
    }
    let mut temp = [0u8; utf8::UTF_MAX];
    let n = text.len();
    let mut j = 0;
    let mut i = 0;
    while i < n {
        let mut r1 = text[i] as u32;
        if (0xD800..=0xDBFF).contains(&r1) && i + 1 < n {
            let r2 = text[i + 1] as u32;
            if (0xDC00..=0xDFFF).contains(&r2) {
                r1 = (((r1 - 0xD800) << 10) | (r2 - 0xDC00)) + 0x10000;
                i += 1;
            }
        }
        let width = encode_wtf8_rune(&mut temp, r1);
        if j + width > str.len() {
            return false;
        }
        if temp[..width] != str[j..j + width] {
            return false;
        }
        j += width;
        i += 1;
    }
    j == str.len()
}

pub fn utf16_equals_utf16(a: &[u16], b: &[u16]) -> bool {
    a == b
}

/// This is a clone of Go's "utf8.EncodeRune" that has been modified to encode
/// using WTF-8 instead. See https://simonsapin.github.io/wtf-8/ for more info.
pub fn encode_wtf8_rune(p: &mut [u8], r: u32) -> usize {
    let mut r = r;
    if r <= 0x7F {
        p[0] = r as u8;
        return 1;
    }
    if r <= 0x7FF {
        p[0] = 0xC0 | (r >> 6) as u8;
        p[1] = 0x80 | ((r as u8) & 0x3F);
        return 2;
    }
    if r > utf8::MAX_RUNE {
        r = RUNE_ERROR;
    }
    if r <= 0xFFFF {
        p[0] = 0xE0 | (r >> 12) as u8;
        p[1] = 0x80 | (((r >> 6) as u8) & 0x3F);
        p[2] = 0x80 | ((r as u8) & 0x3F);
        return 3;
    }
    p[0] = 0xF0 | (r >> 18) as u8;
    p[1] = 0x80 | (((r >> 12) as u8) & 0x3F);
    p[2] = 0x80 | (((r >> 6) as u8) & 0x3F);
    p[3] = 0x80 | ((r as u8) & 0x3F);
    4
}

/// This is a clone of Go's "utf8.DecodeRuneInString" that has been modified
/// to decode using WTF-8 instead. See https://simonsapin.github.io/wtf-8/ for
/// more info.
///
/// Unlike the standard decoder, this can return surrogate code points, which
/// is why the code point is a "u32" instead of a "char".
pub fn decode_wtf8_rune(s: &[u8]) -> (u32, usize) {
    let n = s.len();
    if n < 1 {
        return (RUNE_ERROR, 0);
    }

    let s0 = s[0];
    if s0 < 0x80 {
        return (s0 as u32, 1);
    }

    let sz = if (s0 & 0xE0) == 0xC0 {
        2
    } else if (s0 & 0xF0) == 0xE0 {
        3
    } else if (s0 & 0xF8) == 0xF0 {
        4
    } else {
        return (RUNE_ERROR, 1);
    };

    if n < sz {
        return (RUNE_ERROR, 0);
    }

    let s1 = s[1];
    if (s1 & 0xC0) != 0x80 {
        return (RUNE_ERROR, 1);
    }

    if sz == 2 {
        let cp = ((s0 & 0x1F) as u32) << 6 | (s1 & 0x3F) as u32;
        if cp < 0x80 {
            return (RUNE_ERROR, 1);
        }
        return (cp, 2);
    }
    let s2 = s[2];

    if (s2 & 0xC0) != 0x80 {
        return (RUNE_ERROR, 1);
    }

    if sz == 3 {
        let cp = ((s0 & 0x0F) as u32) << 12 | ((s1 & 0x3F) as u32) << 6 | (s2 & 0x3F) as u32;
        if cp < 0x0800 {
            return (RUNE_ERROR, 1);
        }
        return (cp, 3);
    }
    let s3 = s[3];

    if (s3 & 0xC0) != 0x80 {
        return (RUNE_ERROR, 1);
    }

    let cp = ((s0 & 0x07) as u32) << 18 | ((s1 & 0x3F) as u32) << 12 | ((s2 & 0x3F) as u32) << 6 | (s3 & 0x3F) as u32;
    if !(0x010000..=0x10FFFF).contains(&cp) {
        return (RUNE_ERROR, 1);
    }
    (cp, 4)
}
