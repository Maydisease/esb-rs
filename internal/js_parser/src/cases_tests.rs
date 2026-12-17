//! Replay the expression and statement scripts in tools/oracle/js_parser/cases_test.go.
use super::*;
use js_ast::{Case, Stmt, S};
use std::fmt::Write;

fn case_expr(alloc: Alloc<'_>, k: u8) -> Expr<'_> {
    let number = |value| E::ENumber(js_ast::ENumber { value });
    let data = match k {
        b'n' => E::ENull(js_ast::ENull),
        b'u' => E::EUndefined(js_ast::EUndefined),
        b't' | b'f' => E::EBoolean(js_ast::EBoolean { value: k == b't' }),
        b'0'..=b'2' => number(f64::from(k - b'0')),
        b'z' => number(-0.0),
        b'N' => number(f64::from_bits(0x7ff8000000000001)),
        b'M' => number(f64::MAX),
        b's' | b'S' => E::EString(alloc.new_box(js_ast::EString {
            value: if k == b's' { &[120] } else { &[0xd800, 0, 0xffff] },
            ..Default::default()
        })),
        b'b' | b'B' => E::EBigInt(alloc.new_box(js_ast::EBigInt { value: if k == b'b' { "1" } else { "0x1" } })),
        b'x' | b'y' | b'X' => E::EIdentifier(alloc.new_box(js_ast::EIdentifier {
            r#ref: Ref { inner_index: 17 + u32::from(k == b'y'), source_index: u32::from(k == b'X') },
            ..Default::default()
        })),
        b'e' | b'E' => E::EInlinedEnum(alloc.new_box(js_ast::EInlinedEnum {
            value: case_expr(alloc, if k == b'e' { b's' } else { b'1' }),
            ..Default::default()
        })),
        b'd' | b'D' | b'h' | b'p' | b'q' => E::EDot(alloc.new_box(js_ast::EDot {
            target: case_expr(
                alloc,
                match k {
                    b'p' => b'y',
                    b'q' => b'?',
                    _ => b'x',
                },
            ),
            name: if k == b'h' { "y" } else { "π" },
            optional_chain: if k == b'D' { js_ast::OptionalChainStart } else { js_ast::OptionalChainNone },
            ..Default::default()
        })),
        b'i' | b'I' | b'j' | b'k' | b'l' | b'm' => E::EIndex(alloc.new_box(js_ast::EIndex {
            target: case_expr(
                alloc,
                match k {
                    b'k' => b'y',
                    b'm' => b'?',
                    _ => b'x',
                },
            ),
            index: case_expr(
                alloc,
                match k {
                    b'j' => b'2',
                    b'l' => b'?',
                    _ => b'1',
                },
            ),
            optional_chain: if k == b'I' { js_ast::OptionalChainStart } else { js_ast::OptionalChainNone },
            ..Default::default()
        })),
        b'?' => E::EThis(js_ast::EThis),
        _ => panic!("bad expression {k}"),
    };
    Expr { data, ..Default::default() }
}

fn case_body(alloc: Alloc<'_>, k: u8) -> arena::Vec<'_, Stmt<'_>> {
    let mut stmts = alloc.new_vec();
    let data = match k {
        b'-' => return stmts,
        b'b' | b'B' | b'A' | b'c' | b'C' | b'D' => {
            let label = k.is_ascii_uppercase().then_some(ast::LocRef {
                r#ref: Ref { inner_index: u32::from(k), ..Default::default() },
                ..Default::default()
            });
            if matches!(k, b'b' | b'B' | b'A') {
                S::SBreak(alloc.new_box(js_ast::SBreak { label }))
            } else {
                S::SContinue(alloc.new_box(js_ast::SContinue { label }))
            }
        }
        b'r' | b'R' | b'T' => S::SReturn(
            alloc.new_box(js_ast::SReturn { value_or_nil: (k != b'r').then(|| case_expr(alloc, k - b'R' + b'0')) }),
        ),
        b't' | b'u' => S::SThrow(alloc.new_box(js_ast::SThrow { value: case_expr(alloc, k - b't' + b'0') })),
        b'v' | b'l' => S::SLocal(alloc.new_box(js_ast::SLocal {
            kind: if k == b'v' { js_ast::LocalVar } else { js_ast::LocalLet },
            ..Default::default()
        })),
        b'g' => S::SFunction(alloc.new_box(js_ast::SFunction::default())),
        b'o' | b'h' | b'H' => S::SBlock(alloc.new_box(js_ast::SBlock {
            stmts: case_body(
                alloc,
                match k {
                    b'h' => b'b',
                    b'H' => b'h',
                    _ => b'-',
                },
            ),
            ..Default::default()
        })),
        b'e' => S::SEmpty(js_ast::SEmpty),
        b'p' | b'q' | b'w' => {
            let (first, last) = match k {
                b'p' => (b'b', b'e'),
                b'q' => (b'e', b'l'),
                _ => (b'l', b'b'),
            };
            stmts = case_body(alloc, first);
            stmts.push(alloc, case_body(alloc, last).pop().unwrap());
            return stmts;
        }
        _ => panic!("bad statement {k}"),
    };
    stmts.push(alloc, Stmt { data, loc: Loc::default() });
    stmts
}

fn case_property<'a>(alloc: Alloc<'a>, i: usize, pair: &[u8]) -> js_ast::Property<'a> {
    let kind = pair[0].to_ascii_lowercase();
    let value: &[u16] = match pair[1] {
        b'x' => &[120],
        b'y' => &[121],
        b'h' => &[0xd800],
        b'l' => &[0xdc00],
        b'p' => alloc.slice(&helpers::string_to_utf16(b"__proto__")),
        b'c' => alloc.slice(&helpers::string_to_utf16(b"constructor")),
        b'u' => &[0x3c0],
        _ => panic!("bad property"),
    };
    let data = if kind == b'n' {
        E::ENumber(js_ast::ENumber::default())
    } else {
        E::EString(alloc.new_box(js_ast::EString { value, ..Default::default() }))
    };
    js_ast::Property {
        kind: match kind {
            b's' => js_ast::PropertySpread,
            b'g' => js_ast::PropertyGetter,
            b'm' => js_ast::PropertySetter,
            _ => js_ast::PropertyField,
        },
        key: Expr { loc: Loc { start: (2 * i) as i32 }, data },
        flags: if pair[0].is_ascii_uppercase() { js_ast::PROPERTY_IS_STATIC } else { Default::default() },
        ..Default::default()
    }
}

#[test]
fn cases_golden() {
    check_golden("cases", |options, source, log| {
        let arena = arena::Arena::new();
        let alloc = arena.alloc();
        let (kind, args) = options.split_once('/').unwrap();
        let script = args.as_bytes();
        let mut b = String::new();
        match kind {
            "live" => {
                let mut s = js_ast::SSwitch { test: case_expr(alloc, script[0]), ..Default::default() };
                for pair in script[1..].chunks_exact(2) {
                    s.cases.push(
                        alloc,
                        Case {
                            value_or_nil: (pair[0] != b'-').then(|| case_expr(alloc, pair[0])),
                            body: case_body(alloc, pair[1]),
                            ..Default::default()
                        },
                    );
                }
                for c in analyze_switch_cases_for_liveness(&s) {
                    write!(b, "{}{},", c.status as i8, c.can_fall_through).unwrap();
                }
            }
            "equal" => {
                let left = case_expr(alloc, script[0]);
                let hash = duplicate_case_hash(&left);
                write!(b, "{:08x}{}/", hash.unwrap_or_default(), hash.is_some()).unwrap();
                for &k in &script[1..] {
                    let (equal, uncertain) = duplicate_case_equals(&left, &case_expr(alloc, k));
                    b.push(char::from(b'0' + u8::from(equal) + 2 * u8::from(uncertain)));
                }
            }
            "jump" => {
                let stmts = case_body(alloc, script[0]);
                let stmt = &stmts[0];
                write!(b, "{}/{}/", is_jump_statement(&stmt.data), stmt_cares_about_scope(stmt)).unwrap();
                for &k in &script[1..] {
                    b.push(if jump_stmts_look_the_same(&stmt.data, &case_body(alloc, k)[0].data) { '1' } else { '0' });
                }
            }
            "filter" | "props" | "check" => {
                let lexer = js_lexer::new_lexer(log.clone(), source, Default::default()).unwrap();
                let mut p = new_parser(alloc, log, source, lexer, Options::default());
                if kind == "filter" {
                    let mut cases = Vec::new();
                    for inner_index in 0..args.parse::<u32>().unwrap() {
                        cases.push(Case {
                            value_or_nil: Some(Expr {
                                data: E::EIdentifier(alloc.new_box(js_ast::EIdentifier {
                                    r#ref: Ref { inner_index, ..Default::default() },
                                    ..Default::default()
                                })),
                                ..Default::default()
                            }),
                            ..Default::default()
                        });
                        p.check_duplicate_case(&cases, inner_index as usize);
                    }
                    let dc = &mut p.duplicate_case_checker;
                    for separator in ["", "/"] {
                        write!(b, "{separator}{}/", dc.cases.len()).unwrap();
                        for byte in dc.bloom_filter {
                            write!(b, "{byte:02x}").unwrap();
                        }
                        dc.reset();
                    }
                } else {
                    let (flag, script) = args.split_once('/').unwrap();
                    if kind == "props" {
                        let props: Vec<_> = script
                            .as_bytes()
                            .chunks_exact(2)
                            .enumerate()
                            .map(|(i, pair)| case_property(alloc, i, pair))
                            .collect();
                        p.warn_about_duplicate_properties(
                            &props,
                            if flag == "0" { DuplicatePropertiesIn::Object } else { DuplicatePropertiesIn::Class },
                        );
                    } else {
                        p.suppress_warnings_about_weird_code = flag.parse().unwrap();
                        let mut cases = Vec::new();
                        for (i, k) in script.bytes().enumerate() {
                            if k == b'|' {
                                p.duplicate_case_checker.reset();
                                continue;
                            }
                            let value_or_nil = (k != b'-').then(|| {
                                let mut expr = case_expr(alloc, k);
                                expr.loc.start = (i * 10 + 5) as i32;
                                expr
                            });
                            cases.push(Case { value_or_nil, ..Default::default() });
                            p.check_duplicate_case(&cases, cases.len() - 1);
                        }
                        write!(b, "{}", p.duplicate_case_checker.cases.len()).unwrap();
                    }
                }
            }
            _ => panic!("bad case {options}"),
        }
        b
    });
}
