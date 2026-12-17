// Copyright 2009 The Go Authors. All rights reserved.
// Copyright 2025 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Note: This checkout's go_url crate is empty. Keep just the net/url
//! operations used by ParseSourceMap here, private to the parser. They
//! correspond to Parse, ResolveReference (file base only) and String in
//! net/url/url.go, and shouldEscape in net/url/gen_encoding_table.go.
//! Parse errors are ignored by the caller, so only success/failure matters.

use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq)]
enum Component {
    Path,
    Fragment,
    User,
    Host,
    Zone,
}
use Component::*;

fn allowed(c: u8, mode: Component) -> bool {
    c.is_ascii_alphanumeric()
        || b"-_.~".contains(&c)
        || match mode {
            Path => b"$&+,/:;=@".contains(&c),
            Fragment => b"$&+,/:;=?@!()*".contains(&c),
            User => b"$&+,;=".contains(&c),
            Host | Zone => b"!$&'()*+,;=:[]<>\"".contains(&c),
        }
}

fn escape(s: &[u8], mode: Component) -> Vec<u8> {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let mut result = Vec::with_capacity(s.len());
    for &c in s {
        if allowed(c, mode) {
            result.push(c);
        } else {
            result.extend([b'%', HEX[(c >> 4) as usize], HEX[(c & 15) as usize]]);
        }
    }
    result
}

fn unescape(mut s: &[u8], mode: Component) -> Option<Vec<u8>> {
    let mut result = Vec::with_capacity(s.len());
    while let Some((&c, rest)) = s.split_first() {
        s = rest;
        if c == b'%' {
            let hi = (*s.first()? as char).to_digit(16)?;
            let lo = (*s.get(1)? as char).to_digit(16)?;
            let byte = ((hi << 4) | lo) as u8;
            // In the host component %-encoding can only be used for non-ASCII
            // bytes. RFC 6874 also allows %25 in IPv6 scoped-address literals.
            if (mode == Host && byte.is_ascii() && byte != b'%')
                || (mode == Zone && !matches!(byte, b'%' | b' ') && !allowed(byte, Host))
            {
                return None;
            }
            result.push(byte);
            s = &s[2..];
        } else if matches!(mode, Host | Zone) && c.is_ascii() && !allowed(c, mode) {
            return None;
        } else {
            result.push(c);
        }
    }
    Some(result)
}

// RawPath and RawFragment are kept when they are valid encodings. Otherwise
// Go escapes the decoded bytes again, including any previously escaped '/'.
fn escaped(s: &[u8], mode: Component) -> Option<Cow<'_, [u8]>> {
    let decoded = unescape(s, mode)?;
    if mode == Path && decoded == b"*" && s == b"%2A" {
        return Some(Cow::Borrowed(b"*"));
    }
    if s.iter().all(|&c| allowed(c, mode) || b"!'()*[]%".contains(&c)) {
        Some(Cow::Borrowed(s))
    } else {
        Some(Cow::Owned(escape(&decoded, mode)))
    }
}

// FileURLFromFilePath in internal/helpers/path.go. Only EscapedPath is
// needed because the base always has the scheme "file" and no authority.
pub(super) fn file_url_from_file_path(path: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(path.len() + 1);
    if !matches!(path.first(), Some(b'/' | b'\\')) {
        out.push(b'/');
    }
    out.extend(path.iter().map(|&c| if c == b'\\' { b'/' } else { c }));
    escape(&out, Path)
}

fn resolve_path(base: &[u8], reference: &[u8]) -> Vec<u8> {
    let full = if reference.is_empty() {
        Cow::Borrowed(base)
    } else if reference.starts_with(b"/") {
        Cow::Borrowed(reference)
    } else {
        let dir = base.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
        Cow::Owned([&base[..dir], reference].concat())
    };
    if full.is_empty() {
        return Vec::new();
    }

    // We want to return a leading '/', so write it now.
    let mut dst = vec![b'/'];
    let mut first = true;
    for elem in full.split(|&c| c == b'/') {
        match elem {
            b"." => first = false,
            b".." => {
                // Ignore the leading '/' we already wrote.
                if let Some(i) = dst[1..].iter().rposition(|&c| c == b'/') {
                    dst.truncate(i + 1);
                } else {
                    dst.truncate(1);
                    first = true;
                }
            }
            _ => {
                if !first {
                    dst.push(b'/');
                }
                dst.extend(elem);
                first = false;
            }
        }
    }
    if matches!(full.rsplit(|&c| c == b'/').next(), Some(b"." | b"..")) {
        dst.push(b'/');
    }
    // We wrote an initial '/', but we don't want two.
    if dst.starts_with(b"//") {
        dst.remove(0);
    }
    dst
}

fn check_port(port: &[u8]) -> Option<()> {
    (port.is_empty() || (port[0] == b':' && port[1..].iter().all(u8::is_ascii_digit))).then_some(())
}

fn authority(s: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let host = if let Some(at) = s.iter().rposition(|&c| c == b'@') {
        let user = &s[..at];
        if !user.iter().all(|&c| c.is_ascii_alphanumeric() || b"-._:~!$&'()*+,;=%@".contains(&c)) {
            return None;
        }
        let mut parts = user.splitn(2, |&c| c == b':');
        out.extend(escape(&unescape(parts.next()?, User)?, User));
        if let Some(password) = parts.next() {
            out.push(b':');
            out.extend(escape(&unescape(password, User)?, User));
        }
        out.push(b'@');
        &s[at + 1..]
    } else {
        s
    };
    if let Some(open) = host.iter().rposition(|&c| c == b'[') {
        if open != 0 {
            return None;
        }
        let close = host.iter().rposition(|&c| c == b']')?;
        check_port(&host[close + 1..])?;
        let name = &host[1..close];
        // RFC 6874 defines that %25 introduces the zone identifier.
        let address = if let Some(i) = name.windows(3).position(|p| p == b"%25") {
            let zone = unescape(&name[i..], Zone)?;
            if zone.len() == 1 {
                return None;
            }
            &name[..i]
        } else {
            name
        };
        // Only a host identified by a valid IPv6 address can be enclosed
        // by square brackets. This excludes IPv4 but not IPv4-mapped IPv6.
        std::str::from_utf8(address).ok()?.parse::<std::net::Ipv6Addr>().ok()?;
        out.extend(escape(&unescape(host, Zone)?, Host));
    } else {
        // The pinned module uses Go's pre-urlstrictcolons behavior.
        if let Some(i) = host.iter().rposition(|&c| c == b':') {
            check_port(&host[i..])?;
        }
        out.extend(escape(&unescape(host, Host)?, Host));
    }
    Some(out)
}

pub(super) fn resolve(raw: &[u8], base: Option<&[u8]>) -> Option<Vec<u8>> {
    // Cut off #frag. Control characters are rejected before parsing the query.
    let mut parts = raw.splitn(2, |&c| c == b'#');
    let url = parts.next()?;
    if url.iter().any(u8::is_ascii_control) {
        return None;
    }
    let fragment = parts.next().unwrap_or_default();
    let query_at = url.iter().position(|&c| c == b'?').unwrap_or(url.len());
    let (mut rest, query) = url.split_at(query_at);
    let mut out = Vec::with_capacity(raw.len());
    let mut has_scheme = false;
    if let Some(i) = rest.split(|&c| c == b'/').next()?.iter().position(|&c| c == b':') {
        let scheme = &rest[..i];
        // The first path segment of a relative URL cannot contain a colon.
        if !scheme.first()?.is_ascii_alphabetic()
            || !scheme.iter().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c))
        {
            return None;
        }
        out.extend(scheme.to_ascii_lowercase());
        out.push(b':');
        has_scheme = true;
        rest = &rest[i + 1..];
    } else if base.is_some() {
        out.extend(b"file:");
    }

    if has_scheme && !rest.starts_with(b"/") {
        // We consider rootless paths per RFC 3986 as opaque.
        out.extend(rest);
    } else {
        let mut auth = Vec::new();
        let omit_host = has_scheme && !rest.starts_with(b"//");
        if rest.starts_with(b"//") && (has_scheme || !rest.starts_with(b"///")) {
            rest = &rest[2..];
            let end = rest.iter().position(|&c| c == b'/').unwrap_or(rest.len());
            auth = authority(&rest[..end])?;
            rest = &rest[end..];
        }
        let mut path = escaped(rest, Path)?;
        if let Some(base) = base {
            path = Cow::Owned(if has_scheme || !auth.is_empty() {
                resolve_path(&path, b"")
            } else {
                resolve_path(base, &path)
            });
        }
        if !auth.is_empty() || (!out.is_empty() && !omit_host && !path.is_empty()) {
            out.extend(b"//");
            out.extend(auth);
        }
        if out.is_empty() && path.split(|&c| c == b'/').next()?.contains(&b':') {
            out.extend(b"./");
        }
        out.extend(path.as_ref());
    }
    out.extend(query);
    if !fragment.is_empty() {
        out.push(b'#');
        out.extend(escaped(fragment, Fragment)?.as_ref());
    }
    Some(out)
}
