//! The HTTP/1.x part of Go's net/http used by serve_other.go.
//! Note: The standard library has TCP but no HTTP server. Keep the transport
//! separate from routing so that both can also run on in-memory byte streams.

use std::io::{self, BufRead, BufReader, BufWriter, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc::RecvTimeoutError, Arc, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub(super) struct Request {
    pub(super) remote_addr: String,
    pub(super) method: String,
    pub(super) path: Vec<u8>,
    pub(super) host: String,
    headers: Vec<(String, String)>,
    http11: bool,
    close: bool,
    global_options: bool,
    chunked: bool,
    length: u64,
}

impl Request {
    pub(super) fn header<'a>(&'a self, name: &'a str) -> &'a str {
        self.values(name).next().unwrap_or("")
    }

    fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers.iter().filter_map(move |(k, v)| (k == name).then_some(v.as_str()))
    }

    fn has_token(&self, name: &str, token: &str) -> bool {
        self.values(name).flat_map(|s| s.split(',')).any(|s| s.trim_ascii().eq_ignore_ascii_case(token))
    }
}

pub(super) struct Response {
    pub(super) status: u16,
    pub(super) headers: Vec<(&'static str, String)>,
    pub(super) body: Vec<u8>,
    pub(super) stream: Option<super::EventStream>,
}

type Workers = Vec<(Weak<TcpStream>, JoinHandle<()>)>;

pub(super) struct Server {
    stopped: Arc<AtomicBool>,
    accept: Mutex<Option<JoinHandle<Workers>>>,
}

struct ArcTcpStream(Arc<TcpStream>);

impl Read for ArcTcpStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        (&*self.0).read(buf)
    }
}

impl Write for ArcTcpStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.0).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.0).flush()
    }
}

struct SharedStream<S>(Arc<Mutex<S>>);

impl<S> Clone for SharedStream<S> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<S: Read> Read for SharedStream<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.lock().unwrap().read(buf)
    }
}

impl<S: Write> Write for SharedStream<S> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap().flush()
    }
}

impl Server {
    pub(super) fn start(
        listener: TcpListener,
        tls: Option<Arc<rustls::ServerConfig>>,
        handle: impl Fn(&Request) -> Response + Send + Sync + 'static,
    ) -> io::Result<Self> {
        // Note: There is no portable way to interrupt a blocking accept in std.
        // Unparking the listener also works for an unspecified bind address.
        listener.set_nonblocking(true)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let stop = stopped.clone();
        let handle = Arc::new(handle);
        let accept = thread::Builder::new().spawn(move || {
            let mut workers = Workers::new();
            while !stop.load(Ordering::Acquire) {
                let (socket, remote) = match listener.accept() {
                    Ok(pair) => pair,
                    // A client can disconnect while waiting in the accept queue.
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::Interrupted
                                | io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::ConnectionReset
                        ) =>
                    {
                        continue
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::park_timeout(Duration::from_millis(5));
                        continue;
                    }
                    Err(_) => break,
                };
                if socket.set_nonblocking(false).is_err() {
                    continue;
                }
                let _ = socket.set_nodelay(true);
                let socket = Arc::new(socket);
                let weak = Arc::downgrade(&socket);
                let handle = handle.clone();
                let stop = stop.clone();
                let tls = tls.clone();
                workers.retain(|(_, worker)| !worker.is_finished());
                if let Ok(worker) = thread::Builder::new().spawn(move || {
                    let remote_addr = remote.to_string();
                    let disconnected = || stop.load(Ordering::Acquire) || peer_closed(&socket);
                    if let Some(config) = tls {
                        let Ok(conn) = rustls::ServerConnection::new(config) else {
                            return;
                        };
                        let stream = SharedStream(Arc::new(Mutex::new(rustls::StreamOwned::new(
                            conn,
                            ArcTcpStream(Arc::clone(&socket)),
                        ))));
                        let _ = serve_connection(
                            BufReader::new(stream.clone()),
                            BufWriter::new(stream),
                            &remote_addr,
                            &*handle,
                            disconnected,
                        );
                    } else {
                        let _ = serve_connection(
                            BufReader::new(&*socket),
                            BufWriter::new(&*socket),
                            &remote_addr,
                            &*handle,
                            disconnected,
                        );
                    }
                }) {
                    workers.push((weak, worker));
                }
            }
            workers
        })?;
        Ok(Self { stopped, accept: Mutex::new(Some(accept)) })
    }

    pub(super) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let accept = self.accept.lock().unwrap().take();
        if let Some(accept) = accept {
            accept.thread().unpark();
            // First stop accepting. Then interrupt *all* reads and writes, including
            // idle keep-alives and partial requests, before waiting for any worker.
            let workers = accept.join().unwrap_or_default();
            for (weak, _) in &workers {
                if let Some(socket) = weak.upgrade() {
                    let _ = socket.shutdown(Shutdown::Both);
                }
            }
            for (_, worker) in workers {
                if worker.thread().id() != thread::current().id() {
                    let _ = worker.join();
                }
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

// Note: Instead of Go's CloseNotify, peek between event stream writes. A
// read timeout here doesn't affect writes or the next request (SSE is final).
fn peer_closed(socket: &TcpStream) -> bool {
    match socket.set_read_timeout(Some(Duration::from_millis(1))).and_then(|_| socket.peek(&mut [0])) {
        Ok(n) => n == 0,
        Err(e) => !matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted),
    }
}

const BAD_REQUEST: &str = "400 Bad Request";
const UNSUPPORTED_TE: &str = "501 Not Implemented";
const MAX_HEADER_BYTES: u64 = (1 << 20) + 4096; // net/http.DefaultMaxHeaderBytes + bufio slop
type ParseResult<T> = Result<T, &'static str>;

fn token(text: &[u8]) -> bool {
    !text.is_empty() && text.iter().all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(c))
}

fn valid_host(host: &str) -> bool {
    host.bytes().all(|c| c.is_ascii_alphanumeric() || b"!$%&'()*+,-.:;=[]_~".contains(&c))
}

// ParseRequestURI decodes only the path. In particular '+' isn't a space,
// and a path can contain arbitrary bytes after percent decoding.
fn target(method: &str, raw: &[u8]) -> ParseResult<(String, Vec<u8>)> {
    if raw.iter().any(u8::is_ascii_control) {
        return Err(BAD_REQUEST);
    }
    let mut path = raw.split(|&c| c == b'?').next().unwrap();
    let mut host = String::new();
    if !path.starts_with(b"/") && raw != b"*" {
        let authority = if method == "CONNECT" {
            path
        } else {
            let colon = path.iter().position(|&c| c == b':').ok_or(BAD_REQUEST)?;
            let scheme = &path[..colon];
            if !scheme.first().is_some_and(u8::is_ascii_alphabetic)
                || !scheme.iter().all(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c))
            {
                return Err(BAD_REQUEST);
            }
            path[colon + 1..].strip_prefix(b"//").ok_or(BAD_REQUEST)?
        };
        let slash = authority.iter().position(|&c| c == b'/').unwrap_or(authority.len());
        let name = authority[..slash].rsplit(|&c| c == b'@').next().unwrap();
        host = std::str::from_utf8(name).map_err(|_| BAD_REQUEST)?.to_owned();
        if !valid_host(&host)
            || (host.starts_with('[') && !host.contains(']'))
            || host
                .rsplit_once(':')
                .is_some_and(|(_, port)| !host.ends_with(']') && !port.bytes().all(|c| c.is_ascii_digit()))
        {
            return Err(BAD_REQUEST);
        }
        path = &authority[slash..];
    }
    let mut decoded = Vec::with_capacity(path.len());
    let mut bytes = path.iter().copied();
    while let Some(c) = bytes.next() {
        if c == b'%' {
            let mut hex = || bytes.next().and_then(|c| (c as char).to_digit(16)).ok_or(BAD_REQUEST);
            decoded.push(((hex()? << 4) | hex()?) as u8);
        } else {
            decoded.push(c);
        }
    }
    Ok((host, decoded))
}

pub(super) fn read_request(input: &mut impl BufRead, remote_addr: &str) -> ParseResult<Request> {
    let mut input = input.take(MAX_HEADER_BYTES);
    let mut read_line = |first: bool| {
        let mut line = Vec::new();
        input.read_until(b'\n', &mut line).map_err(|_| "")?;
        if first && line.is_empty() {
            return Err("");
        }
        if line.pop() != Some(b'\n') {
            return Err(if input.limit() == 0 { "431 Request Header Fields Too Large" } else { BAD_REQUEST });
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        Ok(line)
    };
    let first = read_line(true)?;
    let mut words = first.split(|&c| c == b' ');
    let method = words.next().filter(|s| token(s)).ok_or(BAD_REQUEST)?;
    let method = std::str::from_utf8(method).unwrap();
    let raw = words.next().ok_or(BAD_REQUEST)?;
    let version = words.next().ok_or(BAD_REQUEST)?;
    if words.next().is_some() {
        return Err(BAD_REQUEST);
    }
    let http11 = match version.strip_prefix(b"HTTP/") {
        Some([b'1', b'.', minor @ b'0'..=b'9']) => *minor != b'0',
        Some([b'0'..=b'9', b'.', b'0'..=b'9']) => {
            return Err("505 HTTP Version Not Supported: unsupported protocol version")
        }
        _ => return Err(BAD_REQUEST),
    };
    let (host, path) = target(method, raw)?;
    let mut req = Request {
        remote_addr: remote_addr.to_owned(),
        method: method.to_owned(),
        path,
        host,
        headers: Vec::new(),
        http11,
        close: false,
        global_options: method == "OPTIONS" && raw == b"*",
        chunked: false,
        length: 0,
    };
    loop {
        let line = read_line(false)?;
        if line.is_empty() {
            break;
        }
        if line.iter().any(|&c| c.is_ascii_control() && c != b'\t') {
            return Err(BAD_REQUEST);
        }
        // Note: Header values used as text by the handler must be valid UTF-8.
        let line = std::str::from_utf8(&line).map_err(|_| BAD_REQUEST)?;
        if line.starts_with([' ', '\t']) {
            let (_, value) = req.headers.last_mut().ok_or(BAD_REQUEST)?;
            value.push(' ');
            value.push_str(line.trim_ascii());
        } else {
            let (k, v) = line.split_once(':').ok_or(BAD_REQUEST)?;
            if !token(k.as_bytes()) {
                return Err(if k.contains(' ') { "400 Bad Request: invalid header name" } else { BAD_REQUEST });
            }
            req.headers.push((k.to_ascii_lowercase(), v.trim_ascii().to_owned()));
        }
    }

    match req.values("host").count() {
        0 if http11 && method != "CONNECT" => return Err("400 Bad Request: missing required Host header"),
        0 => {}
        1 if !valid_host(req.header("host")) => return Err("400 Bad Request: malformed Host header"),
        1 => {}
        _ => return Err(BAD_REQUEST),
    }
    // The authority in an absolute request URI takes precedence over Host.
    if req.host.is_empty() {
        req.host = req.header("host").to_owned();
    }
    req.close = req.has_token("connection", "close") || (!http11 && !req.has_token("connection", "keep-alive"));

    let length = req.values("content-length").next();
    if let Some(length) = length {
        if !length.bytes().all(|c| c.is_ascii_digit()) || req.values("content-length").any(|v| v != length) {
            return Err(BAD_REQUEST);
        }
        req.length = length.parse::<i64>().map_err(|_| BAD_REQUEST)? as u64;
    }
    if http11 && req.values("transfer-encoding").next().is_some() {
        if req.values("transfer-encoding").count() != 1
            || !req.header("transfer-encoding").eq_ignore_ascii_case("chunked")
        {
            return Err(UNSUPPORTED_TE);
        }
        req.chunked = true;
    }
    Ok(req)
}

// net/http drains small unread request bodies so they can't be confused
// with the next request on a persistent connection. Never buffer the body.
fn drain_body(input: &mut impl BufRead, req: &Request) -> bool {
    let mut budget = if req.global_options { 4096 } else { 256 << 10 };
    let discard = |input: &mut dyn BufRead, n| io::copy(&mut input.take(n), &mut io::sink()).ok() == Some(n);
    if !req.chunked {
        return (req.length < budget || (req.global_options && req.length == budget)) && discard(input, req.length);
    }
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.take(4096).read_until(b'\n', &mut line).is_err() || !line.ends_with(b"\r\n") {
            return false;
        }
        let size = line[..line.len() - 2].split(|&b| b == b';').next().unwrap().trim_ascii_end();
        if size.len() > 16 || !size.iter().all(u8::is_ascii_hexdigit) {
            return false;
        }
        let Ok(size) = u64::from_str_radix(std::str::from_utf8(size).unwrap(), 16) else {
            return false;
        };
        if size == 0 {
            // Trailers terminate with an empty line.
            let mut trailers = input.take(4096);
            loop {
                line.clear();
                if trailers.read_until(b'\n', &mut line).is_err() || !line.ends_with(b"\r\n") {
                    return false;
                }
                if line == b"\r\n" {
                    return true;
                }
                if !line.contains(&b':') {
                    return false;
                }
            }
        }
        let mut end = [0; 2];
        if size > budget || !discard(input, size) || input.read_exact(&mut end).is_err() || end != *b"\r\n" {
            return false;
        }
        budget -= size;
    }
}

pub(super) fn serve_connection(
    mut input: impl BufRead,
    mut output: impl Write,
    remote_addr: &str,
    handle: &impl Fn(&Request) -> Response,
    disconnected: impl Fn() -> bool,
) -> io::Result<()> {
    loop {
        let mut req = match read_request(&mut input, remote_addr) {
            Ok(req) => req,
            Err("") => return Ok(()),
            Err(status) => {
                let body = if status == UNSUPPORTED_TE { "Unsupported transfer encoding" } else { status };
                write!(
                    output,
                    "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\n{body}"
                )?;
                return output.flush();
            }
        };
        let expect = req.has_token("expect", "100-continue");
        let response = if !expect && !req.header("expect").is_empty() {
            req.close = true;
            Response { status: 417, headers: vec![("Connection", "close".into())], body: vec![], stream: None }
        } else if req.global_options {
            // net/http handles "OPTIONS *" itself. "OPTIONS /" goes to ServeHTTP.
            Response { status: 200, headers: vec![("Content-Length", "0".into())], body: vec![], stream: None }
        } else {
            handle(&req)
        };
        if !req.close && (req.chunked || req.length != 0) {
            req.close = (req.http11 && expect) || !drain_body(&mut input, &req);
        }
        if write_response(&mut output, &req, response, &disconnected)? {
            return Ok(());
        }
    }
}

// Return true if this is the last request on the connection.
fn write_response(
    output: &mut impl Write,
    req: &Request,
    mut response: Response,
    disconnected: &impl Fn() -> bool,
) -> io::Result<bool> {
    let reason = match response.status {
        200 => "OK",
        206 => "Partial Content",
        302 => "Found",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        417 => "Expectation Failed",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => return Err(io::Error::new(io::ErrorKind::InvalidInput, "unexpected response status")),
    };
    let head = req.method == "HEAD";
    let body = if head { &[][..] } else { &response.body };
    let has = |name| response.headers.iter().any(|(key, _)| *key == name);
    let has_length = has("Content-Length");
    // Go's net/http buffers up to 2048 bytes before switching to chunking.
    let unknown_length = !head && !has_length && (response.stream.is_some() || body.len() > 2048);
    let chunked = req.http11 && unknown_length;
    let close = req.close || (!req.http11 && unknown_length);
    let sniff = !body.is_empty() && !has("Content-Type") && !has("Content-Encoding");
    let keep_alive = !req.http11 && !close && !has("Connection");
    let explicit_close = response.headers.iter().any(|(key, value)| *key == "Connection" && value == "close");

    write!(output, "HTTP/1.{} {} {reason}\r\n", u8::from(req.http11), response.status)?;
    response.headers.sort_by_key(|(key, _)| *key);
    for (key, value) in response.headers {
        if !close || key != "Connection" || explicit_close {
            // In particular, a percent-decoded directory redirect must never
            // inject a header. net/http replaces CR and LF with spaces.
            let value = value.replace(['\r', '\n'], " ");
            write!(output, "{key}: {}\r\n", value.trim_matches([' ', '\t']))?;
        }
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    write!(output, "Date: {}\r\n", http_date(now))?;
    if !has_length && !head && !unknown_length {
        write!(output, "Content-Length: {}\r\n", body.len())?;
    }
    if sniff {
        write!(output, "Content-Type: {}\r\n", go_std::http::detect_content_type(body))?;
    }
    if req.http11 && close && !explicit_close {
        output.write_all(b"Connection: close\r\n")?;
    } else if keep_alive {
        output.write_all(b"Connection: keep-alive\r\n")?;
    }
    if chunked {
        output.write_all(b"Transfer-Encoding: chunked\r\n")?;
    }
    output.write_all(b"\r\n")?;
    let mut send = |bytes: &[u8]| {
        if chunked && !bytes.is_empty() {
            write!(output, "{:x}\r\n", bytes.len())?;
            output.write_all(bytes)?;
            output.write_all(b"\r\n")?;
        } else {
            output.write_all(bytes)?;
        }
        output.flush()
    };
    send(body)?;

    // Send incoming messages over the stream. Each Flush in serve_other.go
    // corresponds to one HTTP/1.1 chunk, including the initial retry field.
    let streaming = response.stream.is_some();
    if let Some(stream) = response.stream {
        let mut last = Instant::now();
        loop {
            match stream.recv_timeout(Duration::from_millis(200)) {
                Ok(frame) => send(frame.as_bytes())?,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) if disconnected() => return Ok(true),
                Err(RecvTimeoutError::Timeout) if last.elapsed() < Duration::from_secs(30) => continue,
                // Send an occasional keep-alive.
                Err(RecvTimeoutError::Timeout) => send(b":\n\n")?,
            }
            last = Instant::now();
        }
    }
    if chunked {
        output.write_all(b"0\r\n\r\n")?;
        output.flush()?;
    }
    Ok(close || streaming)
}

// IMF-fixdate in UTC. Gregorian dates repeat every 400 years (146097 days).
fn http_date(seconds: u64) -> String {
    let days = seconds / 86400;
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days % 7) as usize];
    let mut year = 1970 + 400 * (days / 146097);
    let mut day = days % 146097;
    let leap = loop {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let n = if leap { 366 } else { 365 };
        if day < n {
            break leap;
        }
        day -= n;
        year += 1;
    };
    let mut month = 0;
    for length in [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if day < length {
            break;
        }
        day -= length;
        month += 1;
    }
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][month];
    format!(
        "{weekday}, {:02} {month} {year} {:02}:{:02}:{:02} GMT",
        day + 1,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const REMOTE: &str = "127.0.0.1:45678";

    fn run(input: &str, handle: impl Fn(&Request) -> Response) -> String {
        let mut output = vec![];
        serve_connection(input.as_bytes(), &mut output, REMOTE, &handle, || false).unwrap();
        let mut output = String::from_utf8(output).unwrap();
        // Go's net/http writes a Date field between handler and automatic headers.
        while let Some(i) = output.find("\r\nDate: ") {
            let end = i + 8 + 29;
            assert_eq!(&output[end - 4..end + 2], " GMT\r\n");
            output.replace_range(i..end, "");
        }
        output
    }

    fn echo(req: &Request) -> Response {
        Response { status: 404, headers: vec![], body: req.path.clone(), stream: None }
    }

    #[test]
    fn raw_paths_and_headers() {
        let mut input =
            &b"GET http://localhost:80/%fF+%2F%3F?%x HTTP/1.1\r\nHost: ignored\r\nOrigin: x \r\noRiGin: y\r\n\r\n"[..];
        let req = read_request(&mut input, REMOTE).unwrap();
        assert_eq!(req.host, "localhost:80");
        assert_eq!(req.remote_addr, REMOTE);
        assert_eq!(req.path, b"/\xff+/?");
        assert_eq!(req.header("origin"), "x");
        assert_eq!(req.header("absent"), "");
        assert_eq!(target("GET", b"//x/%5c\xfe#").unwrap().1, b"//x/\\\xfe#");
        assert_eq!(target("CONNECT", b"[::1]:8080").unwrap(), ("[::1]:8080".into(), vec![]));
        for bad in ["%", "/%", "/%0", "/%0Z", "bare", "/\x7f", "http://example:x/"] {
            assert_eq!(target("GET", bad.as_bytes()).unwrap_err(), BAD_REQUEST);
        }
    }

    #[test]
    fn bad_requests() {
        for (headers, status) in [
            ("", "400 Bad Request: missing required Host header"),
            ("Host: x@y\r\n", "400 Bad Request: malformed Host header"),
            ("Host: x\r\nhOST: x\r\n", BAD_REQUEST),
            ("Host: x\r\nBad name: y\r\n", "400 Bad Request: invalid header name"),
            ("Host: x\r\nX: \x01\r\n", BAD_REQUEST),
            ("Host: x\r\nContent-Length: +1\r\n", BAD_REQUEST),
            ("Host: x\r\nContent-Length: 1\r\nContent-Length: 2\r\n", BAD_REQUEST),
            ("Host: x\r\nTransfer-Encoding: deflate\r\n", UNSUPPORTED_TE),
        ] {
            let response = run(&format!("GET / HTTP/1.1\r\n{headers}\r\n"), |_| unreachable!());
            let body = if status == UNSUPPORTED_TE { "Unsupported transfer encoding" } else { status };
            assert_eq!(
                response,
                format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\n{body}"
                )
            );
        }
        assert_eq!(
            run("GET / HTTP/1.1\r\nHost: x\r\nExpect: surprise\r\n\r\n", |_| unreachable!()),
            "HTTP/1.1 417 Expectation Failed\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        assert!(run("GET / HTTP/1.1\r\nHost: part", |_| unreachable!()).ends_with(BAD_REQUEST));
        assert!(run("", |_| unreachable!()).is_empty());
    }

    #[test]
    fn head_and_options() {
        // These transcripts (apart from Date) are from Go net/http on net.Pipe.
        let exchange =
            |method| run(&format!("{method} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"), echo);
        assert_eq!(exchange("HEAD /"), "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n");
        assert_eq!(exchange("OPTIONS *"), "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert_eq!(exchange("OPTIONS /"), "HTTP/1.1 404 Not Found\r\nContent-Length: 1\r\nContent-Type: text/plain; charset=utf-8\r\nConnection: close\r\n\r\n/");
        let head =
            run("HEAD / HTTP/1.0\r\n\r\n", |r| Response { headers: vec![("Content-Length", "1".into())], ..echo(r) });
        assert_eq!(head, "HTTP/1.0 404 Not Found\r\nContent-Length: 1\r\n\r\n");
    }

    #[test]
    fn keep_alive_and_message_boundaries() {
        for body in [
            "Content-Length: 3\r\nContent-Length: 3\r\n\r\nabc",
            "Transfer-Encoding: cHuNkEd\r\n\r\n3\r\nabc\r\n0\r\nX-Trailer: hello\r\n\r\n",
        ] {
            let requests =
                format!("POST /a HTTP/1.1\r\nHost: x\r\n{body}GET /b HTTP/1.0\r\n\r\nGET /c HTTP/1.0\r\n\r\n");
            let result = run(&requests, echo);
            assert!(result.contains("\r\n\r\n/aHTTP/1.0 404 Not Found\r\n"));
            assert!(result.ends_with("\r\n\r\n/b"));
        }
        let result = run("GET / HTTP/1.0\r\nConnection: keep-alive\r\n\r\nGET /b HTTP/1.0\r\n\r\n", echo);
        assert!(result.contains("Connection: keep-alive\r\n\r\n/HTTP/1.0"));
        let result = run("GET / HTTP/1.1\r\nHost: x\r\nConnection: other, CLOSE\r\n\r\nGET /b HTTP/1.0\r\n\r\n", echo);
        assert!(result.ends_with("Connection: close\r\n\r\n/"));
    }

    #[test]
    fn header_and_chunking_limits() {
        let prefix = "GET / HTTP/1.1\r\nHost: x\r\nX: ";
        for length in [1_052_671, 1_052_672, 1_052_673] {
            let padding = "a".repeat(length as usize - prefix.len() - 4);
            let result = run(&format!("{prefix}{padding}\r\n\r\n"), echo);
            assert_eq!(result.starts_with("HTTP/1.1 431 "), length > 1_052_672);
        }
        for n in [2047, 2048, 2049] {
            let result = run("GET / HTTP/1.1\r\nHost: x\r\n\r\n", |r| Response { body: vec![b'x'; n], ..echo(r) });
            assert_eq!(result.contains(&format!("Content-Length: {n}\r\n")), n <= 2048);
            assert_eq!(result.contains("Transfer-Encoding: chunked\r\n\r\n801\r\n"), n == 2049);
            assert_eq!(result.ends_with("\r\n0\r\n\r\n"), n == 2049);
        }
    }

    #[test]
    fn request_body_limits() {
        for (method, max) in [("POST /", 262143), ("OPTIONS *", 4096)] {
            for n in [max - 1, max, max + 1] {
                let input = format!("{method} HTTP/1.1\r\nHost: x\r\nContent-Length: {n}\r\n\r\n");
                let req = read_request(&mut input.as_bytes(), REMOTE).unwrap();
                assert_eq!(drain_body(&mut vec![0; n].as_slice(), &req), n <= max);
            }
        }
        let req = read_request(&mut &b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n"[..], REMOTE)
            .unwrap();
        for body in ["", "0\r\n", "1\r\na!", "z\r\n", "0\r\ninvalid\r\n\r\n"] {
            assert!(!drain_body(&mut body.as_bytes(), &req));
        }
        for n in [15, 16, 17] {
            assert_eq!(drain_body(&mut format!("{:0n$}\r\n\r\n", 0).as_bytes(), &req), n <= 16);
        }
    }

    #[test]
    fn event_stream_chunks() {
        let result = run("GET /esbuild HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n", |_| {
            let (sender, receiver) = std::sync::mpsc::channel();
            sender.send(Arc::from("event: change\ndata: {}\n\n")).unwrap();
            Response {
                status: 200,
                headers: vec![
                    ("Connection", "keep-alive".into()),
                    ("Content-Type", "text/event-stream".into()),
                    ("Cache-Control", "no-cache".into()),
                ],
                body: b"retry: 500\n".to_vec(),
                stream: Some(super::super::EventStream { id: Arc::new(()), handler: Weak::new(), receiver }),
            }
        });
        assert_eq!(
            result,
            concat!(
                "HTTP/1.1 200 OK\r\nCache-Control: no-cache\r\nContent-Type: text/event-stream\r\n",
                "Connection: close\r\nTransfer-Encoding: chunked\r\n\r\n",
                "b\r\nretry: 500\n\r\n18\r\nevent: change\ndata: {}\n\n\r\n0\r\n\r\n"
            )
        );
    }

    #[cfg(unix)]
    #[test]
    fn stop_interrupts_partial_requests() {
        use std::os::{fd::OwnedFd, unix::net::UnixStream};

        // A connected socket pair exercises blocking reads and shutdown without
        // needing permission to bind a TCP port in the test environment.
        let mut workers = Workers::new();
        let mut clients = Vec::new();
        for partial in
            ["GET / HTTP/1.", "GET / HTTP/1.1\r\nHost: x", "POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 4\r\n\r\na"]
        {
            let (mut client, server) = UnixStream::pair().unwrap();
            let socket = Arc::new(TcpStream::from(OwnedFd::from(server)));
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let weak = Arc::downgrade(&socket);
            let worker = thread::spawn(move || {
                let _ = serve_connection(BufReader::new(&*socket), BufWriter::new(&*socket), REMOTE, &echo, || false);
            });
            workers.push((weak, worker));
            write!(client, "GET / HTTP/1.1\r\nHost: x\r\n\r\n{partial}").unwrap();
            let mut status = [0; 12];
            client.read_exact(&mut status).unwrap();
            assert_eq!(&status, b"HTTP/1.1 404");
            clients.push(client);
        }
        let accept = thread::spawn(move || workers);
        let server = Server { stopped: Arc::new(AtomicBool::new(false)), accept: Mutex::new(Some(accept)) };
        let now = Instant::now();
        server.stop();
        server.stop();
        assert!(now.elapsed() < Duration::from_secs(3));
        for mut client in clients {
            let mut reply = Vec::new();
            client.read_to_end(&mut reply).unwrap();
            assert!(reply.starts_with(b" Not Found"));
        }
    }

    #[test]
    fn date_and_redirect_headers() {
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(http_date(784111777), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(http_date(951782400), "Tue, 29 Feb 2000 00:00:00 GMT");
        assert_eq!(http_date(4107542400), "Mon, 01 Mar 2100 00:00:00 GMT");
        let result = run("GET / HTTP/1.0\r\n\r\n", |_| Response {
            status: 302,
            headers: vec![("Location", "/ok\r\nX: bad/".into())],
            body: vec![],
            stream: None,
        });
        assert_eq!(result, "HTTP/1.0 302 Found\r\nLocation: /ok  X: bad/\r\nContent-Length: 0\r\n\r\n");
    }
}
