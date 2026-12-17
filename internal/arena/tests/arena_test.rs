//! These are run both ways: "cargo test -p esbuild_arena" and
//! "cargo test -p esbuild_arena --features bump-nodes".

use std::cell::Cell;
use std::sync::Arc;

use esbuild_arena::{Alloc, Arena, ArenaValue, Box, CloneIn, Frozen, Vec};

// A small tree that is shaped like an AST
#[derive(Debug, PartialEq)]
enum Node<'a> {
    Leaf(&'a str),
    Unary(Box<'a, Node<'a>>),
    List(Vec<'a, Node<'a>>),
}

impl<'a> CloneIn<'a> for Node<'a> {
    fn clone_in(&self, alloc: Alloc<'a>) -> Self {
        match self {
            Node::Leaf(text) => Node::Leaf(text),
            Node::Unary(value) => Node::Unary(value.clone_in(alloc)),
            Node::List(items) => Node::List(items.clone_in(alloc)),
        }
    }
}

fn build<'a>(alloc: Alloc<'a>, depth: usize) -> Node<'a> {
    if depth == 0 {
        return Node::Leaf(alloc.str(&format!("leaf{depth}")));
    }
    let mut items = alloc.new_vec();
    for _ in 0..3 {
        items.push(alloc, Node::Unary(alloc.new_box(build(alloc, depth - 1))));
    }
    Node::List(items)
}

// The number of nodes that "build" makes: 1, 7, 25, 79, 241, 727, ...
fn expected_count(depth: usize) -> usize {
    if depth == 0 {
        1
    } else {
        1 + 3 * (1 + expected_count(depth - 1))
    }
}

fn count(node: &Node) -> usize {
    match node {
        Node::Leaf(_) => 1,
        Node::Unary(value) => 1 + count(value),
        Node::List(items) => 1 + items.iter().map(count).sum::<usize>(),
    }
}

#[test]
fn nodes_are_owned_and_mutable() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let mut root = build(alloc, 5);
    assert_eq!(expected_count(5), 727);
    assert_eq!(count(&root), 727);

    // Rewrite in place, the way the second pass of the parser does
    fn rewrite<'a>(node: &mut Node<'a>, alloc: Alloc<'a>) {
        match node {
            Node::Leaf(text) => *text = alloc.str("rewritten"),
            Node::Unary(value) => rewrite(value, alloc),
            Node::List(items) => {
                items.retain(|item| !matches!(item, Node::Leaf(_)));
                for item in items.iter_mut() {
                    rewrite(item, alloc);
                }
                items.push(alloc, Node::Leaf("added"));
            }
        }
    }
    rewrite(&mut root, alloc);
    let Node::List(items) = &root else { panic!() };
    assert_eq!(items.len(), 4);
    assert_eq!(items[3], Node::Leaf("added"));

    // Take a node out of its box and put it somewhere else
    let Node::List(mut items) = root else { panic!() };
    let Node::Leaf(text) = items.pop().unwrap() else { panic!() };
    assert_eq!(text, "added");
    let Node::Unary(first) = items.remove(0) else { panic!() };
    let moved: Node = first.into_inner();
    assert!(matches!(moved, Node::List(_)));
    assert_eq!(items.len(), 2);
}

#[test]
fn a_copy_is_independent() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let original = build(alloc, 3);
    let mut copy = original.clone_in(alloc);
    assert_eq!(copy, original);

    let Node::List(items) = &mut copy else { panic!() };
    items.clear();
    assert_ne!(copy, original);
    assert_eq!(count(&original), expected_count(3));
}

#[test]
fn list_operations() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let mut list: Vec<u32> = alloc.vec_from_iter(0..10);
    assert_eq!(list.len(), 10);
    list.insert(alloc, 0, 100);
    list.truncate(5);
    list.extend(alloc, [7, 8]);
    assert_eq!(&list[..], &[100, 0, 1, 2, 3, 7, 8]);
    list.reserve(alloc, 100);
    let mut other = alloc.vec_with_capacity(2);
    other.push(alloc, 9);
    list.append(alloc, &mut other);
    assert!(other.is_empty());
    list.reverse();
    assert_eq!(&list[..], &[9, 8, 7, 3, 2, 1, 0, 100]);
    let doubled: std::vec::Vec<u32> = (&list).into_iter().map(|x| x * 2).collect();
    assert_eq!(doubled[0], 18);
    for item in &mut list {
        *item += 1;
    }
    assert_eq!(list.into_iter().sum::<u32>(), 9 + 8 + 7 + 3 + 2 + 1 + 100 + 8);

    // Every operation, checked against the standard list. The items can't be
    // copied (like AST nodes) and don't own heap memory (the rule for anything
    // that goes in an arena, where nothing is ever dropped).
    #[derive(Clone, PartialEq, Debug)]
    struct Item(u64, [u8; 3]);
    let steps = if cfg!(miri) { 3_000 } else { 20_000 };
    let mut list: Vec<Item> = alloc.new_vec();
    let mut model: std::vec::Vec<Item> = std::vec::Vec::new();
    let mut state = 0x9E3779B97F4A7C15u64;
    for step in 0..steps {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let value = Item(step, [state as u8, (state >> 8) as u8, (state >> 16) as u8]);
        match state % 11 {
            0..=3 => {
                list.push(alloc, value.clone());
                model.push(value);
            }
            4 => assert_eq!(list.pop(), model.pop()),
            5 => {
                let index = (state >> 8) as usize % (model.len() + 1);
                list.insert(alloc, index, value.clone());
                model.insert(index, value);
            }
            6 if !model.is_empty() => {
                let index = (state >> 8) as usize % model.len();
                assert_eq!(list.remove(index), model.remove(index));
            }
            7 => {
                let len = (state >> 8) as usize % (model.len() + 2);
                list.truncate(len);
                model.truncate(len);
            }
            8 => {
                list.retain(|item| item.1[0] % 2 == 0);
                model.retain(|item| item.1[0] % 2 == 0);
            }
            9 => {
                let mut other = alloc.vec_from_iter([value.clone(), value.clone()]);
                list.append(alloc, &mut other);
                assert!(other.is_empty());
                model.extend([value.clone(), value]);
            }
            _ => {
                list.extend(alloc, [value.clone()]);
                model.push(value);
                if state % 97 == 0 {
                    list.clear();
                    model.clear();
                }
            }
        }
        assert_eq!(&list[..], &model[..], "step {step}");
    }
    let reversed: std::vec::Vec<Item> = list.into_iter().rev().collect();
    model.reverse();
    assert_eq!(reversed, model);

    let from_std = alloc.vec_from_std(vec![Item(1, [1, 2, 3]), Item(2, [4, 5, 6])]);
    assert_eq!(&from_std[..], &[Item(1, [1, 2, 3]), Item(2, [4, 5, 6])]);
    assert!(alloc.vec_from_std(std::vec::Vec::<u8>::new()).is_empty());

    assert_eq!(alloc.slice(&[1u16, 2, 3]), &[1, 2, 3]);
    assert_eq!(alloc.slice_from_iter([1u8, 2].into_iter()), &[1, 2]);
}

// This is the documented difference between the two ways of storing nodes:
// in the arena, nothing is ever dropped
#[test]
fn drop_behavior_is_what_the_documentation_says() {
    struct CountsDrops<'c>(&'c Cell<usize>);
    impl Drop for CountsDrops<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    let drops = Cell::new(0);
    let arena = Arena::new();
    {
        let _boxed = arena.alloc().new_box(CountsDrops(&drops));
    }
    assert_eq!(drops.get(), if esbuild_arena::BUMP_NODES { 0 } else { 1 });

    // Taking the value out gives it back to the caller either way
    let value = arena.alloc().new_box(CountsDrops(&drops)).into_inner();
    let before = drops.get();
    drop(value);
    assert_eq!(drops.get(), before + 1);
}

// An AST has to be able to move to another thread
#[test]
fn can_be_sent_to_another_thread() {
    let arena = Arena::new();
    let root = build(arena.alloc(), 4);
    let total = std::thread::scope(|scope| scope.spawn(move || count(&root)).join().unwrap());
    assert_eq!(total, expected_count(4));
}

struct NodeValue;

// SAFETY: `Node<'a>` has no interior mutability and uniform layout across lifetimes.
unsafe impl ArenaValue for NodeValue {
    type Value<'a> = Node<'a>;
}

#[test]
fn frozen_can_be_shared_across_threads() {
    let frozen = Arc::new(Frozen::<NodeValue>::new(|alloc| build(alloc, 3)));
    let results: std::vec::Vec<usize> = std::thread::scope(|scope| {
        let handles: std::vec::Vec<_> = (0..4)
            .map(|_| {
                let f = Arc::clone(&frozen);
                scope.spawn(move || count(f.get()))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(results, vec![expected_count(3); 4]);

    let ok = Frozen::<NodeValue>::try_new::<&str, _>(|alloc| Ok(build(alloc, 2))).unwrap();
    assert_eq!(count(ok.get()), expected_count(2));
    let err = Frozen::<NodeValue>::try_new::<&str, _>(|alloc| {
        let _ = build(alloc, 2);
        Err("boom")
    });
    assert_eq!(err.unwrap_err(), "boom");
}

struct OwnedBorrowValue;

// SAFETY: `(&'a str, Node<'a>)` has uniform layout across lifetimes and no interior mutability.
unsafe impl ArenaValue for OwnedBorrowValue {
    type Value<'a> = (&'a str, Node<'a>);
}

#[test]
fn frozen_new_with_borrows_owner_and_shares_across_threads() {
    let source = String::from("hello zero-copy owner");
    let frozen = Frozen::<OwnedBorrowValue>::new_with(source, |alloc, owner| {
        let slice = &owner[6..15];
        (slice, build(alloc, 3))
    });
    // Move `frozen` into an Arc after construction to verify moving does not invalidate borrows.
    let frozen = Arc::new(frozen);
    let results: std::vec::Vec<(&'static str, usize)> = std::thread::scope(|scope| {
        let handles: std::vec::Vec<_> = (0..4)
            .map(|_| {
                let f = Arc::clone(&frozen);
                scope.spawn(move || {
                    let (s, node) = f.get();
                    assert_eq!(*s, "zero-copy");
                    ("ok", count(node))
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(results, vec![("ok", expected_count(3)); 4]);

    // Verify unwind cleans up both owner and arena without leaking.
    let caught = std::panic::catch_unwind(|| {
        let _ = Frozen::<OwnedBorrowValue>::new_with(String::from("dropped on unwind"), |alloc, _| {
            let _ = build(alloc, 2);
            panic!("unwind");
        });
    });
    assert!(caught.is_err());
}
