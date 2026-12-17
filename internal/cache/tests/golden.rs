//! Compares internal/cache against Go's internal/cache oracle.
//! Regenerate with:
//!
//!   tools/run_oracle.sh cache

use std::fs::{self as std_fs, FileTimes};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use esbuild_cache::{make_cache_set, SourceIndexJSStubForCSS, SourceIndexNormal};
use fs::{mock_fs, real_fs, MockKind, RealFSOptions};
use logger::Path;

const GOLDEN: &str = include_str!("golden/cache.tsv");

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

fn format_read_result(res: Result<fs::SharedBytes, fs::ReadError>, root: &[u8]) -> (String, String, String) {
    let norm = |err: &fs::Error| -> String {
        let mut s = err.to_bytes();
        if !root.is_empty() {
            if let Some(i) = s.windows(root.len()).position(|part| part == root) {
                s.splice(i..i + root.len(), b"$ROOT".iter().copied());
            }
        }
        format!("err:{}", hex(&s))
    };
    match res {
        Ok(bytes) => ("ok".into(), hex(&bytes), "-".into()),
        Err(err) => ("err".into(), norm(&err.canonical_error), norm(&err.original_error)),
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}

fn set_mtime(path: &std::path::Path, unix_secs: u64) {
    let t = UNIX_EPOCH + Duration::from_secs(unix_secs);
    let file = std_fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_times(FileTimes::new().set_accessed(t).set_modified(t)).unwrap();
}

#[test]
fn golden_cache() {
    let mut cs = make_cache_set();
    let mut cur_mock: Option<std::sync::Arc<dyn fs::FS>> = None;

    const MOCK_FILES: &[(&[u8], &[u8])] = &[
        (b"/a.js", b"console.log(1)\n"),
        (b"/dir/b.txt", b"hello\x00\xff\xfe\xed\xa0\x80world"),
        (b"/dir/sub/c.js", b""),
        ("/café/d.ts".as_bytes(), b"export const x = 42;"),
        (b"/dir/\xff.js", b"unix ff"),
        (b"/dir/\xfe.js", b"unix fe"),
        ("/dir/\u{fffd}.js".as_bytes(), b"unix replacement"),
        (b"/\xed\xa0\x80/a", b"unix lone surrogate"),
        (b"\\dir\\\xff.js", b"windows ff"),
        (b"\\dir\\\xfe.js", b"windows fe"),
        ("\\dir\\\u{fffd}.js".as_bytes(), b"windows replacement"),
        (b"\\\xed\xa0\x80\\a", b"windows lone surrogate"),
    ];

    let mut sic_count = 0usize;
    let mut mock_count = 0usize;
    let mut real_count = 0usize;

    let mut real_platform_matches = false;
    let mut real_root: Option<PathBuf> = None;
    let mut real_root_bytes = Vec::new();
    let mut cur_real: Option<std::sync::Arc<dyn fs::FS>> = None;

    const OLD_TIME_1: u64 = 1577836800;
    const OLD_TIME_2: u64 = 1577923200;
    const OLD_TIME_3: u64 = 1578009600;

    for (idx, line) in GOLDEN.lines().enumerate() {
        let line_no = idx + 1;
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "sic-reset" => {
                cs = make_cache_set();
                let want_hint: u32 = f[1].parse().unwrap();
                assert_eq!(cs.source_index_cache.len_hint(), want_hint, "line {line_no}");
            }
            "sic-get" => {
                let path = Path {
                    text: unhex(f[1]),
                    namespace: unhex_str(f[2]),
                    ignored_suffix: unhex_str(f[3]),
                    ..Default::default()
                };
                let kind = match f[4] {
                    "0" => SourceIndexNormal,
                    "1" => SourceIndexJSStubForCSS,
                    other => panic!("unknown kind {other}"),
                };
                let want_idx: u32 = f[5].parse().unwrap();
                let want_hint: u32 = f[6].parse().unwrap();
                assert_eq!(cs.source_index_cache.get(path, kind), want_idx, "line {line_no}");
                assert_eq!(cs.source_index_cache.len_hint(), want_hint, "line {line_no}");
                sic_count += 1;
            }
            "sic-glob" => {
                let parent: u32 = f[1].parse().unwrap();
                let glob: u32 = f[2].parse().unwrap();
                let want_idx: u32 = f[3].parse().unwrap();
                let want_hint: u32 = f[4].parse().unwrap();
                assert_eq!(cs.source_index_cache.get_glob(parent, glob), want_idx, "line {line_no}");
                assert_eq!(cs.source_index_cache.len_hint(), want_hint, "line {line_no}");
                sic_count += 1;
            }
            "mock-reset" => {
                let kind = match f[1] {
                    "0" => MockKind::MockUnix,
                    "1" => MockKind::MockWindows,
                    other => panic!("unknown mock kind {other}"),
                };
                cur_mock = Some(mock_fs(MOCK_FILES.iter().copied(), kind, b"/"));
                cs = make_cache_set();
            }
            "mock-read" => {
                let path = unhex(f[1]);
                let res = cs.fs_cache.read_file(cur_mock.as_ref().unwrap().as_ref(), &path);
                let (tag, a, b) = format_read_result(res, b"");
                assert_eq!((tag.as_str(), a.as_str(), b.as_str()), (f[2], f[3], f[4]), "line {line_no}: {path:?}");
                mock_count += 1;
            }
            "real-start" => {
                let recorded_os = f[1];
                real_platform_matches = recorded_os == std::env::consts::OS;
                if real_platform_matches {
                    let unique = format!(
                        "esbuild-cache-test-{}-{}",
                        std::process::id(),
                        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
                    );
                    let dir = std::env::temp_dir().join(unique);
                    std_fs::create_dir_all(&dir).unwrap();
                    let dir = std_fs::canonicalize(&dir).unwrap_or(dir);
                    real_root_bytes = fs::os_bytes(dir.clone().into_os_string());
                    cur_real = Some(
                        real_fs(RealFSOptions { abs_working_dir: real_root_bytes.clone(), ..Default::default() })
                            .unwrap(),
                    );
                    real_root = Some(dir);
                    cs = make_cache_set();
                } else {
                    eprintln!(
                        "note: skipping real-FS cache oracle cases recorded on {recorded_os} (running on {})",
                        std::env::consts::OS
                    );
                }
            }
            "real-read" => {
                if !real_platform_matches {
                    continue;
                }
                let step = f[1];
                let rel = unhex_str(f[2]);
                let root = real_root.as_ref().unwrap();
                let full = root.join(&rel);
                match step {
                    "A1-initial" => {
                        std_fs::write(&full, b"version 1").unwrap();
                        set_mtime(&full, OLD_TIME_1);
                    }
                    "B1-changed-contents" => {
                        std_fs::write(&full, b"version 2 longer content").unwrap();
                        set_mtime(&full, OLD_TIME_2);
                    }
                    "C1-mtime-only" => {
                        set_mtime(&full, OLD_TIME_3);
                    }
                    "D1-disappeared" => {
                        std_fs::remove_file(&full).unwrap();
                    }
                    "E1-directory" | "E2-replaced-by-dir" => {
                        std_fs::create_dir(&full).unwrap();
                    }
                    "F2-created-binary" => {
                        std_fs::write(&full, [0x00, 0xff, 0x80, 0xed, 0xa0, 0x80, b'o', b'k']).unwrap();
                        set_mtime(&full, OLD_TIME_1);
                    }
                    "G1-fresh-v1" => {
                        std_fs::write(&full, b"fresh1").unwrap();
                    }
                    "G2-fresh-v2" => {
                        std_fs::write(&full, b"fresh2").unwrap();
                    }
                    _ => {}
                }
                let full_bytes = fs::os_bytes(full.into_os_string());
                let res = cs.fs_cache.read_file(cur_real.as_ref().unwrap().as_ref(), &full_bytes);
                let (tag, a, b) = format_read_result(res, &real_root_bytes);
                assert_eq!((tag.as_str(), a.as_str(), b.as_str()), (f[3], f[4], f[5]), "line {line_no} ({step})");
                real_count += 1;
            }
            other => panic!("unknown record kind {other} at line {line_no}"),
        }
    }

    if let Some(root) = real_root {
        let _ = std_fs::remove_dir_all(root);
    }

    assert!(sic_count >= 600, "expected >= 600 SourceIndexCache checks, got {sic_count}");
    assert!(mock_count >= 412, "expected >= 412 mock FSCache checks, got {mock_count}");
    if real_platform_matches {
        assert!(real_count >= 12, "expected >= 12 real FSCache checks, got {real_count}");
    }
}
