//! Every node is its own heap allocation that its parent owns. This is the
//! simplest model, and it needs no lifetimes or unsafe code. A node can't be
//! in two places at once though, so wrapping existing nodes in new ones
//! either takes them out of the original tree or copies them.

use js_lexer::T;
use logger::{Loc, Source};

use js_lexer::LexResult;

use crate::{time, Model, Ref, Stats, Timings};

#[derive(Clone)]
pub struct Expr {
    pub data: E,
    pub loc: Loc,
}

#[derive(Clone)]
pub enum E {
    Identifier(Box<EIdentifier>),
    Number(Box<ENumber>),
    String(Box<EString>),
    Unary(Box<EUnary>),
    Binary(Box<EBinary>),
    List(Box<EList>),
}

#[derive(Clone)]
pub struct EIdentifier {
    pub r#ref: Ref,
}

#[derive(Clone)]
pub struct ENumber {
    pub value: f64,
}

#[derive(Clone)]
pub struct EString {
    pub value: Vec<u16>,
}

#[derive(Clone)]
pub struct EUnary {
    pub value: Expr,
    pub op: T,
}

#[derive(Clone)]
pub struct EBinary {
    pub left: Expr,
    pub right: Expr,
    pub op: T,
}

#[derive(Clone)]
pub struct EList {
    pub items: Vec<Expr>,
    pub close_loc: Loc,
}

struct Boxed;

impl Model for Boxed {
    type Expr = Expr;

    fn identifier(&mut self, loc: Loc, r: Ref) -> Expr {
        Expr { data: E::Identifier(Box::new(EIdentifier { r#ref: r })), loc }
    }

    fn number(&mut self, loc: Loc, value: f64) -> Expr {
        Expr { data: E::Number(Box::new(ENumber { value })), loc }
    }

    fn string(&mut self, loc: Loc, value: &[u16]) -> Expr {
        Expr { data: E::String(Box::new(EString { value: value.to_vec() })), loc }
    }

    fn unary(&mut self, loc: Loc, op: T, value: Expr) -> Expr {
        Expr { data: E::Unary(Box::new(EUnary { value, op })), loc }
    }

    fn binary(&mut self, loc: Loc, op: T, left: Expr, right: Expr) -> Expr {
        Expr { data: E::Binary(Box::new(EBinary { left, right, op })), loc }
    }

    fn list(&mut self, loc: Loc, items: Vec<Expr>, close_loc: Loc) -> Expr {
        Expr { data: E::List(Box::new(EList { items, close_loc })), loc }
    }
}

// This stands in for the parser's second pass, which resolves identifiers
// and rewrites expressions in place
fn visit(expr: &mut Expr, s: &mut Stats) {
    s.nodes += 1;
    match &mut expr.data {
        E::Identifier(e) => {
            e.r#ref.source_index = 1;
            s.add(e.r#ref.inner_index as u64);
        }

        E::Number(e) => s.add(e.value as u64),

        E::String(e) => s.add(e.value.len() as u64),

        E::Unary(e) => {
            visit(&mut e.value, s);
            s.add(e.op as u64);
        }

        E::Binary(e) => {
            visit(&mut e.left, s);
            visit(&mut e.right, s);
            s.add(e.op as u64);

            // Constant folding
            if e.op == js_lexer::TPlus {
                if let (E::Number(left), E::Number(right)) = (&e.left.data, &e.right.data) {
                    expr.data = E::Number(Box::new(ENumber { value: left.value + right.value }));
                }
            }
        }

        E::List(e) => {
            for item in e.items.iter_mut() {
                visit(item, s);
            }
            s.add(e.items.len() as u64);
        }
    }
}

// Finds the list with the most items (the first one, if there's a tie).
// Its items stand in for the top-level statements of a file.
fn largest_list<'a>(expr: &'a Expr, best: &mut Option<&'a EList>) {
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
            for item in &e.items {
                largest_list(item, best);
            }
        }
        _ => {}
    }
}

// Mutable access to a node means walking down to it from the root again
fn find_list_mut(expr: &mut Expr, target: *const EList) -> Option<&mut EList> {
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
// it. With owned nodes, the statement has to be taken out of the original tree.
fn wrap_by_moving(list: &mut EList) -> Expr {
    let wrapped: Vec<Expr> = std::mem::take(&mut list.items)
        .into_iter()
        .map(|item| {
            let loc = item.loc;
            Expr { data: E::Unary(Box::new(EUnary { op: js_lexer::TExclamation, value: item })), loc }
        })
        .collect();
    Expr { data: E::List(Box::new(EList { items: wrapped, close_loc: Loc::default() })), loc: Loc::default() }
}

// The alternative if the original tree has to stay intact (e.g. because it's
// cached for the next incremental build): copy every statement.
fn wrap_by_copying(list: &EList) -> Expr {
    let wrapped: Vec<Expr> = list
        .items
        .iter()
        .map(|item| Expr {
            data: E::Unary(Box::new(EUnary { op: js_lexer::TExclamation, value: item.clone() })),
            loc: item.loc,
        })
        .collect();
    Expr { data: E::List(Box::new(EList { items: wrapped, close_loc: Loc::default() })), loc: Loc::default() }
}

pub fn run(log: &logger::Log, source: &Source) -> LexResult<Timings> {
    let (root, build) = time(|| crate::parse(log, source, Boxed));
    let mut root = root?;

    let mut stats = Stats::default();
    let ((), visit_time) = time(|| visit(&mut root, &mut stats));

    let mut list = None;
    largest_list(&root, &mut list);
    let target: *const EList = list.unwrap();
    let list = find_list_mut(&mut root, target).unwrap();
    let statements = list.items.len();
    let (copied, wrap_by_copying_time) = time(|| wrap_by_copying(list));
    let (moved, wrap) = time(|| wrap_by_moving(list));

    let ((), free) = time(|| {
        drop(moved);
        drop(root);
    });
    drop(copied);

    Ok(Timings {
        build,
        visit: visit_time,
        wrap,
        wrap_by_copying: Some(wrap_by_copying_time),
        free,
        stats,
        statements,
        arena_bytes: 0,
    })
}
