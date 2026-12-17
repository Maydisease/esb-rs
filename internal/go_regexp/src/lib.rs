// Copyright 2011 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Go's regexp.Compile and Regexp.MatchString, the subset esbuild uses.
//! Parse Go syntax and diagnostics before handing HIR to regex-automata.

mod parse;
mod perl_groups;
mod unicode_tables;

pub use parse::Error;
use regex_automata::meta::Regex;
use regex_syntax::hir::Look;
use std::sync::Arc;

/// A compiled regular expression. It is safe to use concurrently.
#[derive(Clone, Debug)]
pub struct Regexp {
    expr: Arc<str>,
    regex: Regex,
    bytes: bool,
    leftmost: bool,
}

/// Compile parses a regular expression and returns, if successful,
/// a Regexp object that can be used to match against text.
pub fn compile(pattern: &str) -> Result<Regexp, Error> {
    let (hir, bytes) = parse::translate(pattern)?;
    // Note: parse.go enforces Go's own size limits. A single Unicode
    // instruction in Go can take many byte transitions in the engine.
    let build = || {
        Regex::builder()
            .configure(Regex::config().nfa_size_limit(None).utf8_empty(!bytes))
            .build_from_hir(&hir)
            .map_err(|_| Error::new(parse::ERR_LARGE, pattern))
    };
    // Note: the Thompson compiler recurses on HIR. Go permits trees
    // of height 1000, which can exhaust a normal Rust thread's stack
    // in debug builds. Reserve extra stack only for deep expressions.
    // WebAssembly has no threads and uses the module's stack.
    #[cfg(not(target_family = "wasm"))]
    let regex = if needs_large_stack(&hir) {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(16 << 20)
                .spawn_scoped(scope, build)
                .map_err(|_| Error::new(parse::ERR_LARGE, pattern))?
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e))
        })?
    } else {
        build()?
    };
    #[cfg(target_family = "wasm")]
    let regex = build()?;
    // Note: an earliest search can stop at an empty ASCII \B inside
    // a UTF-8 rune, discard it, and miss a nonempty alternative that
    // started before it (e.g. \B|☃ on a☃b). Prefer leftmost in this case.
    let leftmost =
        hir.properties().minimum_len() == Some(0) && hir.properties().look_set().contains(Look::WordAsciiNegate);
    Ok(Regexp { expr: Arc::from(pattern), regex, bytes, leftmost })
}

#[cfg(not(target_family = "wasm"))]
fn needs_large_stack(hir: &regex_syntax::hir::Hir) -> bool {
    let mut work = vec![(hir, 1)];
    while let Some((expr, depth)) = work.pop() {
        if depth > 128 {
            return true;
        }
        work.extend(expr.kind().subs().iter().map(|sub| (sub, depth + 1)));
    }
    false
}

impl Regexp {
    /// String returns the source text used to compile the regular expression.
    pub fn string(&self) -> &str {
        &self.expr
    }

    /// MatchString reports whether the byte string contains any match.
    #[inline]
    pub fn match_string(&self, text: &[u8]) -> bool {
        if self.bytes || std::str::from_utf8(text).is_ok() {
            self.search(text)
        } else {
            self.match_invalid(text)
        }
    }

    #[inline]
    fn search(&self, text: &[u8]) -> bool {
        if self.leftmost {
            self.regex.find(text).is_some()
        } else {
            self.regex.is_match(text)
        }
    }

    #[cold]
    fn match_invalid(&self, text: &[u8]) -> bool {
        // Note: same rule as go_std::utf8::to_string_like_go. Each bad
        // byte, including each byte of a truncated sequence, is one rune.
        let mut s = String::with_capacity(text.len());
        for chunk in text.utf8_chunks() {
            s.push_str(chunk.valid());
            for _ in chunk.invalid() {
                s.push(char::REPLACEMENT_CHARACTER);
            }
        }
        self.search(s.as_bytes())
    }
}
