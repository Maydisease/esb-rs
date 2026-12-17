//! Compares this crate against output captured from the real Go
//! implementation. Regenerate the data with "tools/run_oracle.sh fs".
//!
//! The part of this that uses the real file system builds a directory tree
//! in the temporary directory, and replays the same operations on it that
//! the Go program did. What comes out depends on the platform (error
//! messages, whether file names are case-sensitive), so that part is only
//! checked on the same kind of platform that the data was generated on.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use esbuild_fs::*;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    bytes.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

fn err_text(err: Option<&Error>) -> String {
    match err {
        None => "ok".to_string(),
        Some(err) => format!("err:{err}"),
    }
}

fn entries_text(fs: &dyn FS, entries: &DirEntries, clean: &dyn Fn(&[u8]) -> Vec<u8>) -> String {
    let mut parts = Vec::new();
    for key in entries.sorted_keys() {
        let (entry, _) = entries.get(&key);
        let entry = entry.unwrap();
        parts.push(format!("{}:{}:{}", hex(&key), entry.kind(fs) as u8, hex(clean(entry.symlink(fs)))));
    }
    parts.join(",")
}

// The fields before and after the "=" separator
fn split_fields<'a>(fields: &[&'a str]) -> (Vec<Vec<u8>>, &'a str) {
    let i = fields.iter().position(|&field| field == "=").unwrap();
    (fields[..i].iter().map(|field| unhex(field)).collect(), fields[i + 1])
}

struct Real {
    root: Vec<u8>,
    parent: Vec<u8>,
    fs: Option<Arc<dyn FS>>,
    watch: Option<Arc<dyn FS>>,
    watch_data: WatchData,
}

fn replace(mut text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut result = Vec::new();
    while let Some(i) = text.windows(from.len()).position(|window| window == from) {
        result.extend_from_slice(&text[..i]);
        result.extend_from_slice(to);
        text = &text[i + from.len()..];
    }
    result.extend_from_slice(text);
    result
}

impl Real {
    fn clean(&self, text: &[u8]) -> Vec<u8> {
        replace(&replace(text, &self.root, b"$ROOT"), &self.parent, b"$PARENT")
    }

    fn clean_err(&self, err: Option<&Error>) -> String {
        match err {
            None => "ok".to_string(),
            Some(err) => format!("err:{}", String::from_utf8(self.clean(&err.to_bytes())).unwrap()),
        }
    }

    fn path(&self, rel: &[u8]) -> Vec<u8> {
        [self.root.as_slice(), b"/", rel].concat()
    }
}

// Deletes the temporary directory when the test is done, even if it fails
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn symlink(target: &[u8], path: &[u8]) {
    std::os::unix::fs::symlink(os_path(target), os_path(path)).unwrap();
}

#[cfg(not(unix))]
fn symlink(_target: &[u8], _path: &[u8]) {
    unreachable!("the data wasn't generated on this platform");
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/fs.tsv");
    let mut counts: HashMap<String, usize> = HashMap::new();
    let unix = GoFilepath { cwd: b"/cwd/dir".to_vec(), is_windows: false, path_separator: b'/' };
    let windows = GoFilepath { cwd: b"C:\\cwd\\dir".to_vec(), is_windows: true, path_separator: b'\\' };
    let mut mock: Option<Arc<dyn FS>> = None;

    // Set up a place for the tests that use the real file system
    let temp = std::env::temp_dir().join(format!("esbuild-fs-golden-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    let _remove = RemoveOnDrop(temp.clone());
    let root = os_bytes(std::fs::canonicalize(&temp).unwrap().into_os_string());
    let parent = root[..root.iter().rposition(|&b| matches!(b, b'/' | b'\\')).unwrap()].to_vec();
    let mut real = Real { root, parent, fs: None, watch: None, watch_data: WatchData::default() };
    let mut skip_real = false;
    let mut chain_len = 0;

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        let is_real = matches!(f[0], "real" | "watch" | "real-setup");
        if is_real && skip_real {
            continue;
        }
        let kind = if matches!(f[0], "mock" | "real") { format!("{} {}", f[0], f[1]) } else { f[0].to_string() };
        *counts.entry(kind).or_default() += 1;

        match f[0] {
            "fp" => {
                let fp = if f[1] == "1" { &windows } else { &unix };
                let p = unhex(f[2]);
                let actual = [
                    fp.is_abs(&p).to_string(),
                    hex(fp.abs(&p)),
                    hex(fp.clean(&p)),
                    hex(fp.base(&p)),
                    hex(fp.dir(&p)),
                    hex(fp.ext(&p)),
                    fp.volume_name_len(&p).to_string(),
                ];
                assert_eq!(actual[..], f[3..], "{context}: {p:?} (is_abs, abs, clean, base, dir, ext, volume)");
            }

            "fpjoin" => {
                let fp = if f[1] == "1" { &windows } else { &unix };
                let (parts, expected) = split_fields(&f[2..]);
                let parts: Vec<&[u8]> = parts.iter().map(|part| &part[..]).collect();
                assert_eq!(hex(fp.join(&parts)), expected, "{context}: join({parts:?})");
            }

            "fprel" => {
                let fp = if f[1] == "1" { &windows } else { &unix };
                let (a, b) = (unhex(f[2]), unhex(f[3]));
                let result = fp.rel(&a, &b);
                assert_eq!(err_text(result.as_ref().err()), f[4], "{context}: rel({a:?}, {b:?})");
                assert_eq!(hex(result.unwrap_or_default()), f[5], "{context}: rel({a:?}, {b:?})");
            }

            "fprel-bytes" => {
                let fp = if f[1] == "1" { &windows } else { &unix };
                let result = fp.rel(&unhex(f[2]), &unhex(f[3]));
                let err = match &result {
                    Ok(_) => b"ok".to_vec(),
                    Err(e) => [b"err:".as_slice(), &e.to_bytes()].concat(),
                };
                assert_eq!(hex(result.unwrap_or_default()), f[4], "{context}");
                assert_eq!(hex(err), f[5], "{context}");
            }

            "relative-cwd-bytes" => {
                let options = RealFSOptions { abs_working_dir: unhex(f[1]), ..Default::default() };
                assert_eq!(err_text(real_fs(options).err().as_ref()), f[2], "{context}");
            }

            "mockfiles" => {
                let kind = if f[1] == "1" { MockWindows } else { MockUnix };
                let count: usize = f[3].parse().unwrap();
                let files: Vec<(Vec<u8>, Vec<u8>)> =
                    (0..count).map(|i| (unhex(f[4 + i * 2]), unhex(f[5 + i * 2]))).collect();
                let cwd = unhex(f[2]);
                let fs = mock_fs(files, kind, &cwd);
                assert_eq!(fs.cwd(), cwd, "{context}");
                mock = Some(fs);
            }

            "mock" => {
                let fs = &**mock.as_ref().unwrap();
                match f[1] {
                    "readdir" => {
                        let dir = unhex(f[2]);
                        let result = fs.read_directory(&dir);
                        assert_eq!(err_text(result.as_ref().err().map(|err| &err.canonical_error)), f[3], "{context}");
                        let entries = result.unwrap_or_default();
                        assert_eq!(entries_text(fs, &entries, &<[u8]>::to_vec), f[4], "{context}: {dir:?}");
                        assert_eq!(entries.peek_entry_count().to_string(), f[5], "{context}: {dir:?}");
                    }

                    "get" => {
                        let (dir, query) = (unhex(f[2]), unhex(f[3]));
                        let entries = fs.read_directory(&dir).unwrap_or_default();
                        let (entry, different) = entries.get(&query);
                        let result = match entry {
                            None => "nil".to_string(),
                            Some(entry) => format!("{}:{}", hex(entry.base()), entry.kind(fs) as u8),
                        };
                        let different = match different {
                            None => "nil".to_string(),
                            Some(diff) => format!("{}:{}:{}", hex(diff.dir), hex(diff.query), hex(diff.actual)),
                        };
                        assert_eq!([&result[..], &different[..]], f[4..], "{context}: {dir:?} {query:?}");
                    }

                    "readfile" => {
                        let path = unhex(f[2]);
                        let result = fs.read_file(&path);
                        assert_eq!(err_text(result.as_ref().err().map(|err| &err.canonical_error)), f[3], "{context}");
                        assert_eq!(hex(&result.unwrap_or_default()[..]), f[4], "{context}: {path:?}");

                        // An opened file has to have the same contents
                        match fs.open_file(&path) {
                            Err(err) => assert_eq!(err_text(Some(&err.canonical_error)), f[3], "{context}"),
                            Ok(mut opened) => {
                                let len = opened.len();
                                assert_eq!(hex(opened.read(0, len).unwrap()), f[4], "{context}: {path:?}");
                                opened.close().unwrap();
                            }
                        }
                    }

                    "paths" => {
                        let p = unhex(f[2]);
                        let abs = fs.abs(&p);
                        let actual = [
                            fs.is_abs(&p).to_string(),
                            abs.is_some().to_string(),
                            hex(abs.unwrap_or_default()),
                            hex(fs.dir(&p)),
                            hex(fs.base(&p)),
                            hex(fs.ext(&p)),
                        ];
                        assert_eq!(actual[..], f[3..], "{context}: {p:?} (is_abs, abs ok, abs, dir, base, ext)");
                    }

                    "join" => {
                        let (parts, expected) = split_fields(&f[2..]);
                        let parts: Vec<&[u8]> = parts.iter().map(|part| &part[..]).collect();
                        assert_eq!(hex(fs.join(&parts)), expected, "{context}: join({parts:?})");
                    }

                    "rel" => {
                        let (a, b) = (unhex(f[2]), unhex(f[3]));
                        let rel = fs.rel(&a, &b);
                        assert_eq!(rel.is_some().to_string(), f[4], "{context}: rel({a:?}, {b:?})");
                        assert_eq!(hex(rel.unwrap_or_default()), f[5], "{context}: rel({a:?}, {b:?})");
                    }

                    kind => panic!("{context}: unknown kind {kind:?}"),
                }
            }

            "virtual" => {
                let p = unhex(f[1]);
                let result = parse_yarn_pnp_virtual_path(&p);
                assert_eq!(result.is_some().to_string(), f[2], "{context}: {p:?}");
                let (prefix, suffix) = result.unwrap_or_default();
                assert_eq!([hex(prefix), hex(suffix)][..], f[3..], "{context}: {p:?}");
            }

            // Replayed in fs_zip::tests with a mock inner filesystem, even
            // when the host OS refuses to open a path containing invalid UTF-8.
            "byte-zip" => {}

            "real-setup" => {
                let path = real.path(&unhex(f[2]));
                match f[1] {
                    "mkdir" => std::fs::create_dir_all(os_path(&path)).unwrap(),
                    "file" => std::fs::write(os_path(&path), unhex(f[3])).unwrap(),
                    "symlink" => {
                        if cfg!(unix) {
                            symlink(&replace(&unhex(f[3]), b"$ROOT", &real.root), &path);
                        }
                    }
                    kind => panic!("{context}: unknown kind {kind:?}"),
                }
            }

            "real-platform" => {
                let os = if f[1] == "darwin" { "macos" } else { f[1] };
                let is_case_insensitive = std::fs::metadata(os_path(&real.path(b"SRC"))).is_ok();
                skip_real = os != std::env::consts::OS || is_case_insensitive.to_string() != f[2];
                if skip_real {
                    eprintln!("note: skipping the real file system (the data is from {} {})", f[1], f[2]);
                    continue;
                }
                let options = RealFSOptions { abs_working_dir: real.root.clone(), ..Default::default() };
                real.fs = Some(real_fs(options).unwrap());
                let options =
                    RealFSOptions { abs_working_dir: real.root.clone(), want_watch_data: true, ..Default::default() };
                real.watch = Some(real_fs(options).unwrap());
            }

            "real" => {
                let fs = &**real.fs.as_ref().unwrap();
                let clean = |text: &[u8]| real.clean(text);
                let errors = |err: Option<&ReadError>| {
                    [
                        real.clean_err(err.map(|err| &err.canonical_error)),
                        real.clean_err(err.map(|err| &err.original_error)),
                    ]
                };
                match f[1] {
                    "cwd" => assert_eq!(hex(clean(fs.cwd())), f[2], "{context}"),

                    "readdir" => {
                        let rel = unhex(f[2]);
                        let result = fs.read_directory(&real.path(&rel));
                        assert_eq!(errors(result.as_ref().err())[..], f[3..5], "{context}: {rel:?}");
                        let entries = result.unwrap_or_default();
                        assert_eq!(entries_text(fs, &entries, &clean), f[5], "{context}: {rel:?}");
                    }

                    "readfile" => {
                        let rel = unhex(f[2]);
                        let result = fs.read_file(&real.path(&rel));
                        assert_eq!(errors(result.as_ref().err())[..], f[3..5], "{context}: {rel:?}");
                        assert_eq!(hex(&result.unwrap_or_default()[..]), f[5], "{context}: {rel:?}");
                    }

                    "openfile" => {
                        let rel = unhex(f[2]);
                        let result = fs.open_file(&real.path(&rel));
                        assert_eq!(errors(result.as_ref().err())[..], f[3..5], "{context}: {rel:?}");
                        let mut text = String::new();
                        if let Ok(mut opened) = result {
                            let length = opened.len();
                            let part = opened.read(length / 3, length);
                            let eof = opened.read(length, length + 1);
                            text = format!(
                                "{}:{}:{}:{}",
                                length,
                                real.clean_err(part.as_ref().err()),
                                hex(part.unwrap_or_default()),
                                real.clean_err(eof.as_ref().err()),
                            );
                            opened.close().unwrap();
                        }
                        assert_eq!(text, f[5], "{context}: {rel:?}");
                    }

                    "evalsymlinks" => {
                        let rel = unhex(f[2]);
                        let result = fs.eval_symlinks(&real.path(&rel));
                        assert_eq!(result.is_some().to_string(), f[3], "{context}: {rel:?}");
                        assert_eq!(hex(clean(&result.unwrap_or_default())), f[4], "{context}: {rel:?}");
                    }

                    "paths" => {
                        let p = replace(&unhex(f[2]), b"$ROOT", &real.root);
                        let abs = fs.abs(&p);
                        let mut rel = fs.rel(&real.root, &p);
                        if fs.is_abs(&p) && !p.starts_with(&real.root) {
                            // This depends on how deeply nested the temporary directory is
                            rel = rel.map(|_| Vec::new());
                        }
                        let actual = [
                            fs.is_abs(&p).to_string(),
                            abs.is_some().to_string(),
                            hex(clean(&abs.unwrap_or_default())),
                            hex(clean(&fs.dir(&p))),
                            hex(fs.base(&p)),
                            hex(fs.ext(&p)),
                            hex(clean(&fs.join(&[&real.root, &p, b"x"]))),
                            rel.is_some().to_string(),
                            hex(rel.unwrap_or_default()),
                        ];
                        assert_eq!(actual[..], f[3..], "{context}: {p:?}");
                    }

                    "chain" => {
                        let n = f[2].parse::<usize>().unwrap();
                        while chain_len < n {
                            let target =
                                if chain_len == 0 { "top.txt".to_string() } else { format!("chain-{chain_len}") };
                            chain_len += 1;
                            symlink(target.as_bytes(), &real.path(format!("chain-{chain_len}").as_bytes()));
                        }
                        let result = fs.eval_symlinks(&real.path(format!("chain-{n}").as_bytes()));
                        assert_eq!(result.is_some().to_string(), f[4], "{context}");
                        assert_eq!(hex(clean(&result.unwrap_or_default())), f[3], "{context}");
                    }

                    "path-error" => {
                        let err = fs.read_file(&real.path(&unhex(f[2]))).unwrap_err();
                        for (bytes, expected) in [(err.canonical_error.to_bytes(), f[3]), (err.to_bytes(), f[4])] {
                            assert_eq!(hex([b"err:".as_slice(), &real.clean(&bytes)].concat()), expected, "{context}");
                        }
                    }

                    "relative-cwd" => {
                        let options =
                            RealFSOptions { abs_working_dir: b"relative/path".to_vec(), ..Default::default() };
                        assert_eq!(err_text(real_fs(options).err().as_ref()), f[2], "{context}");
                    }

                    "mkdirall" => {
                        let rel = unhex(f[2]);
                        let path = real.path(&rel);
                        let result = mkdir_all(fs, &path, 0o755);
                        assert_eq!(real.clean_err(result.as_ref().err()), f[3], "{context}: {rel:?}");
                        let is_dir = std::fs::metadata(os_path(&path)).is_ok_and(|info| info.is_dir());
                        assert_eq!(is_dir.to_string(), f[4], "{context}: {rel:?}");
                    }

                    kind => panic!("{context}: unknown kind {kind:?}"),
                }
            }

            // Watch mode is a script of operations
            "watch" => {
                let (args, expected) = split_fields(&f[1..]);
                let fs = &**real.watch.as_ref().unwrap();
                let path = if args.len() > 1 { real.path(&args[1]) } else { Vec::new() };
                let result = match std::str::from_utf8(&args[0]).unwrap() {
                    "write" => {
                        std::fs::write(os_path(&path), &args[2]).unwrap();
                        Vec::new()
                    }
                    "mkdir" => {
                        std::fs::create_dir(os_path(&path)).unwrap();
                        Vec::new()
                    }
                    "remove" => {
                        if std::fs::metadata(os_path(&path)).unwrap().is_dir() {
                            std::fs::remove_dir(os_path(&path)).unwrap();
                        } else {
                            std::fs::remove_file(os_path(&path)).unwrap();
                        }
                        Vec::new()
                    }
                    "oldtime" => {
                        // Files that were just written are too new to have a usable modification key
                        let old = SystemTime::now() - Duration::from_secs(60 * 60);
                        std::fs::File::options().write(true).open(os_path(&path)).unwrap().set_modified(old).unwrap();
                        Vec::new()
                    }
                    "readdir" => {
                        let result = fs.read_directory(&path);
                        real.clean_err(result.as_ref().err().map(|err| &err.canonical_error)).into_bytes()
                    }
                    "get" => {
                        let entries = fs.read_directory(&path).unwrap_or_default();
                        entries.get(&args[2]).0.is_some().to_string().into_bytes()
                    }
                    "sortedkeys" => fs.read_directory(&path).unwrap_or_default().sorted_keys().join(&b','),
                    "readfile" => {
                        let result = fs.read_file(&path);
                        real.clean_err(result.as_ref().err().map(|err| &err.canonical_error)).into_bytes()
                    }
                    "modkey" => real.clean_err(fs.mod_key(&path).as_ref().err()).into_bytes(),
                    "snapshot" => {
                        real.watch_data = fs.watch_data();
                        real.watch_data.paths.len().to_string().into_bytes()
                    }
                    "check" => {
                        let mut keys: Vec<&Vec<u8>> = real.watch_data.paths.keys().collect();
                        keys.sort();
                        let parts: Vec<Vec<u8>> = keys
                            .iter()
                            .map(|key| {
                                [real.clean(key), b"=".to_vec(), real.clean(&real.watch_data.paths[*key]())].concat()
                            })
                            .collect();
                        parts.join(&b',')
                    }
                    op => panic!("{context}: unknown operation {op:?}"),
                };
                assert_eq!(result, unhex(expected), "{context}: {args:?}");
            }

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    let mut minimums = vec![
        ("fp", 10060),
        ("fprel-bytes", 18),
        ("relative-cwd-bytes", 3),
        ("fpjoin", 10000),
        ("fprel", 10000),
        ("mock readdir", 100),
        ("mock get", 500),
        ("mock readfile", 25),
        ("mock paths", 1600),
        ("mock join", 1600),
        ("mock rel", 1600),
        ("virtual", 4013),
    ];
    if !skip_real {
        minimums.extend([
            ("real readdir", 60),
            ("real readfile", 50),
            ("real openfile", 50),
            ("real evalsymlinks", 15),
            ("real paths", 10),
            ("real mkdirall", 6),
            ("real chain", 3),
            ("watch", 50),
        ]);
    }
    for (kind, minimum) in minimums {
        assert!(counts.get(kind).copied().unwrap_or(0) >= minimum, "not enough {kind:?} cases");
    }
}

#[cfg(unix)]
#[test]
fn unix_path_bytes_and_errors() {
    use std::os::unix::ffi::OsStrExt;

    let name = b"/raw/\xff\xe2\x82.js";
    assert_eq!(os_path(name).as_os_str().as_bytes(), name);
    assert_eq!(os_bytes(std::ffi::OsStr::from_bytes(name).to_owned()), name);
    let err = Error::PathError { op: "open", path: name.to_vec(), err: Box::new(ENOENT) };
    assert_eq!(err.to_bytes(), b"open /raw/\xff\xe2\x82.js: no such file or directory");
    assert_eq!(err.to_string(), r"open /raw/\xff\xe2\x82.js: no such file or directory");
}

// Run independently of the platform that generated the checked-in data.
#[cfg(unix)]
#[test]
fn unix_real_fs_raw_filename() {
    use std::os::unix::ffi::OsStrExt;

    let temp = std::env::temp_dir().join(format!("esbuild-fs-raw-{}", std::process::id()));
    std::fs::create_dir(&temp).unwrap();
    let _remove = RemoveOnDrop(temp.clone());
    let root = std::fs::canonicalize(temp).unwrap();
    let name = b"Raw-\xff.txt";
    let file = root.join(std::ffi::OsStr::from_bytes(name));
    if let Err(err) = std::fs::write(&file, b"contents") {
        // APFS rejects invalid UTF-8. A macOS sandbox can return EPERM
        // before APFS sees the path. Check that ordinary files are writable.
        let eilseq = if cfg!(target_os = "macos") {
            92
        } else if cfg!(target_os = "freebsd") {
            86
        } else {
            84
        };
        let code = err.raw_os_error();
        if code == Some(22) || code == Some(eilseq) || (cfg!(target_os = "macos") && code == Some(1)) {
            std::fs::write(root.join("control"), b"ok").unwrap();
            eprintln!("note: the filesystem rejected a non-UTF-8 filename: {err}");
            return;
        }
        panic!("creating raw filename: {err}");
    }

    let old = SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
    std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(name), root.join("link")).unwrap();
    let cwd = root.as_os_str().as_bytes();
    let fs =
        real_fs(RealFSOptions { abs_working_dir: cwd.to_vec(), want_watch_data: true, ..Default::default() }).unwrap();
    let entries = fs.read_directory(cwd).unwrap();
    assert_eq!(entries.sorted_keys(), [name.as_slice(), b"link"]);
    let (entry, diff) = entries.get(b"RAW-\xff.TXT");
    assert_eq!(diff.unwrap().actual, name);
    let entry = entry.unwrap();
    assert_eq!(entry.kind(&*fs), FileEntry);
    let path = fs.join(&[cwd, entry.base()]);
    assert_eq!(path, file.as_os_str().as_bytes());
    assert_eq!(entries.get(b"link").0.unwrap().symlink(&*fs), path);
    assert_eq!(fs.eval_symlinks(&path).unwrap(), path);
    assert_eq!(&*fs.read_file(&path).unwrap(), b"contents");
    let mut opened = fs.open_file(&path).unwrap();
    assert_eq!(opened.read(1, 5).unwrap(), b"onte");
    opened.close().unwrap();
    fs.mod_key(&path).unwrap();
    let watch = fs.watch_data();
    assert!(watch.paths[&path]().is_empty());
    assert!(watch.paths[cwd]().is_empty());
    std::fs::remove_file(file).unwrap();
    assert_eq!(watch.paths[&path](), path);
    assert_eq!(watch.paths[cwd](), cwd);
    assert_eq!(
        fs.read_file(&path).unwrap_err().to_bytes(),
        [b"open ".as_slice(), &path, b": no such file or directory"].concat()
    );
    mkdir_all(&*fs, &fs.join(&[cwd, b"dir-\xfe", b"nested"]), 0o755).unwrap();
    let raw_dir = fs.join(&[cwd, b"dir-\xfe"]);
    let other = real_fs(RealFSOptions { abs_working_dir: raw_dir.clone(), ..Default::default() }).unwrap();
    assert_eq!(other.cwd(), raw_dir);
}
