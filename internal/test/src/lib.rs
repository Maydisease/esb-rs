//! Port of esbuild's Go package "internal/test". These are helpers for the
//! ported Go tests.

use std::fmt::Debug;

mod diff;

pub use diff::diff;

#[track_caller]
pub fn assert_equal<A: PartialEq<B> + Debug, B: Debug>(observed: A, expected: B) {
    if observed != expected {
        panic!("{observed:?} != {expected:?}");
    }
}

/// Like the Go version, this is for multi-line text where a line-by-line
/// diff is easier to read than the two values printed one after the other.
#[track_caller]
pub fn assert_equal_with_diff(observed: &str, expected: &str) {
    if observed != expected {
        let color = !fs::check_if_windows();
        panic!("\n{}", diff(expected, observed, color));
    }
}

pub fn source_for_test(contents: &str) -> logger::Source {
    source_for_test_bytes(contents.as_bytes())
}

/// Go strings can hold invalid UTF-8, and some tests rely on that
pub fn source_for_test_bytes(contents: &[u8]) -> logger::Source {
    logger::Source {
        index: 0,
        key_path: logger::Path { text: "<stdin>".to_string(), ..Default::default() },
        pretty_paths: logger::PrettyPaths { abs: "<stdin>".to_string(), rel: "<stdin>".to_string() },
        contents: logger::SharedBytes::from(contents),
        identifier_name: "stdin".to_string(),
    }
}
