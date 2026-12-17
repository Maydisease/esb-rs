// Copyright 2009 The Go Authors. All rights reserved.
// Copyright 2025 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Escaping from net/url/url.go and net/url/gen_encoding_table.go.

use go_std::strconv::quote;
use std::borrow::Cow;

const UPPER_HEX: &[u8; 16] = b"0123456789ABCDEF";

// Precondition: ishex(c) is true.
fn unhex(c: u8) -> u8 {
    9 * (c >> 6) + (c & 15)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Encoding {
    Path,
    PathSegment,
    Host,
    Zone,
    UserPassword,
    QueryComponent,
    Fragment,
}
use Encoding::*;

// Return true if the specified character should be escaped when
// appearing in a URL string, according to RFC 3986.
//
// Please be informed that for now shouldEscape does not check all
// reserved characters correctly. See golang.org/issue/5684.
const fn needs_escape(c: u8, mode: Encoding) -> bool {
    // §2.3 Unreserved characters (alphanum)
    if c.is_ascii_alphanumeric() {
        return false;
    }
    if matches!(mode, Host | Zone) {
        // §3.2.2 Host allows sub-delims as part of reg-name.
        // We add : because we include :port as part of host.
        // We add [ ] because we include [ipv6]:port as part of host.
        // We add < > because they're the only characters left that
        // we could possibly allow, and Parse will reject them if we
        // escape them (because hosts can't use %-encoding for ASCII bytes).
        if matches!(
            c,
            b'!' | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
                | b':'
                | b'['
                | b']'
                | b'<'
                | b'>'
                | b'"'
        ) {
            return false;
        }
    }

    match c {
        b'-' | b'_' | b'.' | b'~' => false, // §2.3 Unreserved characters (mark)
        b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' => match mode {
            // §2.2 Different sections of the URL allow a few of
            // the reserved characters to appear unescaped.
            // §3.3 The RFC allows : @ & = + $ but saves / ; , for assigning
            // meaning to individual path segments. This package only
            // manipulates the path as a whole, so we allow those last
            // three as well. That leaves only ? to escape.
            Path => c == b'?',
            PathSegment => matches!(c, b'/' | b';' | b',' | b'?'),
            // §3.2.1 The RFC allows ';', ':', '&', '=', '+', '$', and ',' in
            // userinfo, so we must escape only '@', '/', and '?'.
            // The parsing of userinfo treats ':' as special so we must escape that too.
            UserPassword => matches!(c, b'@' | b'/' | b'?' | b':'),
            // §3.4 The RFC reserves (so we must escape) everything.
            QueryComponent | Host | Zone => true,
            // §4.1 The RFC text is silent but the grammar allows everything.
            Fragment => false,
        },
        // RFC 3986 §2.2 allows not escaping sub-delims. A subset of sub-delims are
        // included in reserved from RFC 2396 §2.2. The remaining sub-delims do not
        // need to be escaped. To minimize potential breakage, we apply two restrictions:
        // (1) we always escape sub-delims outside of the fragment, and (2) we always
        // escape single quote to avoid breaking callers that had previously assumed that
        // single quotes would be escaped. See issue #19917.
        b'!' | b'(' | b')' | b'*' if matches!(mode, Fragment) => false,
        _ => true, // Everything else must be escaped.
    }
}

// Note: Build Go's encoding_table.go at compile time instead of checking in a generator.
const TABLE: [u8; 256] = {
    let modes = [Path, PathSegment, Host, Zone, UserPassword, QueryComponent, Fragment];
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut j = 0;
        while j < modes.len() {
            if !needs_escape(i as u8, modes[j]) {
                table[i] |= 1 << j;
            }
            j += 1;
        }
        i += 1;
    }
    table
};

pub(super) fn should_escape(c: u8, mode: Encoding) -> bool {
    (TABLE[c as usize] & (1 << mode as u8)) == 0
}

/// QueryUnescape does the inverse transformation of QueryEscape,
/// converting each 3-byte encoded substring of the form "%AB" into the
/// hex-decoded byte 0xAB. It returns an error if any % is not followed
/// by two hexadecimal digits.
pub fn query_unescape(s: impl AsRef<[u8]>) -> Result<Vec<u8>, String> {
    unescape(s.as_ref(), QueryComponent).map(Cow::into_owned)
}

/// PathUnescape does the inverse transformation of PathEscape,
/// converting each 3-byte encoded substring of the form "%AB" into the
/// hex-decoded byte 0xAB. It returns an error if any % is not followed
/// by two hexadecimal digits.
///
/// PathUnescape is identical to QueryUnescape except that it does not
/// unescape '+' to ' ' (space).
pub fn path_unescape(s: impl AsRef<[u8]>) -> Result<Vec<u8>, String> {
    unescape(s.as_ref(), PathSegment).map(Cow::into_owned)
}

// unescape unescapes a string; the mode specifies
// which section of the URL string is being unescaped.
pub(super) fn unescape(s: &[u8], mode: Encoding) -> Result<Cow<'_, [u8]>, String> {
    // Count %, check that they're well-formed.
    let mut n = 0;
    let mut has_plus = false;
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'%' => {
                n += 1;
                let seq = &s[i..s.len().min(i + 3)];
                let invalid = || format!("invalid URL escape {}", quote(seq));
                if seq.len() < 3 || !seq[1].is_ascii_hexdigit() || !seq[2].is_ascii_hexdigit() {
                    return Err(invalid());
                }
                // Per https://tools.ietf.org/html/rfc3986#page-21
                // in the host component %-encoding can only be used
                // for non-ASCII bytes.
                // But https://tools.ietf.org/html/rfc6874#section-2
                // introduces %25 being allowed to escape a percent sign
                // in IPv6 scoped-address literals. Yay.
                if mode == Host && unhex(seq[1]) < 8 && seq != b"%25" {
                    return Err(invalid());
                }
                if mode == Zone {
                    // RFC 6874 says basically "anything goes" for zone identifiers
                    // and that even non-ASCII can be redundantly escaped,
                    // but it seems prudent to restrict %-escaped bytes here to those
                    // that are valid host name bytes in their unescaped form.
                    // That is, you can use escaping in the zone identifier but not
                    // to introduce bytes you couldn't just write directly.
                    // But Windows puts spaces here! Yay.
                    let v = (unhex(seq[1]) << 4) | unhex(seq[2]);
                    if seq != b"%25" && v != b' ' && should_escape(v, Host) {
                        return Err(invalid());
                    }
                }
                i += 3;
                continue;
            }
            b'+' => has_plus = mode == QueryComponent,
            c if matches!(mode, Host | Zone) && c.is_ascii() && should_escape(c, mode) => {
                return Err(format!("invalid character {} in host name", quote(&s[i..i + 1])));
            }
            _ => {}
        }
        i += 1;
    }
    if n == 0 && !has_plus {
        return Ok(Cow::Borrowed(s));
    }
    let mut t = Vec::with_capacity(s.len() - 2 * n);
    i = 0;
    while i < s.len() {
        match s[i] {
            b'%' => {
                // In the loop above, we established that unhex's precondition is
                // fulfilled for both s[i+1] and s[i+2].
                t.push((unhex(s[i + 1]) << 4) | unhex(s[i + 2]));
                i += 2;
            }
            b'+' if mode == QueryComponent => t.push(b' '),
            c => t.push(c),
        }
        i += 1;
    }
    Ok(Cow::Owned(t))
}

/// QueryEscape escapes the string so it can be safely placed inside a URL query.
pub fn query_escape(s: impl AsRef<[u8]>) -> String {
    String::from_utf8(escape(s.as_ref(), QueryComponent).into_owned()).expect("escaped bytes are ASCII")
}

/// PathEscape escapes the string so it can be safely placed inside a URL path segment,
/// replacing special characters (including /) with %XX sequences as needed.
pub fn path_escape(s: impl AsRef<[u8]>) -> String {
    String::from_utf8(escape(s.as_ref(), PathSegment).into_owned()).expect("escaped bytes are ASCII")
}

pub(super) fn escape(s: &[u8], mode: Encoding) -> Cow<'_, [u8]> {
    let mut space_count = 0;
    let mut hex_count = 0;
    for &c in s {
        if should_escape(c, mode) {
            if c == b' ' && mode == QueryComponent {
                space_count += 1;
            } else {
                hex_count += 1;
            }
        }
    }
    if space_count == 0 && hex_count == 0 {
        return Cow::Borrowed(s);
    }
    let mut t = Vec::with_capacity(s.len() + 2 * hex_count);
    for &c in s {
        if c == b' ' && mode == QueryComponent {
            t.push(b'+');
        } else if should_escape(c, mode) {
            t.extend_from_slice(&[b'%', UPPER_HEX[(c >> 4) as usize], UPPER_HEX[(c & 15) as usize]]);
        } else {
            t.push(c);
        }
    }
    Cow::Owned(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_escape() {
        for mode in [Path, UserPassword, QueryComponent, Fragment, Host, Zone, PathSegment] {
            for &c in b"azAZ09-._~" {
                assert!(!should_escape(c, mode));
            }
        }
        // User information (§3.2.1)
        for &c in b":/?@" {
            assert!(should_escape(c, UserPassword));
        }
        for &c in b"$&+,;=" {
            assert!(!should_escape(c, UserPassword));
        }
        // Host (IP address, IPv6 address, registered name, port suffix; §3.2.2)
        for &c in b"!$&'()*+,;=:[]09Az_-." {
            assert!(!should_escape(c, Host));
        }
    }
}
