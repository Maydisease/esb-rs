//! Port of esbuild's "internal/js_ast/js_ast_helpers.go".
//!
//! TODO: This is the first part of the Go file, up to "ConvertBindingToExpr".
//! "SimplifyUnusedExpr" is next.
//!
//! Note: Many of these functions build a new expression out of the parts of
//! an existing one. In Go the new expression points at the old parts, and the
//! comments say that the functions "avoid mutating the input AST so that they
//! can be called after the AST has been frozen". Here a node has one owner,
//! so these functions take the expression that they are given apart instead:
//! they take ownership of it, or they take "&mut" and only change it when
//! they return a replacement for it. Code that has to keep the original (the
//! printer, which runs after parsing has ended) has to give them a copy.

use arena::Alloc;
use ast::Ref;
use compat::{JSFeature, TYPEOF_EXOTIC_OBJECT_IS_OBJECT};
use logger::Loc;

use crate::js_ast::*;

// Go constants are package-level names (e.g. "js_ast.PrimitiveString"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "js_ast::PrimitiveString").
pub use PrimitiveType::*;

#[derive(Clone, Copy)]
pub struct HelperContext<'c> {
    #[allow(dead_code)] // TODO: This is used by the rest of the Go file
    // Note: "Fn" is the name of a node type, so the trait has to be spelled out
    is_unbound: &'c dyn std::ops::Fn(Ref) -> bool,
}

pub fn make_helper_context(is_unbound: &dyn std::ops::Fn(Ref) -> bool) -> HelperContext<'_> {
    HelperContext { is_unbound }
}

// If this returns true, then calling this expression captures the target of
// the property access as "this" when calling the function in the property.
pub fn is_property_access(expr: &Expr) -> bool {
    matches!(expr.data, E::EDot(_) | E::EIndex(_))
}

pub fn is_optional_chain(value: &Expr) -> bool {
    match &value.data {
        E::EDot(e) => e.optional_chain != OptionalChainNone,
        E::EIndex(e) => e.optional_chain != OptionalChainNone,
        E::ECall(e) => e.optional_chain != OptionalChainNone,
        _ => false,
    }
}

pub fn assign<'a>(alloc: Alloc<'a>, a: Expr<'a>, b: Expr<'a>) -> Expr<'a> {
    Expr {
        loc: a.loc,
        data: E::EBinary(alloc.new_box(EBinary { op: BinOpAssign, left: a, right: b, ..Default::default() })),
    }
}

pub fn assign_stmt<'a>(alloc: Alloc<'a>, a: Expr<'a>, b: Expr<'a>) -> Stmt<'a> {
    Stmt { loc: a.loc, data: S::SExpr(alloc.new_box(SExpr { value: assign(alloc, a, b), ..Default::default() })) }
}

// Wraps the provided expression in the "!" prefix operator. The expression
// will potentially be simplified to avoid generating unnecessary extra "!"
// operators. For example, calling this with "!!x" will return "!x" instead
// of returning "!!!x".
pub fn not<'a>(alloc: Alloc<'a>, expr: Expr<'a>) -> Expr<'a> {
    match maybe_simplify_not(alloc, expr) {
        Ok(result) => result,
        Err(expr) => Expr {
            loc: expr.loc,
            data: E::EUnary(alloc.new_box(EUnary { op: UnOpNot, value: expr, ..Default::default() })),
        },
    }
}

// The given "expr" argument should be the operand of a "!" prefix operator
// (i.e. the "x" in "!x"). This returns a simplified expression for the
// whole operator (i.e. the "!x") if it can be simplified, or false if not.
// It's separate from "not()" above to avoid allocation on failure in case
// that is undesired.
//
// Note: Where the Go code returns "false", this gives the expression back
// unchanged (as the error of the result).
pub fn maybe_simplify_not<'a>(alloc: Alloc<'a>, mut expr: Expr<'a>) -> Result<Expr<'a>, Expr<'a>> {
    match maybe_simplify_not_in_place(alloc, &mut expr) {
        Some(result) => Ok(result),
        None => Err(expr),
    }
}

// This is "maybe_simplify_not" for an expression that is part of another
// one. The expression is only changed if a result is returned, in which case
// the result is made out of its parts and it has to be thrown away.
fn maybe_simplify_not_in_place<'a>(alloc: Alloc<'a>, expr: &mut Expr<'a>) -> Option<Expr<'a>> {
    let loc = expr.loc;
    let boolean = |value: bool| Some(Expr { loc, data: E::EBoolean(EBoolean { value }) });

    match &mut expr.data {
        E::EAnnotation(e) => return maybe_simplify_not_in_place(alloc, &mut e.value),

        E::EInlinedEnum(e) => {
            if let Some(value) = maybe_simplify_not_in_place(alloc, &mut e.value) {
                return Some(value);
            }
        }

        E::ENull(_) | E::EUndefined(_) => return boolean(true),

        E::EBoolean(e) => return boolean(!e.value),

        E::ENumber(e) => return boolean(e.value == 0.0 || e.value.is_nan()),

        E::EBigInt(e) => {
            if let Some(equal) = check_equality_big_int(e.value, "0") {
                return boolean(equal);
            }
        }

        E::EString(e) => return boolean(e.value.is_empty()),

        E::EFunction(_) | E::EArrow(_) | E::ERegExp(_) => return boolean(false),

        E::EUnary(e) => {
            // "!!!a" => "!a"
            if e.op == UnOpNot && known_primitive_type(&e.value.data) == PrimitiveBoolean {
                return Some(e.value.take());
            }
        }

        E::EBinary(e) => {
            // Make sure that these transformations are all safe for special values.
            // For example, "!(a < b)" is not the same as "a >= b" if a and/or b are
            // NaN (or undefined, or null, or possibly other problem cases too).
            let op = match e.op {
                // "!(a == b)" => "a != b"
                BinOpLooseEq => BinOpLooseNe,

                // "!(a != b)" => "a == b"
                BinOpLooseNe => BinOpLooseEq,

                // "!(a === b)" => "a !== b"
                BinOpStrictEq => BinOpStrictNe,

                // "!(a !== b)" => "a === b"
                BinOpStrictNe => BinOpStrictEq,

                // "!(a, b)" => "a, !b"
                BinOpComma => {
                    e.right = not(alloc, e.right.take());
                    BinOpComma
                }

                _ => return None,
            };

            // Note: The Go code makes a new node here that has the operands of
            // this one. This node isn't needed anymore, so it's reused. The new
            // node in Go doesn't have the other field of this one.
            e.op = op;
            e.is_parenthesized = false;
            return Some(expr.take());
        }

        _ => {}
    }

    None
}

// Note: This takes the operands out of the node if it returns a replacement
// for the node, and leaves the node alone if it doesn't
#[allow(clippy::collapsible_if)] // This is written the way the Go code is
pub fn maybe_simplify_equality_comparison<'a>(
    alloc: Alloc<'a>,
    loc: Loc,
    e: &mut EBinary<'a>,
    unsupported_features: JSFeature,
) -> Option<Expr<'a>> {
    // Detect when the primitive comes first and flip the order of our checks
    let flip = is_primitive_literal(&e.left.data);
    let (value, primitive) = if flip { (&mut e.right, &mut e.left) } else { (&mut e.left, &mut e.right) };

    // "!x === true" => "!x"
    // "!x === false" => "!!x"
    // "!x !== true" => "!!x"
    // "!x !== false" => "!x"
    if let E::EBoolean(boolean) = &primitive.data {
        if known_primitive_type(&value.data) == PrimitiveBoolean {
            if boolean.value == (e.op == BinOpLooseNe || e.op == BinOpStrictNe) {
                return Some(not(alloc, value.take()));
            } else {
                return Some(value.take());
            }
        }
    }

    // "typeof x != 'undefined'" => "typeof x < 'u'"
    // "typeof x == 'undefined'" => "typeof x > 'u'"
    if !unsupported_features.has(TYPEOF_EXOTIC_OBJECT_IS_OBJECT) {
        // Only do this optimization if we know that the "typeof" operator won't
        // return something random. The only case of this happening was Internet
        // Explorer returning "unknown" for some objects, which messes with this
        // optimization. So we don't do this when targeting Internet Explorer.
        if matches!(&value.data, E::EUnary(e) if e.op == UnOpTypeof) {
            if matches!(&primitive.data, E::EString(str) if helpers::utf16_equals_string(str.value, "undefined")) {
                let mut op = BinOpLt;
                if (e.op == BinOpLooseEq || e.op == BinOpStrictEq) != flip {
                    op = BinOpGt;
                }
                let primitive = Expr {
                    loc: primitive.loc,
                    data: E::EString(
                        alloc.new_box(EString { value: alloc.slice(&['u' as u16]), ..Default::default() }),
                    ),
                };
                let value = value.take();
                let (left, right) = if flip { (primitive, value) } else { (value, primitive) };
                return Some(Expr {
                    loc,
                    data: E::EBinary(alloc.new_box(EBinary { op, left, right, ..Default::default() })),
                });
            }
        }
    }

    None
}

pub fn is_symbol_instance(data: &E) -> bool {
    match data {
        E::EDot(e) => e.is_symbol_instance,
        E::EIndex(e) => e.is_symbol_instance,
        _ => false,
    }
}

pub fn is_primitive_literal(data: &E) -> bool {
    match data {
        E::EAnnotation(e) => is_primitive_literal(&e.value.data),

        E::EInlinedEnum(e) => is_primitive_literal(&e.value.data),

        E::ENull(_) | E::EUndefined(_) | E::EString(_) | E::EBoolean(_) | E::ENumber(_) | E::EBigInt(_) => true,

        _ => false,
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum PrimitiveType {
    #[default]
    PrimitiveUnknown,
    PrimitiveMixed,
    PrimitiveNull,
    PrimitiveUndefined,
    PrimitiveBoolean,
    PrimitiveNumber,
    PrimitiveString,
    PrimitiveBigInt,
}

// This can be used when the returned type is either one or the other
pub fn merged_known_primitive_types(a: &Expr, b: &Expr) -> PrimitiveType {
    let x = known_primitive_type(&a.data);
    if x == PrimitiveUnknown {
        return PrimitiveUnknown;
    }

    let y = known_primitive_type(&b.data);
    if y == PrimitiveUnknown {
        return PrimitiveUnknown;
    }

    if x == y {
        return x;
    }
    PrimitiveMixed // Definitely some kind of primitive
}

// Note: This function does not say whether the expression is side-effect free
// or not. For example, the expression "++x" always returns a primitive.
pub fn known_primitive_type(expr: &E) -> PrimitiveType {
    match expr {
        E::EAnnotation(e) => return known_primitive_type(&e.value.data),

        E::EInlinedEnum(e) => return known_primitive_type(&e.value.data),

        E::ENull(_) => return PrimitiveNull,

        E::EUndefined(_) => return PrimitiveUndefined,

        E::EBoolean(_) => return PrimitiveBoolean,

        E::ENumber(_) => return PrimitiveNumber,

        E::EString(_) => return PrimitiveString,

        E::EBigInt(_) => return PrimitiveBigInt,

        E::ETemplate(e) => {
            if e.tag_or_nil.is_none() {
                return PrimitiveString;
            }
        }

        E::EIf(e) => return merged_known_primitive_types(&e.yes, &e.no),

        E::EUnary(e) => match e.op {
            UnOpVoid => return PrimitiveUndefined,

            UnOpTypeof => return PrimitiveString,

            UnOpNot | UnOpDelete => return PrimitiveBoolean,

            UnOpPos => return PrimitiveNumber, // Cannot be bigint because that throws an exception

            UnOpNeg | UnOpCpl => {
                let value = known_primitive_type(&e.value.data);
                if value == PrimitiveBigInt {
                    return PrimitiveBigInt;
                }
                if value != PrimitiveUnknown && value != PrimitiveMixed {
                    return PrimitiveNumber;
                }
                return PrimitiveMixed; // Can be number or bigint
            }

            UnOpPreDec | UnOpPreInc | UnOpPostDec | UnOpPostInc => {
                return PrimitiveMixed; // Can be number or bigint
            }

            _ => {}
        },

        E::EBinary(e) => match e.op {
            BinOpStrictEq | BinOpStrictNe | BinOpLooseEq | BinOpLooseNe | BinOpLt | BinOpGt | BinOpLe | BinOpGe
            | BinOpInstanceof | BinOpIn => return PrimitiveBoolean,

            BinOpLogicalOr | BinOpLogicalAnd => return merged_known_primitive_types(&e.left, &e.right),

            BinOpNullishCoalescing => {
                let left = known_primitive_type(&e.left.data);
                let right = known_primitive_type(&e.right.data);
                if left == PrimitiveNull || left == PrimitiveUndefined {
                    return right;
                }
                if left != PrimitiveUnknown {
                    if left != PrimitiveMixed {
                        return left; // Definitely not null or undefined
                    }
                    if right != PrimitiveUnknown {
                        return PrimitiveMixed; // Definitely some kind of primitive
                    }
                }
            }

            BinOpAdd => {
                let left = known_primitive_type(&e.left.data);
                let right = known_primitive_type(&e.right.data);
                if left == PrimitiveString || right == PrimitiveString {
                    return PrimitiveString;
                }
                if left == PrimitiveBigInt && right == PrimitiveBigInt {
                    return PrimitiveBigInt;
                }
                if left != PrimitiveUnknown
                    && left != PrimitiveMixed
                    && left != PrimitiveBigInt
                    && right != PrimitiveUnknown
                    && right != PrimitiveMixed
                    && right != PrimitiveBigInt
                {
                    return PrimitiveNumber;
                }
                return PrimitiveMixed; // Can be number or bigint or string (or an exception)
            }

            BinOpAddAssign => {
                let right = known_primitive_type(&e.right.data);
                if right == PrimitiveString {
                    return PrimitiveString;
                }
                return PrimitiveMixed; // Can be number or bigint or string (or an exception)
            }

            BinOpSub
            | BinOpSubAssign
            | BinOpMul
            | BinOpMulAssign
            | BinOpDiv
            | BinOpDivAssign
            | BinOpRem
            | BinOpRemAssign
            | BinOpPow
            | BinOpPowAssign
            | BinOpBitwiseAnd
            | BinOpBitwiseAndAssign
            | BinOpBitwiseOr
            | BinOpBitwiseOrAssign
            | BinOpBitwiseXor
            | BinOpBitwiseXorAssign
            | BinOpShl
            | BinOpShlAssign
            | BinOpShr
            | BinOpShrAssign
            | BinOpUShr
            | BinOpUShrAssign => {
                return PrimitiveMixed; // Can be number or bigint (or an exception)
            }

            BinOpAssign | BinOpComma => return known_primitive_type(&e.right.data),

            _ => {}
        },

        _ => {}
    }

    PrimitiveUnknown
}

pub fn can_change_strict_to_loose(a: &Expr, b: &Expr) -> bool {
    let x = known_primitive_type(&a.data);
    let y = known_primitive_type(&b.data);
    x == y && x != PrimitiveUnknown && x != PrimitiveMixed
}

// Returns true if the result of the "typeof" operator on this expression is
// statically determined and this expression has no side effects (i.e. can be
// removed without consequence).
pub fn typeof_without_side_effects(data: &E) -> Option<&'static str> {
    match data {
        E::EAnnotation(e) => {
            if e.flags.has(CAN_BE_REMOVED_IF_UNUSED_FLAG) {
                return typeof_without_side_effects(&e.value.data);
            }
        }

        E::EInlinedEnum(e) => return typeof_without_side_effects(&e.value.data),

        E::ENull(_) => return Some("object"),

        E::EUndefined(_) => return Some("undefined"),

        E::EBoolean(_) => return Some("boolean"),

        E::ENumber(_) => return Some("number"),

        E::EBigInt(_) => return Some("bigint"),

        E::EString(_) => return Some("string"),

        E::EFunction(_) | E::EArrow(_) => return Some("function"),

        _ => {}
    }

    None
}

// The goal of this function is to "rotate" the AST if it's possible to use the
// left-associative property of the operator to avoid unnecessary parentheses.
//
// When using this, make absolutely sure that the operator is actually
// associative. For example, the "+" operator is not associative for
// floating-point numbers.
pub fn join_with_left_associative_op<'a>(alloc: Alloc<'a>, op: OpCode, mut a: Expr<'a>, mut b: Expr<'a>) -> Expr<'a> {
    // "(a, b) op c" => "a, b op c"
    if let E::EBinary(comma) = &mut a.data {
        if comma.op == BinOpComma {
            // Note: The Go code makes a copy of the node here to not mutate the original
            comma.right = join_with_left_associative_op(alloc, op, comma.right.take(), b);
            return a;
        }
    }

    // "a op (b op c)" => "(a op b) op c"
    // "a op (b op (c op d))" => "((a op b) op c) op d"
    loop {
        match b.data {
            E::EBinary(binary) if binary.op == op => {
                let binary = binary.into_inner();
                a = join_with_left_associative_op(alloc, op, a, binary.left);
                b = binary.right;
            }
            data => {
                b = Expr { data, loc: b.loc };
                break;
            }
        }
    }

    // "a op b" => "a op b"
    // "(a op b) op c" => "(a op b) op c"
    Expr { loc: a.loc, data: E::EBinary(alloc.new_box(EBinary { op, left: a, right: b, ..Default::default() })) }
}

pub fn join_with_comma<'a>(alloc: Alloc<'a>, a: Option<Expr<'a>>, b: Option<Expr<'a>>) -> Option<Expr<'a>> {
    let Some(a) = a else {
        return b;
    };
    let Some(b) = b else {
        return Some(a);
    };
    Some(Expr {
        loc: a.loc,
        data: E::EBinary(alloc.new_box(EBinary { op: BinOpComma, left: a, right: b, ..Default::default() })),
    })
}

pub fn join_all_with_comma<'a>(alloc: Alloc<'a>, all: impl IntoIterator<Item = Expr<'a>>) -> Option<Expr<'a>> {
    let mut result = None;
    for value in all {
        result = join_with_comma(alloc, result, Some(value));
    }
    result
}

pub fn convert_binding_to_expr<'a>(
    alloc: Alloc<'a>,
    binding: Binding<'a>,
    wrap_identifier: &mut Option<&mut dyn FnMut(Loc, Ref) -> Expr<'a>>,
) -> Expr<'a> {
    let loc = binding.loc;

    match binding.data {
        B::BMissing(_) => Expr { loc, data: E::EMissing(EMissing) },

        B::BIdentifier(b) => {
            if let Some(wrap_identifier) = wrap_identifier {
                return wrap_identifier(loc, b.r#ref);
            }
            Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref: b.r#ref, ..Default::default() })) }
        }

        B::BArray(b) => {
            let b = b.into_inner();
            let count = b.items.len();
            let mut exprs = alloc.vec_with_capacity(count);
            for (i, item) in b.items.into_iter().enumerate() {
                let mut expr = convert_binding_to_expr(alloc, item.binding, wrap_identifier);
                if b.has_spread && i + 1 == count {
                    expr = Expr { loc: expr.loc, data: E::ESpread(alloc.new_box(ESpread { value: expr })) };
                } else if let Some(default_value) = item.default_value_or_nil {
                    expr = assign(alloc, expr, default_value);
                }
                exprs.push(alloc, expr);
            }
            Expr {
                loc,
                data: E::EArray(alloc.new_box(EArray {
                    items: exprs,
                    is_single_line: b.is_single_line,
                    ..Default::default()
                })),
            }
        }

        B::BObject(b) => {
            let b = b.into_inner();
            let mut properties = alloc.vec_with_capacity(b.properties.len());
            for property in b.properties {
                let value = convert_binding_to_expr(alloc, property.value, wrap_identifier);
                let mut kind = PropertyField;
                if property.is_spread {
                    kind = PropertySpread;
                }
                let mut flags = PropertyFlags::default();
                if property.is_computed {
                    flags |= PROPERTY_IS_COMPUTED;
                }
                properties.push(
                    alloc,
                    Property {
                        kind,
                        flags,
                        key: property.key,
                        value_or_nil: Some(value),
                        initializer_or_nil: property.default_value_or_nil,
                        ..Default::default()
                    },
                );
            }
            Expr {
                loc,
                data: E::EObject(alloc.new_box(EObject {
                    properties,
                    is_single_line: b.is_single_line,
                    ..Default::default()
                })),
            }
        }
    }
}

/// Returns if the two literals are equal, or nothing if that isn't known
pub fn check_equality_big_int(a: &str, b: &str) -> Option<bool> {
    // Equal literals are always equal
    if a == b {
        return Some(true);
    }

    // Unequal literals are unequal if neither has a radix. Leading zeros are
    // disallowed in bigint literals without a radix, so in this case we know
    // each value is in canonical form.
    if (a.len() < 2 || !a.starts_with('0')) && (b.len() < 2 || !b.starts_with('0')) {
        return Some(false);
    }

    None
}
