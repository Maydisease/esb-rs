//! Nodes are allocated in an arena and each node has exactly one owner
//! ("&mut"). Allocation is very cheap and everything is freed at once, but
//! like the "box" model a node can't be in two places at once, and every AST
//! type needs a lifetime.

use bumpalo::collections::Vec as ArenaVec;
use bumpalo::Bump;
use js_lexer::T;
use logger::{Loc, Source};

use js_lexer::LexResult;

use crate::{time, Model, Ref, Stats, Timings};

pub struct Expr<'a> {
    pub data: E<'a>,
    pub loc: Loc,
}

pub enum E<'a> {
    Identifier(&'a mut EIdentifier),
    Number(&'a mut ENumber),
    String(&'a mut EString<'a>),
    Unary(&'a mut EUnary<'a>),
    Binary(&'a mut EBinary<'a>),
    List(&'a mut EList<'a>),
}

pub struct EIdentifier {
    pub r#ref: Ref,
}

pub struct ENumber {
    pub value: f64,
}

pub struct EString<'a> {
    pub value: &'a [u16],
}

pub struct EUnary<'a> {
    pub value: Expr<'a>,
    pub op: T,
}

pub struct EBinary<'a> {
    pub left: Expr<'a>,
    pub right: Expr<'a>,
    pub op: T,
}

pub struct EList<'a> {
    pub items: ArenaVec<'a, Expr<'a>>,
    pub close_loc: Loc,
}

struct ArenaUnique<'a> {
    arena: &'a Bump,
}

impl<'a> Model for ArenaUnique<'a> {
    type Expr = Expr<'a>;

    fn identifier(&mut self, loc: Loc, r: Ref) -> Expr<'a> {
        Expr { data: E::Identifier(self.arena.alloc(EIdentifier { r#ref: r })), loc }
    }

    fn number(&mut self, loc: Loc, value: f64) -> Expr<'a> {
        Expr { data: E::Number(self.arena.alloc(ENumber { value })), loc }
    }

    fn string(&mut self, loc: Loc, value: &[u16]) -> Expr<'a> {
        let value = self.arena.alloc_slice_copy(value);
        Expr { data: E::String(self.arena.alloc(EString { value })), loc }
    }

    fn unary(&mut self, loc: Loc, op: T, value: Expr<'a>) -> Expr<'a> {
        Expr { data: E::Unary(self.arena.alloc(EUnary { value, op })), loc }
    }

    fn binary(&mut self, loc: Loc, op: T, left: Expr<'a>, right: Expr<'a>) -> Expr<'a> {
        Expr { data: E::Binary(self.arena.alloc(EBinary { left, right, op })), loc }
    }

    fn list(&mut self, loc: Loc, items: Vec<Expr<'a>>, close_loc: Loc) -> Expr<'a> {
        let items = ArenaVec::from_iter_in(items, self.arena);
        Expr { data: E::List(self.arena.alloc(EList { items, close_loc })), loc }
    }
}

// This stands in for the parser's second pass, which resolves identifiers
// and rewrites expressions in place
fn visit<'a>(expr: &mut Expr<'a>, arena: &'a Bump, s: &mut Stats) {
    s.nodes += 1;
    match &mut expr.data {
        E::Identifier(e) => {
            e.r#ref.source_index = 1;
            s.add(e.r#ref.inner_index as u64);
        }

        E::Number(e) => s.add(e.value as u64),

        E::String(e) => s.add(e.value.len() as u64),

        E::Unary(e) => {
            visit(&mut e.value, arena, s);
            s.add(e.op as u64);
        }

        E::Binary(e) => {
            visit(&mut e.left, arena, s);
            visit(&mut e.right, arena, s);
            s.add(e.op as u64);

            // Constant folding
            if e.op == js_lexer::TPlus {
                if let (E::Number(left), E::Number(right)) = (&e.left.data, &e.right.data) {
                    expr.data = E::Number(arena.alloc(ENumber { value: left.value + right.value }));
                }
            }
        }

        E::List(e) => {
            for item in e.items.iter_mut() {
                visit(item, arena, s);
            }
            s.add(e.items.len() as u64);
        }
    }
}

// Finds the list with the most items (the first one, if there's a tie).
// Its items stand in for the top-level statements of a file.
fn largest_list<'b, 'a>(expr: &'b Expr<'a>, best: &mut Option<&'b EList<'a>>) {
    match &expr.data {
        E::Unary(e) => largest_list(&e.value, best),
        E::Binary(e) => {
            largest_list(&e.left, best);
            largest_list(&e.right, best);
        }
        E::List(e) => {
            if best.is_none_or(|best| e.items.len() > best.items.len()) {
                *best = Some(e);
            }
            for item in e.items.iter() {
                largest_list(item, best);
            }
        }
        _ => {}
    }
}

// Mutable access to a node means walking down to it from the root again
fn find_list_mut<'b, 'a>(expr: &'b mut Expr<'a>, target: *const EList<'a>) -> Option<&'b mut EList<'a>> {
    match &mut expr.data {
        E::Unary(e) => find_list_mut(&mut e.value, target),
        E::Binary(e) => {
            if let Some(found) = find_list_mut(&mut e.left, target) {
                return Some(found);
            }
            find_list_mut(&mut e.right, target)
        }
        E::List(e) => {
            if std::ptr::eq::<EList>(&**e, target) {
                return Some(&mut **e);
            }
            e.items.iter_mut().find_map(|item| find_list_mut(item, target))
        }
        _ => None,
    }
}

// What the linker does to every top-level statement: make a new node around
// it. With one owner per node, the statement has to be taken out of the
// original tree.
fn wrap_by_moving<'a>(list: &mut EList<'a>, arena: &'a Bump) -> Expr<'a> {
    let items = std::mem::replace(&mut list.items, ArenaVec::new_in(arena));
    let mut wrapped = ArenaVec::with_capacity_in(items.len(), arena);
    for item in items {
        let loc = item.loc;
        wrapped.push(Expr { data: E::Unary(arena.alloc(EUnary { op: js_lexer::TExclamation, value: item })), loc });
    }
    Expr { data: E::List(arena.alloc(EList { items: wrapped, close_loc: Loc::default() })), loc: Loc::default() }
}

pub fn run(log: &logger::Log, source: &Source) -> LexResult<Timings> {
    let arena = Bump::new();
    let (root, build) = time(|| crate::parse(log, source, ArenaUnique { arena: &arena }));
    let mut root = root?;

    let mut stats = Stats::default();
    let ((), visit_time) = time(|| visit(&mut root, &arena, &mut stats));

    let mut list = None;
    largest_list(&root, &mut list);
    let target: *const EList = list.unwrap();
    let list = find_list_mut(&mut root, target).unwrap();
    let statements = list.items.len();
    let (moved, wrap) = time(|| wrap_by_moving(list, &arena));
    std::hint::black_box(&moved);

    let arena_bytes = arena.allocated_bytes();
    let ((), free) = time(|| drop(arena));

    Ok(Timings { build, visit: visit_time, wrap, wrap_by_copying: None, free, stats, statements, arena_bytes })
}
