// Copyright 2011 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

use super::*;

#[test]
fn limits() {
    let mut p = Parser::new("x");
    let mut node = p.new_regexp(OpLiteral);
    p.pool[node].rune.push(120);
    p.stack.push(node);
    for n in [MAX_RUNES - 1, MAX_RUNES, MAX_RUNES + 1] {
        p.num_runes = n;
        assert_eq!(p.check_limits(node).is_ok(), n <= 33554432);
    }
    p.num_runes = 0;
    for depth in 2..=1001 {
        let parent = p.new_regexp(OpCapture);
        p.pool[parent].sub.push(node);
        node = parent;
        p.stack[0] = node;
        assert_eq!(p.check_limits(node).is_ok(), depth <= 1000);
    }
    let rep = p.new_regexp(OpRepeat);
    p.pool[rep].max = 1000;
    p.pool[rep].min = 1000;
    p.pool[rep].sub.push(node);
    p.size = true;
    for n in 3355442..=3355444 {
        p.pool[node].size = n / 1000;
        p.pool[rep].min = 1000 - (n % 1000) as i32;
        assert_eq!(p.check_size(rep).is_ok(), n <= 3355443);
    }
}

#[test]
fn fold_constants() {
    let mut folded = (0..=MAX_RUNE).filter(|&r| simple_fold(r) != r);
    assert_eq!(folded.next(), Some(MIN_FOLD));
    assert_eq!(folded.next_back(), Some(MAX_FOLD));
    for &(r, f) in unicode_tables::SIMPLE_FOLD {
        assert_eq!(min_fold_rune(r), min_fold_rune(f));
    }
}

#[test]
fn incremental_concat_and_repeat() {
    let mut p = Parser::new("abc*?+");
    for c in [97, 98, 99] {
        p.literal(c).unwrap();
    }
    assert_eq!(p.pool[p.stack[0]].rune, [97, 98]);
    assert_eq!(p.repeat(OpStar, 0, 0, "*?+", "?+", "").unwrap(), "+");
    let r = &p.pool[p.stack[1]];
    assert_eq!(r.flags & NON_GREEDY, NON_GREEDY);
    assert_eq!(p.pool[r.sub[0]].rune, [99]);
    assert_eq!(p.repeat(OpPlus, 0, 0, "+", "", "*?+").unwrap_err().expr, "*?+");
}

#[test]
fn append_range_collapse() {
    // It looks back two ranges, so the slice never grows very large.
    // Note that we are not calling cleanClass.
    let mut r = Vec::new();
    for c in 65..=90 {
        append_range(&mut r, c, c);
        append_range(&mut r, c + 32, c + 32);
    }
    assert_eq!(r, [65, 90, 97, 122]);
}

#[test]
fn factor() {
    let mut p = Parser::new("abc|abd|aef|bcx|bcy");
    for c in p.whole_regexp.bytes() {
        if c == b'|' {
            p.parse_vertical_bar().unwrap()
        } else {
            p.literal(c.into()).unwrap()
        }
    }
    p.concat().unwrap();
    if p.swap_vertical_bar() {
        p.stack.pop();
    }
    p.alternate().unwrap();
    let alt = &p.pool[p.stack[0]];
    assert_eq!(alt.op, OpAlternate);
    assert_eq!(alt.sub.len(), 2);
    assert_eq!(p.pool[p.pool[alt.sub[1]].sub[0]].rune, [98, 99]);
    assert_eq!(p.pool[p.pool[alt.sub[1]].sub[1]].rune, [120, 121]);
}

#[test]
fn repeat_and_escape_boundaries() {
    for n in [99_999_999, 100_000_000, 100_000_001] {
        assert_eq!(parse_int(&n.to_string()), Some((n, "")));
        assert_eq!(parse_int(&format!("{n}0")), Some((if n == 99_999_999 { 999_999_990 } else { -1 }, "")));
    }
    assert_eq!(parse_repeat("{2,0}"), Some((2, 0, "")));
    assert_eq!(parse_repeat("{2,01}"), None);
    assert_eq!(parse_repeat("{2,1234567890}"), Some((-1, -1, "")));
    for (s, n, t) in [(r"\0x", 0, "x"), (r"\10", 8, ""), (r"\7777", 511, "7"), (r"\x{10ffff}", MAX_RUNE, "")] {
        assert_eq!(parse_escape(s).unwrap(), (n, t));
    }
    for (s, expr) in
        [(r"\xGGx", r"\xGG"), (r"\x0", r"\x0"), (r"\x{110000}", r"\x{110000"), (r"\x{}", r"\x{}"), (r"\1a", r"\1")]
    {
        assert_eq!(parse_escape(s).unwrap_err().expr, expr);
    }
}

#[test]
fn perl_flags() {
    let mut p = Parser::new("");
    assert_eq!(p.parse_perl_flags("(?sim-U:a)").unwrap(), "a)");
    assert_eq!(p.flags, DOT_NL | FOLD_CASE);
    p.parse_right_paren().unwrap();
    assert_eq!(p.flags, ONE_LINE);
    for name in ["(?<0>a)", "(?P<0>a)"] {
        assert_eq!(p.parse_perl_flags(name).unwrap(), "a)");
        assert_eq!(p.pool[*p.stack.last().unwrap()].name, "0");
    }
    for s in ["(?<", "(?P<", "(?-:", "(?--", "(?i不"] {
        assert_eq!(p.parse_perl_flags(s).unwrap_err().code, ERR_INVALID_PERL_OP);
    }
}

#[test]
fn classes() {
    let mut p = Parser::new("");
    for (s, expected) in [
        (r"[\s]", &[9, 10, 12, 13, 32, 32][..]),
        (r"[[:space:]]", &[9, 13, 32, 32]),
        (r"[\P{^Braille}]", &[0x2800, 0x28ff]),
        (r"[\P{Any}]", &[]),
    ] {
        p.parse_class(s).unwrap();
        assert_eq!(p.pool[p.stack.pop().unwrap()].rune, expected);
    }
    p.flags |= FOLD_CASE;
    for s in [r"[a-z]", r"[[:lower:]]", r"[[:upper:]]"] {
        p.parse_class(s).unwrap();
        assert_eq!(p.pool[p.stack.pop().unwrap()].rune, [65, 90, 97, 122, 383, 383, 8490, 8490]);
    }
}

// From regexp/syntax/parse_test.go. Dump the structure explicitly so
// different parses that print the same pattern can be distinguished.
fn dump(p: &Parser<'_>, id: Id, b: &mut String) {
    use std::fmt::Write;
    let re = &p.pool[id];
    if matches!(re.op, OpStar | OpPlus | OpQuest | OpRepeat) && re.flags & NON_GREEDY != 0 {
        b.push('n');
    }
    b.push_str(match re.op {
        OpLiteral if re.rune.len() > 1 => "str",
        OpLiteral => "lit",
        OpNoMatch => "no",
        OpEmptyMatch => "emp",
        OpCharClass => "cc",
        OpAnyCharNotNL => "dnl",
        OpAnyChar => "dot",
        OpBeginLine => "bol",
        OpEndLine => "eol",
        OpBeginText => "bot",
        OpEndText => "eot",
        OpWordBoundary => "wb",
        OpNoWordBoundary => "nwb",
        OpCapture => "cap",
        OpStar => "star",
        OpPlus => "plus",
        OpQuest => "que",
        OpRepeat => "rep",
        OpConcat => "cat",
        OpAlternate => "alt",
        _ => unreachable!(),
    });
    if re.op == OpLiteral && re.flags & FOLD_CASE != 0 && re.rune.iter().any(|&r| simple_fold(r) != r) {
        b.push_str("fold");
    }
    b.push('{');
    match re.op {
        OpEndText if re.flags & WAS_DOLLAR == 0 => b.push_str(r"\z"),
        OpLiteral => b.extend(re.rune.iter().map(|&r| char::from_u32(r).unwrap_or(char::REPLACEMENT_CHARACTER))),
        OpRepeat => write!(b, "{},{} ", re.min, re.max).unwrap(),
        OpCapture if !re.name.is_empty() => write!(b, "{}:", re.name).unwrap(),
        OpCharClass => {
            for (i, r) in re.rune.chunks_exact(2).enumerate() {
                if i != 0 {
                    b.push(' ');
                }
                write!(b, "{:#x}", r[0]).unwrap();
                if r[1] != r[0] {
                    write!(b, "-{:#x}", r[1]).unwrap();
                }
            }
        }
        _ => {}
    }
    for &sub in &re.sub {
        dump(p, sub, b);
    }
    b.push('}');
}

#[test]
fn parse_dump() {
    fn unhex(s: &str) -> String {
        String::from_utf8((0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect())
            .unwrap()
    }
    let mut count = 0;
    for line in include_str!("../tests/golden/go_regexp.tsv").lines() {
        if let Some(fields) = line.strip_prefix("dump\t") {
            let (pat, want) = fields.split_once('\t').unwrap();
            let pat = unhex(pat);
            let p = parse(&pat).unwrap();
            let mut got = String::new();
            dump(&p, p.stack[0], &mut got);
            assert_eq!(got, unhex(want), "{pat:?}");
            count += 1;
        }
    }
    assert!(count >= 172);
}

#[test]
fn repeat_bounds() {
    for n in [999, 1000, 1001] {
        for pattern in [format!("x{{{n},}}"), format!("x{{0,{n}}}"), format!("(?:x{{{n}}}){{1}}")] {
            assert_eq!(parse(&pattern).is_ok(), n <= 1000, "{pattern}");
        }
    }
    for n in [499, 500, 501] {
        for pattern in [format!("(?:x{{{n}}}){{2}}"), format!("(?:x{{2}}){{{n},}}")] {
            assert_eq!(parse(&pattern).is_ok(), n <= 500, "{pattern}");
        }
    }
    for (pattern, ok) in [
        ("x{0}", true),
        ("x{0,0}", true),
        ("x{1,0}", false),
        ("x{1,1}", true),
        ("x{2,1}", false),
        ("[a-a]", true),
        ("[a-b]", true),
        ("[b-a]", false),
        ("x{01}", true),
        ("x{00}", true),
    ] {
        assert_eq!(parse(pattern).is_ok(), ok, "{pattern}");
    }
}

#[test]
fn complement_edges() {
    for (orig, expected) in [
        (vec![0, MAX_RUNE], vec![]),
        (vec![1, MAX_RUNE - 1], vec![0, 0, MAX_RUNE, MAX_RUNE]),
        (vec![0, 0, 2, MAX_RUNE], vec![1, 1]),
        (vec![], vec![0, MAX_RUNE]),
    ] {
        let mut neg = Vec::new();
        append_negated_class(&mut neg, &orig);
        assert_eq!(neg, expected);
        let mut inverted = orig;
        negate_class(&mut inverted);
        assert_eq!(inverted, expected);
    }
}

#[test]
fn byte_mode_and_rune_boundaries() {
    use crate::compile;
    for (pattern, bytes) in [
        (r"^/app/(?:[^/]*(?:/|$))*[^/]*\.css$", true),
        (r"^.*$", true),
        (r"^[^\x00-\x7f]*$", true),
        (r"^[^\x00-\x80]*$", false),
        (r"^[^\x00-\x7e]*$", true),
        (r"^[^/]+[^/]+$", false),
        (r"^a.*\B.*b$", false),
        (r"[\x7e-\x80]", false),
        (r"[\x7e-\x7f]", true),
        (r"\x7f", true),
        (r"\x80", false),
        (r"\x81", false),
    ] {
        assert_eq!(compile(pattern).unwrap().bytes, bytes, "{pattern}");
    }
    for pattern in [r"\B|☃", r"\B|\x{fffd}"] {
        let re = compile(pattern).unwrap();
        assert!(re.match_string(if pattern.ends_with('☃') { "a☃b".as_bytes() } else { b"a\xffb" }));
        assert!(!re.match_string("a界b".as_bytes()));
    }
}

#[cfg(not(target_family = "wasm"))]
#[test]
fn compiler_stack() {
    for depth in 127..=129 {
        let pattern = format!("{}.{}", "(?:a".repeat((depth - 1) / 2), ")?".repeat((depth - 1) / 2));
        let pattern = if depth % 2 == 0 { format!("(?:{pattern})+") } else { pattern };
        let (hir, _) = translate(&pattern).unwrap();
        assert_eq!(crate::needs_large_stack(&hir), depth > 128);
    }
}

#[test]
fn vertical_bar_stack() {
    // Detect premature swapping and a missed on-the-fly merge. The final
    // tree alone can hide these errors because factor also merges classes.
    let mut p = Parser::new("");
    assert!(!p.swap_vertical_bar());
    let bar = p.op(VerticalBar).unwrap();
    assert!(!p.swap_vertical_bar());
    p.literal(97).unwrap();
    assert!(p.swap_vertical_bar());
    assert_eq!(p.stack[1], bar);
    p.literal(98).unwrap();
    assert!(p.swap_vertical_bar());
    assert_eq!(p.stack.len(), 2);
    assert_eq!(p.stack[1], bar);
    assert_eq!(p.pool[p.stack[0]].rune, [97, 98]);
}

#[test]
fn factor_single_class() {
    // Round 3 only creates and cleans a character class for a run of
    // at least two. For a lone class the original node survives untouched.
    let mut p = Parser::new("");
    let first = p.new_regexp(OpCharClass);
    p.pool[first].rune.extend([0, MAX_RUNE]);
    let second = p.new_regexp(OpBeginText);
    let root = p.collapse(vec![first, second], OpAlternate).unwrap();
    assert_eq!(p.pool[root].sub, [first, second]);
    assert_eq!(p.pool[first].op, OpCharClass);
}
