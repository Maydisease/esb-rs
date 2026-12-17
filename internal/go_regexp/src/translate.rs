// Copyright 2011 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Lower the Go syntax tree directly to regex-syntax HIR. Don't parse
//! or case-fold it again using the engine's different syntax or Unicode.
use super::*;
use regex_syntax::hir::{
    Class, ClassBytes, ClassBytesRange, ClassUnicode, ClassUnicodeRange, Dot, Hir, HirKind, Look, Repetition,
};

// Note: a run of non-slash bytes is a run of non-slash runes, even on
// malformed input. This covers globstar and similar esbuild filters. Only
// use byte classes when every non-ASCII consumer is a star over *all*
// non-ASCII runes. A plus, a counted repeat or a word assertion could
// distinguish the inside of a multibyte character from its boundaries.
fn byte_mode(p: &Parser<'_>) -> bool {
    let mut work = vec![(p.stack[0], false)];
    while let Some((i, star)) = work.pop() {
        let re = &p.pool[i];
        match re.op {
            OpLiteral if re.flags & FOLD_CASE != 0 || re.rune.iter().any(|&r| r >= 128) => return false,
            OpCharClass if re.rune.last().is_some_and(|&r| r >= 128) => {
                if !star || !matches!(*re.rune, [.., 0..=128, MAX_RUNE]) {
                    return false;
                }
            }
            OpAnyChar | OpAnyCharNotNL if !star => return false,
            OpWordBoundary | OpNoWordBoundary => return false,
            _ => {}
        }
        work.extend(re.sub.iter().map(|&k| (k, re.op == OpStar)));
    }
    true
}

fn class(runes: &[u32], bytes: bool) -> Hir {
    if bytes {
        return Hir::class(Class::Bytes(ClassBytes::new(
            runes.chunks_exact(2).map(|pair| ClassBytesRange::new(pair[0] as u8, pair[1].min(255) as u8)),
        )));
    }
    // Note: Go accepts escaped surrogates in a pattern, but no decoded
    // input rune is a surrogate. Clip endpoints and discard empty ranges.
    let ranges = runes.chunks_exact(2).filter_map(|pair| {
        let lo = char::from_u32(pair[0]).unwrap_or('\u{e000}');
        let hi = char::from_u32(pair[1]).unwrap_or('\u{d7ff}');
        (lo <= hi).then(|| ClassUnicodeRange::new(lo, hi))
    });
    Hir::class(Class::Unicode(ClassUnicode::new(ranges)))
}

fn literal(re: &Regexp<'_>) -> Hir {
    let mut text = String::new();
    let mut parts = Vec::new();
    for &r in &re.rune {
        let Some(c) = char::from_u32(r) else { return Hir::fail() };
        if re.flags & FOLD_CASE == 0 || simple_fold(r) == r {
            text.push(c);
            continue;
        }
        if !text.is_empty() {
            parts.push(Hir::literal(std::mem::take(&mut text).into_bytes()));
        }
        let mut orbit = Vec::new();
        append_folded_range(&mut orbit, r, r);
        parts.push(class(&orbit, false));
    }
    if parts.is_empty() {
        return Hir::literal(text.into_bytes());
    }
    if !text.is_empty() {
        parts.push(Hir::literal(text.into_bytes()));
    }
    Hir::concat(parts)
}

fn repetition(re: &Regexp<'_>, sub: Hir) -> Hir {
    let (min, max) = match re.op {
        OpStar => (0, None),
        OpPlus => (1, None),
        OpQuest => (0, Some(1)),
        OpRepeat => (re.min as u32, u32::try_from(re.max).ok()),
        _ => unreachable!(),
    };
    // Note: HIR supports counted repetitions directly. Use simplify.go's
    // simplify1 for nested unary operators instead of expanding counts.
    if matches!(sub.kind(), HirKind::Empty) {
        return sub;
    }
    let greedy = re.flags & NON_GREEDY == 0;
    if let HirKind::Repetition(inner) = sub.kind() {
        // The operators are idempotent if the flags match.
        if min <= 1
            && (max.is_none() || max == Some(1))
            && min == inner.min
            && max == inner.max
            && greedy == inner.greedy
        {
            return sub;
        }
    }
    Hir::repetition(Repetition { min, max, greedy, sub: Box::new(sub) })
}

pub(crate) fn translate(pattern: &str) -> Result<(Hir, bool)> {
    let p = parse(pattern)?;
    let bytes = byte_mode(&p);
    let mut work = vec![(p.stack[0], false)];
    let mut done = Vec::new();
    while let Some((id, visited)) = work.pop() {
        let re = &p.pool[id];
        if !visited && !re.sub.is_empty() {
            work.push((id, true));
            work.extend(re.sub.iter().rev().map(|&s| (s, false)));
            continue;
        }
        let hir = match re.op {
            OpNoMatch => Hir::fail(),
            OpEmptyMatch => Hir::empty(),
            OpLiteral => literal(re),
            OpCharClass => class(&re.rune, bytes),
            OpAnyCharNotNL => Hir::dot(if bytes { Dot::AnyByteExceptLF } else { Dot::AnyCharExceptLF }),
            OpAnyChar => Hir::dot(if bytes { Dot::AnyByte } else { Dot::AnyChar }),
            OpBeginLine => Hir::look(Look::StartLF),
            OpEndLine => Hir::look(Look::EndLF),
            OpBeginText => Hir::look(Look::Start),
            OpEndText => Hir::look(Look::End),
            OpWordBoundary => Hir::look(Look::WordAscii),
            OpNoWordBoundary => Hir::look(Look::WordAsciiNegate),
            // Note: no captures are observable through MatchString. In
            // particular, duplicate group names must not fail to compile.
            OpCapture => continue,
            OpStar | OpPlus | OpQuest | OpRepeat => repetition(re, done.pop().unwrap()),
            OpConcat => Hir::concat(done.split_off(done.len() - re.sub.len())),
            OpAlternate => Hir::alternation(done.split_off(done.len() - re.sub.len())),
            LeftParen | VerticalBar => unreachable!(),
        };
        done.push(hir);
    }
    Ok((done.pop().unwrap(), bytes))
}
