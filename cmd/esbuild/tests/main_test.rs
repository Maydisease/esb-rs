//! Compare the actual executable's output, diagnostics and exit status with Go.

mod common;

use std::ffi::OsStr;
use std::fmt::Debug;
use std::path::Path;
use std::process::{Command, Output};

use esbuild_cmd::{help_text, ESBUILD_VERSION};

fn compare_with_go<S: AsRef<OsStr> + Debug>(args: &[S], no_color: Option<&str>) -> Output {
    let run = |binary: &Path| {
        let mut command = Command::new(binary);
        command.args(args).env_remove("NO_COLOR");
        if let Some(value) = no_color {
            command.env("NO_COLOR", value);
        }
        command.output().unwrap()
    };
    let expected = run(common::go_binary());
    let actual = run(Path::new(env!("CARGO_BIN_EXE_esbuild")));
    assert_eq!(actual.status.code(), expected.status.code(), "{args:?}, NO_COLOR={no_color:?}");
    assert_eq!(actual.stderr, expected.stderr, "{args:?}, NO_COLOR={no_color:?}");
    assert_eq!(actual.stdout, expected.stdout, "{args:?}, NO_COLOR={no_color:?}");
    actual
}

#[test]
fn help() {
    for flag in ["-h", "-help", "--help", "/?"] {
        let output = compare_with_go(&[flag], None);
        assert_eq!(output.stdout, help_text(logger::Colors::default()).as_bytes());
    }
    for no_color in [None, Some(""), Some("1")] {
        compare_with_go(&["--help", "--color=true", "--log-level=silent"], no_color);
        compare_with_go(&["--color", "--timing", "-h", "--color=false"], no_color);
    }
}

#[test]
fn version_and_early_exit_order() {
    compare_with_go(&["--version"], None);
    compare_with_go(&["--version", "--help", "--service=wrong"], None);
    compare_with_go(&["--trace=.", "--watch=forever", "/?", "--version"], None);
    compare_with_go(&["--service=wrong", "--version"], None);
    compare_with_go(&[format!("--service={ESBUILD_VERSION}").as_str(), "--version"], None);
}

#[test]
fn service_version() {
    for version in ["", "0", "0.28.1", "0.28.20", "a\n\"\\\t\u{1b}", "版本😀", &"x".repeat(4096)] {
        compare_with_go(&[format!("--service={version}")], None);
    }
    compare_with_go(&["--color=true", "--service=bad"], None);
    compare_with_go(&["--service=bad", "--log-level=silent"], None);
    compare_with_go(&["--ping", "--trace=.", "--service=bad", "--color"], None);
    let service = format!("--service={ESBUILD_VERSION}");
    compare_with_go(&[service.as_str()], None);
    compare_with_go(&["--trace=.", &service, "--watch", "--heap=."], None);
}

#[cfg(unix)]
#[test]
fn invalid_utf8_service_version() {
    use std::os::unix::ffi::OsStrExt;
    compare_with_go(&[OsStr::from_bytes(b"--service=\xff\xc0\x80\xed\xa0\x80")], None);
}

#[cfg(unix)]
#[test]
fn invalid_utf8_profile_path() {
    use std::os::unix::ffi::OsStrExt;
    let profile = OsStr::from_bytes(b"--heap=missing-\xff\xc0\x80/profile");
    compare_with_go(&[profile], None);
    for flag in [
        "--color",
        "--color=false",
        "--log-level=info",
        "--log-level=warning",
        "--log-level=error",
        "--log-level=silent",
        "--log-level=clang",
        "--log-level=visualstudio",
    ] {
        compare_with_go(&[profile, OsStr::new(flag)], None);
    }
}

#[test]
fn profile_creation() {
    for flag in ["--trace", "--heap", "--cpuprofile"] {
        compare_with_go(&[format!("{flag}=.")], None);
        compare_with_go(&[format!("{flag}=missing-dir/profile"), "--color=true".into()], None);
    }
    compare_with_go(&["--heap=.", "--trace=missing-dir/profile", "--cpuprofile=."], None);
    compare_with_go(&["--trace=.", "--trace=", "--heap=.", "--log-level=silent"], None);

    // Create the two earlier files, then fail before the 30-second loop.
    let dir = std::env::temp_dir().join(format!("esbuild-main-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let trace = dir.join("trace");
    let heap = dir.join("heap");
    compare_with_go(
        &[format!("--heap={}", heap.display()), format!("--trace={}", trace.display()), "--cpuprofile=.".into()],
        None,
    );
    // Note: Rust creates and truncates the files but has no Go runtime payloads.
    assert_eq!(std::fs::metadata(&heap).unwrap().len(), 0);
    assert_eq!(std::fs::metadata(&trace).unwrap().len(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}
