use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::{Deref, Range};
use std::sync::Arc;

/// An immutable, cheaply clonable byte string that can be sliced without
/// copying. This is what a Go "string" is, and it's used for the places
/// where esbuild depends on that: source file contents are arbitrary bytes
/// that are shared between threads, and things like the line of text
/// attached to a log message are substrings of them.
#[derive(Clone, Default)]
pub struct SharedBytes {
    data: Option<Arc<[u8]>>,
    start: usize,
    end: usize,
}

impl SharedBytes {
    pub const fn new() -> SharedBytes {
        SharedBytes { data: None, start: 0, end: 0 }
    }

    #[inline]
    pub fn as_bytes(&self) -> &[u8] {
        match &self.data {
            Some(data) => &data[self.start..self.end],
            None => &[],
        }
    }

    /// The equivalent of Go's "str[start:end]". This shares the underlying
    /// allocation instead of copying.
    pub fn slice(&self, range: Range<usize>) -> SharedBytes {
        assert!(range.start <= range.end && range.end <= self.len(), "slice bounds out of range");
        if range.start == range.end {
            return SharedBytes::new();
        }
        SharedBytes { data: self.data.clone(), start: self.start + range.start, end: self.start + range.end }
    }

    /// For display purposes only. Invalid UTF-8 is replaced with U+FFFD.
    pub fn to_string_lossy(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(self.as_bytes())
    }
}

impl Deref for SharedBytes {
    type Target = [u8];

    #[inline]
    fn deref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl AsRef<[u8]> for SharedBytes {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl From<&[u8]> for SharedBytes {
    fn from(bytes: &[u8]) -> SharedBytes {
        if bytes.is_empty() {
            return SharedBytes::new();
        }
        SharedBytes { data: Some(Arc::from(bytes)), start: 0, end: bytes.len() }
    }
}

impl From<Vec<u8>> for SharedBytes {
    fn from(bytes: Vec<u8>) -> SharedBytes {
        SharedBytes::from(&bytes[..])
    }
}

impl From<&str> for SharedBytes {
    fn from(text: &str) -> SharedBytes {
        SharedBytes::from(text.as_bytes())
    }
}

impl From<String> for SharedBytes {
    fn from(text: String) -> SharedBytes {
        SharedBytes::from(text.as_bytes())
    }
}

impl PartialEq for SharedBytes {
    fn eq(&self, other: &SharedBytes) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl Eq for SharedBytes {}

impl PartialOrd for SharedBytes {
    fn partial_cmp(&self, other: &SharedBytes) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SharedBytes {
    fn cmp(&self, other: &SharedBytes) -> std::cmp::Ordering {
        self.as_bytes().cmp(other.as_bytes())
    }
}

impl Hash for SharedBytes {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_bytes().hash(state)
    }
}

impl fmt::Debug for SharedBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.to_string_lossy(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slicing_shares_and_compares_by_content() {
        let a = SharedBytes::from("hello world");
        let b = a.slice(6..11);
        assert_eq!(&b[..], b"world");
        assert_eq!(b, SharedBytes::from("world"));
        assert_eq!(&b.slice(1..3)[..], b"or");
        assert!(a.slice(3..3).is_empty());
        assert!(SharedBytes::new().is_empty());
    }
}
