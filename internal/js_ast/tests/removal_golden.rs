//! Replay the statement, class and binding fixtures from tools/oracle/js_ast/removal.go.
//! Regenerate with tools/run_oracle.sh js_ast.

use arena::{Alloc, Arena};
use ast::Ref;
use esbuild_js_ast::*;
use logger::Loc;

fn expr<'a>(alloc: Alloc<'a>, name: &str) -> Expr<'a> {
    let data = match name {
        "null" => E::ENull(ENull),
        "undefined" => E::EUndefined(EUndefined),
        "id" => E::EIdentifier(
            alloc.new_box(EIdentifier { r#ref: Ref { source_index: 0, inner_index: 7 }, ..Default::default() }),
        ),
        "call" => E::ECall(alloc.new_box(ECall { target: expr(alloc, "id"), ..Default::default() })),
        "array" | "array-call" => {
            let item = expr(alloc, if name == "array" { "null" } else { "call" });
            E::EArray(alloc.new_box(EArray { items: alloc.vec_from_std(vec![item]), ..Default::default() }))
        }
        _ => panic!("unknown expression {name}"),
    };
    Expr { data, ..Default::default() }
}

fn local<'a>(alloc: Alloc<'a>, name: &str) -> SLocal<'a> {
    let parts = name.split('/').collect::<Vec<_>>();
    let kind = [LocalVar, LocalLet, LocalConst, LocalUsing, LocalAwaitUsing][parts[1].parse::<usize>().unwrap()];
    let id = || Binding { data: B::BIdentifier(BIdentifier::default()), ..Default::default() };
    let binding = match parts[2] {
        "identifier" => id(),
        "object" => Binding { data: B::BObject(alloc.new_box(BObject::default())), ..Default::default() },
        pattern => {
            let mut item = ArrayBinding { binding: id(), ..Default::default() };
            match pattern {
                "array" => {}
                "default-id" => item.default_value_or_nil = Some(expr(alloc, "id")),
                "default-call" => item.default_value_or_nil = Some(expr(alloc, "call")),
                "nested" => item.binding.data = B::BArray(alloc.new_box(BArray::default())),
                _ => panic!("unknown binding {pattern}"),
            }
            let items = alloc.vec_from_std(vec![ArrayBinding::default(), item]);
            Binding { data: B::BArray(alloc.new_box(BArray { items, ..Default::default() })), ..Default::default() }
        }
    };
    let value_or_nil = (parts[3] != "none").then(|| expr(alloc, parts[3]));
    let decls = alloc.vec_from_std(vec![
        Decl { binding: id(), value_or_nil: Some(expr(alloc, "null")) },
        Decl { binding, value_or_nil },
    ]);
    SLocal { kind, decls, ..Default::default() }
}

fn block<'a>(alloc: Alloc<'a>, name: &str) -> SBlock<'a> {
    SBlock { stmts: alloc.vec_from_std(vec![stmt(alloc, name)]), ..Default::default() }
}

fn stmt<'a>(alloc: Alloc<'a>, name: &str) -> Stmt<'a> {
    let data = match name {
        "function" => S::SFunction(alloc.new_box(SFunction::default())),
        "empty" => S::SEmpty(SEmpty),
        "import" => S::SImport(alloc.new_box(SImport::default())),
        "from" => S::SExportFrom(alloc.new_box(SExportFrom::default())),
        "debugger" => S::SDebugger(SDebugger),
        "clause" => S::SExportClause(alloc.new_box(SExportClause::default())),
        "return" | "return-id" | "return-call" => {
            let value_or_nil = name.strip_prefix("return-").map(|x| expr(alloc, x));
            S::SReturn(alloc.new_box(SReturn { value_or_nil }))
        }
        "expr-id" | "expr-call" | "generated" => S::SExpr(alloc.new_box(SExpr {
            value: expr(alloc, name.strip_prefix("expr-").unwrap_or("call")),
            is_from_class_or_fn_that_can_be_removed_if_unused: name == "generated",
        })),
        "default-function" | "default-id" | "default-call" | "default-empty" => {
            let value = stmt(
                alloc,
                match name {
                    "default-id" => "expr-id",
                    "default-call" => "expr-call",
                    _ => name.strip_prefix("default-").unwrap(),
                },
            );
            S::SExportDefault(alloc.new_box(SExportDefault { value, ..Default::default() }))
        }
        "try-catch" | "try-call" | "try-return" => {
            let body = match name {
                "try-call" => "expr-call",
                "try-return" => "return",
                _ => "empty",
            };
            let mut catch = Catch::default();
            if name == "try-catch" {
                catch.block = block(alloc, "expr-call");
            }
            S::STry(alloc.new_box(STry {
                block: block(alloc, body),
                catch: Some(alloc.new_box(catch)),
                ..Default::default()
            }))
        }
        "finally-call" | "finally-return" | "finally-clause" => {
            let body = if name == "finally-call" { "expr-call" } else { name.strip_prefix("finally-").unwrap() };
            let finally = Finally { block: block(alloc, body), ..Default::default() };
            S::STry(alloc.new_box(STry {
                block: block(alloc, "empty"),
                finally: Some(alloc.new_box(finally)),
                ..Default::default()
            }))
        }
        _ if name.starts_with("local/") => S::SLocal(alloc.new_box(local(alloc, name))),
        _ => panic!("unknown statement {name}"),
    };
    Stmt { data, ..Default::default() }
}

fn class<'a>(alloc: Alloc<'a>, name: &str, use_define_for_class_fields: bool) -> Class<'a> {
    let value = |name| expr(alloc, name);
    let decorators = || alloc.vec_from_std(vec![Decorator { value: value("id"), ..Default::default() }]);
    let mut class = Class { use_define_for_class_fields, ..Default::default() };
    match name {
        "empty" => return class,
        "decorated" => {
            class.decorators = decorators();
            return class;
        }
        _ if name.starts_with("extends-") => {
            class.extends_or_nil = Some(value(name.strip_prefix("extends-").unwrap()));
            return class;
        }
        _ => {}
    }

    let mut p = Property::default();
    match name {
        "decorated-field" => p.decorators = decorators(),
        "missing-method" => p.kind = PropertyMethod,
        "computed-symbol-index" | "computed-index" => {
            p.flags = PROPERTY_IS_COMPUTED;
            p.key.data = E::EIndex(alloc.new_box(EIndex {
                target: value("id"),
                index: value("null"),
                is_symbol_instance: name == "computed-symbol-index",
                ..Default::default()
            }));
        }
        "computed-id" | "computed-null" | "computed-symbol" | "computed-dot" => {
            p.flags = PROPERTY_IS_COMPUTED;
            p.key = match name {
                "computed-id" => value("id"),
                "computed-null" => value("null"),
                _ => Expr {
                    data: E::EDot(alloc.new_box(EDot {
                        target: value("id"),
                        name: "x",
                        is_symbol_instance: name == "computed-symbol",
                        ..Default::default()
                    })),
                    ..Default::default()
                },
            };
        }
        "instance-call" => p.initializer_or_nil = Some(value("call")),
        "static-field" | "static-id" | "static-call" => {
            p.flags = PROPERTY_IS_STATIC;
            if name != "static-field" {
                p.initializer_or_nil = Some(value(name.strip_prefix("static-").unwrap()));
            }
        }
        "static-value" | "static-value-call" => {
            p.flags = PROPERTY_IS_STATIC;
            p.kind = PropertyAutoAccessor;
            p.value_or_nil = Some(value(if name == "static-value" { "id" } else { "call" }));
        }
        "static-block" | "static-block-call" | "static-block-return" | "block-then-call" => {
            let body = match name {
                "static-block-call" => "expr-call",
                "static-block-return" => "return",
                _ => "empty",
            };
            p.kind = PropertyClassStaticBlock;
            p.class_static_block =
                Some(alloc.new_box(ClassStaticBlock { block: block(alloc, body), ..Default::default() }));
            if name == "block-then-call" {
                let field = Property {
                    flags: PROPERTY_IS_STATIC,
                    initializer_or_nil: Some(value("call")),
                    ..Default::default()
                };
                class.properties = alloc.vec_from_std(vec![p, field]);
                return class;
            }
        }
        _ if name.starts_with("fn/") => {
            let parts = name.split('/').collect::<Vec<_>>();
            p.kind =
                [PropertyField, PropertyMethod, PropertyGetter, PropertySetter][parts[1].parse::<usize>().unwrap()];
            p.flags = PROPERTY_IS_STATIC;
            let arg = || Arg {
                binding: Binding { data: B::BIdentifier(BIdentifier::default()), ..Default::default() },
                ..Default::default()
            };
            let mut args = alloc.vec_from_std(vec![arg(), arg()]);
            if parts[2] == "true" {
                args[1].decorators = decorators();
            }
            p.value_or_nil = Some(Expr {
                data: E::EFunction(
                    alloc.new_box(EFunction { r#fn: Fn { args, ..Default::default() }, ..Default::default() }),
                ),
                ..Default::default()
            });
        }
        _ => panic!("unknown class {name}"),
    }
    class.properties = alloc.vec_from_std(vec![Property { key: value("null"), ..Default::default() }, p]);
    class
}

#[test]
fn statement_and_class_removal_matches_go() {
    let mut stmts = 0;
    let mut classes = 0;
    let mut invalid = 0;
    for line in include_str!("golden/js_ast.tsv").lines().filter(|x| x.starts_with("removal\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let arena = Arena::new();
        let alloc = arena.alloc();
        let is_unbound = |r: Ref| f[2] == "true" && r.inner_index == 7;
        let ctx = make_helper_context(&is_unbound);
        match f[1] {
            "stmts" => {
                let list: Vec<_> = f[4].split(',').filter(|x| *x != "none").map(|x| stmt(alloc, x)).collect();
                let flags = StmtsCanBeRemovedIfUnusedFlags(f[3].parse().unwrap());
                assert_eq!(ctx.stmts_can_be_removed_if_unused(&list, flags).to_string(), f[5], "{line}");
                stmts += 1;
            }
            "class" => {
                let make_class = || class(alloc, f[4], f[3] == "true");
                let expr =
                    Expr { data: E::EClass(alloc.new_box(EClass { class: make_class() })), ..Default::default() };
                let statement = || Stmt {
                    data: S::SClass(alloc.new_box(SClass { class: make_class(), ..Default::default() })),
                    ..Default::default()
                };
                let export = Stmt {
                    data: S::SExportDefault(alloc.new_box(SExportDefault { value: statement(), ..Default::default() })),
                    ..Default::default()
                };
                let actual = [
                    ctx.class_can_be_removed_if_unused(&make_class()),
                    ctx.expr_can_be_removed_if_unused(&expr),
                    ctx.stmts_can_be_removed_if_unused(&[statement()], Default::default()),
                    ctx.stmts_can_be_removed_if_unused(&[export], Default::default()),
                ];
                assert_eq!(actual.map(|x| x.to_string()), f[5..], "{line}");
                classes += 1;
            }
            "invalid-default" => {
                let err = std::panic::catch_unwind(|| {
                    let arena = Arena::new();
                    let stmt = stmt(arena.alloc(), "default-empty");
                    make_helper_context(&|_| false).stmts_can_be_removed_if_unused(&[stmt], Default::default())
                })
                .unwrap_err();
                let message =
                    err.downcast_ref::<&str>().copied().or_else(|| err.downcast_ref::<String>().map(String::as_str));
                assert_eq!(message, Some(f[2]), "{line}");
                invalid += 1;
            }
            "binding" | "decls" => {}
            kind => panic!("unknown removal case {kind}"),
        }
    }
    assert!(stmts >= 1872 && classes >= 124 && invalid == 1);
}

fn binding<'a>(alloc: Alloc<'a>, start: i32) -> Binding<'a> {
    let loc = Loc { start };
    let null = || Expr { loc: Loc { start: 25 }, data: E::ENull(ENull) };
    let data = match start {
        1 => {
            let items = alloc.vec_from_std(
                [2, 3, 4, 7]
                    .into_iter()
                    .map(|n| ArrayBinding {
                        binding: binding(alloc, n),
                        default_value_or_nil: (n == 2).then(null),
                        ..Default::default()
                    })
                    .collect(),
            );
            B::BArray(alloc.new_box(BArray { items, has_spread: true, ..Default::default() }))
        }
        3 => B::BMissing(BMissing),
        4 => {
            let properties = alloc.vec_from_std(vec![
                PropertyBinding {
                    key: null(),
                    value: binding(alloc, 5),
                    default_value_or_nil: Some(null()),
                    is_computed: true,
                    ..Default::default()
                },
                PropertyBinding { key: null(), value: binding(alloc, 6), is_spread: true, ..Default::default() },
            ]);
            B::BObject(alloc.new_box(BObject { properties, is_single_line: true, ..Default::default() }))
        }
        8 => B::BArray(alloc.new_box(BArray::default())),
        10 => B::BObject(alloc.new_box(BObject::default())),
        2 | 5 | 6 | 7 | 9 => B::BIdentifier(BIdentifier {
            r#ref: Ref { source_index: start as u32 + 10, inner_index: start as u32 + 20 },
        }),
        _ => panic!("unknown binding at {start}"),
    };
    Binding { data, loc }
}

fn converted_text(expr: &Expr) -> String {
    let value = match &expr.data {
        E::EIdentifier(e) => format!("{}.{}", e.r#ref.source_index, e.r#ref.inner_index),
        E::EMissing(_) => "hole".to_string(),
        E::ENull(_) => "null".to_string(),
        E::ESpread(e) => format!("...{}", converted_text(&e.value)),
        E::EBinary(e) => format!("({} {} {})", converted_text(&e.left), e.op as u8, converted_text(&e.right)),
        E::EArray(e) => {
            let items = e.items.iter().map(converted_text).collect::<Vec<_>>().join(",");
            format!("{}[{items}]", e.is_single_line)
        }
        E::EObject(e) => {
            let optional = |expr: &Option<Expr>| expr.as_ref().map(converted_text).unwrap_or_else(|| "-".to_string());
            let items = e
                .properties
                .iter()
                .map(|p| {
                    format!(
                        "{}.{}:{}:{}:{}",
                        p.kind as u8,
                        p.flags.0,
                        converted_text(&p.key),
                        optional(&p.value_or_nil),
                        optional(&p.initializer_or_nil)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{}{{{items}}}", e.is_single_line)
        }
        _ => panic!("unexpected converted expression {expr:?}"),
    };
    format!("{}:{value}", expr.loc.start)
}

#[test]
fn binding_walk_and_conversion_match_go() {
    let mut counts = (0, 0);
    for line in include_str!("golden/js_ast.tsv").lines().filter(|x| x.starts_with("removal\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let arena = Arena::new();
        let alloc = arena.alloc();
        let mut seen = Vec::new();
        let mut visit = |loc: Loc, b: &BIdentifier| {
            seen.push(format!("{}:{}.{}", loc.start, b.r#ref.source_index, b.r#ref.inner_index));
        };
        match f[1] {
            "binding" => {
                let start = f[2].parse().unwrap();
                let b = binding(alloc, start);
                for_each_identifier_binding(&b, &mut visit);
                assert_eq!(seen.join(","), f[3], "{line}");
                let left = convert_binding_to_expr(alloc, b, &mut None);
                let mut wrap = |loc: Loc, r: Ref| Expr {
                    loc: Loc { start: loc.start + 100 },
                    data: E::EIdentifier(alloc.new_box(EIdentifier {
                        r#ref: Ref { source_index: r.inner_index, inner_index: r.source_index },
                        ..Default::default()
                    })),
                };
                let right = convert_binding_to_expr(alloc, binding(alloc, start), &mut Some(&mut wrap));
                assert_eq!(converted_text(&left), f[4], "{line}");
                assert_eq!(converted_text(&right), f[5], "{line}");
                let stmt = assign_stmt(alloc, left, right);
                assert_eq!(stmt.loc.start.to_string(), f[6], "{line}");
                let S::SExpr(s) = stmt.data else { panic!("{line}") };
                assert_eq!(converted_text(&s.value), f[7], "{line}");
                counts.0 += 1;
            }
            "decls" => {
                let decls: Vec<_> = [3, 9, 4, 1, 8, 10]
                    .into_iter()
                    .take(f[2].parse().unwrap())
                    .map(|n| Decl {
                        binding: binding(alloc, n),
                        value_or_nil: Some(Expr { loc: Loc { start: 25 }, data: E::ENull(ENull) }),
                    })
                    .collect();
                for_each_identifier_binding_in_decls(&decls, &mut visit);
                assert_eq!(format!("[{}]", seen.join(",")), f[3], "{line}");
                counts.1 += 1;
            }
            _ => {}
        }
    }
    assert_eq!(counts, (6, 2));
}
