//! Port of esbuild's Go package "internal/compat".

mod css_table;
mod js_table;

pub use css_table::*;
pub use js_table::*;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) struct V {
    major: u16,
    minor: u8,
    patch: u8,
}

pub(crate) const V_ZERO: V = V { major: 0, minor: 0, patch: 0 };

pub(crate) const fn v(major: u16, minor: u8, patch: u8) -> V {
    V { major, minor, patch }
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct Semver {
    /// "1.2.3-alpha" => { Parts: {1, 2, 3}, PreRelease: "-alpha" }
    pub parts: Vec<isize>,
    pub pre_release: String,
}

impl Semver {
    pub fn string(&self) -> String {
        let mut b = String::new();
        for part in &self.parts {
            if !b.is_empty() {
                b.push('.');
            }
            b.push_str(&part.to_string());
        }
        b.push_str(&self.pre_release);
        b
    }
}

/// Returns <0 if "a < b"
/// Returns 0 if "a == b"
/// Returns >0 if "a > b"
pub(crate) fn compare_versions(a: V, b: &Semver) -> isize {
    let mut diff = a.major as isize;
    if !b.parts.is_empty() {
        diff -= b.parts[0];
    }
    if diff == 0 {
        diff = a.minor as isize;
        if b.parts.len() > 1 {
            diff -= b.parts[1];
        }
    }
    if diff == 0 {
        diff = a.patch as isize;
        if b.parts.len() > 2 {
            diff -= b.parts[2];
        }
    }
    if diff == 0 && !b.pre_release.is_empty() {
        return 1; // "1.0.0" > "1.0.0-alpha"
    }
    diff
}

pub fn compare_semver(a: &Semver, b: &Semver) -> isize {
    let an = a.parts.len();
    let bn = b.parts.len();

    let n = an.max(bn);

    for i in 0..n {
        let ai = if i < an { a.parts[i] } else { 0 };
        let bi = if i < bn { b.parts[i] } else { 0 };
        if ai != bi {
            return ai - bi;
        }
    }

    if a.pre_release.is_empty() != b.pre_release.is_empty() {
        return b.pre_release.len() as isize - a.pre_release.len() as isize;
    }

    let mut a_tail = a.pre_release.strip_prefix('-').unwrap_or(&a.pre_release);
    let mut b_tail = b.pre_release.strip_prefix('-').unwrap_or(&b.pre_release);

    while !a_tail.is_empty() && !b_tail.is_empty() {
        let a_head;
        let b_head;
        (a_head, a_tail) = split_off_next_pre_release_part(a_tail);
        (b_head, b_tail) = split_off_next_pre_release_part(b_tail);
        if a_head == b_head {
            continue;
        }

        // Check for numbers
        return match (pre_release_part_to_number(a_head), pre_release_part_to_number(b_head)) {
            // Lexicographic comparison for non-numbers
            (None, None) => {
                if a_head < b_head {
                    -1
                } else {
                    1
                }
            }

            // Numeric comparison for numbers
            (Some(a_num), Some(b_num)) => {
                if a_num != b_num {
                    a_num - b_num
                } else {
                    // Compare lengths for different text but equal numbers (e.g. "0" vs. "00")
                    a_head.len() as isize - b_head.len() as isize
                }
            }

            // One is a number and the other isn't
            (Some(_), None) => -1,
            (None, Some(_)) => 1,
        };
    }

    a_tail.len() as isize - b_tail.len() as isize
}

fn split_off_next_pre_release_part(text: &str) -> (&str, &str) {
    if let Some(i) = text.find('.') {
        return (&text[..i], &text[i + 1..]);
    }
    (text, "")
}

fn pre_release_part_to_number(text: &str) -> Option<isize> {
    if text.bytes().any(|c| !c.is_ascii_digit()) {
        return None;
    }

    // Like Go's "strconv.Atoi", this fails for an empty string and on overflow
    text.parse().ok()
}

/// The start is inclusive and the end is exclusive
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct VersionRange {
    start: V,
    end: V, // Use 0.0.0 for "no end"
}

/// The Go version of this is "map[Feature]map[Engine][]versionRange"
pub(crate) type FeatureTable<Feature> = &'static [(Feature, &'static [(Engine, &'static [VersionRange])])];

pub(crate) fn is_version_supported(ranges: &[VersionRange], version: &Semver) -> bool {
    for r in ranges {
        if compare_versions(r.start, version) <= 0 && (r.end == V_ZERO || compare_versions(r.end, version) > 0) {
            return true;
        }
    }
    false
}

pub fn symbol_feature(kind: ast::SymbolKind) -> JSFeature {
    match kind {
        ast::SymbolPrivateField => CLASS_PRIVATE_FIELD,
        ast::SymbolPrivateMethod => CLASS_PRIVATE_METHOD,
        ast::SymbolPrivateGet | ast::SymbolPrivateSet | ast::SymbolPrivateGetSetPair => CLASS_PRIVATE_ACCESSOR,
        ast::SymbolPrivateStaticField => CLASS_PRIVATE_STATIC_FIELD,
        ast::SymbolPrivateStaticMethod => CLASS_PRIVATE_STATIC_METHOD,
        ast::SymbolPrivateStaticGet | ast::SymbolPrivateStaticSet | ast::SymbolPrivateStaticGetSetPair => {
            CLASS_PRIVATE_STATIC_ACCESSOR
        }
        _ => JSFeature(0),
    }
}

// Port of "compat_test.go". It's here instead of in "tests" because it tests
// things that aren't public.
#[cfg(test)]
mod compat_test {
    use super::*;

    fn semver(parts: &[isize], pre_release: &str) -> Semver {
        Semver { parts: parts.to_vec(), pre_release: pre_release.to_string() }
    }

    fn observe(result: isize) -> char {
        if result < 0 {
            '<'
        } else if result > 0 {
            '>'
        } else {
            '='
        }
    }

    #[test]
    fn test_compare_versions() {
        let check = |a: V, b: Semver, expected: char| {
            let at = format!("{}.{}.{}", a.major, a.minor, a.patch);
            let bt = b.string();
            assert_eq!(observe(compare_versions(a, &b)), expected, "{at:?} ? {bt:?}");
        };

        check(v(0, 0, 0), semver(&[], ""), '=');

        check(v(1, 0, 0), semver(&[], ""), '>');
        check(v(0, 1, 0), semver(&[], ""), '>');
        check(v(0, 0, 1), semver(&[], ""), '>');

        check(v(0, 0, 0), semver(&[1], ""), '<');
        check(v(0, 0, 0), semver(&[0, 1], ""), '<');
        check(v(0, 0, 0), semver(&[0, 0, 1], ""), '<');

        check(v(0, 4, 0), semver(&[0, 5, 0], ""), '<');
        check(v(0, 5, 0), semver(&[0, 5, 0], ""), '=');
        check(v(0, 6, 0), semver(&[0, 5, 0], ""), '>');

        check(v(0, 5, 0), semver(&[0, 5, 1], ""), '<');
        check(v(0, 5, 0), semver(&[0, 5, 0], ""), '=');
        check(v(0, 5, 1), semver(&[0, 5, 0], ""), '>');

        check(v(0, 5, 0), semver(&[0, 5], ""), '=');
        check(v(0, 5, 1), semver(&[0, 5], ""), '>');

        check(v(1, 0, 0), semver(&[1], ""), '=');
        check(v(1, 1, 0), semver(&[1], ""), '>');
        check(v(1, 0, 1), semver(&[1], ""), '>');

        check(v(1, 2, 0), semver(&[1, 2], "-pre"), '>');
        check(v(1, 2, 1), semver(&[1, 2], "-pre"), '>');
        check(v(1, 1, 0), semver(&[1, 2], "-pre"), '<');

        check(v(1, 2, 3), semver(&[1, 2, 3], "-pre"), '>');
        check(v(1, 2, 2), semver(&[1, 2, 3], "-pre"), '<');
    }

    #[test]
    fn test_compare_semver() {
        let check = |a: Semver, b: Semver, expected: char| {
            let at = a.string();
            let bt = b.string();
            assert_eq!(observe(compare_semver(&a, &b)), expected, "{at:?} ? {bt:?}");

            // Automatically generate reverse comparison cases to cut down on test count
            if expected == '<' {
                assert_eq!(observe(compare_semver(&b, &a)), '>', "{bt:?} ? {at:?}");
            } else if expected == '>' {
                panic!("write this case the other way around: {at:?} ? {bt:?}");
            }
        };

        check(semver(&[], ""), semver(&[], ""), '=');
        check(semver(&[0], ""), semver(&[], ""), '=');
        check(semver(&[], ""), semver(&[0], ""), '=');
        check(semver(&[0], ""), semver(&[0], ""), '=');
        check(semver(&[0, 0], ""), semver(&[0], ""), '=');
        check(semver(&[0], ""), semver(&[0], ""), '=');
        check(semver(&[0, 0], ""), semver(&[0, 0], ""), '=');
        check(semver(&[1], "-alpha"), semver(&[1], "-alpha"), '=');
        check(semver(&[1, 0], "-alpha"), semver(&[1], "-alpha"), '=');
        check(semver(&[1, 0], "-alpha"), semver(&[1, 0, 0], "-alpha"), '=');

        check(semver(&[], ""), semver(&[1], ""), '<');
        check(semver(&[], ""), semver(&[0, 1], ""), '<');
        check(semver(&[0], ""), semver(&[1], ""), '<');
        check(semver(&[0, 1], ""), semver(&[1], ""), '<');
        check(semver(&[0, 1], ""), semver(&[1, 0], ""), '<');
        check(semver(&[2, 0, 1], ""), semver(&[2, 1, 0], ""), '<');
        check(semver(&[2, 0, 1], ""), semver(&[2, 0, 2], ""), '<');
        check(semver(&[1], "-alpha"), semver(&[1], ""), '<');
        check(semver(&[1, 0], "-alpha"), semver(&[1], "-alpha.1"), '<');
        check(semver(&[1, 0], "-alpha.1"), semver(&[1], "-alpha.beta"), '<');
        check(semver(&[1, 0], "-alpha.1"), semver(&[1], "-alpha.11"), '<');
        check(semver(&[1, 0], "-alpha.1"), semver(&[1], "-alpha.02"), '<');
        check(semver(&[1, 0], "-alpha.1"), semver(&[1], "-alpha.01"), '<');
        check(semver(&[1, 0], "-alpha.01"), semver(&[1], "-alpha.2"), '<');
        check(semver(&[1, 0], "-alpha.08"), semver(&[1], "-alpha.011"), '<');
    }
}
