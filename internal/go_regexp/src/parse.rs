// Copyright 2011 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

use super::unicode_tables;
use std::fmt;
use Op::*;

/// An error describes a failure to parse a regular expression
/// and gives the offending expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    code: &'static str,
    expr: String,
}

impl Error {
    pub(super) fn new(code: &'static str, expr: &str) -> Self {
        Self { code, expr: expr.into() }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "error parsing regexp: {}: `{}`", self.code, self.expr)
    }
}

impl std::error::Error for Error {}

type Result<T> = std::result::Result<T, Error>;

// Note: compile takes &str, so checkUTF8, ErrInvalidUTF8 and invalid
// pattern bytes in nextRune are unreachable. Haystacks can be arbitrary bytes.
const ERR_INVALID_CHAR_RANGE: &str = "invalid character class range";
const ERR_INVALID_ESCAPE: &str = "invalid escape sequence";
const ERR_INVALID_NAMED_CAPTURE: &str = "invalid named capture";
const ERR_INVALID_PERL_OP: &str = "invalid or unsupported Perl syntax";
const ERR_INVALID_REPEAT_OP: &str = "invalid nested repetition operator";
const ERR_INVALID_REPEAT_SIZE: &str = "invalid repeat count";
const ERR_MISSING_BRACKET: &str = "missing closing ]";
const ERR_MISSING_PAREN: &str = "missing closing )";
const ERR_MISSING_REPEAT_ARGUMENT: &str = "missing argument to repetition operator";
const ERR_TRAILING_BACKSLASH: &str = "trailing backslash at end of expression";
const ERR_UNEXPECTED_PAREN: &str = "unexpected )";
const ERR_NESTING_DEPTH: &str = "expression nests too deeply";
pub(super) const ERR_LARGE: &str = "expression too large";

// Note: regexp.Compile always sets ClassNL, PerlX and UnicodeGroups.
// Only the flags that may vary during parsing need to be tracked.
type Flags = u16;
const FOLD_CASE: Flags = 1 << 0; // case-insensitive match
const DOT_NL: Flags = 1 << 3; // allow . to match newline
const ONE_LINE: Flags = 1 << 4; // ^ and $ only match at beginning and end of text
const NON_GREEDY: Flags = 1 << 5; // make repetition operators default to non-greedy
const WAS_DOLLAR: Flags = 1 << 8; // OpEndText was $, not \z

// Operators are listed in precedence order, tightest binding to weakest.
// Character class operators are listed simplest to most complex
// (OpLiteral, OpCharClass, OpAnyCharNotNL, OpAnyChar).

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[allow(clippy::enum_variant_names)] // Keep the Go names for comparison with parse.go.
enum Op {
    OpNoMatch,        // matches no strings
    OpEmptyMatch,     // matches empty string
    OpLiteral,        // matches Runes sequence
    OpCharClass,      // matches Runes interpreted as range pair list
    OpAnyCharNotNL,   // matches any character except newline
    OpAnyChar,        // matches any character
    OpBeginLine,      // matches empty string at beginning of line
    OpEndLine,        // matches empty string at end of line
    OpBeginText,      // matches empty string at beginning of text
    OpEndText,        // matches empty string at end of text
    OpWordBoundary,   // matches word boundary `\b`
    OpNoWordBoundary, // matches word non-boundary `\B`
    OpCapture,        // capturing subexpression with index Cap, optional name Name
    OpStar,           // matches Sub[0] zero or more times
    OpPlus,           // matches Sub[0] one or more times
    OpQuest,          // matches Sub[0] zero or one times
    OpRepeat,         // matches Sub[0] at least Min times, at most Max (Max == -1 is no limit)
    OpConcat,         // matches concatenation of Subs
    OpAlternate,      // matches alternation of Subs
    // Pseudo-ops for parsing stack.
    LeftParen,
    VerticalBar,
}

// Note: indices into a flat pool take the place of Go pointers. Reusing
// slots also preserves the numRegexp threshold for starting size checks.
type Id = usize;

struct Regexp<'a> {
    op: Op,
    flags: Flags,
    sub: Vec<Id>,   // subexpressions, if any
    rune: Vec<u32>, // matched runes, for OpLiteral, OpCharClass (including surrogates)
    min: i32,
    max: i32,
    cap: usize,
    name: &'a str,
    height: usize,
    size: i64,
}

impl Regexp<'_> {
    fn new(op: Op) -> Self {
        Self { op, flags: 0, sub: Vec::new(), rune: Vec::new(), min: 0, max: 0, cap: 0, name: "", height: 0, size: 0 }
    }
}

// maxHeight is the maximum height of a regexp parse tree.
// It is somewhat arbitrarily chosen, but the idea is to be large enough
// that no one will actually hit in real use but at the same time small enough
// that recursion on the Regexp tree will not hit the 1GB Go stack limit.
// The maximum amount of stack for a single recursive frame is probably
// closer to 1kB, so this could potentially be raised, but it seems unlikely
// that people have regexps nested even this deeply.
// We ran a test on Google's C++ code base and turned up only
// a single use case with depth > 100; it had depth 128.
// Using depth 1000 should be plenty of margin.
// As an optimization, we don't even bother calculating heights
// until we've allocated at least maxHeight Regexp structures.
const MAX_HEIGHT: usize = 1000;

// maxSize is the maximum size of a compiled regexp in Insts.
// It too is somewhat arbitrarily chosen, but the idea is to be large enough
// to allow significant regexps while at the same time small enough that
// the compiled form will not take up too much memory.
// 128 MB is enough for a 3.3 million Inst structures, which roughly
// corresponds to a 3.3 MB regexp.
const MAX_SIZE: i64 = (128 << 20) / (5 * 8);

// maxRunes is the maximum number of runes allowed in a regexp tree
// counting the runes in all the nodes.
// Ignoring character classes p.numRunes is always less than the length of the regexp.
// Character classes can make it much larger: each \pL adds 1292 runes.
// 128 MB is enough for 32M runes, which is over 26k \pL instances.
// Note that repetitions do not make copies of the rune slices,
// so \pL{1000} is only one rune slice, not 1000.
// We could keep a cache of character classes we've seen,
// so that all the \pL we see use the same rune list,
// but that doesn't remove the problem entirely:
// consider something like [\pL01234][\pL01235][\pL01236]...[\pL^&*()].
// And because the Rune slice is exposed directly in the Regexp,
// there is not an opportunity to change the representation to allow
// partial sharing between different character classes.
// So the limit is the best we can do.
const MAX_RUNES: usize = (128 << 20) / 4;

struct Parser<'a> {
    flags: Flags,   // parse mode flags
    stack: Vec<Id>, // stack of parsed expressions
    pool: Vec<Regexp<'a>>,
    free: Vec<Id>,
    num_cap: usize,
    whole_regexp: &'a str,
    tmp_class: Vec<u32>,
    num_runes: usize,
    repeats: i64, // product of all repetitions seen
    height: bool,
    size: bool,
}

impl<'a> Parser<'a> {
    fn new(whole_regexp: &'a str) -> Self {
        Self {
            flags: ONE_LINE,
            stack: Vec::new(),
            pool: Vec::new(),
            free: Vec::new(),
            num_cap: 0,
            whole_regexp,
            tmp_class: Vec::new(),
            num_runes: 0,
            repeats: 1,
            height: false,
            size: false,
        }
    }

    fn new_regexp(&mut self, op: Op) -> Id {
        if let Some(i) = self.free.pop() {
            let re = &mut self.pool[i];
            // Note: keep short buffers instead of Go's inline Sub0 and Rune0.
            let (mut sub, mut rune) = (std::mem::take(&mut re.sub), std::mem::take(&mut re.rune));
            sub.clear();
            rune.clear();
            *re = Regexp { sub, rune, size: re.size, ..Regexp::new(op) };
            i
        } else {
            self.pool.push(Regexp::new(op));
            self.pool.len() - 1
        }
    }

    fn reuse(&mut self, re: Id) {
        self.pool[re].height = 0;
        self.free.push(re);
    }

    fn check_limits(&mut self, re: Id) -> Result<()> {
        if self.num_runes > MAX_RUNES {
            return Err(Error::new(ERR_LARGE, self.whole_regexp));
        }
        self.check_size(re)?;
        self.check_height(re)
    }

    fn check_size(&mut self, re: Id) -> Result<()> {
        if !self.size {
            // We haven't started tracking size yet.
            // Maintain the product of all the repeats we've seen
            // and don't track if the total number of regexp nodes
            // we've seen times the repeat product is in budget.
            let node = &self.pool[re];
            if node.op == OpRepeat {
                let n = if node.max == -1 { node.min } else { node.max }.max(1);
                self.repeats = (self.repeats * i64::from(n)).min(MAX_SIZE);
            }
            if (self.pool.len() as i64) < MAX_SIZE / self.repeats {
                return Ok(());
            }
            // Belatedly populate the cache with info about everything
            // we've constructed so far.
            self.size = true;
            for i in 0..self.stack.len() {
                self.check_size(self.stack[i])?;
            }
        }
        self.calculate(re, false);
        if self.pool[re].size > MAX_SIZE {
            return Err(Error::new(ERR_LARGE, self.whole_regexp));
        }
        Ok(())
    }

    fn calc_size(&self, re: Id) -> i64 {
        let r = &self.pool[re];
        let sub = || self.pool[r.sub[0]].size;
        let size = match r.op {
            OpLiteral => r.rune.len() as i64,
            OpCapture | OpStar => 2 + sub(), // star can be 1+ or 2+; assume 2 pessimistically
            OpPlus | OpQuest => 1 + sub(),
            OpConcat | OpAlternate => {
                let size = r.sub.iter().map(|&i| self.pool[i].size).sum::<i64>();
                if r.op == OpAlternate {
                    size + r.sub.len().saturating_sub(1) as i64
                } else {
                    size
                }
            }
            OpRepeat if r.max == -1 && r.min == 0 => 2 + sub(), // x*
            OpRepeat if r.max == -1 => 1 + i64::from(r.min) * sub(), // xxx+
            // x{2,5} = xx(x(x(x)?)?)?
            OpRepeat => i64::from(r.max) * sub() + i64::from(r.max - r.min),
            _ => 1,
        };
        size.max(1)
    }

    fn check_height(&mut self, re: Id) -> Result<()> {
        if self.pool.len() < MAX_HEIGHT {
            return Ok(());
        }
        if !self.height {
            self.height = true;
            for i in 0..self.stack.len() {
                self.check_height(self.stack[i])?;
            }
        }
        self.calculate(re, true);
        if self.pool[re].height > MAX_HEIGHT {
            return Err(Error::new(ERR_NESTING_DEPTH, self.whole_regexp));
        }
        Ok(())
    }

    // Note: calcHeight and calcSize share a postorder walk. Force the
    // root, use cached values for children. Go has a growable call stack.
    fn calculate(&mut self, re: Id, height: bool) {
        let mut work = vec![(re, false)];
        while let Some((i, done)) = work.pop() {
            let node = &self.pool[i];
            if !done && !node.sub.is_empty() {
                work.push((i, true));
                for &k in &node.sub {
                    let missing = if height { self.pool[k].height == 0 } else { self.pool[k].size == 0 };
                    if missing {
                        work.push((k, false));
                    }
                }
            } else if height {
                self.pool[i].height = 1 + node.sub.iter().map(|&k| self.pool[k].height).max().unwrap_or(0);
            } else {
                self.pool[i].size = self.calc_size(i);
            }
        }
    }
}

// Parse stack manipulation.
impl<'a> Parser<'a> {
    // push pushes the regexp re onto the parse stack.
    fn push(&mut self, re: Id) -> Result<()> {
        let node = &self.pool[re];
        self.num_runes += node.rune.len();
        let mut flags = None;
        if node.op == OpCharClass {
            let pair = |a, b| simple_fold(a) == b && simple_fold(b) == a;
            flags = match *node.rune {
                // Single rune.
                [a, b] if a == b => Some(self.flags & !FOLD_CASE),
                // Case-insensitive rune like [Aa] or [Δδ].
                [a, b, c, d] if a == b && c == d && pair(a, c) => Some(self.flags | FOLD_CASE),
                [a, b] if a + 1 == b && pair(a, b) => Some(self.flags | FOLD_CASE),
                _ => None,
            };
        }
        if let Some(flags) = flags {
            if self.maybe_concat(Some((node.rune[0], flags))) {
                return Ok(());
            }
            // Rewrite as (possibly case-insensitive) literal.
            let node = &mut self.pool[re];
            node.op = OpLiteral;
            node.rune.truncate(1);
            node.flags = flags;
        } else {
            // Incremental concatenation.
            self.maybe_concat(None);
        }
        self.stack.push(re);
        self.check_limits(re)
    }

    // maybeConcat implements incremental concatenation
    // of literal runes into string nodes. The parser calls this
    // before each push, so only the top fragment of the stack
    // might need processing. Since this is called before a push,
    // the topmost literal is no longer subject to operators like *
    // (Otherwise ab* would turn into (ab)*.)
    // If r >= 0 and there's a node left over, maybeConcat uses it
    // to push r with the given flags.
    // maybeConcat reports whether r was pushed.
    fn maybe_concat(&mut self, next: Option<(u32, Flags)>) -> bool {
        let [.., re2, re1] = *self.stack else { return false };
        let (a, b) = (&self.pool[re1], &self.pool[re2]);
        if a.op != OpLiteral || b.op != OpLiteral || a.flags & FOLD_CASE != b.flags & FOLD_CASE {
            return false;
        }
        // Push re1 into re2.
        let mut runes = std::mem::take(&mut self.pool[re1].rune);
        self.pool[re2].rune.append(&mut runes);
        self.pool[re1].rune = runes;
        // Reuse re1 if possible.
        if let Some((r, flags)) = next {
            self.pool[re1].rune.push(r);
            self.pool[re1].flags = flags;
            return true;
        }
        self.stack.pop();
        self.reuse(re1);
        false // did not push r
    }

    // literal pushes a literal regexp for the rune r on the stack.
    fn literal(&mut self, mut r: u32) -> Result<()> {
        let re = self.new_regexp(OpLiteral);
        self.pool[re].flags = self.flags;
        if self.flags & FOLD_CASE != 0 {
            r = min_fold_rune(r);
        }
        self.pool[re].rune.push(r);
        self.push(re)
    }

    // op pushes a regexp with the given op onto the stack
    // and returns that regexp.
    fn op(&mut self, op: Op) -> Result<Id> {
        let re = self.new_regexp(op);
        self.pool[re].flags = self.flags;
        self.push(re)?;
        Ok(re)
    }

    // repeat replaces the top stack element with itself repeated according to op, min, max.
    // before is the regexp suffix starting at the repetition operator.
    // after is the regexp suffix following after the repetition operator.
    // repeat returns an updated 'after' and an error, if any.
    fn repeat(
        &mut self,
        op: Op,
        min: i32,
        max: i32,
        before: &'a str,
        mut after: &'a str,
        last_repeat: &'a str,
    ) -> Result<&'a str> {
        let mut flags = self.flags;
        if let Some(t) = after.strip_prefix('?') {
            after = t;
            flags ^= NON_GREEDY;
        }
        if !last_repeat.is_empty() {
            // In Perl it is not allowed to stack repetition operators:
            // a** is a syntax error, not a doubled star, and a++ means
            // something else entirely, which we don't support!
            return Err(Error::new(ERR_INVALID_REPEAT_OP, consumed(last_repeat, after)));
        }
        let Some(&sub) = self.stack.last().filter(|&&k| self.pool[k].op < LeftParen) else {
            return Err(Error::new(ERR_MISSING_REPEAT_ARGUMENT, consumed(before, after)));
        };
        let re = self.new_regexp(op);
        let node = &mut self.pool[re];
        node.min = min;
        node.max = max;
        node.flags = flags;
        node.sub.push(sub);
        *self.stack.last_mut().unwrap() = re;
        self.check_limits(re)?;
        if op == OpRepeat && (min >= 2 || max >= 2) && !self.repeat_is_valid(re, 1000) {
            return Err(Error::new(ERR_INVALID_REPEAT_SIZE, consumed(before, after)));
        }
        Ok(after)
    }

    // repeatIsValid reports whether the repetition re is valid.
    // Valid means that the combination of the top-level repetition
    // and any inner repetitions does not exceed n copies of the
    // innermost thing.
    // This function rewalks the regexp tree and is called for every repetition,
    // so we have to worry about inducing quadratic behavior in the parser.
    // We avoid this by only calling repeatIsValid when min or max >= 2.
    // In that case the depth of any >= 2 nesting can only get to 9 without
    // triggering a parse error, so each subtree can only be rewalked 9 times.
    fn repeat_is_valid(&self, re: Id, n: i32) -> bool {
        // Note: use a work list instead of recursion on the caller's stack.
        let mut work = vec![(re, n)];
        while let Some((id, mut n)) = work.pop() {
            let re = &self.pool[id];
            if re.op == OpRepeat {
                let mut m = re.max;
                if m == 0 {
                    continue;
                }
                if m < 0 {
                    m = re.min;
                }
                if m > n {
                    return false;
                }
                if m > 0 {
                    n /= m;
                }
            }
            work.extend(re.sub.iter().map(|&i| (i, n)));
        }
        true
    }
}

// minFoldRune returns the minimum rune fold-equivalent to r.
fn min_fold_rune(mut r: u32) -> u32 {
    if !(MIN_FOLD..=MAX_FOLD).contains(&r) {
        return r;
    }
    let mut m = r;
    let r0 = r;
    r = simple_fold(r);
    while r != r0 {
        m = m.min(r);
        r = simple_fold(r);
    }
    m
}

fn consumed<'a>(s: &'a str, rest: &str) -> &'a str {
    &s[..s.len() - rest.len()]
}

impl Parser<'_> {
    // concat replaces the top of the stack (above the topmost '|' or '(') with its concatenation.
    fn concat(&mut self) -> Result<()> {
        self.maybe_concat(None);
        // Scan down to find pseudo-operator | or (.
        let i = self.stack.iter().rposition(|&i| self.pool[i].op >= LeftParen).map_or(0, |i| i + 1);
        let subs = self.stack.split_off(i);
        // Empty concatenation is special case.
        let re = if subs.is_empty() { self.new_regexp(OpEmptyMatch) } else { self.collapse(subs, OpConcat)? };
        self.push(re)
    }

    // alternate replaces the top of the stack (above the topmost '(') with its alternation.
    fn alternate(&mut self) -> Result<()> {
        // Scan down to find pseudo-operator (. There are no | above (.
        let i = self.stack.iter().rposition(|&i| self.pool[i].op >= LeftParen).map_or(0, |i| i + 1);
        let subs = self.stack.split_off(i);
        // Make sure top class is clean. All the others already are (see swapVerticalBar).
        if let Some(&id) = subs.last() {
            clean_alt(&mut self.pool[id]);
        }
        // Empty alternate is special case (shouldn't happen but easy to handle).
        let re = if subs.is_empty() { self.new_regexp(OpNoMatch) } else { self.collapse(subs, OpAlternate)? };
        self.push(re)
    }
}

// cleanAlt cleans re for eventual inclusion in an alternation.
fn clean_alt(re: &mut Regexp<'_>) {
    if re.op == OpCharClass {
        clean_class(&mut re.rune);
        match *re.rune {
            [0, MAX_RUNE] => re.op = OpAnyChar,
            [0, 9, 11, MAX_RUNE] => re.op = OpAnyCharNotNL,
            _ => {
                if re.rune.capacity() - re.rune.len() > 100 {
                    // re.Rune will not grow any more. Reclaim storage.
                    re.rune.shrink_to_fit();
                }
                return;
            }
        }
        re.rune = Vec::new();
    }
}

impl Parser<'_> {
    // collapse returns the result of applying op to sub.
    // If sub contains op nodes, they all get hoisted up
    // so that there is never a concat of a concat or an
    // alternate of an alternate.
    fn collapse(&mut self, subs: Vec<Id>, op: Op) -> Result<Id> {
        if subs.len() == 1 {
            return Ok(subs[0]);
        }
        let re = self.flatten(subs, op);
        if op == OpAlternate {
            self.factor(re)
        } else {
            Ok(re)
        }
    }

    fn flatten(&mut self, subs: Vec<Id>, op: Op) -> Id {
        let re = self.new_regexp(op);
        let mut out = std::mem::take(&mut self.pool[re].sub);
        for sub in subs {
            if self.pool[sub].op == op {
                out.append(&mut self.pool[sub].sub);
                self.reuse(sub);
            } else {
                out.push(sub)
            }
        }
        self.pool[re].sub = out;
        re
    }

    // factor factors common prefixes from the alternation list sub.
    // It frees (passes to reuse) removed regexps.
    //
    // For example,
    //
    //	ABC|ABD|AEF|BCX|BCY
    //
    // simplifies by literal prefix extraction to
    //
    //	A(B(C|D)|EF)|BC(X|Y)
    //
    // which simplifies by character class introduction to
    //
    //	A(B[CD]|EF)|BC[XY]
    fn factor(&mut self, mut re: Id) -> Result<Id> {
        // Note: save continuations for collapse(suffixes, OpAlternate)
        // explicitly. A single alternation can have thousands of common
        // prefixes before checkHeight runs on its factored form.
        let mut parents = Vec::new();
        let mut start = 0;
        let mut round = 1;
        let mut out = Vec::new();
        loop {
            // Round 1: Factor out common literal prefixes.
            // Round 2: Factor out common simple prefixes, just the first
            // piece of each concatenation. This will be good enough a lot
            // of the time. Complex subexpressions (e.g. involving quantifiers)
            // are not safe to factor because that collapses their distinct
            // paths through the automaton, which affects correctness in some cases.
            let sub = &self.pool[re].sub;
            if start < sub.len() {
                let mut i = start + 1;
                let first = sub[start];
                let mut len = 0;
                if round == 1 {
                    let (s, flags) = self.leading_string(first);
                    len = s.len();
                    while i < sub.len() {
                        let (other, iflags) = self.leading_string(sub[i]);
                        if flags != iflags {
                            break;
                        }
                        let same = s[..len].iter().zip(other).take_while(|(a, b)| a == b).count();
                        if same == 0 {
                            break;
                        }
                        len = same;
                        i += 1;
                    }
                } else if let Some(head) = self.leading_regexp(first) {
                    let h = &self.pool[head];
                    // first must be a character class OR a fixed repeat of a character class.
                    if is_char_class(h) || (h.op == OpRepeat && h.min == h.max && is_char_class(&self.pool[h.sub[0]])) {
                        while i < sub.len() && self.leading_regexp(sub[i]).is_some_and(|b| self.equal(head, b)) {
                            i += 1;
                        }
                    }
                }
                if i == start + 1 {
                    // Just one: don't bother factoring.
                    out.push(first);
                    start = i;
                    continue;
                }
                // Construct factored form: prefix(suffix1|suffix2|...)
                let prefix = if round == 1 {
                    let id = self.new_regexp(OpLiteral);
                    let (s, flags) = self.leading_string(first);
                    self.pool[id].rune = s[..len].to_vec();
                    self.pool[id].flags = flags;
                    id
                } else {
                    self.leading_regexp(first).unwrap()
                };
                let mut suffixes = Vec::with_capacity(i - start);
                for j in start..i {
                    let child = self.pool[re].sub[j];
                    let suffix = if round == 1 {
                        self.remove_leading_string(child, len)
                    } else {
                        self.remove_leading_regexp(child, j != start)
                    };
                    self.check_limits(suffix)?;
                    suffixes.push(suffix);
                }
                parents.push((re, i, round, out, prefix));
                re = self.flatten(suffixes, OpAlternate);
                start = 0;
                round = 1;
                out = Vec::new();
                continue;
            }
            if round == 1 {
                self.pool[re].sub = std::mem::take(&mut out);
                round = 2;
                start = 0;
                continue;
            }
            // Round 3: Collapse runs of single literals into character classes.
            let mut sub = std::mem::take(&mut out);
            start = 0;
            while start < sub.len() {
                let mut i = start;
                while i < sub.len() && is_char_class(&self.pool[sub[i]]) {
                    i += 1;
                }
                if i > start + 1 {
                    // Make new char class. Start with most complex regexp in sub[start].
                    let mut max = start;
                    for j in start + 1..i {
                        let (a, b) = (&self.pool[sub[max]], &self.pool[sub[j]]);
                        if (a.op, a.rune.len()) < (b.op, b.rune.len()) {
                            max = j;
                        }
                    }
                    sub.swap(start, max);
                    for &id in &sub[start + 1..i] {
                        self.merge_char_class(sub[start], id);
                        self.reuse(id);
                    }
                    clean_alt(&mut self.pool[sub[start]]);
                }
                if i > start {
                    out.push(sub[start]);
                }
                // ... and then emit sub[i].
                if i < sub.len() {
                    out.push(sub[i]);
                }
                start = i + 1;
            }
            // Round 4: Collapse runs of empty matches into a single empty match.
            out.dedup_by(|a, b| self.pool[*a].op == OpEmptyMatch && self.pool[*b].op == OpEmptyMatch);
            if out.len() == 1 {
                self.reuse(re);
                re = out[0];
            } else {
                self.pool[re].sub = out;
            }
            let Some((parent, i, r, mut saved, prefix)) = parents.pop() else { return Ok(re) };
            let cat = self.new_regexp(OpConcat);
            self.pool[cat].sub.extend([prefix, re]);
            saved.push(cat);
            (re, start, round, out) = (parent, i, r, saved);
        }
    }

    // Equal reports whether x and y have identical structure.
    // Note: factor only asks this for classes and fixed repeats of classes.
    fn equal(&self, x: Id, y: Id) -> bool {
        let (x, y) = (&self.pool[x], &self.pool[y]);
        x.op == y.op
            && match x.op {
                OpLiteral | OpCharClass => x.flags & FOLD_CASE == y.flags & FOLD_CASE && x.rune == y.rune,
                OpRepeat => {
                    x.flags & NON_GREEDY == y.flags & NON_GREEDY
                        && x.min == y.min
                        && x.max == y.max
                        && self.equal(x.sub[0], y.sub[0])
                }
                OpAnyChar | OpAnyCharNotNL => true,
                _ => false,
            }
    }

    // leadingString returns the leading literal string that re begins with.
    // The string refers to storage in re or its children.
    fn leading_string(&self, re: Id) -> (&[u32], Flags) {
        let mut r = &self.pool[re];
        if r.op == OpConcat && !r.sub.is_empty() {
            r = &self.pool[r.sub[0]];
        }
        if r.op != OpLiteral {
            return (&[], 0);
        }
        (&r.rune, r.flags & FOLD_CASE)
    }

    // removeLeadingString removes the first n leading runes
    // from the beginning of re. It returns the replacement for re.
    fn remove_leading_string(&mut self, re: Id, n: usize) -> Id {
        let r = &mut self.pool[re];
        if r.op == OpConcat && !r.sub.is_empty() {
            // Removing a leading string in a concatenation might simplify it.
            let first = r.sub[0];
            let sub = self.remove_leading_string(first, n);
            self.pool[re].sub[0] = sub;
            if self.pool[sub].op == OpEmptyMatch {
                return self.remove_leading_regexp(re, true);
            }
        } else if r.op == OpLiteral {
            r.rune.drain(..n);
            if r.rune.is_empty() {
                r.op = OpEmptyMatch;
            }
        }
        re
    }

    // leadingRegexp returns the leading regexp that re begins with.
    // The regexp refers to storage in re or its children.
    fn leading_regexp(&self, mut re: Id) -> Option<Id> {
        let r = &self.pool[re];
        if r.op == OpConcat && !r.sub.is_empty() {
            re = r.sub[0];
        }
        (self.pool[re].op != OpEmptyMatch).then_some(re)
    }

    // removeLeadingRegexp removes the leading regexp in re.
    // It returns the replacement for re.
    // If reuse is true, it passes the removed regexp (if no longer needed) to p.reuse.
    fn remove_leading_regexp(&mut self, re: Id, reuse: bool) -> Id {
        if self.pool[re].op == OpConcat && !self.pool[re].sub.is_empty() {
            let first = self.pool[re].sub.remove(0);
            if reuse {
                self.reuse(first);
            }
            match self.pool[re].sub.len() {
                0 => self.pool[re].op = OpEmptyMatch,
                1 => {
                    let child = self.pool[re].sub[0];
                    self.reuse(re);
                    return child;
                }
                _ => {}
            }
            return re;
        }
        if reuse {
            self.reuse(re);
        }
        self.new_regexp(OpEmptyMatch)
    }
}

// Parsing.

// Parse parses a regular expression string s, controlled by the specified
// flags, and returns a regular expression parse tree.
// Note: regexp.Compile uses Perl, never Literal or POSIX. The two panic
// values (ErrLarge and ErrNestingDepth) propagate as ordinary errors.
fn parse(s: &str) -> Result<Parser<'_>> {
    let mut p = Parser::new(s);
    let mut last_repeat = "";
    let mut t = s;
    while !t.is_empty() {
        let mut repeat = "";
        match t.as_bytes()[0] {
            b'(' if t.starts_with("(?") => {
                // Flag changes and non-capturing groups.
                t = p.parse_perl_flags(t)?;
            }
            b'(' => {
                p.num_cap += 1;
                let id = p.op(LeftParen)?;
                p.pool[id].cap = p.num_cap;
                t = &t[1..];
            }
            b'|' => {
                p.parse_vertical_bar()?;
                t = &t[1..];
            }
            b')' => {
                p.parse_right_paren()?;
                t = &t[1..];
            }
            b'^' => {
                p.op(if p.flags & ONE_LINE != 0 { OpBeginText } else { OpBeginLine })?;
                t = &t[1..];
            }
            b'$' => {
                if p.flags & ONE_LINE != 0 {
                    let re = p.op(OpEndText)?;
                    p.pool[re].flags |= WAS_DOLLAR;
                } else {
                    p.op(OpEndLine)?;
                }
                t = &t[1..];
            }
            b'.' => {
                p.op(if p.flags & DOT_NL != 0 { OpAnyChar } else { OpAnyCharNotNL })?;
                t = &t[1..];
            }
            b'[' => t = p.parse_class(t)?,
            b'*' | b'+' | b'?' => {
                let op = match t.as_bytes()[0] {
                    b'*' => OpStar,
                    b'+' => OpPlus,
                    _ => OpQuest,
                };
                repeat = t;
                t = p.repeat(op, 0, 0, t, &t[1..], last_repeat)?;
            }
            b'{' => {
                if let Some((min, max, after)) = parse_repeat(t) {
                    if !(0..=1000).contains(&min) || max > 1000 || max >= 0 && min > max {
                        // Numbers were too big, or max is present and min > max.
                        return Err(Error::new(ERR_INVALID_REPEAT_SIZE, consumed(t, after)));
                    }
                    repeat = t;
                    t = p.repeat(OpRepeat, min, max, t, after, last_repeat)?;
                } else {
                    // If the repeat cannot be parsed, { is a literal.
                    p.literal('{' as u32)?;
                    t = &t[1..];
                }
            }
            b'\\' => match t.as_bytes().get(1) {
                Some(c @ (b'A' | b'b' | b'B' | b'z')) => {
                    p.op(match c {
                        b'A' => OpBeginText,
                        b'b' => OpWordBoundary,
                        b'B' => OpNoWordBoundary,
                        _ => OpEndText,
                    })?;
                    t = &t[2..];
                }
                Some(b'C') => return Err(Error::new(ERR_INVALID_ESCAPE, &t[..2])), // any byte; not supported
                Some(b'Q') => {
                    // \Q ... \E: the ... is always literals
                    let (mut lit, rest) = t[2..].split_once(r"\E").unwrap_or((&t[2..], ""));
                    while !lit.is_empty() {
                        let c;
                        (c, lit) = next_rune(lit);
                        p.literal(c as u32)?;
                    }
                    t = rest;
                }
                _ => {
                    let re = p.new_regexp(OpCharClass);
                    p.pool[re].flags = p.flags;
                    let mut runes = std::mem::take(&mut p.pool[re].rune);
                    // Look for Unicode character group like \p{Han} or Perl character class escape.
                    if let Some(rest) =
                        p.parse_unicode_class(t, &mut runes)?.or_else(|| p.parse_perl_class_escape(t, &mut runes))
                    {
                        p.pool[re].rune = runes;
                        t = rest;
                        p.push(re)?;
                    } else {
                        p.reuse(re);
                        // Ordinary single-character escape.
                        let c;
                        (c, t) = parse_escape(t)?;
                        p.literal(c)?;
                    }
                }
            },
            _ => {
                let c;
                (c, t) = next_rune(t);
                p.literal(c as u32)?;
            }
        }
        last_repeat = repeat;
    }
    p.concat()?;
    if p.swap_vertical_bar() {
        p.stack.pop();
    }
    p.alternate()?;
    if p.stack.len() != 1 {
        return Err(Error::new(ERR_MISSING_PAREN, s));
    }
    Ok(p)
}

// parseRepeat parses {min} (max=min) or {min,} (max=-1) or {min,max}.
// If s is not of that form, it returns ok == false.
// If s has the right form but the values are too big, it returns min == -1, ok == true.
fn parse_repeat(s: &str) -> Option<(i32, i32, &str)> {
    let (mut min, s) = parse_int(s.strip_prefix('{')?)?;
    let (max, s) = if let Some(s) = s.strip_prefix(',') {
        if s.starts_with('}') {
            (-1, s)
        } else {
            let (max, s) = parse_int(s)?;
            // parseInt found too big a number
            if max < 0 {
                min = -1;
            }
            (max, s)
        }
    } else {
        (min, s)
    };
    Some((min, max, s.strip_prefix('}')?))
}

impl<'a> Parser<'a> {
    // parsePerlFlags parses a Perl flag setting or non-capturing group or both,
    // like (?i) or (?: or (?i:.  It removes the prefix from s and updates the parse state.
    // The caller must have ensured that s begins with "(?".
    fn parse_perl_flags(&mut self, s: &'a str) -> Result<&'a str> {
        // Check for named captures, first introduced in Python's regexp library.
        // As usual, there are three slightly different syntaxes:
        //
        //   (?P<name>expr)   the original, introduced by Python
        //   (?<name>expr)    the .NET alteration, adopted by Perl 5.10
        //   (?'name'expr)    another .NET alteration, adopted by Perl 5.10
        //
        // Perl 5.10 gave in and implemented the Python version too,
        // but they claim that the last two are the preferred forms.
        // PCRE and languages based on it (specifically, PHP and Ruby)
        // support all three as well. EcmaScript 4 uses only the Python form.
        //
        // In both the open source world (via Code Search) and the
        // Google source tree, (?P<expr>name) and (?<expr>name) are the
        // dominant forms of named captures and both are supported.

        let starts_with_p = s.len() > 4 && s.starts_with("(?P<");
        let starts_with_name = s.len() > 3 && s.starts_with("(?<");
        if starts_with_p || starts_with_name {
            let start = if starts_with_name { 3 } else { 4 };
            // Pull out name.
            let end = s.find('>').ok_or_else(|| Error::new(ERR_INVALID_NAMED_CAPTURE, s))?;
            let capture = &s[..=end];
            let name = &s[start..end];
            if !is_valid_capture_name(name) {
                return Err(Error::new(ERR_INVALID_NAMED_CAPTURE, capture));
            }
            // Like ordinary capture, but named.
            self.num_cap += 1;
            let re = self.op(LeftParen)?;
            self.pool[re].cap = self.num_cap;
            self.pool[re].name = name;
            return Ok(&s[end + 1..]);
        }

        // Non-capturing group. Might also twiddle Perl flags.
        let mut t = &s[2..];
        let mut flags = self.flags;
        let mut negative = false;
        let mut saw_flag = false;
        while !t.is_empty() {
            let c;
            (c, t) = next_rune(t);
            match c {
                'i' => flags |= FOLD_CASE,
                'm' => flags &= !ONE_LINE,
                's' => flags |= DOT_NL,
                'U' => flags |= NON_GREEDY,
                // Switch to negation.
                '-' if !negative => {
                    negative = true;
                    // Invert flags so that | above turns into &^ and vice versa.
                    // We'll invert flags again before using it below.
                    flags = !flags;
                    saw_flag = false;
                    continue;
                }
                // End of flags, starting group or not.
                ':' | ')' => {
                    if negative {
                        if !saw_flag {
                            break;
                        }
                        flags = !flags;
                    }
                    if c == ':' {
                        self.op(LeftParen)?;
                    }
                    self.flags = flags;
                    return Ok(t);
                }
                _ => break,
            }
            saw_flag = true;
        }
        Err(Error::new(ERR_INVALID_PERL_OP, consumed(s, t)))
    }
}

// isValidCaptureName reports whether name
// is a valid capture name: [A-Za-z0-9_]+.
// PCRE limits names to 32 bytes.
// Python rejects names starting with digits.
// We don't enforce either of those.
fn is_valid_capture_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b == b'_' || b.is_ascii_alphanumeric())
}

// parseInt parses a decimal integer.
fn parse_int(s: &str) -> Option<(i32, &str)> {
    let len = s.bytes().take_while(u8::is_ascii_digit).count();
    // Disallow leading zeros.
    if len == 0 || (len >= 2 && s.starts_with('0')) {
        return None;
    }
    let mut n = 0;
    for digit in s[..len].bytes() {
        // Avoid overflow.
        if n >= 100_000_000 {
            n = -1;
            break;
        }
        n = n * 10 + i32::from(digit - b'0');
    }
    Some((n, &s[len..]))
}

// Can this be represented as a character class?
// Single-rune literal string, char class, ., and .|\n.
fn is_char_class(re: &Regexp<'_>) -> bool {
    re.op == OpLiteral && re.rune.len() == 1 || matches!(re.op, OpCharClass | OpAnyCharNotNL | OpAnyChar)
}

// Does re match r?
fn match_rune(re: &Regexp<'_>, r: u32) -> bool {
    match re.op {
        OpLiteral => re.rune == [r],
        OpCharClass => re.rune.chunks_exact(2).any(|p| p[0] <= r && r <= p[1]),
        OpAnyCharNotNL => r != 10,
        OpAnyChar => true,
        _ => false,
    }
}

impl Parser<'_> {
    // parseVerticalBar handles a | in the input.
    fn parse_vertical_bar(&mut self) -> Result<()> {
        self.concat()?;
        // The concatenation we just parsed is on top of the stack.
        // If it sits above an opVerticalBar, swap it below
        // (things below an opVerticalBar become an alternation).
        // Otherwise, push a new vertical bar.
        if !self.swap_vertical_bar() {
            self.op(VerticalBar)?;
        }
        Ok(())
    }

    // mergeCharClass makes dst = dst|src.
    // The caller must ensure that dst.Op >= src.Op,
    // to reduce the amount of copying.
    fn merge_char_class(&mut self, dst: Id, src: Id) {
        let (dst, src) = if dst < src {
            let (a, b) = self.pool.split_at_mut(src);
            (&mut a[dst], &b[0])
        } else {
            let (a, b) = self.pool.split_at_mut(dst);
            (&mut b[0], &a[src])
        };
        match dst.op {
            OpAnyChar => {} // src doesn't add anything.
            OpAnyCharNotNL => {
                // src might add \n
                if match_rune(src, 10) {
                    dst.op = OpAnyChar;
                }
            }
            OpCharClass => {
                // src is simpler, so either literal or char class
                if src.op == OpLiteral {
                    append_literal(&mut dst.rune, src.rune[0], src.flags);
                } else {
                    append_class(&mut dst.rune, &src.rune);
                }
            }
            OpLiteral => {
                // both literal
                if src.rune[0] == dst.rune[0] && src.flags == dst.flags {
                    return;
                }
                dst.op = OpCharClass;
                let r = dst.rune.pop().unwrap();
                append_literal(&mut dst.rune, r, dst.flags);
                append_literal(&mut dst.rune, src.rune[0], src.flags);
            }
            _ => unreachable!(),
        }
    }

    // If the top of the stack is an element followed by an opVerticalBar
    // swapVerticalBar swaps the two and returns true. Otherwise it returns false.
    fn swap_vertical_bar(&mut self) -> bool {
        let n = self.stack.len();
        if n < 2 || self.pool[self.stack[n - 2]].op != VerticalBar {
            return false;
        }
        if n >= 3 {
            // If above and below vertical bar are literal or char class,
            // can merge into a single char class.
            let (re1, re3) = (self.stack[n - 1], self.stack[n - 3]);
            if is_char_class(&self.pool[re1]) && is_char_class(&self.pool[re3]) {
                // Make re3 the more complex of the two.
                if self.pool[re1].op > self.pool[re3].op {
                    self.stack.swap(n - 1, n - 3);
                }
                let src = self.stack.pop().unwrap();
                self.merge_char_class(self.stack[n - 3], src);
                self.reuse(src);
                return true;
            }
            // Now out of reach. Clean opportunistically.
            clean_alt(&mut self.pool[re3]);
        }
        self.stack.swap(n - 2, n - 1);
        true
    }

    // parseRightParen handles a ) in the input.
    fn parse_right_paren(&mut self) -> Result<()> {
        self.concat()?;
        if self.swap_vertical_bar() {
            self.stack.pop();
        }
        self.alternate()?;
        let re1 = self.stack.pop().unwrap();
        let Some(re2) = self.stack.pop().filter(|&i| self.pool[i].op == LeftParen) else {
            return Err(Error::new(ERR_UNEXPECTED_PAREN, self.whole_regexp));
        };
        // Restore flags at time of paren.
        self.flags = self.pool[re2].flags;
        if self.pool[re2].cap == 0 {
            // Just for grouping.
            self.push(re1)
        } else {
            self.pool[re2].op = OpCapture;
            self.pool[re2].sub.push(re1);
            self.push(re2)
        }
    }
}

// parseEscape parses an escape sequence at the beginning of s
// and returns the rune.
fn parse_escape(s: &str) -> Result<(u32, &str)> {
    if s.len() == 1 {
        return Err(Error::new(ERR_TRAILING_BACKSLASH, ""));
    }
    let (c, mut t) = next_rune(&s[1..]);
    match c {
        // Octal escapes.
        '0'..='7' => {
            // Single non-zero digit is a backreference; not supported.
            if c != '0' && !matches!(t.as_bytes().first(), Some(b'0'..=b'7')) {
                return Err(Error::new(ERR_INVALID_ESCAPE, consumed(s, t)));
            }
            // Consume up to three octal digits; already have one.
            let mut r = c as u32 - '0' as u32;
            for _ in 1..3 {
                let Some(&b @ b'0'..=b'7') = t.as_bytes().first() else { break };
                r = r * 8 + u32::from(b - b'0');
                t = &t[1..];
            }
            Ok((r, t))
        }
        // Hexadecimal escapes.
        'x' if !t.is_empty() => {
            let (x, rest) = next_rune(t);
            t = rest;
            if x == '{' {
                // Any number of digits in braces. Perl accepts any text at
                // all; it ignores all text after the first non-hex digit.
                // We require only hex digits, and at least one.
                let mut nhex = 0;
                let mut r = 0;
                while !t.is_empty() {
                    let c;
                    (c, t) = next_rune(t);
                    if c == '}' && nhex != 0 {
                        return Ok((r, t));
                    }
                    let Some(v) = c.to_digit(16) else { break };
                    r = r * 16 + v;
                    if r > MAX_RUNE {
                        break;
                    }
                    nhex += 1;
                }
            } else {
                // Easy case: two hex digits.
                let y;
                (y, t) = next_rune(t);
                if let (Some(x), Some(y)) = (x.to_digit(16), y.to_digit(16)) {
                    return Ok((x * 16 + y, t));
                }
            }
            Err(Error::new(ERR_INVALID_ESCAPE, consumed(s, t)))
        }
        // C escapes. There is no case 'b', to avoid misparsing
        // the Perl word-boundary \b as the C backspace \b
        // when in POSIX mode. In Perl, /\b/ means word-boundary
        // but /[\b]/ means backspace. We don't support that.
        // If you want a backspace, embed a literal backspace
        // character or use \x08.
        'a' => Ok((7, t)),
        'f' => Ok((12, t)),
        'n' => Ok((10, t)),
        'r' => Ok((13, t)),
        't' => Ok((9, t)),
        'v' => Ok((11, t)),
        // Escaped non-word characters are always themselves.
        // PCRE is not quite so rigorous: it accepts things like
        // \q, but we don't. We once rejected \_, but too many
        // programs and people insist on using it, so allow \_.
        _ if c.is_ascii() && !c.is_ascii_alphanumeric() => Ok((c as u32, t)),
        _ => Err(Error::new(ERR_INVALID_ESCAPE, consumed(s, t))),
    }
}

// parseClassChar parses a character class character at the beginning of s
// and returns it.
fn parse_class_char<'a>(s: &'a str, whole_class: &str) -> Result<(u32, &'a str)> {
    if s.is_empty() {
        return Err(Error::new(ERR_MISSING_BRACKET, whole_class));
    }
    // Allow regular escape sequences even though
    // many need not be escaped in this context.
    if s.starts_with('\\') {
        return parse_escape(s);
    }
    let (c, t) = next_rune(s);
    Ok((c as u32, t))
}

impl<'a> Parser<'a> {
    // parsePerlClassEscape parses a leading Perl character class escape like \d
    // from the beginning of s. If one is present, it appends the characters to r
    // and returns the new slice r and the remainder of the string.
    fn parse_perl_class_escape(&mut self, s: &'a str, r: &mut Vec<u32>) -> Option<&'a str> {
        let g = super::perl_groups::perl_group(s.get(..2)?)?;
        self.append_group(r, g);
        Some(&s[2..])
    }

    // parseNamedClass parses a leading POSIX named character class like [:alnum:]
    // from the beginning of s. If one is present, it appends the characters to r
    // and returns the new slice r and the remainder of the string.
    fn parse_named_class(&mut self, s: &'a str, r: &mut Vec<u32>) -> Result<Option<&'a str>> {
        let Some(i) = s.strip_prefix("[:").and_then(|s| s.find(":]")) else { return Ok(None) };
        let (name, rest) = s.split_at(i + 4);
        let g = super::perl_groups::posix_group(name).ok_or_else(|| Error::new(ERR_INVALID_CHAR_RANGE, name))?;
        self.append_group(r, g);
        Ok(Some(rest))
    }

    fn append_group(&mut self, r: &mut Vec<u32>, (negative, class): (bool, &[u32])) {
        let class = if self.flags & FOLD_CASE == 0 {
            class
        } else {
            self.tmp_class.clear();
            for p in class.chunks_exact(2) {
                append_folded_range(&mut self.tmp_class, p[0], p[1]);
            }
            clean_class(&mut self.tmp_class);
            &self.tmp_class
        };
        if negative {
            append_negated_class(r, class)
        } else {
            append_class(r, class)
        }
    }
}

// canonicalName returns the canonical lookup string for name.
// The canonical name has a leading uppercase letter and then lowercase letters,
// and it omits all underscores, spaces, and hyphens.
// (We could have used all lowercase, but this way most package unicode
// map keys are already canonical.)
fn canonical_name(name: &str) -> String {
    // Note: these names are only compared to ASCII table keys.
    let mut s = String::with_capacity(name.len());
    for c in name.bytes() {
        if matches!(c, b'_' | b'-' | b' ') {
            continue;
        }
        s.push(if s.is_empty() { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() } as char);
    }
    s
}

// unicodeTable returns the unicode.RangeTable identified by name
// and the table of additional fold-equivalent code points.
// If sign < 0, the result should be inverted.
fn unicode_table(name: &str) -> Option<(&'static [u32], &'static [u32], bool)> {
    match canonical_name(name).as_str() {
        // Special cases: Any, Assigned, and ASCII.
        "Any" => Some((&[0, MAX_RUNE], &[0, MAX_RUNE], false)),
        "Assigned" => {
            let (cn, _) = unicode_tables::lookup("Cn")?;
            Some((cn, cn, true)) // invert Cn (unassigned)
        }
        // Old English long s (ſ) folds to S/s. Kelvin K folds to K/k.
        "Ascii" => Some((&[0, 127], &[0, 127, 0x17f, 0x17f, 0x212a, 0x212a], false)),
        // Note: the special LC key and category aliases are canonicalized
        // in gen_tables.go, preserving Go's literal script key lookup.
        name => unicode_tables::lookup(name).map(|(tab, fold)| (tab, fold, false)),
    }
}

impl<'a> Parser<'a> {
    // parseUnicodeClass parses a leading Unicode character class like \p{Han}
    // from the beginning of s. If one is present, it appends the characters to r
    // and returns the new slice r and the remainder of the string.
    fn parse_unicode_class(&mut self, s: &'a str, r: &mut Vec<u32>) -> Result<Option<&'a str>> {
        if !matches!(s.as_bytes(), [b'\\', b'p' | b'P', ..]) {
            return Ok(None);
        }
        // Committed to parse or return error.
        let mut negative = s.as_bytes()[1] == b'P';
        let (c, mut t) = next_rune(&s[2..]);
        let seq;
        let mut name;
        if c != '{' {
            // Single-letter name.
            seq = consumed(s, t);
            name = &seq[2..];
        } else {
            // Name is in braces.
            let end = s.find('}').ok_or_else(|| Error::new(ERR_INVALID_CHAR_RANGE, s))?;
            seq = &s[..=end];
            t = &s[end + 1..];
            name = &s[3..end];
        }
        // Group can have leading negation too. \p{^Han} == \P{Han}, \P{^Han} == \p{Han}.
        if let Some(rest) = name.strip_prefix('^') {
            negative = !negative;
            name = rest;
        }
        let (tab, fold, invert) = unicode_table(name).ok_or_else(|| Error::new(ERR_INVALID_CHAR_RANGE, seq))?;
        negative ^= invert;
        let class = if self.flags & FOLD_CASE == 0 || fold.is_empty() {
            tab
        } else {
            // Merge and clean tab and fold in a temporary buffer.
            // This is necessary for the negative case and just tidy
            // for the positive case.
            self.tmp_class.clear();
            append_class(&mut self.tmp_class, tab);
            append_class(&mut self.tmp_class, fold);
            clean_class(&mut self.tmp_class);
            &self.tmp_class
        };
        if negative {
            append_negated_class(r, class)
        } else {
            append_class(r, class)
        }
        Ok(Some(t))
    }

    // parseClass parses a character class at the beginning of s
    // and pushes it onto the parse stack.
    fn parse_class(&mut self, s: &'a str) -> Result<&'a str> {
        let mut t = &s[1..]; // chop [
        let re = self.new_regexp(OpCharClass);
        self.pool[re].flags = self.flags;
        let mut class = std::mem::take(&mut self.pool[re].rune);
        let negative = t.starts_with('^');
        if negative {
            t = &t[1..];
        }
        let mut first = true; // ] and - are okay as first char in class
        while first || !t.starts_with(']') {
            // Perl: - is okay anywhere.
            first = false;
            // Look for POSIX [:alnum:] etc.
            if let Some(rest) = self.parse_named_class(t, &mut class)? {
                t = rest;
                continue;
            }
            // Look for Unicode character group like \p{Han}.
            if let Some(rest) = self.parse_unicode_class(t, &mut class)? {
                t = rest;
                continue;
            }
            // Look for Perl character class symbols (extension).
            if let Some(rest) = self.parse_perl_class_escape(t, &mut class) {
                t = rest;
                continue;
            }
            // Single character or simple range.
            let rng = t;
            let lo;
            (lo, t) = parse_class_char(t, s)?;
            let mut hi = lo;
            // [a-] means (a|-) so check for final ].
            if t.len() >= 2 && t.starts_with('-') && t.as_bytes()[1] != b']' {
                (hi, t) = parse_class_char(&t[1..], s)?;
                if hi < lo {
                    return Err(Error::new(ERR_INVALID_CHAR_RANGE, consumed(rng, t)));
                }
            }
            if self.flags & FOLD_CASE == 0 {
                append_range(&mut class, lo, hi);
            } else {
                append_folded_range(&mut class, lo, hi);
            }
        }
        t = &t[1..]; // chop ]
        clean_class(&mut class);
        if negative {
            negate_class(&mut class);
        }
        self.pool[re].rune = class;
        self.push(re)?;
        Ok(t)
    }
}

// cleanClass sorts the ranges (pairs of elements of r),
// merges them, and eliminates duplicates.
fn clean_class(r: &mut Vec<u32>) {
    // Sort by lo increasing, hi decreasing to break ties.
    if r.len() <= 2 {
        return;
    }
    // Note: already clean for most Unicode classes. Skip the sort and
    // pair scratch space in that case.
    if r.chunks_exact(2).zip(r.chunks_exact(2).skip(1)).all(|(a, b)| a[1] + 1 < b[0]) {
        return;
    }
    let mut pairs: Vec<_> = r.chunks_exact(2).map(|p| (p[0], p[1])).collect();
    pairs.sort_by_key(|&(lo, hi)| (lo, std::cmp::Reverse(hi)));
    // Merge abutting, overlapping.
    r.clear();
    for (lo, hi) in pairs {
        if let Some(last) = r.last_mut() {
            if lo <= *last + 1 {
                *last = hi.max(*last);
                continue;
            }
        }
        r.extend([lo, hi]);
    }
}

// appendLiteral returns the result of appending the literal x to the class r.
fn append_literal(r: &mut Vec<u32>, x: u32, flags: Flags) {
    if flags & FOLD_CASE != 0 {
        append_folded_range(r, x, x)
    } else {
        append_range(r, x, x)
    }
}

// appendRange returns the result of appending the range lo-hi to the class r.
fn append_range(r: &mut Vec<u32>, lo: u32, hi: u32) {
    // Expand last range or next to last range if it overlaps or abuts.
    // Checking two ranges helps when appending case-folded
    // alphabets, so that one range can be expanding A-Z and the
    // other expanding a-z.
    for p in r.rchunks_exact_mut(2).take(2) {
        if lo <= p[1] + 1 && p[0] <= hi + 1 {
            p[0] = lo.min(p[0]);
            p[1] = hi.max(p[1]);
            return;
        }
    }
    r.extend([lo, hi]);
}

// appendFoldedRange returns the result of appending the range lo-hi
// and its case folding-equivalent runes to the class r.
fn append_folded_range(r: &mut Vec<u32>, mut lo: u32, mut hi: u32) {
    // Range is full or outside folding possibilities: folding can't add more.
    if lo <= MIN_FOLD && hi >= MAX_FOLD || hi < MIN_FOLD || lo > MAX_FOLD {
        return append_range(r, lo, hi);
    }
    if lo < MIN_FOLD {
        // [lo, minFold-1] needs no folding.
        append_range(r, lo, MIN_FOLD - 1);
        lo = MIN_FOLD;
    }
    if hi > MAX_FOLD {
        // [maxFold+1, hi] needs no folding.
        append_range(r, MAX_FOLD + 1, hi);
        hi = MAX_FOLD;
    }
    // Note: only visit non-trivial orbits instead of brute forcing every
    // rune. Depend on appendRange to coalesce ranges on the fly.
    append_range(r, lo, hi);
    let table = unicode_tables::SIMPLE_FOLD;
    let start = table.partition_point(|&(c, _)| c < lo);
    for &(c, mut f) in &table[start..] {
        if c > hi {
            break;
        }
        while f != c {
            append_range(r, f, f);
            f = simple_fold(f);
        }
    }
}

// appendClass returns the result of appending the class x to the class r.
// It assume x is clean.
fn append_class(r: &mut Vec<u32>, x: &[u32]) {
    for p in x.chunks_exact(2) {
        append_range(r, p[0], p[1]);
    }
}

// appendNegatedClass returns the result of appending the negation of the class x to the class r.
// It assumes x is clean.
fn append_negated_class(r: &mut Vec<u32>, x: &[u32]) {
    let mut next_lo = 0;
    for p in x.chunks_exact(2) {
        if next_lo < p[0] {
            append_range(r, next_lo, p[0] - 1);
        }
        next_lo = p[1] + 1;
    }
    if next_lo <= MAX_RUNE {
        append_range(r, next_lo, MAX_RUNE);
    }
}

// negateClass overwrites r and returns r's negation.
// It assumes the class r is already clean.
fn negate_class(r: &mut Vec<u32>) {
    let mut next_lo = 0; // lo end of next class to add
    let mut w = 0; // write index
    for i in (0..r.len()).step_by(2) {
        let (lo, hi) = (r[i], r[i + 1]);
        if next_lo < lo {
            r[w] = next_lo;
            r[w + 1] = lo - 1;
            w += 2;
        }
        next_lo = hi + 1;
    }
    r.truncate(w);
    if next_lo <= MAX_RUNE {
        // It's possible for the negation to have one more
        // range - this one - than the original class, so use append.
        r.extend([next_lo, MAX_RUNE]);
    }
}

// Minimum and maximum runes involved in folding. Checked during test.
const MIN_FOLD: u32 = 0x0041;
const MAX_FOLD: u32 = 0x1e943;
const MAX_RUNE: u32 = 0x10ffff;

fn simple_fold(r: u32) -> u32 {
    let table = unicode_tables::SIMPLE_FOLD;
    match table.binary_search_by_key(&r, |entry| entry.0) {
        Ok(i) => table[i].1,
        Err(_) => r,
    }
}

fn next_rune(s: &str) -> (char, &str) {
    // Note: the pattern is already UTF-8. DecodeRuneInString("") has width zero.
    let mut iter = s.chars();
    (iter.next().unwrap_or(char::REPLACEMENT_CHARACTER), iter.as_str())
}

#[path = "translate.rs"]
mod translate;
pub(super) use translate::translate;
#[cfg(test)]
#[path = "parse_test.rs"]
mod tests;
