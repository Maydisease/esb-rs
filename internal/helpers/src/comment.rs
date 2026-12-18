use std::borrow::Cow;

#[cfg(not(feature = "wasm-slim"))]
use memchr::memmem;

#[inline]
fn find_close_tag(text: &[u8]) -> Option<usize> {
    #[cfg(not(feature = "wasm-slim"))]
    {
        memmem::find(text, b"</")
    }
    #[cfg(feature = "wasm-slim")]
    {
        text.windows(2).position(|w| w == b"</")
    }
}

pub fn escape_closing_tag<'a>(text: &'a [u8], slash_tag: &str) -> Cow<'a, [u8]> {
    if slash_tag.is_empty() {
        return Cow::Borrowed(text);
    }
    let Some(mut i) = find_close_tag(text) else {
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
        match find_close_tag(text) {
            Some(next) => i = next,
            None => break,
        }
    }
    b.extend_from_slice(text);
    Cow::Owned(b)
}
