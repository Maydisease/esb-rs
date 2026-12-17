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
        "/",
    );
    let fs = &*fs;

    // Test a missing file
    assert!(fs.read_file("/missing.txt").is_err(), "Unexpectedly found /missing.txt");

    // Test an existing file
    let readme = fs.read_file("/README.md").expect("Expected to find /README.md");
    assert_eq!(&readme[..], b"// README.md", "Incorrect contents for /README.md");

    // Test an existing nested file
    let index = fs.read_file("/src/index.js").expect("Expected to find /src/index.js");
    assert_eq!(&index[..], b"// src/index.js", "Incorrect contents for /src/index.js");

    // Test a missing directory
    assert!(fs.read_directory("/missing").is_err(), "Unexpectedly found /missing");

    // Test a nested directory
    let src = fs.read_directory("/src").expect("Expected to find /src");
    let (index_entry, _) = src.get("index.js");
    let (util_entry, _) = src.get("util.js");
    assert!(
        src.peek_entry_count() == 2
            && index_entry.is_some_and(|entry| entry.kind(fs) == FileEntry)
            && util_entry.is_some_and(|entry| entry.kind(fs) == FileEntry),
        "Incorrect contents for /src: {src:?}"
    );

    // Test the top-level directory
    let slash = fs.read_directory("/").expect("Expected to find /");
    let (src_entry, _) = slash.get("src");
    let (readme_entry, _) = slash.get("README.md");
    let (package_entry, _) = slash.get("package.json");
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
        "C:\\",
    );
    let fs = &*fs;

    // Test a missing file
    assert!(fs.read_file("C:\\missing.txt").is_err(), "Unexpectedly found C:\\missing.txt");

    // Test an existing file
    let readme = fs.read_file("C:\\README.md").expect("Expected to find C:\\README.md");
    assert_eq!(&readme[..], b"// README.md", "Incorrect contents for C:\\README.md");

    // Test an existing nested file
    let index = fs.read_file("C:\\src\\index.js").expect("Expected to find C:\\src\\index.js");
    assert_eq!(&index[..], b"// src/index.js", "Incorrect contents for C:\\src\\index.js");

    // Test an existing nested file on another drive
    let file = fs.read_file("D:\\other\\file.txt").expect("Expected to find D:\\other\\file.txt");
    assert_eq!(&file[..], b"// other/file.txt", "Incorrect contents for D:\\other/file.txt");

    // Should not find a file on another drive
    assert!(fs.read_file("C:\\other\\file.txt").is_err(), "Unexpectedly found C:\\other\\file.txt");

    // Test a missing directory
    assert!(fs.read_directory("C:\\missing").is_err(), "Unexpectedly found C:\\missing");

    // Test a nested directory
    let src = fs.read_directory("C:\\src").expect("Expected to find C:\\src");
    let (index_entry, _) = src.get("index.js");
    let (util_entry, _) = src.get("util.js");
    assert!(
        src.peek_entry_count() == 2
            && index_entry.is_some_and(|entry| entry.kind(fs) == FileEntry)
            && util_entry.is_some_and(|entry| entry.kind(fs) == FileEntry),
        "Incorrect contents for C:\\src: {src:?}"
    );

    // Test a nested directory on another drive
    let other = fs.read_directory("D:\\other").expect("Expected to find D:\\other");
    let (file_entry, _) = other.get("file.txt");
    assert!(
        other.peek_entry_count() == 1 && file_entry.is_some_and(|entry| entry.kind(fs) == FileEntry),
        "Incorrect contents for D:\\other: {other:?}"
    );

    // Test the top-level directory
    let slash = fs.read_directory("C:\\").expect("Expected to find C:\\");
    let (src_entry, _) = slash.get("src");
    let (readme_entry, _) = slash.get("README.md");
    let (package_entry, _) = slash.get("package.json");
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
    let fs = mock_fs(Vec::<(&str, &str)>::new(), MockUnix, "/");

    #[track_caller]
    fn expect(fs: &dyn FS, a: &str, b: &str, c: &str) {
        let rel = fs.rel(a, b).unwrap_or_else(|| panic!("Rel({a:?}, {b:?}): !ok"));
        assert_eq!(rel, c, "Rel({a:?}, {b:?})");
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
    let fs = mock_fs(Vec::<(&str, &str)>::new(), MockWindows, "C:\\");

    #[track_caller]
    fn expect(fs: &dyn FS, a: &str, b: &str, works: bool, c: &str) {
        let rel = fs.rel(a, b);
        if works {
            let rel = rel.unwrap_or_else(|| panic!("Rel({a:?}, {b:?}): !ok"));
            assert_eq!(rel, c, "Rel({a:?}, {b:?})");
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
