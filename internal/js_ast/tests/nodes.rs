//! Checks on the shape of the AST nodes. These are run with nodes on the heap
//! and with nodes in the arena ("--features esbuild_arena/bump-nodes").

use std::mem::size_of;

use arena::{Alloc, Arena};
use ast::Ref;
use esbuild_js_ast::*;
use logger::Loc;

// The Go versions of these are an interface (two words) and a location
#[test]
fn nodes_are_small() {
    assert_eq!(size_of::<E>(), 16);
    assert_eq!(size_of::<Expr>(), 24);
    assert_eq!(size_of::<Option<Expr>>(), 24);
    assert_eq!(size_of::<S>(), 16);
    assert_eq!(size_of::<Stmt>(), 24);
    assert_eq!(size_of::<B>(), 16);
    assert_eq!(size_of::<Binding>(), 24);
}

fn expr<'a>(data: E<'a>) -> Expr<'a> {
    Expr { data, loc: Loc { start: 0 } }
}

fn number<'a>(value: f64) -> Expr<'a> {
    expr(E::ENumber(ENumber { value }))
}

fn binary<'a>(alloc: Alloc<'a>, op: OpCode, left: Expr<'a>, right: Expr<'a>) -> Expr<'a> {
    expr(E::EBinary(alloc.new_box(EBinary { left, right, op, is_parenthesized: false })))
}

// Builds "x = 1 + 2 * 3;" and then folds the constants in place, which is the
// kind of thing that the parser does to an AST
#[test]
fn build_and_rewrite() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let x = Ref { source_index: 0, inner_index: 1 };

    let sum = binary(alloc, BinOpAdd, number(1.0), binary(alloc, BinOpMul, number(2.0), number(3.0)));
    let target = expr(E::EIdentifier(alloc.new_box(EIdentifier { r#ref: x, ..Default::default() })));
    let mut stmts = alloc.new_vec();
    stmts.push(
        alloc,
        Stmt {
            data: S::SExpr(alloc.new_box(SExpr {
                value: binary(alloc, BinOpAssign, target, sum),
                is_from_class_or_fn_that_can_be_removed_if_unused: false,
            })),
            loc: Loc { start: 0 },
        },
    );
    stmts.push(alloc, Stmt { data: S::SEmpty(SEmpty), loc: Loc { start: 14 } });

    fn fold(expr: &mut Expr) {
        let E::EBinary(e) = &mut expr.data else { return };
        let e = &mut **e;
        fold(&mut e.left);
        fold(&mut e.right);
        if let (E::ENumber(left), E::ENumber(right)) = (&e.left.data, &e.right.data) {
            let value = match e.op {
                BinOpAdd => left.value + right.value,
                BinOpMul => left.value * right.value,
                _ => return,
            };
            expr.data = E::ENumber(ENumber { value });
        }
    }

    for stmt in stmts.iter_mut() {
        if let S::SExpr(s) = &mut stmt.data {
            fold(&mut s.value);
        }
    }

    let S::SExpr(s) = &stmts[0].data else { panic!() };
    let E::EBinary(assign) = &s.value.data else { panic!() };
    assert_eq!(assign.op, BinOpAssign);
    assert_eq!(assign.op.entry().text, "=");
    assert!(matches!(&assign.left.data, E::EIdentifier(id) if id.r#ref == x));
    assert!(matches!(&assign.right.data, E::ENumber(ENumber { value }) if *value == 7.0));
    assert!(matches!(stmts[1].data, S::SEmpty(_)));
}

#[test]
fn flags_and_kinds() {
    let flags = PROPERTY_IS_COMPUTED | PROPERTY_IS_STATIC;
    assert!(flags.has(PROPERTY_IS_STATIC) && !flags.has(PROPERTY_WAS_SHORTHAND));
    assert!(CAN_BE_REMOVED_IF_UNUSED_FLAG.has(CAN_BE_REMOVED_IF_UNUSED_FLAG));
    assert!(!AnnotationFlags::default().has(CAN_BE_REMOVED_IF_UNUSED_FLAG));

    assert!(PropertyMethod.is_method_definition() && PropertyGetter.is_method_definition());
    assert!(PropertySetter.is_method_definition());
    assert!(!PropertyField.is_method_definition() && !PropertyAutoAccessor.is_method_definition());

    assert!(LocalUsing.is_using() && LocalAwaitUsing.is_using());
    assert!(!LocalVar.is_using() && !LocalLet.is_using() && !LocalConst.is_using());

    let arena = Arena::new();
    let alloc = arena.alloc();
    let dot = |optional_chain| EDot {
        target: number(0.0),
        name: "x",
        name_loc: Loc { start: 0 },
        optional_chain,
        can_be_removed_if_unused: false,
        call_can_be_unwrapped_if_unused: false,
        is_symbol_instance: false,
    };
    assert!(dot(OptionalChainStart).has_same_flags_as(&dot(OptionalChainStart)));
    assert!(!dot(OptionalChainStart).has_same_flags_as(&dot(OptionalChainNone)));
    let _ = alloc;
}
