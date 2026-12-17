//! Upstream pkg/api/api_test.go and pkg/api/api_impl_test.go.
use esbuild_api::*;

// Exercise the private helper without making it part of the public API.
#[path = "../src/strip_dir_prefix.rs"]
mod strip;
use strip::strip_dir_prefix;

// Port of "TestStripDirPrefix" from "pkg/api/api_impl_test.go"
#[test]
fn test_strip_dir_prefix() {
    let expect_success = |path: &str, prefix: &str, allowed_slashes: &str, expected: &str| {
        let observed = strip_dir_prefix(path, prefix, allowed_slashes).unwrap_or_else(|| {
            panic!("Unexpected failure for path={path:?} prefix={prefix:?} slashes={allowed_slashes:?}")
        });
        assert_eq!(observed, expected, "path={path:?} prefix={prefix:?} slashes={allowed_slashes:?}");
    };

    let expect_failure = |path: &str, prefix: &str, allowed_slashes: &str| {
        if let Some(got) = strip_dir_prefix(path, prefix, allowed_slashes) {
            panic!("Unexpected success ({got:?}) for path={path:?} prefix={prefix:?} slashes={allowed_slashes:?}");
        }
    };

    // Note: People sometimes set "outdir" to "/" and expect that to work:
    // https://github.com/evanw/esbuild/issues/3027
    expect_success("/foo/bar/baz", "", "/", "/foo/bar/baz");
    expect_success("/foo/bar/baz", "/", "/", "foo/bar/baz");
    expect_success("/foo/bar/baz", "/foo", "/", "bar/baz");
    expect_success("/foo/bar/baz", "/foo/bar", "/", "baz");
    expect_success("/foo/bar/baz", "/foo/bar/baz", "/", "");
    expect_success("/foo/bar//baz", "/foo/bar", "/", "/baz");
    expect_success(r"C:\foo\bar\baz", "", r"\/", r"C:\foo\bar\baz");
    expect_success(r"C:\foo\bar\baz", "C:", r"\/", r"foo\bar\baz");
    expect_success(r"C:\foo\bar\baz", r"C:\", r"\/", r"foo\bar\baz");
    expect_success(r"C:\foo\bar\baz", r"C:\foo", r"\/", r"bar\baz");
    expect_success(r"C:\foo\bar\baz", r"C:\foo\bar", r"\/", "baz");
    expect_success(r"C:\foo\bar\baz", r"C:\foo\bar\baz", r"\/", "");
    expect_success(r"C:\foo\bar\\baz", r"C:\foo\bar", r"\/", r"\baz");
    expect_success(r"C:\foo\bar/baz", r"C:\foo\bar", r"\/", "baz");

    expect_failure("/foo/bar", "/foo/ba", "/");
    expect_failure("/foo/bar", "/fo", "/");
    expect_failure(r"C:\foo\bar", r"C:\foo\ba", r"\/");
    expect_failure(r"C:\foo\bar", r"C:\fo", r"\/");
    expect_failure("C:/foo/bar", r"C:\foo", r"\/");
}

// Port of "TestFormatMessages" from "pkg/api/api_test.go"
#[test]
fn test_format_messages() {
    let check = |name: &str, opts: FormatMessagesOptions, msg: Message, expected: &str| {
        let actual = format_messages(&[msg], opts);
        assert_eq!(actual[0], expected, "{name}");
    };

    check(
        "Error",
        FormatMessagesOptions { kind: ErrorMessage, ..Default::default() },
        Message { text: "This is a test".into(), ..Default::default() },
        "✘ [ERROR] This is a test\n\n",
    );
    check(
        "Warning",
        FormatMessagesOptions { kind: WarningMessage, ..Default::default() },
        Message { text: "This is a test".into(), ..Default::default() },
        "▲ [WARNING] This is a test\n\n",
    );

    check(
        "Basic location",
        FormatMessagesOptions::default(),
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 5, // 0-based
                length: 3,
                line_text: SharedBytes::from("this.foo();"),
                suggestion: "bar".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:5:\n      100 │ this.foo();\n          │      ~~~\n          ╵      bar\n\n",
    );

    check(
        "Unicode location",
        FormatMessagesOptions { kind: WarningMessage, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 17, // In UTF-8 bytes
                length: 10, // In UTF-8 bytes
                line_text: SharedBytes::from("𝓉𝒽𝒾𝓈.𝒻ℴℴ();"),
                suggestion: "𝒷𝒶𝓇".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        "▲ [WARNING] This is a test\n\n    some file.js:100:17:\n      100 │ 𝓉𝒽𝒾𝓈.𝒻ℴℴ();\n          │      ~~~\n          ╵      𝒷𝒶𝓇\n\n",
    );

    check(
        "Tab stop rendering",
        FormatMessagesOptions { kind: WarningMessage, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 6,
                length: 4,
                line_text: SharedBytes::from("0\t1\t23\t45\t678"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "▲ [WARNING] This is a test\n\n    some file.js:100:6:\n      100 │ 0 1 23  45  678\n          ╵       ~~~~~~\n\n",
    );

    check(
        "Truncated location tail, zero length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 3,
                length: 0,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:3:\n      100 │ 012345678 abcdefg...\n          ╵    ^\n\n",
    );

    check(
        "Truncated location tail, nonzero length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 3,
                length: 6,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:3:\n      100 │ 012345678 abcdefg...\n          ╵    ~~~~~~\n\n",
    );

    check(
        "Truncated location tail, truncated length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 3,
                length: 100,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:3:\n      100 │ 012345678 abcdefg...\n          ╵    ~~~~~~~~~~~~~~\n\n",
    );

    check(
        "Truncated location head, zero length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 200,
                length: 0,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:200:\n      100 │ ...defghi ABCDEFGHI\n          ╵                    ^\n\n",
    );

    check(
        "Truncated location head, nonzero length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 50,
                length: 200,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:50:\n      100 │ ...cdefghi ABCDEFGHI\n          ╵            ~~~~~~~~~\n\n",
    );

    check(
        "Truncated location head and tail, truncated length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 30,
                length: 30,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:30:\n      100 │ ... 012345678 abc...\n          ╵     ~~~~~~~~~~~~~\n\n",
    );

    check(
        "Truncated location head and tail, non-truncated length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 30,
                length: 9,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:30:\n      100 │ ...HI 012345678 a...\n          ╵       ~~~~~~~~~\n\n",
    );

    check(
        "Multi-line line text",
        FormatMessagesOptions::default(),
        Message {
            text: "ReferenceError: Cannot access 'foo' before initialization".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 2,
                line_text: SharedBytes::from(
                    "  foo();\n    at ModuleJob.run (node:internal/modules/esm/module_job:185:25)\n    at async Promise.all (index 0)\n    at async ESMLoader.import (node:internal/modules/esm/loader:281:24)\n    at async loadESM (node:internal/process/esm_loader:88:5)\n    at async handleMainPromise (node:internal/modules/run_main:65:12)",
                ),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] ReferenceError: Cannot access 'foo' before initialization\n\n    some file.js:100:2:\n      100 │   foo();\n          ╵   ^\n\n    at ModuleJob.run (node:internal/modules/esm/module_job:185:25)\n    at async Promise.all (index 0)\n    at async ESMLoader.import (node:internal/modules/esm/loader:281:24)\n    at async loadESM (node:internal/process/esm_loader:88:5)\n    at async handleMainPromise (node:internal/modules/run_main:65:12)\n\n",
    );

    check(
        "Note formatting",
        FormatMessagesOptions { terminal_width: 40, ..Default::default() },
        Message {
            text: "Why would you do this?".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 1,
                column: 10,
                length: 16,
                line_text: SharedBytes::from("let ten = +([+!+[]]+[+[]]);"),
                ..Default::default()
            })),
            notes: vec![
                Note {
                    text: "This is 1:".into(),
                    location: Some(Box::new(Location {
                        file: "some file.js".into(),
                        line: 1,
                        column: 12,
                        length: 7,
                        line_text: SharedBytes::from("let ten = +([+!+[]]+[+[]]);"),
                        suggestion: "'1'".into(),
                        ..Default::default()
                    })),
                },
                Note {
                    text: "This is 0:".into(),
                    location: Some(Box::new(Location {
                        file: "some file.js".into(),
                        line: 1,
                        column: 20,
                        length: 5,
                        line_text: SharedBytes::from("let ten = +([+!+[]]+[+[]]);"),
                        suggestion: "'0'".into(),
                        ..Default::default()
                    })),
                },
                Note {
                    text: "The number 0 is created by +[], where [] is the empty array and + is the unary plus, \
                        used to convert the right side to a numeric value. The number 1 is formed as +!+[], where \
                        the boolean value true is converted into the numeric value 1 by the prepended plus sign."
                        .into(),
                    location: None,
                },
            ],
            ..Default::default()
        },
        "✘ [ERROR] Why would you do this?\n\n    some file.js:1:10:\n      1 │ let ten = +([+!+[]]+[+[]]);\n        ╵           ~~~~~~~~~~~~~~~~\n\n  This is 1:\n\n    some file.js:1:12:\n      1 │ let ten = +([+!+[]]+[+[]]);\n        │             ~~~~~~~\n        ╵             '1'\n\n  This is 0:\n\n    some file.js:1:20:\n      1 │ let ten = +([+!+[]]+[+[]]);\n        │                     ~~~~~\n        ╵                     '0'\n\n  The number 0 is created by +[], where\n  [] is the empty array and + is the\n  unary plus, used to convert the right\n  side to a numeric value. The number 1\n  is formed as +!+[], where the boolean\n  value true is converted into the\n  numeric value 1 by the prepended plus\n  sign.\n\n",
    );
}

#[test]
fn test_engines() {
    let check_chrome_versions = |a: &str, b: &str| {
        transform(
            "a ?? b",
            TransformOptions {
                engines: vec![
                    Engine { name: EngineChrome, version: a.into() },
                    Engine { name: EngineChrome, version: b.into() },
                ],
                ..Default::default()
            },
        )
        .code
    };
    assert_eq!(check_chrome_versions("99", "99"), b"a ?? b;\n");
    assert_eq!(check_chrome_versions("9", "9"), b"a != null ? a : b;\n");
    assert_eq!(check_chrome_versions("9", "99"), b"a != null ? a : b;\n");
    assert_eq!(check_chrome_versions("99", "9"), b"a != null ? a : b;\n");
}
