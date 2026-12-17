package main

import (
	"net/url"
	"strings"

	"github.com/evanw/esbuild/internal/fs"
	"github.com/evanw/esbuild/internal/helpers"
)

func fileURLCases() {
	unix := fs.MockFS(nil, fs.MockUnix, "/work")
	windows := fs.MockFS(nil, fs.MockWindows, "C:\\work")
	check := func(kind, input string, u *url.URL) {
		emit(kind, h(input), h(u.Path), h(u.String()),
			h(helpers.FilePathFromFileURL(unix, u)), h(helpers.FilePathFromFileURL(windows, u)), b(helpers.IsFileURL(u)))
	}

	for _, root := range []string{"", "/", "//", "\\", "\\\\server\\share\\", "C:", "C:\\", "/D:/", "a/b/", "../", "a\\b/"} {
		for _, name := range []string{"", ".", "..", "/", "a.js.map", "a b%20", "#x?y", "雪/🌏", "x\xff", "a\x00b", "\\x\\", "/a//b/", "file://x", "%2f"} {
			path := root + name
			check("filepath", path, helpers.FileURLFromFilePath(path))
		}
	}

	for _, prefix := range []string{"file:", "FILE:", "file://", "file://localhost", "file://LOCALHOST", "file://localhost:80", "file://server", "file://u:p@localhost", "https://localhost", "", "//host"} {
		for _, path := range []string{"", "/", "/a%2Fb", "/%FF", "/%E0%A4", "/C:/dir/x", "//server/share/", "/a%20b", "/./x/../y", "/foo\\bar", "/雪", "/%00", "/x+%23%3f"} {
			for _, suffix := range []string{"", "?", "?x=1#f", "#%2f"} {
				raw := prefix + path + suffix
				u, err := url.Parse(raw)
				if err != nil {
					panic(err)
				}
				check("fileurl", raw, u)
			}
		}
	}
	for _, raw := range []string{"file:opaque", "relative/path", "C:\\windows", "file://localhost", "file://user@/", "file:/" + strings.Repeat("dir/", 1024)} {
		u, err := url.Parse(raw)
		if err != nil {
			panic(err)
		}
		check("fileurl", raw, u)
	}
}
