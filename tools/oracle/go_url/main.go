// Golden data for the Rust port of net/url. Run tools/run_oracle.sh go_url.
// URL components and errors are hex-encoded because Go strings can be arbitrary bytes.
package main

import (
	"bufio"
	"encoding/hex"
	"fmt"
	"net/url"
	"os"
	"strings"
)

var out = bufio.NewWriter(os.Stdout)

func h(s string) string     { return hex.EncodeToString([]byte(s)) }
func emit(fields ...string) { fmt.Fprintln(out, strings.Join(fields, "\t")) }

func result(s string, err error) string {
	if err != nil {
		return "!" + h(err.Error())
	}
	return "+" + h(s)
}

func escapeCases() {
	check := func(s string) {
		emit("escape", h(s), url.PathEscape(s), url.QueryEscape(s), result(url.PathUnescape(s)), result(url.QueryUnescape(s)))
	}
	for _, s := range []string{"", "one two", "%", "%a", "%ggg", "a+b%20c", "你好\xff", "%高", strings.Repeat("%2F+ ", 128)} {
		check(s)
	}
	for i := 0; i < 256; i++ {
		c := string([]byte{byte(i)})
		check(c)
		check(fmt.Sprintf("a+%%%02xb", i))
		check("%" + c + "f")
		check("x%0" + c + "xyz")
	}
}

func main() {
	defer out.Flush()
	escapeCases()
	parseCases()
	resolveCases()
	printCases()
}

func b(value bool) string {
	if value {
		return "1"
	}
	return "0"
}

// Keep absence separate from empty user names and passwords.
func fields(u *url.URL, err error) []string {
	if err != nil {
		return []string{"error", h(err.Error())}
	}
	password, set := u.User.Password()
	return []string{"ok", h(u.Scheme), h(u.Opaque), b(u.User != nil), h(u.User.Username()), b(set), h(password),
		h(u.User.String()), h(u.Host), h(u.Path), h(u.Fragment), h(u.RawQuery), h(u.RawPath), h(u.RawFragment),
		b(u.ForceQuery), b(u.OmitHost), h(u.EscapedPath()), h(u.EscapedFragment()), h(u.String()), b(u.IsAbs())}
}

func parseCases() {
	check := func(s string) { emit(append([]string{"parse", h(s)}, fields(url.Parse(s))...)...) }
	for _, s := range []string{"", "*", "?", "?#", "??", "#", "///", "://", "a://", "a:/", "http://a:1:2", "https://example.com:80:", "a+0.-B://@/",
		"%xy#discard", "foo#%xy", "foo?%xy", ":#%xx", "a\tb#f", "0a:b", "ht tp://foo.com", "file://localhost/C:/file", "mailto:joe@example.com",
		"postgres://a:1,b:2", "postgresql://a:1,b:2", "data:foo%zz?ok#x", "C:\\tmp\\dir", "C:/dir/file", "\\\\srv\\dir", "/a%2fb%2Fc/../d",
		"//%zz@", "//%zz:p@", "//u:%zz@", "//u^:p@bad port/", "//bad^@host", "//a@b:c@d", "http://user:@", "http://:pass@host",
		"//h:" + strings.Repeat("9", 1024), "/" + strings.Repeat("a%2F", 1024), "x?#\x00", "\x7f", "\xff#\xe0\xa4"} {
		check(s)
		emit(append([]string{"request", h(s)}, fields(url.ParseRequestURI(s))...)...)
	}
	// Exercise every byte in each component, including the IPv6 zone.
	for i := 0; i < 256; i++ {
		c := string([]byte{byte(i)})
		pct := fmt.Sprintf("%%%02X", i)
		for _, s := range []string{"//a" + c + "b/", "//a" + pct + "b/", "//u" + c + "@h/", "//[::1%25a" + pct + "]", "/p" + c, "#f" + c, "s:x" + c + "?" + c} {
			check(s)
		}
	}
	for _, ip := range []string{"", ":", "::", "::1", "a", "127.0.0.1", "test.com", "1.", ".1.2.3", "1..2", "2.3", "01.2.3.4", "1.2.3.4.5",
		"1.2.3.256", "::ffff:192.0.2.1", "::ffff:01.2.3.4", "1:127.0.0.1", "1:2:3:4:5:6:192.0.2.1", "::1:2:3:4:5:6:7:1.2.3.4",
		"::ffff:1.2.3.x%25en0", "abcd1::", "0:ab:", "1:2", "ab:x", "a:bz", "a:b::c::d", "1:2:3:4:5:6:7:8:9", "1:2:3:4:5:6:7::8",
		"%25", "::%25", "fe80::1%25Windows%20Ethernet", "fe80::1%25a b", "fe80::1%25%25", "fe80::1%25%00", "::%41%25a", "::%ff", "[::1", "::1]"} {
		check("http://[" + ip + "]:80/")
	}
	// Stable combinations independent of Go's math/rand implementation.
	state := uint32(0x82a527d1)
	pick := func(items ...string) string {
		state ^= state << 13
		state ^= state >> 17
		state ^= state << 5
		return items[int(state%uint32(len(items)))]
	}
	for i := 0; i < 6000; i++ {
		s := pick("", "http:", "hTTpS:", "file:", "C:", "foo+v1.0:", "webpack:", "data:", "mailto:", "1bad:", "postgres:")
		switch i % 3 {
		case 0, 1:
			s += "//" + pick("", "@", "u@", "u:p@", "%41%40:%2f@", "us@r:p@ss@", "bad%2@", ":@", "\xff@") +
				pick("", "a", "example.org:8080", "u:", "a:bad", "[::1]:90", "[::ffff:10.0.0.1]", "[fe80::1%25eth0]", "[::1", "h[::]", "bad host", "中", "%c3%a9", "h%20", "\xff", "a:1,b:2") +
				pick("", "/", "/a/../b", "/%2f/", "/+/:@", "/a b", "/%", "/%g0", "/\n", "//many///", "/C:/file", "/x\xff")
		case 2:
			s += pick("", "a/b", "c:d", "x%zz", "/a/./b", "a@b", "///file", "foo\\bar", "中", "/%2f", "/\xff", "%00")
		}
		s += pick("", "?", "??", "?x+y=1", "?x=%zz", "?x#y", "?\xff") + pick("", "#", "#a", "#[]", "#%", "#x%2F", "#你好", "#\xff", "#abc#def")
		check(s)
	}
}

// Resolve every base/reference pair, including all of RFC 3986 §5.4.
func resolveCases() {
	bases := []string{
		"http://a/b/c/d;p?q", "file:///C:/project/a.js.map", "file://localhost/dir/", "file:/root/x", "http://foo", "https://a:b@host:8080/a?b#f",
		"http://a/b%2Fc/d%2f?x+y#x%2fy", "http://a/a/./b/../c", "http://a//b///c/", "https://[::1]:80", "http://[fe80::1%25en0]/a/",
		"data:x%zz?a#b", "http:opaque?x=y#zzz", "c:\\foo\\bar", "webpack:///src/%E9%9B%AA.ts", "//user@host/name", "//host",
		"a/b", "a/.././b", "/a/b", "", "/", "///a", "?", "?q", "#f", "s:", "a?", "file:///a\xff/b?\xfe#\xf8", "*",
	}
	refs := []string{
		// Normal examples (5.4.1)
		"g:h", "g", "./g", "g/", "/g", "//g", "?y", "g?y", "#s", "g#s", "g?y#s", ";x", "g;x", "g;x?y#s",
		"", ".", "./", "..", "../", "../g", "../..", "../../", "../../g",
		// Abnormal examples (5.4.2)
		"../../../g", "../../../../g", "/./g", "/../g", "g.", ".g", "g..", "..g", "./../g", "./g/.", "g/./h", "g/../h",
		"g;x=1/./y", "g;x=1/../y", "g?y/./x", "g?y/../x", "g#s/./x", "g#s/../x", "http:g",
		// Additional esbuild inputs, non-canonical encodings, invalid references.
		"?", "#", "?#", "?a=b#frag", "%2e/%2E%2e/foo", "a%2fb/../c", "a%2F../b/./c", "../file name.js", "c:\\file", "/C:/dir/test.ts",
		"file:/a", "file:///tmp/x", "//:p@/foo", "//", "///foo", "a///../..", "//user@host/./", "http://x/a/../b", "https:opaque", "data:text/plain,ab%20cd",
		"😀/雪", "\xff/\x80?x#\xff", "x#%2f", "#%41", "./x:y", ".//", "a//b/..", "*", "/%2A", "//h:bad", "%", "x#%xy", "\x00",
	}
	for _, base := range bases {
		u, err := url.Parse(base)
		if err != nil {
			panic(err)
		}
		for _, ref := range refs {
			v, err := url.Parse(ref)
			if err == nil {
				v = u.ResolveReference(v)
			}
			emit(append([]string{"resolve", h(base), h(ref)}, fields(v, err)...)...)
		}
	}
}

// Exercise manually constructed URLs, including stale hints after changing Path or Fragment.
func printCases() {
	for _, decoded := range []string{"", "*", "a:b", "here/a:b", "foo/bar", "?", "#", " ", "[]", "!$&'()*+,;=:@", "\xff", "雪", "a/b", "%"} {
		for _, raw := range []string{"", decoded, "%", "%3F", "%2a", "a%2Fb", "a%3ab", "%20", "a%2fb", "x%2fy", "%ff", "%E9%9B%AA"} {
			u := &url.URL{Path: decoded, RawPath: raw, Fragment: decoded, RawFragment: raw}
			emit(append([]string{"print", h(decoded), h(raw)}, fields(u, nil)...)...)
		}
	}
}
