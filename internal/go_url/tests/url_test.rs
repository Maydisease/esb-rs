// Copyright 2009 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Port of the tests for the corresponding functions in net/url/url_test.go.
use esbuild_go_url::*;

#[test]
fn unescape() {
    for (s, want) in [
        ("", ""),
        ("abc", "abc"),
        ("1%41", "1A"),
        ("1%41%42%43", "1ABC"),
        ("%4a", "J"),
        ("%6F", "o"),
        ("a+b", "a b"),
        ("a%20b", "a b"),
    ] {
        assert_eq!(query_unescape(s).unwrap(), want.as_bytes());
        assert_eq!(path_unescape(s.replace('+', "%20")).unwrap(), want.as_bytes());
        assert_eq!(path_unescape(s).unwrap(), if s.contains('+') { s } else { want }.as_bytes());
    }
    for (s, bad) in [("%", "%"), ("%a", "%a"), ("%1", "%1"), ("123%45%6", "%6"), ("%zzzzz", "%zz")] {
        let err = format!("invalid URL escape {bad:?}");
        assert_eq!(query_unescape(s).unwrap_err(), err);
        assert_eq!(path_unescape(s).unwrap_err(), err);
    }
}

const SPECIAL: &str = " ?&=#+%!<>#\"{}|\\^[]`☺\t:/@$'()*,;";

#[test]
fn query_escape_test() {
    for (s, want) in [
        ("", ""),
        ("abc", "abc"),
        ("one two", "one+two"),
        ("10%", "10%25"),
        (
            SPECIAL,
            "+%3F%26%3D%23%2B%25%21%3C%3E%23%22%7B%7D%7C%5C%5E%5B%5D%60%E2%98%BA%09%3A%2F%40%24%27%28%29%2A%2C%3B",
        ),
    ] {
        let actual = query_escape(s);
        assert_eq!(actual, want);
        // For bonus points, verify that escape:unescape is an identity.
        assert_eq!(query_unescape(actual).unwrap(), s.as_bytes());
    }
}

#[test]
fn path_escape_test() {
    for (s, want) in [
        ("", ""),
        ("abc", "abc"),
        ("abc+def", "abc+def"),
        ("a/b", "a%2Fb"),
        ("one two", "one%20two"),
        ("10%", "10%25"),
        (SPECIAL, "%20%3F&=%23+%25%21%3C%3E%23%22%7B%7D%7C%5C%5E%5B%5D%60%E2%98%BA%09:%2F@$%27%28%29%2A%2C%3B"),
    ] {
        let actual = path_escape(s);
        assert_eq!(actual, want);
        assert_eq!(path_unescape(actual).unwrap(), s.as_bytes());
    }
}

#[test]
fn parse_and_url_string() {
    // TestParse and TestURLString use the same inputs. An empty roundtrip
    // means that reserializing the URL should reproduce the input.
    let cases = [
        // no path
        (
            "http://www.google.com",
            URL { scheme: "http".into(), host: "www.google.com".into(), ..Default::default() },
            "",
        ),
        // path
        (
            "http://www.google.com/",
            URL { scheme: "http".into(), host: "www.google.com".into(), path: "/".into(), ..Default::default() },
            "",
        ),
        // path with hex escaping
        (
            "http://www.google.com/file%20one%26two",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/file one&two".into(),
                raw_path: "/file%20one%26two".into(),
                ..Default::default()
            },
            "",
        ),
        // fragment with hex escaping
        (
            "http://www.google.com/#file%20one%26two",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/".into(),
                fragment: "file one&two".into(),
                raw_fragment: "file%20one%26two".into(),
                ..Default::default()
            },
            "",
        ),
        // user
        (
            "ftp://webmaster@www.google.com/",
            URL {
                scheme: "ftp".into(),
                user: Some(user("webmaster")),
                host: "www.google.com".into(),
                path: "/".into(),
                ..Default::default()
            },
            "",
        ),
        // escape sequence in username
        (
            "ftp://john%20doe@www.google.com/",
            URL {
                scheme: "ftp".into(),
                user: Some(user("john doe")),
                host: "www.google.com".into(),
                path: "/".into(),
                ..Default::default()
            },
            "ftp://john%20doe@www.google.com/",
        ),
        // empty query
        (
            "http://www.google.com/?",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/".into(),
                force_query: true,
                ..Default::default()
            },
            "",
        ),
        // query ending in question mark (Issue 14573)
        (
            "http://www.google.com/?foo=bar?",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/".into(),
                raw_query: "foo=bar?".into(),
                ..Default::default()
            },
            "",
        ),
        // query
        (
            "http://www.google.com/?q=go+language",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/".into(),
                raw_query: "q=go+language".into(),
                ..Default::default()
            },
            "",
        ),
        // query with hex escaping: NOT parsed
        (
            "http://www.google.com/?q=go%20language",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/".into(),
                raw_query: "q=go%20language".into(),
                ..Default::default()
            },
            "",
        ),
        // %20 outside query
        (
            "http://www.google.com/a%20b?q=c+d",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/a b".into(),
                raw_query: "q=c+d".into(),
                ..Default::default()
            },
            "",
        ),
        // path without leading /, so no parsing
        (
            "http:www.google.com/?q=go+language",
            URL {
                scheme: "http".into(),
                opaque: "www.google.com/".into(),
                raw_query: "q=go+language".into(),
                ..Default::default()
            },
            "http:www.google.com/?q=go+language",
        ),
        // path without leading /, so no parsing
        (
            "http:%2f%2fwww.google.com/?q=go+language",
            URL {
                scheme: "http".into(),
                opaque: "%2f%2fwww.google.com/".into(),
                raw_query: "q=go+language".into(),
                ..Default::default()
            },
            "http:%2f%2fwww.google.com/?q=go+language",
        ),
        // non-authority with path; see golang.org/issue/46059
        (
            "mailto:/webmaster@golang.org",
            URL {
                scheme: "mailto".into(),
                path: "/webmaster@golang.org".into(),
                omit_host: true,
                ..Default::default()
            },
            "",
        ),
        // non-authority
        (
            "mailto:webmaster@golang.org",
            URL { scheme: "mailto".into(), opaque: "webmaster@golang.org".into(), ..Default::default() },
            "",
        ),
        // unescaped :// in query should not create a scheme
        (
            "/foo?query=http://bad",
            URL { path: "/foo".into(), raw_query: "query=http://bad".into(), ..Default::default() },
            "",
        ),
        // leading // without scheme should create an authority
        ("//foo", URL { host: "foo".into(), ..Default::default() }, ""),
        // leading // without scheme, with userinfo, path, and query
        (
            "//user@foo/path?a=b",
            URL {
                user: Some(user("user")),
                host: "foo".into(),
                path: "/path".into(),
                raw_query: "a=b".into(),
                ..Default::default()
            },
            "",
        ),
        // Three leading slashes isn't an authority, but doesn't return an error.
        // (We can't return an error, as this code is also used via
        // ServeHTTP -> ReadRequest -> Parse, which is arguably a
        // different URL parsing context, but currently shares the
        // same codepath)
        ("///threeslashes", URL { path: "///threeslashes".into(), ..Default::default() }, ""),
        (
            "http://user:password@google.com",
            URL {
                scheme: "http".into(),
                user: Some(user_password("user", "password")),
                host: "google.com".into(),
                ..Default::default()
            },
            "http://user:password@google.com",
        ),
        // unescaped @ in username should not confuse host
        (
            "http://j@ne:password@google.com",
            URL {
                scheme: "http".into(),
                user: Some(user_password("j@ne", "password")),
                host: "google.com".into(),
                ..Default::default()
            },
            "http://j%40ne:password@google.com",
        ),
        // unescaped @ in password should not confuse host
        (
            "http://jane:p@ssword@google.com",
            URL {
                scheme: "http".into(),
                user: Some(user_password("jane", "p@ssword")),
                host: "google.com".into(),
                ..Default::default()
            },
            "http://jane:p%40ssword@google.com",
        ),
        (
            "http://j@ne:password@google.com/p@th?q=@go",
            URL {
                scheme: "http".into(),
                user: Some(user_password("j@ne", "password")),
                host: "google.com".into(),
                path: "/p@th".into(),
                raw_query: "q=@go".into(),
                ..Default::default()
            },
            "http://j%40ne:password@google.com/p@th?q=@go",
        ),
        (
            "http://www.google.com/?q=go+language#foo",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/".into(),
                raw_query: "q=go+language".into(),
                fragment: "foo".into(),
                ..Default::default()
            },
            "",
        ),
        (
            "http://www.google.com/?q=go+language#foo&bar",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/".into(),
                raw_query: "q=go+language".into(),
                fragment: "foo&bar".into(),
                ..Default::default()
            },
            "http://www.google.com/?q=go+language#foo&bar",
        ),
        (
            "http://www.google.com/?q=go+language#foo%26bar",
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "/".into(),
                raw_query: "q=go+language".into(),
                fragment: "foo&bar".into(),
                raw_fragment: "foo%26bar".into(),
                ..Default::default()
            },
            "http://www.google.com/?q=go+language#foo%26bar",
        ),
        (
            "file:///home/adg/rabbits",
            URL { scheme: "file".into(), host: "".into(), path: "/home/adg/rabbits".into(), ..Default::default() },
            "file:///home/adg/rabbits",
        ),
        // "Windows" paths are no exception to the rule.
        // See golang.org/issue/6027, especially comment #9.
        (
            "file:///C:/FooBar/Baz.txt",
            URL { scheme: "file".into(), host: "".into(), path: "/C:/FooBar/Baz.txt".into(), ..Default::default() },
            "file:///C:/FooBar/Baz.txt",
        ),
        // case-insensitive scheme
        (
            "MaIlTo:webmaster@golang.org",
            URL { scheme: "mailto".into(), opaque: "webmaster@golang.org".into(), ..Default::default() },
            "mailto:webmaster@golang.org",
        ),
        // Relative path
        ("a/b/c", URL { path: "a/b/c".into(), ..Default::default() }, "a/b/c"),
        // escaped '?' in username and password
        (
            "http://%3Fam:pa%3Fsword@google.com",
            URL {
                scheme: "http".into(),
                user: Some(user_password("?am", "pa?sword")),
                host: "google.com".into(),
                ..Default::default()
            },
            "",
        ),
        // host subcomponent; IPv4 address in RFC 3986
        (
            "http://192.168.0.1/",
            URL { scheme: "http".into(), host: "192.168.0.1".into(), path: "/".into(), ..Default::default() },
            "",
        ),
        // host and port subcomponents; IPv4 address in RFC 3986
        (
            "http://192.168.0.1:8080/",
            URL { scheme: "http".into(), host: "192.168.0.1:8080".into(), path: "/".into(), ..Default::default() },
            "",
        ),
        // host subcomponent; IPv6 address in RFC 3986
        (
            "http://[fe80::1]/",
            URL { scheme: "http".into(), host: "[fe80::1]".into(), path: "/".into(), ..Default::default() },
            "",
        ),
        // host and port subcomponents; IPv6 address in RFC 3986
        (
            "http://[fe80::1]:8080/",
            URL { scheme: "http".into(), host: "[fe80::1]:8080".into(), path: "/".into(), ..Default::default() },
            "",
        ),
        // valid IPv6 host with port and path
        (
            "https://[2001:db8::1]:8443/test/path",
            URL {
                scheme: "https".into(),
                host: "[2001:db8::1]:8443".into(),
                path: "/test/path".into(),
                ..Default::default()
            },
            "",
        ),
        // host subcomponent; IPv6 address with zone identifier in RFC 6874
        (
            "http://[fe80::1%25en0]/",
            URL { scheme: "http".into(), host: "[fe80::1%en0]".into(), path: "/".into(), ..Default::default() },
            "",
        ),
        // host and port subcomponents; IPv6 address with zone identifier in RFC 6874
        (
            "http://[fe80::1%25en0]:8080/",
            URL { scheme: "http".into(), host: "[fe80::1%en0]:8080".into(), path: "/".into(), ..Default::default() },
            "",
        ),
        // host subcomponent; IPv6 address with zone identifier in RFC 6874
        (
            "http://[fe80::1%25%65%6e%301-._~]/",
            URL { scheme: "http".into(), host: "[fe80::1%en01-._~]".into(), path: "/".into(), ..Default::default() },
            "http://[fe80::1%25en01-._~]/",
        ),
        // host and port subcomponents; IPv6 address with zone identifier in RFC 6874
        (
            "http://[fe80::1%25%65%6e%301-._~]:8080/",
            URL {
                scheme: "http".into(),
                host: "[fe80::1%en01-._~]:8080".into(),
                path: "/".into(),
                ..Default::default()
            },
            "http://[fe80::1%25en01-._~]:8080/",
        ),
        // alternate escapings of path survive round trip
        (
            "http://rest.rsc.io/foo%2fbar/baz%2Fquux?alt=media",
            URL {
                scheme: "http".into(),
                host: "rest.rsc.io".into(),
                path: "/foo/bar/baz/quux".into(),
                raw_path: "/foo%2fbar/baz%2Fquux".into(),
                raw_query: "alt=media".into(),
                ..Default::default()
            },
            "",
        ),
        // issue 12036
        (
            "mysql://a,b,c/bar",
            URL { scheme: "mysql".into(), host: "a,b,c".into(), path: "/bar".into(), ..Default::default() },
            "",
        ),
        // worst case host, still round trips
        (
            "scheme://!$&'()*+,;=hello!:1/path",
            URL {
                scheme: "scheme".into(),
                host: "!$&'()*+,;=hello!:1".into(),
                path: "/path".into(),
                ..Default::default()
            },
            "",
        ),
        // worst case path, still round trips
        (
            "http://host/!$&'()*+,;=:@[hello]",
            URL {
                scheme: "http".into(),
                host: "host".into(),
                path: "/!$&'()*+,;=:@[hello]".into(),
                raw_path: "/!$&'()*+,;=:@[hello]".into(),
                ..Default::default()
            },
            "",
        ),
        // golang.org/issue/5684
        (
            "http://example.com/oid/[order_id]",
            URL {
                scheme: "http".into(),
                host: "example.com".into(),
                path: "/oid/[order_id]".into(),
                raw_path: "/oid/[order_id]".into(),
                ..Default::default()
            },
            "",
        ),
        // golang.org/issue/12200 (colon with empty port)
        (
            "http://192.168.0.2:8080/foo",
            URL { scheme: "http".into(), host: "192.168.0.2:8080".into(), path: "/foo".into(), ..Default::default() },
            "",
        ),
        (
            "http://192.168.0.2:/foo",
            URL { scheme: "http".into(), host: "192.168.0.2:".into(), path: "/foo".into(), ..Default::default() },
            "",
        ),
        (
            "http://[2b01:e34:ef40:7730:8e70:5aff:fefe:edac]:8080/foo",
            URL {
                scheme: "http".into(),
                host: "[2b01:e34:ef40:7730:8e70:5aff:fefe:edac]:8080".into(),
                path: "/foo".into(),
                ..Default::default()
            },
            "",
        ),
        (
            "http://[2b01:e34:ef40:7730:8e70:5aff:fefe:edac]:/foo",
            URL {
                scheme: "http".into(),
                host: "[2b01:e34:ef40:7730:8e70:5aff:fefe:edac]:".into(),
                path: "/foo".into(),
                ..Default::default()
            },
            "",
        ),
        // golang.org/issue/7991 and golang.org/issue/12719 (non-ascii %-encoded in host)
        (
            "http://hello.世界.com/foo",
            URL { scheme: "http".into(), host: "hello.世界.com".into(), path: "/foo".into(), ..Default::default() },
            "http://hello.%E4%B8%96%E7%95%8C.com/foo",
        ),
        (
            "http://hello.%e4%b8%96%e7%95%8c.com/foo",
            URL { scheme: "http".into(), host: "hello.世界.com".into(), path: "/foo".into(), ..Default::default() },
            "http://hello.%E4%B8%96%E7%95%8C.com/foo",
        ),
        (
            "http://hello.%E4%B8%96%E7%95%8C.com/foo",
            URL { scheme: "http".into(), host: "hello.世界.com".into(), path: "/foo".into(), ..Default::default() },
            "",
        ),
        // golang.org/issue/10433 (path beginning with //)
        (
            "http://example.com//foo",
            URL { scheme: "http".into(), host: "example.com".into(), path: "//foo".into(), ..Default::default() },
            "",
        ),
        // test that we can reparse the host names we accept.
        (
            "myscheme://authority<\"hi\">/foo",
            URL {
                scheme: "myscheme".into(),
                host: "authority<\"hi\">".into(),
                path: "/foo".into(),
                ..Default::default()
            },
            "",
        ),
        // spaces in hosts are disallowed but escaped spaces in IPv6 scope IDs are grudgingly OK.
        // This happens on Windows.
        // golang.org/issue/14002
        (
            "tcp://[2020::2020:20:2020:2020%25Windows%20Loves%20Spaces]:2020",
            URL {
                scheme: "tcp".into(),
                host: "[2020::2020:20:2020:2020%Windows Loves Spaces]:2020".into(),
                ..Default::default()
            },
            "",
        ),
        // test we can roundtrip magnet url
        // fix issue https://golang.org/issue/20054
        (
            "magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a&dn",
            URL {
                scheme: "magnet".into(),
                host: "".into(),
                path: "".into(),
                raw_query: "xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a&dn".into(),
                ..Default::default()
            },
            "magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a&dn",
        ),
        (
            "mailto:?subject=hi",
            URL {
                scheme: "mailto".into(),
                host: "".into(),
                path: "".into(),
                raw_query: "subject=hi".into(),
                ..Default::default()
            },
            "mailto:?subject=hi",
        ),
        // PostgreSQL URLs can include a comma-separated list of host:post hosts.
        // https://go.dev/issue/75859
        (
            "postgres://host1:1,host2:2,host3:3",
            URL {
                scheme: "postgres".into(),
                host: "host1:1,host2:2,host3:3".into(),
                path: "".into(),
                ..Default::default()
            },
            "postgres://host1:1,host2:2,host3:3",
        ),
        (
            "postgresql://host1:1,host2:2,host3:3",
            URL {
                scheme: "postgresql".into(),
                host: "host1:1,host2:2,host3:3".into(),
                path: "".into(),
                ..Default::default()
            },
            "postgresql://host1:1,host2:2,host3:3",
        ),
    ];
    for (input, expected, roundtrip) in cases {
        let url = parse(input).unwrap();
        assert_eq!(url, expected, "{input}");
        let want = if roundtrip.is_empty() { input } else { roundtrip };
        assert_eq!(url.string(), want.as_bytes(), "{input}");
    }
}

#[test]
fn url_string() {
    for (url, want) in [
        // No leading slash on path should prepend slash on String() call
        (
            URL { scheme: "http".into(), host: "www.google.com".into(), path: "search".into(), ..Default::default() },
            "http://www.google.com/search",
        ),
        // Relative path with first element containing ":" should be prepended with "./", golang.org/issue/17184
        (URL { path: "this:that".into(), ..Default::default() }, "./this:that"),
        // Relative path with second element containing ":" should not be prepended with "./"
        (URL { path: "here/this:that".into(), ..Default::default() }, "here/this:that"),
        // Non-relative path with first element containing ":" should not be prepended with "./"
        (
            URL {
                scheme: "http".into(),
                host: "www.google.com".into(),
                path: "this:that".into(),
                ..Default::default()
            },
            "http://www.google.com/this:that",
        ),
    ] {
        assert_eq!(url.string(), want.as_bytes());
    }
}

#[test]
fn parse_request_uri_test() {
    const SCHEME_RELATIVE: &str = "//not.a.user@not.a.host/just/a/path";
    for (input, valid) in [
        ("http://foo.com", true),
        ("http://foo.com/", true),
        ("http://foo.com/path", true),
        ("/", true),
        (SCHEME_RELATIVE, true),
        ("//not.a.user@%66%6f%6f.com/just/a/path/also", true),
        ("*", true),
        ("http://192.168.0.1/", true),
        ("http://192.168.0.1:8080/", true),
        ("http://[fe80::1]/", true),
        ("http://[fe80::1]:8080/", true),
        // Tests exercising RFC 6874 compliance:
        ("http://[fe80::1%25en0]/", true),            // with alphanum zone identifier
        ("http://[fe80::1%25en0]:8080/", true),       // with alphanum zone identifier
        ("http://[fe80::1%25%65%6e%301-._~]/", true), // with percent-encoded+unreserved zone identifier
        ("http://[fe80::1%25%65%6e%301-._~]:8080/", true), // with percent-encoded+unreserved zone identifier
        ("foo.html", false),
        ("../dir/", false),
        (" http://foo.com", false),
        ("http://192.168.0.%31/", false),
        ("http://192.168.0.%31:8080/", false),
        ("http://[fe80::%31]/", false),
        ("http://[fe80::%31]:8080/", false),
        ("http://[fe80::%31%25en0]/", false),
        ("http://[fe80::%31%25en0]:8080/", false),
        // These two cases are valid as textual representations as
        // described in RFC 4007, but are not valid as address
        // literals with IPv6 zone identifiers in URIs as described in
        // RFC 6874.
        ("http://[fe80::1%en0]/", false),
        ("http://[fe80::1%en0]:8080/", false),
        // Tests exercising RFC 3986 compliance
        ("https://[1:2:3:4:5:6:7:8]", true),             // full IPv6 address
        ("https://[2001:db8::a:b:c:d]", true),           // compressed IPv6 address
        ("https://[fe80::1%25eth0]", true),              // link-local address with zone ID (interface name)
        ("https://[fe80::abc:def%254]", true),           // link-local address with zone ID (interface index)
        ("https://[2001:db8::1]/path", true),            // compressed IPv6 address with path
        ("https://[fe80::1%25eth0]/path?query=1", true), // link-local with zone, path, and query
        ("https://[::ffff:192.0.2.1]", true),
        ("https://[:1] ", false),
        ("https://[1:2:3:4:5:6:7:8:9]", false),
        ("https://[1::1::1]", false),
        ("https://[1:2:3:]", false),
        ("https://[ffff::127.0.0.4000]", false),
        ("https://[0:0::test.com]:80", false),
        ("https://[2001:db8::test.com]", false),
        ("https://[test.com]", false),
    ] {
        assert_eq!(parse_request_uri(input).is_ok(), valid, "{input}");
    }
    assert_eq!(parse_request_uri(SCHEME_RELATIVE).unwrap().path, SCHEME_RELATIVE.as_bytes());
}

#[test]
fn parse_strict_ipv6() {
    // Note: Go's TestParseStrictIpv6 sets urlstrictcolons=0, already the
    // default for esbuild. This changes the last three ParseRequestURI cases.
    for input in ["https://1:2:3:4:5:6:7:8", "https://1:2:3:4:5:6:7:8:80", "https://example.com:80:"] {
        assert!(parse(input).is_ok());
        assert!(parse_request_uri(input).is_ok());
    }
}

#[test]
fn parse_errors() {
    for (input, want_err) in [
        ("http://[::1]", false),
        ("http://[::1]:80", false),
        ("http://[::1]:namedport", true), // rfc3986 3.2.3
        ("http://x:namedport", true),     // rfc3986 3.2.3
        ("http://[::1]/", false),
        ("http://[::1]a", true),
        ("http://[::1]%23", true),
        ("http://[::1%25en0]", false),    // valid zone id
        ("http://[::1]:", false),         // colon, but no port OK
        ("http://x:", false),             // colon, but no port OK
        ("http://[::1]:%38%30", true),    // not allowed: % encoding only for non-ASCII
        ("http://[::1%25%41]", false),    // RFC 6874 allows over-escaping in zone
        ("http://[%10::1]", true),        // no %xx escapes in IP address
        ("http://[::1]/%48", false),      // %xx in path is fine
        ("http://%41:8080/", true),       // not allowed: % encoding only for non-ASCII
        ("mysql://x@y(z:123)/foo", true), // not well-formed per RFC 3986, golang.org/issue/33646
        ("mysql://x@y(1.2.3.4:123)/foo", true),
        (" http://foo.com", true),  // invalid character in schema
        ("ht tp://foo.com", true),  // invalid character in schema
        ("ahttp://foo.com", false), // valid schema characters
        ("1http://foo.com", true),  // invalid character in schema
        ("http://[]%20%48%54%54%50%2f%31%2e%31%0a%4d%79%48%65%61%64%65%72%3a%20%31%32%33%0a%0a/", true), // golang.org/issue/11208
        ("http://a b.com/", true),    // no space in host name please
        ("cache_object://foo", true), // scheme cannot have _, relative path cannot have : in first segment
        ("cache_object:foo", true),
        ("cache_object:foo/bar", true),
        ("cache_object/:foo/bar", false),
        ("http://[192.168.0.1]/", true),              // IPv4 in brackets
        ("http://[192.168.0.1]:8080/", true),         // IPv4 in brackets with port
        ("http://[::ffff:192.168.0.1]/", false),      // IPv4-mapped IPv6 in brackets
        ("http://[::ffff:192.168.0.1000]/", true),    // Out of range IPv4-mapped IPv6 in brackets
        ("http://[::ffff:192.168.0.1]:8080/", false), // IPv4-mapped IPv6 in brackets with port
        ("http://[::ffff:c0a8:1]/", false),           // IPv4-mapped IPv6 in brackets (hex)
        ("http://[not-an-ip]/", true),                // invalid IP string in brackets
        ("http://[fe80::1%foo]/", true),              // invalid zone format in brackets
        ("http://[fe80::1", true),                    // missing closing bracket
        ("http://fe80::1]/", true),                   // missing opening bracket
        ("http://[test.com]/", true),                 // domain name in brackets
        ("http://example.com[::1]", true),            // IPv6 literal doesn't start with '['
        ("http://example.com[::1", true),
        ("http://[::1", true),
        ("http://.[::1]", true),
        ("http:// [::1]", true),
        ("hxxp://mathepqo[.]serveftp(.)com:9059", true),
    ] {
        assert_eq!(parse(input).is_err(), want_err, "{input}");
    }
}

#[test]
fn resolve_reference() {
    let opaque = URL { scheme: "scheme".into(), opaque: "opaque".into(), ..Default::default() };
    for (base, rel, expected) in [
        // Absolute URL references
        ("http://foo.com?a=b", "https://bar.com/", "https://bar.com/"),
        ("http://foo.com/", "https://bar.com/?a=b", "https://bar.com/?a=b"),
        ("http://foo.com/", "https://bar.com/?", "https://bar.com/?"),
        ("http://foo.com/bar", "mailto:foo@example.com", "mailto:foo@example.com"),
        // Path-absolute references
        ("http://foo.com/bar", "/baz", "http://foo.com/baz"),
        ("http://foo.com/bar?a=b#f", "/baz", "http://foo.com/baz"),
        ("http://foo.com/bar?a=b", "/baz?", "http://foo.com/baz?"),
        ("http://foo.com/bar?a=b", "/baz?c=d", "http://foo.com/baz?c=d"),
        // Multiple slashes
        ("http://foo.com/bar", "http://foo.com//baz", "http://foo.com//baz"),
        ("http://foo.com/bar", "http://foo.com///baz/quux", "http://foo.com///baz/quux"),
        // Scheme-relative
        ("https://foo.com/bar?a=b", "//bar.com/quux", "https://bar.com/quux"),
        // Path-relative references:

        // ... current directory
        ("http://foo.com", ".", "http://foo.com/"),
        ("http://foo.com/bar", ".", "http://foo.com/"),
        ("http://foo.com/bar/", ".", "http://foo.com/bar/"),
        // ... going down
        ("http://foo.com", "bar", "http://foo.com/bar"),
        ("http://foo.com/", "bar", "http://foo.com/bar"),
        ("http://foo.com/bar/baz", "quux", "http://foo.com/bar/quux"),
        // ... going up
        ("http://foo.com/bar/baz", "../quux", "http://foo.com/quux"),
        ("http://foo.com/bar/baz", "../../../../../quux", "http://foo.com/quux"),
        ("http://foo.com/bar", "..", "http://foo.com/"),
        ("http://foo.com/bar/baz", "./..", "http://foo.com/"),
        // ".." in the middle (issue 3560)
        ("http://foo.com/bar/baz", "quux/dotdot/../tail", "http://foo.com/bar/quux/tail"),
        ("http://foo.com/bar/baz", "quux/./dotdot/../tail", "http://foo.com/bar/quux/tail"),
        ("http://foo.com/bar/baz", "quux/./dotdot/.././tail", "http://foo.com/bar/quux/tail"),
        ("http://foo.com/bar/baz", "quux/./dotdot/./../tail", "http://foo.com/bar/quux/tail"),
        ("http://foo.com/bar/baz", "quux/./dotdot/dotdot/././../../tail", "http://foo.com/bar/quux/tail"),
        ("http://foo.com/bar/baz", "quux/./dotdot/dotdot/./.././../tail", "http://foo.com/bar/quux/tail"),
        ("http://foo.com/bar/baz", "quux/./dotdot/dotdot/dotdot/./../../.././././tail", "http://foo.com/bar/quux/tail"),
        ("http://foo.com/bar/baz", "quux/./dotdot/../dotdot/../dot/./tail/..", "http://foo.com/bar/quux/dot/"),
        // Remove any dot-segments prior to forming the target URI.
        // https://datatracker.ietf.org/doc/html/rfc3986#section-5.2.4
        ("http://foo.com/dot/./dotdot/../foo/bar", "../baz", "http://foo.com/dot/baz"),
        // Triple dot isn't special
        ("http://foo.com/bar", "...", "http://foo.com/..."),
        // Fragment
        ("http://foo.com/bar", ".#frag", "http://foo.com/#frag"),
        ("http://example.org/", "#!$&%27()*+,;=", "http://example.org/#!$&%27()*+,;="),
        // Paths with escaping (issue 16947).
        ("http://foo.com/foo%2fbar/", "../baz", "http://foo.com/baz"),
        ("http://foo.com/1/2%2f/3%2f4/5", "../../a/b/c", "http://foo.com/1/a/b/c"),
        ("http://foo.com/1/2/3", "./a%2f../../b/..%2fc", "http://foo.com/1/2/b/..%2fc"),
        ("http://foo.com/1/2%2f/3%2f4/5", "./a%2f../b/../c", "http://foo.com/1/2%2f/3%2f4/a%2f../c"),
        ("http://foo.com/foo%20bar/", "../baz", "http://foo.com/baz"),
        ("http://foo.com/foo", "../bar%2fbaz", "http://foo.com/bar%2fbaz"),
        ("http://foo.com/foo%2dbar/", "./baz-quux", "http://foo.com/foo%2dbar/baz-quux"),
        // RFC 3986: Normal Examples
        // https://datatracker.ietf.org/doc/html/rfc3986#section-5.4.1
        ("http://a/b/c/d;p?q", "g:h", "g:h"),
        ("http://a/b/c/d;p?q", "g", "http://a/b/c/g"),
        ("http://a/b/c/d;p?q", "./g", "http://a/b/c/g"),
        ("http://a/b/c/d;p?q", "g/", "http://a/b/c/g/"),
        ("http://a/b/c/d;p?q", "/g", "http://a/g"),
        ("http://a/b/c/d;p?q", "//g", "http://g"),
        ("http://a/b/c/d;p?q", "?y", "http://a/b/c/d;p?y"),
        ("http://a/b/c/d;p?q", "g?y", "http://a/b/c/g?y"),
        ("http://a/b/c/d;p?q", "#s", "http://a/b/c/d;p?q#s"),
        ("http://a/b/c/d;p?q", "g#s", "http://a/b/c/g#s"),
        ("http://a/b/c/d;p?q", "g?y#s", "http://a/b/c/g?y#s"),
        ("http://a/b/c/d;p?q", ";x", "http://a/b/c/;x"),
        ("http://a/b/c/d;p?q", "g;x", "http://a/b/c/g;x"),
        ("http://a/b/c/d;p?q", "g;x?y#s", "http://a/b/c/g;x?y#s"),
        ("http://a/b/c/d;p?q", "", "http://a/b/c/d;p?q"),
        ("http://a/b/c/d;p?q", ".", "http://a/b/c/"),
        ("http://a/b/c/d;p?q", "./", "http://a/b/c/"),
        ("http://a/b/c/d;p?q", "..", "http://a/b/"),
        ("http://a/b/c/d;p?q", "../", "http://a/b/"),
        ("http://a/b/c/d;p?q", "../g", "http://a/b/g"),
        ("http://a/b/c/d;p?q", "../..", "http://a/"),
        ("http://a/b/c/d;p?q", "../../", "http://a/"),
        ("http://a/b/c/d;p?q", "../../g", "http://a/g"),
        // RFC 3986: Abnormal Examples
        // https://datatracker.ietf.org/doc/html/rfc3986#section-5.4.2
        ("http://a/b/c/d;p?q", "../../../g", "http://a/g"),
        ("http://a/b/c/d;p?q", "../../../../g", "http://a/g"),
        ("http://a/b/c/d;p?q", "/./g", "http://a/g"),
        ("http://a/b/c/d;p?q", "/../g", "http://a/g"),
        ("http://a/b/c/d;p?q", "g.", "http://a/b/c/g."),
        ("http://a/b/c/d;p?q", ".g", "http://a/b/c/.g"),
        ("http://a/b/c/d;p?q", "g..", "http://a/b/c/g.."),
        ("http://a/b/c/d;p?q", "..g", "http://a/b/c/..g"),
        ("http://a/b/c/d;p?q", "./../g", "http://a/b/g"),
        ("http://a/b/c/d;p?q", "./g/.", "http://a/b/c/g/"),
        ("http://a/b/c/d;p?q", "g/./h", "http://a/b/c/g/h"),
        ("http://a/b/c/d;p?q", "g/../h", "http://a/b/c/h"),
        ("http://a/b/c/d;p?q", "g;x=1/./y", "http://a/b/c/g;x=1/y"),
        ("http://a/b/c/d;p?q", "g;x=1/../y", "http://a/b/c/y"),
        ("http://a/b/c/d;p?q", "g?y/./x", "http://a/b/c/g?y/./x"),
        ("http://a/b/c/d;p?q", "g?y/../x", "http://a/b/c/g?y/../x"),
        ("http://a/b/c/d;p?q", "g#s/./x", "http://a/b/c/g#s/./x"),
        ("http://a/b/c/d;p?q", "g#s/../x", "http://a/b/c/g#s/../x"),
        // Extras.
        ("https://a/b/c/d;p?q", "//g?q", "https://g?q"),
        ("https://a/b/c/d;p?q", "//g#s", "https://g#s"),
        ("https://a/b/c/d;p?q", "//g/d/e/f?y#s", "https://g/d/e/f?y#s"),
        ("https://a/b/c/d;p#s", "?y", "https://a/b/c/d;p?y"),
        ("https://a/b/c/d;p?q#s", "?y", "https://a/b/c/d;p?y"),
        // Empty path and query but with ForceQuery (issue 46033).
        ("https://a/b/c/d;p?q#s", "?", "https://a/b/c/d;p?"),
        // Opaque URLs (issue 66084).
        ("https://foo.com/bar?a=b", "http:opaque", "http:opaque"),
        ("http:opaque?x=y#zzz", "https:/foo?a=b#frag", "https:/foo?a=b#frag"),
        ("http:opaque?x=y#zzz", "https:foo:bar", "https:foo:bar"),
        ("http:opaque?x=y#zzz", "https:bar/baz?a=b#frag", "https:bar/baz?a=b#frag"),
        ("http:opaque?x=y#zzz", "https://user@host:1234?a=b#frag", "https://user@host:1234?a=b#frag"),
        ("http:opaque?x=y#zzz", "?a=b#frag", "http:opaque?a=b#frag"),
    ] {
        let u = parse(base).unwrap();
        let reference = parse(rel).unwrap();
        let url = u.resolve_reference(&reference);
        assert_eq!(url.string(), expected.as_bytes(), "{base} + {rel}");
        // Test the convenience wrapper too.
        assert_eq!(u.parse(rel).unwrap(), url);
        // Ensure Opaque resets the URL.
        assert_eq!(u.resolve_reference(&opaque), opaque);
        assert_eq!(u.parse("scheme:opaque").unwrap(), opaque);
    }
}

#[test]
fn nil_user() {
    let u = parse("http://foo.com/").unwrap();
    assert!(u.user.is_none());
    // Go's nil user is distinct from both an empty user and an empty password.
    let empty = parse("http://@foo.com/").unwrap().user.unwrap();
    assert_eq!(empty.username(), b"");
    assert_eq!(empty.password(), None);
    assert_eq!(empty.string(), b"");
    let with_password = parse("http://:@foo.com/").unwrap().user.unwrap();
    assert_eq!(with_password.password(), Some(b"".as_slice()));
    assert_eq!(with_password.string(), b":");
}

#[test]
fn invalid_user_password() {
    assert_eq!(parse("http://user^:passwo^rd@foo.com/").unwrap_err().err, "net/url: invalid userinfo");
}

#[test]
fn reject_control_characters() {
    for s in ["http://foo.com/?foo\nbar", "http\r://foo.com/", "http://foo\x7f.com/"] {
        assert_eq!(parse(s).unwrap_err().err, "net/url: invalid control character in URL");
    }
    // But don't reject non-ASCII CTLs, at least for now:
    assert!(parse(b"http://foo.com/ctl\x80").is_ok());
}

#[test]
fn parse_error_context() {
    // The fragment is excluded unless it is the source of the error.
    let bad_path = parse(b"bad%xy#\xff").unwrap_err();
    assert_eq!(bad_path.op, "parse");
    assert_eq!(bad_path.url, b"bad%xy");
    assert_eq!(bad_path.to_string(), r#"parse "bad%xy": invalid URL escape "%xy""#);
    assert_eq!(parse(b"ok#%\xff").unwrap_err().to_string(), r#"parse "ok#%\xff": invalid URL escape "%\xff""#);
}

#[test]
fn opaque_reference_without_scheme() {
    // This case is possible when the reference is constructed by hand.
    let base = parse("http://user@host/dir?a#b").unwrap();
    let reference = URL { opaque: b"data".to_vec(), path: b"ignored".to_vec(), ..Default::default() };
    let resolved = base.resolve_reference(&reference);
    assert_eq!(resolved, URL { scheme: "http".into(), opaque: b"data".to_vec(), ..Default::default() });
    assert_eq!(base.string(), b"http://user@host/dir?a#b");
    assert_eq!(reference.path, b"ignored");
}

#[test]
fn star_request() {
    // Issue 11202
    let star = parse("*").unwrap();
    assert_eq!(star.escaped_path().as_ref(), b"*");
    assert_eq!(star.string(), b"*");
}
