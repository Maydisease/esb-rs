//! The handler is private. To also compare every line to the pinned Go
//! package, run ESBUILD_SERVE_ORACLE=1 cargo test -p esbuild_api --lib go_http.
//! The Go overlay leaves the reference checkout untouched. Normal cargo test
//! replays the transcript against its golden hash without requiring Go.

use super::*;

#[test]
fn go_http() {
    use std::fmt::Write;
    let h = handler(options());
    let mut transcript = String::new();
    for method in ["GET", "HEAD", "OPTIONS"] {
        for path in [
            "/",
            "/blank",
            "/a.unknown",
            "/a.js",
            "/dist/a.js",
            "/dist",
            "/dist/",
            "/dist/nested",
            "/sub",
            "/sub/",
            "/list/",
            "/oops",
            "/favicon.ico",
            "/a%5Cb",
            "/../../a.js",
        ] {
            for origin in ["abc", "abbc", "abXbc", "http://ok"] {
                for range in [
                    "",
                    "bytes=0-0",
                    "bytes=0-1",
                    "bytes=2-3",
                    "bytes=0-6",
                    "bytes=0-7",
                    "bytes=2-1",
                    "bytes=0-",
                    "bytes=-1",
                ] {
                    let raw = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nRange: {range}\r\nOrigin: {origin}\r\nAccept-Encoding: br, gzip;q=0\r\n\r\n");
                    let req = http::read_request(&mut raw.as_bytes(), "192.0.2.1:1234").unwrap();
                    let res = h.serve_http(&req);
                    write!(transcript, "{}\t", res.status).unwrap();
                    for key in [
                        "Content-Type",
                        "Content-Length",
                        "Content-Range",
                        "Content-Encoding",
                        "Location",
                        "Access-Control-Allow-Origin",
                    ] {
                        if let Some((_, value)) = res.headers.iter().find(|(k, _)| *k == key) {
                            transcript.push_str(value);
                        }
                        transcript.push('\t');
                    }
                    let body = if method == "HEAD" { &[][..] } else { &res.body };
                    writeln!(transcript, "{}", strconv::quote(body)).unwrap();
                }
            }
        }
    }
    assert_eq!(transcript.lines().count(), 1620);
    if std::env::var_os("ESBUILD_SERVE_ORACLE").is_some() {
        let go = go_transcript();
        assert_eq!(go.lines().count(), transcript.lines().count());
        for (i, (got, want)) in transcript.lines().zip(go.lines()).enumerate() {
            assert_eq!(got, want, "Go HTTP transcript line {}", i + 1);
        }
    }
    assert_eq!(xxhash::sum64(transcript.as_bytes()), 0x71e5a0b41fe8ab58);
}

fn go_transcript() -> String {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/esbuild").canonicalize().unwrap();
    let tmp = std::env::temp_dir().join(format!("esbuild-serve-oracle-{}", std::process::id()));
    std::fs::create_dir(&tmp).unwrap();
    let file = tmp.join("serve_test.go");
    let overlay = tmp.join("overlay.json");
    let out = tmp.join("serve.tsv");
    std::fs::write(&file, GO).unwrap();
    let quote =
        |path: &std::path::Path| String::from_utf8(helpers::quote_for_json(&fs::os_bytes(path.into()), false)).unwrap();
    let replacement =
        format!("{{\"Replace\":{{{}:{}}}}}", quote(&root.join("pkg/api/zz_serve_oracle_test.go")), quote(&file));
    std::fs::write(&overlay, replacement).unwrap();
    let status = std::process::Command::new("go")
        .current_dir(root)
        .env("ORACLE_OUT", &out)
        .args(["test", "-overlay"])
        .arg(overlay)
        .args(["-count=1", "-timeout=60s", "-run", "^TestZZServe$", "./pkg/api"])
        .status()
        .unwrap();
    let transcript = std::fs::read_to_string(out);
    std::fs::remove_dir_all(tmp).unwrap();
    assert!(status.success());
    transcript.unwrap()
}

const GO: &str = r#"
package api

import (
	"fmt"
	"github.com/evanw/esbuild/internal/fs"
	"net/http/httptest"
	"os"
	"testing"
)

func TestZZServe(t *testing.T) {
	f, err := os.Create(os.Getenv("ORACLE_OUT"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	h := apiHandler{absOutputDir: "/root/dist", outdirPathPrefix: "dist", servedir: "/root",
		corsOrigin: []string{"ab*bc", "http://ok"},
		fs: fs.MockFS(map[string]string{"/root/blank": "", "/root/a.unknown": "\x89PNG\r\n\x1a\n12345", "/root/a.js": "console",
			"/root/sub/index.html": "disk", "/root/index.html": "root file", "/root/dist/a.js": "obsolete", "/root/dist/index.txt": "static",
			"/root/list/z": "z", "/root/list/a&b/x": "x", "/root/list/a<\"'&>": "escaped"}, fs.MockUnix, "/"),
		rebuild: func() BuildResult {
			return BuildResult{OutputFiles: []OutputFile{
				{Path: "/root/dist/a.js", Contents: []byte("virtual")},
				{Path: "/root/dist/nested/index.html", Contents: []byte("virtual html")},
				{Path: "/root/dist/nested/link/z", Contents: []byte("z")},
			}}
		}}
	for _, method := range []string{"GET", "HEAD", "OPTIONS"} {
		for _, path := range []string{"/", "/blank", "/a.unknown", "/a.js", "/dist/a.js", "/dist", "/dist/", "/dist/nested", "/sub", "/sub/", "/list/", "/oops", "/favicon.ico", "/a%5Cb", "/../../a.js"} {
			for _, origin := range []string{"abc", "abbc", "abXbc", "http://ok"} {
				for _, rng := range []string{"", "bytes=0-0", "bytes=0-1", "bytes=2-3", "bytes=0-6", "bytes=0-7", "bytes=2-1", "bytes=0-", "bytes=-1"} {
					req := httptest.NewRequest(method, "http://localhost"+path, nil)
					req.Header.Set("Range", rng)
					req.Header.Set("Origin", origin)
					req.Header.Set("Accept-Encoding", "br, gzip;q=0")
					res := httptest.NewRecorder()
					h.ServeHTTP(res, req)
					fmt.Fprintf(f, "%d\t", res.Code)
					for _, key := range []string{"Content-Type", "Content-Length", "Content-Range", "Content-Encoding", "Location", "Access-Control-Allow-Origin"} {
						fmt.Fprintf(f, "%s\t", res.Header().Get(key))
					}
					fmt.Fprintf(f, "%q\n", res.Body.Bytes())
				}
			}
		}
	}
}
"#;
