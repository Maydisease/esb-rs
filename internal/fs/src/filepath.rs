//! Port of esbuild's "internal/fs/filepath.go".
//!
//! Code in this file has been forked from the "filepath" module in the Go
//! source code. The Go version exists to work around bugs with the
//! WebAssembly build target (https://github.com/golang/go/issues/43768) by
//! compiling support for both Unix and Windows paths into all executables
//! and switching between them at run-time. That's kept here because it means
//! both kinds of paths behave the same way on every platform, and because
//! the generated output depends on exactly how Go manipulates paths.

// ////////////////////////////////////////////////////////////////////////////
//
// Copyright (c) 2009 The Go Authors. All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are
// met:
//
//    * Redistributions of source code must retain the above copyright
// notice, this list of conditions and the following disclaimer.
//    * Redistributions in binary form must reproduce the above
// copyright notice, this list of conditions and the following disclaimer
// in the documentation and/or other materials provided with the
// distribution.
//    * Neither the name of Google Inc. nor the names of its
// contributors may be used to endorse or promote products derived from
// this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
// "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
// LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
// A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
// OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
// SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
// LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
// DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
// THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.

use go_std::strings::equal_fold;
use go_std::utf8::to_string_like_go;

use crate::error::{Errno, Error};
use crate::{os_bytes, os_path};

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct GoFilepath {
    pub cwd: Vec<u8>,
    pub is_windows: bool,
    pub path_separator: u8,
}

fn is_slash(c: u8) -> bool {
    c == b'\\' || c == b'/'
}

// RESERVED_NAMES lists reserved Windows names. Search for PRN in
// https://docs.microsoft.com/en-us/windows/desktop/fileio/naming-a-file
// for details.
const RESERVED_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

// is_reserved_name returns true, if path is Windows reserved name.
// See RESERVED_NAMES for the full list.
fn is_reserved_name(path: &[u8]) -> bool {
    if path.is_empty() {
        return false;
    }
    let path = to_string_like_go(path);
    RESERVED_NAMES.iter().any(|reserved| equal_fold(&path, reserved))
}

// A lazybuf is a lazily constructed path buffer.
// It supports append, reading previously appended bytes,
// and retrieving the final string. It does not allocate a buffer
// to hold the output until that output diverges from s.
struct Lazybuf<'a> {
    path: &'a [u8],
    vol_and_path: &'a [u8],
    buf: Option<Vec<u8>>,
    w: usize,
    vol_len: usize,
}

impl Lazybuf<'_> {
    fn index(&self, i: usize) -> u8 {
        match &self.buf {
            Some(buf) => buf[i],
            None => self.path[i],
        }
    }

    fn append(&mut self, c: u8) {
        if self.buf.is_none() {
            if self.w < self.path.len() && self.path[self.w] == c {
                self.w += 1;
                return;
            }
            let mut buf = vec![0u8; self.path.len()];
            buf[..self.w].copy_from_slice(&self.path[..self.w]);
            self.buf = Some(buf);
        }
        self.buf.as_mut().unwrap()[self.w] = c;
        self.w += 1;
    }

    fn string(&self) -> Vec<u8> {
        match &self.buf {
            None => self.vol_and_path[..self.vol_len + self.w].to_vec(),
            Some(buf) => {
                let mut result = self.vol_and_path[..self.vol_len].to_vec();
                result.extend_from_slice(&buf[..self.w]);
                result
            }
        }
    }
}

impl GoFilepath {
    // is_abs reports whether the path is absolute.
    pub fn is_abs(&self, path: &[u8]) -> bool {
        if !self.is_windows {
            return path.starts_with(b"/");
        }
        if is_reserved_name(path) {
            return true;
        }
        let l = self.volume_name_len(path);
        if l == 0 {
            return false;
        }
        let path = &path[l..];
        if path.is_empty() {
            return false;
        }
        is_slash(path[0])
    }

    // abs returns an absolute representation of path.
    // If the path is not absolute it will be joined with the current
    // working directory to turn it into an absolute path. The absolute
    // path name for a given file is not guaranteed to be unique.
    // abs calls clean on the result.
    pub fn abs(&self, path: &[u8]) -> Vec<u8> {
        if self.is_abs(path) {
            return self.clean(path);
        }
        self.join(&[&self.cwd, path])
    }

    // is_path_separator reports whether c is a directory separator character.
    pub fn is_path_separator(&self, c: u8) -> bool {
        c == b'/' || (self.is_windows && c == b'\\')
    }

    // volume_name_len returns length of the leading volume name on Windows.
    // It returns 0 elsewhere.
    pub fn volume_name_len(&self, path: &[u8]) -> usize {
        if !self.is_windows {
            return 0;
        }
        if path.len() < 2 {
            return 0;
        }
        // with drive letter
        let c = path[0];
        if path[1] == b':' && c.is_ascii_alphabetic() {
            return 2;
        }
        // is it UNC? https://msdn.microsoft.com/en-us/library/windows/desktop/aa365247(v=vs.85).aspx
        let l = path.len();
        if l >= 5 && is_slash(path[0]) && is_slash(path[1]) && !is_slash(path[2]) && path[2] != b'.' {
            // first, leading `\\` and next shouldn't be `\`. its server name.
            let mut n = 3;
            while n < l - 1 {
                // second, next '\' shouldn't be repeated.
                if is_slash(path[n]) {
                    n += 1;
                    // third, following something characters. its share name.
                    if !is_slash(path[n]) {
                        if path[n] == b'.' {
                            break;
                        }
                        while n < l {
                            if is_slash(path[n]) {
                                break;
                            }
                            n += 1;
                        }
                        return n;
                    }
                    break;
                }
                n += 1;
            }
        }
        0
    }

    // eval_symlinks returns the path name after the evaluation of any symbolic
    // links.
    // If path is relative the result will be relative to the current directory,
    // unless one of the components is an absolute symbolic link.
    // eval_symlinks calls clean on the result.
    pub fn eval_symlinks(&self, path: &[u8]) -> Result<Vec<u8>, Error> {
        let mut path = path.to_vec();
        let mut vol_len = self.volume_name_len(&path);

        if vol_len < path.len() && self.is_path_separator(path[vol_len]) {
            vol_len += 1;
        }
        let mut vol = path[..vol_len].to_vec();
        let mut dest = vol.clone();
        let mut links_walked = 0;
        let mut start = vol_len;
        let mut end = vol_len;
        while start < path.len() {
            while start < path.len() && self.is_path_separator(path[start]) {
                start += 1;
            }
            end = start;
            while end < path.len() && !self.is_path_separator(path[end]) {
                end += 1;
            }

            // On Windows, "." can be a symlink.
            // We look it up, and use the value if it is absolute.
            // If not, we just return ".".
            let is_windows_dot = self.is_windows && &path[self.volume_name_len(&path)..] == b".";

            // The next path component is in path[start..end].
            if end == start {
                // No more path components.
                break;
            } else if &path[start..end] == b"." && !is_windows_dot {
                // Ignore path component ".".
                start = end;
                continue;
            } else if &path[start..end] == b".." {
                // Back up to previous component if possible.
                // Note that vol_len includes any leading slash.

                // Set r to the index of the last slash in dest,
                // after the volume.
                let mut r = dest.len() as isize - 1;
                while r >= vol_len as isize {
                    if self.is_path_separator(dest[r as usize]) {
                        break;
                    }
                    r -= 1;
                }
                if r < vol_len as isize || &dest[(r + 1) as usize..] == b".." {
                    // Either path has no slashes
                    // (it's empty or just "C:")
                    // or it ends in a ".." we had to keep.
                    // Either way, keep this "..".
                    if dest.len() > vol_len {
                        dest.push(self.path_separator);
                    }
                    dest.extend_from_slice(b"..");
                } else {
                    // Discard everything since the last slash.
                    dest.truncate(r as usize);
                }
                start = end;
                continue;
            }

            // Ordinary path component. Add it to result.

            if dest.len() > self.volume_name_len(&dest) && !self.is_path_separator(dest[dest.len() - 1]) {
                dest.push(self.path_separator);
            }

            dest.extend_from_slice(&path[start..end]);

            // Resolve symlink.

            let fi =
                std::fs::symlink_metadata(os_path(&dest)).map_err(|err| Error::path_error("lstat", &dest, &err))?;

            if !fi.file_type().is_symlink() {
                if !fi.file_type().is_dir() && end < path.len() {
                    return Err(Error::Errno(Errno::ENOTDIR));
                }
                start = end;
                continue;
            }

            // Found symlink.

            links_walked += 1;
            if links_walked > 255 {
                return Err(Error::Other(b"EvalSymlinks: too many links".to_vec()));
            }

            let link = std::fs::read_link(os_path(&dest)).map_err(|err| Error::path_error("readlink", &dest, &err))?;
            let link = os_bytes(link.into_os_string());

            if is_windows_dot && !self.is_abs(&link) {
                // On Windows, if "." is a relative symlink,
                // just return ".".
                break;
            }

            path = [link.as_slice(), &path[end..]].concat();

            let mut v = self.volume_name_len(&link);
            if v > 0 {
                // Symlink to drive name is an absolute path.
                if v < link.len() && self.is_path_separator(link[v]) {
                    v += 1;
                }
                vol = link[..v].to_vec();
                dest = vol.clone();
                end = vol.len();
            } else if !link.is_empty() && self.is_path_separator(link[0]) {
                // Symlink to absolute path.
                dest = link[..1].to_vec();
                end = 1;
            } else {
                // Symlink to relative path; replace last
                // path component in dest.
                let mut r = dest.len() as isize - 1;
                while r >= vol_len as isize {
                    if self.is_path_separator(dest[r as usize]) {
                        break;
                    }
                    r -= 1;
                }
                if r < vol_len as isize {
                    dest = vol.clone();
                } else {
                    dest.truncate(r as usize);
                }
                end = 0;
            }
            start = end;
        }
        let _ = end;
        Ok(self.clean(&dest))
    }

    // from_slash returns the result of replacing each slash ('/') character
    // in path with a separator character. Multiple slashes are replaced
    // by multiple separators.
    pub fn from_slash(&self, mut path: Vec<u8>) -> Vec<u8> {
        if !self.is_windows {
            return path;
        }
        for byte in &mut path {
            if *byte == b'/' {
                *byte = b'\\';
            }
        }
        path
    }

    // clean returns the shortest path name equivalent to path
    // by purely lexical processing. It applies the following rules
    // iteratively until no further processing can be done:
    //
    //  1. Replace multiple Separator elements with a single one.
    //  2. Eliminate each . path name element (the current directory).
    //  3. Eliminate each inner .. path name element (the parent directory)
    //     along with the non-.. element that precedes it.
    //  4. Eliminate .. elements that begin a rooted path:
    //     that is, replace "/.." by "/" at the beginning of a path,
    //     assuming Separator is '/'.
    //
    // The returned path ends in a slash only if it represents a root directory,
    // such as "/" on Unix or `C:\` on Windows.
    //
    // Finally, any occurrences of slash are replaced by Separator.
    //
    // If the result of this process is an empty string, clean
    // returns the string ".".
    //
    // See also Rob Pike, "Lexical File Names in Plan 9 or
    // Getting Dot-Dot Right,"
    // https://9p.io/sys/doc/lexnames.html
    pub fn clean(&self, path: &[u8]) -> Vec<u8> {
        let original_path = path;
        let vol_len = self.volume_name_len(path);
        let path = &path[vol_len..];
        if path.is_empty() {
            if vol_len > 1 && original_path[1] != b':' {
                // should be UNC
                return self.from_slash(original_path.to_vec());
            }
            return [original_path, b"."].concat();
        }
        let rooted = self.is_path_separator(path[0]);

        // Invariants:
        //	reading from path; r is index of next byte to process.
        //	writing to buf; w is index of next byte to write.
        //	dotdot is index in buf where .. must stop, either because
        //		it is the leading slash or it is a leading ../../.. prefix.
        let n = path.len();
        let mut out = Lazybuf { path, vol_and_path: original_path, buf: None, w: 0, vol_len };
        let (mut r, mut dotdot) = (0, 0);
        if rooted {
            out.append(self.path_separator);
            (r, dotdot) = (1, 1);
        }

        while r < n {
            if self.is_path_separator(path[r]) {
                // empty path element
                r += 1;
            } else if path[r] == b'.' && (r + 1 == n || self.is_path_separator(path[r + 1])) {
                // . element
                r += 1;
            } else if path[r] == b'.' && path[r + 1] == b'.' && (r + 2 == n || self.is_path_separator(path[r + 2])) {
                // .. element: remove to last separator
                r += 2;
                if out.w > dotdot {
                    // can backtrack
                    out.w -= 1;
                    while out.w > dotdot && !self.is_path_separator(out.index(out.w)) {
                        out.w -= 1;
                    }
                } else if !rooted {
                    // cannot backtrack, but not rooted, so append .. element.
                    if out.w > 0 {
                        out.append(self.path_separator);
                    }
                    out.append(b'.');
                    out.append(b'.');
                    dotdot = out.w;
                }
            } else {
                // real path element.
                // add slash if needed
                if rooted && out.w != 1 || !rooted && out.w != 0 {
                    out.append(self.path_separator);
                }
                // copy element
                while r < n && !self.is_path_separator(path[r]) {
                    out.append(path[r]);
                    r += 1;
                }
            }
        }

        // Turn empty string into "."
        if out.w == 0 {
            out.append(b'.');
        }

        self.from_slash(out.string())
    }

    // volume_name returns leading volume name.
    // Given "C:\foo\bar" it returns "C:" on Windows.
    // Given "\\host\share\foo" it returns "\\host\share".
    // On other platforms it returns "".
    pub fn volume_name<'a>(&self, path: &'a [u8]) -> &'a [u8] {
        &path[..self.volume_name_len(path)]
    }

    // base returns the last element of path.
    // Trailing path separators are removed before extracting the last element.
    // If the path is empty, base returns ".".
    // If the path consists entirely of separators, base returns a single separator.
    pub fn base(&self, path: &[u8]) -> Vec<u8> {
        let mut path = path;
        if path.is_empty() {
            return b".".to_vec();
        }
        // Strip trailing slashes.
        while !path.is_empty() && self.is_path_separator(path[path.len() - 1]) {
            path = &path[..path.len() - 1];
        }
        // Throw away volume name
        path = &path[self.volume_name(path).len()..];
        // Find the last element
        let mut i = path.len() as isize - 1;
        while i >= 0 && !self.is_path_separator(path[i as usize]) {
            i -= 1;
        }
        if i >= 0 {
            path = &path[(i + 1) as usize..];
        }
        // If empty now, it had only slashes.
        if path.is_empty() {
            return vec![self.path_separator];
        }
        path.to_vec()
    }

    // dir returns all but the last element of path, typically the path's directory.
    // After dropping the final element, dir calls clean on the path and trailing
    // slashes are removed.
    // If the path is empty, dir returns ".".
    // If the path consists entirely of separators, dir returns a single separator.
    // The returned path does not end in a separator unless it is the root directory.
    pub fn dir(&self, path: &[u8]) -> Vec<u8> {
        let vol = self.volume_name(path);
        let mut i = path.len() as isize - 1;
        while i >= vol.len() as isize && !self.is_path_separator(path[i as usize]) {
            i -= 1;
        }
        let dir = self.clean(&path[vol.len()..(i + 1) as usize]);
        if dir == b"." && vol.len() > 2 {
            // must be UNC
            return vol.to_vec();
        }
        [vol, &dir].concat()
    }

    // ext returns the file name extension used by path.
    // The extension is the suffix beginning at the final dot
    // in the final element of path; it is empty if there is
    // no dot.
    pub fn ext<'a>(&self, path: &'a [u8]) -> &'a [u8] {
        let mut i = path.len();
        while i > 0 && !self.is_path_separator(path[i - 1]) {
            i -= 1;
            if path[i] == b'.' {
                return &path[i..];
            }
        }
        b""
    }

    // join joins any number of path elements into a single path,
    // separating them with an OS specific Separator. Empty elements
    // are ignored. The result is Cleaned. However, if the argument
    // list is empty or all its elements are empty, join returns
    // an empty string.
    // On Windows, the result will only be a UNC path if the first
    // non-empty element is a UNC path.
    pub fn join(&self, elem: &[&[u8]]) -> Vec<u8> {
        for (i, e) in elem.iter().enumerate() {
            if !e.is_empty() {
                if self.is_windows {
                    return self.join_non_empty(&elem[i..]);
                }
                return self.clean(&elem[i..].join(&self.path_separator));
            }
        }
        Vec::new()
    }

    // join_non_empty is like join, but it assumes that the first element is non-empty.
    fn join_non_empty(&self, elem: &[&[u8]]) -> Vec<u8> {
        if elem[0].len() == 2 && elem[0][1] == b':' {
            // First element is drive letter without terminating slash.
            // Keep path relative to current directory on that drive.
            // Skip empty elements.
            let mut i = 1;
            while i < elem.len() {
                if !elem[i].is_empty() {
                    break;
                }
                i += 1;
            }
            return self.clean(&[elem[0], &elem[i..].join(&self.path_separator)].concat());
        }
        // The following logic prevents Join from inadvertently creating a
        // UNC path on Windows. Unless the first element is a UNC path, Join
        // shouldn't create a UNC path. See golang.org/issue/9167.
        let p = self.clean(&elem.join(&self.path_separator));
        if !self.is_unc(&p) {
            return p;
        }
        // p == UNC only allowed when the first element is a UNC path.
        let mut head = self.clean(elem[0]);
        if self.is_unc(&head) {
            return p;
        }
        // head + tail == UNC, but joining two non-UNC paths should not result
        // in a UNC path. Undo creation of UNC path.
        let tail = self.clean(&elem[1..].join(&self.path_separator));
        if head[head.len() - 1] != self.path_separator {
            head.push(self.path_separator);
        }
        head.extend_from_slice(&tail);
        head
    }

    // is_unc reports whether path is a UNC path.
    fn is_unc(&self, path: &[u8]) -> bool {
        self.volume_name_len(path) > 2
    }

    // rel returns a relative path that is lexically equivalent to targpath when
    // joined to basepath with an intervening separator. That is,
    // Join(basepath, Rel(basepath, targpath)) is equivalent to targpath itself.
    // On success, the returned path will always be relative to basepath,
    // even if basepath and targpath share no elements.
    // An error is returned if targpath can't be made relative to basepath or if
    // knowing the current working directory would be necessary to compute it.
    // rel calls clean on the result.
    pub fn rel(&self, basepath: &[u8], targpath: &[u8]) -> Result<Vec<u8>, Error> {
        let base_vol = self.volume_name(basepath);
        let targ_vol = self.volume_name(targpath);
        let base = self.clean(basepath);
        let targ = self.clean(targpath);
        if self.same_word(&targ, &base) {
            return Ok(b".".to_vec());
        }
        let mut base = &base[base_vol.len()..];
        let targ = &targ[targ_vol.len()..];
        if base == b"." {
            base = b"";
        }
        let cannot_make_relative =
            || Error::Other([b"Rel: can't make ".as_slice(), targpath, b" relative to ", basepath].concat());
        // Can't use IsAbs - `\a` and `a` are both relative in Windows.
        let base_slashed = !base.is_empty() && base[0] == self.path_separator;
        let targ_slashed = !targ.is_empty() && targ[0] == self.path_separator;
        if base_slashed != targ_slashed || !self.same_word(base_vol, targ_vol) {
            return Err(cannot_make_relative());
        }
        // Position base[b0..bi] and targ[t0..ti] at the first differing elements.
        let bl = base.len();
        let tl = targ.len();
        let (mut b0, mut bi, mut t0, mut ti) = (0, 0, 0, 0);
        loop {
            while bi < bl && base[bi] != self.path_separator {
                bi += 1;
            }
            while ti < tl && targ[ti] != self.path_separator {
                ti += 1;
            }
            if !self.same_word(&targ[t0..ti], &base[b0..bi]) {
                break;
            }
            if bi < bl {
                bi += 1;
            }
            if ti < tl {
                ti += 1;
            }
            b0 = bi;
            t0 = ti;
        }
        if &base[b0..bi] == b".." {
            return Err(cannot_make_relative());
        }
        if b0 != bl {
            // Base elements left. Must go up before going down.
            let seps = base[b0..bl].iter().filter(|&&c| c == self.path_separator).count();
            let mut buf = b"..".to_vec();
            for _ in 0..seps {
                buf.push(self.path_separator);
                buf.extend_from_slice(b"..");
            }
            if t0 != tl {
                buf.push(self.path_separator);
                buf.extend_from_slice(&targ[t0..]);
            }
            return Ok(buf);
        }
        Ok(targ[t0..].to_vec())
    }

    fn same_word(&self, a: &[u8], b: &[u8]) -> bool {
        if !self.is_windows {
            return a == b;
        }
        equal_fold(&to_string_like_go(a), &to_string_like_go(b))
    }
}
