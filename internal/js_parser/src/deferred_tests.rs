//! Replay the diagnostic scenarios from tools/oracle/js_parser/deferred_test.go.
use super::*;
use std::fmt::Write;

fn r(start: i32, len: i32) -> Range {
    Range { loc: Loc { start }, len }
}

fn assignment<'a>(p: &mut Parser<'a>, script: &str) -> Expr<'a> {
    let alloc = p.alloc;
    let id = p.store_name_in_ref(&js_lexer::MaybeSubstring { string: "a".into(), start: ast::make_index32(0) });
    let mut expr = Expr {
        data: E::EIdentifier(alloc.new_box(js_ast::EIdentifier { r#ref: id, ..Default::default() })),
        ..Default::default()
    };
    let string = |value| E::EString(alloc.new_box(js_ast::EString { value, ..Default::default() }));
    for k in script.bytes() {
        let data = match k {
            b'-' => E::EMissing(js_ast::EMissing),
            b'a' => continue,
            b'd' => E::EDot(alloc.new_box(js_ast::EDot { target: expr, name: "π", ..Default::default() })),
            b'i' | b'w' | b'j' => {
                let data = match k {
                    b'w' => string(&[0xd800]),
                    b'j' => E::ENumber(js_ast::ENumber::default()),
                    _ => string(alloc.slice(&helpers::string_to_utf16("key'\nπ".as_bytes()))),
                };
                E::EIndex(alloc.new_box(js_ast::EIndex {
                    target: expr,
                    index: Expr { data, ..Default::default() },
                    ..Default::default()
                }))
            }
            b'p' => E::EPrivateIdentifier(alloc.new_box(js_ast::EPrivateIdentifier {
                r#ref: p.store_name_in_ref(&js_lexer::MaybeSubstring {
                    string: "#private".into(),
                    start: Default::default(),
                }),
            })),
            b'n' => E::ENumber(js_ast::ENumber::default()),
            b's' => string(alloc.slice(&helpers::string_to_utf16("foo\n'π".as_bytes()))),
            b't' => string(&[0xd800]),
            b'u' => string(&[0xdfff]),
            b'z' => string(&[]),
            b'r' => E::EIdentifier(alloc.new_box(js_ast::EIdentifier {
                r#ref: p.store_name_in_ref(&js_lexer::MaybeSubstring {
                    string: "longName".into(),
                    start: Default::default(),
                }),
                ..Default::default()
            })),
            _ => panic!("unknown assignment {script}"),
        };
        expr = Expr { data, ..Default::default() };
    }
    expr
}

#[test]
fn deferred_golden() {
    check_golden("deferred", |options, source, log| {
        let arena = arena::Arena::new();
        let alloc = arena.alloc();
        let lexer = js_lexer::new_lexer(log.clone(), source, Default::default()).unwrap();
        let mut p = new_parser(alloc, log, source, lexer, Options::default());
        let mut b = String::new();
        let (kind, args) = options.split_once('/').unwrap();
        match kind {
            "merge" => {
                let mut args = args.split('/');
                let n = args.next().unwrap().parse().unwrap();
                let old = args.next().unwrap().parse::<usize>().unwrap();
                let extra = args.next().unwrap().parse::<usize>().unwrap();
                let mut to = DeferredErrors {
                    invalid_expr_default_value: r(1, 1),
                    invalid_expr_after_question: r(3, 1),
                    array_spread_feature: r(6, 3),
                    invalid_parens: [r(2, 1), r(4, 1)][..old].to_vec(),
                };
                DeferredErrors {
                    invalid_expr_default_value: r(0, n),
                    invalid_expr_after_question: r(2, n),
                    array_spread_feature: r(5, n),
                    invalid_parens: [r(10, 1), r(11, 1)][..extra].to_vec(),
                }
                .merge_into(&mut to);
                for x in [to.invalid_expr_default_value, to.invalid_expr_after_question, to.array_spread_feature]
                    .iter()
                    .chain(&to.invalid_parens)
                {
                    write!(b, "{}:{},", x.loc.start, x.len).unwrap();
                }
                p.log_deferred_arrow_arg_errors(&to);
            }
            "log" => {
                let (n, unsupported) = args.split_once('/').unwrap();
                let n = n.parse().unwrap();
                if unsupported == "true" {
                    p.options.unsupported_js_features = compat::ARRAY_SPREAD;
                }
                p.options.original_target_env = "es5".into();
                p.log_expr_errors(&DeferredErrors {
                    invalid_expr_default_value: r(1, n),
                    invalid_expr_after_question: r(3, n),
                    array_spread_feature: r(5, n),
                    ..Default::default()
                });
                p.log_arrow_arg_errors(&DeferredArrowArgErrors {
                    invalid_expr_await: r(9, n),
                    invalid_expr_yield: r(15, n),
                });
            }
            "nullish" => p.log_nullish_coalescing_error_precedence_error(args),
            "octal" => {
                while p.lexer.token != js_lexer::TEndOfFile {
                    let num = Expr { loc: p.lexer.loc(), data: E::ENumber(js_ast::ENumber { value: p.lexer.number }) };
                    p.check_for_legacy_octal_literal(&num);
                    if let Some(x) = p.legacy_octal_literals.get(&num.loc) {
                        write!(b, "{}:{},", x.loc.start, x.len).unwrap();
                    }
                    p.lexer.next().unwrap();
                }
                write!(b, "/{}", p.legacy_octal_literals.len()).unwrap();
            }
            "assign" => {
                let (suppress, script) = args.split_once('/').unwrap();
                p.suppress_warnings_about_weird_code = suppress.parse().unwrap();
                let expr = assignment(&mut p, script);
                p.log_assign_to_define(r(0, 1), "fallback", (script != "-").then_some(&expr));
                write!(b, "{}/{}", define_value_can_be_used_in_assign_target(&expr.data), p.key_name_for_error(&expr))
                    .unwrap();
            }
            "json" => {
                let text = std::str::from_utf8(&source.contents).unwrap();
                let entry = ast::AssertOrWithEntry {
                    key: helpers::string_to_utf16(b"type"),
                    value: helpers::string_to_utf16(b"json"),
                    key_loc: Loc { start: if text.starts_with('\'') { 0 } else { text.find("type").unwrap() as i32 } },
                    value_loc: Loc { start: text.find("json").unwrap() as i32 - 1 },
                    ..Default::default()
                };
                let record = ast::ImportRecord {
                    assert_or_with: Some(Arc::new(ast::ImportAssertOrWith {
                        entries: vec![
                            ast::AssertOrWithEntry { key: helpers::string_to_utf16(b"x"), ..Default::default() },
                            entry,
                        ],
                        ..Default::default()
                    })),
                    ..Default::default()
                };
                let notes = p.notes_for_assert_type_json(&record, args.as_bytes());
                p.log.add_error_with_notes(Some(&mut p.tracker), r(0, 1), "bad import", notes);
            }
            _ => panic!("unknown scenario {options}"),
        }
        b
    });
}
