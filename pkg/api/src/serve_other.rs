use super::*;
use crate::api_impl::convert_messages_to_internal;
use crate::Message;
use go_std::{path, strconv, strings, utf8};
use std::collections::BTreeSet;
use std::net::{IpAddr, TcpListener};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Mutex, Weak,
};
use std::time::{Duration, Instant};

pub(crate) struct ApiHandler {
    on_request: Option<crate::OnRequestCallback>,
    rebuild: Arc<dyn Fn() -> BuildResult + Send + Sync>,
    fs: Arc<dyn fs::FS>,
    abs_output_dir: Vec<u8>,
    outdir_path_prefix: Vec<u8>,
    public_path: String,
    servedir: Vec<u8>,
    keyfile_to_lower: String,
    certfile_to_lower: String,
    fallback: Vec<u8>,
    hosts: Vec<String>,
    cors_origin: Vec<String>,
    should_stop: AtomicBool,
    events: Mutex<Events>,
    server: std::sync::OnceLock<http::Server>,
}

#[derive(Default)]
struct Events {
    active_streams: Vec<(Arc<()>, mpsc::Sender<Arc<str>>)>,
    current_hashes: Hashes,
}

type Entries = BTreeSet<Vec<u8>>;

// Note: Paths can contain non-UTF-8 bytes, including in directory listings.
fn escape_for_html(text: &[u8]) -> Vec<u8> {
    escape(text, false)
}

fn escape_for_attribute(text: &[u8]) -> Vec<u8> {
    escape(text, true)
}

fn escape(text: &[u8], attribute: bool) -> Vec<u8> {
    let mut result = Vec::with_capacity(text.len());
    for &c in text {
        match c {
            b'&' => result.extend_from_slice(b"&amp;"),
            b'<' => result.extend_from_slice(b"&lt;"),
            b'>' => result.extend_from_slice(b"&gt;"),
            b'"' if attribute => result.extend_from_slice(b"&quot;"),
            b'\'' if attribute => result.extend_from_slice(b"&apos;"),
            _ => result.push(c),
        }
    }
    result
}

fn errors_to_string(errors: &[Message]) -> Vec<u8> {
    let stderr_options = logger::OutputOptions { include_source: true, ..Default::default() };
    let terminal_options = logger::TerminalInfo::default();
    let mut result = Vec::new();
    let mut messages = Vec::new();
    let limit = 5;
    convert_messages_to_internal(&mut messages, logger::Error, errors);
    for (i, msg) in messages.iter().enumerate() {
        if i == limit {
            result.extend_from_slice(format!("{limit} out of {} errors shown\n", errors.len()).as_bytes());
            break;
        }
        result.extend(msg.to_bytes(&stderr_options, terminal_options));
    }
    result
}

// Add CORS headers to all relevant requests.
fn allowed_origin<'a>(origin: &'a str, allowed_origins: &[String]) -> Option<&'a str> {
    if !origin.is_empty() {
        for allowed in allowed_origins {
            if allowed == "*" {
                return Some("*");
            } else if let Some((prefix, suffix)) = allowed.split_once('*') {
                if origin.len() >= prefix.len() + suffix.len() && origin.starts_with(prefix) && origin.ends_with(suffix)
                {
                    return Some(origin);
                }
            } else if origin == allowed {
                return Some(origin);
            }
        }
    }
    None
}

// Try to strip off the port number, as net.SplitHostPort does.
fn host_without_port(host: &str) -> &str {
    if let Some((name, port)) = host.rsplit_once(':') {
        if !port.contains(['[', ']']) {
            if let Some(inner) = name.strip_prefix('[').and_then(|name| name.strip_suffix(']')) {
                if !inner.contains(['[', ']']) {
                    return inner;
                }
            } else if !name.contains([':', '[', ']']) {
                return name;
            }
        }
    }
    host
}

#[path = "serve_http.rs"]
mod http;
use http::{Request, Response};

impl Response {
    fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
        Self { status, headers: Vec::new(), body: body.into(), stream: None }
    }

    fn header(mut self, key: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((key, value.into()));
        self
    }

    fn sized(self, content_type: &str) -> Self {
        let len = self.body.len();
        self.header("Content-Type", content_type).header("Content-Length", len.to_string())
    }

    fn internal_error(err: fs::Error) -> Self {
        Self::new(500, [b"500 - Internal server error: ".as_slice(), &err.to_bytes()].concat())
    }
}

impl ApiHandler {
    fn notify_request(&self, duration: Duration, req: &Request, status: u16) {
        if let Some(callback) = self.on_request.clone() {
            let args = crate::ServeOnRequestArgs {
                remote_address: req.remote_addr.clone(),
                method: req.method.clone(),
                path: utf8::to_string_like_go(&req.path).into_owned(),
                status: status as isize,
                time_in_ms: duration.as_millis() as isize,
            };
            let _ = std::thread::Builder::new().spawn(move || callback(args));
        }
    }

    fn rebuild(&self) -> BuildResult {
        if self.should_stop.load(Ordering::Acquire) {
            // Don't start more rebuilds if we were told to stop
            BuildResult::default()
        } else {
            (self.rebuild)()
        }
    }

    fn serve_http(self: &Arc<Self>, req: &Request) -> Response {
        let start = Instant::now();
        // Add CORS headers to all relevant requests
        let origin = allowed_origin(req.header("origin"), &self.cors_origin);
        let mut res = self.route(req);
        if let Some(origin) = origin {
            res.headers.push(("Access-Control-Allow-Origin", origin.into()));
        }
        // Note: HEAD requests omit the body in the HTTP transport, after
        // computing the Content-Length. Time the response before sending it.
        self.notify_request(start.elapsed(), req, res.status);
        res
    }

    fn route(self: &Arc<Self>, req: &Request) -> Response {
        // Check the "Host" header to prevent DNS rebinding attacks
        let host = host_without_port(&req.host);
        if host != "localhost" && !self.hosts.iter().any(|allowed| allowed == host) {
            return Response::new(
                403,
                format!("403 - Forbidden: The host {} is not allowed", strconv::quote(host.as_bytes())),
            );
        }

        // All requests containing Windows-style path separators are invalid
        if req.path.contains(&b'\\') {
            return Response::new(400, "400 - Bad Request");
        }

        // Special-case the esbuild event stream
        if req.method == "GET" && req.path == b"/esbuild" && req.header("accept") == "text/event-stream" {
            return self.serve_event_stream();
        }

        // Handle GET and HEAD requests
        if (req.method == "HEAD" || req.method == "GET") && req.path.starts_with(b"/") {
            let clean_path = path::clean(&req.path);
            let mut query_path = clean_path[1..].to_vec();
            let result = self.rebuild();

            // Requests fail if the build had errors
            if !result.errors.is_empty() {
                return Response::new(503, errors_to_string(&result.errors))
                    .header("Content-Type", "text/plain; charset=utf-8");
            }

            let mut kind = fs::NoEntry;
            let mut file = None;
            let mut dir_entries = Entries::new();
            let mut file_entries = Entries::new();

            // Check for a match with the results if we're within the output directory
            if let Some(outdir_query_path) = strip_dir_prefix(&query_path, &self.outdir_path_prefix, b"/") {
                let is_implicit_index_html;
                (kind, file, is_implicit_index_html) =
                    self.match_query_path_to_result(outdir_query_path, &result, &mut dir_entries, &mut file_entries);
                if is_implicit_index_html {
                    query_path = path::join(&[query_path.as_slice(), b"index.html"]);
                }
            } else {
                // Create a fake directory entry for the output path so that it appears to be a real directory
                let mut p = self.outdir_path_prefix.as_slice();
                while !p.is_empty() {
                    let (dir, base) = match p.iter().position(|&c| c == b'/') {
                        None => (&[][..], p),
                        Some(slash) => (&p[..slash], &p[slash + 1..]),
                    };
                    if dir == query_path {
                        kind = fs::DirEntry;
                        dir_entries.insert(base.to_vec());
                        break;
                    }
                    p = dir;
                }
            }

            // Check for a file in the "servedir" directory
            let fs = self.fs.as_ref();
            if !self.servedir.is_empty() && kind != fs::FileEntry {
                let mut abs_path = fs.join(&[&self.servedir, &query_path]);
                if let Some(symlink) = fs.eval_symlinks(&abs_path) {
                    abs_path = symlink;
                }
                let abs_dir = fs.dir(&abs_path);
                if abs_dir != abs_path {
                    if let Ok(entries) = fs.read_directory(&abs_dir) {
                        if entries.get(&fs.base(&abs_path)).0.is_some_and(|entry| entry.kind(fs) == fs::FileEntry) {
                            match self.open_file(abs_path) {
                                Ok(Some(opened)) => {
                                    file = Some(opened);
                                    kind = fs::FileEntry;
                                }
                                Ok(None) => {}
                                Err(res) => return res,
                            }
                        }
                    }
                }
            }

            // Check for a directory in the "servedir" directory
            let mut servedir_index = false;
            if !self.servedir.is_empty() && kind != fs::FileEntry {
                let dir = fs.join(&[&self.servedir, &query_path]);
                match fs.read_directory(&dir) {
                    Ok(entries) => {
                        kind = fs::DirEntry;
                        for name in entries.sorted_keys() {
                            let Some(entry) = entries.get(&name).0 else { continue };
                            match entry.kind(fs) {
                                fs::DirEntry => {
                                    dir_entries.insert(name);
                                }
                                fs::FileEntry => {
                                    // Note: Also hide key/cert names in listings, as requested.
                                    if self.has_secrets() && self.is_secret(&fs.join(&[&dir, &name])) {
                                        continue;
                                    }
                                    if name == b"index.html" {
                                        servedir_index = true;
                                    }
                                    file_entries.insert(name);
                                }
                                fs::NoEntry => {}
                            }
                        }
                    }
                    Err(err) if err.canonical_error != fs::ENOENT => {
                        return Response::internal_error(err.canonical_error)
                    }
                    Err(_) => {}
                }
            }

            // Redirect to a trailing slash for directories
            if kind == fs::DirEntry && !req.path.ends_with(b"/") {
                return Response::new(302, []).header("Location", format!("{}/", utf8::to_string_like_go(&clean_path)));
            }

            // Serve an "index.html" file if present
            if kind == fs::DirEntry && servedir_index {
                query_path.extend_from_slice(b"/index.html");
                match self.open_file(fs.join(&[&self.servedir, &query_path])) {
                    Ok(opened) => file = opened,
                    Err(res) => return res,
                }
            }

            // Serve the fallback HTML page if one was provided
            if file.is_none() && !self.fallback.is_empty() {
                match self.open_file(self.fallback.clone()) {
                    Ok(opened) => file = opened,
                    Err(res) => return res,
                }
            }

            // Serve a file
            if let Some(mut file) = file {
                // Default to serving the whole file
                let file_contents_len = file.contents.len();
                let mut begin = 0;
                let mut end = file_contents_len;
                let mut status = 200;

                // Handle range requests so that video playback works in Safari
                if let Some((range_begin, range_end)) = parse_range_header(req.header("range"), file_contents_len) {
                    if range_begin < range_end {
                        begin = range_begin;
                        end = range_end;
                        status = 206;
                    }
                }

                // Try to read the range from the file, which may fail
                let file_bytes = match file.contents.read(begin, end) {
                    Ok(bytes) => bytes,
                    Err(err) => return Response::internal_error(err),
                };

                // Try to detect the MIME type
                let mut content_type =
                    helpers::mime_type_by_extension(&utf8::to_string_like_go(&fs.ext(&file.abs_path)));
                if content_type.is_empty() {
                    if begin == 0 {
                        content_type = go_std::http::detect_content_type(&file_bytes);
                    } else {
                        // Read the file header for MIME type detection of HTTP range requests
                        let limit = sniff_limit(file_contents_len);
                        if let Ok(header_bytes) = file.contents.read(0, limit) {
                            content_type = go_std::http::detect_content_type(&header_bytes);
                        }
                    }
                }
                if content_type.is_empty() {
                    content_type = "application/octet-stream";
                }

                // If we get here, the request was successful
                let mut res = Response::new(status, file_bytes).sized(content_type);
                if status == 206 {
                    // Note: The content range is inclusive so subtract 1 from the end
                    res = res.header("Content-Range", format!("bytes {begin}-{}/{file_contents_len}", end - 1));
                }
                return res;
            }

            // Serve a directory listing
            if kind == fs::DirEntry {
                let html = respond_with_dir_list(&query_path, &dir_entries, &file_entries);
                return Response::new(200, html).sized("text/html; charset=utf-8");
            }
        }

        // Satisfy requests for "favicon.ico" to avoid errors in Firefox developer tools
        if req.method == "GET" && req.path == b"/favicon.ico" {
            for encoding in req.header("accept-encoding").split(',') {
                let encoding = encoding.split_once(';').map_or(encoding, |(name, _)| name);
                if encoding.trim() == "gzip" {
                    return Response::new(200, crate::favicon::FAVICON_ICO_GZ)
                        .header("Content-Encoding", "gzip")
                        .header("Content-Type", "image/vnd.microsoft.icon");
                }
            }
        }

        // Default to a 404
        Response::new(404, "404 - Not Found").header("Content-Type", "text/plain; charset=utf-8")
    }

    fn has_secrets(&self) -> bool {
        !self.keyfile_to_lower.is_empty() || !self.certfile_to_lower.is_empty()
    }

    fn is_secret(&self, abs_path: &[u8]) -> bool {
        if !self.has_secrets() {
            return false;
        }
        let target = self.fs.eval_symlinks(abs_path);
        let target = utf8::to_string_like_go(target.as_deref().unwrap_or(abs_path));
        strings::equal_fold(&target, &self.keyfile_to_lower) || strings::equal_fold(&target, &self.certfile_to_lower)
    }

    fn open_file(&self, abs_path: Vec<u8>) -> Result<Option<FileToServe>, Response> {
        // Don't serve the HTTPS key or certificate. This uses a case-
        // insensitive check because some file systems are case-sensitive.
        // Note: Apply this check to fallback and index files too.
        if self.is_secret(&abs_path) {
            return Err(Response::new(403, "403 - Forbidden"));
        }
        match self.fs.open_file(&abs_path) {
            Ok(contents) => Ok(Some(FileToServe { abs_path, contents })),
            Err(err) if err.canonical_error == fs::ENOENT => Ok(None),
            Err(err) => Err(Response::internal_error(err.canonical_error)),
        }
    }

    fn serve_event_stream(self: &Arc<Self>) -> Response {
        // Start the event stream. Note: The transport always implements
        // flushing and disconnect notification, so no type assertions are needed.
        let stream = self.subscribe();
        let mut res = Response::new(200, "retry: 500\n")
            .header("Content-Type", "text/event-stream")
            .header("Connection", "keep-alive")
            .header("Cache-Control", "no-cache");
        res.stream = Some(stream);
        res
    }
}

// This exposes an event stream to clients using server-sent events:
// https://developer.mozilla.org/en-US/docs/Web/API/Server-sent_events
struct EventStream {
    id: Arc<()>,
    handler: Weak<ApiHandler>,
    receiver: mpsc::Receiver<Arc<str>>,
}

impl EventStream {
    fn recv_timeout(&self, timeout: Duration) -> Result<Arc<str>, mpsc::RecvTimeoutError> {
        self.receiver.recv_timeout(timeout)
    }
}

impl Drop for EventStream {
    fn drop(&mut self) {
        // When the stream is closed (either by them or by us), remove it
        // from the array and end the response body to clean up resources.
        if let Some(handler) = self.handler.upgrade() {
            let mut events = handler.events.lock().unwrap();
            if let Some(i) = events.active_streams.iter().position(|(id, _)| Arc::ptr_eq(id, &self.id)) {
                // Only close the stream if it's present. Stopping the server
                // can also close this stream.
                events.active_streams.swap_remove(i);
            }
        }
    }
}

impl ApiHandler {
    fn subscribe(self: &Arc<Self>) -> EventStream {
        // Add a new stream to the array of active streams
        let (sender, receiver) = mpsc::channel();
        let id = Arc::new(());
        let mut events = self.events.lock().unwrap();
        if !self.should_stop.load(Ordering::Acquire) {
            events.active_streams.push((id.clone(), sender));
        }
        EventStream { id, handler: Arc::downgrade(self), receiver }
    }

    pub(crate) fn broadcast_build_result(&self, result: &BuildResult, new_hashes: &Hashes) {
        let mut events = self.events.lock().unwrap();
        let mut added = Vec::new();
        let mut removed = Vec::new();
        let mut updated = Vec::new();

        let url_for_path = |abs_path: &[u8]| {
            let mut rel = strip_dir_prefix(abs_path, &self.abs_output_dir, b"\\/")?.to_vec();
            fix_slashes(&mut rel);
            let rel = path::join(&[&self.outdir_path_prefix, &rel]);
            let mut url = self.public_path.as_bytes().to_vec();
            if !url.ends_with(b"/") {
                url.push(b'/');
            }
            url.extend(rel);
            Some(url)
        };

        // Diff the old and new states, but only if the build succeeded. We shouldn't
        // make it appear as if all files were removed when there is a build error.
        if result.errors.is_empty() {
            let old_hashes = &events.current_hashes;
            for (abs_path, new_hash) in new_hashes {
                match old_hashes.get(abs_path) {
                    None => added.extend(url_for_path(abs_path)),
                    Some(old_hash) if old_hash != new_hash => updated.extend(url_for_path(abs_path)),
                    _ => {}
                }
            }
            for abs_path in old_hashes.keys() {
                if !new_hashes.contains_key(abs_path) {
                    removed.extend(url_for_path(abs_path));
                }
            }
            events.current_hashes.clone_from(new_hashes);
        }

        // Only notify listeners if there's a change that's worth sending. That way
        // you can implement a simple "reload on any change" script without having
        // to do this check in the script.
        if !added.is_empty() || !removed.is_empty() || !updated.is_empty() {
            added.sort();
            removed.sort();
            updated.sort();

            // Assemble the diff
            let mut frame = b"event: change\ndata: {".to_vec();
            for (name, paths) in [("added", added), ("removed", removed), ("updated", updated)] {
                if name != "added" {
                    frame.push(b',');
                }
                frame.extend_from_slice(format!("\"{name}\":[").as_bytes());
                for (i, path) in paths.iter().enumerate() {
                    if i > 0 {
                        frame.push(b',');
                    }
                    frame.extend(helpers::quote_for_json(path, false));
                }
                frame.push(b']');
            }
            frame.extend_from_slice(b"}\n\n");
            let frame: Arc<str> = String::from_utf8(frame).unwrap().into();

            // Broadcast the diff to all streams. Note: queue shared frames so
            // a disconnected client can't block stop() while we hold the lock.
            for (_, stream) in &events.active_streams {
                let _ = stream.send(frame.clone());
            }
        }
    }
}

// Note: The api_impl.go helper takes &str in this checkout. Keep file
// names as bytes when stripping a directory prefix from a URL or a hash key.
fn strip_dir_prefix<'a>(path: &'a [u8], prefix: &[u8], slashes: &[u8]) -> Option<&'a [u8]> {
    let rest = path.strip_prefix(prefix)?;
    if prefix.is_empty() || rest.is_empty() || slashes.contains(prefix.last()?) {
        Some(rest)
    } else if slashes.contains(&rest[0]) {
        Some(&rest[1..])
    } else {
        None
    }
}

fn fix_slashes(path: &mut [u8]) {
    for c in path {
        if *c == b'\\' {
            *c = b'/';
        }
    }
}

// Only the first 512 bytes are used by net/http.DetectContentType.
fn sniff_limit(file_contents_len: usize) -> usize {
    512.min(file_contents_len)
}

// Handle enough of the range specification so that video playback works in Safari
fn parse_range_header(r: &str, content_length: usize) -> Option<(usize, usize)> {
    let (begin, end) = r.strip_prefix("bytes=")?.split_once('-')?;
    // Note: The range is inclusive so the limit is deliberately "length - 1"
    let max_value = content_length.checked_sub(1)?;
    // Note: The range is inclusive so a range of "0-1" is two bytes long
    Some((parse_range_int(begin, max_value)?, parse_range_int(end, max_value)? + 1))
}

fn parse_range_int(text: &str, max_value: usize) -> Option<usize> {
    if text.is_empty() {
        return None;
    }
    let mut value = 0usize;
    for c in text.bytes() {
        if !c.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add((c - b'0') as usize)?;
        if value > max_value {
            return None;
        }
    }
    Some(value)
}

struct FileToServe {
    abs_path: Vec<u8>,
    contents: Box<dyn fs::OpenedFile>,
}

impl Drop for FileToServe {
    fn drop(&mut self) {
        let _ = self.contents.close();
    }
}

impl ApiHandler {
    fn match_query_path_to_result(
        &self,
        query_path: &[u8],
        result: &BuildResult,
        dir_entries: &mut Entries,
        file_entries: &mut Entries,
    ) -> (fs::EntryKind, Option<FileToServe>, bool) {
        let mut query_is_dir = false;
        let mut query_dir = query_path.to_vec();
        if !query_dir.is_empty() {
            query_dir.push(b'/');
        }

        // Check the output files for a match
        for file in &result.output_files {
            if let Some(mut rel_path) = self.fs.rel(&self.abs_output_dir, file.path.as_bytes()) {
                fix_slashes(&mut rel_path);

                // An exact match, or serve an "index.html" file if present
                let (dir, base) = path::split(&rel_path);
                let implicit = base == b"index.html" && query_dir == dir;
                if rel_path == query_path || implicit {
                    let file = FileToServe {
                        abs_path: file.path.as_bytes().to_vec(),
                        contents: Box::new(fs::InMemoryOpenedFile { contents: file.contents.as_slice().into() }),
                    };
                    return (fs::FileEntry, Some(file), implicit);
                }

                // A match inside this directory
                if let Some(entry) = rel_path.strip_prefix(query_dir.as_slice()) {
                    query_is_dir = true;
                    if let Some(slash) = entry.iter().position(|&c| c == b'/') {
                        dir_entries.insert(entry[..slash].to_vec());
                    } else {
                        file_entries.insert(entry.to_vec());
                    }
                }
            }
        }

        // Treat this as a directory if it's non-empty
        (if query_is_dir { fs::DirEntry } else { fs::NoEntry }, None, false)
    }
}

fn respond_with_dir_list(query_path: &[u8], dir_entries: &Entries, file_entries: &Entries) -> Vec<u8> {
    let query_path = [b"/", query_path].concat();
    let mut query_dir = query_path.clone();
    if query_dir != b"/" {
        query_dir.push(b'/');
    }
    let mut html = br#"<!doctype html>
<meta charset="utf8">
<style>
body { margin: 30px; color: #222; background: #fff; font: 16px/22px sans-serif; }
a { color: inherit; text-decoration: none; }
a:hover { text-decoration: underline; }
a:visited { color: #777; }
@media (prefers-color-scheme: dark) {
  body { color: #fff; background: #222; }
  a:visited { color: #aaa; }
}
</style>
<title>Directory: "#
        .to_vec();
    html.extend(escape_for_html(&query_dir));
    html.extend_from_slice(b"</title>\n<h1>Directory: ");
    let parts: Vec<&[u8]> = if query_path == b"/" { vec![b""] } else { query_path.split(|&c| c == b'/').collect() };
    for (i, part) in parts.iter().enumerate() {
        if i + 1 < parts.len() {
            html.extend_from_slice(b"<a href=\"");
            html.extend(escape_for_attribute(&parts[..=i].join(&b'/')));
            html.extend_from_slice(b"/\">");
        }
        html.extend(escape_for_html(part));
        html.push(b'/');
        if i + 1 < parts.len() {
            html.extend_from_slice(b"</a>");
        }
    }
    html.extend_from_slice(b"</h1>\n");

    // Link to the parent directory
    if query_path != b"/" {
        let mut parent_dir = path::dir(&query_path).into_owned();
        if parent_dir != b"/" {
            parent_dir.push(b'/');
        }
        html.extend_from_slice("<div>📁 <a href=\"".as_bytes());
        html.extend(escape_for_attribute(&parent_dir));
        html.extend_from_slice(b"\">../</a></div>\n");
    }

    // Link to child directories, then files in the directory.
    // Note: The BTreeSets are already sorted by byte value.
    for (entries, icon, slash) in [(dir_entries, "📁", "/"), (file_entries, "📄", "")] {
        for entry in entries {
            html.extend_from_slice(format!("<div>{icon} <a href=\"").as_bytes());
            html.extend(escape_for_attribute(&path::join(&[&query_path, entry])));
            html.extend_from_slice(slash.as_bytes());
            html.extend_from_slice(b"\">");
            html.extend(escape_for_html(entry));
            html.extend_from_slice(slash.as_bytes());
            html.extend_from_slice(b"</a></div>\n");
        }
    }
    html
}

// This is used to make error messages platform-independent
fn pretty_print_path(fs: &dyn fs::FS, path: &[u8]) -> Vec<u8> {
    if let Some(mut rel_path) = fs.rel(fs.cwd(), path) {
        fix_slashes(&mut rel_path);
        return rel_path;
    }
    path.to_vec()
}

fn error(text: impl Into<String>) -> Error {
    Arc::new(std::io::Error::other(text.into()))
}

fn pick_port<T, E>(port: isize, mut listen: impl FnMut(u16) -> Result<T, E>) -> Result<T, E> {
    // Pick the port
    if port == 0 {
        // Default to picking a "800X" port
        for port in 8000..=8009 {
            if let Ok(listener) = listen(port) {
                return Ok(listener);
            }
        }
    }
    // Otherwise pick the provided port. Pick a random port if it is out of range.
    listen(u16::try_from(port).unwrap_or(0))
}

fn bind_listener(host: &str, port: isize) -> Result<TcpListener, Error> {
    pick_port(port, |port| {
        TcpListener::bind((host, port)).map_err(|err| {
            let addr = join_host_port(host, port);
            let network = if host.parse::<std::net::Ipv4Addr>().is_ok() { "tcp4" } else { "tcp" };
            let cause = fs::Error::from_io(&err);
            error(format!("listen {network} {addr}: bind: {cause}"))
        })
    })
}

fn join_host_port(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

// Note: std::net doesn't expose Go's InterfaceAddrs. Query the OS interface
// list without a shell or FFI. Retain loopback when the utility is unavailable.
fn interface_hosts(bound: IpAddr) -> Vec<String> {
    let mut hosts = Vec::new();
    let mut add = |address: &str| {
        let address = address.split(['%', '/']).next().unwrap();
        if let Ok(ip) = address.parse::<IpAddr>() {
            if ip.is_ipv4() == bound.is_ipv4()
                && !match ip {
                    IpAddr::V4(ip) => ip.is_link_local(),
                    IpAddr::V6(ip) => ip.is_unicast_link_local(),
                }
            {
                hosts.push(ip.to_string());
            }
        }
    };
    #[cfg(unix)]
    {
        for (program, args) in [
            ("/sbin/ifconfig", &["-a"][..]),
            ("/usr/sbin/ifconfig", &["-a"]),
            ("/sbin/ip", &["-o", "addr", "show"]),
            ("/usr/bin/ip", &["-o", "addr", "show"]),
        ] {
            if let Ok(output) = std::process::Command::new(program).args(args).output() {
                if output.status.success() {
                    for line in String::from_utf8_lossy(&output.stdout).lines() {
                        let mut words = line.split_ascii_whitespace();
                        if words.any(|word| matches!(word, "inet" | "inet6")) {
                            if let Some(ip) = words.next() {
                                add(ip.trim_start_matches("addr:"));
                            }
                        }
                    }
                    break;
                }
            }
        }
    }
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        if let Ok(output) =
            std::process::Command::new(std::path::Path::new(&root).join("System32/ipconfig.exe")).output()
        {
            add(if bound.is_ipv4() { "127.0.0.1" } else { "::1" });
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if line.contains("IPv4") || line.contains("IPv6") {
                    if let Some((_, ip)) = line.split_once(": ") {
                        add(ip.trim());
                    }
                }
            }
        }
    }
    #[cfg(not(any(unix, windows)))]
    add(if bound.is_ipv4() { "127.0.0.1" } else { "::1" });
    if hosts.is_empty() {
        hosts.push(if bound.is_ipv4() { "127.0.0.1" } else { "::1" }.into());
    }
    hosts
}

// Note: Keep the validation and handler construction separate from binding
// the socket. Tests can exercise the same handler without a network sandbox.
type TlsPemPair = (go_std::SharedBytes, go_std::SharedBytes);

fn prepare_with_tls(
    ctx: &ServeContext<'_>,
    serve_options: ServeOptions,
) -> Result<(ApiHandler, Option<TlsPemPair>), Error> {
    // Ignore disposed contexts
    if ctx.did_dispose {
        return Err(error("Cannot serve a disposed context"));
    }

    // Don't allow starting serve mode multiple times
    if ctx.handler.is_some() {
        return Err(error("Serve mode has already been enabled"));
    }
    if serve_options.keyfile.is_empty() != serve_options.certfile.is_empty() {
        return Err(error("Must specify both key and certificate for HTTPS"));
    }

    // Validate the "servedir" and "fallback" paths
    let abs = |path: &str, kind: &str| {
        if path.is_empty() {
            Ok(Vec::new())
        } else {
            ctx.real_fs.abs(path.as_bytes()).ok_or_else(|| error(format!("Invalid {kind} path: {path}")))
        }
    };
    let servedir = abs(&serve_options.servedir, "serve")?;
    let fallback = abs(&serve_options.fallback, "fallback")?;

    // Validate the CORS origins
    for origin in &serve_options.cors.origin {
        if origin.split_once('*').is_some_and(|(_, suffix)| suffix.contains('*')) {
            return Err(error(format!("Invalid origin: {origin}")));
        }
    }

    // Stuff related to the output directory only matters if there are entry points
    let mut outdir_path_prefix = Vec::new();
    if ctx.entry_points > 0 {
        // Don't allow serving when builds are written to stdout
        if ctx.write_to_stdout {
            let what = if ctx.entry_points == 1 { "an entry point" } else { "entry points" };
            return Err(error(format!("Cannot serve {what} without an output path")));
        }

        // Compute the output path prefix
        if !servedir.is_empty() && !ctx.abs_output_dir.is_empty() {
            // Make sure the output directory is contained in the "servedir" directory
            let Some(mut rel_path) = ctx.real_fs.rel(&servedir, &ctx.abs_output_dir) else {
                return Err(error(format!(
                    "Cannot compute relative path from {} to {}\n",
                    strconv::quote(&servedir),
                    strconv::quote(&ctx.abs_output_dir)
                )));
            };
            fix_slashes(&mut rel_path); // Fix paths on Windows
            if rel_path == b".." || rel_path.starts_with(b"../") {
                return Err(error(format!(
                    "Output directory {} must be contained in serve directory {}",
                    strconv::quote(&pretty_print_path(ctx.real_fs.as_ref(), &ctx.abs_output_dir)),
                    strconv::quote(&pretty_print_path(ctx.real_fs.as_ref(), &servedir))
                )));
            }
            if rel_path != b"." {
                outdir_path_prefix = rel_path;
            }
        }
    }

    // HTTPS-related files should be absolute paths
    let is_https = !serve_options.keyfile.is_empty();
    let tls_file = |path: &str| -> Result<(String, go_std::SharedBytes), Error> {
        let abs_path = abs(path, "HTTPS")?;
        let path = ctx.real_fs.eval_symlinks(&abs_path).unwrap_or(abs_path);
        let bytes = ctx.real_fs.read_file(&path).map_err(|err| Arc::new(err.original_error) as Error)?;
        Ok((strings::to_lower(&utf8::to_string_like_go(&path)), bytes))
    };
    let (certfile_to_lower, keyfile_to_lower, tls_pem) = if is_https {
        // Note: Validate both paths even when opening a listener isn't possible.
        let (cert_lower, cert_bytes) = tls_file(&serve_options.certfile)?;
        let (key_lower, key_bytes) = tls_file(&serve_options.keyfile)?;
        (cert_lower, key_lower, Some((cert_bytes, key_bytes)))
    } else {
        (String::new(), String::new(), None)
    };
    // The first build will just build normally
    Ok((
        ApiHandler {
            on_request: serve_options.on_request,
            outdir_path_prefix,
            abs_output_dir: ctx.abs_output_dir.clone(),
            public_path: ctx.public_path.clone(),
            servedir,
            keyfile_to_lower,
            certfile_to_lower,
            fallback,
            hosts: Vec::new(),
            cors_origin: serve_options.cors.origin,
            rebuild: ctx.rebuild.clone(),
            fs: ctx.real_fs.clone(),
            events: Mutex::default(),
            should_stop: AtomicBool::new(false),
            server: std::sync::OnceLock::new(),
        },
        tls_pem,
    ))
}

fn build_tls_config(cert_pem: &[u8], key_pem: &[u8]) -> Result<Arc<rustls::ServerConfig>, Error> {
    use rustls_pki_types::pem::PemObject;
    use rustls_pki_types::{CertificateDer, PrivateKeyDer};

    let mut certs = Vec::new();
    for item in CertificateDer::pem_slice_iter(cert_pem) {
        let cert = item.map_err(|err| error(format!("tls: failed to parse certificate: {err}")))?;
        certs.push(cert);
    }
    if certs.is_empty() {
        return Err(error("tls: failed to find any PEM data in certificate input"));
    }

    let key = PrivateKeyDer::from_pem_slice(key_pem).map_err(|err| match err {
        rustls_pki_types::pem::Error::NoItemsFound => error("tls: failed to find any PEM data in key input"),
        other => error(format!("tls: failed to parse private key: {other}")),
    })?;

    #[derive(Debug)]
    struct SingleCert(Arc<rustls::sign::CertifiedKey>);
    impl rustls::server::ResolvesServerCert for SingleCert {
        fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<rustls::sign::CertifiedKey>> {
            Some(Arc::clone(&self.0))
        }
    }

    let provider = Arc::new(rustls_rustcrypto::provider());
    let certified_key = rustls::sign::CertifiedKey::from_der(certs, key, provider.as_ref())
        .map_err(|err| error(format!("tls: {err}")))?;
    let leaf = certified_key.end_entity_cert().map_err(|err| error(format!("tls: {err}")))?;
    let end_entity = webpki::EndEntityCert::try_from(leaf)
        .map_err(|err| error(format!("tls: failed to parse certificate: {err}")))?;
    let schemes = provider.signature_verification_algorithms.supported_schemes();
    let signer =
        certified_key.key.choose_scheme(&schemes).ok_or_else(|| error("tls: private key type is not supported"))?;
    let probe = b"esbuild-tls-key-check";
    let sig = signer.sign(probe).map_err(|err| error(format!("tls: {err}")))?;
    let algs = provider
        .signature_verification_algorithms
        .mapping
        .iter()
        .find_map(|(scheme, algs)| (*scheme == signer.scheme()).then_some(*algs))
        .unwrap_or(&[]);
    if !algs.iter().any(|alg| end_entity.verify_signature(*alg, probe, &sig).is_ok()) {
        return Err(error("tls: private key does not match public key"));
    }

    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| error(format!("tls: {err}")))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(SingleCert(Arc::new(certified_key))));
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

#[cfg(test)]
fn prepare(ctx: &ServeContext<'_>, serve_options: ServeOptions) -> Result<ApiHandler, Error> {
    prepare_with_tls(ctx, serve_options).map(|(handler, _)| handler)
}

pub(crate) fn serve_impl(ctx: ServeContext<'_>, mut serve_options: ServeOptions) -> Result<ServeResult, Error> {
    let requested_host = std::mem::take(&mut serve_options.host);
    let port = serve_options.port;
    let (mut handler, tls_pem) = prepare_with_tls(&ctx, serve_options)?;
    let is_https = handler.has_secrets();
    let tls_config = match tls_pem {
        Some((cert_pem, key_pem)) => Some(build_tls_config(&cert_pem, &key_pem)?),
        None => None,
    };
    // Determine the host
    let host = if requested_host.is_empty() { "0.0.0.0" } else { &requested_host };
    let host_is_ip = host.parse::<IpAddr>().is_ok();

    let listener = bind_listener(host, port)?;
    // Extract the real port in case we passed a port of "0"
    let addr = listener.local_addr().map_err(|err| Arc::new(err) as Error)?;
    let mut result = ServeResult { port: addr.port(), hosts: Vec::new() };

    // Build up a list of all hosts we use
    if addr.ip().is_unspecified() {
        // If this is "0.0.0.0" or "::", list all relevant IP addresses
        result.hosts = interface_hosts(addr.ip());
    } else {
        result.hosts.push(addr.ip().to_string());
    }
    // If the host isn't a valid IP address, add it to the list of allowed hosts.
    // For example, mapping "local.example.com" to "127.0.0.1" in "/etc/hosts"
    // and then using "--serve=local.example.com:8000" should make it possible to
    // successfully visit "http://local.example.com:8000/" in a browser.
    if !host_is_ip {
        result.hosts.push(host.to_owned());
    }

    handler.hosts.clone_from(&result.hosts);
    let handler = Arc::new(handler);

    // Create the server. Note: TcpListener::bind and Server::start report
    // startup failures synchronously so Go's hackListener isn't needed.
    let weak = Arc::downgrade(&handler);
    let server = http::Server::start(listener, tls_config, move |req| match weak.upgrade() {
        Some(handler) => handler.serve_http(req),
        None => Response::new(503, []),
    })
    .map_err(|err| Arc::new(err) as Error)?;
    let _ = handler.server.set(server);

    // There appears to be some issue with Linux (but not with macOS) where
    // destroying and recreating a server with the same port as the previous
    // server had sometimes causes subsequent connections to fail with
    // ECONNRESET (shows up in node as "Error: socket hang up").
    //
    // I think the problem is sort of that Go sets SO_REUSEADDR to 1 for listener
    // sockets (specifically in "setDefaultListenerSockopts"). In some ways this
    // is good, because it's more convenient for the user if the port is the
    // same. However, I believe this sends a TCP RST packet to kill any previous
    // connections. That can then be received by clients attempting to connect
    // to the new server.
    //
    // As a hack to work around this problem, we wait for an additional short
    // amount of time before returning. I observed this problem even with a 5ms
    // timeout but I did not observe this problem with a 10ms timeout. So I'm
    // setting this timeout to 50ms to be extra safe.
    std::thread::sleep(Duration::from_millis(50));

    // Only set the context handler if the server started successfully
    *ctx.handler = Some(handler.clone());

    // Print the URL(s) that the server can be reached at
    if ctx.log_options.log_level <= logger::LevelInfo {
        print_urls(&handler.hosts, result.port, is_https, ctx.log_options.color);
    }

    // Start the first build shortly after this function returns (but not
    // immediately so that stuff we print right after this will come first).
    //
    // This also helps the CLI not do two builds when serve and watch mode
    // are enabled together. Watch mode is enabled after serve mode because
    // we want the stderr output for watch to come after the stderr output for
    // serve, but watch mode will do another build if the current build is
    // not a watch mode build.
    let _ = std::thread::Builder::new().spawn(move || {
        std::thread::sleep(Duration::from_millis(10));
        handler.rebuild();
    });
    Ok(result)
}

impl ApiHandler {
    // When stop is called, block further rebuilds and then close the server
    pub(crate) fn stop(&self) {
        self.should_stop.store(true, Ordering::Release);

        // Close all open event streams
        self.events.lock().unwrap().active_streams.clear();
        // Close the server and wait for it to close
        if let Some(server) = self.server.get() {
            server.stop();
        }
    }
}

fn print_urls(hosts: &[String], port: u16, https: bool, use_color: logger::UseColor) {
    logger::print_text_with_color(logger::OsFile::Stderr, use_color, |colors| format_urls(hosts, port, https, colors));
}

fn format_urls(hosts: &[String], port: u16, https: bool, colors: logger::Colors) -> String {
    use std::fmt::Write;
    let mut sb = String::from(colors.reset);
    // Determine the host kinds
    let mut kinds = Vec::new();
    let mut max_len = 0;
    for host in hosts {
        let kind = if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()) { "Local" } else { "Network" };
        kinds.push(kind);
        max_len = max_len.max(kind.len());
    }

    // Pretty-print the host list
    let protocol = if https { "https" } else { "http" };
    for (host, kind) in hosts.iter().zip(kinds) {
        write!(
            sb,
            "\n > {kind}:{} {}{protocol}://{}/{}",
            " ".repeat(max_len - kind.len()),
            colors.underline,
            join_host_port(host, port),
            colors.reset
        )
        .unwrap();
    }
    sb.push_str("\n\n");
    sb
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod tests;
