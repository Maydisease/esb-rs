//! Port of esbuild's "internal/js_ast/js_ast_test.go", and a comparison
//! against output captured from the real Go implementation (regenerate the
//! data with "tools/run_oracle.sh js_ast").

use arena::Arena;
use ast::Ref;
use esbuild_js_ast::*;
use logger::Loc;

#[test]
fn test_generate_non_unique_name_from_path() {
    assert_eq!(generate_non_unique_name_from_path("<stdin>"), "stdin");
    assert_eq!(generate_non_unique_name_from_path("foo/bar"), "bar");
    assert_eq!(generate_non_unique_name_from_path("foo/bar.js"), "bar");
    assert_eq!(generate_non_unique_name_from_path("foo/bar.min.js"), "bar_min");
    assert_eq!(generate_non_unique_name_from_path("trailing//slashes//"), "slashes");
    assert_eq!(generate_non_unique_name_from_path("path/with/spaces in name.js"), "spaces_in_name");
    assert_eq!(generate_non_unique_name_from_path("path\\on\\windows.js"), "windows");
    assert_eq!(generate_non_unique_name_from_path("node_modules/demo-pkg/index.js"), "demo_pkg");
    assert_eq!(generate_non_unique_name_from_path("node_modules\\demo-pkg\\index.js"), "demo_pkg");
    assert_eq!(generate_non_unique_name_from_path("123_invalid_identifier.js"), "invalid_identifier");
    assert_eq!(generate_non_unique_name_from_path("emoji 🍕 name.js"), "emoji_name");
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/js_ast.tsv");
    let (mut numbers, mut names, mut enums) = (0, 0, 0);

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        match f[0] {
            "number" => {
                let value = f64::from_bits(u64::from_str_radix(f[1], 16).unwrap());
                let expr = Expr { data: E::ENumber(ENumber { value }), loc: Loc::default() };
                let result = expr_to_const_value(&expr);
                assert_eq!((result.kind as u8).to_string(), f[2], "{context}: {value:e}");
                if result.kind == ConstValueNumber {
                    assert_eq!(result.number.to_bits(), value.to_bits(), "{context}");
                }
                numbers += 1;
            }

            "name" => {
                let path = String::from_utf8(unhex(f[1])).unwrap();
                assert_eq!(generate_non_unique_name_from_path(&path), f[2], "{context}: {path:?}");
                assert_eq!(ensure_valid_identifier(&path), f[3], "{context}: {path:?}");
                names += 1;
            }

            "enums" => {
                let actual = [
                    ScopeClassStaticInit as u8,
                    ImplicitStrictModeJSXAutomaticRuntime as u8,
                    ExportsESMWithDynamicFallback as u8,
                    ModuleESM_PackageJSON as u8,
                    ConstValueString as u8,
                    PropertyClassStaticBlock as u8,
                    LocalAwaitUsing as u8,
                ];
                let actual: Vec<String> = actual.iter().map(|value| value.to_string()).collect();
                assert_eq!(actual[..], f[1..], "{context}");
                enums += 1;
            }

            // These are checked in "helpers_golden.rs"
            "not" | "simplify_not" | "info" | "pair" | "eq" | "join" | "comma" | "assign" | "bigint" | "removal"
            | "helper" => {}

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    assert!(numbers >= 3000 && names >= 4000 && enums == 1);
}

#[test]
fn const_values() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let loc = Loc { start: 7 };
    let expr = |data| Expr { data, loc };
    let string = |text: &str| {
        let value: Vec<u16> = text.encode_utf16().collect();
        expr(E::EString(alloc.new_box(EString {
            value: alloc.slice(&value),
            legacy_octal_loc: Loc::default(),
            prefer_template: false,
            has_property_key_comment: false,
            contains_unique_key: false,
        })))
    };

    assert_eq!(expr_to_const_value(&expr(E::ENull(ENull))).kind, ConstValueNull);
    assert_eq!(expr_to_const_value(&expr(E::EUndefined(EUndefined))).kind, ConstValueUndefined);
    assert_eq!(expr_to_const_value(&expr(E::EBoolean(EBoolean { value: true }))).kind, ConstValueTrue);
    assert_eq!(expr_to_const_value(&expr(E::EBoolean(EBoolean { value: false }))).kind, ConstValueFalse);
    assert_eq!(expr_to_const_value(&expr(E::EThis(EThis))).kind, ConstValueNone);
    assert_eq!(expr_to_const_value(&expr(E::EBigInt(alloc.new_box(EBigInt { value: "1" })))).kind, ConstValueNone);

    // Only short strings are inlined
    let short = expr_to_const_value(&string("abc"));
    assert_eq!(short.kind, ConstValueString);
    assert_eq!(short.string, &[97, 98, 99]);
    assert_eq!(expr_to_const_value(&string("abcd")).kind, ConstValueNone);
    assert_eq!(expr_to_const_value(&string("")).kind, ConstValueString);

    // And back again
    for original in [
        expr(E::ENull(ENull)),
        expr(E::EUndefined(EUndefined)),
        expr(E::EBoolean(EBoolean { value: true })),
        expr(E::EBoolean(EBoolean { value: false })),
        expr(E::ENumber(ENumber { value: 1.5 })),
        string("xy"),
    ] {
        let value = expr_to_const_value(&original);
        let result = const_value_to_expr(alloc, Loc { start: 9 }, value);
        assert_eq!(result.loc, Loc { start: 9 });
        assert_eq!(expr_to_const_value(&result), value);
        assert_eq!(std::mem::discriminant(&result.data), std::mem::discriminant(&original.data));
    }
}

#[test]
fn scopes() {
    let mut tree = ScopeTree::default();
    let module = tree.new_scope(Scope { kind: ScopeEntry, ..Default::default() });
    let function = tree.new_scope(Scope { kind: ScopeFunctionBody, parent: Some(module), ..Default::default() });
    let class = tree.new_scope(Scope {
        kind: ScopeClassBody,
        parent: Some(function),
        strict_mode: ImplicitStrictModeClass,
        ..Default::default()
    });
    let block = tree.new_scope(Scope { kind: ScopeBlock, parent: Some(class), ..Default::default() });
    let other = tree.new_scope(Scope { kind: ScopeBlock, parent: Some(module), ..Default::default() });
    tree[module].children.extend([function, other]);
    tree[function].children.push(class);
    tree[class].children.push(block);

    // A scope that already has a strict mode keeps it, along with everything inside it
    tree.recursive_set_strict_mode(function, ExplicitStrictMode);
    assert_eq!(tree[module].strict_mode, SloppyMode);
    assert_eq!(tree[function].strict_mode, ExplicitStrictMode);
    assert_eq!(tree[class].strict_mode, ImplicitStrictModeClass);
    assert_eq!(tree[block].strict_mode, SloppyMode);
    assert_eq!(tree[other].strict_mode, SloppyMode);

    tree.recursive_set_strict_mode(module, ImplicitStrictModeESM);
    assert_eq!(tree[module].strict_mode, ImplicitStrictModeESM);
    assert_eq!(tree[function].strict_mode, ExplicitStrictMode);
    assert_eq!(tree[other].strict_mode, ImplicitStrictModeESM);

    assert!(ScopeEntry.stops_hoisting() && ScopeFunctionArgs.stops_hoisting() && ScopeClassStaticInit.stops_hoisting());
    assert!(!ScopeBlock.stops_hoisting() && !ScopeCatchBinding.stops_hoisting());

    // Sibling namespace blocks share their exported members
    let members = tree.new_ts_namespace_members();
    let namespace = |tree: &mut ScopeTree, arg: u32| {
        tree.new_scope(Scope {
            kind: ScopeEntry,
            parent: Some(module),
            ts_namespace: Some(Box::new(TSNamespaceScope {
                exported_members: members,
                lazily_generated_propery_accesses: Default::default(),
                arg_ref: Ref { source_index: 0, inner_index: arg },
                is_enum_scope: false,
            })),
            ..Default::default()
        })
    };
    let first = namespace(&mut tree, 1);
    let second = namespace(&mut tree, 2);
    let id = tree[first].ts_namespace.as_ref().unwrap().exported_members;
    tree[id].insert(
        b"y",
        TSNamespaceMember {
            data: TSNamespaceMemberData::TSNamespaceMemberProperty(TSNamespaceMemberProperty),
            loc: Loc { start: 3 },
            is_enum_value: false,
        },
    );
    let id = tree[second].ts_namespace.as_ref().unwrap().exported_members;
    assert_eq!(tree[id][&b"y"[..]].loc, Loc { start: 3 });

    assert!(ExportsCommonJS.is_dynamic() && ExportsESMWithDynamicFallback.is_dynamic());
    assert!(!ExportsNone.is_dynamic() && !ExportsESM.is_dynamic());
    assert!(ModuleCommonJS_CTS.is_common_js() && !ModuleCommonJS_CTS.is_esm());
    assert!(ModuleESM_MJS.is_esm() && ModuleESM_PackageJSON.is_esm() && !ModuleESM_MTS.is_common_js());
    assert!(!ModuleUnknown.is_common_js() && !ModuleUnknown.is_esm());
    assert_eq!(NS_EXPORT_PART_INDEX, 0);
}

// The result of parsing a file has to be able to move to another thread
#[test]
fn an_ast_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<AST>();
    assert_send::<Part>();
    assert_send::<Stmt>();
    assert_send::<ScopeTree>();
}

// "let [a, {b: c = 1, ...d}, ...e] = x" as an expression
#[test]
fn convert_binding_to_expr_test() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let at = |start: i32| Loc { start };
    let identifier = |start: i32, inner_index: u32| Binding {
        loc: at(start),
        data: B::BIdentifier(BIdentifier { r#ref: Ref { source_index: 0, inner_index } }),
    };
    let key = |start: i32| Expr { loc: at(start), data: E::ENumber(ENumber { value: start as f64 }) };

    let mut properties = alloc.new_vec();
    properties.push(
        alloc,
        PropertyBinding {
            key: key(10),
            value: identifier(11, 3),
            default_value_or_nil: Some(Expr { loc: at(12), data: E::ENumber(ENumber { value: 1.0 }) }),
            is_computed: true,
            ..Default::default()
        },
    );
    properties
        .push(alloc, PropertyBinding { key: key(13), value: identifier(14, 4), is_spread: true, ..Default::default() });
    let object = Binding {
        loc: at(9),
        data: B::BObject(alloc.new_box(BObject { properties, is_single_line: true, ..Default::default() })),
    };

    let mut items = alloc.new_vec();
    items.push(alloc, ArrayBinding { binding: identifier(1, 1), ..Default::default() });
    items.push(
        alloc,
        ArrayBinding { binding: Binding { loc: at(2), data: B::BMissing(BMissing) }, ..Default::default() },
    );
    items.push(alloc, ArrayBinding { binding: object, ..Default::default() });
    items.push(alloc, ArrayBinding { binding: identifier(20, 5), ..Default::default() });
    let binding = Binding {
        loc: at(0),
        data: B::BArray(alloc.new_box(BArray { items, has_spread: true, ..Default::default() })),
    };

    let result = convert_binding_to_expr(alloc, binding, &mut None);
    assert_eq!(result.loc, at(0));
    let E::EArray(array) = &result.data else { panic!() };
    assert!(!array.is_single_line);
    assert_eq!(array.items.len(), 4);
    assert!(matches!(&array.items[0].data, E::EIdentifier(id) if id.r#ref.inner_index == 1));
    assert!(matches!(array.items[1].data, E::EMissing(_)) && array.items[1].loc == at(2));

    let E::EObject(object) = &array.items[2].data else { panic!() };
    assert!(object.is_single_line);
    let first = &object.properties[0];
    assert_eq!((first.kind, first.flags), (PropertyField, PROPERTY_IS_COMPUTED));
    assert_eq!(first.key.loc, at(10));
    assert!(matches!(&first.value_or_nil.as_ref().unwrap().data, E::EIdentifier(id) if id.r#ref.inner_index == 3));
    assert!(matches!(&first.initializer_or_nil.as_ref().unwrap().data, E::ENumber(n) if n.value == 1.0));
    let second = &object.properties[1];
    assert_eq!((second.kind, second.flags), (PropertySpread, PropertyFlags::default()));
    assert!(second.initializer_or_nil.is_none());

    // Only the last item of an array with a spread is the spread
    let E::ESpread(spread) = &array.items[3].data else { panic!() };
    assert_eq!(array.items[3].loc, at(20));
    assert!(matches!(&spread.value.data, E::EIdentifier(id) if id.r#ref.inner_index == 5));

    // A default value turns into an assignment, and identifiers can be replaced
    let mut items = alloc.new_vec();
    items.push(
        alloc,
        ArrayBinding {
            binding: identifier(1, 7),
            default_value_or_nil: Some(Expr { loc: at(2), data: E::ENull(ENull) }),
            ..Default::default()
        },
    );
    let binding = Binding { loc: at(0), data: B::BArray(alloc.new_box(BArray { items, ..Default::default() })) };
    let mut seen = Vec::new();
    let mut wrap = |loc: Loc, r: Ref| {
        seen.push((loc, r.inner_index));
        Expr { loc, data: E::EThis(EThis) }
    };
    let result = convert_binding_to_expr(alloc, binding, &mut Some(&mut wrap));
    let E::EArray(array) = &result.data else { panic!() };
    let E::EBinary(assignment) = &array.items[0].data else { panic!() };
    assert_eq!((assignment.op, array.items[0].loc), (BinOpAssign, at(1)));
    assert!(matches!(assignment.left.data, E::EThis(_)) && matches!(assignment.right.data, E::ENull(_)));
    assert_eq!(seen, [(at(1), 7)]);

    let stmt = assign_stmt(alloc, Expr { loc: at(5), data: E::EThis(EThis) }, Expr::default());
    assert!(matches!(&stmt.data, S::SExpr(s) if matches!(&s.value.data, E::EBinary(e) if e.op == BinOpAssign)));
    assert_eq!(stmt.loc, at(5));
}
