use ast::{AssertOrWithKeyword, ImportItemStatus, ImportKind, ImportPhase, SymbolKind};
use helpers::GlobWildcard;
use js_ast::{
    CallKind, ConstValueKind, ExportsKind, LocalKind, ModuleType, OpCode, OptionalChain, PropertyKind, ScopeKind,
    StrictModeKind,
};

macro_rules! enum_table {
    ($to_name:ident, $from_name:ident, $ty:ty, [ $($variant:ident),* $(,)? ]) => {
        pub fn $to_name(v: $ty) -> &'static str {
            match v {
                $(<$ty>::$variant => stringify!($variant),)*
            }
        }

        pub fn $from_name(s: &str) -> Option<$ty> {
            match s {
                $(stringify!($variant) => Some(<$ty>::$variant),)*
                _ => None,
            }
        }
    };
}

enum_table!(
    op_code_name,
    parse_op_code,
    OpCode,
    [
        UnOpPos,
        UnOpNeg,
        UnOpCpl,
        UnOpNot,
        UnOpVoid,
        UnOpTypeof,
        UnOpDelete,
        UnOpPreDec,
        UnOpPreInc,
        UnOpPostDec,
        UnOpPostInc,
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
        BinOpComma,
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
    ]
);

enum_table!(
    property_kind_name,
    parse_property_kind,
    PropertyKind,
    [
        PropertyField,
        PropertyMethod,
        PropertyGetter,
        PropertySetter,
        PropertyAutoAccessor,
        PropertySpread,
        PropertyDeclareOrAbstract,
        PropertyClassStaticBlock,
    ]
);

enum_table!(call_kind_name, parse_call_kind, CallKind, [NormalCall, DirectEval, TargetWasOriginallyPropertyAccess]);

enum_table!(
    optional_chain_name,
    parse_optional_chain,
    OptionalChain,
    [OptionalChainNone, OptionalChainStart, OptionalChainContinue]
);

enum_table!(
    local_kind_name,
    parse_local_kind,
    LocalKind,
    [LocalVar, LocalLet, LocalConst, LocalUsing, LocalAwaitUsing]
);

enum_table!(
    scope_kind_name,
    parse_scope_kind,
    ScopeKind,
    [
        ScopeBlock,
        ScopeWith,
        ScopeLabel,
        ScopeClassName,
        ScopeClassBody,
        ScopeCatchBinding,
        ScopeEntry,
        ScopeFunctionArgs,
        ScopeFunctionBody,
        ScopeClassStaticInit,
    ]
);

enum_table!(
    strict_mode_kind_name,
    parse_strict_mode_kind,
    StrictModeKind,
    [
        SloppyMode,
        ExplicitStrictMode,
        ImplicitStrictModeClass,
        ImplicitStrictModeESM,
        ImplicitStrictModeTSAlwaysStrict,
        ImplicitStrictModeJSXAutomaticRuntime,
    ]
);

enum_table!(
    exports_kind_name,
    parse_exports_kind,
    ExportsKind,
    [ExportsNone, ExportsCommonJS, ExportsESM, ExportsESMWithDynamicFallback]
);

enum_table!(
    module_type_name,
    parse_module_type,
    ModuleType,
    [
        ModuleUnknown,
        ModuleCommonJS_CJS,
        ModuleCommonJS_CTS,
        ModuleCommonJS_PackageJSON,
        ModuleESM_MJS,
        ModuleESM_MTS,
        ModuleESM_PackageJSON,
    ]
);

enum_table!(
    const_value_kind_name,
    parse_const_value_kind,
    ConstValueKind,
    [
        ConstValueNone,
        ConstValueNull,
        ConstValueUndefined,
        ConstValueTrue,
        ConstValueFalse,
        ConstValueNumber,
        ConstValueString,
    ]
);

enum_table!(
    import_kind_name,
    parse_import_kind,
    ImportKind,
    [
        ImportEntryPoint,
        ImportStmt,
        ImportRequire,
        ImportDynamic,
        ImportRequireResolve,
        ImportAt,
        ImportComposesFrom,
        ImportURL,
    ]
);

enum_table!(import_phase_name, parse_import_phase, ImportPhase, [EvaluationPhase, DeferPhase, SourcePhase]);

enum_table!(
    assert_or_with_keyword_name,
    parse_assert_or_with_keyword,
    AssertOrWithKeyword,
    [AssertKeyword, WithKeyword]
);

enum_table!(
    symbol_kind_name,
    parse_symbol_kind,
    SymbolKind,
    [
        SymbolUnbound,
        SymbolHoisted,
        SymbolHoistedFunction,
        SymbolCatchIdentifier,
        SymbolGeneratorOrAsyncFunction,
        SymbolArguments,
        SymbolClass,
        SymbolClassInComputedPropertyKey,
        SymbolPrivateField,
        SymbolPrivateMethod,
        SymbolPrivateGet,
        SymbolPrivateSet,
        SymbolPrivateGetSetPair,
        SymbolPrivateStaticField,
        SymbolPrivateStaticMethod,
        SymbolPrivateStaticGet,
        SymbolPrivateStaticSet,
        SymbolPrivateStaticGetSetPair,
        SymbolLabel,
        SymbolTSEnum,
        SymbolTSNamespace,
        SymbolImport,
        SymbolConst,
        SymbolInjected,
        SymbolMangledProp,
        SymbolGlobalCSS,
        SymbolLocalCSS,
        SymbolOther,
    ]
);

enum_table!(
    import_item_status_name,
    parse_import_item_status,
    ImportItemStatus,
    [ImportItemNone, ImportItemGenerated, ImportItemMissing]
);

enum_table!(
    glob_wildcard_name,
    parse_glob_wildcard,
    GlobWildcard,
    [GlobNone, GlobAllExceptSlash, GlobAllIncludingSlash]
);

pub const PROPERTY_FLAG_NAMES: &[&str] = &["IsComputed", "IsStatic", "WasShorthand", "PreferQuotedKey"];

pub const ANNOTATION_FLAG_NAMES: &[&str] = &["CanBeRemovedIfUnused"];

pub const SYMBOL_FLAG_NAMES: &[&str] = &[
    "MustNotBeRenamed",
    "MustStartWithCapitalLetterForJSX",
    "DidKeepName",
    "PrivateSymbolMustBeLowered",
    "RemoveOverwrittenFunctionDeclaration",
    "DidWarnAboutCommonJSInESM",
    "CouldPotentiallyBeMutated",
    "WasExported",
    "IsEmptyFunction",
    "IsIdentityFunction",
    "CallCanBeUnwrappedIfUnused",
];

pub const IMPORT_RECORD_FLAG_NAMES: &[&str] = &[
    "IsUnused",
    "ContainsImportStar",
    "ContainsDefaultAlias",
    "ContainsESModuleAlias",
    "CallsRunTimeReExportFn",
    "WrapWithToESM",
    "WrapWithToCJS",
    "CallRuntimeRequire",
    "HandlesImportErrors",
    "WasOriginallyBareImport",
    "IsExternalWithoutSideEffects",
    "AssertTypeJSON",
    "ShouldNotBeExternalInMetafile",
    "WasLoadedWithEmptyLoader",
    "ContainsUniqueKey",
];

pub const PATH_FLAG_NAMES: &[&str] = &["Disabled"];

pub fn format_flags(bits: u64, names: &[&str]) -> String {
    let mut parts = Vec::new();
    let mut known: u64 = 0;
    for (i, &name) in names.iter().enumerate() {
        let mask = 1u64 << i;
        known |= mask;
        if (bits & mask) != 0 {
            parts.push(name.to_string());
        }
    }
    let rest = bits & !known;
    if rest != 0 {
        parts.push(format!("0x{rest:x}"));
    }
    parts.join("|")
}

pub fn parse_flags(s: &str, names: &[&str], max_mask: u64) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let mut bits: u64 = 0;
    for part in s.split('|') {
        if let Some(hex) = part.strip_prefix("0x") {
            let val = u64::from_str_radix(hex, 16).ok()?;
            if (val & !max_mask) != 0 {
                return None;
            }
            bits |= val;
        } else {
            let idx = names.iter().position(|&n| n == part)?;
            bits |= 1u64 << idx;
        }
    }
    Some(bits)
}
