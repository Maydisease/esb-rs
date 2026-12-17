//! The model that the port uses: nodes with one owner, made through the
//! "arena" crate. Where the nodes are stored is that crate's "bump-nodes"
//! feature, so this one file is measured both ways.

use arena::{Alloc, Arena, Box, Vec};
use js_lexer::{LexResult, T};
use logger::{Loc, Source};

use crate::{time, Model, Ref, Stats, Timings};

pub struct Expr<'a> {
    pub data: E<'a>,
    pub loc: Loc,
}

pub enum E<'a> {
    Identifier(Box<'a, EIdentifier>),
    Number(Box<'a, ENumber>),
    String(Box<'a, EString<'a>>),
    Unary(Box<'a, EUnary<'a>>),
    Binary(Box<'a, EBinary<'a>>),
    List(Box<'a, EList<'a>>),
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
    pub items: Vec<'a, Expr<'a>>,
    pub close_loc: Loc,
}

struct ViaArena<'a> {
    alloc: Alloc<'a>,
}

impl<'a> Model for ViaArena<'a> {
    type Expr = Expr<'a>;

    fn identifier(&mut self, loc: Loc, r: Ref) -> Expr<'a> {
        Expr { data: E::Identifier(self.alloc.new_box(EIdentifier { r#ref: r })), loc }
    }

    fn number(&mut self, loc: Loc, value: f64) -> Expr<'a> {
        Expr { data: E::Number(self.alloc.new_box(ENumber { value })), loc }
    }

    fn string(&mut self, loc: Loc, value: &[u16]) -> Expr<'a> {
        let value = self.alloc.slice(value);
        Expr { data: E::String(self.alloc.new_box(EString { value })), loc }
    }

    fn unary(&mut self, loc: Loc, op: T, value: Expr<'a>) -> Expr<'a> {
        Expr { data: E::Unary(self.alloc.new_box(EUnary { value, op })), loc }
    }

    fn binary(&mut self, loc: Loc, op: T, left: Expr<'a>, right: Expr<'a>) -> Expr<'a> {
        Expr { data: E::Binary(self.alloc.new_box(EBinary { left, right, op })), loc }
    }

    fn list(&mut self, loc: Loc, items: std::vec::Vec<Expr<'a>>, close_loc: Loc) -> Expr<'a> {
        let items = self.alloc.vec_from_std(items);
        Expr { data: E::List(self.alloc.new_box(EList { items, close_loc })), loc }
    }
}

// This stands in for the parser's second pass, which resolves identifiers
// and rewrites expressions in place
fn visit<'a>(expr: &mut Expr<'a>, alloc: Alloc<'a>, s: &mut Stats) {
    s.nodes += 1;
    match &mut expr.data {
        E::Identifier(e) => {
            e.r#ref.source_index = 1;
            s.add(e.r#ref.inner_index as u64);
        }

        E::Number(e) => s.add(e.value as u64),

        E::String(e) => s.add(e.value.len() as u64),

        E::Unary(e) => {
            visit(&mut e.value, alloc, s);
            s.add(e.op as u64);
        }

        E::Binary(e) => {
            visit(&mut e.left, alloc, s);
            visit(&mut e.right, alloc, s);
            s.add(e.op as u64);

            // Constant folding
            if e.op == js_lexer::TPlus {
                if let (E::Number(left), E::Number(right)) = (&e.left.data, &e.right.data) {
                    expr.data = E::Number(alloc.new_box(ENumber { value: left.value + right.value }));
                }
            }
        }

        E::List(e) => {
            for item in e.items.iter_mut() {
                visit(item, alloc, s);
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
            // Borrow the node once, so that its fields can be borrowed separately
            let e = &mut **e;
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
// it. With one owner per node, the statement is taken out of the original tree.
fn wrap_by_moving<'a>(list: &mut EList<'a>, alloc: Alloc<'a>) -> Expr<'a> {
    let items = std::mem::replace(&mut list.items, alloc.new_vec());
    let mut wrapped = alloc.vec_with_capacity(items.len());
    for item in items {
        let loc = item.loc;
        wrapped.push(
            alloc,
            Expr { data: E::Unary(alloc.new_box(EUnary { op: js_lexer::TExclamation, value: item })), loc },
        );
    }
    Expr { data: E::List(alloc.new_box(EList { items: wrapped, close_loc: Loc::default() })), loc: Loc::default() }
}

#[allow(clippy::drop_non_drop)] // Nodes only have something to drop when they are on the heap
pub fn run(log: &logger::Log, source: &Source) -> LexResult<Timings> {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let (root, build) = time(|| crate::parse(log, source, ViaArena { alloc }));
    let mut root = root?;

    let mut stats = Stats::default();
    let ((), visit_time) = time(|| visit(&mut root, alloc, &mut stats));

    let mut list = None;
    largest_list(&root, &mut list);
    let target: *const EList = list.unwrap();
    let list = find_list_mut(&mut root, target).unwrap();
    let statements = list.items.len();
    let (moved, wrap) = time(|| wrap_by_moving(list, alloc));

    let arena_bytes = arena.allocated_bytes();
    let ((), free_nodes) = time(|| {
        drop(moved);
        drop(root);
    });
    let ((), free_arena) = time(|| drop(arena));
    let free = free_nodes + free_arena;

    Ok(Timings { build, visit: visit_time, wrap, wrap_by_copying: None, free, stats, statements, arena_bytes })
}
