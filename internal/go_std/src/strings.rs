//! Port of the parts of Go's "strings" package whose behavior differs from
//! the closest Rust equivalent.

use crate::casefold_table::FOLD_TO_SMALLEST;

// Maps a code point to the smallest code point that it's equal to under
// Unicode simple case folding
#[inline]
fn fold(c: char) -> u32 {
    if c.is_ascii() {
        return c.to_ascii_uppercase() as u32;
    }
    let c = c as u32;
    match FOLD_TO_SMALLEST.binary_search_by_key(&c, |&(from, _)| from) {
        Ok(i) => FOLD_TO_SMALLEST[i].1,
        Err(_) => c,
    }
}

/// Go's "strings.EqualFold": reports whether two strings are equal under
/// simple Unicode case folding, which is a more general form of case
/// insensitivity. Rust has no equivalent ("eq_ignore_ascii_case" only
/// handles ASCII, and comparing lowercase forms gives different answers).
pub fn equal_fold(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    let mut b = b.chars();
    for ca in a.chars() {
        match b.next() {
            Some(cb) if ca == cb || fold(ca) == fold(cb) => {}
            _ => return false,
        }
    }
    b.next().is_none()
}

/// Go's "strings.ToLower". Go maps each code point to its simple lowercase
/// form, while Rust's "str::to_lowercase" applies full case mapping (which
/// can expand a character and is sensitive to context, e.g. for a final
/// sigma). Taking the first character of the full mapping gives the simple
/// mapping.
pub fn to_lower(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect()
}

/// Go's "strings.ToUpper". See "to_lower" for how this differs from Rust.
pub fn to_upper(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_uppercase();
    }
    text.chars()
        .map(|c| {
            // Unlike for lowercase, some characters only have a full uppercase
            // mapping (e.g. "ß" becomes "SS"). Go leaves those unchanged.
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(first), None) => first,
                _ => c,
            }
        })
        .collect()
}
