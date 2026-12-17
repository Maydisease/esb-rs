//! Port of esbuild's "internal/js_ast/js_ast_helpers.go".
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
use go_std::math;
use logger::Loc;

use crate::js_ast::*;

// Go constants are package-level names (e.g. "js_ast.PrimitiveString"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "js_ast::PrimitiveString").
pub use PrimitiveType::*;

#[derive(Clone, Copy)]
pub struct HelperContext<'c> {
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

fn binary<'a>(alloc: Alloc<'a>, loc: Loc, op: OpCode, left: Expr<'a>, right: Expr<'a>) -> Expr<'a> {
    Expr { loc, data: E::EBinary(alloc.new_box(EBinary { op, left, right, ..Default::default() })) }
}

fn string<'a>(alloc: Alloc<'a>, loc: Loc, value: &'a [u16]) -> Expr<'a> {
    Expr { loc, data: E::EString(alloc.new_box(EString { value, ..Default::default() })) }
}

impl HelperContext<'_> {
    // This will return a nil expression if the expression can be totally removed.
    //
    // This function intentionally avoids mutating the input AST so it can be
    // called after the AST has been frozen (i.e. after parsing ends).
    pub fn simplify_unused_expr<'a>(
        self,
        alloc: Alloc<'a>,
        expr: Expr<'a>,
        unsupported_features: JSFeature,
    ) -> Option<Expr<'a>> {
        self.try_simplify_unused(alloc, expr, unsupported_features).unwrap_or_else(Some)
    }

    // Note: Err means the original node was retained. Go checks pointer identity
    // to decide whether to keep the parent (including its parentheses).
    fn try_simplify_unused<'a>(
        self,
        alloc: Alloc<'a>,
        mut expr: Expr<'a>,
        unsupported_features: JSFeature,
    ) -> Result<Option<Expr<'a>>, Expr<'a>> {
        let simplify = |value| self.simplify_unused_expr(alloc, value, unsupported_features);
        match &mut expr.data {
            E::EAnnotation(e) if e.flags.has(CAN_BE_REMOVED_IF_UNUSED_FLAG) => return Ok(None),
            E::EInlinedEnum(e) => return Ok(simplify(e.value.take())),
            E::ENull(_)
            | E::EUndefined(_)
            | E::EMissing(_)
            | E::EBoolean(_)
            | E::ENumber(_)
            | E::EBigInt(_)
            | E::EString(_)
            | E::EThis(_)
            | E::ERegExp(_)
            | E::EFunction(_)
            | E::EArrow(_)
            | E::EImportMeta(_) => return Ok(None),
            E::EDot(e) if e.can_be_removed_if_unused => return Ok(None),
            E::EIdentifier(e) => {
                if !e.must_keep_due_to_with_stmt && (e.can_be_removed_if_unused || !(self.is_unbound)(e.r#ref)) {
                    return Ok(None);
                }
            }
            E::ETemplate(e) if e.tag_or_nil.is_none() => {
                let mut comma = None;
                let mut template: Option<Expr<'a>> = None;
                for part in std::mem::take(&mut e.parts) {
                    // If we know this value is some kind of primitive, then we know that
                    // "ToString" has no side effects and can be avoided.
                    if known_primitive_type(&part.value.data) != PrimitiveUnknown {
                        comma = join_with_comma(alloc, comma, template.take());
                        comma = join_with_comma(alloc, comma, simplify(part.value));
                        continue;
                    }

                    // Make sure "ToString" is still evaluated on the value. We can't use
                    // string addition here because that may evaluate "ValueOf" instead.
                    let pending = template.get_or_insert_with(|| Expr {
                        loc: part.value.loc,
                        data: E::ETemplate(alloc.new_box(ETemplate::default())),
                    });
                    let E::ETemplate(t) = &mut pending.data else { unreachable!() };
                    t.parts.push(alloc, TemplatePart { value: part.value, ..Default::default() });
                }
                return Ok(join_with_comma(alloc, comma, template));
            }
            E::ETemplate(e) if e.can_be_unwrapped_if_unused => {
                // If the function call was annotated as being able to be removed if the
                // result is unused, then we can remove it and just keep the arguments.
                // Note that there are no implicit "ToString" operations for tagged
                // template literals.
                return Ok(join_all_with_comma(
                    alloc,
                    std::mem::take(&mut e.parts).into_iter().filter_map(|part| simplify(part.value)),
                ));
            }
            E::EArray(e) => {
                // Arrays with "..." spread expressions can't be unwrapped because the
                // "..." triggers code evaluation via iterators. In that case, just trim
                // the other items instead and leave the array expression there.
                let items = std::mem::take(&mut e.items);
                if items.iter().any(|item| matches!(item.data, E::ESpread(_))) {
                    // Don't mutate the original AST
                    e.items = alloc.vec_from_iter(items.into_iter().filter_map(simplify));
                    return Ok(Some(expr));
                }

                // Otherwise, the array can be completely removed. We only need to keep any
                // array items with side effects. Apply this simplification recursively.
                return Ok(join_all_with_comma(alloc, items.into_iter().filter_map(simplify)));
            }
            E::EObject(e) => {
                // Objects with "..." spread expressions can't be unwrapped because the
                // "..." triggers code evaluation via getters. In that case, just trim
                // the other items instead and leave the object expression there.
                let properties = std::mem::take(&mut e.properties);
                if properties.iter().any(|p| p.kind == PropertySpread) {
                    // Don't mutate the original AST
                    e.properties = alloc.vec_with_capacity(properties.len());
                    for mut property in properties {
                        // Spread properties must always be evaluated
                        if property.kind != PropertySpread {
                            let value_loc = property.value_or_nil.as_ref().map_or_else(Loc::default, |v| v.loc);
                            if let Some(value) = property.value_or_nil.take().and_then(simplify) {
                                // Keep the value
                                property.value_or_nil = Some(value);
                            } else if !property.flags.has(PROPERTY_IS_COMPUTED) {
                                // Skip this property if the key doesn't need to be computed
                                continue;
                            } else {
                                // Replace values without side effects with "0" because it's short
                                property.value_or_nil =
                                    Some(Expr { loc: value_loc, data: E::ENumber(ENumber::default()) });
                            }
                        }
                        e.properties.push(alloc, property);
                    }
                    return Ok(Some(expr));
                }

                // Otherwise, the object can be completely removed. We only need to keep any
                // object properties with side effects. Apply this simplification recursively.
                let mut result = None;
                for property in properties {
                    if property.flags.has(PROPERTY_IS_COMPUTED) {
                        // Make sure "ToString" is still evaluated on the key
                        let key_loc = property.key.loc;
                        let key = binary(alloc, key_loc, BinOpAdd, property.key, string(alloc, key_loc, &[]));
                        result = join_with_comma(alloc, result, Some(key));
                    }
                    result = join_with_comma(alloc, result, property.value_or_nil.and_then(simplify));
                }
                return Ok(result);
            }
            E::EIf(e) => {
                let yes = self.try_simplify_unused(alloc, e.yes.take(), unsupported_features);
                let no = self.try_simplify_unused(alloc, e.no.take(), unsupported_features);
                let changed = yes.is_ok() || no.is_ok();
                match (yes.unwrap_or_else(Some), no.unwrap_or_else(Some)) {
                    // "foo() ? 1 : 2" => "foo()"
                    (None, None) => return Ok(simplify(e.test.take())),
                    // "foo() ? 1 : bar()" => "foo() || bar()"
                    (None, Some(no)) => {
                        return Ok(Some(join_with_left_associative_op(alloc, BinOpLogicalOr, e.test.take(), no)))
                    }
                    // "foo() ? bar() : 2" => "foo() && bar()"
                    (Some(yes), None) => {
                        return Ok(Some(join_with_left_associative_op(alloc, BinOpLogicalAnd, e.test.take(), yes)))
                    }
                    (Some(yes), Some(no)) => {
                        e.yes = yes;
                        e.no = no;
                        if changed {
                            return Ok(Some(expr));
                        }
                    }
                }
            }
            E::EUnary(e) => match e.op {
                // These operators must not have any type conversions that can execute code
                // such as "toString" or "valueOf". They must also never throw any exceptions.
                UnOpVoid | UnOpNot => return Ok(simplify(e.value.take())),
                UnOpNeg if matches!(e.value.data, E::EBigInt(_)) => {
                    // Consider negated bigints to have no side effects
                    return Ok(None);
                }
                UnOpTypeof => {
                    if matches!(e.value.data, E::EIdentifier(_)) && e.was_originally_typeof_identifier {
                        // "typeof x" must not be transformed into if "x" since doing so could
                        // cause an exception to be thrown. Instead we can just remove it since
                        // "typeof x" is special-cased in the standard to never throw.
                        return Ok(None);
                    }
                    return Ok(simplify(e.value.take()));
                }
                _ => {}
            },
            E::EBinary(e) => match e.op {
                // These operators must not have any type conversions that can execute code
                // such as "toString" or "valueOf". They must also never throw any exceptions.
                BinOpStrictEq | BinOpStrictNe | BinOpComma => {
                    return Ok(join_with_comma(alloc, simplify(e.left.take()), simplify(e.right.take())))
                }
                // We can simplify "==" and "!=" even though they can call "toString" and/or
                // "valueOf" if we can statically determine that the types of both sides are
                // primitives. In that case there won't be any chance for user-defined
                // "toString" and/or "valueOf" to be called.
                BinOpLooseEq | BinOpLooseNe if merged_known_primitive_types(&e.left, &e.right) != PrimitiveUnknown => {
                    return Ok(join_with_comma(alloc, simplify(e.left.take()), simplify(e.right.take())))
                }
                BinOpLogicalAnd | BinOpLogicalOr | BinOpNullishCoalescing => {
                    // If this is a boolean logical operation and the result is unused, then
                    // we know the left operand will only be used for its boolean value and
                    // can be simplified under that assumption
                    let left_changed =
                        e.op != BinOpNullishCoalescing && self.simplify_boolean_in_place(alloc, &mut e.left);
                    // Preserve short-circuit behavior: the left expression is only unused if
                    // the right expression can be completely removed. Otherwise, the left
                    // expression is important for the branch.
                    let right = self.try_simplify_unused(alloc, e.right.take(), unsupported_features);
                    let right_changed = right.is_ok();
                    let Some(mut right) = right.unwrap_or_else(Some) else {
                        return Ok(simplify(e.left.take()));
                    };

                    // Try to take advantage of the optional chain operator to shorten code
                    if !unsupported_features.has(compat::OPTIONAL_CHAIN) {
                        if let E::EBinary(binary) = &e.left.data {
                            // "a != null && a.b()" => "a?.b()"
                            // "a == null || a.b()" => "a?.b()"
                            if (binary.op == BinOpLooseNe && e.op == BinOpLogicalAnd)
                                || (binary.op == BinOpLooseEq && e.op == BinOpLogicalOr)
                            {
                                let test = match (&binary.left.data, &binary.right.data) {
                                    (_, E::ENull(_)) => Some(&binary.left),
                                    (E::ENull(_), _) => Some(&binary.right),
                                    _ => None,
                                };
                                // Note: Technically unbound identifiers can refer to a getter on
                                // the global object and that getter can have side effects that can
                                // be observed if we run that getter once instead of twice. But this
                                // seems like terrible coding practice and very unlikely to come up
                                // in real software, so we deliberately ignore this possibility and
                                // optimize for size instead of for this obscure edge case.
                                //
                                // If this is ever changed, then we must also pessimize the lowering
                                // of "foo?.bar" to save the value of "foo" to ensure that it's only
                                // evaluated once. Specifically "foo?.bar" would have to expand to:
                                //
                                //   var _a;
                                //   (_a = foo) == null ? void 0 : _a.bar;
                                //
                                // instead of:
                                //
                                //   foo == null ? void 0 : foo.bar;
                                //
                                // Babel does the first one while TypeScript does the second one.
                                // Since TypeScript doesn't handle this extreme edge case and
                                // TypeScript is very widely used, I think it's fine for us to not
                                // handle this edge case either.
                                if test.is_some_and(|test| {
                                    matches!(&test.data, E::EIdentifier(id) if !id.must_keep_due_to_with_stmt)
                                        && try_to_insert_optional_chain(test, &mut right)
                                }) {
                                    return Ok(Some(right));
                                }
                            }
                        }
                    }
                    e.right = right;
                    if left_changed || right_changed {
                        e.is_parenthesized = false;
                        return Ok(Some(expr));
                    }
                }
                BinOpAdd => {
                    if simplify_unused_string_addition_chain(alloc, &mut expr) {
                        return Ok(Some(expr));
                    }
                }
                _ => {}
            },
            E::ECall(e) => {
                // A call that has been marked "__PURE__" can be removed if all arguments
                // can be removed. The annotation causes us to ignore the target.
                if e.can_be_unwrapped_if_unused {
                    return Ok(self.simplify_unused_args(alloc, std::mem::take(&mut e.args), unsupported_features));
                }

                // Attempt to shorten IIFEs
                if e.args.is_empty() {
                    match &mut e.target.data {
                        E::EFunction(target)
                            if target.r#fn.args.is_empty() && target.r#fn.body.block.stmts.is_empty() =>
                        {
                            // Just delete "(function() {})()" completely
                            return Ok(None);
                        }
                        E::EArrow(target) if target.args.is_empty() => {
                            let target = &mut **target;
                            let stmts = &mut target.body.block.stmts;
                            // Just delete "(() => {})()" completely
                            if stmts.is_empty() {
                                return Ok(None);
                            }
                            if stmts.len() == 1 {
                                match &mut stmts[0].data {
                                    S::SExpr(s) => {
                                        if !target.is_async {
                                            // Replace "(() => { foo() })()" with "foo()"
                                            return Ok(Some(s.value.take()));
                                        }
                                        // Replace "(async () => { foo() })()" with "(async () => foo())()"
                                        let value_or_nil = Some(s.value.take());
                                        stmts[0].data = S::SReturn(alloc.new_box(SReturn { value_or_nil }));
                                        target.prefer_expr = true;
                                        **e = ECall { target: e.target.take(), ..Default::default() };
                                        return Ok(Some(expr));
                                    }
                                    S::SReturn(s) if !target.is_async => {
                                        // Replace "(() => foo())()" with "foo()"
                                        return Ok(s.value_or_nil.take());
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            E::ENew(e) if e.can_be_unwrapped_if_unused => {
                // A constructor call that has been marked "__PURE__" can be removed if all
                // arguments can be removed. The annotation causes us to ignore the target.
                return Ok(self.simplify_unused_args(alloc, std::mem::take(&mut e.args), unsupported_features));
            }
            _ => {}
        }
        Err(expr)
    }

    fn simplify_unused_args<'a>(
        self,
        alloc: Alloc<'a>,
        args: arena::Vec<'a, Expr<'a>>,
        unsupported_features: JSFeature,
    ) -> Option<Expr<'a>> {
        join_all_with_comma(
            alloc,
            args.into_iter().filter_map(|mut arg| {
                if matches!(arg.data, E::ESpread(_)) {
                    arg = Expr {
                        loc: arg.loc,
                        data: E::EArray(alloc.new_box(EArray {
                            items: alloc.vec_from_iter([arg]),
                            is_single_line: true,
                            ..Default::default()
                        })),
                    };
                }
                self.simplify_unused_expr(alloc, arg, unsupported_features)
            }),
        )
    }
}

// This function intentionally avoids mutating the input AST so it can be
// called after the AST has been frozen (i.e. after parsing ends).
fn simplify_unused_string_addition_chain<'a>(alloc: Alloc<'a>, expr: &mut Expr<'a>) -> bool {
    match &mut expr.data {
        E::EString(_) => {
            // "'x' + y" => "'' + y"
            *expr = string(alloc, expr.loc, &[]);
            true
        }
        E::EBinary(e) if e.op == BinOpAdd => {
            let left_is_string_addition = simplify_unused_string_addition_chain(alloc, &mut e.left);
            if let E::EString(right) = &e.right.data {
                // "('' + x) + 'y'" => "'' + x"
                if left_is_string_addition {
                    *expr = e.left.take();
                    return true;
                }
                // "x + 'y'" => "x + ''"
                if !right.value.is_empty() {
                    e.right = string(alloc, e.right.loc, &[]);
                    e.is_parenthesized = false;
                    return true;
                }
            }

            // Don't mutate the original AST
            if left_is_string_addition {
                e.is_parenthesized = false;
            }
            left_is_string_addition
        }
        _ => false,
    }
}

pub fn to_int32(f: f64) -> i32 {
    // The easy way
    let i = f as i32;
    if f64::from(i) == f {
        return i;
    }

    // Special-case non-finite numbers (casting them is unspecified behavior in Go)
    if !f.is_finite() {
        return 0;
    }

    // The hard way
    let i = (f.abs() % 4294967296.0) as u32 as i32;
    if f.is_sign_negative() {
        i.wrapping_neg()
    } else {
        i
    }
}

pub fn to_uint32(f: f64) -> u32 {
    to_int32(f) as u32
}

// If this returns true, we know the result can't be NaN
fn is_int32_or_uint32(data: &E) -> bool {
    match data {
        E::EBinary(e) => match e.op {
            BinOpUShr => true, // This is the only bitwise operator that can't return a bigint (because it throws instead)
            BinOpLogicalOr | BinOpLogicalAnd => is_int32_or_uint32(&e.left.data) && is_int32_or_uint32(&e.right.data),
            _ => false,
        },
        E::EIf(e) => is_int32_or_uint32(&e.yes.data) && is_int32_or_uint32(&e.no.data),
        _ => false,
    }
}

pub fn to_number_without_side_effects(data: &E) -> Option<f64> {
    match data {
        E::EAnnotation(e) => to_number_without_side_effects(&e.value.data),
        E::EInlinedEnum(e) => to_number_without_side_effects(&e.value.data),
        E::ENull(_) => Some(0.0),
        E::EUndefined(_) | E::ERegExp(_) => Some(math::NAN),
        // "+[]" => "0"
        E::EArray(e) if e.items.is_empty() => Some(0.0),
        // "+{}" => "NaN"
        E::EObject(e) if e.properties.is_empty() => Some(math::NAN),
        E::EBoolean(e) => Some(f64::from(e.value)),
        E::ENumber(e) => Some(e.value),
        // "+''" => "0"
        E::EString(e) if e.value.is_empty() => Some(0.0),
        // "+'1'" => "1"
        E::EString(e) => string_to_equivalent_number_value(e.value),
        _ => None,
    }
}

// Note: A regexp literal is source text, potentially invalid UTF-8.
pub fn to_string_without_side_effects(data: &E) -> Option<Vec<u8>> {
    let bytes: &[u8] = match data {
        E::ENull(_) => b"null",
        E::EUndefined(_) => b"undefined",
        E::EBoolean(e) => {
            if e.value {
                b"true"
            } else {
                b"false"
            }
        }
        // Only do this if there is no radix
        E::EBigInt(e) if e.value.len() < 2 || !e.value.starts_with('0') => e.value.as_bytes(),
        E::ENumber(e) => return try_to_string_on_number_safely(e.value, 10).map(String::into_bytes),
        E::ERegExp(e) => e.value,
        // This is dumb but some JavaScript obfuscators use this to generate string literals
        E::EDot(e) if e.name == "constructor" => match e.target.data {
            E::EString(_) => b"function String() { [native code] }",
            E::ERegExp(_) => b"function RegExp() { [native code] }",
            _ => return None,
        },
        _ => return None,
    };
    Some(bytes.to_vec())
}

fn extract_numeric_value(data: &E) -> Option<f64> {
    match data {
        E::EAnnotation(e) => extract_numeric_value(&e.value.data),
        E::EInlinedEnum(e) => extract_numeric_value(&e.value.data),
        E::ENumber(e) => Some(e.value),
        _ => None,
    }
}

fn extract_numeric_values(left: &Expr, right: &Expr) -> Option<(f64, f64)> {
    Some((extract_numeric_value(&left.data)?, extract_numeric_value(&right.data)?))
}

fn extract_string_value<'a>(data: &E<'a>) -> Option<&'a [u16]> {
    match data {
        E::EAnnotation(e) => extract_string_value(&e.value.data),
        E::EInlinedEnum(e) => extract_string_value(&e.value.data),
        E::EString(e) => Some(e.value),
        _ => None,
    }
}

fn extract_string_values<'a>(left: &Expr<'a>, right: &Expr<'a>) -> Option<(&'a [u16], &'a [u16])> {
    Some((extract_string_value(&left.data)?, extract_string_value(&right.data)?))
}

fn string_compare_ucs2(a: &[u16], b: &[u16]) -> isize {
    for (&x, &y) in a.iter().zip(b) {
        let delta = x as isize - y as isize;
        if delta != 0 {
            return delta;
        }
    }
    a.len() as isize - b.len() as isize
}

fn approximate_printed_int_char_count(int_value: f64) -> isize {
    // Note: Saturating float conversion matches Go on arm64 for infinity and NaN.
    let digits = math::log10(int_value.abs()).floor().max(0.0) as isize;
    digits.wrapping_add(1).wrapping_add(isize::from(int_value < 0.0))
}

pub fn should_fold_binary_operator_when_minifying(binary: &EBinary) -> bool {
    let numbers = || extract_numeric_values(&binary.left, &binary.right);
    let small_integers =
        |max: f64| numbers().is_some_and(|(l, r)| l == l.trunc() && l.abs() <= max && r == r.trunc() && r.abs() <= max);
    match binary.op {
        // Equality tests should always result in smaller code when folded
        BinOpLooseEq | BinOpLooseNe | BinOpStrictEq | BinOpStrictNe
        // Minification always folds right signed shift operations since they are
        // unlikely to result in larger output. Note: ">>>" could result in
        // bigger output such as "-1 >>> 0" becoming "4294967295".
        | BinOpShr
        // Minification always folds the following bitwise operations since they
        // are unlikely to result in larger output.
        | BinOpBitwiseAnd | BinOpBitwiseOr | BinOpBitwiseXor | BinOpLt | BinOpGt | BinOpLe | BinOpGe => true,

        BinOpAdd => {
            // Addition of small-ish integers can definitely be folded without issues
            // "1 + 2" => "3"
            if small_integers(u32::MAX as f64) {
                return true;
            }
            // String addition should pretty much always be more compact when folded
            extract_string_values(&binary.left, &binary.right).is_some()
        }
        // Subtraction of small-ish integers can definitely be folded without issues
        // "3 - 1" => "2"
        BinOpSub => small_integers(u32::MAX as f64),
        // Allow multiplication of small-ish integers to be folded
        // "1 * 2" => "3"
        BinOpMul => small_integers(255.0),
        // "0/0" => "NaN"
        // "1/0" => "Infinity"
        // "1/-0" => "-Infinity"
        BinOpDiv => numbers().is_some_and(|(_, right)| right == 0.0),
        BinOpShl | BinOpUShr => {
            let Some((left, right)) = numbers() else { return false; };
            let left_len = approximate_printed_int_char_count(left);
            let right_len = approximate_printed_int_char_count(right);
            let shift = to_uint32(right) & 31;
            let (result, op_len) = if binary.op == BinOpShl {
                // "1 << 3" => "8"
                // "1 << 24" => "1 << 24" (since "1<<24" is shorter than "16777216")
                (f64::from(to_int32(left) << shift), 2)
            } else {
                // "10 >>> 1" => "5"
                // "-1 >>> 0" => "-1 >>> 0" (since "-1>>>0" is shorter than "4294967295")
                (f64::from(to_uint32(left) >> shift), 3)
            };
            approximate_printed_int_char_count(result) <= left_len.wrapping_add(op_len).wrapping_add(right_len)
        }
        BinOpLogicalAnd | BinOpLogicalOr | BinOpNullishCoalescing => is_primitive_literal(&binary.left.data),
        _ => false,
    }
}

// This function intentionally avoids mutating the input AST so it can be
// called after the AST has been frozen (i.e. after parsing ends).
// Note: Only take operands from "e" on success. An unsuccessful fold leaves it intact.
pub fn fold_binary_operator<'a>(alloc: Alloc<'a>, loc: Loc, e: &mut EBinary<'a>) -> Option<Expr<'a>> {
    if matches!(e.op, BinOpLogicalAnd | BinOpLogicalOr | BinOpNullishCoalescing) {
        let (value, effects) = if e.op == BinOpNullishCoalescing {
            to_null_or_undefined_with_side_effects(&e.left.data)?
        } else {
            to_boolean_with_side_effects(&e.left.data)?
        };
        if value == (e.op == BinOpLogicalOr) {
            return Some(e.left.take());
        }
        return (effects == NoSideEffects).then(|| e.right.take());
    }
    let boolean = |value| Some(Expr { loc, data: E::EBoolean(EBoolean { value }) });
    if let Some((left, right)) = extract_numeric_values(&e.left, &e.right) {
        let value = match e.op {
            BinOpAdd => left + right,
            BinOpSub => left - right,
            BinOpMul => left * right,
            BinOpDiv => left / right,
            BinOpRem => math::modulo(left, right),
            BinOpPow => math::pow(left, right),
            BinOpShl => f64::from(to_int32(left) << (to_uint32(right) & 31)),
            BinOpShr => f64::from(to_int32(left) >> (to_uint32(right) & 31)),
            BinOpUShr => f64::from(to_uint32(left) >> (to_uint32(right) & 31)),
            BinOpBitwiseAnd => f64::from(to_int32(left) & to_int32(right)),
            BinOpBitwiseOr => f64::from(to_int32(left) | to_int32(right)),
            BinOpBitwiseXor => f64::from(to_int32(left) ^ to_int32(right)),
            BinOpLt => return boolean(left < right),
            BinOpGt => return boolean(left > right),
            BinOpLe => return boolean(left <= right),
            BinOpGe => return boolean(left >= right),
            BinOpLooseEq | BinOpStrictEq => return boolean(left == right),
            BinOpLooseNe | BinOpStrictNe => return boolean(left != right),
            _ => return None,
        };
        return Some(Expr { loc, data: E::ENumber(ENumber { value }) });
    }
    let (left, right) = extract_string_values(&e.left, &e.right)?;
    match e.op {
        BinOpAdd => Some(string(alloc, loc, join_strings(alloc, left, right))),
        BinOpLt => boolean(string_compare_ucs2(left, right) < 0),
        BinOpGt => boolean(string_compare_ucs2(left, right) > 0),
        BinOpLe => boolean(string_compare_ucs2(left, right) <= 0),
        BinOpGe => boolean(string_compare_ucs2(left, right) >= 0),
        BinOpLooseEq | BinOpStrictEq => boolean(string_compare_ucs2(left, right) == 0),
        BinOpLooseNe | BinOpStrictNe => boolean(string_compare_ucs2(left, right) != 0),
        _ => None,
    }
}

pub fn is_binary_null_and_undefined<'e, 'a>(
    left: &'e Expr<'a>,
    right: &'e Expr<'a>,
    op: OpCode,
) -> Option<(&'e Expr<'a>, &'e Expr<'a>)> {
    let (E::EBinary(a), E::EBinary(b)) = (&left.data, &right.data) else {
        return None;
    };
    if a.op != op || b.op != op {
        return None;
    }
    // Detect when the identifier comes second and flip the order of our checks
    fn parts<'e, 'a>(e: &'e EBinary<'a>) -> Option<(Ref, &'e E<'a>)> {
        match (&e.left.data, &e.right.data) {
            (eq, E::EIdentifier(id)) | (E::EIdentifier(id), eq) => Some((id.r#ref, eq)),
            _ => None,
        }
    }
    let (id_a, eq_a) = parts(a)?;
    let (id_b, eq_b) = parts(b)?;
    if id_a != id_b {
        return None;
    }
    match (eq_a, eq_b) {
        // "a === null || a === void 0"
        (E::ENull(_), E::EUndefined(_)) => Some((&a.left, &a.right)),
        // "a === void 0 || a === null"
        (E::EUndefined(_), E::ENull(_)) => Some((&b.left, &b.right)),
        _ => None,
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

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum EqualityKind {
    #[default]
    LooseEquality,
    StrictEquality,
}
pub use EqualityKind::*;

// Returns "equal, ok". If "ok" is false, then nothing is known about the two
// values. If "ok" is true, the equality or inequality of the two values is
// stored in "equal".
pub fn check_equality_if_no_side_effects(left: &E, right: &E, kind: EqualityKind) -> Option<bool> {
    if let E::EInlinedEnum(r) = right {
        return check_equality_if_no_side_effects(left, &r.value.data, kind);
    }
    match left {
        E::EInlinedEnum(l) => check_equality_if_no_side_effects(&l.value.data, right, kind),
        E::ENull(_) => match right {
            // "null === null" is true
            E::ENull(_) => Some(true),
            // "null == undefined" is true
            // "null === undefined" is false
            E::EUndefined(_) => Some(kind == LooseEquality),
            // "null == (not null or undefined)" is false
            _ => is_primitive_literal(right).then_some(false),
        },
        E::EUndefined(_) => match right {
            // "undefined === undefined" is true
            E::EUndefined(_) => Some(true),
            // "undefined == null" is true
            // "undefined === null" is false
            E::ENull(_) => Some(kind == LooseEquality),
            // "undefined == (not null or undefined)" is false
            _ => is_primitive_literal(right).then_some(false),
        },
        E::EBoolean(l) => match right {
            // "false === false" is true
            // "false === true" is false
            E::EBoolean(r) => Some(l.value == r.value),
            // "true == 1" is true
            // "false == 0" is true
            // "true === 1" is false
            // "false === 0" is false
            E::ENumber(r) => Some(kind == LooseEquality && r.value == f64::from(l.value)),
            // "(not null or undefined) == undefined" is false
            E::ENull(_) | E::EUndefined(_) => Some(false),
            // "boolean === (not boolean)" is false
            _ => (kind == StrictEquality && is_primitive_literal(right)).then_some(false),
        },
        E::ENumber(l) => match right {
            // "0 === 0" is true
            // "0 === 1" is false
            E::ENumber(r) => Some(l.value == r.value),
            // "1 == true" is true
            // "0 == false" is true
            // "1 === true" is false
            // "0 === false" is false
            E::EBoolean(r) => Some(kind == LooseEquality && l.value == f64::from(r.value)),
            // "(not null or undefined) == undefined" is false
            E::ENull(_) | E::EUndefined(_) => Some(false),
            // "number === (not number)" is false
            _ => (kind == StrictEquality && is_primitive_literal(right)).then_some(false),
        },
        E::EBigInt(l) => match right {
            // "0n === 0n" is true
            // "0n === 1n" is false
            E::EBigInt(r) => check_equality_big_int(l.value, r.value),
            // "(not null or undefined) == undefined" is false
            E::ENull(_) | E::EUndefined(_) => Some(false),
            // "bigint === (not bigint)" is false
            _ => (kind == StrictEquality && is_primitive_literal(right)).then_some(false),
        },
        E::EString(l) => match right {
            // "'a' === 'a'" is true
            // "'a' === 'b'" is false
            E::EString(r) => Some(helpers::utf16_equals_utf16(l.value, r.value)),
            // "(not null or undefined) == undefined" is false
            E::ENull(_) | E::EUndefined(_) => Some(false),
            // "string === (not string)" is false
            _ => (kind == StrictEquality && is_primitive_literal(right)).then_some(false),
        },
        _ => None,
    }
}

pub fn values_look_the_same(left: &E, right: &E) -> bool {
    if let E::EInlinedEnum(b) = right {
        return values_look_the_same(left, &b.value.data);
    }
    match (left, right) {
        (E::EInlinedEnum(a), _) => values_look_the_same(&a.value.data, right),
        (E::EIdentifier(a), E::EIdentifier(b)) => a.r#ref == b.r#ref,
        (E::EDot(a), E::EDot(b)) => {
            a.has_same_flags_as(b) && a.name == b.name && values_look_the_same(&a.target.data, &b.target.data)
        }
        (E::EIndex(a), E::EIndex(b)) => {
            a.has_same_flags_as(b)
                && values_look_the_same(&a.target.data, &b.target.data)
                && values_look_the_same(&a.index.data, &b.index.data)
        }
        (E::EIf(a), E::EIf(b)) => {
            values_look_the_same(&a.test.data, &b.test.data)
                && values_look_the_same(&a.yes.data, &b.yes.data)
                && values_look_the_same(&a.no.data, &b.no.data)
        }
        (E::EUnary(a), E::EUnary(b)) => a.op == b.op && values_look_the_same(&a.value.data, &b.value.data),
        (E::EBinary(a), E::EBinary(b)) => {
            a.op == b.op
                && values_look_the_same(&a.left.data, &b.left.data)
                && values_look_the_same(&a.right.data, &b.right.data)
        }
        (E::ECall(a), E::ECall(b)) => {
            a.has_same_flags_as(b)
                && a.args.len() == b.args.len()
                && values_look_the_same(&a.target.data, &b.target.data)
                && a.args.iter().zip(&b.args).all(|(x, y)| values_look_the_same(&x.data, &y.data))
        }
        // Special-case to distinguish between negative an non-negative zero when mangling
        // "a ? -0 : 0" => "a ? -0 : 0"
        // https://developer.mozilla.org/en-US/docs/Web/JavaScript/Equality_comparisons_and_sameness
        (E::ENumber(a), E::ENumber(b))
            if a.value == 0.0 && b.value == 0.0 && a.value.is_sign_negative() != b.value.is_sign_negative() =>
        {
            false
        }
        _ => check_equality_if_no_side_effects(left, right, StrictEquality) == Some(true),
    }
}

pub fn try_to_insert_optional_chain(test: &Expr, expr: &mut Expr) -> bool {
    let (target, chain) = match &mut expr.data {
        E::EDot(e) => {
            let e = &mut **e;
            (&mut e.target, &mut e.optional_chain)
        }
        E::EIndex(e) => {
            let e = &mut **e;
            (&mut e.target, &mut e.optional_chain)
        }
        E::ECall(e) => {
            let e = &mut **e;
            (&mut e.target, &mut e.optional_chain)
        }
        _ => return false,
    };
    if values_look_the_same(&test.data, &target.data) {
        *chain = OptionalChainStart;
        return true;
    }
    if try_to_insert_optional_chain(test, target) {
        if *chain == OptionalChainNone {
            *chain = OptionalChainContinue;
        }
        return true;
    }
    false
}

fn join_strings<'a>(alloc: Alloc<'a>, a: &[u16], b: &[u16]) -> &'a [u16] {
    alloc.slice_from_iter((0..a.len() + b.len()).map(|i| if i < a.len() { a[i] } else { b[i - a.len()] }))
}

// String concatenation with numbers is required by the TypeScript compiler for
// "constant expression" handling in enums. However, we don't want to introduce
// correctness bugs by accidentally stringifying a number differently than how
// a real JavaScript VM would do it. So we are conservative and we only do this
// when we know it'll be the same result.
pub fn try_to_string_on_number_safely(n: f64, radix: isize) -> Option<String> {
    let i = n as i32;
    if f64::from(i) == n {
        return Some(go_std::strconv::format_int(i64::from(i), radix));
    }
    if n.is_nan() {
        return Some("NaN".into());
    }
    if n == f64::INFINITY {
        return Some("Infinity".into());
    }
    if n == f64::NEG_INFINITY {
        return Some("-Infinity".into());
    }
    None
}

// Note: We don't know if this is string addition yet at this point
// Note: Store converted literals in scratch space so a failed fold can
// return the original inputs without copying either subtree.
fn fold_addition_pre_process<'e, 'a>(
    alloc: Alloc<'a>,
    expr: &'e mut Expr<'a>,
    scratch: &'e mut Expr<'a>,
) -> &'e mut Expr<'a> {
    // "See through" inline enum constants
    if matches!(expr.data, E::EInlinedEnum(_)) {
        let E::EInlinedEnum(e) = &mut expr.data else { unreachable!() };
        return &mut e.value;
    }
    let bytes = match &expr.data {
        E::EArray(e) => {
            // "[] + x" => "'' + x"
            // "[1,2] + x" => "'1,2' + x"
            let mut bytes = Vec::new();
            for (i, item) in e.items.iter().enumerate() {
                if i != 0 {
                    bytes.push(b',');
                }
                match &item.data {
                    E::EUndefined(_) | E::ENull(_) => {}
                    E::EString(s) => bytes.extend(helpers::utf16_to_string(s.value)),
                    data => {
                        let Some(s) = to_string_without_side_effects(data) else {
                            return expr;
                        };
                        bytes.extend(helpers::utf16_to_string(&helpers::string_to_utf16(&s)));
                    }
                }
            }
            bytes
        }
        // "{} + x" => "'[object Object]' + x"
        E::EObject(e) if e.properties.is_empty() => b"[object Object]".to_vec(),
        _ => return expr,
    };
    *scratch = string(alloc, expr.loc, alloc.slice(&helpers::string_to_utf16(&bytes)));
    scratch
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum StringAdditionKind {
    #[default]
    StringAdditionNormal,
    StringAdditionWithNestedLeft,
}
pub use StringAdditionKind::*;

// This function intentionally avoids mutating the input AST so it can be
// called after the AST has been frozen (i.e. after parsing ends).
pub fn fold_string_addition<'a>(
    alloc: Alloc<'a>,
    left: &mut Expr<'a>,
    right: &mut Expr<'a>,
    kind: StringAdditionKind,
) -> Option<Expr<'a>> {
    let mut l_temp = Expr::default();
    let mut r_temp = Expr::default();
    let mut left = fold_addition_pre_process(alloc, left, &mut l_temp);
    let mut right = fold_addition_pre_process(alloc, right, &mut r_temp);
    let mut l_string;
    let mut r_string;

    // Transforming the left operand into a string is not safe if it comes from
    // a nested AST node. The following transforms are invalid:
    //
    //   "0 + 1 + 'x'" => "0 + '1x'"
    //   "0 + 1 + `${x}`" => "0 + `1${x}`"
    //
    if kind != StringAdditionWithNestedLeft && matches!(right.data, E::EString(_) | E::ETemplate(_)) {
        if let Some(s) = to_string_without_side_effects(&left.data) {
            l_string = string(alloc, left.loc, alloc.slice(&helpers::string_to_utf16(&s)));
            left = &mut l_string;
        }
    }

    // "'x' + 0" => "'x' + '0'"
    // "`${x}` + 0" => "`${x}` + '0'"
    if matches!(left.data, E::EString(_)) || matches!(&left.data, E::ETemplate(t) if t.tag_or_nil.is_none()) {
        if let Some(s) = to_string_without_side_effects(&right.data) {
            r_string = string(alloc, right.loc, alloc.slice(&helpers::string_to_utf16(&s)));
            right = &mut r_string;
        }
    }

    let loc = left.loc;
    match &mut left.data {
        E::EString(l) => match &mut right.data {
            E::EString(r) => {
                // "'x' + 'y'" => "'xy'"
                return Some(Expr {
                    loc,
                    data: E::EString(alloc.new_box(EString {
                        value: join_strings(alloc, l.value, r.value),
                        prefer_template: l.prefer_template || r.prefer_template,
                        ..Default::default()
                    })),
                });
            }
            E::ETemplate(r) if r.tag_or_nil.is_none() => {
                // "'x' + `y${z}`" => "`xy${z}`"
                return Some(Expr {
                    loc,
                    data: E::ETemplate(alloc.new_box(ETemplate {
                        head_loc: loc,
                        head_cooked: join_strings(alloc, l.value, r.head_cooked),
                        parts: std::mem::take(&mut r.parts),
                        ..Default::default()
                    })),
                });
            }
            // "'' + typeof x" => "typeof x"
            data if l.value.is_empty() && known_primitive_type(data) == PrimitiveString => return Some(right.take()),
            _ => {}
        },
        E::ETemplate(l) if l.tag_or_nil.is_none() => {
            let (suffix, more) = match &mut right.data {
                // "`${x}y` + 'z'" => "`${x}yz`"
                E::EString(r) => (r.value, None),
                // "`${a}b` + `x${y}`" => "`${a}bx${y}`"
                E::ETemplate(r) if r.tag_or_nil.is_none() => (r.head_cooked, Some(std::mem::take(&mut r.parts))),
                _ => return None,
            };
            let mut head_cooked = l.head_cooked;
            let mut parts = std::mem::take(&mut l.parts);
            if let Some(last) = parts.last_mut() {
                last.tail_cooked = join_strings(alloc, last.tail_cooked, suffix);
            } else {
                head_cooked = join_strings(alloc, head_cooked, suffix);
            }
            if let Some(more) = more {
                for part in more {
                    parts.push(alloc, part);
                }
            }
            return Some(Expr {
                loc,
                data: E::ETemplate(alloc.new_box(ETemplate {
                    head_loc: l.head_loc,
                    head_cooked,
                    parts,
                    ..Default::default()
                })),
            });
        }
        _ => {}
    }
    // "typeof x + ''" => "typeof x"
    if matches!(&right.data, E::EString(r) if r.value.is_empty()) && known_primitive_type(&left.data) == PrimitiveString
    {
        return Some(left.take());
    }
    None
}

// "`a${'b'}c`" => "`abc`"
//
// This function intentionally avoids mutating the input AST so it can be
// called after the AST has been frozen (i.e. after parsing ends).
pub fn inline_primitives_into_template<'a>(alloc: Alloc<'a>, loc: Loc, e: arena::Box<'a, ETemplate<'a>>) -> Expr<'a> {
    // Can't inline strings if there's a custom template tag
    if e.tag_or_nil.is_some() {
        return Expr { loc, data: E::ETemplate(e) };
    }

    let e = e.into_inner();
    let mut head_cooked = e.head_cooked;
    let mut parts: arena::Vec<'a, TemplatePart<'a>> = alloc.vec_with_capacity(e.parts.len());
    // Note: Accumulate adjacent text before allocating an immutable arena
    // slice. Repeatedly appending to a frozen slice would take quadratic space.
    let mut pending = Vec::new();
    for mut part in e.parts {
        if let E::EInlinedEnum(value) = &mut part.value.data {
            part.value = value.value.take();
        }
        if let Some(bytes) = to_string_without_side_effects(&part.value.data) {
            pending.extend(helpers::string_to_utf16(&bytes));
        } else if let E::EString(s) = &part.value.data {
            pending.extend_from_slice(s.value);
        } else {
            if !pending.is_empty() {
                let dest = parts.last_mut().map_or(&mut head_cooked, |prev| &mut prev.tail_cooked);
                *dest = join_strings(alloc, dest, &pending);
                pending.clear();
            }
            parts.push(alloc, part);
            continue;
        }
        pending.extend_from_slice(part.tail_cooked);
    }
    if !pending.is_empty() {
        let dest = parts.last_mut().map_or(&mut head_cooked, |prev| &mut prev.tail_cooked);
        *dest = join_strings(alloc, dest, &pending);
    }

    // Become a plain string if there are no substitutions
    if parts.is_empty() {
        return Expr {
            loc,
            data: E::EString(alloc.new_box(EString {
                value: head_cooked,
                prefer_template: true,
                ..Default::default()
            })),
        };
    }
    Expr {
        loc,
        data: E::ETemplate(alloc.new_box(ETemplate { head_loc: e.head_loc, head_cooked, parts, ..Default::default() })),
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum SideEffects {
    #[default]
    CouldHaveSideEffects,
    NoSideEffects,
}
pub use SideEffects::*;

pub fn to_null_or_undefined_with_side_effects(data: &E) -> Option<(bool, SideEffects)> {
    match data {
        E::EAnnotation(e) => {
            let (value, effects) = to_null_or_undefined_with_side_effects(&e.value.data)?;
            Some((value, if e.flags.has(CAN_BE_REMOVED_IF_UNUSED_FLAG) { NoSideEffects } else { effects }))
        }
        E::EInlinedEnum(e) => to_null_or_undefined_with_side_effects(&e.value.data),
        // Never null or undefined
        E::EBoolean(_)
        | E::ENumber(_)
        | E::EString(_)
        | E::ERegExp(_)
        | E::EFunction(_)
        | E::EArrow(_)
        | E::EBigInt(_) => Some((false, NoSideEffects)),
        // Never null or undefined
        E::EObject(_) | E::EArray(_) | E::EClass(_) => Some((false, CouldHaveSideEffects)),
        // Always null or undefined
        E::ENull(_) | E::EUndefined(_) => Some((true, NoSideEffects)),
        E::EUnary(e) => match e.op {
            // Always number or bigint
            UnOpPos | UnOpNeg | UnOpCpl | UnOpPreDec | UnOpPreInc | UnOpPostDec | UnOpPostInc
            // Always boolean
            | UnOpNot | UnOpDelete => Some((false, CouldHaveSideEffects)),
            // Always boolean
            UnOpTypeof => {
                // Expressions such as "typeof x" never have any side effects
                Some((false, if e.was_originally_typeof_identifier { NoSideEffects } else { CouldHaveSideEffects }))
            }
            // Always undefined
            UnOpVoid => Some((true, CouldHaveSideEffects)),
            _ => None,
        },
        E::EBinary(e) => match e.op {
            // Always string or number or bigint
            BinOpAdd | BinOpAddAssign
            // Always number or bigint
            | BinOpSub | BinOpMul | BinOpDiv | BinOpRem | BinOpPow
            | BinOpSubAssign | BinOpMulAssign | BinOpDivAssign | BinOpRemAssign | BinOpPowAssign
            | BinOpShl | BinOpShr | BinOpUShr | BinOpShlAssign | BinOpShrAssign | BinOpUShrAssign
            | BinOpBitwiseOr | BinOpBitwiseAnd | BinOpBitwiseXor
            | BinOpBitwiseOrAssign | BinOpBitwiseAndAssign | BinOpBitwiseXorAssign
            // Always boolean
            | BinOpLt | BinOpLe | BinOpGt | BinOpGe | BinOpIn | BinOpInstanceof
            | BinOpLooseEq | BinOpLooseNe | BinOpStrictEq | BinOpStrictNe => Some((false, CouldHaveSideEffects)),
            BinOpComma => Some((to_null_or_undefined_with_side_effects(&e.right.data)?.0, CouldHaveSideEffects)),
            _ => None,
        },
        _ => None,
    }
}

pub fn to_boolean_with_side_effects(data: &E) -> Option<(bool, SideEffects)> {
    match data {
        E::EAnnotation(e) => {
            let (value, effects) = to_boolean_with_side_effects(&e.value.data)?;
            Some((value, if e.flags.has(CAN_BE_REMOVED_IF_UNUSED_FLAG) { NoSideEffects } else { effects }))
        }
        E::EInlinedEnum(e) => to_boolean_with_side_effects(&e.value.data),
        E::ENull(_) | E::EUndefined(_) => Some((false, NoSideEffects)),
        E::EBoolean(e) => Some((e.value, NoSideEffects)),
        E::ENumber(e) => Some((e.value != 0.0 && !e.value.is_nan(), NoSideEffects)),
        E::EBigInt(e) => Some((!check_equality_big_int(e.value, "0")?, NoSideEffects)),
        E::EString(e) => Some((!e.value.is_empty(), NoSideEffects)),
        E::EFunction(_) | E::EArrow(_) | E::ERegExp(_) => Some((true, NoSideEffects)),
        E::EObject(_) | E::EArray(_) | E::EClass(_) => Some((true, CouldHaveSideEffects)),
        E::EUnary(e) => match e.op {
            UnOpVoid => Some((false, CouldHaveSideEffects)),
            UnOpTypeof => {
                // Never an empty string
                // Expressions such as "typeof x" never have any side effects
                Some((true, if e.was_originally_typeof_identifier { NoSideEffects } else { CouldHaveSideEffects }))
            }
            UnOpNot => {
                let (value, effects) = to_boolean_with_side_effects(&e.value.data)?;
                Some((!value, effects))
            }
            _ => None,
        },
        E::EBinary(e) => match e.op {
            // "anything || truthy" is truthy
            // "anything && falsy" is falsy
            // "anything, truthy/falsy" is truthy/falsy
            BinOpLogicalOr | BinOpLogicalAnd | BinOpComma => {
                let (value, _) = to_boolean_with_side_effects(&e.right.data)?;
                (e.op == BinOpComma || value == (e.op == BinOpLogicalOr)).then_some((value, CouldHaveSideEffects))
            }
            _ => None,
        },
        _ => None,
    }
}

impl HelperContext<'_> {
    // Simplify syntax when we know it's used inside a boolean context
    //
    // This function intentionally avoids mutating the input AST so it can be
    // called after the AST has been frozen (i.e. after parsing ends).
    pub fn simplify_boolean_expr<'a>(self, alloc: Alloc<'a>, mut expr: Expr<'a>) -> Expr<'a> {
        self.simplify_boolean_in_place(alloc, &mut expr);
        expr
    }

    // Note: Report whether Go would have allocated a new node, even when
    // the value (e.g. a boolean literal) remains the same.
    fn simplify_boolean_in_place<'a>(self, alloc: Alloc<'a>, expr: &mut Expr<'a>) -> bool {
        match &mut expr.data {
            E::EUnary(e) => {
                if e.op == UnOpNot {
                    // "!!a" => "a"
                    if let E::EUnary(inner) = &mut e.value.data {
                        if inner.op == UnOpNot {
                            *expr = self.simplify_boolean_expr(alloc, inner.value.take());
                            return true;
                        }
                    }
                    // "!!!a" => "!a"
                    **e = EUnary {
                        op: UnOpNot,
                        value: self.simplify_boolean_expr(alloc, e.value.take()),
                        ..Default::default()
                    };
                    return true;
                }
            }
            E::EBinary(e) => match e.op {
                BinOpStrictEq | BinOpStrictNe | BinOpLooseEq | BinOpLooseNe => {
                    if extract_numeric_value(&e.right.data) == Some(0.0) && is_int32_or_uint32(&e.left.data) {
                        // If the left is guaranteed to be an integer (e.g. not NaN,
                        // Infinity, or a non-numeric value) then a test against zero
                        // in a boolean context is unnecessary because the value is
                        // only truthy if it's not zero.
                        *expr = if matches!(e.op, BinOpStrictNe | BinOpLooseNe) {
                            // "if ((a >>> b) !== 0)" => "if (a >>> b)"
                            e.left.take()
                        } else {
                            // "if ((a >>> b) === 0)" => "if (!(a >>> b))"
                            not(alloc, e.left.take())
                        };
                        return true;
                    }
                }
                BinOpLogicalAnd | BinOpLogicalOr => {
                    // "if (!!a && !!b)" => "if (a && b)"
                    // "if (!!a || !!b)" => "if (a || b)"
                    let left_changed = self.simplify_boolean_in_place(alloc, &mut e.left);
                    let right_changed = self.simplify_boolean_in_place(alloc, &mut e.right);
                    if to_boolean_with_side_effects(&e.right.data) == Some((e.op == BinOpLogicalAnd, NoSideEffects)) {
                        // "if (anything && truthyNoSideEffects)" => "if (anything)"
                        // "if (anything || falsyNoSideEffects)" => "if (anything)"
                        *expr = e.left.take();
                        return true;
                    }
                    if left_changed || right_changed {
                        e.is_parenthesized = false;
                        return true;
                    }
                }
                _ => {}
            },
            E::EIf(e) => {
                // "if (a ? !!b : !!c)" => "if (a ? b : c)"
                let yes_changed = self.simplify_boolean_in_place(alloc, &mut e.yes);
                let no_changed = self.simplify_boolean_in_place(alloc, &mut e.no);
                if let Some((boolean, NoSideEffects)) = to_boolean_with_side_effects(&e.yes.data) {
                    *expr = if boolean {
                        // "if (anything1 ? truthyNoSideEffects : anything2)" => "if (anything1 || anything2)"
                        join_with_left_associative_op(alloc, BinOpLogicalOr, e.test.take(), e.no.take())
                    } else {
                        // "if (anything1 ? falsyNoSideEffects : anything2)" => "if (!anything1 || anything2)"
                        join_with_left_associative_op(alloc, BinOpLogicalAnd, not(alloc, e.test.take()), e.no.take())
                    };
                    return true;
                }
                if let Some((boolean, NoSideEffects)) = to_boolean_with_side_effects(&e.no.data) {
                    *expr = if boolean {
                        // "if (anything1 ? anything2 : truthyNoSideEffects)" => "if (!anything1 || anything2)"
                        join_with_left_associative_op(alloc, BinOpLogicalOr, not(alloc, e.test.take()), e.yes.take())
                    } else {
                        // "if (anything1 ? anything2 : falsyNoSideEffects)" => "if (anything1 && anything2)"
                        join_with_left_associative_op(alloc, BinOpLogicalAnd, e.test.take(), e.yes.take())
                    };
                    return true;
                }
                return yes_changed || no_changed;
            }
            _ => {
                // "!![]" => "true"
                if let Some((value, effects)) = to_boolean_with_side_effects(&expr.data) {
                    if effects == NoSideEffects || self.expr_can_be_removed_if_unused(expr) {
                        expr.data = E::EBoolean(EBoolean { value });
                        return true;
                    }
                }
            }
        }
        false
    }
}

go_std::go_flags! {
    pub struct StmtsCanBeRemovedIfUnusedFlags(u8);

    const KEEP_EXPORT_CLAUSES = 1 << 0;
    const RETURN_CAN_BE_REMOVED_IF_UNUSED = 1 << 1;
}

impl HelperContext<'_> {
    pub fn stmts_can_be_removed_if_unused(self, stmts: &[Stmt], flags: StmtsCanBeRemovedIfUnusedFlags) -> bool {
        for stmt in stmts {
            match &stmt.data {
                // These never have side effects
                S::SFunction(_) | S::SEmpty(_) => {}
                // Let these be removed if they are unused. Note that we also need to
                // check if the imported file is marked as "sideEffects: false" before we
                // can remove a SImport statement. Otherwise the import must be kept for
                // its side effects.
                S::SImport(_) => {}
                S::SClass(s) => {
                    if !self.class_can_be_removed_if_unused(&s.class) {
                        return false;
                    }
                }
                S::SReturn(s) => {
                    if !flags.has(RETURN_CAN_BE_REMOVED_IF_UNUSED)
                        || s.value_or_nil.as_ref().is_some_and(|v| !self.expr_can_be_removed_if_unused(v))
                    {
                        return false;
                    }
                }
                S::SExpr(s) => {
                    // This statement was automatically generated when lowering a class
                    // or function that we were able to analyze as having no side effects
                    // before lowering. So we consider it to be removable. The assumption
                    // here is that we are seeing at least all of the statements from the
                    // class lowering operation all at once (although we may possibly be
                    // seeing even more statements than that). Since we're making a binary
                    // all-or-nothing decision about the side effects of these statements,
                    // we can safely consider these to be side-effect free because we
                    // aren't in danger of partially dropping some of the class setup code.
                    if !self.expr_can_be_removed_if_unused(&s.value)
                        && !s.is_from_class_or_fn_that_can_be_removed_if_unused
                    {
                        return false;
                    }
                }
                S::SLocal(s) => {
                    // "await" is a side effect because it affects code timing
                    if s.kind == LocalAwaitUsing {
                        return false;
                    }
                    for decl in &s.decls {
                        // Check that the bindings are side-effect free
                        match &decl.binding.data {
                            // An identifier binding has no side effects
                            B::BIdentifier(_) => {}
                            // Destructuring the initializer has no side effects if the
                            // initializer is an array, since we assume the iterator is then
                            // the built-in side-effect free array iterator.
                            B::BArray(binding)
                                if matches!(decl.value_or_nil.as_ref().map(|v| &v.data), Some(E::EArray(_))) =>
                            {
                                for item in &binding.items {
                                    if item
                                        .default_value_or_nil
                                        .as_ref()
                                        .is_some_and(|v| !self.expr_can_be_removed_if_unused(v))
                                    {
                                        return false;
                                    }
                                    // Right now we only handle an array pattern with identifier
                                    // bindings or with empty holes (i.e. "missing" elements)
                                    if !matches!(item.binding.data, B::BIdentifier(_) | B::BMissing(_)) {
                                        return false;
                                    }
                                }
                            }
                            // Consider anything else to potentially have side effects
                            _ => return false,
                        }
                        // Check that the initializer is side-effect free
                        if let Some(v) = &decl.value_or_nil {
                            if !self.expr_can_be_removed_if_unused(v) {
                                return false;
                            }
                            // "using" declarations are only side-effect free if they are initialized to null or undefined
                            if s.kind.is_using()
                                && !matches!(known_primitive_type(&v.data), PrimitiveNull | PrimitiveUndefined)
                            {
                                return false;
                            }
                        }
                    }
                }
                S::STry(s) => {
                    if !self.stmts_can_be_removed_if_unused(&s.block.stmts, Default::default())
                        || s.finally
                            .as_ref()
                            .is_some_and(|f| !self.stmts_can_be_removed_if_unused(&f.block.stmts, Default::default()))
                    {
                        return false;
                    }
                }
                // Exports are tracked separately, so this isn't necessary
                S::SExportFrom(_) => {}
                S::SExportClause(_) => {
                    if flags.has(KEEP_EXPORT_CLAUSES) {
                        return false;
                    }
                }
                S::SExportDefault(s) => match &s.value.data {
                    S::SExpr(s) => {
                        if !self.expr_can_be_removed_if_unused(&s.value) {
                            return false;
                        }
                    }
                    // These never have side effects
                    S::SFunction(_) => {}
                    S::SClass(s) => {
                        if !self.class_can_be_removed_if_unused(&s.class) {
                            return false;
                        }
                    }
                    _ => panic!("Internal error"),
                },
                // Assume that all statements not explicitly special-cased here have side
                // effects, and cannot be removed even if unused
                _ => return false,
            }
        }
        true
    }

    pub fn class_can_be_removed_if_unused(self, class: &Class) -> bool {
        if !class.decorators.is_empty() {
            return false;
        }
        // Note: This check is incorrect. Extending a non-constructible object can
        // throw an error, which is a side effect:
        //
        //   async function x() {}
        //   class y extends x {}
        //
        // But refusing to tree-shake every class with a base class is not a useful
        // thing for a bundler to do. So we pretend that this edge case doesn't
        // exist. At the time of writing, both Rollup and Terser don't consider this
        // to be a side effect either.
        if class.extends_or_nil.as_ref().is_some_and(|v| !self.expr_can_be_removed_if_unused(v)) {
            return false;
        }
        for property in &class.properties {
            if property.kind == PropertyClassStaticBlock {
                let block = &property.class_static_block.as_ref().expect("Internal error").block;
                if !self.stmts_can_be_removed_if_unused(&block.stmts, Default::default()) {
                    return false;
                }
                continue;
            }
            if !property.decorators.is_empty() {
                return false;
            }
            if property.flags.has(PROPERTY_IS_COMPUTED)
                && !is_primitive_literal(&property.key.data)
                && !is_symbol_instance(&property.key.data)
            {
                return false;
            }
            if property.kind.is_method_definition() {
                if let Some(E::EFunction(f)) = property.value_or_nil.as_ref().map(|v| &v.data) {
                    if f.r#fn.args.iter().any(|arg| !arg.decorators.is_empty()) {
                        return false;
                    }
                }
            }
            if property.flags.has(PROPERTY_IS_STATIC) {
                if property.value_or_nil.as_ref().is_some_and(|v| !self.expr_can_be_removed_if_unused(v)) {
                    return false;
                }
                if property.initializer_or_nil.as_ref().is_some_and(|v| !self.expr_can_be_removed_if_unused(v)) {
                    return false;
                }
                // Legacy TypeScript static class fields are considered to have side
                // effects because they use assign semantics, not define semantics, and
                // that can trigger getters. For example:
                //
                //   class Foo {
                //     static set foo(x) { importantSideEffect(x) }
                //   }
                //   class Bar extends Foo {
                //     foo = 1
                //   }
                //
                // This happens in TypeScript when "useDefineForClassFields" is disabled
                // because TypeScript (and esbuild) transforms the above class into this:
                //
                //   class Foo {
                //     static set foo(x) { importantSideEffect(x); }
                //   }
                //   class Bar extends Foo {
                //   }
                //   Bar.foo = 1;
                //
                // Note that it's not possible to analyze the base class to determine that
                // these assignments are side-effect free. For example:
                //
                //   // Some code that already ran before your code
                //   Object.defineProperty(Object.prototype, 'foo', {
                //     set(x) { imporantSideEffect(x) }
                //   })
                //
                //   // Your code
                //   class Foo {
                //     static foo = 1
                //   }
                //
                if property.kind == PropertyField && !class.use_define_for_class_fields {
                    return false;
                }
            }
        }
        true
    }
}

impl HelperContext<'_> {
    pub fn expr_can_be_removed_if_unused(self, expr: &Expr) -> bool {
        let removable = |e: &Expr| self.expr_can_be_removed_if_unused(e);
        match &expr.data {
            E::EAnnotation(e) => e.flags.has(CAN_BE_REMOVED_IF_UNUSED_FLAG),
            E::EInlinedEnum(e) => removable(&e.value),
            E::ENull(_)
            | E::EUndefined(_)
            | E::EMissing(_)
            | E::EBoolean(_)
            | E::ENumber(_)
            | E::EBigInt(_)
            | E::EString(_)
            | E::EThis(_)
            | E::ERegExp(_)
            | E::EFunction(_)
            | E::EArrow(_)
            | E::EImportMeta(_) => true,
            E::EDot(e) => e.can_be_removed_if_unused,
            E::EClass(e) => self.class_can_be_removed_if_unused(&e.class),
            E::EIdentifier(e) => {
                if e.must_keep_due_to_with_stmt {
                    return false;
                }
                // Unbound identifiers cannot be removed because they can have side effects.
                // One possible side effect is throwing a ReferenceError if they don't exist.
                // Another one is a getter with side effects on the global object:
                //
                //   Object.defineProperty(globalThis, 'x', {
                //     get() {
                //       sideEffect();
                //     },
                //   });
                //
                // Be very careful about this possibility. It's tempting to treat all
                // identifier expressions as not having side effects but that's wrong. We
                // must make sure they have been declared by the code we are currently
                // compiling before we can tell that they have no side effects.
                //
                // Note that we currently ignore ReferenceErrors due to TDZ access. This is
                // incorrect but proper TDZ analysis is very complicated and would have to
                // be very conservative, which would inhibit a lot of optimizations of code
                // inside closures. This may need to be revisited if it proves problematic.
                e.can_be_removed_if_unused || !(self.is_unbound)(e.r#ref)
            }
            // References to an ES6 import item are always side-effect free in an
            // ECMAScript environment.
            //
            // They could technically have side effects if the imported module is a
            // CommonJS module and the import item was translated to a property access
            // (which esbuild's bundler does) and the property has a getter with side
            // effects.
            //
            // But this is very unlikely and respecting this edge case would mean
            // disabling tree shaking of all code that references an export from a
            // CommonJS module. It would also likely violate the expectations of some
            // developers because the code *looks* like it should be able to be tree
            // shaken.
            //
            // So we deliberately ignore this edge case and always treat import item
            // references as being side-effect free.
            E::EImportIdentifier(_) => true,
            E::EIf(e) => {
                removable(&e.test)
                    && (self.is_side_effect_free_unbound_identifier_ref(&e.yes, &e.test, true) || removable(&e.yes))
                    && (self.is_side_effect_free_unbound_identifier_ref(&e.no, &e.test, false) || removable(&e.no))
            }
            E::EArray(e) => e.items.iter().all(|item| match &item.data {
                // Spread of an inline array such as "[...[x]]" is side-effect free
                E::ESpread(spread) if matches!(spread.value.data, E::EArray(_)) => removable(&spread.value),
                _ => removable(item),
            }),
            E::EObject(e) => e.properties.iter().all(|property| {
                // The key must still be evaluated if it's computed or a spread
                property.kind != PropertySpread
                    && (!property.flags.has(PROPERTY_IS_COMPUTED)
                        || is_primitive_literal(&property.key.data)
                        || is_symbol_instance(&property.key.data))
                    && property.value_or_nil.as_ref().is_none_or(removable)
            }),
            // A call that has been marked "__PURE__" can be removed if all arguments
            // can be removed. The annotation causes us to ignore the target.
            E::ECall(e) => e.can_be_unwrapped_if_unused && e.args.iter().all(removable),
            // A constructor call that has been marked "__PURE__" can be removed if all
            // arguments can be removed. The annotation causes us to ignore the target.
            E::ENew(e) => e.can_be_unwrapped_if_unused && e.args.iter().all(removable),
            E::EUnary(e) => match e.op {
                // These operators must not have any type conversions that can execute code
                // such as "toString" or "valueOf". They must also never throw any exceptions.
                UnOpVoid | UnOpNot => removable(&e.value),
                // Consider negated bigints to have no side effects
                UnOpNeg => matches!(e.value.data, E::EBigInt(_)),
                // The "typeof" operator doesn't do any type conversions so it can be removed
                // if the result is unused and the operand has no side effects. However, it
                // has a special case where if the operand is an identifier expression such
                // as "typeof x" and "x" doesn't exist, no reference error is thrown so the
                // operation has no side effects.
                UnOpTypeof => {
                    // Expressions such as "typeof x" never have any side effects
                    (matches!(e.value.data, E::EIdentifier(_)) && e.was_originally_typeof_identifier)
                        || removable(&e.value)
                }
                _ => false,
            },
            E::EBinary(e) => match e.op {
                // These operators must not have any type conversions that can execute code
                // such as "toString" or "valueOf". They must also never throw any exceptions.
                BinOpStrictEq | BinOpStrictNe | BinOpComma | BinOpNullishCoalescing => {
                    removable(&e.left) && removable(&e.right)
                }
                // Special-case "||" to make sure "typeof x === 'undefined' || x" can be removed
                // Special-case "&&" to make sure "typeof x !== 'undefined' && x" can be removed
                BinOpLogicalOr | BinOpLogicalAnd => {
                    removable(&e.left)
                        && (self.is_side_effect_free_unbound_identifier_ref(&e.right, &e.left, e.op == BinOpLogicalAnd)
                            || removable(&e.right))
                }
                // For "==" and "!=", pretend the operator was actually "===" or "!==". If
                // we know that we can convert it to "==" or "!=", then we can consider the
                // operator itself to have no side effects. This matters because our mangle
                // logic will convert "typeof x === 'object'" into "typeof x == 'object'"
                // and since "typeof x === 'object'" is considered to be side-effect free,
                // we must also consider "typeof x == 'object'" to be side-effect free.
                BinOpLooseEq | BinOpLooseNe => {
                    can_change_strict_to_loose(&e.left, &e.right) && removable(&e.left) && removable(&e.right)
                }
                // Special-case "<" and ">" with string, number, or bigint arguments
                BinOpLt | BinOpGt | BinOpLe | BinOpGe => {
                    let left = known_primitive_type(&e.left.data);
                    matches!(left, PrimitiveString | PrimitiveNumber | PrimitiveBigInt)
                        && known_primitive_type(&e.right.data) == left
                        && removable(&e.left)
                        && removable(&e.right)
                }
                _ => false,
            },
            // A template can be removed if it has no tag and every value has no side
            // effects and results in some kind of primitive, since all primitives
            // have a "ToString" operation with no side effects.
            E::ETemplate(e) => {
                (e.tag_or_nil.is_none() || e.can_be_unwrapped_if_unused)
                    && e.parts.iter().all(|part| {
                        removable(&part.value) && known_primitive_type(&part.value.data) != PrimitiveUnknown
                    })
            }
            // Assume all other expression types have side effects and cannot be removed
            _ => false,
        }
    }

    fn is_side_effect_free_unbound_identifier_ref(
        self,
        value: &Expr,
        guard_condition: &Expr,
        is_yes_branch: bool,
    ) -> bool {
        let E::EIdentifier(id) = &value.data else {
            return false;
        };
        if !(self.is_unbound)(id.r#ref) {
            return false;
        }
        let E::EBinary(binary) = &guard_condition.data else {
            return false;
        };
        let flip = matches!(binary.left.data, E::EString(_));
        let (typeof_value, text) =
            if flip { (&binary.right.data, &binary.left.data) } else { (&binary.left.data, &binary.right.data) };
        let (E::EUnary(unary), E::EString(text)) = (typeof_value, text) else {
            return false;
        };
        if unary.op != UnOpTypeof || !unary.was_originally_typeof_identifier {
            return false;
        }
        if !matches!(&unary.value.data, E::EIdentifier(id2) if id2.r#ref == id.r#ref) {
            return false;
        }
        match binary.op {
            // Pattern match for "typeof x !== <string>"
            BinOpStrictEq | BinOpStrictNe | BinOpLooseEq | BinOpLooseNe => {
                // In "typeof x !== 'undefined' ? x : null", the reference to "x" is side-effect free
                // In "typeof x === 'object' ? x : null", the reference to "x" is side-effect free
                (helpers::utf16_equals_string(text.value, "undefined") == is_yes_branch)
                    == matches!(binary.op, BinOpStrictNe | BinOpLooseNe)
            }
            // Pattern match for "typeof x < <string>"
            BinOpLt | BinOpGt | BinOpLe | BinOpGe => {
                // In "typeof x < 'u' ? x : null", the reference to "x" is side-effect free
                // In "typeof x > 'u' ? x : null", the reference to "x" is side-effect free
                helpers::utf16_equals_string(text.value, "u")
                    && ((is_yes_branch != flip) == matches!(binary.op, BinOpLt | BinOpLe))
            }
            _ => false,
        }
    }
}

// Note: Keep the digit scan separate so its early exits can be tested
// independently of the round trip, which also rejects malformed input.
fn parse_decimal_integer(value: &[u16]) -> Option<i32> {
    let negative = value.len() > 1 && value[0] == b'-' as u16;
    let mut int_value = 0i32;
    for &c in &value[usize::from(negative)..] {
        if !(b'0' as u16..=b'9' as u16).contains(&c) {
            return None;
        }
        int_value = int_value.wrapping_mul(10).wrapping_add(i32::from(c) - i32::from(b'0'));
    }
    if negative {
        int_value = int_value.wrapping_neg();
    }
    (!value.is_empty()).then_some(int_value)
}

pub fn string_to_equivalent_number_value(value: &[u16]) -> Option<f64> {
    let int_value = parse_decimal_integer(value)?;
    if helpers::utf16_equals_string(value, go_std::strconv::format_int(i64::from(int_value), 10)) {
        return Some(f64::from(int_value));
    }
    None
}

// This function intentionally avoids mutating the input AST so it can be
// called after the AST has been frozen (i.e. after parsing ends).
pub fn inline_spreads_of_array_literals<'a>(
    alloc: Alloc<'a>,
    values: arena::Vec<'a, Expr<'a>>,
) -> arena::Vec<'a, Expr<'a>> {
    let mut results = alloc.vec_with_capacity(values.len());
    for mut value in values {
        if let E::ESpread(spread) = &mut value.data {
            if let E::EArray(array) = &mut spread.value.data {
                for mut item in std::mem::take(&mut array.items) {
                    if matches!(item.data, E::EMissing(_)) {
                        item.data = E::EUndefined(EUndefined);
                    }
                    results.push(alloc, item);
                }
                continue;
            }
        }
        results.push(alloc, value);
    }
    results
}

// This function intentionally avoids mutating the input AST so it can be
// called after the AST has been frozen (i.e. after parsing ends).
pub fn mangle_object_spread<'a>(
    alloc: Alloc<'a>,
    properties: arena::Vec<'a, Property<'a>>,
) -> arena::Vec<'a, Property<'a>> {
    let mut result = alloc.vec_with_capacity(properties.len());
    for mut property in properties {
        if property.kind == PropertySpread {
            match property.value_or_nil.as_mut().map(|v| &mut v.data) {
                // This value is ignored because it doesn't have any of its own properties
                Some(
                    E::EBoolean(_)
                    | E::ENull(_)
                    | E::EUndefined(_)
                    | E::ENumber(_)
                    | E::EBigInt(_)
                    | E::ERegExp(_)
                    | E::EFunction(_)
                    | E::EArrow(_),
                ) => continue,
                Some(E::EObject(v)) => {
                    let mut items = std::mem::take(&mut v.properties).into_iter();
                    while let Some(p) = items.next() {
                        // Getters are evaluated at iteration time. The property
                        // descriptor is not inlined into the caller. Since we are not
                        // evaluating code at compile time, just bail if we hit one
                        // and preserve the spread with the remaining properties.
                        let accessor = matches!(p.kind, PropertyGetter | PropertySetter);
                        // Also bail if we hit a verbatim "__proto__" key. This will
                        // actually set the prototype of the object being spread so
                        // inlining it is not correct.
                        let proto = p.kind == PropertyField
                            && !p.flags.has(PROPERTY_IS_COMPUTED)
                            && matches!(&p.key.data, E::EString(s) if helpers::utf16_equals_string(s.value, "__proto__"));
                        if accessor || proto {
                            // Don't mutate the original AST
                            v.properties = alloc.vec_from_iter(std::iter::once(p).chain(items));
                            result.push(alloc, property);
                            break;
                        }
                        result.push(alloc, p);
                    }
                    continue;
                }
                _ => {}
            }
        }
        result.push(alloc, property);
    }
    result
}

impl HelperContext<'_> {
    // This function intentionally avoids mutating the input AST so it can be
    // called after the AST has been frozen (i.e. after parsing ends).
    pub fn mangle_if_expr<'a>(
        self,
        alloc: Alloc<'a>,
        loc: Loc,
        mut e: EIf<'a>,
        unsupported_features: JSFeature,
    ) -> Expr<'a> {
        let EIf { test, yes, no } = &mut e;
        let conditional = |test, yes, no| Expr { loc, data: E::EIf(alloc.new_box(EIf { test, yes, no })) };
        let join = |op, left, right| join_with_left_associative_op(alloc, op, left, right);
        let comma = |left: Expr<'a>, right| binary(alloc, left.loc, BinOpComma, left, right);

        // "(a, b) ? c : d" => "a, b ? c : d"
        if let E::EBinary(c) = &mut test.data {
            if c.op == BinOpComma {
                let next = EIf { test: c.right.take(), yes: yes.take(), no: no.take() };
                return comma(c.left.take(), self.mangle_if_expr(alloc, next.test.loc, next, unsupported_features));
            }
        }

        // "!a ? b : c" => "a ? c : b"
        if let E::EUnary(unary) = &mut test.data {
            if unary.op == UnOpNot {
                *test = unary.value.take();
                std::mem::swap(yes, no);
            }
        }

        if values_look_the_same(&yes.data, &no.data) {
            // "/* @__PURE__ */ a() ? b : b" => "b"
            if self.expr_can_be_removed_if_unused(test) {
                return yes.take();
            }
            // "a ? b : b" => "a, b"
            return comma(test.take(), yes.take());
        }

        // "a ? true : false" => "!!a"
        // "a ? false : true" => "!a"
        if let (E::EBoolean(y), E::EBoolean(n)) = (&yes.data, &no.data) {
            if y.value && !n.value {
                return not(alloc, not(alloc, test.take()));
            }
            if !y.value && n.value {
                return not(alloc, test.take());
            }
        }

        if let E::EIdentifier(id) = &test.data {
            // "a ? a : b" => "a || b"
            if matches!(&yes.data, E::EIdentifier(id2) if id.r#ref==id2.r#ref) {
                return join(BinOpLogicalOr, test.take(), no.take());
            }
            // "a ? b : a" => "a && b"
            if matches!(&no.data, E::EIdentifier(id2) if id.r#ref==id2.r#ref) {
                return join(BinOpLogicalAnd, test.take(), yes.take());
            }
        }

        // "a ? b ? c : d : d" => "a && b ? c : d"
        if let E::EIf(y) = &mut yes.data {
            if values_look_the_same(&y.no.data, &no.data) {
                return conditional(join(BinOpLogicalAnd, test.take(), y.test.take()), y.yes.take(), no.take());
            }
        }

        // "a ? b : c ? b : d" => "a || c ? b : d"
        if let E::EIf(n) = &mut no.data {
            if values_look_the_same(&yes.data, &n.yes.data) {
                return conditional(join(BinOpLogicalOr, test.take(), n.test.take()), yes.take(), n.no.take());
            }
        }

        // "a ? c : (b, c)" => "(a || b), c"
        if let E::EBinary(c) = &mut no.data {
            if c.op == BinOpComma && values_look_the_same(&yes.data, &c.right.data) {
                return comma(join(BinOpLogicalOr, test.take(), c.left.take()), c.right.take());
            }
        }

        // "a ? (b, c) : c" => "(a && b), c"
        if let E::EBinary(c) = &mut yes.data {
            if c.op == BinOpComma && values_look_the_same(&c.right.data, &no.data) {
                return comma(join(BinOpLogicalAnd, test.take(), c.left.take()), c.right.take());
            }
        }

        // "a ? b || c : c" => "(a && b) || c"
        if let E::EBinary(b) = &mut yes.data {
            if b.op == BinOpLogicalOr && values_look_the_same(&b.right.data, &no.data) {
                return binary(
                    alloc,
                    loc,
                    BinOpLogicalOr,
                    join(BinOpLogicalAnd, test.take(), b.left.take()),
                    b.right.take(),
                );
            }
        }

        // "a ? c : b && c" => "(a || b) && c"
        if let E::EBinary(b) = &mut no.data {
            if b.op == BinOpLogicalAnd && values_look_the_same(&yes.data, &b.right.data) {
                return binary(
                    alloc,
                    loc,
                    BinOpLogicalAnd,
                    join(BinOpLogicalOr, test.take(), b.left.take()),
                    b.right.take(),
                );
            }
        }

        // "a ? b(c, d) : b(e, d)" => "b(a ? c : e, d)"
        if let (E::ECall(y), E::ECall(n)) = (&mut yes.data, &mut no.data) {
            if self.can_merge_calls(test, y, n) {
                let spread = matches!(y.args[0].data, E::ESpread(_));
                if spread == matches!(n.args[0].data, E::ESpread(_)) {
                    // "a ? b(...c) : b(...e)" => "b(...a ? c : e)"
                    // Don't mutate the original AST
                    // "a ? b(c) : b(e)" => "b(a ? c : e)"
                    let first = |arg: &mut Expr<'a>| match &mut arg.data {
                        E::ESpread(s) => s.value.take(),
                        _ => arg.take(),
                    };
                    let temp = EIf { test: test.take(), yes: first(&mut y.args[0]), no: first(&mut n.args[0]) };
                    let value = self.mangle_if_expr(alloc, loc, temp, unsupported_features);
                    y.args[0] =
                        if spread { Expr { loc, data: E::ESpread(alloc.new_box(ESpread { value })) } } else { value };
                    return Expr { loc, data: yes.take().data };
                }
            }
        }

        // Try using the "??" or "?." operators
        if let E::EBinary(b) = &mut test.data {
            let b = &mut **b;
            let check = match b.op {
                // "a == null ? _ : _"
                // "a != null ? _ : _"
                BinOpLooseEq | BinOpLooseNe if matches!(b.right.data, E::ENull(_)) => Some(&mut b.left),
                // "null == a ? _ : _"
                // "null != a ? _ : _"
                BinOpLooseEq | BinOpLooseNe if matches!(b.left.data, E::ENull(_)) => Some(&mut b.right),
                _ => None,
            };
            if let Some(check) = check.filter(|v| self.expr_can_be_removed_if_unused(v)) {
                let (when_null, when_non_null) = if b.op == BinOpLooseEq { (yes, no) } else { (no, yes) };
                // "a != null ? a : b" => "a ?? b"
                if !unsupported_features.has(compat::NULLISH_COALESCING)
                    && values_look_the_same(&check.data, &when_non_null.data)
                {
                    return join(BinOpNullishCoalescing, check.take(), when_null.take());
                }
                // "a != null ? a.b.c[d](e) : undefined" => "a?.b.c[d](e)"
                if !unsupported_features.has(compat::OPTIONAL_CHAIN)
                    && matches!(when_null.data, E::EUndefined(_))
                    && try_to_insert_optional_chain(check, when_non_null)
                {
                    return when_non_null.take();
                }
            }
        }

        // Don't mutate the original AST
        Expr { loc, data: E::EIf(alloc.new_box(e)) }
    }

    // Note: Test the first argument requirement separately. Identical calls
    // with no arguments are handled earlier by values_look_the_same.
    fn can_merge_calls(self, test: &Expr, y: &ECall, n: &ECall) -> bool {
        // Only do this if the condition can be reordered past the call target
        // without side effects. For example, if the test or the call target is
        // an unbound identifier, reordering could potentially mean evaluating
        // the code could throw a different ReferenceError.
        !y.args.is_empty()
            && y.args.len() == n.args.len()
            && y.has_same_flags_as(n)
            && values_look_the_same(&y.target.data, &n.target.data)
            && self.expr_can_be_removed_if_unused(test)
            && self.expr_can_be_removed_if_unused(&y.target)
            && y.args[1..].iter().zip(&n.args[1..]).all(|(a, b)| values_look_the_same(&a.data, &b.data))
    }
}

pub fn for_each_identifier_binding_in_decls(decls: &[Decl], callback: &mut impl FnMut(Loc, &BIdentifier)) {
    for decl in decls {
        for_each_identifier_binding(&decl.binding, callback);
    }
}

pub fn for_each_identifier_binding(binding: &Binding, callback: &mut impl FnMut(Loc, &BIdentifier)) {
    match &binding.data {
        B::BMissing(_) => {}
        B::BIdentifier(b) => callback(binding.loc, b),
        B::BArray(b) => {
            for item in &b.items {
                for_each_identifier_binding(&item.binding, callback);
            }
        }
        B::BObject(b) => {
            for property in &b.properties {
                for_each_identifier_binding(&property.value, callback);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merging_calls_requires_a_first_argument() {
        let arena = arena::Arena::new();
        let alloc = arena.alloc();
        let ctx = make_helper_context(&|_| false);
        let id = || Expr { data: E::EIdentifier(alloc.new_box(EIdentifier::default())), ..Default::default() };
        let call =
            |count| ECall { target: id(), args: alloc.vec_from_iter((0..count).map(|_| id())), ..Default::default() };
        for (a, b, expected) in [(0, 0, false), (0, 1, false), (1, 0, false), (1, 1, true), (2, 2, true)] {
            assert_eq!(ctx.can_merge_calls(&id(), &call(a), &call(b)), expected, "{a}, {b}");
        }
    }

    #[test]
    fn decimal_syntax_before_round_trip() {
        let parse = |s: &str| parse_decimal_integer(&helpers::string_to_utf16(s.as_bytes()));
        for s in ["", "-", "+", "/", ":", "-/", "-:", "1/", "1:", "０"] {
            assert_eq!(parse(s), None, "{s:?}");
        }
        // Leading zeros and overflow are rejected later by the round trip.
        for (s, n) in [("0", 0), ("1", 1), ("8", 8), ("9", 9), ("-9", -9), ("01", 1), ("2147483648", i32::MIN)] {
            assert_eq!(parse(s), Some(n), "{s:?}");
        }
    }
}
