use std::borrow::Cow;

use memchr::memmem;

pub fn escape_closing_tag<'a>(text: &'a [u8], slash_tag: &str) -> Cow<'a, [u8]> {
    if slash_tag.is_empty() {
        return Cow::Borrowed(text);
    }
    let Some(mut i) = memmem::find(text, b"</") else {
        return Cow::Borrowed(text);
    };
    let mut text = text;
    let mut b = Vec::with_capacity(text.len() + 1);
    loop {
        b.extend_from_slice(&text[..i + 1]);
        text = &text[i + 1..];

        // Note: Go uses "strings.EqualFold" here, which also applies Unicode
        // case folding. The only tags this is called with are "/script" and
        // "/style", and a non-ASCII character that folds to an ASCII letter
        // takes up more than one byte, so the fixed-length prefix could never
        // match. That makes ASCII case folding equivalent.
        if text.len() >= slash_tag.len() && text[..slash_tag.len()].eq_ignore_ascii_case(slash_tag.as_bytes()) {
            b.push(b'\\');
        }
        match memmem::find(text, b"</") {
            Some(next) => i = next,
            None => break,
        }
    }
    b.extend_from_slice(text);
    Cow::Owned(b)
}
