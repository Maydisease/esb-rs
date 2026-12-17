use std::borrow::Cow;

use memchr::memmem;

/// This provides an efficient way to join lots of big string and byte slices
/// together. It avoids the cost of repeatedly reallocating as the buffer grows
/// by measuring exactly how big the buffer should be and then allocating once.
/// This is a measurable speedup.
///
/// Like the Go version, this doesn't copy the data that's added to it until
/// the end. Pieces can either be borrowed for the lifetime of the joiner or
/// handed over to it.
#[derive(Default)]
pub struct Joiner<'a> {
    strings: Vec<JoinerString<'a>>,
    bytes: Vec<JoinerBytes<'a>>,
    length: u32,
    last_byte: u8,
}

struct JoinerString<'a> {
    data: Cow<'a, str>,
    offset: u32,
}

struct JoinerBytes<'a> {
    data: Cow<'a, [u8]>,
    offset: u32,
}

impl<'a> Joiner<'a> {
    pub fn add_string(&mut self, data: impl Into<Cow<'a, str>>) {
        let data = data.into();
        if let Some(&last) = data.as_bytes().last() {
            self.last_byte = last;
        }
        let len = data.len() as u32;
        self.strings.push(JoinerString { data, offset: self.length });
        self.length += len;
    }

    pub fn add_bytes(&mut self, data: impl Into<Cow<'a, [u8]>>) {
        let data = data.into();
        if let Some(&last) = data.last() {
            self.last_byte = last;
        }
        let len = data.len() as u32;
        self.bytes.push(JoinerBytes { data, offset: self.length });
        self.length += len;
    }

    pub fn last_byte(&self) -> u8 {
        self.last_byte
    }

    pub fn length(&self) -> u32 {
        self.length
    }

    pub fn ensure_newline_at_end(&mut self) {
        if self.length > 0 && self.last_byte != b'\n' {
            self.add_string("\n");
        }
    }

    pub fn done(mut self) -> Vec<u8> {
        if self.strings.is_empty() && self.bytes.len() == 1 && self.bytes[0].offset == 0 {
            // No need to allocate if there was only a single byte array written
            return self.bytes.pop().unwrap().data.into_owned();
        }
        let mut buffer = vec![0u8; self.length as usize];
        for item in &self.strings {
            let offset = item.offset as usize;
            buffer[offset..offset + item.data.len()].copy_from_slice(item.data.as_bytes());
        }
        for item in &self.bytes {
            let offset = item.offset as usize;
            buffer[offset..offset + item.data.len()].copy_from_slice(&item.data);
        }
        buffer
    }

    pub fn contains(&self, s: &str, b: &[u8]) -> bool {
        let finder = memmem::Finder::new(s.as_bytes());
        if self.strings.iter().any(|item| finder.find(item.data.as_bytes()).is_some()) {
            return true;
        }
        let finder = memmem::Finder::new(b);
        self.bytes.iter().any(|item| finder.find(&item.data).is_some())
    }
}
