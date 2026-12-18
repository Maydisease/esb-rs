//! Port of esbuild's "internal/js_ast/js_ast.go".

use std::collections::HashMap;
use std::sync::Arc;
use std::vec::Vec as StdVec;

use arena::{Alloc, Box, Vec};
use ast::{CharFreq, ImportPhase, ImportRecord, LocRef, Ref, SlotCounts, Symbol};
use go_std::{go_flags, strconv};
use logger::{Loc, Range, Source, Span};

// Every module (i.e. file) is parsed into a separate AST data structure. For
// efficiency, the parser also resolves all scopes and binds all symbols in the
// tree.
//
// Identifiers in the tree are referenced by a Ref, which is a pointer into the
// symbol table for the file. The symbol table is stored as a top-level field
// in the AST so it can be accessed without traversing the tree. For example,
// a renaming pass can iterate over the symbol table without touching the tree.
//
// Parse trees are intended to be immutable. That makes it easy to build an
// incremental compiler with a "watch" mode that can avoid re-parsing files
// that have already been parsed. Any passes that operate on an AST after it
// has been parsed should create a copy of the mutated parts of the tree
// instead of mutating the original tree.

// Go constants are package-level names (e.g. "js_ast.BinOpAdd"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "js_ast::BinOpAdd").
pub use AssignTarget::*;
pub use CallKind::*;
pub use ConstValueKind::*;
pub use ExportsKind::*;
pub use LocalKind::*;
pub use ModuleType::*;
pub use OpCode::*;
pub use OptionalChain::*;
pub use PropertyKind::*;
pub use ScopeKind::*;
pub use StrictModeKind::*;
pub use L::*;

/// https://developer.mozilla.org/en-US/docs/Web/JavaScript/Reference/Operators/Operator_Precedence
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum L {
    #[default]
    LLowest,
    LComma,
    LSpread,
    LYield,
    LAssign,
    LConditional,
    LNullishCoalescing,
    LLogicalOr,
    LLogicalAnd,
    LBitwiseOr,
    LBitwiseXor,
    LBitwiseAnd,
    LEquals,
    LCompare,
    LShift,
    LAdd,
    LMultiply,
    LExponentiation,
    LPrefix,
    LPostfix,
    LNew,
    LCall,
    LMember,
}

impl OpCode {
    pub fn is_prefix(self) -> bool {
        self < UnOpPostDec
    }

    pub fn unary_assign_target(self) -> AssignTarget {
        if self >= UnOpPreDec && self <= UnOpPostInc {
            return AssignTargetUpdate;
        }
        AssignTargetNone
    }

    pub fn is_left_associative(self) -> bool {
        self >= BinOpAdd && self < BinOpComma && self != BinOpPow
    }

    pub fn is_right_associative(self) -> bool {
        self >= BinOpAssign || self == BinOpPow
    }

    pub fn binary_assign_target(self) -> AssignTarget {
        if self == BinOpAssign {
            return AssignTargetReplace;
        }
        if self > BinOpAssign {
            return AssignTargetUpdate;
        }
        AssignTargetNone
    }

    pub fn is_short_circuit(self) -> bool {
        matches!(
            self,
            BinOpLogicalOr
                | BinOpLogicalOrAssign
                | BinOpLogicalAnd
                | BinOpLogicalAndAssign
                | BinOpNullishCoalescing
                | BinOpNullishCoalescingAssign
        )
    }

    /// The entry for this operator in "OP_TABLE"
    #[inline]
    pub fn entry(self) -> &'static OpTableEntry {
        &OP_TABLE[self as usize]
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum AssignTarget {
    #[default]
    AssignTargetNone,
    AssignTargetReplace, // "a = b"
    AssignTargetUpdate,  // "a += b"
}

// If you add a new token, remember to add it to "OP_TABLE" too
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum OpCode {
    // Prefix
    #[default]
    UnOpPos,
    UnOpNeg,
    UnOpCpl,
    UnOpNot,
    UnOpVoid,
    UnOpTypeof,
    UnOpDelete,

    // Prefix update
    UnOpPreDec,
    UnOpPreInc,

    // Postfix update
    UnOpPostDec,
    UnOpPostInc,

    // Left-associative
    BinOpAdd,
    BinOpSub,
    BinOpMul,
    BinOpDiv,
    BinOpRem,
    BinOpPow,
    BinOpLt,
    BinOpLe,
    BinOpGt,
    BinOpGe,
    BinOpIn,
    BinOpInstanceof,
    BinOpShl,
    BinOpShr,
    BinOpUShr,
    BinOpLooseEq,
    BinOpLooseNe,
    BinOpStrictEq,
    BinOpStrictNe,
    BinOpNullishCoalescing,
    BinOpLogicalOr,
    BinOpLogicalAnd,
    BinOpBitwiseOr,
    BinOpBitwiseAnd,
    BinOpBitwiseXor,

    // Non-associative
    BinOpComma,

    // Right-associative
    BinOpAssign,
    BinOpAddAssign,
    BinOpSubAssign,
    BinOpMulAssign,
    BinOpDivAssign,
    BinOpRemAssign,
    BinOpPowAssign,
    BinOpShlAssign,
    BinOpShrAssign,
    BinOpUShrAssign,
    BinOpBitwiseOrAssign,
    BinOpBitwiseAndAssign,
    BinOpBitwiseXorAssign,
    BinOpNullishCoalescingAssign,
    BinOpLogicalOrAssign,
    BinOpLogicalAndAssign,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OpTableEntry {
    pub text: &'static str,
    pub level: L,
    pub is_keyword: bool,
}

/// This is indexed by "OpCode" (see "OpCode::entry")
#[rustfmt::skip]
pub static OP_TABLE: [OpTableEntry; 53] = [
    // Prefix
    OpTableEntry { text: "+", level: LPrefix, is_keyword: false },
    OpTableEntry { text: "-", level: LPrefix, is_keyword: false },
    OpTableEntry { text: "~", level: LPrefix, is_keyword: false },
    OpTableEntry { text: "!", level: LPrefix, is_keyword: false },
    OpTableEntry { text: "void", level: LPrefix, is_keyword: true },
    OpTableEntry { text: "typeof", level: LPrefix, is_keyword: true },
    OpTableEntry { text: "delete", level: LPrefix, is_keyword: true },

    // Prefix update
    OpTableEntry { text: "--", level: LPrefix, is_keyword: false },
    OpTableEntry { text: "++", level: LPrefix, is_keyword: false },

    // Postfix update
    OpTableEntry { text: "--", level: LPostfix, is_keyword: false },
    OpTableEntry { text: "++", level: LPostfix, is_keyword: false },

    // Left-associative
    OpTableEntry { text: "+", level: LAdd, is_keyword: false },
    OpTableEntry { text: "-", level: LAdd, is_keyword: false },
    OpTableEntry { text: "*", level: LMultiply, is_keyword: false },
    OpTableEntry { text: "/", level: LMultiply, is_keyword: false },
    OpTableEntry { text: "%", level: LMultiply, is_keyword: false },
    OpTableEntry { text: "**", level: LExponentiation, is_keyword: false }, // Right-associative
    OpTableEntry { text: "<", level: LCompare, is_keyword: false },
    OpTableEntry { text: "<=", level: LCompare, is_keyword: false },
    OpTableEntry { text: ">", level: LCompare, is_keyword: false },
    OpTableEntry { text: ">=", level: LCompare, is_keyword: false },
    OpTableEntry { text: "in", level: LCompare, is_keyword: true },
    OpTableEntry { text: "instanceof", level: LCompare, is_keyword: true },
    OpTableEntry { text: "<<", level: LShift, is_keyword: false },
    OpTableEntry { text: ">>", level: LShift, is_keyword: false },
    OpTableEntry { text: ">>>", level: LShift, is_keyword: false },
    OpTableEntry { text: "==", level: LEquals, is_keyword: false },
    OpTableEntry { text: "!=", level: LEquals, is_keyword: false },
    OpTableEntry { text: "===", level: LEquals, is_keyword: false },
    OpTableEntry { text: "!==", level: LEquals, is_keyword: false },
    OpTableEntry { text: "??", level: LNullishCoalescing, is_keyword: false },
    OpTableEntry { text: "||", level: LLogicalOr, is_keyword: false },
    OpTableEntry { text: "&&", level: LLogicalAnd, is_keyword: false },
    OpTableEntry { text: "|", level: LBitwiseOr, is_keyword: false },
    OpTableEntry { text: "&", level: LBitwiseAnd, is_keyword: false },
    OpTableEntry { text: "^", level: LBitwiseXor, is_keyword: false },

    // Non-associative
    OpTableEntry { text: ",", level: LComma, is_keyword: false },

    // Right-associative
    OpTableEntry { text: "=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "+=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "-=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "*=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "/=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "%=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "**=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "<<=", level: LAssign, is_keyword: false },
    OpTableEntry { text: ">>=", level: LAssign, is_keyword: false },
    OpTableEntry { text: ">>>=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "|=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "&=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "^=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "??=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "||=", level: LAssign, is_keyword: false },
    OpTableEntry { text: "&&=", level: LAssign, is_keyword: false },
];

#[derive(Default, Debug)]
pub struct Decorator<'a> {
    pub value: Expr<'a>,
    pub at_loc: Loc,
    pub omit_newline_after: bool,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum PropertyKind {
    #[default]
    PropertyField,
    PropertyMethod,
    PropertyGetter,
    PropertySetter,
    PropertyAutoAccessor,
    PropertySpread,
    PropertyDeclareOrAbstract,
    PropertyClassStaticBlock,
}

impl PropertyKind {
    // This returns true if and only if this property matches the "MethodDefinition"
    // grammar from the specification. That means it's one of the following forms:
    //
    //	foo() {}
    //	*foo() {}
    //	async foo() {}
    //	async *foo() {}
    //	get foo() {}
    //	set foo(_) {}
    //
    // If this returns true, the "value_or_nil" field of the property is always an
    // "EFunction" expression and it is always printed as a method.
    pub fn is_method_definition(self) -> bool {
        self == PropertyMethod || self == PropertyGetter || self == PropertySetter
    }
}

#[derive(Default, Debug)]
pub struct ClassStaticBlock<'a> {
    pub block: SBlock<'a>,
    pub loc: Loc,
}

go_flags! {
    pub struct PropertyFlags(u8);

    const PROPERTY_IS_COMPUTED = 1 << 0;
    const PROPERTY_IS_STATIC = 1 << 1;
    const PROPERTY_WAS_SHORTHAND = 1 << 2;
    const PROPERTY_PREFER_QUOTED_KEY = 1 << 3;
}

#[derive(Default, Debug)]
pub struct Property<'a> {
    pub class_static_block: Option<Box<'a, ClassStaticBlock<'a>>>,

    pub key: Expr<'a>,

    // This is omitted for class fields
    pub value_or_nil: Option<Expr<'a>>,

    // This is used when parsing a pattern that uses default values:
    //
    //   [a = 1] = [];
    //   ({a = 1} = {});
    //
    // It's also used for class fields:
    //
    //   class Foo { a = 1 }
    //
    pub initializer_or_nil: Option<Expr<'a>>,

    pub decorators: Vec<'a, Decorator<'a>>,

    pub loc: Loc,
    pub close_bracket_loc: Loc,
    pub kind: PropertyKind,
    pub flags: PropertyFlags,
}

#[derive(Default, Debug)]
pub struct PropertyBinding<'a> {
    pub key: Expr<'a>,
    pub value: Binding<'a>,
    pub default_value_or_nil: Option<Expr<'a>>,
    pub loc: Loc,
    pub close_bracket_loc: Loc,
    pub is_computed: bool,
    pub is_spread: bool,
    pub prefer_quoted_key: bool,
}

#[derive(Default, Debug)]
pub struct Arg<'a> {
    pub binding: Binding<'a>,
    pub default_or_nil: Option<Expr<'a>>,
    pub decorators: Vec<'a, Decorator<'a>>,

    // "constructor(public x: boolean) {}"
    pub is_type_script_ctor_field: bool,
}

#[derive(Default, Debug)]
pub struct Fn<'a> {
    pub name: Option<LocRef>,
    pub args: Vec<'a, Arg<'a>>,
    pub body: FnBody<'a>,
    pub arguments_ref: Ref,
    pub open_paren_loc: Loc,

    pub is_async: bool,
    pub is_generator: bool,
    pub has_rest_arg: bool,
    pub has_if_scope: bool,

    // See: https://github.com/rollup/rollup/pull/5024
    pub has_no_side_effects_comment: bool,

    // This is true if the function is a method
    pub is_unique_formal_parameters: bool,
}

#[derive(Default, Debug)]
pub struct FnBody<'a> {
    pub block: SBlock<'a>,
    pub loc: Loc,
}

#[derive(Default, Debug)]
pub struct Class<'a> {
    pub decorators: Vec<'a, Decorator<'a>>,
    pub name: Option<LocRef>,
    pub extends_or_nil: Option<Expr<'a>>,
    pub properties: Vec<'a, Property<'a>>,
    pub class_keyword: Range,
    pub body_loc: Loc,
    pub close_brace_loc: Loc,

    // If true, JavaScript decorators (i.e. not TypeScript experimental
    // decorators) should be lowered. This is the case either if JavaScript
    // decorators are not supported in the configured target environment, or
    // if "useDefineForClassFields" is set to false and this class has
    // decorators on it. Note that this flag is not necessarily set to true if
    // "useDefineForClassFields" is false and a class has an "accessor" even
    // though the accessor feature comes from the decorator specification.
    pub should_lower_standard_decorators: bool,

    // If true, property field initializers cannot be assumed to have no side
    // effects. For example:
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
    pub use_define_for_class_fields: bool,
}

#[derive(Default, Debug)]
pub struct ArrayBinding<'a> {
    pub binding: Binding<'a>,
    pub default_value_or_nil: Option<Expr<'a>>,
    pub loc: Loc,
}

#[derive(Debug)]
pub struct Binding<'a> {
    pub data: B<'a>,
    pub loc: Loc,
}

// This interface is never called. Its purpose is to encode a variant type in
// Go's type system.
// See the comment on "E" for how this corresponds to the Go code
#[derive(Debug)]
pub enum B<'a> {
    BMissing(BMissing),
    BIdentifier(BIdentifier),
    BArray(Box<'a, BArray<'a>>),
    BObject(Box<'a, BObject<'a>>),
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct BMissing;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct BIdentifier {
    pub r#ref: Ref,
}

#[derive(Default, Debug)]
pub struct BArray<'a> {
    pub items: Vec<'a, ArrayBinding<'a>>,
    pub close_bracket_loc: Loc,
    pub has_spread: bool,
    pub is_single_line: bool,
}

#[derive(Default, Debug)]
pub struct BObject<'a> {
    pub properties: Vec<'a, PropertyBinding<'a>>,
    pub close_brace_loc: Loc,
    pub is_single_line: bool,
}

#[derive(Debug)]
pub struct Expr<'a> {
    pub data: E<'a>,
    pub loc: Loc,
}

// This interface is never called. Its purpose is to encode a variant type in
// Go's type system.
// Note: Every node type has a default, so that a node can be written the way
// a Go struct literal is, with only some of its fields ("EDot { target, name,
// ..Default::default() }"). The default for a field that is an expression is
// "EMissing", where Go has a nil expression. Like in Go, a required field
// that is left out is a bug.
impl Default for Expr<'_> {
    fn default() -> Self {
        Expr { data: E::EMissing(EMissing), loc: Loc::default() }
    }
}

impl Default for Stmt<'_> {
    fn default() -> Self {
        Stmt { data: S::SEmpty(SEmpty), loc: Loc::default() }
    }
}

impl Default for Binding<'_> {
    fn default() -> Self {
        Binding { data: B::BMissing(BMissing), loc: Loc::default() }
    }
}

impl<'a> Expr<'a> {
    /// Moves this expression out, leaving "EMissing" in its place. This is
    /// for taking apart a node that is being replaced.
    #[inline]
    pub fn take(&mut self) -> Expr<'a> {
        std::mem::take(self)
    }
}

// Note: A Go string that is part of a node is "&'a str" here, except for text
// that is copied from the source file as-is (the text of a regular expression,
// a comment, JSX text, or the raw contents of a template). That isn't
// necessarily valid UTF-8, so it's "&'a [u8]". A Go "[]uint16" is "&'a [u16]".
//
// The same goes for names that can come from a string literal (the name of a
// property that is mangled, a member of a TypeScript enum, the comment of an
// inlined enum value): Go writes a lone surrogate in a string literal as
// three bytes that aren't valid UTF-8. Names that can only be identifiers
// stay "&'a str".
//
// The Go version of this is an interface, and each expression is a pointer to
// one of the types below. Here it's an enum with a variant for each of those
// types. The name of a variant is the name of its type, so the Go type switch
// "case *js_ast.EArray:" is the pattern "E::EArray(e)".
//
// Most variants are a "Box" (see the "arena" crate) so that an expression
// stays small. A few are stored inline because they are no bigger than a
// pointer. Those are the ones that the Go code has shared instances of to
// avoid allocating them (e.g. "EMissingShared"), which aren't needed here.
#[derive(Debug)]
pub enum E<'a> {
    EArray(Box<'a, EArray<'a>>),
    EUnary(Box<'a, EUnary<'a>>),
    EBinary(Box<'a, EBinary<'a>>),
    EBoolean(EBoolean),
    ESuper(ESuper),
    ENull(ENull),
    EUndefined(EUndefined),
    EThis(EThis),
    ENew(Box<'a, ENew<'a>>),
    ENewTarget(ENewTarget),
    EImportMeta(EImportMeta),
    ECall(Box<'a, ECall<'a>>),
    EDot(Box<'a, EDot<'a>>),
    EIndex(Box<'a, EIndex<'a>>),
    EArrow(Box<'a, EArrow<'a>>),
    EFunction(Box<'a, EFunction<'a>>),
    EClass(Box<'a, EClass<'a>>),
    EIdentifier(Box<'a, EIdentifier>),
    EImportIdentifier(Box<'a, EImportIdentifier>),
    EPrivateIdentifier(Box<'a, EPrivateIdentifier>),
    ENameOfSymbol(Box<'a, ENameOfSymbol>),
    EJSXElement(Box<'a, EJSXElement<'a>>),
    EJSXText(Box<'a, EJSXText<'a>>),
    EMissing(EMissing),
    ENumber(ENumber),
    EBigInt(Box<'a, EBigInt<'a>>),
    EObject(Box<'a, EObject<'a>>),
    ESpread(Box<'a, ESpread<'a>>),
    EString(Box<'a, EString<'a>>),
    ETemplate(Box<'a, ETemplate<'a>>),
    ERegExp(Box<'a, ERegExp<'a>>),
    EInlinedEnum(Box<'a, EInlinedEnum<'a>>),
    EAnnotation(Box<'a, EAnnotation<'a>>),
    EAwait(Box<'a, EAwait<'a>>),
    EYield(Box<'a, EYield<'a>>),
    EIf(Box<'a, EIf<'a>>),
    ERequireString(Box<'a, ERequireString>),
    ERequireResolveString(Box<'a, ERequireResolveString>),
    EImportString(Box<'a, EImportString>),
    EImportCall(Box<'a, EImportCall<'a>>),
}

#[derive(Default, Debug)]
pub struct EArray<'a> {
    pub items: Vec<'a, Expr<'a>>,
    pub comma_after_spread: Loc,
    pub close_bracket_loc: Loc,
    pub is_single_line: bool,
    pub is_parenthesized: bool,
}

#[derive(Default, Debug)]
pub struct EUnary<'a> {
    pub value: Expr<'a>,
    pub op: OpCode,

    // The expression "typeof (0, x)" must not become "typeof x" if "x"
    // is unbound because that could suppress a ReferenceError from "x".
    //
    // Also if we know a typeof operator was originally an identifier, then
    // we know that this typeof operator always has no side effects (even if
    // we consider the identifier by itself to have a side effect).
    //
    // Note that there *is* actually a case where "typeof x" can throw an error:
    // when "x" is being referenced inside of its TDZ (temporal dead zone). TDZ
    // checks are not yet handled correctly by esbuild, so this possibility is
    // currently ignored.
    pub was_originally_typeof_identifier: bool,

    // Similarly the expression "delete (0, x)" must not become "delete x"
    // because that syntax is invalid in strict mode. We also need to make sure
    // we don't accidentally change the return value:
    //
    //   Returns false:
    //     "var a; delete (a)"
    //     "var a = Object.freeze({b: 1}); delete (a.b)"
    //     "var a = Object.freeze({b: 1}); delete (a?.b)"
    //     "var a = Object.freeze({b: 1}); delete (a['b'])"
    //     "var a = Object.freeze({b: 1}); delete (a?.['b'])"
    //
    //   Returns true:
    //     "var a; delete (0, a)"
    //     "var a = Object.freeze({b: 1}); delete (true && a.b)"
    //     "var a = Object.freeze({b: 1}); delete (false || a?.b)"
    //     "var a = Object.freeze({b: 1}); delete (null ?? a?.['b'])"
    //     "var a = Object.freeze({b: 1}); delete (true ? a['b'] : a['b'])"
    //
    pub was_originally_delete_of_identifier_or_property_access: bool,
}

#[derive(Default, Debug)]
pub struct EBinary<'a> {
    pub left: Expr<'a>,
    pub right: Expr<'a>,
    pub op: OpCode,
    pub is_parenthesized: bool,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct EBoolean {
    pub value: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct EMissing;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct ESuper;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct ENull;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct EUndefined;

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct EThis;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct ENewTarget {
    pub range: Range,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct EImportMeta {
    pub range_len: i32,
}

// These help reduce unnecessary memory allocations

#[derive(Default, Debug)]
pub struct ENew<'a> {
    pub target: Expr<'a>,
    pub args: Vec<'a, Expr<'a>>,

    pub close_paren_loc: Loc,
    pub is_multi_line: bool,

    // True if there is a comment containing "@__PURE__" or "#__PURE__" preceding
    // this call expression. See the comment inside ECall for more details.
    pub can_be_unwrapped_if_unused: bool,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum CallKind {
    #[default]
    NormalCall,
    DirectEval,
    TargetWasOriginallyPropertyAccess,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum OptionalChain {
    // "a.b"
    #[default]
    OptionalChainNone,

    // "a?.b"
    OptionalChainStart,

    // "a?.b.c" => ".c" is OptionalChainContinue
    // "(a?.b).c" => ".c" is OptionalChainNone
    OptionalChainContinue,
}

#[derive(Default, Debug)]
pub struct ECall<'a> {
    pub target: Expr<'a>,
    pub args: Vec<'a, Expr<'a>>,
    pub close_paren_loc: Loc,
    pub optional_chain: OptionalChain,
    pub kind: CallKind,
    pub is_multi_line: bool,

    // True if there is a comment containing "@__PURE__" or "#__PURE__" preceding
    // this call expression. This is an annotation used for tree shaking, and
    // means that the call can be removed if it's unused. It does not mean the
    // call is pure (e.g. it may still return something different if called twice).
    //
    // Note that the arguments are not considered to be part of the call. If the
    // call itself is removed due to this annotation, the arguments must remain
    // if they have side effects.
    pub can_be_unwrapped_if_unused: bool,
}

impl ECall<'_> {
    pub fn has_same_flags_as(&self, b: &ECall) -> bool {
        self.optional_chain == b.optional_chain
            && self.kind == b.kind
            && self.can_be_unwrapped_if_unused == b.can_be_unwrapped_if_unused
    }
}

#[derive(Default, Debug)]
pub struct EDot<'a> {
    pub target: Expr<'a>,
    pub name: &'a str,
    pub name_loc: Loc,
    pub optional_chain: OptionalChain,

    // If true, this property access is known to be free of side-effects. That
    // means it can be removed if the resulting value isn't used.
    pub can_be_removed_if_unused: bool,

    // If true, this property access is a function that, when called, can be
    // unwrapped if the resulting value is unused. Unwrapping means discarding
    // the call target but keeping any arguments with side effects.
    pub call_can_be_unwrapped_if_unused: bool,

    // Symbol values are known to not have side effects when used as property
    // names in class declarations and object literals.
    pub is_symbol_instance: bool,
}

impl EDot<'_> {
    pub fn has_same_flags_as(&self, b: &EDot) -> bool {
        self.optional_chain == b.optional_chain
            && self.can_be_removed_if_unused == b.can_be_removed_if_unused
            && self.call_can_be_unwrapped_if_unused == b.call_can_be_unwrapped_if_unused
            && self.is_symbol_instance == b.is_symbol_instance
    }
}

#[derive(Default, Debug)]
pub struct EIndex<'a> {
    pub target: Expr<'a>,
    pub index: Expr<'a>,
    pub close_bracket_loc: Loc,
    pub optional_chain: OptionalChain,

    // If true, this property access is known to be free of side-effects. That
    // means it can be removed if the resulting value isn't used.
    pub can_be_removed_if_unused: bool,

    // If true, this property access is a function that, when called, can be
    // unwrapped if the resulting value is unused. Unwrapping means discarding
    // the call target but keeping any arguments with side effects.
    pub call_can_be_unwrapped_if_unused: bool,

    // Symbol values are known to not have side effects when used as property
    // names in class declarations and object literals.
    pub is_symbol_instance: bool,
}

impl EIndex<'_> {
    pub fn has_same_flags_as(&self, b: &EIndex) -> bool {
        self.optional_chain == b.optional_chain
            && self.can_be_removed_if_unused == b.can_be_removed_if_unused
            && self.call_can_be_unwrapped_if_unused == b.call_can_be_unwrapped_if_unused
            && self.is_symbol_instance == b.is_symbol_instance
    }
}

#[derive(Default, Debug)]
pub struct EArrow<'a> {
    pub args: Vec<'a, Arg<'a>>,
    pub body: FnBody<'a>,

    pub is_async: bool,
    pub has_rest_arg: bool,
    pub prefer_expr: bool, // Use shorthand if true and "Body" is a single return statement

    // V8 uses parentheses as an optimization hint: https://v8.dev/blog/preparser#pife
    pub is_parenthesized: bool,

    // See: https://github.com/rollup/rollup/pull/5024
    pub has_no_side_effects_comment: bool,
}

#[derive(Default, Debug)]
pub struct EFunction<'a> {
    pub r#fn: Fn<'a>,

    // V8 uses parentheses as an optimization hint: https://v8.dev/blog/preparser#pife
    pub is_parenthesized: bool,
}

#[derive(Default, Debug)]
pub struct EClass<'a> {
    pub class: Class<'a>,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct EIdentifier {
    pub r#ref: Ref,

    // If we're inside a "with" statement, this identifier may be a property
    // access. In that case it would be incorrect to remove this identifier since
    // the property access may be a getter or setter with side effects.
    pub must_keep_due_to_with_stmt: bool,

    // If true, this identifier is known to not have a side effect (i.e. to not
    // throw an exception) when referenced. If false, this identifier may or may
    // not have side effects when referenced. This is used to allow the removal
    // of known globals such as "Object" if they aren't used.
    pub can_be_removed_if_unused: bool,

    // If true, this identifier represents a function that, when called, can be
    // unwrapped if the resulting value is unused. Unwrapping means discarding
    // the call target but keeping any arguments with side effects.
    pub call_can_be_unwrapped_if_unused: bool,
}

// This is similar to an EIdentifier but it represents a reference to an ES6
// import item.
//
// Depending on how the code is linked, the file containing this EImportIdentifier
// may or may not be in the same module group as the file it was imported from.
//
// If it's the same module group than we can just merge the import item symbol
// with the corresponding symbol that was imported, effectively renaming them
// to be the same thing and statically binding them together.
//
// But if it's a different module group, then the import must be dynamically
// evaluated using a property access off the corresponding namespace symbol,
// which represents the result of a require() call.
//
// It's stored as a separate type so it's not easy to confuse with a plain
// identifier. For example, it'd be bad if code trying to convert "{x: x}" into
// "{x}" shorthand syntax wasn't aware that the "x" in this case is actually
// "{x: importedNamespace.x}". This separate type forces code to opt-in to
// doing this instead of opt-out.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct EImportIdentifier {
    pub r#ref: Ref,
    pub prefer_quoted_key: bool,

    // If true, this was originally an identifier expression such as "foo". If
    // false, this could potentially have been a member access expression such
    // as "ns.foo" off of an imported namespace object.
    pub was_originally_identifier: bool,
}

// This is similar to EIdentifier but it represents class-private fields and
// methods. It can be used where computed properties can be used, such as
// EIndex and Property.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct EPrivateIdentifier {
    pub r#ref: Ref,
}

// This represents an internal property name that can be mangled. The symbol
// referenced by this expression should be a "SymbolMangledProp" symbol.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct ENameOfSymbol {
    pub r#ref: Ref,
    pub has_property_key_comment: bool, // If true, a preceding comment contains "@__KEY__"
}

#[derive(Default, Debug)]
pub struct EJSXElement<'a> {
    pub tag_or_nil: Option<Expr<'a>>,
    pub properties: Vec<'a, Property<'a>>,

    // Note: This array may contain nil entries. Be careful about nil entries
    // when iterating over this array.
    //
    // Each nil entry corresponds to the "JSXChildExpression_opt" part of the
    // grammar (https://facebook.github.io/jsx/#prod-JSXChild):
    //
    //   JSXChild :
    //       JSXText
    //       JSXElement
    //       JSXFragment
    //       { JSXChildExpression_opt }
    //
    // This is the "{}" part in "<a>{}</a>". We allow this because some people
    // put comments there and then expect to be able to process them from
    // esbuild's output. These absent AST nodes are completely omitted when
    // JSX is transformed to JS. They are only present when JSX preservation is
    // enabled.
    pub nullable_children: Vec<'a, Expr<'a>>,

    pub close_loc: Loc,
    pub is_tag_single_line: bool,
}

// The JSX specification doesn't say how JSX text is supposed to be interpreted
// so our "preserve" JSX transform should reproduce the original source code
// verbatim. One reason why this matters is because there is no canonical way
// to interpret JSX text (Babel and TypeScript differ in what newlines mean).
// Another reason is that some people want to do custom things such as this:
// https://github.com/evanw/esbuild/issues/3605
#[derive(Default, Debug)]
pub struct EJSXText<'a> {
    pub raw: &'a [u8],
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct ENumber {
    pub value: f64,
}

#[derive(Default, Debug)]
pub struct EBigInt<'a> {
    pub value: &'a str,
}

#[derive(Default, Debug)]
pub struct EObject<'a> {
    pub properties: Vec<'a, Property<'a>>,
    pub comma_after_spread: Loc,
    pub close_brace_loc: Loc,
    pub is_single_line: bool,
    pub is_parenthesized: bool,
}

#[derive(Default, Debug)]
pub struct ESpread<'a> {
    pub value: Expr<'a>,
}

// This is used for both strings and no-substitution template literals to reduce
// the number of cases that need to be checked for string optimization code
#[derive(Default, Debug)]
pub struct EString<'a> {
    pub value: &'a [u16],
    pub legacy_octal_loc: Loc,
    pub prefer_template: bool,
    pub has_property_key_comment: bool, // If true, a preceding comment contains "@__KEY__"
    pub contains_unique_key: bool,      // If true, this string must not be wrapped
}

#[derive(Default, Debug)]
pub struct TemplatePart<'a> {
    pub value: Expr<'a>,
    pub tail_raw: &'a [u8],     // Only use when "TagOrNil" is not nil
    pub tail_cooked: &'a [u16], // Only use when "TagOrNil" is nil
    pub tail_loc: Loc,
}

#[derive(Default, Debug)]
pub struct ETemplate<'a> {
    pub tag_or_nil: Option<Expr<'a>>,
    pub head_raw: &'a [u8],     // Only use when "TagOrNil" is not nil
    pub head_cooked: &'a [u16], // Only use when "TagOrNil" is nil
    pub parts: Vec<'a, TemplatePart<'a>>,
    pub head_loc: Loc,
    pub legacy_octal_loc: Loc,

    // True if this is a tagged template literal with a comment that indicates
    // this function call can be removed if the result is unused. Note that the
    // arguments are not considered to be part of the call. If the call itself
    // is removed due to this annotation, the arguments must remain if they have
    // side effects (including the string conversions).
    pub can_be_unwrapped_if_unused: bool,

    // If the tag is present, it is expected to be a function and is called. If
    // the tag is a syntactic property access, then the value for "this" in the
    // function call is the object whose property was accessed (e.g. in "a.b``"
    // the value for "this" in "a.b" is "a"). We need to ensure that if "a``"
    // ever becomes "b.c``" later on due to optimizations, it is written as
    // "(0, b.c)``" to avoid a behavior change.
    pub tag_was_originally_property_access: bool,
}

#[derive(Default, Debug)]
pub struct ERegExp<'a> {
    pub value: &'a [u8],
}

#[derive(Default, Debug)]
pub struct EInlinedEnum<'a> {
    pub value: Expr<'a>,
    pub comment: &'a [u8],
}

go_flags! {
    pub struct AnnotationFlags(u8);

    // This is sort of like an IIFE with a "/* @__PURE__ */" comment except it's an
    // inline annotation on an expression itself without the nested scope. Sometimes
    // we can't easily introduce a new scope (e.g. if the expression uses "await").
    const CAN_BE_REMOVED_IF_UNUSED_FLAG = 1 << 0;
}

#[derive(Default, Debug)]
pub struct EAnnotation<'a> {
    pub value: Expr<'a>,
    pub flags: AnnotationFlags,
}

#[derive(Default, Debug)]
pub struct EAwait<'a> {
    pub value: Expr<'a>,
}

#[derive(Default, Debug)]
pub struct EYield<'a> {
    pub value_or_nil: Option<Expr<'a>>,
    pub is_star: bool,
}

#[derive(Default, Debug)]
pub struct EIf<'a> {
    pub test: Expr<'a>,
    pub yes: Expr<'a>,
    pub no: Expr<'a>,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct ERequireString {
    pub import_record_index: u32,
    pub close_paren_loc: Loc,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct ERequireResolveString {
    pub import_record_index: u32,
    pub close_paren_loc: Loc,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct EImportString {
    pub import_record_index: u32,
    pub close_paren_loc: Loc,
}

#[derive(Default, Debug)]
pub struct EImportCall<'a> {
    pub expr: Expr<'a>,
    pub options_or_nil: Option<Expr<'a>>,
    pub close_paren_loc: Loc,
    pub phase: ImportPhase,
}

#[derive(Debug)]
pub struct Stmt<'a> {
    pub data: S<'a>,
    pub loc: Loc,
}

// This interface is never called. Its purpose is to encode a variant type in
// Go's type system.
// See the comment on "E" for how this corresponds to the Go code
#[derive(Debug)]
pub enum S<'a> {
    SBlock(Box<'a, SBlock<'a>>),
    SComment(Box<'a, SComment<'a>>),
    SDebugger(SDebugger),
    SDirective(Box<'a, SDirective<'a>>),
    SEmpty(SEmpty),
    STypeScript(STypeScript),
    SExportClause(Box<'a, SExportClause<'a>>),
    SExportFrom(Box<'a, SExportFrom<'a>>),
    SExportDefault(Box<'a, SExportDefault<'a>>),
    SExportStar(Box<'a, SExportStar<'a>>),
    SExportEquals(Box<'a, SExportEquals<'a>>),
    SLazyExport(Box<'a, SLazyExport<'a>>),
    SExpr(Box<'a, SExpr<'a>>),
    SEnum(Box<'a, SEnum<'a>>),
    SNamespace(Box<'a, SNamespace<'a>>),
    SFunction(Box<'a, SFunction<'a>>),
    SClass(Box<'a, SClass<'a>>),
    SLabel(Box<'a, SLabel<'a>>),
    SIf(Box<'a, SIf<'a>>),
    SFor(Box<'a, SFor<'a>>),
    SForIn(Box<'a, SForIn<'a>>),
    SForOf(Box<'a, SForOf<'a>>),
    SDoWhile(Box<'a, SDoWhile<'a>>),
    SWhile(Box<'a, SWhile<'a>>),
    SWith(Box<'a, SWith<'a>>),
    STry(Box<'a, STry<'a>>),
    SSwitch(Box<'a, SSwitch<'a>>),
    SImport(Box<'a, SImport<'a>>),
    SReturn(Box<'a, SReturn<'a>>),
    SThrow(Box<'a, SThrow<'a>>),
    SLocal(Box<'a, SLocal<'a>>),
    SBreak(Box<'a, SBreak>),
    SContinue(Box<'a, SContinue>),
}

#[derive(Default, Debug)]
pub struct SBlock<'a> {
    pub stmts: Vec<'a, Stmt<'a>>,
    pub close_brace_loc: Loc,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct SEmpty;

// This is a stand-in for a TypeScript type declaration
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct STypeScript {
    pub was_declare_class: bool,
}

#[derive(Default, Debug)]
pub struct SComment<'a> {
    pub text: &'a [u8],
    pub is_legal_comment: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct SDebugger;

#[derive(Default, Debug)]
pub struct SDirective<'a> {
    pub value: &'a [u16],
    pub legacy_octal_loc: Loc,
}

#[derive(Default, Debug)]
pub struct SExportClause<'a> {
    pub items: Vec<'a, ClauseItem<'a>>,
    pub is_single_line: bool,
}

#[derive(Default, Debug)]
pub struct SExportFrom<'a> {
    pub items: Vec<'a, ClauseItem<'a>>,
    pub namespace_ref: Ref,
    pub import_record_index: u32,
    pub is_single_line: bool,
}

#[derive(Default, Debug)]
pub struct SExportDefault<'a> {
    pub value: Stmt<'a>, // May be a SExpr or SFunction or SClass
    pub default_name: LocRef,
}

#[derive(Default, Debug)]
pub struct ExportStarAlias<'a> {
    // Although this alias name starts off as being the same as the statement's
    // namespace symbol, it may diverge if the namespace symbol name is minified.
    // The original alias name is preserved here to avoid this scenario.
    pub original_name: &'a str,

    pub loc: Loc,
}

#[derive(Default, Debug)]
pub struct SExportStar<'a> {
    pub alias: Option<Box<'a, ExportStarAlias<'a>>>,
    pub namespace_ref: Ref,
    pub import_record_index: u32,
}

// This is an "export = value;" statement in TypeScript
#[derive(Default, Debug)]
pub struct SExportEquals<'a> {
    pub value: Expr<'a>,
}

// The decision of whether to export an expression using "module.exports" or
// "export default" is deferred until linking using this statement kind
#[derive(Default, Debug)]
pub struct SLazyExport<'a> {
    pub value: Expr<'a>,
}

#[derive(Default, Debug)]
pub struct SExpr<'a> {
    pub value: Expr<'a>,

    // This is set to true for automatically-generated expressions that are part
    // of class syntax lowering. A single class declaration may end up with many
    // generated expressions after it (e.g. class field initializations, a call
    // to keep the original value of the "name" property). When this happens we
    // can't tell that the class is side-effect free anymore because all of these
    // methods mutate the class. We use this annotation for that instead.
    pub is_from_class_or_fn_that_can_be_removed_if_unused: bool,
}

#[derive(Default, Debug)]
pub struct EnumValue<'a> {
    pub value_or_nil: Option<Expr<'a>>,
    pub name: &'a [u16],
    pub r#ref: Ref,
    pub loc: Loc,
}

#[derive(Default, Debug)]
pub struct SEnum<'a> {
    pub values: Vec<'a, EnumValue<'a>>,
    pub name: LocRef,
    pub arg: Ref,
    pub is_export: bool,
}

#[derive(Default, Debug)]
pub struct SNamespace<'a> {
    pub stmts: Vec<'a, Stmt<'a>>,
    pub name: LocRef,
    pub arg: Ref,
    pub is_export: bool,
}

#[derive(Default, Debug)]
pub struct SFunction<'a> {
    pub r#fn: Fn<'a>,
    pub is_export: bool,
}

#[derive(Default, Debug)]
pub struct SClass<'a> {
    pub class: Class<'a>,
    pub is_export: bool,
}

#[derive(Default, Debug)]
pub struct SLabel<'a> {
    pub stmt: Stmt<'a>,
    pub name: LocRef,
    pub is_single_line_stmt: bool,
}

#[derive(Default, Debug)]
pub struct SIf<'a> {
    pub test: Expr<'a>,
    pub yes: Stmt<'a>,
    pub no_or_nil: Option<Stmt<'a>>,
    pub is_single_line_yes: bool,
    pub is_single_line_no: bool,
}

#[derive(Default, Debug)]
pub struct SFor<'a> {
    pub init_or_nil: Option<Stmt<'a>>, // May be a SConst, SLet, SVar, or SExpr
    pub test_or_nil: Option<Expr<'a>>,
    pub update_or_nil: Option<Expr<'a>>,
    pub body: Stmt<'a>,
    pub is_single_line_body: bool,
    pub is_lowered_for_await: bool,
}

#[derive(Default, Debug)]
pub struct SForIn<'a> {
    pub init: Stmt<'a>, // May be a SConst, SLet, SVar, or SExpr
    pub value: Expr<'a>,
    pub body: Stmt<'a>,
    pub is_single_line_body: bool,
}

#[derive(Default, Debug)]
pub struct SForOf<'a> {
    pub init: Stmt<'a>, // May be a SConst, SLet, SVar, or SExpr
    pub value: Expr<'a>,
    pub body: Stmt<'a>,
    pub r#await: Range,
    pub is_single_line_body: bool,
}

#[derive(Default, Debug)]
pub struct SDoWhile<'a> {
    pub body: Stmt<'a>,
    pub test: Expr<'a>,
}

#[derive(Default, Debug)]
pub struct SWhile<'a> {
    pub test: Expr<'a>,
    pub body: Stmt<'a>,
    pub is_single_line_body: bool,
}

#[derive(Default, Debug)]
pub struct SWith<'a> {
    pub value: Expr<'a>,
    pub body: Stmt<'a>,
    pub body_loc: Loc,
    pub is_single_line_body: bool,
}

#[derive(Default, Debug)]
pub struct Catch<'a> {
    pub binding_or_nil: Option<Binding<'a>>,
    pub block: SBlock<'a>,
    pub loc: Loc,
    pub block_loc: Loc,
}

#[derive(Default, Debug)]
pub struct Finally<'a> {
    pub block: SBlock<'a>,
    pub loc: Loc,
}

#[derive(Default, Debug)]
pub struct STry<'a> {
    pub catch: Option<Box<'a, Catch<'a>>>,
    pub finally: Option<Box<'a, Finally<'a>>>,
    pub block: SBlock<'a>,
    pub block_loc: Loc,
}

#[derive(Default, Debug)]
pub struct Case<'a> {
    pub value_or_nil: Option<Expr<'a>>, // If this is nil, this is "default" instead of "case"
    pub body: Vec<'a, Stmt<'a>>,
    pub loc: Loc,
}

#[derive(Default, Debug)]
pub struct SSwitch<'a> {
    pub test: Expr<'a>,
    pub cases: Vec<'a, Case<'a>>,
    pub body_loc: Loc,
    pub close_brace_loc: Loc,
}

// This object represents all of these types of import statements:
//
//    import 'path'
//    import {item1, item2} from 'path'
//    import * as ns from 'path'
//    import defaultItem, {item1, item2} from 'path'
//    import defaultItem, * as ns from 'path'
//
// Many parts are optional and can be combined in different ways. The only
// restriction is that you cannot have both a clause and a star namespace.
#[derive(Default, Debug)]
pub struct SImport<'a> {
    pub default_name: Option<LocRef>,
    pub items: Option<Vec<'a, ClauseItem<'a>>>,
    pub star_name_loc: Option<Loc>,

    // If this is a star import: This is a Ref for the namespace symbol. The Loc
    // for the symbol is StarLoc.
    //
    // Otherwise: This is an auto-generated Ref for the namespace representing
    // the imported file. In this case StarLoc is nil. The NamespaceRef is used
    // when converting this module to a CommonJS module.
    pub namespace_ref: Ref,

    pub import_record_index: u32,
    pub is_single_line: bool,
}

#[derive(Default, Debug)]
pub struct SReturn<'a> {
    pub value_or_nil: Option<Expr<'a>>,
}

#[derive(Default, Debug)]
pub struct SThrow<'a> {
    pub value: Expr<'a>,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum LocalKind {
    #[default]
    LocalVar,
    LocalLet,
    LocalConst,
    LocalUsing,
    LocalAwaitUsing,
}

impl LocalKind {
    pub fn is_using(self) -> bool {
        self >= LocalUsing
    }
}

#[derive(Default, Debug)]
pub struct SLocal<'a> {
    pub decls: Vec<'a, Decl<'a>>,
    pub kind: LocalKind,
    pub is_export: bool,

    // The TypeScript compiler doesn't generate code for "import foo = bar"
    // statements where the import is never used.
    pub was_ts_import_equals: bool,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct SBreak {
    pub label: Option<LocRef>,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct SContinue {
    pub label: Option<LocRef>,
}

#[derive(Default, Debug)]
pub struct ClauseItem<'a> {
    pub alias: &'a str,

    // This is the original name of the symbol stored in "Name". It's needed for
    // "SExportClause" statements such as this:
    //
    //   export {foo as bar} from 'path'
    //
    // In this case both "foo" and "bar" are aliases because it's a re-export.
    // We need to preserve both aliases in case the symbol is renamed. In this
    // example, "foo" is "OriginalName" and "bar" is "Alias".
    pub original_name: &'a str,

    pub alias_loc: Loc,
    pub name: LocRef,
}

#[derive(Default, Debug)]
pub struct Decl<'a> {
    pub binding: Binding<'a>,
    pub value_or_nil: Option<Expr<'a>>,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum ScopeKind {
    #[default]
    ScopeBlock,
    ScopeWith,
    ScopeLabel,
    ScopeClassName,
    ScopeClassBody,
    ScopeCatchBinding,

    // The scopes below stop hoisted variables from extending into parent scopes
    ScopeEntry, // This is a module, TypeScript enum, or TypeScript namespace
    ScopeFunctionArgs,
    ScopeFunctionBody,
    ScopeClassStaticInit,
}

impl ScopeKind {
    pub fn stops_hoisting(self) -> bool {
        self >= ScopeEntry
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct ScopeMember {
    pub r#ref: Ref,
    pub loc: Loc,
}

// Note: In Go, scopes are a tree of pointers: each scope points to its parent
// and to its children, and other things point to scopes too. Here, all of the
// scopes of a file are in one list (a "ScopeTree") and a "ScopeId" is an
// index into that list. So "scope.Parent" is "tree[scope.parent.unwrap()]".
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct ScopeId(pub u32);

// Note: In Go this is a map, which is a reference: all sibling namespace
// blocks share one map of exported members, and whichever block adds to it,
// the others see it. Here, those maps are in a list in the "ScopeTree" and
// this is an index into that list.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct TSNamespaceMembersId(pub u32);

// Note: This doesn't exist in Go. See "ScopeId" and "TSNamespaceMembersId".
#[derive(Default, Debug)]
pub struct ScopeTree<'a> {
    pub scopes: StdVec<Scope<'a>>,
    pub ts_namespace_members: StdVec<TSNamespaceMembers<'a>>,
}

impl<'a> ScopeTree<'a> {
    pub fn new_scope(&mut self, scope: Scope<'a>) -> ScopeId {
        self.scopes.push(scope);
        ScopeId(self.scopes.len() as u32 - 1)
    }

    pub fn new_ts_namespace_members(&mut self) -> TSNamespaceMembersId {
        self.ts_namespace_members.push(TSNamespaceMembers::default());
        TSNamespaceMembersId(self.ts_namespace_members.len() as u32 - 1)
    }

    // This is the method "RecursiveSetStrictMode" of a scope in Go
    pub fn recursive_set_strict_mode(&mut self, id: ScopeId, kind: StrictModeKind) {
        let s = &mut self[id];
        if s.strict_mode == SloppyMode {
            s.strict_mode = kind;
            for i in 0..self[id].children.len() {
                let child = self[id].children[i];
                self.recursive_set_strict_mode(child, kind);
            }
        }
    }
}

impl<'a> std::ops::Index<ScopeId> for ScopeTree<'a> {
    type Output = Scope<'a>;

    #[inline]
    fn index(&self, id: ScopeId) -> &Scope<'a> {
        &self.scopes[id.0 as usize]
    }
}

impl<'a> std::ops::IndexMut<ScopeId> for ScopeTree<'a> {
    #[inline]
    fn index_mut(&mut self, id: ScopeId) -> &mut Scope<'a> {
        &mut self.scopes[id.0 as usize]
    }
}

impl<'a> std::ops::Index<TSNamespaceMembersId> for ScopeTree<'a> {
    type Output = TSNamespaceMembers<'a>;

    #[inline]
    fn index(&self, id: TSNamespaceMembersId) -> &TSNamespaceMembers<'a> {
        &self.ts_namespace_members[id.0 as usize]
    }
}

impl<'a> std::ops::IndexMut<TSNamespaceMembersId> for ScopeTree<'a> {
    #[inline]
    fn index_mut(&mut self, id: TSNamespaceMembersId) -> &mut TSNamespaceMembers<'a> {
        &mut self.ts_namespace_members[id.0 as usize]
    }
}

#[derive(Default, Debug)]
pub struct Scope<'a> {
    // This will be non-nil if this is a TypeScript "namespace" or "enum"
    pub ts_namespace: Option<std::boxed::Box<TSNamespaceScope<'a>>>,

    pub parent: Option<ScopeId>,
    pub children: StdVec<ScopeId>,
    // Note: The keys are bytes, like the names of symbols (see the note on strings above "E"),
    // so that looking up the name of a symbol doesn't have to convert it
    pub members: HashMap<&'a [u8], ScopeMember>,
    pub replaced: StdVec<ScopeMember>,
    pub generated: StdVec<Ref>,

    // The location of the "use strict" directive for ExplicitStrictMode
    pub use_strict_loc: Loc,

    // This is used to store the ref of the label symbol for ScopeLabel scopes.
    pub label: LocRef,
    pub label_stmt_is_loop: bool,

    // If a scope contains a direct eval() expression, then none of the symbols
    // inside that scope can be renamed. We conservatively assume that the
    // evaluated code might reference anything that it has access to.
    pub contains_direct_eval: bool,

    // This is to help forbid "arguments" inside class body scopes
    pub forbid_arguments: bool,

    // As a special case, we enable constant propagation for any chain of "const"
    // declarations at the start of a statement list. This special case doesn't
    // have any TDZ considerations because no other statements come before it.
    pub is_after_const_local_prefix: bool,

    pub strict_mode: StrictModeKind,
    pub kind: ScopeKind,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum StrictModeKind {
    #[default]
    SloppyMode,
    ExplicitStrictMode,
    ImplicitStrictModeClass,
    ImplicitStrictModeESM,
    ImplicitStrictModeTSAlwaysStrict,
    ImplicitStrictModeJSXAutomaticRuntime,
}

// This is for TypeScript "enum" and "namespace" blocks. Each block can
// potentially be instantiated multiple times. The exported members of each
// block are merged into a single namespace while the non-exported code is
// still scoped to just within that block:
//
//	let x = 1;
//	namespace Foo {
//	  let x = 2;
//	  export let y = 3;
//	}
//	namespace Foo {
//	  console.log(x); // 1
//	  console.log(y); // 3
//	}
//
// Doing this also works inside an enum:
//
//	enum Foo {
//	  A = 3,
//	  B = A + 1,
//	}
//	enum Foo {
//	  C = A + 2,
//	}
//	console.log(Foo.B) // 4
//	console.log(Foo.C) // 5
//
// This is a form of identifier lookup that works differently than the
// hierarchical scope-based identifier lookup in JavaScript. Lookup now needs
// to search sibling scopes in addition to parent scopes. This is accomplished
// by sharing the map of exported members between all matching sibling scopes.
#[derive(Debug)]
pub struct TSNamespaceScope<'a> {
    // This is shared between all sibling namespace blocks
    pub exported_members: TSNamespaceMembersId,

    // This is a lazily-generated map of identifiers that actually represent
    // property accesses to this namespace's properties. For example:
    //
    //   namespace x {
    //     export let y = 123
    //   }
    //   namespace x {
    //     export let z = y
    //   }
    //
    // This should be compiled into the following code:
    //
    //   var x;
    //   (function(x2) {
    //     x2.y = 123;
    //   })(x || (x = {}));
    //   (function(x3) {
    //     x3.z = x3.y;
    //   })(x || (x = {}));
    //
    // When we try to find the symbol "y", we instead return one of these lazily
    // generated proxy symbols that represent the property access "x3.y". This
    // map is unique per namespace block because "x3" is the argument symbol that
    // is specific to that particular namespace block.
    pub lazily_generated_propery_accesses: HashMap<&'a [u8], Ref>,

    // This is specific to this namespace block. It's the argument of the
    // immediately-invoked function expression that the namespace block is
    // compiled into:
    //
    //   var ns;
    //   (function (ns2) {
    //     ns2.x = 123;
    //   })(ns || (ns = {}));
    //
    // This variable is "ns2" in the above example. It's the symbol to use when
    // generating property accesses off of this namespace when it's in scope.
    pub arg_ref: Ref,

    // Even though enums are like namespaces and both enums and namespaces allow
    // implicit references to properties of sibling scopes, they behave like
    // separate, er, namespaces. Implicit references only work namespace-to-
    // namespace and enum-to-enum. They do not work enum-to-namespace. And I'm
    // not sure what's supposed to happen for the namespace-to-enum case because
    // the compiler crashes: https://github.com/microsoft/TypeScript/issues/46891.
    // So basically these both work:
    //
    //   enum a { b = 1 }
    //   enum a { c = b }
    //
    //   namespace x { export let y = 1 }
    //   namespace x { export let z = y }
    //
    // This doesn't work:
    //
    //   enum a { b = 1 }
    //   namespace a { export let c = b }
    //
    // And this crashes the TypeScript compiler:
    //
    //   namespace a { export let b = 1 }
    //   enum a { c = b }
    //
    // Therefore we only allow enum/enum and namespace/namespace interactions.
    pub is_enum_scope: bool,
}

pub type TSNamespaceMembers<'a> = HashMap<&'a [u8], TSNamespaceMember<'a>>;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TSNamespaceMember<'a> {
    pub data: TSNamespaceMemberData<'a>,
    pub loc: Loc,
    pub is_enum_value: bool,
}

// The Go version of this is an interface. See the comment on "E".
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TSNamespaceMemberData<'a> {
    TSNamespaceMemberProperty(TSNamespaceMemberProperty),
    TSNamespaceMemberNamespace(TSNamespaceMemberNamespace),
    TSNamespaceMemberEnumNumber(TSNamespaceMemberEnumNumber),
    TSNamespaceMemberEnumString(TSNamespaceMemberEnumString<'a>),
}

// "namespace ns { export let it }"
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct TSNamespaceMemberProperty;

// "namespace ns { export namespace it {} }"
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TSNamespaceMemberNamespace {
    pub exported_members: TSNamespaceMembersId,
}

// "enum ns { it }"
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct TSNamespaceMemberEnumNumber {
    pub value: f64,
}

// "enum ns { it = 'it' }"
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct TSNamespaceMemberEnumString<'a> {
    pub value: &'a [u16],
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum ExportsKind {
    // This file doesn't have any kind of export, so it's impossible to say what
    // kind of file this is. An empty file is in this category, for example.
    #[default]
    ExportsNone,

    // The exports are stored on "module" and/or "exports". Calling "require()"
    // on this module returns "module.exports". All imports to this module are
    // allowed but may return undefined.
    ExportsCommonJS,

    // All export names are known explicitly. Calling "require()" on this module
    // generates an exports object (stored in "exports") with getters for the
    // export names. Named imports to this module are only allowed if they are
    // in the set of export names.
    ExportsESM,

    // Some export names are known explicitly, but others fall back to a dynamic
    // run-time object. This is necessary when using the "export * from" syntax
    // with either a CommonJS module or an external module (i.e. a module whose
    // export names are not known at compile-time).
    //
    // Calling "require()" on this module generates an exports object (stored in
    // "exports") with getters for the export names. All named imports to this
    // module are allowed. Direct named imports reference the corresponding export
    // directly. Other imports go through property accesses on "exports".
    ExportsESMWithDynamicFallback,
}

impl ExportsKind {
    pub fn is_dynamic(self) -> bool {
        self == ExportsCommonJS || self == ExportsESMWithDynamicFallback
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
#[allow(non_camel_case_types)] // These are the names used in the Go code
pub enum ModuleType {
    #[default]
    ModuleUnknown,

    // ".cjs" or ".cts" or "type: commonjs" in package.json
    ModuleCommonJS_CJS,
    ModuleCommonJS_CTS,
    ModuleCommonJS_PackageJSON,

    // ".mjs" or ".mts" or "type: module" in package.json
    ModuleESM_MJS,
    ModuleESM_MTS,
    ModuleESM_PackageJSON,
}

impl ModuleType {
    pub fn is_common_js(self) -> bool {
        self >= ModuleCommonJS_CJS && self <= ModuleCommonJS_PackageJSON
    }

    pub fn is_esm(self) -> bool {
        self >= ModuleESM_MJS && self <= ModuleESM_PackageJSON
    }
}

#[derive(Clone, Default, Debug)]
pub struct ModuleTypeData {
    pub source: Option<Arc<Source>>,
    pub range: Range,
    pub r#type: ModuleType,
}

// This is the index to the automatically-generated part containing code that
// calls "__export(exports, { ... getters ... })". This is used to generate
// getters on an exports object for ES6 export statements, and is both for
// ES6 star imports and CommonJS-style modules. All files have one of these,
// although it may contain no statements if there is nothing to export.
pub const NS_EXPORT_PART_INDEX: u32 = 0;

// Note: This is the whole result of parsing a file, and it isn't itself in
// the arena, so it owns lists and maps from the standard library. Only the
// statements (and everything inside them) are arena nodes. A Go string here
// is "&'a str" or "&'a [u8]" by the same rule as for the nodes.
#[derive(Debug)]
pub struct AST<'a> {
    pub module_type_data: ModuleTypeData,
    pub parts: StdVec<Part<'a>>,
    pub symbols: StdVec<Symbol<'a>>,
    pub expr_comments: HashMap<Loc, StdVec<&'a [u8]>>,

    // Note: The Go code only has "ModuleScope", which points to the root of
    // the tree of scopes. See "ScopeId".
    pub scopes: ScopeTree<'a>,
    pub module_scope: ScopeId,
    pub char_freq: Option<std::boxed::Box<CharFreq>>,

    // This is internal-only data used for the implementation of Yarn PnP
    pub manifest_for_yarn_pnp: Option<Expr<'a>>,

    // Note: This is the text of the first line of the file as-is, so it isn't
    // necessarily valid UTF-8
    pub hashbang: &'a [u8],

    // Note: These are the contents of string literals, which can have lone
    // surrogates in them, encoded the way "helpers::utf16_to_string" does
    pub directives: StdVec<&'a [u8]>,
    pub url_for_css: String,

    // Note: If you're in the linker, do not use this map directly. This map is
    // filled in by the parser and is considered immutable. For performance reasons,
    // the linker doesn't mutate this map (cloning a map is slow in Go). Instead the
    // linker super-imposes relevant information on top in a method call. You should
    // call "TopLevelSymbolToParts" instead.
    pub top_level_symbol_to_parts_from_parser: HashMap<Ref, StdVec<u32>>,

    // This contains all top-level exported TypeScript enum constants. It exists
    // to enable cross-module inlining of constant enums.
    pub ts_enums: HashMap<Ref, HashMap<&'a [u8], TSEnumValue<'a>>>,

    // This contains the values of all detected inlinable constants. It exists
    // to enable cross-module inlining of these constants.
    pub const_values: HashMap<Ref, ConstValue<'a>>,

    // Properties in here are represented as symbols instead of strings, which
    // allows them to be renamed to smaller names.
    pub mangled_props: HashMap<&'a [u8], Ref>,

    // Properties in here are existing non-mangled properties in the source code
    // and must not be used when generating mangled names to avoid a collision.
    pub reserved_props: HashMap<&'a [u8], bool>,

    // These are stored at the AST level instead of on individual AST nodes so
    // they can be manipulated efficiently without a full AST traversal
    pub import_records: StdVec<ImportRecord>,

    // These are used when bundling. They are filled in during the parser pass
    // since we already have to traverse the AST then anyway and the parser pass
    // is conveniently fully parallelized.
    pub named_imports: HashMap<Ref, NamedImport<'a>>,
    pub named_exports: HashMap<&'a str, NamedExport>,
    pub export_star_import_records: StdVec<u32>,

    pub source_map_comment: Span,

    // This is a list of ES6 features. They are ranges instead of booleans so
    // that they can be used in log messages. Check to see if "Len > 0".
    pub export_keyword: Range, // Does not include TypeScript-specific syntax
    pub top_level_await_keyword: Range,
    pub live_top_level_await_keyword: Range, // Excludes top-level await in dead branches

    pub exports_ref: Ref,
    pub module_ref: Ref,
    pub wrapper_ref: Ref,

    pub approximate_line_count: i32,
    pub nested_scope_slot_counts: SlotCounts,
    pub has_lazy_export: bool,

    // This is a list of CommonJS features. When a file uses CommonJS features,
    // it's not a candidate for "flat bundling" and must be wrapped in its own
    // closure. Note that this also includes top-level "return" but these aren't
    // here because only the parser checks those.
    pub uses_exports_ref: bool,
    pub uses_module_ref: bool,
    pub exports_kind: ExportsKind,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct TSEnumValue<'a> {
    pub string: Option<&'a [u16]>, // Use this if it's not nil
    pub number: f64,               // Use this if "string" is nil
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum ConstValueKind {
    #[default]
    ConstValueNone,
    ConstValueNull,
    ConstValueUndefined,
    ConstValueTrue,
    ConstValueFalse,
    ConstValueNumber,
    ConstValueString,
}

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct ConstValue<'a> {
    pub number: f64,       // Use this for "ConstValueNumber"
    pub string: &'a [u16], // Use this for "ConstValueString"
    pub kind: ConstValueKind,
}

pub fn expr_to_const_value<'a>(expr: &Expr<'a>) -> ConstValue<'a> {
    match &expr.data {
        E::ENull(_) => return ConstValue { kind: ConstValueNull, ..Default::default() },

        E::EUndefined(_) => return ConstValue { kind: ConstValueUndefined, ..Default::default() },

        E::EBoolean(v) => {
            if v.value {
                return ConstValue { kind: ConstValueTrue, ..Default::default() };
            } else {
                return ConstValue { kind: ConstValueFalse, ..Default::default() };
            }
        }

        E::ENumber(v) => {
            // Inline integers and other small numbers. Don't inline large
            // real numbers because people may not want them to be inlined
            // as it will increase the minified code size by too much.
            //
            // Note: What Go's conversion to an integer does with a number that
            // doesn't fit depends on the processor. This is what it does on
            // arm64 (the closest integer). The only number that it matters for
            // is 2^63, which isn't inlined by Go on x86.
            let as_int = v.value as i64;
            if v.value == as_int as f64 || strconv::format_float_g(v.value).len() <= 8 {
                return ConstValue { kind: ConstValueNumber, number: v.value, ..Default::default() };
            }
        }

        E::EString(v) => {
            // Deliberately only inline small strings. We don't want to always
            // inline all strings because they can be arbitrarily long.
            if v.value.len() <= 3 {
                return ConstValue { kind: ConstValueString, string: v.value, ..Default::default() };
            }
        }

        E::EBigInt(_) => {
            // I'm deliberately not inlining bigints here for the same reason (they can
            // be arbitrarily long).
        }

        _ => {}
    }
    ConstValue::default()
}

pub fn const_value_to_expr<'a>(alloc: Alloc<'a>, loc: Loc, value: ConstValue<'a>) -> Expr<'a> {
    match value.kind {
        ConstValueNull => Expr { loc, data: E::ENull(ENull) },
        ConstValueUndefined => Expr { loc, data: E::EUndefined(EUndefined) },
        ConstValueTrue => Expr { loc, data: E::EBoolean(EBoolean { value: true }) },
        ConstValueFalse => Expr { loc, data: E::EBoolean(EBoolean { value: false }) },
        ConstValueNumber => Expr { loc, data: E::ENumber(ENumber { value: value.number }) },
        ConstValueString => Expr {
            loc,
            data: E::EString(alloc.new_box(EString {
                value: value.string,
                legacy_octal_loc: Loc::default(),
                prefer_template: false,
                has_property_key_comment: false,
                contains_unique_key: false,
            })),
        },
        ConstValueNone => panic!("Internal error: invalid constant value"),
    }
}

#[derive(Clone, Default, Debug)]
pub struct NamedImport<'a> {
    pub alias: &'a [u8],

    // Parts within this file that use this import
    pub local_parts_with_uses: StdVec<u32>,

    pub alias_loc: Loc,
    pub namespace_ref: Ref,
    pub import_record_index: u32,

    // If true, the alias refers to the entire export namespace object of a
    // module. This is no longer represented as an alias called "*" because of
    // the upcoming "Arbitrary module namespace identifier names" feature:
    // https://github.com/tc39/ecma262/pull/2154
    pub alias_is_star: bool,

    // It's useful to flag exported imports because if they are in a TypeScript
    // file, we can't tell if they are a type or a value.
    pub is_exported: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct NamedExport {
    pub r#ref: Ref,
    pub alias_loc: Loc,
}

// Each file is made up of multiple parts, and each part consists of one or
// more top-level statements. Parts are used for tree shaking and code
// splitting analysis. Individual parts of a file can be discarded by tree
// shaking and can be assigned to separate chunks (i.e. output files) by code
// splitting.
#[derive(Default, Debug)]
pub struct Part<'a> {
    pub stmts: Vec<'a, Stmt<'a>>,
    pub scopes: StdVec<ScopeId>,

    // Each is an index into the file-level import record list
    pub import_record_indices: StdVec<u32>,

    // All symbols that are declared in this part. Note that a given symbol may
    // have multiple declarations, and so may end up being declared in multiple
    // parts (e.g. multiple "var" declarations with the same name). Also note
    // that this list isn't deduplicated and may contain duplicates.
    pub declared_symbols: StdVec<DeclaredSymbol>,

    // An estimate of the number of uses of all symbols used within this part.
    pub symbol_uses: HashMap<Ref, SymbolUse>,

    // An estimate of the number of uses of all symbols used as the target of
    // function calls within this part.
    pub symbol_call_uses: HashMap<Ref, SymbolCallUse>,

    // This tracks property accesses off of imported symbols. We don't know
    // during parsing if an imported symbol is going to be an inlined enum
    // value or not. This is only known during linking. So we defer adding
    // a dependency on these imported symbols until we know whether the
    // property access is an inlined enum value or not.
    pub import_symbol_property_uses: HashMap<Ref, HashMap<&'a [u8], SymbolUse>>,

    // The indices of the other parts in this file that are needed if this part
    // is needed.
    pub dependencies: StdVec<Dependency>,

    // If true, this part can be removed if none of the declared symbols are
    // used. If the file containing this part is imported, then all parts that
    // don't have this flag enabled must be included.
    pub can_be_removed_if_unused: bool,

    // This is used for generated parts that we don't want to be present if they
    // aren't needed. This enables tree shaking for these parts even if global
    // tree shaking isn't enabled.
    pub force_tree_shaking: bool,

    // This is true if this file has been marked as live by the tree shaking
    // algorithm.
    pub is_live: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Dependency {
    pub source_index: u32,
    pub part_index: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct DeclaredSymbol {
    pub r#ref: Ref,
    pub is_top_level: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct SymbolUse {
    pub count_estimate: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct SymbolCallUse {
    pub call_count_estimate: u32,
    pub single_arg_non_spread_call_count_estimate: u32,
}

// For readability, the names of certain automatically-generated symbols are
// derived from the file name. For example, instead of the CommonJS wrapper for
// a file being called something like "require273" it can be called something
// like "require_react" instead. This function generates the part of these
// identifiers that's specific to the file path. It can take both an absolute
// path (OS-specific) and a path in the source code (OS-independent).
//
// Note that these generated names do not at all relate to the correctness of
// the code as far as avoiding symbol name collisions. These names still go
// through the renaming logic that all other symbols go through to avoid name
// collisions.
pub fn generate_non_unique_name_from_path(path: &str) -> String {
    // Get the file name without the extension
    let (dir, mut base, _) = logger::platform_independent_path_dir_base_ext(path);

    // If the name is "index", use the directory name instead. This is because
    // many packages in npm use the file name "index.js" because it triggers
    // node's implicit module resolution rules that allows you to import it by
    // just naming the directory.
    if base == "index" {
        let (_, dir_base, _) = logger::platform_independent_path_dir_base_ext(dir);
        if !dir_base.is_empty() {
            base = dir_base;
        }
    }

    ensure_valid_identifier(base)
}

pub fn ensure_valid_identifier(base: &str) -> String {
    // Convert it to an ASCII identifier. Note: If you change this to a non-ASCII
    // identifier, you're going to potentially cause trouble with non-BMP code
    // points in target environments that don't support bracketed Unicode escapes.
    let mut bytes = String::new();
    let mut needs_gap = false;
    for c in base.chars() {
        if c.is_ascii_alphabetic() || (!bytes.is_empty() && c.is_ascii_digit()) {
            if needs_gap {
                bytes.push('_');
                needs_gap = false;
            }
            bytes.push(c);
        } else if !bytes.is_empty() {
            needs_gap = true;
        }
    }

    // Make sure the name isn't empty
    if bytes.is_empty() {
        return "_".to_string();
    }
    bytes
}
