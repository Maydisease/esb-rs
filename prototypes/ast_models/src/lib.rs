//! Experiment: how should AST memory be managed in the Rust port?
//!
//! esbuild's Go AST is a graph of garbage collected pointers. The parser
//! mutates nodes in place, and the linker later makes new nodes that point at
//! existing subtrees. This measures three ways of representing that in Rust
//! against the Go version doing the same work ("tools/bench/ast_models"):
//!
//! - "box": every node is its own heap allocation that its parent owns
//! - "arena unique": nodes are in an arena, each has one owner ("&mut")
//! - "arena shared": nodes are in an arena and are freely shared ("&" with
//!   interior mutability), which is the closest thing to Go's pointers
//! - "port": what the port uses, which is one owner per node through the
//!   "arena" crate. That crate decides if nodes are on the heap (like "box")
//!   or in the arena (like "arena unique"), and this measures both.
//!
//! The workload is a structure-only parser on top of the real lexer. It only
//! understands nesting, unary and binary operators, and calls, which is
//! enough to build a tree with about as many nodes as a real AST would have.
//! Then it does what the parser's second pass does (rewrites the tree in
//! place) and what the linker does (wraps every statement in a new node).
//!
//! Usage: tools/run_ast_models.sh bench/data/typescript.js
//!
//! This is also built as a WebAssembly module (without a WASI runtime, so
//! the host passes the source text in and provides the clock). See
//! "tools/bench/ast_models/run_wasm.mjs".

#![allow(dead_code)] // Some fields only exist to give nodes a realistic size

use std::fmt::Write;
use std::time::Duration;

use config::TSOptions;
use js_lexer::*;
use logger::{Loc, Source};

mod arena_shared;
mod arena_unique;
mod boxed;
mod via_arena;

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Ref {
    pub source_index: u32,
    pub inner_index: u32,
}

/// How a model creates nodes. The parser below is generic over this, so
/// every model runs exactly the same parsing code.
pub trait Model {
    type Expr;
    fn identifier(&mut self, loc: Loc, r: Ref) -> Self::Expr;
    fn number(&mut self, loc: Loc, value: f64) -> Self::Expr;
    fn string(&mut self, loc: Loc, value: &[u16]) -> Self::Expr;
    fn unary(&mut self, loc: Loc, op: T, value: Self::Expr) -> Self::Expr;
    fn binary(&mut self, loc: Loc, op: T, left: Self::Expr, right: Self::Expr) -> Self::Expr;
    fn list(&mut self, loc: Loc, items: Vec<Self::Expr>, close_loc: Loc) -> Self::Expr;
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stats {
    pub nodes: usize,
    pub checksum: u64,
}

impl Stats {
    #[inline]
    pub fn add(&mut self, value: u64) {
        self.checksum = self.checksum.wrapping_mul(31).wrapping_add(value);
    }
}

struct Parser<'s, M: Model> {
    lexer: Lexer<'s>,
    model: M,
    ident_count: u32,
}

fn is_closer(t: T) -> bool {
    matches!(t, TCloseParen | TCloseBracket | TCloseBrace | TEndOfFile)
}

fn is_binary(t: T) -> bool {
    if t < TAmpersand || t > TSlashEquals {
        return false;
    }
    !matches!(
        t,
        TCloseBrace
            | TCloseBracket
            | TCloseParen
            | TOpenBrace
            | TOpenBracket
            | TOpenParen
            | TSemicolon
            | TComma
            | TAt
            | TTilde
            | TExclamation
            | TDotDotDot
            | TPlusPlus
            | TMinusMinus
    )
}

// Keywords that are followed by an expression. These are treated as prefix
// operators so that a slash after one of them starts a regular expression.
fn is_prefix_keyword(t: T) -> bool {
    matches!(t, TReturn | TTypeof | TCase | TDo | TElse | TIn | TInstanceof | TNew | TThrow | TVoid | TDelete)
}

fn closer_for(t: T) -> T {
    match t {
        TOpenParen => TCloseParen,
        TOpenBracket => TCloseBracket,
        _ => TCloseBrace,
    }
}

impl<M: Model> Parser<'_, M> {
    fn ident(&mut self, loc: Loc) -> M::Expr {
        self.ident_count += 1;
        self.model.identifier(loc, Ref { source_index: 0, inner_index: self.ident_count })
    }

    // Parses items up to (but not including) the next closing token
    fn parse_items(&mut self, items: &mut Vec<M::Expr>) -> LexResult<()> {
        while !is_closer(self.lexer.token) {
            let item = self.parse_item()?;
            items.push(item);
        }
        Ok(())
    }

    fn parse_group(&mut self, loc: Loc, closer: T) -> LexResult<M::Expr> {
        let mut items = Vec::new();
        self.parse_items(&mut items)?;
        let close_loc = self.lexer.loc();
        if self.lexer.token == closer {
            self.lexer.next()?;
        }
        Ok(self.model.list(loc, items, close_loc))
    }

    fn parse_primary(&mut self) -> LexResult<M::Expr> {
        let loc = self.lexer.loc();
        let t = self.lexer.token;

        match t {
            TOpenParen | TOpenBracket | TOpenBrace => {
                self.lexer.next()?;
                return self.parse_group(loc, closer_for(t));
            }

            TNumericLiteral => {
                let value = self.lexer.number;
                self.lexer.next()?;
                return Ok(self.model.number(loc, value));
            }

            TStringLiteral | TNoSubstitutionTemplateLiteral => {
                let value = self.model.string(loc, self.lexer.string_literal()?);
                self.lexer.next()?;
                return Ok(value);
            }

            TTemplateHead => {
                let mut parts = vec![self.model.string(loc, self.lexer.string_literal()?)];
                loop {
                    self.lexer.next()?;
                    self.parse_items(&mut parts)?;
                    if self.lexer.token != TCloseBrace {
                        break;
                    }
                    self.lexer.rescan_close_brace_as_template_token()?;
                    let part_loc = self.lexer.loc();
                    parts.push(self.model.string(part_loc, self.lexer.string_literal()?));
                    if self.lexer.token == TTemplateTail {
                        self.lexer.next()?;
                        break;
                    }
                }
                let close_loc = self.lexer.loc();
                return Ok(self.model.list(loc, parts, close_loc));
            }

            TSlash | TSlashEquals => {
                // A slash where an operand is expected is a regular expression
                self.lexer.scan_reg_exp()?;
                self.lexer.next()?;
                return Ok(self.model.string(loc, &[]));
            }

            TSemicolon | TComma | TCloseParen | TCloseBracket | TCloseBrace => {
                self.lexer.next()?;
                return Ok(self.ident(loc));
            }

            _ => {}
        }

        if (t >= TPrivateIdentifier && !is_prefix_keyword(t)) || t == TBigIntegerLiteral || t == THashbang {
            self.lexer.next()?;
            return Ok(self.ident(loc));
        }

        // Everything else is a prefix operator
        self.lexer.next()?;
        let value = if is_closer(self.lexer.token) { self.ident(loc) } else { self.parse_primary()? };
        Ok(self.model.unary(loc, t, value))
    }

    fn parse_item(&mut self) -> LexResult<M::Expr> {
        let mut left = self.parse_primary()?;
        loop {
            let t = self.lexer.token;
            let loc = self.lexer.loc();
            if t == TPlusPlus || t == TMinusMinus {
                self.lexer.next()?;
                left = self.model.unary(loc, t, left);
            } else if t == TOpenParen || t == TOpenBracket {
                self.lexer.next()?;
                let args = self.parse_group(loc, closer_for(t))?;
                left = self.model.binary(loc, t, left, args);
            } else if is_binary(t) {
                self.lexer.next()?;
                if is_closer(self.lexer.token) {
                    return Ok(self.model.unary(loc, t, left));
                }
                let right = self.parse_primary()?;
                left = self.model.binary(loc, t, left, right);
            } else {
                return Ok(left);
            }
        }
    }
}

/// Returns the root of the tree, which is a list of the top-level items.
/// A syntax error has been reported to the log if this fails.
pub fn parse<M: Model>(log: &logger::Log, source: &Source, model: M) -> LexResult<M::Expr> {
    let mut p = Parser { lexer: new_lexer(log.clone(), source, TSOptions::default())?, model, ident_count: 0 };
    let mut items = Vec::new();
    while p.lexer.token != TEndOfFile {
        let item = p.parse_item()?;
        items.push(item);
    }
    Ok(p.model.list(Loc::default(), items, Loc::default()))
}

pub struct Timings {
    pub build: Duration,
    pub visit: Duration,
    pub wrap: Duration,
    pub wrap_by_copying: Option<Duration>,
    pub free: Duration,
    pub stats: Stats,
    pub statements: usize,
    pub arena_bytes: usize,
}

pub const RUNS: usize = 15;

fn report(out: &mut String, label: &str, runs: Vec<Timings>) {
    let min = |f: &dyn Fn(&Timings) -> Duration| runs.iter().map(f).min().unwrap().as_secs_f64() * 1000.0;
    let last = runs.last().unwrap();
    let memory = if last.arena_bytes > 0 {
        format!(" arena={:.0}MB", last.arena_bytes as f64 / (1024.0 * 1024.0))
    } else {
        String::new()
    };
    writeln!(
        out,
        "{:<28} nodes={} checksum={} statements={}{}",
        label, last.stats.nodes, last.stats.checksum, last.statements, memory
    )
    .unwrap();
    let wrap_by_copying = match last.wrap_by_copying {
        Some(_) => format!(" (or {:.1}ms by copying)", min(&|t| t.wrap_by_copying.unwrap())),
        None => String::new(),
    };
    writeln!(
        out,
        "{:<28} build={:.1}ms visit={:.1}ms wrap={:.3}ms{} free={:.1}ms",
        "",
        min(&|t| t.build),
        min(&|t| t.visit),
        min(&|t| t.wrap),
        wrap_by_copying,
        min(&|t| t.free),
    )
    .unwrap();
}

#[cfg(not(target_arch = "wasm32"))]
fn now() -> Duration {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

// There is no clock in WebAssembly, so the host provides one (in milliseconds)
#[cfg(target_arch = "wasm32")]
fn now() -> Duration {
    extern "C" {
        fn host_now() -> f64;
    }
    Duration::from_secs_f64(unsafe { host_now() } / 1000.0)
}

pub fn time<R>(callback: impl FnOnce() -> R) -> (R, Duration) {
    let start = now();
    let result = callback();
    (result, now() - start)
}

/// Runs every model on the source text and returns a report
pub fn run_all(bytes: &[u8]) -> String {
    let source = Source { contents: logger::SharedBytes::from(bytes), ..Default::default() };
    let allocator = if cfg!(feature = "mimalloc") {
        "mimalloc"
    } else if cfg!(target_arch = "wasm32") {
        "wasm, dlmalloc"
    } else {
        "system allocator"
    };

    let mut out = String::new();
    type Run = fn(&logger::Log, &Source) -> LexResult<Timings>;
    let via_arena = if arena::BUMP_NODES { "port (nodes in arena)" } else { "port (nodes on heap)" };
    let models: [(&str, Run); 4] = [
        ("box", boxed::run),
        ("arena unique", arena_unique::run),
        ("arena shared", arena_shared::run),
        (via_arena, via_arena::run),
    ];
    for (name, run) in models {
        let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
        match (0..RUNS).map(|_| run(&log, &source)).collect::<LexResult<Vec<Timings>>>() {
            Ok(runs) => report(&mut out, &format!("{name} ({allocator})"), runs),
            Err(LexerPanic) => {
                // The error is an ordinary value, so this also works where a panic can't be caught
                writeln!(out, "{name} ({allocator}): the lexer reported a syntax error:").unwrap();
                for msg in log.done().iter().take(1) {
                    out.push_str(&msg.string(&logger::OutputOptions::default(), logger::TerminalInfo::default()));
                }
            }
        }
    }
    out
}

// The interface for the WebAssembly host: it allocates a buffer, copies the
// source text into it, and gets back a pointer to the report (a length
// followed by the text)
#[cfg(target_arch = "wasm32")]
mod wasm {
    #[no_mangle]
    pub extern "C" fn wasm_alloc(len: usize) -> *mut u8 {
        Box::leak(vec![0u8; len].into_boxed_slice()).as_mut_ptr()
    }

    /// # Safety
    /// The pointer and length must be a buffer from "wasm_alloc"
    #[no_mangle]
    pub unsafe extern "C" fn wasm_run(ptr: *const u8, len: usize) -> *const u8 {
        let bytes = std::slice::from_raw_parts(ptr, len);
        let report = super::run_all(bytes);
        let mut result = (report.len() as u32).to_le_bytes().to_vec();
        result.extend_from_slice(report.as_bytes());
        Box::leak(result.into_boxed_slice()).as_ptr()
    }
}
