//! Port of esbuild's "internal/fs/fs_mock_test.go".

use esbuild_fs::*;

#[test]
fn test_mock_fs_basic_unix() {
    let fs = mock_fs(
        [
            ("/README.md", "// README.md"),
            ("/package.json", "// package.json"),
            ("/src/index.js", "// src/index.js"),
            ("/src/util.js", "// src/util.js"),
        ],
        MockUnix,
        b"/",
    );
    let fs = &*fs;

    // Test a missing file
    assert!(fs.read_file(b"/missing.txt").is_err(), "Unexpectedly found /missing.txt");

    // Test an existing file
    let readme = fs.read_file(b"/README.md").expect("Expected to find /README.md");
    assert_eq!(&readme[..], b"// README.md", "Incorrect contents for /README.md");

    // Test an existing nested file
    let index = fs.read_file(b"/src/index.js").expect("Expected to find /src/index.js");
    assert_eq!(&index[..], b"// src/index.js", "Incorrect contents for /src/index.js");

    // Test a missing directory
    assert!(fs.read_directory(b"/missing").is_err(), "Unexpectedly found /missing");

    // Test a nested directory
    let src = fs.read_directory(b"/src").expect("Expected to find /src");
    let (index_entry, _) = src.get(b"index.js");
    let (util_entry, _) = src.get(b"util.js");
    assert!(
        src.peek_entry_count() == 2
            && index_entry.is_some_and(|entry| entry.kind(fs) == FileEntry)
            && util_entry.is_some_and(|entry| entry.kind(fs) == FileEntry),
        "Incorrect contents for /src: {src:?}"
    );

    // Test the top-level directory
    let slash = fs.read_directory(b"/").expect("Expected to find /");
    let (src_entry, _) = slash.get(b"src");
    let (readme_entry, _) = slash.get(b"README.md");
    let (package_entry, _) = slash.get(b"package.json");
    assert!(
        slash.peek_entry_count() == 3
            && src_entry.is_some_and(|entry| entry.kind(fs) == DirEntry)
            && readme_entry.is_some_and(|entry| entry.kind(fs) == FileEntry)
            && package_entry.is_some_and(|entry| entry.kind(fs) == FileEntry),
        "Incorrect contents for /: {slash:?}"
    );
}

#[test]
fn test_mock_fs_basic_windows() {
    let fs = mock_fs(
        [
            ("C:\\README.md", "// README.md"),
            ("C:\\package.json", "// package.json"),
            ("C:\\src\\index.js", "// src/index.js"),
            ("C:\\src\\util.js", "// src/util.js"),
            ("D:\\other\\file.txt", "// other/file.txt"),
        ],
        MockWindows,
        b"C:\\",
    );
    let fs = &*fs;

    // Test a missing file
    assert!(fs.read_file(b"C:\\missing.txt").is_err(), "Unexpectedly found C:\\missing.txt");

    // Test an existing file
    let readme = fs.read_file(b"C:\\README.md").expect("Expected to find C:\\README.md");
    assert_eq!(&readme[..], b"// README.md", "Incorrect contents for C:\\README.md");

    // Test an existing nested file
    let index = fs.read_file(b"C:\\src\\index.js").expect("Expected to find C:\\src\\index.js");
    assert_eq!(&index[..], b"// src/index.js", "Incorrect contents for C:\\src\\index.js");

    // Test an existing nested file on another drive
    let file = fs.read_file(b"D:\\other\\file.txt").expect("Expected to find D:\\other\\file.txt");
    assert_eq!(&file[..], b"// other/file.txt", "Incorrect contents for D:\\other/file.txt");

    // Should not find a file on another drive
    assert!(fs.read_file(b"C:\\other\\file.txt").is_err(), "Unexpectedly found C:\\other\\file.txt");

    // Test a missing directory
    assert!(fs.read_directory(b"C:\\missing").is_err(), "Unexpectedly found C:\\missing");

    // Test a nested directory
    let src = fs.read_directory(b"C:\\src").expect("Expected to find C:\\src");
    let (index_entry, _) = src.get(b"index.js");
    let (util_entry, _) = src.get(b"util.js");
    assert!(
        src.peek_entry_count() == 2
            && index_entry.is_some_and(|entry| entry.kind(fs) == FileEntry)
            && util_entry.is_some_and(|entry| entry.kind(fs) == FileEntry),
        "Incorrect contents for C:\\src: {src:?}"
    );

    // Test a nested directory on another drive
    let other = fs.read_directory(b"D:\\other").expect("Expected to find D:\\other");
    let (file_entry, _) = other.get(b"file.txt");
    assert!(
        other.peek_entry_count() == 1 && file_entry.is_some_and(|entry| entry.kind(fs) == FileEntry),
        "Incorrect contents for D:\\other: {other:?}"
    );

    // Test the top-level directory
    let slash = fs.read_directory(b"C:\\").expect("Expected to find C:\\");
    let (src_entry, _) = slash.get(b"src");
    let (readme_entry, _) = slash.get(b"README.md");
    let (package_entry, _) = slash.get(b"package.json");
    assert!(
        slash.peek_entry_count() == 3
            && src_entry.is_some_and(|entry| entry.kind(fs) == DirEntry)
            && readme_entry.is_some_and(|entry| entry.kind(fs) == FileEntry)
            && package_entry.is_some_and(|entry| entry.kind(fs) == FileEntry),
        "Incorrect contents for C:\\: {slash:?}"
    );
}

#[test]
fn test_mock_fs_rel_unix() {
    let fs = mock_fs(Vec::<(&str, &str)>::new(), MockUnix, b"/");

    #[track_caller]
    fn expect(fs: &dyn FS, a: &str, b: &str, c: &str) {
        let rel = fs.rel(a.as_bytes(), b.as_bytes()).unwrap_or_else(|| panic!("Rel({a:?}, {b:?}): !ok"));
        assert_eq!(rel, c.as_bytes(), "Rel({a:?}, {b:?})");
    }
    let fs = &*fs;

    expect(fs, "/a/b", "/a/b", ".");
    expect(fs, "/a/b", "/a/b/c", "c");
    expect(fs, "/a/b", "/a/b/c/d", "c/d");
    expect(fs, "/a/b/c", "/a/b", "..");
    expect(fs, "/a/b/c/d", "/a/b", "../..");
    expect(fs, "/a/b/c", "/a/b/x", "../x");
    expect(fs, "/a/b/c/d", "/a/b/x", "../../x");
    expect(fs, "/a/b/c", "/a/b/x/y", "../x/y");
    expect(fs, "/a/b/c/d", "/a/b/x/y", "../../x/y");

    expect(fs, "a/b", "a/c", "../c");
    expect(fs, "./a/b", "./a/c", "../c");
    expect(fs, ".", "./a/b", "a/b");
    expect(fs, ".", ".//a/b", "a/b");
    expect(fs, ".", "././a/b", "a/b");
    expect(fs, ".", "././/a/b", "a/b");
}

#[test]
fn test_mock_fs_rel_windows() {
    let fs = mock_fs(Vec::<(&str, &str)>::new(), MockWindows, b"C:\\");

    #[track_caller]
    fn expect(fs: &dyn FS, a: &str, b: &str, works: bool, c: &str) {
        let rel = fs.rel(a.as_bytes(), b.as_bytes());
        if works {
            let rel = rel.unwrap_or_else(|| panic!("Rel({a:?}, {b:?}): !ok"));
            assert_eq!(rel, c.as_bytes(), "Rel({a:?}, {b:?})");
        } else {
            assert!(rel.is_none(), "Rel({a:?}, {b:?}): ok");
        }
    }
    let fs = &*fs;

    expect(fs, "C:\\a\\b", "C:\\a\\b", true, ".");
    expect(fs, "C:\\a\\b", "C:\\a\\b\\c", true, "c");
    expect(fs, "C:\\a\\b", "C:\\a\\b\\c\\d", true, "c\\d");
    expect(fs, "C:\\a\\b\\c", "C:\\a\\b", true, "..");
    expect(fs, "C:\\a\\b\\c\\d", "C:\\a\\b", true, "..\\..");
    expect(fs, "C:\\a\\b\\c", "C:\\a\\b\\x", true, "..\\x");
    expect(fs, "C:\\a\\b\\c\\d", "C:\\a\\b\\x", true, "..\\..\\x");
    expect(fs, "C:\\a\\b\\c", "C:\\a\\b\\x\\y", true, "..\\x\\y");
    expect(fs, "C:\\a\\b\\c\\d", "C:\\a\\b\\x\\y", true, "..\\..\\x\\y");

    expect(fs, "a\\b", "a\\c", true, "..\\c");
    expect(fs, ".\\a\\b", ".\\a\\c", true, "..\\c");
    expect(fs, ".", ".\\a\\b", true, "a\\b");
    expect(fs, ".", ".\\\\a\\b", true, "a\\b");
    expect(fs, ".", ".\\.\\a\\b", true, "a\\b");
    expect(fs, ".", ".\\.\\\\a\\b", true, "a\\b");

    expect(fs, "C:\\a\\b", "\\a\\b", true, ".");
    expect(fs, "\\a", "\\b", true, "..\\b");
    expect(fs, "C:\\a", "D:\\a", false, "");
}

#[test]
fn mock_raw_paths() {
    for (kind, cwd, path, query) in [
        (MockUnix, b"/\xff".as_slice(), b"/\xff/Name.\xe2\x82".as_slice(), b"/\xff/Name.\xe2\x82".as_slice()),
        (MockWindows, b"C:\\\xff", b"C:\\\xff\\Name.\xe2\x82", b"C:/\xff/Name.\xe2\x82"),
    ] {
        let fs = mock_fs([(path, "contents")], kind, cwd);
        assert_eq!(fs.cwd(), cwd);
        assert_eq!(fs.dir(path), cwd);
        assert_eq!(fs.ext(path), b".\xe2\x82");
        let entries = fs.read_directory(&[cwd, b"///"].concat()).unwrap();
        assert_eq!(entries.sorted_keys(), [b"Name.\xe2\x82"]);
        let (entry, diff) = entries.get(b"NAME.\xe2\x82");
        let entry = entry.unwrap();
        assert_eq!(entry.kind(&*fs), FileEntry);
        assert_eq!(entry.base(), b"Name.\xe2\x82");
        assert_eq!(
            diff.unwrap(),
            DifferentCase { dir: cwd.to_vec(), query: b"NAME.\xe2\x82".to_vec(), actual: entry.base().to_vec() }
        );
        // strings.ToLower decodes each malformed byte as a separate RuneError.
        assert!(entries.get("name.��".as_bytes()).0.is_some());
        assert!(entries.get("name.�".as_bytes()).0.is_none());
        let listed = fs.join(&[fs.cwd(), entry.base()]);
        assert_eq!(listed, path);
        assert_eq!(&*fs.read_file(&listed).unwrap(), b"contents");
        let mut file = fs.open_file(query).unwrap();
        assert_eq!(file.read(0, file.len()).unwrap(), b"contents");
        file.close().unwrap();
        assert!(fs.read_file(&fs.join(&[cwd, "Name.��".as_bytes()])).is_err());
        assert!(fs.open_file(&fs.join(&[cwd, "Name.�".as_bytes()])).is_err());
    }
}

#[test]
fn filepath_windows_raw_bytes() {
    let fp = GoFilepath { cwd: b"C:\\\xff".to_vec(), is_windows: true, path_separator: b'\\' };
    assert_eq!(fp.abs(b"tmp/../\xfe"), b"C:\\\xff\\\xfe");
    assert_eq!(fp.volume_name(b"//\xff/\xfe/sub"), b"//\xff/\xfe");
    assert_eq!(fp.join(&[b"C:", b"", b"\xfd"]), b"C:\xfd");
    // EqualFold compares runes. Keep the original bytes in the result and errors.
    assert_eq!(fp.rel(b"C:\\A\xe2\x82", b"c:\\a\xff\xfe\\\xfd").unwrap(), b"\xfd");
    assert_eq!(fp.rel(b"C:\\A\xe2\x82", b"c:\\a\xff\\\xfd").unwrap(), b"..\\a\xff\\\xfd");
    let err = fp.rel(b"C:\\\xfe", b"D:\\\xff").unwrap_err();
    assert_eq!(err.to_bytes(), b"Rel: can't make D:\\\xff relative to C:\\\xfe");
}
