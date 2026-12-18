use go_std::FxHashMap as HashMap;

use arena::{Alloc, Arena};
use ast::{
    make_index32, AssertOrWithKeyword, CharFreq, ImportItemStatus, ImportKind, ImportPhase, ImportRecord,
    ImportRecordFlags, LocRef, Ref, SlotCounts, Symbol, SymbolFlags, SymbolKind, INVALID_REF,
};
use esbuild_js_ast_text::{dump, load, try_load};
use helpers::GlobWildcard;
use js_ast::*;
use logger::{Loc, PathFlags, Range, Span};

fn base_ast<'a>(alloc: Alloc<'a>) -> AST<'a> {
    let mut scopes = ScopeTree::default();
    let root = scopes.new_scope(Scope::default());
    AST {
        module_type_data: ModuleTypeData::default(),
        parts: vec![Part { stmts: alloc.new_vec(), ..Default::default() }],
        symbols: Vec::new(),
        expr_comments: HashMap::default(),
        scopes,
        module_scope: root,
        char_freq: None,
        manifest_for_yarn_pnp: None,
        hashbang: &[],
        directives: Vec::new(),
        url_for_css: String::new(),
        top_level_symbol_to_parts_from_parser: HashMap::default(),
        ts_enums: HashMap::default(),
        const_values: HashMap::default(),
        mangled_props: HashMap::default(),
        reserved_props: HashMap::default(),
        import_records: Vec::new(),
        named_imports: HashMap::default(),
        named_exports: HashMap::default(),
        export_star_import_records: Vec::new(),
        source_map_comment: Span::default(),
        export_keyword: Range::default(),
        top_level_await_keyword: Range::default(),
        live_top_level_await_keyword: Range::default(),
        exports_ref: Ref::default(),
        module_ref: Ref::default(),
        wrapper_ref: Ref::default(),
        approximate_line_count: 0,
        nested_scope_slot_counts: SlotCounts::default(),
        has_lazy_export: false,
        uses_exports_ref: false,
        uses_module_ref: false,
        exports_kind: ExportsKind::ExportsNone,
    }
}

#[test]
fn string_bytes_utf16_boundaries() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let mut ast = base_ast(alloc);

    // Every byte 0x00..=0xFF in raw bytes
    let all_bytes: Vec<u8> = (0u8..=255).collect();
    ast.hashbang = alloc.slice(&all_bytes);

    // Boundary ASCII & Unicode scalar values in UTF-8 str
    let boundary_str = "\u{0000}\u{0009}\u{000a}\u{000d}\u{001f} !\"\\~}\u{007f}\u{0080}\u{07ff}\u{0800}\u{d7ff}\u{e000}\u{ffff}\u{10000}\u{10ffff}";
    ast.url_for_css = boundary_str.to_string();

    // Boundary u16 code units including lone surrogates and ASCII boundary chars
    let boundary_u16: Vec<u16> = vec![
        0x0000, 0x0009, 0x000A, 0x000D, 0x001F, 0x0020, 0x0021, 0x0022, 0x005C, 0x007D, 0x007E, 0x007F, 0x0080, 0xD7FF,
        0xD800, 0xDBFF, 0xDC00, 0xDFFF, 0xE000, 0xFFFF,
    ];
    ast.parts[0].stmts = alloc.vec_from_std(vec![Stmt {
        loc: Loc { start: 0 },
        data: S::SExpr(alloc.new_box(SExpr {
            value: Expr {
                loc: Loc { start: 0 },
                data: E::EString(alloc.new_box(EString { value: alloc.slice(&boundary_u16), ..Default::default() })),
            },
            is_from_class_or_fn_that_can_be_removed_if_unused: false,
        })),
    }]);

    let text = dump(&ast);
    // Verify pure printable ASCII + '\n'
    for b in text.bytes() {
        assert!(b == b'\n' || (0x20..=0x7E).contains(&b), "non-ASCII byte 0x{b:02x} in dump");
    }
    // Check exact escaping at 0x1F / 0x20 and 0x7E / 0x7F boundaries
    assert!(text.contains(r##"\u{1f} !\"\\~}\u{7f}\u{80}"##));
    assert!(text.contains(r##"\x1f !\"#"##));
    assert!(text.contains(r##"}~\x7f\x80"##));
    assert!(text.contains(r##"\u001f !\"\\}~\u007f\u0080"##));
    assert!(text.contains(r##"\ud800\udbff\udc00\udfff"##));

    let loaded = load(&text, alloc);
    assert_eq!(loaded.hashbang, all_bytes.as_slice());
    assert_eq!(loaded.url_for_css, boundary_str);
    match &loaded.parts[0].stmts[0].data {
        S::SExpr(se) => match &se.value.data {
            E::EString(es) => assert_eq!(es.value, boundary_u16.as_slice()),
            _ => unreachable!(),
        },
        _ => unreachable!(),
    }
    assert_eq!(dump(&loaded), text);
}

#[test]
fn float_bit_exact_round_trip() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    #[allow(clippy::excessive_precision)]
    let values: &[f64] = &[
        0.0,
        -0.0,
        1.0,
        -1.0,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MIN,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::from_bits(1),
        f64::from_bits(0x8000_0000_0000_0001),
        1053.74566650390625,
        f64::from_bits(0x7ff8_0000_0000_0001),
        f64::from_bits(0xfff8_0000_0000_1234),
        f64::from_bits(0x7ff0_0000_0000_0001),
    ];

    let mut items = Vec::new();
    for (i, &v) in values.iter().enumerate() {
        items.push(Expr { loc: Loc { start: i as i32 }, data: E::ENumber(ENumber { value: v }) });
    }
    let mut ast = base_ast(alloc);
    ast.parts[0].stmts = alloc.vec_from_std(vec![Stmt {
        loc: Loc { start: 0 },
        data: S::SExpr(alloc.new_box(SExpr {
            value: Expr {
                loc: Loc { start: 0 },
                data: E::EArray(alloc.new_box(EArray { items: alloc.vec_from_std(items), ..Default::default() })),
            },
            is_from_class_or_fn_that_can_be_removed_if_unused: false,
        })),
    }]);

    let text = dump(&ast);
    let loaded = load(&text, alloc);
    assert_eq!(dump(&loaded), text);
    match &loaded.parts[0].stmts[0].data {
        S::SExpr(se) => match &se.value.data {
            E::EArray(arr) => {
                assert_eq!(arr.items.len(), values.len());
                for (item, &expected) in arr.items.iter().zip(values) {
                    match &item.data {
                        E::ENumber(n) => {
                            assert_eq!(n.value.to_bits(), expected.to_bits());
                        }
                        _ => unreachable!(),
                    }
                }
            }
            _ => unreachable!(),
        },
        _ => unreachable!(),
    }
}

#[test]
fn integer_ref_index_and_flag_boundaries() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let mut ast = base_ast(alloc);
    ast.approximate_line_count = i32::MIN;
    ast.export_keyword = Range { loc: Loc { start: i32::MIN }, len: i32::MAX };
    ast.exports_ref = Ref { source_index: 0, inner_index: 0 };
    ast.module_ref = Ref { source_index: u32::MAX, inner_index: u32::MAX - 1 };
    ast.wrapper_ref = INVALID_REF;
    ast.nested_scope_slot_counts = SlotCounts([0, 1, u32::MAX - 1, u32::MAX]);
    ast.symbols.push(Symbol {
        original_name: alloc.slice(b"s"),
        kind: SymbolKind::SymbolOther,
        link: ast::AtomicRef::new(Ref { source_index: u32::MAX - 1, inner_index: u32::MAX }),
        use_count_estimate: u32::MAX,
        chunk_index: make_index32(0),
        nested_scope_slot: make_index32(u32::MAX - 1),
        flags: SymbolFlags(u16::MAX),
        import_item_status: ImportItemStatus::ImportItemMissing,
        namespace_alias: None,
    });
    ast.import_records.push(ImportRecord {
        flags: ImportRecordFlags(u16::MAX),
        path: logger::Path { flags: PathFlags(u8::MAX), ..Default::default() },
        ..Default::default()
    });
    let mut cf = CharFreq([0; 64]);
    cf.0[0] = i32::MIN;
    cf.0[63] = i32::MAX;
    ast.char_freq = Some(Box::new(cf));

    let text = dump(&ast);
    let loaded = load(&text, alloc);
    assert_eq!(dump(&loaded), text);
    assert_eq!(loaded.approximate_line_count, i32::MIN);
    assert_eq!(loaded.export_keyword, Range { loc: Loc { start: i32::MIN }, len: i32::MAX });
    assert_eq!(loaded.module_ref, Ref { source_index: u32::MAX, inner_index: u32::MAX - 1 });
    assert_eq!(loaded.wrapper_ref, INVALID_REF);
    assert_eq!(loaded.symbols[0].flags.0, u16::MAX);
    assert_eq!(loaded.import_records[0].flags.0, u16::MAX);
    assert_eq!(loaded.import_records[0].path.flags.0, u8::MAX);
    assert_eq!(loaded.char_freq.as_ref().unwrap().0[0], i32::MIN);
    assert_eq!(loaded.char_freq.as_ref().unwrap().0[63], i32::MAX);
}

#[test]
fn canonical_scope_reordering_and_dead_scopes() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let mut scopes = ScopeTree::default();
    // Create child BEFORE parent, plus an unreferenced dead scope
    let dead = scopes.new_scope(Scope { contains_direct_eval: true, ..Default::default() });
    let _ = dead;
    let child = scopes.new_scope(Scope { kind: ScopeKind::ScopeBlock, ..Default::default() });
    let root = scopes.new_scope(Scope { kind: ScopeKind::ScopeEntry, children: vec![child], ..Default::default() });
    scopes[child].parent = Some(root);

    let mut ast = base_ast(alloc);
    ast.scopes = scopes;
    ast.module_scope = root;
    ast.parts[0].scopes = vec![root, child];

    let text = dump(&ast);
    assert!(text.contains("scopes [2] module_scope=0"));
    let loaded = load(&text, alloc);
    assert_eq!(loaded.scopes.scopes.len(), 2);
    assert_eq!(loaded.module_scope, ScopeId(0));
    assert_eq!(loaded.scopes[ScopeId(0)].children, vec![ScopeId(1)]);
    assert_eq!(loaded.scopes[ScopeId(1)].parent, Some(ScopeId(0)));
    assert_eq!(dump(&loaded), text);
}

#[test]
fn empty_ast_without_scopes() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let mut ast = base_ast(alloc);
    ast.scopes = ScopeTree::default();
    ast.parts.clear();
    let text = dump(&ast);
    assert!(text.contains("scopes [0]\n"));
    let loaded = load(&text, alloc);
    assert_eq!(dump(&loaded), text);
}

#[test]
fn all_enum_variants_round_trip() {
    let arena = Arena::new();
    let alloc = arena.alloc();

    // All 53 OpCodes
    let opcodes = [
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
    ];
    let mut stmts = Vec::new();
    for op in opcodes {
        stmts.push(Stmt {
            loc: Loc::default(),
            data: S::SExpr(alloc.new_box(SExpr {
                value: Expr {
                    loc: Loc::default(),
                    data: E::EUnary(alloc.new_box(EUnary { op, ..Default::default() })),
                },
                is_from_class_or_fn_that_can_be_removed_if_unused: false,
            })),
        });
    }
    let mut ast = base_ast(alloc);
    ast.parts[0].stmts = alloc.vec_from_std(stmts);

    // All 28 SymbolKinds
    let sym_kinds = [
        SymbolKind::SymbolUnbound,
        SymbolKind::SymbolHoisted,
        SymbolKind::SymbolHoistedFunction,
        SymbolKind::SymbolCatchIdentifier,
        SymbolKind::SymbolGeneratorOrAsyncFunction,
        SymbolKind::SymbolArguments,
        SymbolKind::SymbolClass,
        SymbolKind::SymbolClassInComputedPropertyKey,
        SymbolKind::SymbolPrivateField,
        SymbolKind::SymbolPrivateMethod,
        SymbolKind::SymbolPrivateGet,
        SymbolKind::SymbolPrivateSet,
        SymbolKind::SymbolPrivateGetSetPair,
        SymbolKind::SymbolPrivateStaticField,
        SymbolKind::SymbolPrivateStaticMethod,
        SymbolKind::SymbolPrivateStaticGet,
        SymbolKind::SymbolPrivateStaticSet,
        SymbolKind::SymbolPrivateStaticGetSetPair,
        SymbolKind::SymbolLabel,
        SymbolKind::SymbolTSEnum,
        SymbolKind::SymbolTSNamespace,
        SymbolKind::SymbolImport,
        SymbolKind::SymbolConst,
        SymbolKind::SymbolInjected,
        SymbolKind::SymbolMangledProp,
        SymbolKind::SymbolGlobalCSS,
        SymbolKind::SymbolLocalCSS,
        SymbolKind::SymbolOther,
    ];
    for kind in sym_kinds {
        ast.symbols.push(Symbol { kind, ..Default::default() });
    }

    // All 8 ImportKinds + 3 ImportPhases + 2 AssertOrWithKeywords + 3 GlobWildcards
    let import_kinds = [
        ImportKind::ImportEntryPoint,
        ImportKind::ImportStmt,
        ImportKind::ImportRequire,
        ImportKind::ImportDynamic,
        ImportKind::ImportRequireResolve,
        ImportKind::ImportAt,
        ImportKind::ImportComposesFrom,
        ImportKind::ImportURL,
    ];
    let phases = [ImportPhase::EvaluationPhase, ImportPhase::DeferPhase, ImportPhase::SourcePhase];
    let keywords = [AssertOrWithKeyword::AssertKeyword, AssertOrWithKeyword::WithKeyword];
    let wildcards = [GlobWildcard::GlobNone, GlobWildcard::GlobAllExceptSlash, GlobWildcard::GlobAllIncludingSlash];
    for (i, kind) in import_kinds.into_iter().enumerate() {
        ast.import_records.push(ImportRecord {
            kind,
            phase: phases[i % phases.len()],
            assert_or_with: Some(std::sync::Arc::new(ast::ImportAssertOrWith {
                keyword: keywords[i % keywords.len()],
                ..Default::default()
            })),
            glob_pattern: Some(std::sync::Arc::new(ast::GlobPattern {
                kind,
                parts: vec![helpers::GlobPart { prefix: format!("p{i}"), wildcard: wildcards[i % wildcards.len()] }],
                ..Default::default()
            })),
            ..Default::default()
        });
    }

    // All 10 ScopeKinds & 6 StrictModeKinds
    let scope_kinds = [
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
    ];
    let strict_modes = [
        SloppyMode,
        ExplicitStrictMode,
        ImplicitStrictModeClass,
        ImplicitStrictModeESM,
        ImplicitStrictModeTSAlwaysStrict,
        ImplicitStrictModeJSXAutomaticRuntime,
    ];
    for (i, kind) in scope_kinds.into_iter().enumerate() {
        let child = ast.scopes.new_scope(Scope {
            parent: Some(ScopeId(0)),
            kind,
            strict_mode: strict_modes[i % strict_modes.len()],
            label: LocRef { loc: Loc { start: i as i32 }, r#ref: Ref { source_index: 0, inner_index: i as u32 } },
            ..Default::default()
        });
        ast.scopes[ScopeId(0)].children.push(child);
    }

    // All 7 ModuleTypes & 4 ExportsKinds
    for mt in [
        ModuleUnknown,
        ModuleCommonJS_CJS,
        ModuleCommonJS_CTS,
        ModuleCommonJS_PackageJSON,
        ModuleESM_MJS,
        ModuleESM_MTS,
        ModuleESM_PackageJSON,
    ] {
        ast.module_type_data.r#type = mt;
        let text = dump(&ast);
        let loaded = load(&text, alloc);
        assert_eq!(dump(&loaded), text);
    }
    for ek in [ExportsNone, ExportsCommonJS, ExportsESM, ExportsESMWithDynamicFallback] {
        ast.exports_kind = ek;
        let text = dump(&ast);
        let loaded = load(&text, alloc);
        assert_eq!(dump(&loaded), text);
    }
}

#[test]
fn malformed_inputs_return_errors() {
    let arena = Arena::new();
    let alloc = arena.alloc();

    let bad_inputs = [
        "",
        "NOT_AST\n",
        "AST\n   exports_kind: ExportsNone\n",
        "AST\n  exports_kind: Bogus\n",
        "AST\n  exports_kind: ExportsNone\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [0]\n  scopes [0]\n  parts [0]\nTRAILING\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  nested_scope_slot_counts: [1, 2, 3]\n  symbols [0]\n  scopes [0]\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  nested_scope_slot_counts: [1, 2, 3, 4, 5]\n  symbols [0]\n  scopes [0]\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  char_freq: [0, 1]\n  symbols [0]\n  scopes [0]\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [1]\n    1: Symbol \"a\" kind=SymbolOther link=invalid\n  scopes [0]\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [1]\n    0: Symbol \"a\" kind=SymbolOther link=invalid flags=0x10000\n  scopes [0]\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [0]\n  scopes [1] module_scope=1\n    0: Scope kind=ScopeBlock strict=SloppyMode\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [0]\n  scopes [1] module_scope=0\n    0: Scope kind=ScopeBlock strict=SloppyMode parent=1\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  hashbang: b\"\\x1\"\n  symbols [0]\n  scopes [0]\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  url_for_css: \"\\u{d800}\"\n  symbols [0]\n  scopes [0]\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  url_for_css: \"unterminated\n  symbols [0]\n  scopes [0]\n  parts [0]\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [0]\n  scopes [0]\n  parts [1]\n    0: Part\n      stmts [1]\n        SExpr @0\n          value: ENumber @0 nan:0x0000000000000000\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [0]\n  scopes [0]\n  parts [1]\n    0: Part\n      stmts [1]\n        SExpr @0\n          value: ENumber @0 NaN\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [0]\n  scopes [0]\n  parts [1]\n    0: Part\n      stmts [1]\n        SUnknown @0\n",
        "AST\n  exports_kind: ExportsNone\n  exports_ref: 0:0\n  module_ref: 0:0\n  wrapper_ref: 0:0\n  symbols [0]\n  scopes [0]\n  parts [1]\n    0: Part\n      stmts [1]\n        SExpr @0\n          value: EUnknown @0\n",
    ];

    for (i, input) in bad_inputs.iter().enumerate() {
        let res = try_load(input, alloc);
        assert!(res.is_err(), "expected error on malformed case {i}: {input:?}");
        // Exercise Display impl on LoadError
        let msg = res.unwrap_err().to_string();
        assert!(msg.starts_with("line "));
    }
}

#[test]
#[should_panic(expected = "js_ast_text::load failed")]
fn load_panics_on_malformed_input() {
    let arena = Arena::new();
    let _ = load("not an AST\n", arena.alloc());
}
