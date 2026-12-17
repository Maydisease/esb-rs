//! Run tools/bench/go_regexp/run.sh. The Go driver supplies both the inputs
//! and the expected match count and checksum for each timed pass.

use regex_automata::{
    dfa::{dense, Automaton},
    meta::Regex,
    util::syntax,
    Input,
};
use std::borrow::Cow;
use std::time::Instant;

// As in go_std::utf8::to_string_like_go, use one U+FFFD for each bad byte.
// Keep the benchmark independent of any additional crate dependencies.
fn converted(text: &[u8]) -> Cow<'_, str> {
    if let Ok(s) = std::str::from_utf8(text) {
        return Cow::Borrowed(s);
    }
    let mut s = String::with_capacity(text.len());
    for chunk in text.utf8_chunks() {
        s.push_str(chunk.valid());
        for _ in chunk.invalid() {
            s.push(char::REPLACEMENT_CHARACTER);
        }
    }
    Cow::Owned(s)
}

// For ^.{4}$, replacing [^\n] with a byte class would count multi-byte
// characters more than once. Instead, drive the automaton with individual
// transitions for invalid bytes without allocating a converted string.
// This expression is anchored at both ends, so only check for a match at EOI.
fn stream(dfa: &dense::DFA<Vec<u32>>, text: &[u8]) -> bool {
    let mut state = dfa.start_state_forward(&Input::new(text)).unwrap();
    for chunk in text.utf8_chunks() {
        for b in chunk.valid().bytes() {
            state = dfa.next_state(state, b);
        }
        for _ in chunk.invalid() {
            for b in "\u{fffd}".bytes() {
                state = dfa.next_state(state, b);
            }
        }
    }
    dfa.is_match_state(dfa.next_eoi_state(state))
}

struct Case<'a> {
    label: &'a str,
    inputs: Vec<&'a [u8]>,
    rounds: usize,
    matches: usize,
    checksum: u64,
}

impl Case<'_> {
    fn measure(&self, strategy: &str, is_match: impl Fn(&[u8]) -> bool) {
        let mut times = Vec::with_capacity(self.rounds);
        for round in 0..=self.rounds {
            let start = Instant::now();
            let (mut matches, mut checksum) = (0, 0u64);
            for &s in &self.inputs {
                let matched = is_match(s);
                checksum = checksum.wrapping_mul(31).wrapping_add(matched as u64);
                matches += matched as usize;
            }
            let elapsed = start.elapsed();
            assert_eq!((matches, checksum), (self.matches, self.checksum), "{} {strategy}", self.label);
            if round != 0 {
                times.push(elapsed);
            }
        }
        times.sort();
        println!(
            "{:<18} {strategy:<7} matches={} checksum={:016x} min={:6.2}ms median={:6.2}ms",
            self.label,
            self.matches,
            self.checksum,
            times[0].as_secs_f64() * 1000.0,
            times[times.len() / 2].as_secs_f64() * 1000.0
        );
    }
}

fn main() {
    let data = std::fs::read(std::env::args_os().nth(1).expect("expected corpus from Go driver")).unwrap();
    let mut lines = data.strip_suffix(b"\n").unwrap().split(|&b| b == b'\n');
    while let Some(header) = lines.next() {
        let mut fields = std::str::from_utf8(header).unwrap().split_ascii_whitespace();
        let label = fields.next().unwrap();
        let pattern = fields.next().unwrap();
        let rounds = fields.next().unwrap().parse().unwrap();
        let count = fields.next().unwrap().parse().unwrap();
        let case = Case {
            label,
            inputs: lines.by_ref().take(count).collect(),
            rounds,
            matches: fields.next().unwrap().parse().unwrap(),
            checksum: fields.next().unwrap().parse().unwrap(),
        };
        assert_eq!(case.inputs.len(), count);

        let re = esbuild_go_regexp::compile(pattern).unwrap();
        assert_eq!(re.string(), pattern);
        case.measure("port", |s| re.match_string(s));

        let unicode = Regex::new(pattern).unwrap();
        case.measure("convert", |s| unicode.is_match(converted(s).as_bytes()));
        if pattern == "^.{4}$" {
            let dfa = dense::DFA::new(pattern).unwrap();
            case.measure("stream", |s| stream(&dfa, s));
        } else {
            // For these three expressions every consuming atom is ASCII or
            // [^/]*. A run of non-slash bytes is a run of non-slash runes
            // even with malformed UTF-8, and the length of the run is immaterial.
            let bytes =
                Regex::builder().syntax(syntax::Config::new().utf8(false).unicode(false)).build(pattern).unwrap();
            case.measure("bytes", |s| bytes.is_match(s));
        }
    }
}
