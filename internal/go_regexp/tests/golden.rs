//! Compare regexp.Compile and Regexp.MatchString to Go 1.26.1.
//! Regenerate with tools/run_oracle.sh go_regexp.
use esbuild_go_regexp::{compile, Regexp};

const GOLDEN: &str = include_str!("golden/go_regexp.tsv");

fn bytes(spec: &str) -> Vec<u8> {
    if spec == "-" {
        return Vec::new();
    }
    let mut decoded = Vec::new();
    for part in spec.split(',') {
        let (count, hex) = match part.split_once('*') {
            Some((n, h)) => (n.parse::<usize>().unwrap(), h),
            None => (1, part),
        };
        let start = decoded.len();
        for i in (0..hex.len()).step_by(2) {
            decoded.push(u8::from_str_radix(&hex[i..i + 2], 16).unwrap());
        }
        let end = decoded.len();
        for _ in 1..count {
            decoded.extend_from_within(start..end);
        }
    }
    decoded
}

// Keep the large size-limit fixtures together so only one is live at a
// time. Independent groups can run in parallel or be targeted by name.
fn check(group: &str, minimum: (usize, usize, usize)) {
    let mut lines = GOLDEN.lines();
    let mut header = lines.next().unwrap().split('\t');
    assert_eq!(header.next(), Some("inputs"));
    let common: Vec<_> = header.map(bytes).collect();
    let (mut accepted, mut rejected, mut matches) = (0, 0, 0);
    for (i, line) in lines.enumerate() {
        let n = i + 2;
        let mut fields = line.split('\t');
        let source = fields.next().unwrap();
        let section = match source {
            "dump" => continue, // Compared directly to the parser's syntax tree.
            "depth" => "depth",
            "maxSize" | "maxRunes" | "repeat" | "product" | "invalidRegexps" | "badRe" => "limits",
            "syntax" | "escape" | "posix" | "perl" => "syntax",
            "unicode" | "rune" | "fold" => "unicode",
            "esbuild" | "glob" => "esbuild",
            "long" | "bytes" => "bytes",
            "mixed" => "mixed",
            _ => "stdlib",
        };
        if section != group {
            continue;
        }
        let pattern = String::from_utf8(bytes(fields.next().unwrap())).unwrap();
        let expected = fields.next().unwrap();
        let result = compile(&pattern);
        if let Some(error) = expected.strip_prefix('!') {
            let want = match error.split_once('@') {
                Some((left, right)) => [bytes(left), pattern.as_bytes().to_vec(), bytes(right)].concat(),
                None => bytes(error),
            };
            let Err(actual) = result else {
                panic!("line {n} ({source}): compiled {pattern:?}, expected an error");
            };
            assert_eq!(actual.to_string(), String::from_utf8(want).unwrap(), "line {n} ({source}): {pattern:?}");
            rejected += 1;
            continue;
        }
        let re = result.unwrap_or_else(|err| panic!("line {n} ({source}): {pattern:?}: {err}"));
        assert_eq!(re.string(), pattern, "line {n} ({source})");
        accepted += 1;
        let extra: Vec<_> = fields.map(bytes).collect();
        let bits = expected.strip_prefix('+').unwrap().as_bytes();
        assert_eq!(bits.len(), common.len() + extra.len(), "line {n} ({source})");
        for (j, (text, &bit)) in common.iter().chain(&extra).zip(bits).enumerate() {
            assert!(matches!(bit, b'0' | b'1'));
            let actual = re.match_string(text);
            assert_eq!(
                actual,
                bit == b'1',
                "line {n} ({source}), input {j}: {pattern:?} on {:?}",
                &text[..text.len().min(80)]
            );
            matches += 1;
        }
    }
    assert!(
        accepted >= minimum.0 && rejected >= minimum.1 && matches >= minimum.2,
        "truncated {group} corpus: {accepted} successful compiles, {rejected} errors, {matches} match checks"
    );
}

#[test]
fn matches_go_stdlib() {
    check("stdlib", (2552, 86, 169_148));
}

#[test]
fn matches_go_limits() {
    check("limits", (176, 210, 11_547));
}

#[test]
fn matches_go_depth() {
    check("depth", (16, 7, 988));
}

#[test]
fn matches_go_syntax() {
    check("syntax", (416, 510, 45_158));
}

#[test]
fn matches_go_unicode() {
    check("unicode", (790, 152, 108_628));
}

#[test]
fn matches_go_esbuild() {
    check("esbuild", (30, 5, 2364));
}

#[test]
fn matches_go_bytes() {
    check("bytes", (60, 0, 26_693));
}

#[test]
fn matches_go_mixed() {
    check("mixed", (3705, 895, 246_583));
}

#[test]
fn clone_and_share() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<Regexp>();
    let original = compile(r"(?i)^(.+\.tsx?|\x{fffd})$").unwrap();
    let clone = original.clone();
    assert_eq!(clone.string(), original.string());
    drop(original);
    assert!(clone.match_string(b"src/main.TSX"));
    assert!(clone.match_string(b"\xff"));
    assert!(!clone.match_string(b"src/main.js"));
}
