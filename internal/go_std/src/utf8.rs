//! Port of the parts of Go's "unicode/utf8" package that esbuild uses.
//!
//! The important difference from Rust's own UTF-8 handling is the treatment
//! of invalid input: Go decodes every byte that isn't part of a well-formed
//! sequence as U+FFFD with a width of exactly one byte. Byte offsets, column
//! counts, and escaping decisions throughout esbuild depend on that.

pub const RUNE_ERROR: char = '\u{FFFD}';
pub const RUNE_SELF: u8 = 0x80;
pub const UTF_MAX: usize = 4;
pub const MAX_RUNE: u32 = 0x10FFFF;

/// Go's "utf8.DecodeRuneInString" (and "utf8.DecodeRune").
///
/// Returns `(RUNE_ERROR, 0)` for empty input and `(RUNE_ERROR, 1)` for
/// invalid input. A width of 1 with `RUNE_ERROR` therefore means "invalid".
#[inline]
pub fn decode_rune(s: &[u8]) -> (char, usize) {
    match s.first() {
        None => (RUNE_ERROR, 0),
        Some(&s0) if s0 < RUNE_SELF => (s0 as char, 1),
        Some(&s0) => decode_rune_multi_byte(s0, s),
    }
}

fn decode_rune_multi_byte(s0: u8, s: &[u8]) -> (char, usize) {
    // The size of the sequence and the accepted range for the second byte.
    // This is the same information as Go's "first" and "acceptRanges" tables.
    let (size, lo, hi) = match s0 {
        0xC2..=0xDF => (2, 0x80, 0xBF),
        0xE0 => (3, 0xA0, 0xBF),
        0xE1..=0xEC | 0xEE..=0xEF => (3, 0x80, 0xBF),
        0xED => (3, 0x80, 0x9F),
        0xF0 => (4, 0x90, 0xBF),
        0xF1..=0xF3 => (4, 0x80, 0xBF),
        0xF4 => (4, 0x80, 0x8F),
        _ => return (RUNE_ERROR, 1),
    };
    if s.len() < size {
        return (RUNE_ERROR, 1);
    }
    let b1 = s[1];
    if b1 < lo || hi < b1 {
        return (RUNE_ERROR, 1);
    }
    let code_point = if size == 2 {
        ((s0 & 0x1F) as u32) << 6 | (b1 & 0x3F) as u32
    } else {
        let b2 = s[2];
        if !(0x80..=0xBF).contains(&b2) {
            return (RUNE_ERROR, 1);
        }
        if size == 3 {
            ((s0 & 0x0F) as u32) << 12 | ((b1 & 0x3F) as u32) << 6 | (b2 & 0x3F) as u32
        } else {
            let b3 = s[3];
            if !(0x80..=0xBF).contains(&b3) {
                return (RUNE_ERROR, 1);
            }
            ((s0 & 0x07) as u32) << 18 | ((b1 & 0x3F) as u32) << 12 | ((b2 & 0x3F) as u32) << 6 | (b3 & 0x3F) as u32
        }
    };
    // The accepted ranges above exclude overlong encodings, surrogates, and
    // values past U+10FFFF, so this never falls back in practice.
    (char::from_u32(code_point).unwrap_or(RUNE_ERROR), size)
}

/// Go's "utf8.RuneStart".
#[inline]
pub fn rune_start(b: u8) -> bool {
    b & 0xC0 != 0x80
}

/// Go's "utf8.DecodeLastRuneInString" (and "utf8.DecodeLastRune").
#[inline]
pub fn decode_last_rune(s: &[u8]) -> (char, usize) {
    let end = s.len();
    if end == 0 {
        return (RUNE_ERROR, 0);
    }
    let last = s[end - 1];
    if last < RUNE_SELF {
        return (last as char, 1);
    }

    // Guard against O(n^2) behavior when traversing backwards through
    // strings with long sequences of invalid UTF-8.
    let lim = end.saturating_sub(UTF_MAX);
    let mut start = end - 1;
    while start > lim {
        start -= 1;
        if rune_start(s[start]) {
            break;
        }
    }
    let (r, size) = decode_rune(&s[start..end]);
    if start + size != end {
        return (RUNE_ERROR, 1);
    }
    (r, size)
}

/// Go's "utf8.RuneLen" for a valid code point.
#[inline]
pub fn rune_len(c: char) -> usize {
    c.len_utf8()
}

/// Go's "utf8.AppendRune" (and "strings.Builder.WriteRune").
#[inline]
pub fn append_rune(buf: &mut Vec<u8>, c: char) {
    if (c as u32) < RUNE_SELF as u32 {
        buf.push(c as u8);
    } else {
        let mut tmp = [0u8; UTF_MAX];
        buf.extend_from_slice(c.encode_utf8(&mut tmp).as_bytes());
    }
}

/// Go's "utf8.ValidString".
#[inline]
pub fn valid(s: &[u8]) -> bool {
    std::str::from_utf8(s).is_ok()
}

/// Iterates the way Go's "for i, c := range str" does: yields the byte
/// offset and code point of every rune, where each invalid byte is its own
/// U+FFFD.
#[inline]
pub fn runes(s: &[u8]) -> Runes<'_> {
    Runes { s, pos: 0 }
}

#[derive(Clone)]
pub struct Runes<'a> {
    s: &'a [u8],
    pos: usize,
}

impl Iterator for Runes<'_> {
    type Item = (usize, char);

    #[inline]
    fn next(&mut self) -> Option<(usize, char)> {
        if self.pos >= self.s.len() {
            return None;
        }
        let i = self.pos;
        let (c, size) = decode_rune(&self.s[i..]);
        self.pos += size;
        Some((i, c))
    }
}

/// The text that Go code sees when it reads bytes rune by rune (a "for range"
/// loop, a regular expression): every byte that isn't part of a valid encoding
/// is U+FFFD on its own. This is not what "String::from_utf8_lossy" does, which
/// replaces a truncated sequence of several bytes with a single U+FFFD.
pub fn to_string_like_go(s: &[u8]) -> std::borrow::Cow<'_, str> {
    match std::str::from_utf8(s) {
        Ok(text) => std::borrow::Cow::Borrowed(text),
        Err(_) => std::borrow::Cow::Owned(runes(s).map(|(_, c)| c).collect()),
    }
}

/// Go's "utf8.RuneCountInString".
pub fn rune_count(s: &[u8]) -> usize {
    runes(s).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_every_scalar_value_like_std() {
        let mut buf = [0u8; 4];
        for cp in 0..=MAX_RUNE {
            let Some(c) = char::from_u32(cp) else { continue };
            let encoded = c.encode_utf8(&mut buf).as_bytes();
            assert_eq!(decode_rune(encoded), (c, encoded.len()), "U+{cp:04X}");
            assert_eq!(decode_last_rune(encoded), (c, encoded.len()), "U+{cp:04X}");
        }
    }

    #[test]
    fn to_string_like_go_replaces_every_bad_byte() {
        assert_eq!(to_string_like_go(b"abc"), "abc");
        assert!(matches!(to_string_like_go("h\u{e9}".as_bytes()), std::borrow::Cow::Borrowed(_)));

        // A lone surrogate the way Go writes it: three bytes, none of which is valid
        assert_eq!(to_string_like_go(b"a\xED\xA0\x80b"), "a\u{FFFD}\u{FFFD}\u{FFFD}b");

        // A truncated sequence: two bytes, where "from_utf8_lossy" gives one replacement
        assert_eq!(to_string_like_go(b"\xE2\x82"), "\u{FFFD}\u{FFFD}");
        assert_eq!(String::from_utf8_lossy(b"\xE2\x82"), "\u{FFFD}");
    }

    #[test]
    fn invalid_input_is_one_byte_wide() {
        assert_eq!(decode_rune(b""), (RUNE_ERROR, 0));
        assert_eq!(decode_last_rune(b""), (RUNE_ERROR, 0));

        let invalid: &[&[u8]] = &[
            b"\x80",             // Continuation byte on its own
            b"\xC0\x80",         // Overlong encoding of U+0000
            b"\xC1\xBF",         // Overlong encoding of U+007F
            b"\xE0\x80\x80",     // Overlong 3-byte encoding
            b"\xED\xA0\x80",     // UTF-8 encoded surrogate (WTF-8)
            b"\xF0\x80\x80\x80", // Overlong 4-byte encoding
            b"\xF4\x90\x80\x80", // Past U+10FFFF
            b"\xF5\x80\x80\x80", // Invalid lead byte
            b"\xE2\x82",         // Truncated 3-byte sequence
            b"\xE2\x82a",        // Truncated 3-byte sequence followed by ASCII
            b"\xFF",
        ];
        for s in invalid {
            assert_eq!(decode_rune(s), (RUNE_ERROR, 1), "{s:x?}");
        }
        for s in [&b"\x80"[..], b"a\xFF", b"\xE2\x82", b"\xED\xA0\x80"] {
            assert_eq!(decode_last_rune(s), (RUNE_ERROR, 1), "{s:x?}");
        }
    }

    #[test]
    fn range_iteration_matches_go() {
        // Go: for i, c := range "a\xE2\x82b\u20ACc" { ... }
        let got: Vec<(usize, char)> = runes(b"a\xE2\x82b\xE2\x82\xACc").collect();
        assert_eq!(got, vec![(0, 'a'), (1, RUNE_ERROR), (2, RUNE_ERROR), (3, 'b'), (4, '\u{20AC}'), (7, 'c')]);
    }
}
