// Copyright 2009 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Package url parses URLs and implements query escaping.
//!
//! See RFC 3986. This package generally follows RFC 3986, except where
//! it deviates for compatibility reasons.
//! RFC 6874 followed for IPv6 zone literals.

mod encoding;
pub use encoding::{path_escape, path_unescape, query_escape, query_unescape};

mod netip;

use std::borrow::Cow;
use std::fmt;

use encoding::{escape, unescape, Encoding, Encoding::*};
use go_std::strconv::quote;

/// Error reports an error and the operation and URL that caused it.
#[derive(Debug, PartialEq, Eq)]
pub struct Error {
    pub op: &'static str,
    pub url: Vec<u8>,
    pub err: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}: {}", self.op, quote(&self.url), self.err)
    }
}

impl std::error::Error for Error {}

/// A URL represents a parsed URL (technically, a URI reference).
///
/// The general form represented is:
///
/// [scheme:][//[userinfo@]host][/]path[?query][#fragment]
///
/// URLs that do not start with a slash after the scheme are interpreted as:
///
/// scheme:opaque[?query][#fragment]
///
/// The Host field contains the host and port subcomponents of the URL.
/// When the port is present, it is separated from the host with a colon.
/// When the host is an IPv6 address, it must be enclosed in square brackets:
/// "[fe80::1]:80".
///
/// Note that the Path field is stored in decoded form: /%47%6f%2f becomes /Go/.
/// A consequence is that it is impossible to tell which slashes in the Path were
/// slashes in the raw URL and which were %2f. This distinction is rarely important,
/// but when it is, the code should use the URL.EscapedPath method, which preserves
/// the original encoding of Path. The Fragment field is also stored in decoded form,
/// use URL.EscapedFragment to retrieve the original encoding.
///
/// The URL.String method uses the URL.EscapedPath method to obtain the path.
///
/// Note: Only the scheme is guaranteed to be ASCII. Other components can contain
/// arbitrary bytes, including after percent-decoding an entirely ASCII input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct URL {
    pub scheme: String,
    pub opaque: Vec<u8>,        // encoded opaque data
    pub user: Option<Userinfo>, // username and password information
    pub host: Vec<u8>,          // "host" or "host:port"
    pub path: Vec<u8>,          // path (relative paths may omit leading slash)
    pub fragment: Vec<u8>,      // fragment for references (without '#')

    /// RawQuery contains the encoded query values, without the initial '?'.
    pub raw_query: Vec<u8>,
    /// RawPath is an optional field containing an encoded path hint.
    /// In general, code should call EscapedPath instead of reading RawPath.
    pub raw_path: Vec<u8>,
    /// RawFragment is an optional field containing an encoded fragment hint.
    /// In general, code should call EscapedFragment instead of reading RawFragment.
    pub raw_fragment: Vec<u8>,
    /// ForceQuery indicates whether the original URL contained a query ('?') character.
    /// When set, the String method will include a trailing '?', even when RawQuery is empty.
    pub force_query: bool,
    /// OmitHost indicates the URL has an empty host (authority).
    /// When set, the String method will not include the host when it is empty.
    pub omit_host: bool,
}

/// User returns a Userinfo containing the provided username and no password set.
pub fn user(username: impl Into<Vec<u8>>) -> Userinfo {
    Userinfo { username: username.into(), password: None }
}

/// UserPassword returns a Userinfo containing the provided username and password.
///
/// This functionality should only be used with legacy web sites.
/// RFC 2396 warns that interpreting Userinfo this way
/// “is NOT RECOMMENDED, because the passing of authentication
/// information in clear text (such as URI) has proven to be a
/// security risk in almost every case where it has been used.”
pub fn user_password(username: impl Into<Vec<u8>>, password: impl Into<Vec<u8>>) -> Userinfo {
    Userinfo { username: username.into(), password: Some(password.into()) }
}

/// The Userinfo type is an immutable encapsulation of username and
/// password details for a URL. An existing Userinfo value is guaranteed
/// to have a username set (potentially empty, as allowed by RFC 2396),
/// and optionally a password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Userinfo {
    username: Vec<u8>,
    password: Option<Vec<u8>>,
}

impl Userinfo {
    pub fn username(&self) -> &[u8] {
        &self.username
    }

    pub fn password(&self) -> Option<&[u8]> {
        self.password.as_deref()
    }

    /// String returns the encoded userinfo information in the standard form
    /// of "username[:password]".
    pub fn string(&self) -> Vec<u8> {
        let mut s = escape(&self.username, UserPassword).into_owned();
        if let Some(password) = &self.password {
            s.push(b':');
            s.extend_from_slice(&escape(password, UserPassword));
        }
        s
    }
}

// Maybe rawURL is of the form scheme:path.
// (Scheme must be [a-zA-Z][a-zA-Z0-9+.-]*)
// If so, return scheme, path; else return "", rawURL.
fn get_scheme(raw_url: &[u8]) -> Result<(&[u8], &[u8]), String> {
    for (i, &c) in raw_url.iter().enumerate() {
        match c {
            b'a'..=b'z' | b'A'..=b'Z' => {}
            b'0'..=b'9' | b'+' | b'-' | b'.' if i > 0 => {}
            b':' if i == 0 => return Err("missing protocol scheme".into()),
            b':' => return Ok((&raw_url[..i], &raw_url[i + 1..])),
            // We have encountered an invalid character, so there is no valid scheme.
            _ => break,
        }
    }
    Ok((b"", raw_url))
}

fn cut(s: &[u8], delim: u8) -> Option<(&[u8], &[u8])> {
    let i = s.iter().position(|&c| c == delim)?;
    Some((&s[..i], &s[i + 1..]))
}

/// Parse parses a raw url into a URL structure.
///
/// The url may be relative (a path, without a host) or absolute
/// (starting with a scheme). Trying to parse a hostname and path
/// without a scheme is invalid but may not necessarily return an
/// error, due to parsing ambiguities.
pub fn parse(raw_url: impl AsRef<[u8]>) -> Result<URL, Error> {
    let raw_url = raw_url.as_ref();
    // Cut off #frag
    let (u, frag) = cut(raw_url, b'#').unwrap_or((raw_url, b""));
    let mut url = parse_inner(u, false).map_err(|err| Error { op: "parse", url: u.to_vec(), err })?;
    if !frag.is_empty() {
        url.set_fragment(frag).map_err(|err| Error { op: "parse", url: raw_url.to_vec(), err })?;
    }
    Ok(url)
}

/// ParseRequestURI parses a raw url into a URL structure. It assumes that
/// url was received in an HTTP request, so the url is interpreted
/// only as an absolute URI or an absolute path.
/// The string url is assumed not to have a #fragment suffix.
/// (Web browsers strip #fragment before sending the URL to a web server.)
pub fn parse_request_uri(raw_url: impl AsRef<[u8]>) -> Result<URL, Error> {
    let raw_url = raw_url.as_ref();
    parse_inner(raw_url, true).map_err(|err| Error { op: "parse", url: raw_url.to_vec(), err })
}

// parse parses a URL from a string in one of two contexts. If
// viaRequest is true, the URL is assumed to have arrived via an HTTP request,
// in which case only absolute URLs or path-absolute relative URLs are allowed.
// If viaRequest is false, all forms of relative URLs are allowed.
fn parse_inner(raw_url: &[u8], via_request: bool) -> Result<URL, String> {
    if raw_url.iter().any(u8::is_ascii_control) {
        return Err("net/url: invalid control character in URL".into());
    }
    if raw_url.is_empty() && via_request {
        return Err("empty url".into());
    }
    if raw_url == b"*" {
        return Ok(URL { path: b"*".to_vec(), ..Default::default() });
    }

    // Split off possible leading "http:", "mailto:", etc.
    // Cannot contain escaped characters.
    let (scheme, mut rest) = get_scheme(raw_url)?;
    let mut url =
        URL { scheme: String::from_utf8(scheme.to_ascii_lowercase()).expect("scheme is ASCII"), ..Default::default() };

    if let Some((path, query)) = cut(rest, b'?') {
        url.force_query = query.is_empty();
        url.raw_query = query.to_vec();
        rest = path;
    }

    if !rest.starts_with(b"/") {
        if !scheme.is_empty() {
            // We consider rootless paths per RFC 3986 as opaque.
            url.opaque = rest.to_vec();
            return Ok(url);
        }
        if via_request {
            return Err("invalid URI for request".into());
        }

        // Avoid confusion with malformed schemes, like cache_object:foo/bar.
        // See golang.org/issue/16822.
        //
        // RFC 3986, §3.3:
        // In addition, a URI reference (Section 4.1) may be a relative-path reference,
        // in which case the first path segment cannot contain a colon (":") character.
        if first_segment_has_colon(rest) {
            return Err("first path segment in URL cannot contain colon".into());
        }
    }

    if (!scheme.is_empty() || !via_request && !rest.starts_with(b"///")) && rest.starts_with(b"//") {
        let authority = &rest[2..];
        let i = authority.iter().position(|&c| c == b'/').unwrap_or(authority.len());
        rest = &authority[i..];
        (url.user, url.host) = parse_authority(&authority[..i])?;
    } else if !scheme.is_empty() && rest.starts_with(b"/") {
        // OmitHost is set to true when rawURL has an empty host (authority).
        // See golang.org/issue/46059.
        url.omit_host = true;
    }

    // Set Path and, optionally, RawPath.
    // RawPath is a hint of the encoding of Path. We don't want to set it if
    // the default escaping of Path is equivalent, to help make sure that people
    // don't rely on it in general.
    url.set_path(rest)?;
    Ok(url)
}

fn first_segment_has_colon(path: &[u8]) -> bool {
    path.split(|&c| c == b'/').next().unwrap().contains(&b':')
}

fn parse_authority(authority: &[u8]) -> Result<(Option<Userinfo>, Vec<u8>), String> {
    let Some(i) = authority.iter().rposition(|&c| c == b'@') else {
        return Ok((None, parse_host(authority)?));
    };
    let host = parse_host(&authority[i + 1..])?;
    let info = &authority[..i];
    if !valid_userinfo(info) {
        return Err("net/url: invalid userinfo".into());
    }
    let info = match cut(info, b':') {
        None => user(unescape(info, UserPassword)?.into_owned()),
        Some((name, password)) => {
            user_password(unescape(name, UserPassword)?.into_owned(), unescape(password, UserPassword)?.into_owned())
        }
    };
    Ok((Some(info), host))
}

// parseHost parses host as an authority without user
// information. That is, as host[:port].
fn parse_host(host: &[u8]) -> Result<Vec<u8>, String> {
    if let Some(i) = host.iter().rposition(|&c| c == b'[') {
        if i > 0 {
            return Err("invalid IP-literal".into());
        }
        // Parse an IP-Literal in RFC 3986 and RFC 6874.
        // E.g., "[fe80::1]", "[fe80::1%25en0]", "[fe80::1]:80".
        let end = host.iter().rposition(|&c| c == b']').ok_or("missing ']' in host")?;
        let port = &host[end + 1..];
        check_optional_port(port)?;
        let hostname = &host[1..end];

        // RFC 6874 defines that %25 (%-encoded percent) introduces
        // the zone identifier, and the zone identifier can use basically
        // any %-encoding it likes. That's different from the host, which
        // can only %-encode non-ASCII bytes.
        // We do impose some restrictions on the zone, to avoid stupidity
        // like newlines.
        let name = if let Some(zone) = hostname.windows(3).position(|s| s == b"%25") {
            let mut name = unescape(&hostname[..zone], Host)?.into_owned();
            name.extend_from_slice(&unescape(&hostname[zone..], Zone)?);
            Cow::Owned(name)
        } else {
            unescape(hostname, Host)?
        };

        // Per RFC 3986, only a host identified by a valid
        // IPv6 address can be enclosed by square brackets.
        // This excludes any IPv4, but notably not IPv4-mapped addresses.
        if netip::is_ipv4(&name).map_err(|err| format!("invalid host: {err}"))? {
            return Err("invalid IP-literal".into());
        }
        return Ok([b"[".as_slice(), &name, b"]", port].concat());
    }

    // PostgreSQL relies on non-RFC-3986 parsing to accept a comma-separated
    // list of hosts (with optional ports). https://go.dev/issue/75223
    // Note: esbuild's go.mod specifies Go 1.13, so Go 1.26 defaults to
    // urlstrictcolons=0 for *all* schemes. Use the last colon just as that
    // build does, without reading the Go runtime's GODEBUG environment.
    if let Some(i) = host.iter().rposition(|&c| c == b':') {
        check_optional_port(&host[i..])?;
    }
    Ok(unescape(host, Host)?.into_owned())
}

// validOptionalPort reports whether port is either an empty string
// or matches /^:\d*$/
fn check_optional_port(port: &[u8]) -> Result<(), String> {
    if port.is_empty() || port[0] == b':' && port[1..].iter().all(u8::is_ascii_digit) {
        Ok(())
    } else {
        Err(format!("invalid port {} after host", quote(port)))
    }
}

// validUserinfo reports whether s is a valid userinfo string per RFC 3986
// Section 3.2.1: userinfo = *( unreserved / pct-encoded / sub-delims / ":" )
// It doesn't validate pct-encoded. The caller does that via func unescape.
fn valid_userinfo(s: &[u8]) -> bool {
    // RFC 3986 section 3.2.1 does not allow '@' in userinfo.
    // It is a delimiter between userinfo and host.
    // However, URLs are diverse, and in some cases,
    // the userinfo may contain an '@' character,
    // for example, in "http://username:p@ssword@google.com",
    // the string "username:p@ssword" should be treated as valid userinfo.
    // https://go.dev/issue/3439, https://go.dev/issue/22655
    s.iter().all(|c| c.is_ascii_alphanumeric() || b"-._:~!$&'()*+,;=%@".contains(c))
}

impl URL {
    // setPath sets the Path and RawPath fields of the URL based on the provided
    // escaped path p. It maintains the invariant that RawPath is only specified
    // when it differs from the default encoding of the path.
    // For example:
    // - setPath("/foo/bar")   will set Path="/foo/bar" and RawPath=""
    // - setPath("/foo%2fbar") will set Path="/foo/bar" and RawPath="/foo%2fbar"
    // setPath will return an error only if the provided path contains an invalid escaping.
    fn set_path(&mut self, p: &[u8]) -> Result<(), String> {
        (self.path, self.raw_path) = decode_component(p, Path)?;
        Ok(())
    }

    // setFragment is like setPath but for Fragment/RawFragment.
    fn set_fragment(&mut self, f: &[u8]) -> Result<(), String> {
        (self.fragment, self.raw_fragment) = decode_component(f, Fragment)?;
        Ok(())
    }
}

fn decode_component(s: &[u8], mode: Encoding) -> Result<(Vec<u8>, Vec<u8>), String> {
    let decoded = unescape(s, mode)?;
    let raw = if escape(&decoded, mode) == s {
        Vec::new() // Default encoding is fine.
    } else {
        s.to_vec()
    };
    Ok((decoded.into_owned(), raw))
}

// validEncoded reports whether s is a valid encoded path or fragment,
// according to mode. It must not contain any bytes that require escaping
// during encoding.
fn valid_encoded(s: &[u8], mode: Encoding) -> bool {
    s.iter().all(|&c| match c {
        // RFC 3986, Appendix A.
        // pchar = unreserved / pct-encoded / sub-delims / ":" / "@".
        // shouldEscape is not quite compliant with the RFC,
        // so we check the sub-delims ourselves and let
        // shouldEscape handle the others.
        b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b'+' | b',' | b';' | b'=' | b':' | b'@' => true,
        b'[' | b']' => true, // ok - not specified in RFC 3986 but left alone by modern browsers
        b'%' => true,        // ok - percent encoded, will decode
        _ => !encoding::should_escape(c, mode),
    })
}

fn matches_encoding(raw: &[u8], decoded: &[u8], mode: Encoding) -> bool {
    !raw.is_empty() && valid_encoded(raw, mode) && unescape(raw, mode).is_ok_and(|s| s == decoded)
}

impl URL {
    /// EscapedPath returns the escaped form of u.Path.
    /// In general there are multiple possible escaped forms of any path.
    /// EscapedPath returns u.RawPath when it is a valid escaping of u.Path.
    /// Otherwise EscapedPath ignores u.RawPath and computes an escaped
    /// form on its own. The URL.String method uses EscapedPath to construct
    /// its result. In general, code should call EscapedPath instead of
    /// reading u.RawPath directly.
    pub fn escaped_path(&self) -> Cow<'_, [u8]> {
        if matches_encoding(&self.raw_path, &self.path, Path) {
            return Cow::Borrowed(&self.raw_path);
        }
        if self.path == b"*" {
            return Cow::Borrowed(b"*"); // don't escape (Issue 11202)
        }
        escape(&self.path, Path)
    }

    /// EscapedFragment returns the escaped form of u.Fragment.
    /// In general there are multiple possible escaped forms of any fragment.
    /// EscapedFragment returns u.RawFragment when it is a valid escaping of u.Fragment.
    /// Otherwise EscapedFragment ignores u.RawFragment and computes an escaped
    /// form on its own. The URL.String method uses EscapedFragment to construct
    /// its result. In general, code should call EscapedFragment instead of
    /// reading u.RawFragment directly.
    pub fn escaped_fragment(&self) -> Cow<'_, [u8]> {
        if matches_encoding(&self.raw_fragment, &self.fragment, Fragment) {
            return Cow::Borrowed(&self.raw_fragment);
        }
        escape(&self.fragment, Fragment)
    }

    /// String reassembles the URL into a valid URL string.
    /// The general form of the result is one of:
    ///
    /// - scheme:opaque?query#fragment
    /// - scheme://userinfo@host/path?query#fragment
    ///
    /// If u.Opaque is non-empty, String uses the first form;
    /// otherwise it uses the second form.
    /// Any non-ASCII characters in host are escaped.
    /// To obtain the path, String uses u.EscapedPath().
    ///
    /// In the second form, the following rules apply:
    /// - if u.Scheme is empty, scheme: is omitted.
    /// - if u.User is nil, userinfo@ is omitted.
    /// - if u.Host is empty, host/ is omitted.
    /// - if u.Scheme and u.Host are empty and u.User is nil,
    ///   the entire scheme://userinfo@host/ is omitted.
    /// - if u.Host is non-empty and u.Path begins with a /,
    ///   the form host/path does not add its own /.
    /// - if u.RawQuery is empty, ?query is omitted.
    /// - if u.Fragment is empty, #fragment is omitted.
    ///
    /// Note: Opaque and RawQuery pass through unchanged, so this result can
    /// contain arbitrary bytes even though the escaped components are ASCII.
    pub fn string(&self) -> Vec<u8> {
        let mut n = self.scheme.len() + self.raw_query.len() + self.raw_fragment.len() + 12;
        if !self.opaque.is_empty() {
            n += self.opaque.len();
        } else {
            n += self.path.len() + self.host.len();
            if let Some(ui) = &self.user {
                n += ui.username.len() + ui.password().unwrap_or_default().len();
            }
        }
        let mut buf = Vec::with_capacity(n);
        if !self.scheme.is_empty() {
            buf.extend_from_slice(self.scheme.as_bytes());
            buf.push(b':');
        }
        if !self.opaque.is_empty() {
            buf.extend_from_slice(&self.opaque);
        } else {
            // Omit an empty host when OmitHost is set.
            if !self.host.is_empty() || self.user.is_some() || !self.scheme.is_empty() && !self.omit_host {
                if !self.host.is_empty() || !self.path.is_empty() || self.user.is_some() {
                    buf.extend_from_slice(b"//");
                }
                if let Some(ui) = &self.user {
                    buf.extend_from_slice(&ui.string());
                    buf.push(b'@');
                }
                if !self.host.is_empty() {
                    buf.extend_from_slice(&escape(&self.host, Host));
                }
            }
            let path = self.escaped_path();
            if !path.is_empty() && path[0] != b'/' && !self.host.is_empty() {
                buf.push(b'/');
            }
            if buf.is_empty() && first_segment_has_colon(&path) {
                // RFC 3986 §4.2
                // A path segment that contains a colon character (e.g., "this:that")
                // cannot be used as the first segment of a relative-path reference, as
                // it would be mistaken for a scheme name. Such a segment must be
                // preceded by a dot-segment (e.g., "./this:that") to make a relative-
                // path reference.
                buf.extend_from_slice(b"./");
            }
            buf.extend_from_slice(&path);
        }
        if self.force_query || !self.raw_query.is_empty() {
            buf.push(b'?');
            buf.extend_from_slice(&self.raw_query);
        }
        if !self.fragment.is_empty() {
            buf.push(b'#');
            buf.extend_from_slice(&self.escaped_fragment());
        }
        buf
    }

    /// IsAbs reports whether the URL is absolute.
    /// Absolute means that it has a non-empty scheme.
    pub fn is_abs(&self) -> bool {
        !self.scheme.is_empty()
    }
}

// resolvePath applies special path segments from refs and applies
// them to base, per RFC 3986.
fn resolve_path(base: &[u8], reference: &[u8]) -> Vec<u8> {
    let joined;
    let full = if reference.is_empty() {
        base
    } else if reference[0] != b'/' {
        let i = base.iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
        joined = [&base[..i], reference].concat();
        &joined
    } else {
        reference
    };
    if full.is_empty() {
        return Vec::new();
    }

    let mut first = true;
    // We want to return a leading '/', so write it now.
    let mut dst = Vec::with_capacity(full.len() + 2);
    dst.push(b'/');
    let mut last = &[][..];
    for elem in full.split(|&c| c == b'/') {
        last = elem;
        match elem {
            b"." => first = false, // drop
            b".." => {
                // Ignore the leading '/' we already wrote.
                if let Some(index) = dst[1..].iter().rposition(|&c| c == b'/') {
                    dst.truncate(1 + index);
                } else {
                    dst.truncate(1);
                    first = true;
                }
            }
            _ => {
                if !first {
                    dst.push(b'/');
                }
                dst.extend_from_slice(elem);
                first = false;
            }
        }
    }
    if matches!(last, b"." | b"..") {
        dst.push(b'/');
    }

    // We wrote an initial '/', but we don't want two.
    if dst.get(1) == Some(&b'/') {
        dst.remove(0);
    }
    dst
}

impl URL {
    /// Parse parses a URL in the context of the receiver. The provided URL
    /// may be relative or absolute. Parse returns an error on parse failure,
    /// otherwise its return value is the same as URL.ResolveReference.
    pub fn parse(&self, reference: impl AsRef<[u8]>) -> Result<URL, Error> {
        Ok(self.resolve_reference(&parse(reference)?))
    }

    /// ResolveReference resolves a URI reference to an absolute URI from
    /// an absolute base URI u, per RFC 3986 Section 5.2. The URI reference
    /// may be relative or absolute. ResolveReference always returns a new
    /// URL instance, even if the returned URL is identical to either the
    /// base or reference. If ref is an absolute URL, then ResolveReference
    /// ignores base and returns a copy of ref.
    pub fn resolve_reference(&self, reference: &URL) -> URL {
        let mut url = reference.clone();
        if reference.scheme.is_empty() {
            url.scheme.clone_from(&self.scheme);
        }
        if !reference.scheme.is_empty() || !reference.host.is_empty() || reference.user.is_some() {
            // The "absoluteURI" or "net_path" cases.
            // We can ignore the error from setPath since we know we provided a
            // validly-escaped path.
            url.set_path(&resolve_path(&reference.escaped_path(), b"")).expect("validly-escaped path");
            return url;
        }
        if !reference.opaque.is_empty() {
            url.user = None;
            url.host.clear();
            url.path.clear();
            return url;
        }
        if reference.path.is_empty() && !reference.force_query && reference.raw_query.is_empty() {
            url.raw_query.clone_from(&self.raw_query);
            if reference.fragment.is_empty() {
                url.fragment.clone_from(&self.fragment);
                url.raw_fragment.clone_from(&self.raw_fragment);
            }
        }
        if reference.path.is_empty() && !self.opaque.is_empty() {
            url.opaque.clone_from(&self.opaque);
            url.user = None;
            url.host.clear();
            url.path.clear();
            return url;
        }
        // The "abs_path" or "rel_path" cases.
        url.host.clone_from(&self.host);
        url.user.clone_from(&self.user);
        url.set_path(&resolve_path(&self.escaped_path(), &reference.escaped_path())).expect("validly-escaped path");
        url
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn resolve_path() {
        for (base, reference, expected) in [
            ("a/b", ".", "/a/"),
            ("a/b", "c", "/a/c"),
            ("a/b", "..", "/"),
            ("a/", "..", "/"),
            ("a/", "../..", "/"),
            ("a/b/c", "..", "/a/"),
            ("a/b/c", "../d", "/a/d"),
            ("a/b/c", ".././d", "/a/d"),
            ("a/b", "./..", "/"),
            ("a/./b", ".", "/a/"),
            ("a/../", ".", "/"),
            ("a/.././b", "c", "/c"),
        ] {
            assert_eq!(
                super::resolve_path(base.as_bytes(), reference.as_bytes()),
                expected.as_bytes(),
                "{base} + {reference}"
            );
        }
    }
}
