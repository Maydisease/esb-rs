//! Nodes are allocated in an arena and referred to by shared references,
//! which can be copied freely. Fields that the parser's second pass rewrites
//! are "Cell"s. This is the closest thing to Go's pointers: the code that
//! builds, rewrites, and wraps nodes has the same shape as the Go code.

use std::cell::Cell;

use bumpalo::Bump;
use js_lexer::T;
use logger::{Loc, Source};

use js_lexer::LexResult;

use crate::{time, Model, Ref, Stats, Timings};

#[derive(Clone, Copy)]
pub struct Expr<'a> {
    pub data: E<'a>,
    pub loc: Loc,
}

#[derive(Clone, Copy)]
pub enum E<'a> {
    Identifier(&'a EIdentifier),
    Number(&'a ENumber),
    String(&'a EString<'a>),
    Unary(&'a EUnary<'a>),
    Binary(&'a EBinary<'a>),
    List(&'a EList<'a>),
}

pub struct EIdentifier {
    pub r#ref: Cell<Ref>,
}

pub struct ENumber {
    pub value: f64,
}

pub struct EString<'a> {
    pub value: &'a [u16],
}

pub struct EUnary<'a> {
    pub value: Cell<Expr<'a>>,
    pub op: T,
}

pub struct EBinary<'a> {
    pub left: Cell<Expr<'a>>,
    pub right: Cell<Expr<'a>>,
    pub op: T,
}

pub struct EList<'a> {
    pub items: &'a [Cell<Expr<'a>>],
    pub close_loc: Loc,
}

struct ArenaShared<'a> {
    arena: &'a Bump,
}

impl<'a> Model for ArenaShared<'a> {
    type Expr = Expr<'a>;

    fn identifier(&mut self, loc: Loc, r: Ref) -> Expr<'a> {
        Expr { data: E::Identifier(self.arena.alloc(EIdentifier { r#ref: Cell::new(r) })), loc }
    }

    fn number(&mut self, loc: Loc, value: f64) -> Expr<'a> {
        Expr { data: E::Number(self.arena.alloc(ENumber { value })), loc }
    }

    fn string(&mut self, loc: Loc, value: &[u16]) -> Expr<'a> {
        let value = self.arena.alloc_slice_copy(value);
        Expr { data: E::String(self.arena.alloc(EString { value })), loc }
    }

    fn unary(&mut self, loc: Loc, op: T, value: Expr<'a>) -> Expr<'a> {
        Expr { data: E::Unary(self.arena.alloc(EUnary { value: Cell::new(value), op })), loc }
    }

    fn binary(&mut self, loc: Loc, op: T, left: Expr<'a>, right: Expr<'a>) -> Expr<'a> {
        Expr { data: E::Binary(self.arena.alloc(EBinary { left: Cell::new(left), right: Cell::new(right), op })), loc }
    }

    fn list(&mut self, loc: Loc, items: Vec<Expr<'a>>, close_loc: Loc) -> Expr<'a> {
        let items = self.arena.alloc_slice_fill_iter(items.into_iter().map(Cell::new));
        Expr { data: E::List(self.arena.alloc(EList { items, close_loc })), loc }
    }
}

// This stands in for the parser's second pass, which resolves identifiers
// and rewrites expressions in place
fn visit<'a>(expr: Expr<'a>, arena: &'a Bump, s: &mut Stats) -> Expr<'a> {
    s.nodes += 1;
    match expr.data {
        E::Identifier(e) => {
            let mut r = e.r#ref.get();
            r.source_index = 1;
            e.r#ref.set(r);
            s.add(r.inner_index as u64);
        }

        E::Number(e) => s.add(e.value as u64),

        E::String(e) => s.add(e.value.len() as u64),

        E::Unary(e) => {
            e.value.set(visit(e.value.get(), arena, s));
            s.add(e.op as u64);
        }

        E::Binary(e) => {
            e.left.set(visit(e.left.get(), arena, s));
            e.right.set(visit(e.right.get(), arena, s));
            s.add(e.op as u64);

            // Constant folding
            if e.op == js_lexer::TPlus {
                if let (E::Number(left), E::Number(right)) = (e.left.get().data, e.right.get().data) {
                    return Expr {
                        data: E::Number(arena.alloc(ENumber { value: left.value + right.value })),
                        loc: expr.loc,
                    };
                }
            }
        }

        E::List(e) => {
            for item in e.items {
                item.set(visit(item.get(), arena, s));
            }
            s.add(e.items.len() as u64);
        }
    }
    expr
}

// Finds the list with the most items (the first one, if there's a tie).
// Its items stand in for the top-level statements of a file.
fn largest_list<'a>(expr: Expr<'a>, best: &mut Option<&'a EList<'a>>) {
    match expr.data {
        E::Unary(e) => largest_list(e.value.get(), best),
        E::Binary(e) => {
            largest_list(e.left.get(), best);
            largest_list(e.right.get(), best);
        }
        E::List(e) => {
            if best.is_none_or(|best| e.items.len() > best.items.len()) {
                *best = Some(e);
            }
            for item in e.items {
                largest_list(item.get(), best);
            }
        }
        _ => {}
    }
}

// What the linker does to every top-level statement: make a new node that
// points at the existing one, leaving the original tree alone
fn wrap<'a>(list: &'a EList<'a>, arena: &'a Bump) -> Expr<'a> {
    let wrapped = arena.alloc_slice_fill_iter(list.items.iter().map(|item| {
        let item = item.get();
        Cell::new(Expr {
            data: E::Unary(arena.alloc(EUnary { op: js_lexer::TExclamation, value: Cell::new(item) })),
            loc: item.loc,
        })
    }));
    Expr { data: E::List(arena.alloc(EList { items: wrapped, close_loc: Loc::default() })), loc: Loc::default() }
}

pub fn run(log: &logger::Log, source: &Source) -> LexResult<Timings> {
    let arena = Bump::new();
    let (root, build) = time(|| crate::parse(log, source, ArenaShared { arena: &arena }));
    let root = root?;

    let mut stats = Stats::default();
    let (root, visit_time) = time(|| visit(root, &arena, &mut stats));

    let mut list = None;
    largest_list(root, &mut list);
    let list = list.unwrap();
    let statements = list.items.len();
    let (wrapped, wrap_time) = time(|| wrap(list, &arena));
    std::hint::black_box(wrapped);

    let arena_bytes = arena.allocated_bytes();
    let ((), free) = time(|| drop(arena));

    Ok(Timings {
        build,
        visit: visit_time,
        wrap: wrap_time,
        wrap_by_copying: None,
        free,
        stats,
        statements,
        arena_bytes,
    })
}
