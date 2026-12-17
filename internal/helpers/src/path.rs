use go_url::URL;

pub fn is_inside_node_modules(path: impl AsRef<[u8]>) -> bool {
    let mut path = path.as_ref();
    loop {
        // This is written in a platform-independent manner because it's run on
        // user-specified paths which can be arbitrary non-file-system things. So
        // for example Windows paths may end up being used on Unix or URLs may end
        // up being used on Windows. Be consistently agnostic to which kind of
        // slash is used on all platforms.
        let Some(slash) = path.iter().rposition(|&b| b == b'/' || b == b'\\') else {
            return false;
        };
        let (dir, base) = (&path[..slash], &path[slash + 1..]);
        if base == b"node_modules" {
            return true;
        }
        path = dir;
    }
}

pub fn is_file_url(file_url: &URL) -> bool {
    file_url.scheme == "file"
        && (file_url.host.is_empty() || file_url.host == b"localhost")
        && file_url.path.starts_with(b"/")
}

pub fn file_url_from_file_path(file_path: impl AsRef<[u8]>) -> URL {
    // Append a trailing slash so that resolving the URL includes the trailing
    // directory, and turn Windows-style paths with volumes into URL-style paths:
    //
    //   "/Users/User/Desktop" => "/Users/User/Desktop/"
    //   "C:\\Users\\User\\Desktop" => "/C:/Users/User/Desktop/"
    //
    // Note: Despite the comment above, Go only adds a *leading* slash.
    let file_path = file_path.as_ref();
    let mut path = Vec::with_capacity(file_path.len() + 1);
    if !matches!(file_path.first(), Some(b'/' | b'\\')) {
        path.push(b'/');
    }
    path.extend(file_path.iter().map(|&c| if c == b'\\' { b'/' } else { c }));
    URL { scheme: "file".into(), path, ..Default::default() }
}

pub fn file_path_from_file_url(fs: &dyn fs::FS, file_url: &URL) -> String {
    // Note: fs paths in this port are UTF-8 strings. Keep the original bytes
    // available separately for URLs that decode to an invalid UTF-8 path.
    let path = file_path_from_file_url_bytes(fs, file_url);
    String::from_utf8(path).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

pub fn file_path_from_file_url_bytes(fs: &dyn fs::FS, file_url: &URL) -> Vec<u8> {
    let path = &file_url.path;

    // Convert URL-style paths back into Windows-style paths if needed:
    //
    //   "/C:/Users/User/foo.js.map" => "C:\\Users\\User\\foo.js.map"
    //
    if !fs.cwd().starts_with('/') {
        let path = path.strip_prefix(b"/").unwrap_or(path);
        // This is needed for "filepath.Rel()" to work
        return path.iter().map(|&c| if c == b'/' { b'\\' } else { c }).collect();
    }

    path.clone()
}
