//! Compares "js_ast_helpers.rs" against output captured from the real Go
//! implementation (regenerate the data with "tools/run_oracle.sh js_ast").
//!
//! Expressions are written as text so that both sides can build the same
//! ones: "<loc>:<kind>" followed by the fields of the node in parentheses.
//! See "tools/oracle/js_ast/helpers.go".

use std::fmt::Write;

use arena::{Alloc, Arena};
use ast::Ref;
use esbuild_js_ast::*;
use logger::Loc;

fn op_code(value: &str) -> OpCode {
    let value: u8 = value.parse().unwrap();
    assert!((value as usize) < OP_TABLE.len());

    // SAFETY: The values of the operators are 0, 1, 2, and so on, and there is
    // one entry in the table for each of them
    unsafe { std::mem::transmute(value) }
}

fn optional_chain(value: &str) -> OptionalChain {
    match value {
        "0" => OptionalChainNone,
        "1" => OptionalChainStart,
        "2" => OptionalChainContinue,
        _ => panic!("bad optional chain {value:?}"),
    }
}

struct Parser<'t, 'a> {
    text: &'t str,
    alloc: Alloc<'a>,
}

impl<'t, 'a> Parser<'t, 'a> {
    // Everything up to the next separator
    fn token(&mut self) -> &'t str {
        let end = self.text.find([',', '(', ')', ':']).unwrap_or(self.text.len());
        let (token, rest) = self.text.split_at(end);
        self.text = rest;
        token
    }

    fn skip(&mut self, c: char) {
        assert!(self.text.starts_with(c), "expected {c:?} at {:?}", self.text);
        self.text = &self.text[1..];
    }

    fn field(&mut self) -> &'t str {
        let token = self.token();
        self.skip(',');
        token
    }

    fn expr(&mut self) -> Expr<'a> {
        let alloc = self.alloc;
        let loc = Loc { start: self.token().parse().unwrap() };
        self.skip(':');
        let kind = self.token();
        let data = match kind {
            "missing" => E::EMissing(EMissing),
            "null" => E::ENull(ENull),
            "undef" => E::EUndefined(EUndefined),
            "this" => E::EThis(EThis),
            _ => {
                self.skip('(');
                let data = match kind {
                    "bool" => E::EBoolean(EBoolean { value: self.token() == "1" }),
                    "num" => {
                        E::ENumber(ENumber { value: f64::from_bits(u64::from_str_radix(self.token(), 16).unwrap()) })
                    }
                    "big" => E::EBigInt(alloc.new_box(EBigInt { value: alloc.str(self.token()) })),
                    "str" => {
                        let token = self.token();
                        let value: Vec<u16> = if token.is_empty() {
                            Vec::new()
                        } else {
                            token.split('.').map(|unit| u16::from_str_radix(unit, 16).unwrap()).collect()
                        };
                        E::EString(alloc.new_box(EString { value: alloc.slice(&value), ..Default::default() }))
                    }
                    "id" => {
                        let r#ref = Ref { source_index: 0, inner_index: self.token().parse().unwrap() };
                        E::EIdentifier(alloc.new_box(EIdentifier { r#ref, ..Default::default() }))
                    }
                    "re" => {
                        let token = self.token();
                        let bytes: Vec<u8> = (0..token.len())
                            .step_by(2)
                            .map(|i| u8::from_str_radix(&token[i..i + 2], 16).unwrap())
                            .collect();
                        E::ERegExp(alloc.new_box(ERegExp { value: alloc.slice(&bytes) }))
                    }
                    "un" => {
                        let op = op_code(self.field());
                        E::EUnary(alloc.new_box(EUnary { op, value: self.expr(), ..Default::default() }))
                    }
                    "bin" => {
                        let op = op_code(self.field());
                        let is_parenthesized = self.field() == "1";
                        let left = self.expr();
                        self.skip(',');
                        let right = self.expr();
                        E::EBinary(alloc.new_box(EBinary { op, left, right, is_parenthesized }))
                    }
                    "if" => {
                        let test = self.expr();
                        self.skip(',');
                        let yes = self.expr();
                        self.skip(',');
                        let no = self.expr();
                        E::EIf(alloc.new_box(EIf { test, yes, no }))
                    }
                    "dot" => {
                        let name = alloc.str(self.field());
                        let optional_chain = optional_chain(self.field());
                        let is_symbol_instance = self.field() == "1";
                        E::EDot(alloc.new_box(EDot {
                            target: self.expr(),
                            name,
                            optional_chain,
                            is_symbol_instance,
                            ..Default::default()
                        }))
                    }
                    "idx" => {
                        let optional_chain = optional_chain(self.field());
                        let is_symbol_instance = self.field() == "1";
                        let target = self.expr();
                        self.skip(',');
                        let index = self.expr();
                        E::EIndex(alloc.new_box(EIndex {
                            target,
                            index,
                            optional_chain,
                            is_symbol_instance,
                            ..Default::default()
                        }))
                    }
                    "call" => {
                        let optional_chain = optional_chain(self.field());
                        let target = self.expr();
                        let args = self.list();
                        E::ECall(alloc.new_box(ECall { target, args, optional_chain, ..Default::default() }))
                    }
                    "arr" => E::EArray(alloc.new_box(EArray { items: self.list(), ..Default::default() })),
                    "obj" => E::EObject(alloc.new_box(EObject::default())),
                    "fn" => E::EFunction(alloc.new_box(EFunction::default())),
                    "arrow" => E::EArrow(alloc.new_box(EArrow::default())),
                    "tpl" => E::ETemplate(alloc.new_box(ETemplate::default())),
                    "ann" => {
                        let flags = AnnotationFlags(self.field().parse().unwrap());
                        E::EAnnotation(alloc.new_box(EAnnotation { value: self.expr(), flags }))
                    }
                    "enum" => E::EInlinedEnum(alloc.new_box(EInlinedEnum { value: self.expr(), comment: "c" })),
                    "spread" => E::ESpread(alloc.new_box(ESpread { value: self.expr() })),
                    _ => panic!("unknown kind {kind:?}"),
                };
                self.skip(')');
                data
            }
        };
        Expr { data, loc }
    }

    // Zero or more expressions that each have a comma in front
    fn list(&mut self) -> arena::Vec<'a, Expr<'a>> {
        let mut items = self.alloc.new_vec();
        while self.text.starts_with(',') {
            self.skip(',');
            let item = self.expr();
            items.push(self.alloc, item);
        }
        items
    }
}

fn parse<'a>(alloc: Alloc<'a>, text: &str) -> Option<Expr<'a>> {
    if text == "-" {
        return None;
    }
    let mut parser = Parser { text, alloc };
    let expr = parser.expr();
    assert!(parser.text.is_empty(), "trailing text {:?}", parser.text);
    Some(expr)
}

fn ser_all(out: &mut String, exprs: &[Expr]) {
    for expr in exprs {
        out.push(',');
        ser(out, expr);
    }
}

fn ser(out: &mut String, expr: &Expr) {
    write!(out, "{}:", expr.loc.start).unwrap();
    match &expr.data {
        E::EMissing(_) => out.push_str("missing"),
        E::ENull(_) => out.push_str("null"),
        E::EUndefined(_) => out.push_str("undef"),
        E::EThis(_) => out.push_str("this"),
        E::EBoolean(e) => write!(out, "bool({})", e.value as u8).unwrap(),
        E::ENumber(e) => write!(out, "num({:016x})", e.value.to_bits()).unwrap(),
        E::EBigInt(e) => write!(out, "big({})", e.value).unwrap(),
        E::EString(e) => {
            let parts: Vec<String> = e.value.iter().map(|c| format!("{c:x}")).collect();
            write!(out, "str({})", parts.join(".")).unwrap();
        }
        E::EIdentifier(e) => write!(out, "id({})", e.r#ref.inner_index).unwrap(),
        E::ERegExp(e) => {
            let hex: String = e.value.iter().map(|b| format!("{b:02x}")).collect();
            write!(out, "re({hex})").unwrap();
        }
        E::EUnary(e) => {
            write!(out, "un({},", e.op as u8).unwrap();
            ser(out, &e.value);
            out.push(')');
        }
        E::EBinary(e) => {
            write!(out, "bin({},{},", e.op as u8, e.is_parenthesized as u8).unwrap();
            ser(out, &e.left);
            out.push(',');
            ser(out, &e.right);
            out.push(')');
        }
        E::EIf(e) => {
            out.push_str("if(");
            ser(out, &e.test);
            out.push(',');
            ser(out, &e.yes);
            out.push(',');
            ser(out, &e.no);
            out.push(')');
        }
        E::EDot(e) => {
            write!(out, "dot({},{},{},", e.name, e.optional_chain as u8, e.is_symbol_instance as u8).unwrap();
            ser(out, &e.target);
            out.push(')');
        }
        E::EIndex(e) => {
            write!(out, "idx({},{},", e.optional_chain as u8, e.is_symbol_instance as u8).unwrap();
            ser(out, &e.target);
            out.push(',');
            ser(out, &e.index);
            out.push(')');
        }
        E::ECall(e) => {
            write!(out, "call({},", e.optional_chain as u8).unwrap();
            ser(out, &e.target);
            ser_all(out, &e.args);
            out.push(')');
        }
        E::EArray(e) => {
            out.push_str("arr(");
            ser_all(out, &e.items);
            out.push(')');
        }
        E::EObject(_) => out.push_str("obj()"),
        E::EFunction(_) => out.push_str("fn()"),
        E::EArrow(_) => out.push_str("arrow()"),
        E::ETemplate(_) => out.push_str("tpl()"),
        E::EAnnotation(e) => {
            write!(out, "ann({},", e.flags.0).unwrap();
            ser(out, &e.value);
            out.push(')');
        }
        E::EInlinedEnum(e) => {
            out.push_str("enum(");
            ser(out, &e.value);
            out.push(')');
        }
        E::ESpread(e) => {
            out.push_str("spread(");
            ser(out, &e.value);
            out.push(')');
        }
        other => panic!("can't write {other:?}"),
    }
}

fn text(expr: Option<&Expr>) -> String {
    let Some(expr) = expr else {
        return "-".to_string();
    };
    let mut out = String::new();
    ser(&mut out, expr);
    out
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/js_ast.tsv");
    let mut counts = std::collections::HashMap::new();
    let (mut simplified, mut not_simplified, mut eq_simplified) = (0, 0, 0);

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        *counts.entry(f[0]).or_insert(0) += 1;

        // Each case gets its own arena
        let arena = Arena::new();
        let alloc = arena.alloc();
        let expr = |text: &str| parse(alloc, text).unwrap();

        match f[0] {
            // These are checked in "js_ast_test.rs"
            "number" | "name" | "enums" => {}

            "not" => assert_eq!(text(Some(&not(alloc, expr(f[1])))), f[2], "{context}: {}", f[1]),

            "simplify_not" => match maybe_simplify_not(alloc, expr(f[1])) {
                Ok(result) => {
                    assert_eq!(("true", &text(Some(&result))[..]), (f[2], f[3]), "{context}: {}", f[1]);
                    simplified += 1;
                }
                Err(original) => {
                    assert_eq!(f[2], "false", "{context}: {}", f[1]);

                    // The expression has to come back unchanged
                    assert_eq!(text(Some(&original)), f[1], "{context}");
                    not_simplified += 1;
                }
            },

            "info" => {
                let a = expr(f[1]);
                let actual = [
                    (known_primitive_type(&a.data) as u8).to_string(),
                    is_primitive_literal(&a.data).to_string(),
                    typeof_without_side_effects(&a.data).unwrap_or("-").to_string(),
                    is_property_access(&a).to_string(),
                    is_optional_chain(&a).to_string(),
                    is_symbol_instance(&a.data).to_string(),
                ];
                assert_eq!(actual[..], f[2..], "{context}: {}", f[1]);
            }

            "pair" => {
                let (a, b) = (expr(f[1]), expr(f[2]));
                assert_eq!((merged_known_primitive_types(&a, &b) as u8).to_string(), f[3], "{context}");
                assert_eq!(can_change_strict_to_loose(&a, &b).to_string(), f[4], "{context}");
            }

            "eq" => {
                let mut binary = expr(f[1]);
                let loc = binary.loc;
                let features = if f[2] == "1" { compat::TYPEOF_EXOTIC_OBJECT_IS_OBJECT } else { Default::default() };
                let E::EBinary(e) = &mut binary.data else { panic!() };
                match maybe_simplify_equality_comparison(alloc, loc, e, features) {
                    Some(result) => {
                        assert_eq!(("true", &text(Some(&result))[..]), (f[3], f[4]), "{context}: {}", f[1]);
                        eq_simplified += 1;
                    }
                    None => {
                        assert_eq!(f[3], "false", "{context}: {}", f[1]);
                        assert_eq!(text(Some(&binary)), f[1], "{context}");
                    }
                }
            }

            "join" => {
                let result = join_with_left_associative_op(alloc, op_code(f[1]), expr(f[2]), expr(f[3]));
                assert_eq!(text(Some(&result)), f[4], "{context}: {} and {}", f[2], f[3]);
            }

            "comma" => {
                let result = join_with_comma(alloc, parse(alloc, f[1]), parse(alloc, f[2]));
                assert_eq!(text(result.as_ref()), f[4], "{context}");

                let all = [parse(alloc, f[1]), parse(alloc, f[2]), parse(alloc, f[3])];
                let result = join_all_with_comma(alloc, all.into_iter().flatten());
                assert_eq!(text(result.as_ref()), f[5], "{context}");
            }

            "assign" => {
                let result = assign(alloc, expr(f[1]), expr(f[2]));
                assert_eq!(text(Some(&result)), f[3], "{context}");
            }

            "bigint" => {
                let result = check_equality_big_int(f[1], f[2]);
                assert_eq!(result.unwrap_or(false).to_string(), f[3], "{context}");
                assert_eq!(result.is_some().to_string(), f[4], "{context}");
            }

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    for kind in ["not", "simplify_not", "info", "pair", "eq", "join", "comma", "assign"] {
        assert!(counts[kind] >= 2000, "not enough {kind:?} cases");
    }
    assert!(counts["bigint"] >= 10);

    // Both outcomes have to have been exercised
    assert!(simplified >= 300 && not_simplified >= 300 && eq_simplified >= 200);
}
