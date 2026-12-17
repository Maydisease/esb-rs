// Copyright 2009 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Port of Go's standard library "path" package (slash-separated paths).
//!
//! Paths in Go are arbitrary byte slices, so the primary functions operate on
//! `&[u8]`. The `*_str` variants are thin zero-cost wrappers where the output
//! is guaranteed to remain valid UTF-8.

use std::borrow::Cow;

// A lazybuf is a lazily constructed path buffer.
// It supports append, reading previously appended bytes,
// and retrieving the final slice/buffer. It does not allocate a buffer
// to hold the output until that output diverges from s.
struct LazyBuf<'a> {
    s: &'a [u8],
    buf: Option<Vec<u8>>,
    w: usize,
}

impl<'a> LazyBuf<'a> {
    fn new(s: &'a [u8]) -> Self {
        Self { s, buf: None, w: 0 }
    }

    fn index(&self, i: usize) -> u8 {
        if let Some(buf) = &self.buf {
            buf[i]
        } else {
            self.s[i]
        }
    }

    fn append(&mut self, c: u8) {
        if self.buf.is_none() {
            if self.w < self.s.len() && self.s[self.w] == c {
                self.w += 1;
                return;
            }
            let mut buf = Vec::with_capacity(self.s.len());
            buf.extend_from_slice(&self.s[..self.w]);
            buf.push(c);
            self.w += 1;
            self.buf = Some(buf);
            return;
        }
        self.buf.as_mut().unwrap().push(c);
        self.w += 1;
    }

    fn truncate(&mut self, w: usize) {
        self.w = w;
        if let Some(buf) = &mut self.buf {
            buf.truncate(w);
        }
    }

    fn into_cow(self) -> Cow<'a, [u8]> {
        match self.buf {
            Some(buf) => Cow::Owned(buf),
            None => Cow::Borrowed(&self.s[..self.w]),
        }
    }
}

/// Clean returns the shortest path name equivalent to path
/// by purely lexical processing. It applies the following rules
/// iteratively until no further processing can be done:
///
///  1. Replace multiple slashes with a single slash.
///  2. Eliminate each . path name element (the current directory).
///  3. Eliminate each inner .. path name element (the parent directory)
///     along with the non-.. element that precedes it.
///  4. Eliminate .. elements that begin a rooted path:
///     that is, replace "/.." by "/" at the beginning of a path.
///
/// The returned path ends in a slash only if it is the root "/".
///
/// If the result of this process is an empty string, Clean
/// returns the string ".".
pub fn clean(path: &[u8]) -> Cow<'_, [u8]> {
    if path.is_empty() {
        return Cow::Borrowed(b".");
    }

    let rooted = path[0] == b'/';
    let n = path.len();

    // Invariants:
    //	reading from path; r is index of next byte to process.
    //	writing to buf; w is index of next byte to write.
    //	dotdot is index in buf where .. must stop, either because
    //		it is the leading slash or it is a leading ../../.. prefix.
    let mut out = LazyBuf::new(path);
    let mut r = 0;
    let mut dotdot = 0;
    if rooted {
        out.append(b'/');
        r = 1;
        dotdot = 1;
    }

    while r < n {
        if path[r] == b'/' {
            // empty path element
            r += 1;
        } else if path[r] == b'.' && (r + 1 == n || path[r + 1] == b'/') {
            // . element
            r += 1;
        } else if path[r] == b'.' && r + 1 < n && path[r + 1] == b'.' && (r + 2 == n || path[r + 2] == b'/') {
            // .. element: remove to last /
            r += 2;
            if out.w > dotdot {
                // can backtrack
                let mut w = out.w - 1;
                while w > dotdot && out.index(w) != b'/' {
                    w -= 1;
                }
                out.truncate(w);
            } else if !rooted {
                // cannot backtrack, but not rooted, so append .. element.
                if out.w > 0 {
                    out.append(b'/');
                }
                out.append(b'.');
                out.append(b'.');
                dotdot = out.w;
            }
        } else {
            // real path element.
            // add slash if needed
            if (rooted && out.w != 1) || (!rooted && out.w != 0) {
                out.append(b'/');
            }
            // copy element
            while r < n && path[r] != b'/' {
                out.append(path[r]);
                r += 1;
            }
        }
    }

    // Turn empty string into "."
    if out.w == 0 {
        return Cow::Borrowed(b".");
    }

    out.into_cow()
}

/// UTF-8 wrapper around [`clean`]. Since `clean` only slices on ASCII `'/'`
/// and inserts ASCII `'/'` and `'.'`, valid UTF-8 always produces valid UTF-8.
pub fn clean_str(path: &str) -> Cow<'_, str> {
    match clean(path.as_bytes()) {
        Cow::Borrowed(bytes) => Cow::Borrowed(std::str::from_utf8(bytes).unwrap()),
        Cow::Owned(bytes) => Cow::Owned(String::from_utf8(bytes).unwrap()),
    }
}

/// Split splits path immediately following the final slash,
/// separating it into a directory and file name component.
/// If there is no slash in path, Split returns an empty dir and
/// file set to path.
/// The returned values have the property that path = dir+file.
pub fn split(path: &[u8]) -> (&[u8], &[u8]) {
    match path.iter().rposition(|&b| b == b'/') {
        Some(i) => (&path[..i + 1], &path[i + 1..]),
        None => (b"", path),
    }
}

/// UTF-8 wrapper around [`split`].
pub fn split_str(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(i) => (&path[..i + 1], &path[i + 1..]),
        None => ("", path),
    }
}

/// Join joins any number of path elements into a single path,
/// separating them with slashes. Empty elements are ignored.
/// The result is Cleaned. However, if the argument list is
/// empty or all its elements are empty, Join returns
/// an empty string.
pub fn join<T: AsRef<[u8]>>(elem: &[T]) -> Vec<u8> {
    let size: usize = elem.iter().map(|e| e.as_ref().len()).sum();
    if size == 0 {
        return Vec::new();
    }
    let mut buf = Vec::with_capacity(size + elem.len() - 1);
    for e in elem {
        let e = e.as_ref();
        if !buf.is_empty() || !e.is_empty() {
            if !buf.is_empty() {
                buf.push(b'/');
            }
            buf.extend_from_slice(e);
        }
    }
    clean(&buf).into_owned()
}

/// UTF-8 wrapper around [`join`].
pub fn join_str(elem: &[&str]) -> String {
    String::from_utf8(join(elem)).unwrap()
}

/// Ext returns the file name extension used by path.
/// The extension is the suffix beginning at the final dot
/// in the final slash-separated element of path;
/// it is empty if there is no dot.
pub fn ext(path: &[u8]) -> &[u8] {
    let mut i = path.len();
    while i > 0 {
        i -= 1;
        if path[i] == b'/' {
            break;
        }
        if path[i] == b'.' {
            return &path[i..];
        }
    }
    b""
}

/// UTF-8 wrapper around [`ext`].
pub fn ext_str(path: &str) -> &str {
    std::str::from_utf8(ext(path.as_bytes())).unwrap()
}

/// Base returns the last element of path.
/// Trailing slashes are removed before extracting the last element.
/// If the path is empty, Base returns ".".
/// If the path consists entirely of slashes, Base returns "/".
pub fn base(mut path: &[u8]) -> &[u8] {
    if path.is_empty() {
        return b".";
    }
    // Strip trailing slashes.
    while path.last() == Some(&b'/') {
        path = &path[..path.len() - 1];
    }
    // Find the last element
    if let Some(i) = path.iter().rposition(|&b| b == b'/') {
        path = &path[i + 1..];
    }
    // If empty now, it had only slashes.
    if path.is_empty() {
        return b"/";
    }
    path
}

/// UTF-8 wrapper around [`base`].
pub fn base_str(path: &str) -> &str {
    std::str::from_utf8(base(path.as_bytes())).unwrap()
}

/// IsAbs reports whether the path is absolute.
pub fn is_abs(path: &[u8]) -> bool {
    path.first() == Some(&b'/')
}

/// UTF-8 wrapper around [`is_abs`].
pub fn is_abs_str(path: &str) -> bool {
    is_abs(path.as_bytes())
}

/// Dir returns all but the last element of path, typically the path's directory.
/// After dropping the final element using [`split`], the path is Cleaned and trailing
/// slashes are removed.
/// If the path is empty, Dir returns ".".
/// If the path consists entirely of slashes followed by non-slash bytes, Dir
/// returns a single slash. In any other case, the returned path does not end in a
/// slash.
pub fn dir(path: &[u8]) -> Cow<'_, [u8]> {
    let (dir, _) = split(path);
    clean(dir)
}

/// UTF-8 wrapper around [`dir`].
pub fn dir_str(path: &str) -> Cow<'_, str> {
    let (dir, _) = split_str(path);
    clean_str(dir)
}
