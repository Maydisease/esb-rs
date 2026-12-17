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

fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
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

fn entries_text(fs: &dyn FS, entries: &DirEntries, clean: &dyn Fn(&str) -> String) -> String {
    let mut parts = Vec::new();
    for key in entries.sorted_keys() {
        let (entry, _) = entries.get(&key);
        let entry = entry.unwrap();
        parts.push(format!("{}:{}:{}", hex(&key), entry.kind(fs) as u8, hex(clean(entry.symlink(fs)))));
    }
    parts.join(",")
}

// The fields before and after the "=" separator
fn split_fields<'a>(fields: &[&'a str]) -> (Vec<String>, &'a str) {
    let i = fields.iter().position(|&field| field == "=").unwrap();
    (fields[..i].iter().map(|field| unhex_str(field)).collect(), fields[i + 1])
}

struct Real {
    root: String,
    parent: String,
    fs: Option<Arc<dyn FS>>,
    watch: Option<Arc<dyn FS>>,
    watch_data: WatchData,
}

impl Real {
    fn clean(&self, text: &str) -> String {
        text.replace(&self.root, "$ROOT").replace(&self.parent, "$PARENT")
    }

    fn path(&self, rel: &str) -> String {
        format!("{}/{}", self.root, rel)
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
fn symlink(target: &str, path: &str) {
    std::os::unix::fs::symlink(target, path).unwrap();
}

#[cfg(not(unix))]
fn symlink(_target: &str, _path: &str) {
    unreachable!("the data wasn't generated on this platform");
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/fs.tsv");
    let mut counts: HashMap<String, usize> = HashMap::new();
    let unix = GoFilepath { cwd: "/cwd/dir".to_string(), is_windows: false, path_separator: b'/' };
    let windows = GoFilepath { cwd: "C:\\cwd\\dir".to_string(), is_windows: true, path_separator: b'\\' };
    let mut mock: Option<Arc<dyn FS>> = None;

    // Set up a place for the tests that use the real file system
    let temp = std::env::temp_dir().join(format!("esbuild-fs-golden-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    let _remove = RemoveOnDrop(temp.clone());
    let root = std::fs::canonicalize(&temp).unwrap().to_string_lossy().into_owned();
    let parent = root[..root.rfind(['/', '\\']).unwrap()].to_string();
    let mut real = Real { root, parent, fs: None, watch: None, watch_data: WatchData::default() };
    let mut skip_real = false;

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        let is_real = matches!(f[0], "real" | "watch");
        if is_real && skip_real {
            continue;
        }
        let kind = if matches!(f[0], "mock" | "real") { format!("{} {}", f[0], f[1]) } else { f[0].to_string() };
        *counts.entry(kind).or_default() += 1;

        match f[0] {
            "fp" => {
                let fp = if f[1] == "1" { &windows } else { &unix };
                let p = unhex_str(f[2]);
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
                let parts: Vec<&str> = parts.iter().map(|part| &part[..]).collect();
                assert_eq!(hex(fp.join(&parts)), expected, "{context}: join({parts:?})");
            }

            "fprel" => {
                let fp = if f[1] == "1" { &windows } else { &unix };
                let (a, b) = (unhex_str(f[2]), unhex_str(f[3]));
                let result = fp.rel(&a, &b);
                assert_eq!(err_text(result.as_ref().err()), f[4], "{context}: rel({a:?}, {b:?})");
                assert_eq!(hex(result.unwrap_or_default()), f[5], "{context}: rel({a:?}, {b:?})");
            }

            "mockfiles" => {
                let kind = if f[1] == "1" { MockWindows } else { MockUnix };
                let count: usize = f[3].parse().unwrap();
                let files: Vec<(String, Vec<u8>)> =
                    (0..count).map(|i| (unhex_str(f[4 + i * 2]), unhex(f[5 + i * 2]))).collect();
                mock = Some(mock_fs(files, kind, &unhex_str(f[2])));
            }

            "mock" => {
                let fs = &**mock.as_ref().unwrap();
                match f[1] {
                    "readdir" => {
                        let dir = unhex_str(f[2]);
                        let result = fs.read_directory(&dir);
                        assert_eq!(err_text(result.as_ref().err().map(|err| &err.canonical_error)), f[3], "{context}");
                        let entries = result.unwrap_or_default();
                        assert_eq!(entries_text(fs, &entries, &|text| text.to_string()), f[4], "{context}: {dir:?}");
                        assert_eq!(entries.peek_entry_count().to_string(), f[5], "{context}: {dir:?}");
                    }

                    "get" => {
                        let (dir, query) = (unhex_str(f[2]), unhex_str(f[3]));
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
                        let path = unhex_str(f[2]);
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
                        let p = unhex_str(f[2]);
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
                        let parts: Vec<&str> = parts.iter().map(|part| &part[..]).collect();
                        assert_eq!(hex(fs.join(&parts)), expected, "{context}: join({parts:?})");
                    }

                    "rel" => {
                        let (a, b) = (unhex_str(f[2]), unhex_str(f[3]));
                        let rel = fs.rel(&a, &b);
                        assert_eq!(rel.is_some().to_string(), f[4], "{context}: rel({a:?}, {b:?})");
                        assert_eq!(hex(rel.unwrap_or_default()), f[5], "{context}: rel({a:?}, {b:?})");
                    }

                    kind => panic!("{context}: unknown kind {kind:?}"),
                }
            }

            "virtual" => {
                let p = unhex_str(f[1]);
                let result = parse_yarn_pnp_virtual_path(&p);
                assert_eq!(result.is_some().to_string(), f[2], "{context}: {p:?}");
                let (prefix, suffix) = result.unwrap_or_default();
                assert_eq!([hex(prefix), hex(suffix)][..], f[3..], "{context}: {p:?}");
            }

            "real-setup" => {
                let path = real.path(&unhex_str(f[2]));
                match f[1] {
                    "mkdir" => std::fs::create_dir_all(&path).unwrap(),
                    "file" => std::fs::write(&path, unhex(f[3])).unwrap(),
                    "symlink" => {
                        if cfg!(unix) {
                            symlink(&unhex_str(f[3]).replace("$ROOT", &real.root), &path);
                        }
                    }
                    kind => panic!("{context}: unknown kind {kind:?}"),
                }
            }

            "real-platform" => {
                let os = if f[1] == "darwin" { "macos" } else { f[1] };
                let is_case_insensitive = std::fs::metadata(real.path("SRC")).is_ok();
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
                let clean = |text: &str| real.clean(text);
                let errors = |err: Option<&ReadError>| {
                    [
                        clean(&err_text(err.map(|err| &err.canonical_error))),
                        clean(&err_text(err.map(|err| &err.original_error))),
                    ]
                };
                match f[1] {
                    "cwd" => assert_eq!(hex(clean(fs.cwd())), f[2], "{context}"),

                    "readdir" => {
                        let rel = unhex_str(f[2]);
                        let result = fs.read_directory(&real.path(&rel));
                        assert_eq!(errors(result.as_ref().err())[..], f[3..5], "{context}: {rel:?}");
                        let entries = result.unwrap_or_default();
                        assert_eq!(entries_text(fs, &entries, &clean), f[5], "{context}: {rel:?}");
                    }

                    "readfile" => {
                        let rel = unhex_str(f[2]);
                        let result = fs.read_file(&real.path(&rel));
                        assert_eq!(errors(result.as_ref().err())[..], f[3..5], "{context}: {rel:?}");
                        assert_eq!(hex(&result.unwrap_or_default()[..]), f[5], "{context}: {rel:?}");
                    }

                    "openfile" => {
                        let rel = unhex_str(f[2]);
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
                                clean(&err_text(part.as_ref().err())),
                                hex(part.unwrap_or_default()),
                                clean(&err_text(eof.as_ref().err())),
                            );
                            opened.close().unwrap();
                        }
                        assert_eq!(text, f[5], "{context}: {rel:?}");
                    }

                    "evalsymlinks" => {
                        let rel = unhex_str(f[2]);
                        let result = fs.eval_symlinks(&real.path(&rel));
                        assert_eq!(result.is_some().to_string(), f[3], "{context}: {rel:?}");
                        assert_eq!(hex(clean(&result.unwrap_or_default())), f[4], "{context}: {rel:?}");
                    }

                    "paths" => {
                        let p = unhex_str(f[2]).replace("$ROOT", &real.root);
                        let abs = fs.abs(&p);
                        let mut rel = fs.rel(&real.root, &p);
                        if fs.is_abs(&p) && !p.starts_with(&real.root) {
                            // This depends on how deeply nested the temporary directory is
                            rel = rel.map(|_| String::new());
                        }
                        let actual = [
                            fs.is_abs(&p).to_string(),
                            abs.is_some().to_string(),
                            hex(clean(&abs.unwrap_or_default())),
                            hex(clean(&fs.dir(&p))),
                            hex(fs.base(&p)),
                            hex(fs.ext(&p)),
                            hex(clean(&fs.join(&[&real.root, &p, "x"]))),
                            rel.is_some().to_string(),
                            hex(rel.unwrap_or_default()),
                        ];
                        assert_eq!(actual[..], f[3..], "{context}: {p:?}");
                    }

                    "relative-cwd" => {
                        let options =
                            RealFSOptions { abs_working_dir: "relative/path".to_string(), ..Default::default() };
                        assert_eq!(err_text(real_fs(options).err().as_ref()), f[2], "{context}");
                    }

                    "mkdirall" => {
                        let rel = unhex_str(f[2]);
                        let path = real.path(&rel);
                        let result = mkdir_all(fs, &path, 0o755);
                        assert_eq!(clean(&err_text(result.as_ref().err())), f[3], "{context}: {rel:?}");
                        let is_dir = std::fs::metadata(&path).is_ok_and(|info| info.is_dir());
                        assert_eq!(is_dir.to_string(), f[4], "{context}: {rel:?}");
                    }

                    kind => panic!("{context}: unknown kind {kind:?}"),
                }
            }

            // Watch mode is a script of operations
            "watch" => {
                let (args, expected) = split_fields(&f[1..]);
                let fs = &**real.watch.as_ref().unwrap();
                let path = if args.len() > 1 { real.path(&args[1]) } else { String::new() };
                let result = match &args[0][..] {
                    "write" => {
                        std::fs::write(&path, &args[2]).unwrap();
                        String::new()
                    }
                    "mkdir" => {
                        std::fs::create_dir(&path).unwrap();
                        String::new()
                    }
                    "remove" => {
                        if std::fs::metadata(&path).unwrap().is_dir() {
                            std::fs::remove_dir(&path).unwrap();
                        } else {
                            std::fs::remove_file(&path).unwrap();
                        }
                        String::new()
                    }
                    "oldtime" => {
                        // Files that were just written are too new to have a usable modification key
                        let old = SystemTime::now() - Duration::from_secs(60 * 60);
                        std::fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
                        String::new()
                    }
                    "readdir" => {
                        let result = fs.read_directory(&path);
                        real.clean(&err_text(result.as_ref().err().map(|err| &err.canonical_error)))
                    }
                    "get" => {
                        let entries = fs.read_directory(&path).unwrap_or_default();
                        entries.get(&args[2]).0.is_some().to_string()
                    }
                    "sortedkeys" => fs.read_directory(&path).unwrap_or_default().sorted_keys().join(","),
                    "readfile" => {
                        let result = fs.read_file(&path);
                        real.clean(&err_text(result.as_ref().err().map(|err| &err.canonical_error)))
                    }
                    "modkey" => real.clean(&err_text(fs.mod_key(&path).as_ref().err())),
                    "snapshot" => {
                        real.watch_data = fs.watch_data();
                        real.watch_data.paths.len().to_string()
                    }
                    "check" => {
                        let mut keys: Vec<&String> = real.watch_data.paths.keys().collect();
                        keys.sort();
                        let parts: Vec<String> = keys
                            .iter()
                            .map(|key| format!("{}={}", real.clean(key), real.clean(&real.watch_data.paths[*key]())))
                            .collect();
                        parts.join(",")
                    }
                    op => panic!("{context}: unknown operation {op:?}"),
                };
                assert_eq!(result, unhex_str(expected), "{context}: {args:?}");
            }

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    let mut minimums = vec![
        ("fp", 10000),
        ("fpjoin", 10000),
        ("fprel", 10000),
        ("mock readdir", 100),
        ("mock get", 500),
        ("mock readfile", 25),
        ("mock paths", 1600),
        ("mock join", 1600),
        ("mock rel", 1600),
        ("virtual", 4000),
    ];
    if !skip_real {
        minimums.extend([
            ("real readdir", 60),
            ("real readfile", 50),
            ("real openfile", 50),
            ("real evalsymlinks", 15),
            ("real paths", 10),
            ("real mkdirall", 6),
            ("watch", 50),
        ]);
    }
    for (kind, minimum) in minimums {
        assert!(counts.get(kind).copied().unwrap_or(0) >= minimum, "not enough {kind:?} cases");
    }
}
