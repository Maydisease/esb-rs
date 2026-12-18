//! Port of esbuild's "internal/js_ast/js_ident.go".

use go_std::utf8;

use crate::unicode::{
    UnicodeRangeTable, ID_CONTINUE_ES5_AND_ES_NEXT, ID_CONTINUE_ES5_OR_ES_NEXT, ID_START_ES5_AND_ES_NEXT,
    ID_START_ES5_OR_ES_NEXT,
};

// Go's "unicode.Is" for a table of sorted inclusive ranges
fn unicode_is(table: &UnicodeRangeTable, code_point: char) -> bool {
    let cp = code_point as u32;
    if cp <= 0xFFFF {
        let cp16 = cp as u16;
        let i = table.r16.partition_point(|&(_, hi)| hi < cp16);
        i < table.r16.len() && table.r16[i].0 <= cp16
    } else {
        let i = table.r32.partition_point(|&(_, hi)| hi < cp);
        i < table.r32.len() && table.r32[i].0 <= cp
    }
}

/// Like the Go version, this iterates over the text the way a Go "for range"
/// loop does, so it also accepts (and rejects) text that isn't valid UTF-8.
pub fn is_identifier(text: impl AsRef<[u8]>) -> bool {
    let text = text.as_ref();
    if text.is_empty() {
        return false;
    }
    for (i, code_point) in utf8::runes(text) {
        if i == 0 {
            if !is_identifier_start(code_point) {
                return false;
            }
        } else if !is_identifier_continue(code_point) {
            return false;
        }
    }
    true
}

pub fn is_identifier_es5_and_es_next(text: impl AsRef<[u8]>) -> bool {
    let text = text.as_ref();
    if text.is_empty() {
        return false;
    }
    for (i, code_point) in utf8::runes(text) {
        if i == 0 {
            if !is_identifier_start_es5_and_es_next(code_point) {
                return false;
            }
        } else if !is_identifier_continue_es5_and_es_next(code_point) {
            return false;
        }
    }
    true
}

pub fn force_valid_identifier(prefix: &str, text: impl AsRef<[u8]>) -> String {
    let mut text = text.as_ref();
    let mut sb = String::new();

    // Private identifiers must be prefixed by "#"
    if !prefix.is_empty() {
        sb.push_str(prefix);
    }

    // Identifier start
    let (c, width) = utf8::decode_rune(text);
    text = &text[width..];
    if is_identifier_start(c) {
        sb.push(c);
    } else {
        sb.push('_');
    }

    // Identifier continue
    while !text.is_empty() {
        let (c, width) = utf8::decode_rune(text);
        text = &text[width..];
        if is_identifier_continue(c) {
            sb.push(c);
        } else {
            sb.push('_');
        }
    }

    sb
}

// Decodes the code point at index "i", combining a surrogate pair if there is
// one. A lone surrogate isn't a "char", and is never part of an identifier.
#[inline]
fn decode_utf16(text: &[u16], i: &mut usize) -> Option<char> {
    let mut r1 = text[*i] as u32;
    if (0xD800..=0xDBFF).contains(&r1) && *i + 1 < text.len() {
        let r2 = text[*i + 1] as u32;
        if (0xDC00..=0xDFFF).contains(&r2) {
            r1 = ((r1 - 0xD800) << 10) + (r2 - 0xDC00) + 0x10000;
            *i += 1;
        }
    }
    char::from_u32(r1)
}

/// This does "is_identifier(utf16_to_string(text))" without any allocations
pub fn is_identifier_utf16(text: &[u16]) -> bool {
    let n = text.len();
    if n == 0 {
        return false;
    }
    let mut i = 0;
    while i < n {
        let is_start = i == 0;
        let r1 = decode_utf16(text, &mut i);
        if is_start {
            if !r1.is_some_and(is_identifier_start) {
                return false;
            }
        } else if !r1.is_some_and(is_identifier_continue) {
            return false;
        }
        i += 1;
    }
    true
}

/// This does "is_identifier_es5_and_es_next(utf16_to_string(text))" without any allocations
pub fn is_identifier_es5_and_es_next_utf16(text: &[u16]) -> bool {
    let n = text.len();
    if n == 0 {
        return false;
    }
    let mut i = 0;
    while i < n {
        let is_start = i == 0;
        let r1 = decode_utf16(text, &mut i);
        if is_start {
            if !r1.is_some_and(is_identifier_start_es5_and_es_next) {
                return false;
            }
        } else if !r1.is_some_and(is_identifier_continue_es5_and_es_next) {
            return false;
        }
        i += 1;
    }
    true
}

#[inline]
pub fn is_identifier_start(code_point: char) -> bool {
    if matches!(code_point, '_' | '$' | 'a'..='z' | 'A'..='Z') {
        return true;
    }

    // All ASCII identifier start code points are listed above
    if (code_point as u32) < 0x7F {
        return false;
    }

    unicode_is(&ID_START_ES5_OR_ES_NEXT, code_point)
}

#[inline]
pub fn is_identifier_continue(code_point: char) -> bool {
    if matches!(code_point, '_' | '$' | '0'..='9' | 'a'..='z' | 'A'..='Z') {
        return true;
    }

    // All ASCII identifier start code points are listed above
    if (code_point as u32) < 0x7F {
        return false;
    }

    // ZWNJ and ZWJ are allowed in identifiers
    if code_point == '\u{200C}' || code_point == '\u{200D}' {
        return true;
    }

    unicode_is(&ID_CONTINUE_ES5_OR_ES_NEXT, code_point)
}

pub fn is_identifier_start_es5_and_es_next(code_point: char) -> bool {
    if matches!(code_point, '_' | '$' | 'a'..='z' | 'A'..='Z') {
        return true;
    }

    // All ASCII identifier start code points are listed above
    if (code_point as u32) < 0x7F {
        return false;
    }

    unicode_is(&ID_START_ES5_AND_ES_NEXT, code_point)
}

pub fn is_identifier_continue_es5_and_es_next(code_point: char) -> bool {
    if matches!(code_point, '_' | '$' | '0'..='9' | 'a'..='z' | 'A'..='Z') {
        return true;
    }

    // All ASCII identifier start code points are listed above
    if (code_point as u32) < 0x7F {
        return false;
    }

    // ZWNJ and ZWJ are allowed in identifiers
    if code_point == '\u{200C}' || code_point == '\u{200D}' {
        return true;
    }

    unicode_is(&ID_CONTINUE_ES5_AND_ES_NEXT, code_point)
}

/// See the "White Space Code Points" table in the ECMAScript standard
#[inline]
pub fn is_whitespace(code_point: char) -> bool {
    matches!(
        code_point,
        '\u{0009}' // character tabulation
        | '\u{000B}' // line tabulation
        | '\u{000C}' // form feed
        | '\u{0020}' // space
        | '\u{00A0}' // no-break space

        // Unicode "Space_Separator" code points
        | '\u{1680}' // ogham space mark
        | '\u{2000}' // en quad
        | '\u{2001}' // em quad
        | '\u{2002}' // en space
        | '\u{2003}' // em space
        | '\u{2004}' // three-per-em space
        | '\u{2005}' // four-per-em space
        | '\u{2006}' // six-per-em space
        | '\u{2007}' // figure space
        | '\u{2008}' // punctuation space
        | '\u{2009}' // thin space
        | '\u{200A}' // hair space
        | '\u{202F}' // narrow no-break space
        | '\u{205F}' // medium mathematical space
        | '\u{3000}' // ideographic space

        | '\u{FEFF}' // zero width non-breaking space
    )
}
