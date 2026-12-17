// Copyright 2009 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Port of Go's standard library "path/path_test.go".

use std::borrow::Cow;

use esbuild_go_std::path;

const CLEAN_TESTS: &[(&str, &str)] = &[
    // Already clean
    ("", "."),
    ("abc", "abc"),
    ("abc/def", "abc/def"),
    ("a/b/c", "a/b/c"),
    (".", "."),
    ("..", ".."),
    ("../..", "../.."),
    ("../../abc", "../../abc"),
    ("/abc", "/abc"),
    ("/", "/"),
    // Remove trailing slash
    ("abc/", "abc"),
    ("abc/def/", "abc/def"),
    ("a/b/c/", "a/b/c"),
    ("./", "."),
    ("../", ".."),
    ("../../", "../.."),
    ("/abc/", "/abc"),
    // Remove doubled slash
    ("abc//def//ghi", "abc/def/ghi"),
    ("//abc", "/abc"),
    ("///abc", "/abc"),
    ("//abc//", "/abc"),
    ("abc//", "abc"),
    // Remove . elements
    ("abc/./def", "abc/def"),
    ("/./abc/def", "/abc/def"),
    ("abc/.", "abc"),
    // Remove .. elements
    ("abc/def/ghi/../jkl", "abc/def/jkl"),
    ("abc/def/../ghi/../jkl", "abc/jkl"),
    ("abc/def/..", "abc"),
    ("abc/def/../..", "."),
    ("/abc/def/../..", "/"),
    ("abc/def/../../..", ".."),
    ("/abc/def/../../..", "/"),
    ("abc/def/../../../ghi/jkl/../../../mno", "../../mno"),
    // Combinations
    ("abc/./../def", "def"),
    ("abc//./../def", "def"),
    ("abc/../../././../def", "../../def"),
];

#[test]
fn test_clean() {
    for &(input, expected) in CLEAN_TESTS {
        assert_eq!(path::clean(input.as_bytes()).as_ref(), expected.as_bytes(), "clean({input:?})");
        assert_eq!(path::clean_str(input), expected, "clean_str({input:?})");
        let second = path::clean(expected.as_bytes());
        assert_eq!(second.as_ref(), expected.as_bytes(), "clean({expected:?})");
        // Matches Go's TestCleanMallocs: already-clean paths do not allocate.
        assert!(matches!(second, Cow::Borrowed(_)), "clean({expected:?}) allocated unexpectedly");
    }
}

#[test]
fn test_split() {
    let cases = [("a/b", "a/", "b"), ("a/b/", "a/b/", ""), ("a/", "a/", ""), ("a", "", "a"), ("/", "/", "")];
    for (input, dir, file) in cases {
        assert_eq!(path::split(input.as_bytes()), (dir.as_bytes(), file.as_bytes()), "split({input:?})");
        assert_eq!(path::split_str(input), (dir, file), "split_str({input:?})");
    }
}

#[test]
fn test_join() {
    let cases: &[(&[&str], &str)] = &[
        // zero parameters
        (&[], ""),
        // one parameter
        (&[""], ""),
        (&["a"], "a"),
        // two parameters
        (&["a", "b"], "a/b"),
        (&["a", ""], "a"),
        (&["", "b"], "b"),
        (&["/", "a"], "/a"),
        (&["/", ""], "/"),
        (&["a/", "b"], "a/b"),
        (&["a/", ""], "a"),
        (&["", ""], ""),
    ];
    for &(elem, expected) in cases {
        assert_eq!(path::join(elem), expected.as_bytes(), "join({elem:?})");
        assert_eq!(path::join_str(elem), expected, "join_str({elem:?})");
    }
}

#[test]
fn test_ext() {
    let cases = [("path.go", ".go"), ("path.pb.go", ".go"), ("a.dir/b", ""), ("a.dir/b.go", ".go"), ("a.dir/", "")];
    for (input, expected) in cases {
        assert_eq!(path::ext(input.as_bytes()), expected.as_bytes(), "ext({input:?})");
        assert_eq!(path::ext_str(input), expected, "ext_str({input:?})");
    }
}

#[test]
fn test_base() {
    let cases = [
        ("", "."),
        (".", "."),
        ("/.", "."),
        ("/", "/"),
        ("////", "/"),
        ("x/", "x"),
        ("abc", "abc"),
        ("abc/def", "def"),
        ("a/b/.x", ".x"),
        ("a/b/c.", "c."),
        ("a/b/c.x", "c.x"),
    ];
    for (input, expected) in cases {
        assert_eq!(path::base(input.as_bytes()), expected.as_bytes(), "base({input:?})");
        assert_eq!(path::base_str(input), expected, "base_str({input:?})");
    }
}

#[test]
fn test_dir() {
    let cases = [
        ("", "."),
        (".", "."),
        ("/.", "/"),
        ("/", "/"),
        ("////", "/"),
        ("/foo", "/"),
        ("x/", "x"),
        ("abc", "."),
        ("abc/def", "abc"),
        ("abc////def", "abc"),
        ("a/b/.x", "a/b"),
        ("a/b/c.", "a/b"),
        ("a/b/c.x", "a/b"),
    ];
    for (input, expected) in cases {
        assert_eq!(path::dir(input.as_bytes()).as_ref(), expected.as_bytes(), "dir({input:?})");
        assert_eq!(path::dir_str(input), expected, "dir_str({input:?})");
    }
}

#[test]
fn test_is_abs() {
    let cases = [
        ("", false),
        ("/", true),
        ("/usr/bin/gcc", true),
        ("..", false),
        ("/a/../bb", true),
        (".", false),
        ("./", false),
        ("lala", false),
    ];
    for (input, expected) in cases {
        assert_eq!(path::is_abs(input.as_bytes()), expected, "is_abs({input:?})");
        assert_eq!(path::is_abs_str(input), expected, "is_abs_str({input:?})");
    }
}
