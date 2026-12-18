use super::*;

#[test]
fn escaping() {
    let input = b"<\"'&>\xff";
    assert_eq!(escape_for_html(input), b"&lt;\"'&amp;&gt;\xff");
    assert_eq!(escape_for_attribute(input), b"&lt;&quot;&apos;&amp;&gt;\xff");
}

#[test]
fn origins_and_hosts() {
    let allowed = ["ab*bc".into(), "http://ok".into()];
    for origin in ["", "abc", "http://OK", "http://bad"] {
        assert_eq!(allowed_origin(origin, &allowed), None);
    }
    for origin in ["abbc", "abXbc", "http://ok"] {
        assert_eq!(allowed_origin(origin, &allowed), Some(origin));
    }
    assert_eq!(allowed_origin("https://test", &["*".into()]), Some("*"));
    assert_eq!(allowed_origin("", &["*".into()]), None);
    for (input, output) in [
        ("localhost:9000", "localhost"),
        ("[::1]:80", "::1"),
        ("[::1]", "[::1]"),
        ("::1", "::1"),
        ("host:", "host"),
        ("bad:host:1", "bad:host:1"),
        ("[bad:1", "[bad:1"),
    ] {
        assert_eq!(host_without_port(input), output);
    }
}

#[test]
fn error_limit() {
    for n in [0, 1, 4, 5, 6, 7] {
        let errors = vec![Message { text: "oops".into(), ..Default::default() }; n];
        let mut expected = "✘ [ERROR] oops\n\n".repeat(n.min(5));
        if n > 5 {
            expected.push_str(&format!("5 out of {n} errors shown\n"));
        }
        assert_eq!(String::from_utf8(errors_to_string(&errors)).unwrap(), expected);
    }
}

use crate::{CORSOptions, OutputFile};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;

fn context(slot: &mut Option<Arc<ApiHandler>>) -> ServeContext<'_> {
    let fs = fs::mock_fs(
        [
            ("/root/blank", &b""[..]),
            ("/root/a.unknown", b"\x89PNG\r\n\x1a\n12345"),
            ("/root/a.js", b"console"),
            ("/root/zero", b"x"),
            ("/root/sub/index.html", b"disk"),
            ("/root/index.html", b"root file"),
            ("/root/dist/a.js", b"obsolete"),
            ("/root/dist/index.txt", b"static"),
            ("/root/keys/KEY", b"secret"),
            ("/root/keys/cert", b"secret"),
            ("/root/list/z", b"z"),
            ("/root/list/a&b/x", b"x"),
            ("/root/list/a<\"'&>", b"escaped"),
        ],
        fs::MockUnix,
        b"/",
    );
    ServeContext {
        did_dispose: false,
        handler: slot,
        real_fs: fs,
        entry_points: 1,
        write_to_stdout: false,
        abs_output_dir: b"/root/dist".to_vec(),
        public_path: "/assets/".into(),
        log_options: logger::OutputOptions { log_level: logger::LevelSilent, ..Default::default() },
        rebuild: Arc::new(|| BuildResult {
            output_files: [("a.js", "virtual"), ("nested/index.html", "virtual html"), ("nested/link/z", "z")]
                .into_iter()
                .map(|(path, text)| OutputFile {
                    path: format!("/root/dist/{path}"),
                    contents: text.as_bytes().to_vec(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }),
    }
}

fn options() -> ServeOptions {
    ServeOptions {
        host: "127.0.0.1".into(),
        servedir: "/root".into(),
        cors: CORSOptions { origin: vec!["ab*bc".into(), "http://ok".into()] },
        ..Default::default()
    }
}

fn handler(options: ServeOptions) -> Arc<ApiHandler> {
    let mut h = prepare(&context(&mut None), options).unwrap();
    h.hosts.push("127.0.0.1".into());
    Arc::new(h)
}

fn request(h: &Arc<ApiHandler>, method: &str, path: &str, headers: &str) -> (String, Vec<u8>) {
    let input = format!("{method} {path} HTTP/1.1\r\nHost: localhost:8000\r\n{headers}\r\n");
    let mut output = Vec::new();
    http::serve_connection(input.as_bytes(), &mut output, "127.0.0.1:45678", &|r| h.serve_http(r), || false).unwrap();
    split_response(&output)
}

fn split_response(bytes: &[u8]) -> (String, Vec<u8>) {
    let i = bytes.windows(4).position(|window| window == b"\r\n\r\n").unwrap();
    (String::from_utf8(bytes[..i + 2].to_vec()).unwrap(), bytes[i + 4..].to_vec())
}

#[test]
fn ranges() {
    for n in 0..=6 {
        for i in 0..=7 {
            for j in 0..=7 {
                let expected = (i < n && j < n).then_some((i, j + 1));
                assert_eq!(parse_range_header(&format!("bytes={i}-{j}"), n), expected);
            }
        }
    }
    assert_eq!(parse_range_header("bytes=00-01", 2), Some((0, 2)));
    for h in [
        "",
        "bytes=-1",
        "bytes=1-",
        "bytes=1-2,4-5",
        "bytes=0-/",
        "bytes=0-:",
        "bytes=+1-2",
        "bytes=9- 9",
        "bytes=0-1844674407370955161599",
        "bytes=１-２",
        "Bytes=1-2",
    ] {
        assert_eq!(parse_range_header(h, 10), None, "{h}");
    }
    assert_eq!(parse_range_header("bytes=9-9", 10), Some((9, 10)));
}

#[test]
fn go_directory_listings() {
    // xxhash.Sum64(respondWithDirList(...)) from the pinned pkg/api.
    let dirs = Entries::from([b"z".to_vec(), b"a&b".to_vec()]);
    let files = Entries::from([b"<\"'&>\xff".to_vec(), b"file".to_vec()]);
    for (path, hash) in [
        (b"".as_slice(), 0x611548289921cbc1),
        (b"a", 0xb430b90ede85a195),
        (b"a/\"'&<>", 0x39104c78bcbe4afd),
        (b"\xff", 0x28490def9efdc536),
    ] {
        let actual = respond_with_dir_list(path, &dirs, &files);
        assert_eq!(xxhash::sum64(&actual), hash, "{}", String::from_utf8_lossy(&actual));
    }
}

#[test]
fn overlay_index_fallback_and_listing() {
    let h = handler(options());
    for (path, body) in [
        ("/", "root file"),
        ("/sub/", "disk"),
        ("/dist/a.js", "virtual"),
        ("/dist/index.txt", "static"),
        ("/dist/nested", "virtual html"),
        ("/dist/nested/", "virtual html"),
        ("/dist/nested/index.html", "virtual html"),
        ("/dist/%2e%2e/../a.js?q=xxx", "console"),
        ("//sub//../%61.js", "console"),
        ("/list/a%3C%22%27%26%3E", "escaped"),
        ("/blank", ""),
    ] {
        let (headers, bytes) = request(&h, "GET", path, "");
        assert!(headers.starts_with("HTTP/1.1 200 "), "{headers}");
        assert!(headers.contains(&format!("Content-Length: {}\r\n", body.len())));
        assert_eq!(bytes, body.as_bytes(), "{path}");
        let (headers, bytes) = request(&h, "HEAD", path, "");
        assert!(headers.contains(&format!("Content-Length: {}\r\n", body.len())));
        assert!(bytes.is_empty());
    }
    for path in ["/sub", "/dist", "/list"] {
        let (headers, body) = request(&h, "GET", path, "");
        assert!(headers.starts_with("HTTP/1.1 302 Found\r\n"));
        assert!(headers.contains(&format!("Location: {path}/\r\n")));
        assert!(body.is_empty());
    }
    let (_, listing) = request(&h, "GET", "/dist/", "");
    assert_eq!(
        listing,
        respond_with_dir_list(
            b"dist",
            &Entries::from([b"nested".to_vec()]),
            &Entries::from([b"a.js".to_vec(), b"index.txt".to_vec()])
        )
    );
    let (headers, listing) = request(&h, "GET", "/list/", "");
    assert!(headers.contains("Content-Type: text/html; charset=utf-8"));
    assert_eq!(
        listing,
        respond_with_dir_list(
            b"list",
            &Entries::from([b"a&b".to_vec()]),
            &Entries::from([b"z".to_vec(), b"a<\"'&>".to_vec()])
        )
    );
    let fallback = handler(ServeOptions { fallback: "/root/sub/index.html".into(), ..options() });
    for path in ["/client/route", "/list/", "/favicon.ico"] {
        assert_eq!(request(&fallback, "GET", path, "").1, b"disk");
    }
    assert_eq!(request(&fallback, "GET", "/dist/a.js", "").1, b"virtual");
    let virtual_only = handler(ServeOptions { servedir: String::new(), ..options() });
    assert_eq!(request(&virtual_only, "GET", "/a.js", "").1, b"virtual");
}

#[test]
fn go_mime_and_partial_content() {
    let h = handler(options());
    for (path, mime) in [
        ("/a.js", "text/javascript; charset=utf-8"),
        ("/dist/a.js", "text/javascript; charset=utf-8"),
        ("/blank", "text/plain; charset=utf-8"),
        ("/", "text/html; charset=utf-8"),
        ("/a.unknown", "image/png"),
    ] {
        let (headers, _) = request(&h, "GET", path, "");
        assert!(headers.contains(&format!("Content-Type: {mime}\r\n")), "{headers}");
    }
    for (range, expected) in [("0-0", "v"), ("0-1", "vi"), ("0-6", "virtual"), ("6-6", "l")] {
        let (headers, bytes) = request(&h, "GET", "/dist/a.js", &format!("Range: bytes={range}\r\n"));
        assert!(headers.starts_with("HTTP/1.1 206 "));
        assert!(headers.contains(&format!("Content-Range: bytes {range}/7\r\n")));
        assert_eq!(bytes, expected.as_bytes());
    }
    for range in ["2-1", "2-0", "0-7", "-1", "0-", "0-1,4-5"] {
        let (headers, bytes) = request(&h, "GET", "/dist/a.js", &format!("Range: bytes={range}\r\n"));
        assert!(headers.starts_with("HTTP/1.1 200 "), "{range}");
        assert_eq!(bytes, b"virtual");
    }
    let (headers, body) = request(&h, "GET", "/a.unknown", "Range: bytes=2-3\r\n");
    assert!(headers.contains("Content-Range: bytes 2-3/13\r\n"));
    assert!(headers.contains("Content-Type: image/png\r\n"));
    assert_eq!(body, b"NG");
    for (n, expected) in [(511, 511), (512, 512), (513, 512)] {
        assert_eq!(sniff_limit(n), expected);
        let mut data = vec![b'a'; n];
        data[n.min(512) - 1] = 0;
        let mut slot = None;
        let mut ctx = context(&mut slot);
        ctx.real_fs = fs::mock_fs([("/root/blob", data)], fs::MockUnix, b"/");
        let h = Arc::new(prepare(&ctx, options()).unwrap());
        let (headers, body) = request(&h, "GET", "/blob", "Range: bytes=2-2\r\n");
        assert!(headers.contains("Content-Type: application/octet-stream\r\n"));
        assert_eq!(body, b"a");
    }
}

#[test]
fn methods_cors_host_and_callback() {
    let (tx, rx) = mpsc::channel();
    let h = handler(ServeOptions { on_request: Some(Arc::new(move |args| tx.send(args).unwrap())), ..options() });
    for (method, url, path, status, body) in [
        ("GET", "/not%20found?a=b", "/not found", 404, "404 - Not Found"),
        ("GET", "/a%5Cb", "/a\\b", 400, "400 - Bad Request"),
        ("OPTIONS", "/", "/", 404, "404 - Not Found"),
        ("POST", "/a.js", "/a.js", 404, "404 - Not Found"),
        ("HEAD", "/missing", "/missing", 404, ""),
        ("GET", "http://bad.example:123/a", "/a", 403, "403 - Forbidden: The host \"bad.example\" is not allowed"),
        ("GET", "http://127.0.0.1/a.js", "/a.js", 200, "console"),
    ] {
        let (headers, actual) = request(&h, method, url, "Origin: abbc\r\n");
        assert!(headers.starts_with(&format!("HTTP/1.1 {status} ")), "{headers}");
        assert!(headers.contains("Access-Control-Allow-Origin: abbc\r\n"));
        assert_eq!(actual, body.as_bytes());
        let args = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!((args.method.as_str(), args.path.as_str(), args.status), (method, path, status));
        assert_eq!(args.remote_address, "127.0.0.1:45678");
        assert!(args.time_in_ms >= 0);
    }
    let h = handler(options());
    assert!(!request(&h, "GET", "/", "Origin: abc\r\n").0.contains("Access-Control"));
    assert!(request(&h, "GET", "/", "Origin: http://ok\r\n").0.contains("Access-Control-Allow-Origin: http://ok"));
    let h = handler(ServeOptions { cors: CORSOptions { origin: vec!["*".into()] }, ..options() });
    assert!(request(&h, "GET", "/", "Origin: http://bad\r\n").0.contains("Access-Control-Allow-Origin: *"));
    assert!(!request(&h, "GET", "/", "").0.contains("Access-Control"));
}

#[test]
fn favicon_and_build_errors() {
    let h = handler(options());
    for encoding in ["gzip", "br, gzip;q=0, deflate"] {
        let (headers, bytes) = request(&h, "GET", "/favicon.ico", &format!("Accept-Encoding: {encoding}\r\n"));
        assert_eq!(bytes, crate::favicon::FAVICON_ICO_GZ);
        assert!(headers.contains("Content-Encoding: gzip\r\n"));
        assert!(headers.contains("Content-Type: image/vnd.microsoft.icon\r\n"));
    }
    assert!(request(&h, "GET", "/favicon.ico", "").0.starts_with("HTTP/1.1 404 "));
    assert!(request(&h, "HEAD", "/favicon.ico", "Accept-Encoding: gzip\r\n").0.starts_with("HTTP/1.1 404 "));
    let mut slot = None;
    let mut ctx = context(&mut slot);
    ctx.rebuild = Arc::new(|| BuildResult {
        errors: vec![Message { text: "oops".into(), ..Default::default() }],
        ..Default::default()
    });
    let h = Arc::new(prepare(&ctx, options()).unwrap());
    for method in ["GET", "HEAD"] {
        let (headers, bytes) = request(&h, method, "/a.js", "");
        assert!(headers.starts_with("HTTP/1.1 503 Service Unavailable"));
        assert_eq!(bytes, if method == "HEAD" { "" } else { "✘ [ERROR] oops\n\n" }.as_bytes());
    }
}

#[test]
fn validation_and_tls_files() {
    let mut slot = None;
    let mut ctx = context(&mut slot);
    ctx.did_dispose = true;
    assert_eq!(serve_impl(ctx, options()).unwrap_err().to_string(), "Cannot serve a disposed context");
    let mut slot = Some(handler(options()));
    assert_eq!(
        serve_impl(context(&mut slot), options()).unwrap_err().to_string(),
        "Serve mode has already been enabled"
    );
    for (keyfile, certfile) in [("key", ""), ("", "cert")] {
        let op = ServeOptions { keyfile: keyfile.into(), certfile: certfile.into(), ..options() };
        assert_eq!(
            serve_impl(context(&mut None), op).unwrap_err().to_string(),
            "Must specify both key and certificate for HTTPS"
        );
    }
    let op = ServeOptions { cors: CORSOptions { origin: vec!["*x*".into()] }, ..options() };
    assert_eq!(serve_impl(context(&mut None), op).unwrap_err().to_string(), "Invalid origin: *x*");
    for (n, what) in [(1, "an entry point"), (2, "entry points")] {
        let mut slot = None;
        let mut ctx = context(&mut slot);
        ctx.entry_points = n;
        ctx.write_to_stdout = true;
        assert_eq!(
            serve_impl(ctx, options()).unwrap_err().to_string(),
            format!("Cannot serve {what} without an output path")
        );
    }
    let mut slot = None;
    let mut ctx = context(&mut slot);
    ctx.entry_points = 0;
    ctx.write_to_stdout = true;
    assert!(prepare(&ctx, options()).unwrap().outdir_path_prefix.is_empty());
    ctx.entry_points = 1;
    ctx.write_to_stdout = false;
    for path in ["/", "/roots"] {
        ctx.abs_output_dir = path.as_bytes().to_vec();
        assert!(prepare(&ctx, options()).err().unwrap().to_string().contains("must be contained"));
    }
    ctx.abs_output_dir = b"/root".to_vec();
    assert!(prepare(&ctx, options()).unwrap().outdir_path_prefix.is_empty());

    let mut op = ServeOptions { keyfile: "/root/keys/KEY".into(), certfile: "/root/keys/cert".into(), ..options() };
    let h = handler(op.clone());
    for path in ["/keys/KEY", "/keys/cert", "/keys/key"] {
        assert_eq!(request(&h, "GET", path, "").1, b"403 - Forbidden");
    }
    assert_eq!(request(&h, "GET", "/keys/", "").1, respond_with_dir_list(b"keys", &Entries::new(), &Entries::new()));
    assert_eq!(
        serve_impl(ctx, op.clone()).unwrap_err().to_string(),
        "tls: failed to find any PEM data in certificate input"
    );
    op.keyfile.push('x');
    assert!(serve_impl(context(&mut None), op).unwrap_err().to_string().contains("no such file"));
}

#[test]
fn urls_and_prefixes() {
    let hosts = ["127.0.0.1".into(), "::1".into(), "example.test".into()];
    assert_eq!(format_urls(&hosts, 8000,false,logger::Colors::default()),
        "\n > Local:   http://127.0.0.1:8000/\n > Local:   http://[::1]:8000/\n > Network: http://example.test:8000/\n\n");
    assert_eq!(
        format_urls(&hosts[..1], 65535, true, logger::Colors::default()),
        "\n > Local: https://127.0.0.1:65535/\n\n"
    );
    for (path, prefix, expected) in
        [("a", "", "a"), ("/root", "/root", ""), ("C:\\x\\y", "C:\\", "x\\y"), ("/root/a", "/root", "a")]
    {
        assert_eq!(strip_dir_prefix(path.as_bytes(), prefix.as_bytes(), b"\\/"), Some(expected.as_bytes()));
    }
    assert_eq!(strip_dir_prefix(b"/roots", b"/root", b"/"), None);
}

fn hashes(items: &[(&str, &str)]) -> Hashes {
    items.iter().map(|(path, hash)| (path.as_bytes().to_vec(), (*hash).to_owned())).collect()
}

fn before() -> Hashes {
    hashes(&[("/root/dist/a.js", "1"), ("/root/dist/old", "2"), ("/root/dist/unchanged", "1")])
}
fn after() -> Hashes {
    hashes(&[
        ("/root/dist/a.js", "2"),
        ("/root/dist/z", "2"),
        ("/root/dist/a<\"", "3"),
        ("/root/dist/unchanged", "1"),
        ("/root/distx/bad", "1"),
    ])
}

// Exact frames from pkg/api.apiHandler.broadcastBuildResult.
const INITIAL: &str = "event: change\ndata: {\"added\":[\"/assets/dist/a.js\",\"/assets/dist/old\",\"/assets/dist/unchanged\"],\"removed\":[],\"updated\":[]}\n\n";
const DIFF: &str = "event: change\ndata: {\"added\":[\"/assets/dist/a<\\\"\",\"/assets/dist/z\"],\"removed\":[\"/assets/dist/old\"],\"updated\":[\"/assets/dist/a.js\"]}\n\n";

#[test]
fn go_hash_diff() {
    let h = handler(options());
    let s = h.subscribe();
    let ok = BuildResult::default();
    h.broadcast_build_result(&ok, &before());
    assert_eq!(&*s.receiver.try_recv().unwrap(), INITIAL);
    h.broadcast_build_result(&ok, &before());
    h.broadcast_build_result(&BuildResult { errors: vec![Message::default()], ..Default::default() }, &Hashes::new());
    assert!(s.receiver.try_recv().is_err());
    h.broadcast_build_result(&ok, &after());
    assert_eq!(&*s.receiver.try_recv().unwrap(), DIFF);
    drop(s);
    assert!(h.events.lock().unwrap().active_streams.is_empty());
    for (public, url) in [("", "/dist/k/f"), ("/cdn", "/cdn/dist/k/f"), ("https://host/", "https://host/dist/k/f")] {
        let mut slot = None;
        let mut ctx = context(&mut slot);
        ctx.public_path = public.into();
        let h = Arc::new(prepare(&ctx, options()).unwrap());
        let s = h.subscribe();
        h.broadcast_build_result(&ok, &hashes(&[("/root/dist\\k\\f", "one")]));
        assert_eq!(
            &*s.receiver.try_recv().unwrap(),
            format!("event: change\ndata: {{\"added\":[\"{url}\"],\"removed\":[],\"updated\":[]}}\n\n")
        );
    }
}

trait Duplex: Read + Write {}
impl<T: Read + Write> Duplex for T {}

// Prefer a real ephemeral loopback listener. In sandboxes that explicitly
// deny bind(2), exercise the identical HTTP reader/writer over a socket pair.
struct Live {
    handler: Arc<ApiHandler>,
    port: Option<u16>,
    workers: Vec<std::thread::JoinHandle<()>>,
}

impl Live {
    fn new() -> Self {
        let mut slot = None;
        let ctx = context(&mut slot);
        let opts = options();
        let port = match TcpListener::bind(("127.0.0.1", 0)) {
            #[cfg(unix)]
            Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
                eprintln!("loopback bind denied ({err}), using UnixStream::pair");
                slot = Some(handler(opts));
                None
            }
            result => {
                drop(result.unwrap());
                let result = serve_impl(ctx, opts).unwrap();
                assert_ne!(result.port, 0);
                assert_eq!(result.hosts, ["127.0.0.1"]);
                Some(result.port)
            }
        };
        Self { handler: slot.unwrap(), port, workers: vec![] }
    }

    fn connect(&mut self) -> BufReader<Box<dyn Duplex>> {
        let timeout = Some(Duration::from_secs(5));
        if let Some(port) = self.port {
            let socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
            socket.set_read_timeout(timeout).unwrap();
            return BufReader::new(Box::new(socket));
        }
        #[cfg(unix)]
        {
            let (client, server) = std::os::unix::net::UnixStream::pair().unwrap();
            client.set_read_timeout(timeout).unwrap();
            let h = self.handler.clone();
            self.workers.push(std::thread::spawn(move || {
                http::serve_connection(
                    BufReader::new(&server),
                    &server,
                    "127.0.0.1:45678",
                    &|r| h.serve_http(r),
                    || false,
                )
                .unwrap();
            }));
            BufReader::new(Box::new(client))
        }
        #[cfg(not(unix))]
        unreachable!()
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.handler.stop();
        for worker in self.workers.drain(..) {
            worker.join().unwrap();
        }
    }
}

fn chunk(reader: &mut impl BufRead) -> String {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let n = usize::from_str_radix(line.trim_end(), 16).unwrap();
    let mut buf = vec![0; n + 2];
    reader.read_exact(&mut buf).unwrap();
    assert_eq!(&buf[n..], b"\r\n");
    String::from_utf8(buf[..n].to_vec()).unwrap()
}

#[test]
fn live_http_and_sse_shutdown() {
    let mut live = Live::new();
    for (url, expected) in
        [("/dist/a.js", "virtual"), ("/sub/", "disk"), ("/../a.js", "console"), ("/missing", "404 - Not Found")]
    {
        let mut client = live.connect();
        write!(client.get_mut(), "GET {url} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nOrigin: abbc\r\n\r\n")
            .unwrap();
        let mut bytes = vec![];
        client.read_to_end(&mut bytes).unwrap();
        let (headers, body) = split_response(&bytes);
        assert!(headers.contains("Access-Control-Allow-Origin: abbc\r\n"));
        assert_eq!(body, expected.as_bytes());
    }
    let ok = BuildResult::default();
    live.handler.broadcast_build_result(&ok, &before());
    let mut clients = [live.connect(), live.connect()];
    for client in &mut clients {
        client
            .get_mut()
            .write_all(b"GET /esbuild HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n")
            .unwrap();
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(client.read_line(&mut headers).unwrap(), 0);
        }
        for value in [
            "HTTP/1.1 200 OK",
            "Connection: keep-alive",
            "Content-Type: text/event-stream",
            "Cache-Control: no-cache",
            "Transfer-Encoding: chunked",
        ] {
            assert!(headers.contains(value), "{headers}");
        }
        assert_eq!(chunk(client), "retry: 500\n");
    }
    live.handler.broadcast_build_result(&ok, &after());
    for client in &mut clients {
        assert_eq!(chunk(client), DIFF);
    }
    live.handler.stop();
    for client in &mut clients {
        let mut end = Vec::new();
        client.read_to_end(&mut end).unwrap();
        assert!(end.is_empty() || end == b"0\r\n\r\n");
    }
    assert!(live.handler.events.lock().unwrap().active_streams.is_empty());
    assert!(live.handler.rebuild().output_files.is_empty());
    if let Some(port) = live.port {
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    }
}

#[test]
fn live_https_and_tls_errors() {
    use rustls_pki_types::pem::PemObject;
    use rustls_pki_types::{CertificateDer, ServerName};

    const CERT_PEM: &[u8] = b"\
-----BEGIN CERTIFICATE-----\n\
MIIBkDCCATagAwIBAgIUFY1qMV138gKkZgjSvaGSzgRkn3MwCgYIKoZIzj0EAwIw\n\
FDESMBAGA1UEAwwJMTI3LjAuMC4xMCAXDTI2MTIxODAxNTM1OFoYDzIxMjYxMTI0\n\
MDE1MzU4WjAUMRIwEAYDVQQDDAkxMjcuMC4wLjEwWTATBgcqhkjOPQIBBggqhkjO\n\
PQMBBwNCAASoz3oMK7+PbWjW1xpUlKgDY5tNjisR+AIFrKTg4U2SXOWtGlj7ImTD\n\
83uFGXm0RHladUXICcXJ5yIIPlhv/wN3o2QwYjAdBgNVHQ4EFgQUlMy5dXUJIKBo\n\
KuLA0mAAVRU6WWswHwYDVR0jBBgwFoAUlMy5dXUJIKBoKuLA0mAAVRU6WWswDwYD\n\
VR0TAQH/BAUwAwEB/zAPBgNVHREECDAGhwR/AAABMAoGCCqGSM49BAMCA0gAMEUC\n\
ICje1Hz/9YKi1OM3sQWyppUjgux/NNT5PL4weD427/asAiEAz9DXBq7jQvkgg802\n\
yz+4rCUvBbkLPEv+f686ITfSIdg=\n\
-----END CERTIFICATE-----\n";
    const KEY_PEM: &[u8] = b"\
-----BEGIN PRIVATE KEY-----\n\
MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgEQ1Y1kKN3EKxbc+Z\n\
E7qQcvsMjPOCJEHbn9vakBZObg+hRANCAASoz3oMK7+PbWjW1xpUlKgDY5tNjisR\n\
+AIFrKTg4U2SXOWtGlj7ImTD83uFGXm0RHladUXICcXJ5yIIPlhv/wN3\n\
-----END PRIVATE KEY-----\n";
    const OTHER_KEY_PEM: &[u8] = b"\
-----BEGIN EC PRIVATE KEY-----\n\
MHcCAQEEIGUxw0n6SjySa89UPK/RyY/gkvcJIBy4NlNuyuATsAuqoAoGCCqGSM49\n\
AwEHoUQDQgAEnV7PeNyl/sRYrqwWUYqUuNlUI/2Of3EIb3nSS/OYAw77eNIpGsdH\n\
Md3h+rK4RzDDOkWU5nn4Rqc8LeAfV7ptzQ==\n\
-----END EC PRIVATE KEY-----\n";

    // PEM & key/cert mismatch validation
    assert!(build_tls_config(b"not pem", KEY_PEM).unwrap_err().to_string().contains("certificate"));
    assert!(build_tls_config(CERT_PEM, b"not pem").unwrap_err().to_string().contains("key"));
    assert!(build_tls_config(CERT_PEM, OTHER_KEY_PEM).is_err());

    // Live HTTPS server test
    let files: HashMap<Vec<u8>, Vec<u8>> = [
        (b"/root/keys/cert.pem".to_vec(), CERT_PEM.to_vec()),
        (b"/root/keys/key.pem".to_vec(), KEY_PEM.to_vec()),
        (b"/root/index.html".to_vec(), b"hello https".to_vec()),
    ]
    .into_iter()
    .collect();
    let mut slot = None;
    let mut ctx = context(&mut slot);
    ctx.real_fs = fs::mock_fs(files, fs::MockUnix, b"/root");
    let op = ServeOptions {
        host: "127.0.0.1".into(),
        port: -1,
        servedir: "/root".into(),
        certfile: "/root/keys/cert.pem".into(),
        keyfile: "/root/keys/key.pem".into(),
        ..Default::default()
    };

    if let Err(err) = TcpListener::bind(("127.0.0.1", 0)) {
        if err.kind() == std::io::ErrorKind::PermissionDenied {
            // Still verify config builds cleanly when sandbox forbids loopback bind.
            assert!(build_tls_config(CERT_PEM, KEY_PEM).is_ok());
            return;
        }
    }

    #[derive(Debug)]
    struct TestCertVerifier {
        expected: CertificateDer<'static>,
        provider: Arc<rustls::crypto::CryptoProvider>,
    }
    impl rustls::client::danger::ServerCertVerifier for TestCertVerifier {
        fn verify_server_cert(
            &self,
            end_entity: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: rustls_pki_types::UnixTime,
        ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
            assert_eq!(end_entity.as_ref(), self.expected.as_ref());
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        }
        fn verify_tls12_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls12_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
        }
        fn verify_tls13_signature(
            &self,
            message: &[u8],
            cert: &CertificateDer<'_>,
            dss: &rustls::DigitallySignedStruct,
        ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
            rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
        }
        fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
            self.provider.signature_verification_algorithms.supported_schemes()
        }
    }

    let served = serve_impl(ctx, op).unwrap();
    let handler = slot.unwrap();
    let provider = Arc::new(rustls_rustcrypto::provider());
    let expected = CertificateDer::from_pem_slice(CERT_PEM).unwrap();
    let client_cfg = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(TestCertVerifier { expected, provider }))
            .with_no_client_auth(),
    );
    let server_name = ServerName::try_from("127.0.0.1").unwrap();
    let conn = rustls::ClientConnection::new(client_cfg, server_name).unwrap();
    let tcp = TcpStream::connect(("127.0.0.1", served.port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut tls = rustls::StreamOwned::new(conn, tcp);
    tls.write_all(b"GET /index.html HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
    tls.flush().unwrap();
    let mut response = String::new();
    let _ = tls.read_to_string(&mut response);
    assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
    assert!(response.ends_with("\r\n\r\nhello https"), "{response}");

    handler.stop();
    assert!(TcpStream::connect(("127.0.0.1", served.port)).is_err());
}

#[test]
fn port_boundaries() {
    for (port, expected) in
        [(isize::MIN, 0), (-1, 0), (1, 1), (65534, 65534), (65535, 65535), (65536, 0), (isize::MAX, 0)]
    {
        assert_eq!(pick_port(port, Ok::<_, ()>), Ok(expected));
    }
    for available in [7999, 8000, 8001, 8008, 8009, 8010] {
        let mut attempts = Vec::new();
        let port = pick_port(0, |p| {
            attempts.push(p);
            if p == available || p == 0 {
                Ok(p)
            } else {
                Err(())
            }
        })
        .unwrap();
        if (8000..=8009).contains(&available) {
            assert_eq!(port, available);
            assert_eq!(attempts, (8000..=available).collect::<Vec<_>>());
        } else {
            assert_eq!(port, 0);
            assert_eq!(attempts, [8000, 8001, 8002, 8003, 8004, 8005, 8006, 8007, 8008, 8009, 0]);
        }
    }
}

#[path = "serve_oracle.rs"]
mod oracle;

#[cfg(unix)]
#[test]
fn real_servedir_and_symlinked_keys() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    let tmp = std::env::temp_dir().join(format!("esbuild-serve-files-{}", std::process::id()));
    std::fs::create_dir(&tmp).unwrap();
    let root = tmp.canonicalize().unwrap();
    let static_file = root.join("raw file");
    std::fs::write(&static_file, b"raw file").unwrap();
    std::fs::write(root.join("key.pem"), b"key").unwrap();
    std::fs::write(root.join("cert.pem"), b"cert").unwrap();
    symlink("key.pem", root.join("alias")).unwrap();
    symlink("cert.pem", root.join("fallback.html")).unwrap();
    let mut slot = None;
    let mut ctx = context(&mut slot);
    ctx.entry_points = 0;
    ctx.real_fs = fs::real_fs(fs::RealFSOptions {
        abs_working_dir: root.as_os_str().as_bytes().to_vec(),
        do_not_cache: true,
        ..Default::default()
    })
    .unwrap();
    ctx.rebuild = Arc::new(BuildResult::default);
    let opts = ServeOptions { servedir: ".".into(), keyfile: "alias".into(), certfile: "cert.pem".into(), ..options() };
    let h = Arc::new(prepare(&ctx, opts.clone()).unwrap());
    let (_, listing) = request(&h, "GET", "/", "");
    assert_eq!(listing, respond_with_dir_list(b"", &Entries::new(), &Entries::from([b"raw file".to_vec()])));
    assert_eq!(request(&h, "GET", "/raw%20file", "").1, b"raw file");
    std::fs::write(&static_file, b"edited").unwrap();
    assert_eq!(request(&h, "GET", "/raw%20file", "").1, b"edited");
    for name in ["/alias", "/key.pem", "/cert.pem", "/fallback.html"] {
        assert_eq!(request(&h, "GET", name, "").1, b"403 - Forbidden");
    }
    let fallback = Arc::new(prepare(&ctx, ServeOptions { fallback: "fallback.html".into(), ..opts }).unwrap());
    assert_eq!(request(&fallback, "GET", "/path", "").1, b"403 - Forbidden");
    let (headers, body) = request(&h, "GET", "/bad%00name", "");
    assert!(headers.starts_with("HTTP/1.1 500 "), "{headers}");
    assert_eq!(body, b"500 - Internal server error: invalid argument");
    std::fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn invalid_utf8_url_and_directory_bytes() {
    let mut slot = None;
    let mut ctx = context(&mut slot);
    ctx.real_fs = fs::mock_fs([(b"/root/raw-\xff".to_vec(), "raw")], fs::MockUnix, b"/");
    ctx.entry_points = 0;
    ctx.rebuild = Arc::new(BuildResult::default);
    let h = Arc::new(prepare(&ctx, options()).unwrap());
    assert_eq!(request(&h, "GET", "/raw-%ff", "").1, b"raw");
    assert_eq!(
        request(&h, "GET", "/", "").1,
        respond_with_dir_list(b"", &Entries::new(), &Entries::from([b"raw-\xff".to_vec()]))
    );
}
