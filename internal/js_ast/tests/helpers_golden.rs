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

    fn optional(&mut self) -> Option<Expr<'a>> {
        if self.text.starts_with('-') {
            self.skip('-');
            None
        } else {
            Some(self.expr())
        }
    }

    fn units(&mut self) -> &'a [u16] {
        let token = self.token();
        if token.is_empty() {
            return &[];
        }
        let units: Vec<_> = token.split('.').map(|s| u16::from_str_radix(s, 16).unwrap()).collect();
        self.alloc.slice(&units)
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
            "meta" => E::EImportMeta(EImportMeta::default()),
            "imported" => E::EImportIdentifier(alloc.new_box(EImportIdentifier::default())),
            "class" => E::EClass(alloc.new_box(EClass::default())),
            _ => {
                self.skip('(');
                let data = match kind {
                    "bool" => E::EBoolean(EBoolean { value: self.token() == "1" }),
                    "num" => {
                        E::ENumber(ENumber { value: f64::from_bits(u64::from_str_radix(self.token(), 16).unwrap()) })
                    }
                    "big" => E::EBigInt(alloc.new_box(EBigInt { value: alloc.str(self.token()) })),
                    "ticks" | "str" => E::EString(alloc.new_box(EString {
                        prefer_template: kind == "ticks",
                        value: self.units(),
                        ..Default::default()
                    })),
                    "ident" => E::EIdentifier(alloc.new_box(EIdentifier {
                        r#ref: Ref { source_index: 0, inner_index: self.field().parse().unwrap() },
                        must_keep_due_to_with_stmt: self.field() == "1",
                        can_be_removed_if_unused: self.token() == "1",
                        ..Default::default()
                    })),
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
                    "typeof" => E::EUnary(alloc.new_box(EUnary {
                        op: UnOpTypeof,
                        value: self.expr(),
                        was_originally_typeof_identifier: true,
                        ..Default::default()
                    })),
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
                        let flags: u8 = self.field().parse().unwrap();
                        let is_symbol_instance = flags & 1 != 0;
                        E::EDot(alloc.new_box(EDot {
                            target: self.expr(),
                            name,
                            can_be_removed_if_unused: flags & 2 != 0,
                            call_can_be_unwrapped_if_unused: flags & 4 != 0,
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
                    "call" | "pure" => {
                        let optional_chain = optional_chain(self.field());
                        let target = self.expr();
                        let args = self.list();
                        E::ECall(alloc.new_box(ECall {
                            target,
                            args,
                            optional_chain,
                            can_be_unwrapped_if_unused: kind == "pure",
                            ..Default::default()
                        }))
                    }
                    "new" => E::ENew(alloc.new_box(ENew {
                        can_be_unwrapped_if_unused: self.field() == "1",
                        target: self.expr(),
                        args: self.list(),
                        ..Default::default()
                    })),
                    "line" | "arr" => E::EArray(alloc.new_box(EArray {
                        is_single_line: kind == "line",
                        items: self.list(),
                        ..Default::default()
                    })),
                    "obj" => {
                        let mut properties = alloc.new_vec();
                        while self.text.starts_with(',') {
                            self.skip(',');
                            let kind = match self.field() {
                                "0" => PropertyField,
                                "1" => PropertyMethod,
                                "2" => PropertyGetter,
                                "3" => PropertySetter,
                                "5" => PropertySpread,
                                s => panic!("property kind {s}"),
                            };
                            let flags = PropertyFlags(self.field().parse().unwrap());
                            let key = self.expr();
                            self.skip(',');
                            properties.push(
                                alloc,
                                Property { kind, flags, key, value_or_nil: self.optional(), ..Default::default() },
                            );
                        }
                        E::EObject(alloc.new_box(EObject { properties, ..Default::default() }))
                    }
                    "function" => {
                        let mut fun = EFunction::default();
                        fun.r#fn.args =
                            alloc.vec_from_iter((0..self.field().parse::<usize>().unwrap()).map(|_| Arg::default()));
                        fun.r#fn.body.block.stmts = alloc.vec_from_iter(
                            (0..self.token().parse::<usize>().unwrap())
                                .map(|_| Stmt { data: S::SEmpty(SEmpty), ..Default::default() }),
                        );
                        E::EFunction(alloc.new_box(fun))
                    }
                    "body" => {
                        let mut arrow = EArrow {
                            is_async: self.field() == "1",
                            prefer_expr: self.field() == "1",
                            args: alloc
                                .vec_from_iter((0..self.token().parse::<usize>().unwrap()).map(|_| Arg::default())),
                            ..Default::default()
                        };
                        while self.text.starts_with(',') {
                            self.skip(',');
                            let kind = self.field();
                            let value = self.optional();
                            let data = match kind {
                                "expr" => {
                                    S::SExpr(alloc.new_box(SExpr { value: value.unwrap(), ..Default::default() }))
                                }
                                "return" => S::SReturn(alloc.new_box(SReturn { value_or_nil: value })),
                                "empty" => S::SEmpty(SEmpty),
                                _ => panic!("unexpected statement"),
                            };
                            arrow.body.block.stmts.push(alloc, Stmt { data, ..Default::default() });
                        }
                        E::EArrow(alloc.new_box(arrow))
                    }
                    "fn" => E::EFunction(alloc.new_box(EFunction::default())),
                    "arrow" => E::EArrow(alloc.new_box(EArrow::default())),
                    "tpl" if self.text.starts_with(')') => E::ETemplate(alloc.new_box(ETemplate::default())),
                    "tpl" => {
                        let tag_or_nil = self.optional();
                        self.skip(',');
                        let can_be_unwrapped_if_unused = self.field() == "1";
                        let head_loc = Loc { start: self.field().parse().unwrap() };
                        let head_cooked = self.units();
                        let mut parts = alloc.new_vec();
                        while self.text.starts_with(',') {
                            self.skip(',');
                            let tail_loc = Loc { start: self.field().parse().unwrap() };
                            let tail_cooked = self.units();
                            self.skip(',');
                            parts.push(
                                alloc,
                                TemplatePart { tail_loc, tail_cooked, value: self.expr(), ..Default::default() },
                            );
                        }
                        E::ETemplate(alloc.new_box(ETemplate {
                            tag_or_nil,
                            can_be_unwrapped_if_unused,
                            head_loc,
                            head_cooked,
                            parts,
                            ..Default::default()
                        }))
                    }
                    "ann" => {
                        let flags = AnnotationFlags(self.field().parse().unwrap());
                        E::EAnnotation(alloc.new_box(EAnnotation { value: self.expr(), flags }))
                    }
                    "enum" => E::EInlinedEnum(alloc.new_box(EInlinedEnum { value: self.expr(), comment: b"c" })),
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

fn units(value: &[u16]) -> String {
    value.iter().map(|c| format!("{c:x}")).collect::<Vec<_>>().join(".")
}

fn ser(out: &mut String, expr: &Expr) {
    write!(out, "{}:", expr.loc.start).unwrap();
    match &expr.data {
        E::EMissing(_) => out.push_str("missing"),
        E::ENull(_) => out.push_str("null"),
        E::EUndefined(_) => out.push_str("undef"),
        E::EThis(_) => out.push_str("this"),
        E::EImportMeta(_) => out.push_str("meta"),
        E::EClass(_) => out.push_str("class"),
        E::EImportIdentifier(_) => out.push_str("imported"),
        E::EIdentifier(e) if e.must_keep_due_to_with_stmt || e.can_be_removed_if_unused => write!(
            out,
            "ident({},{},{})",
            e.r#ref.inner_index, e.must_keep_due_to_with_stmt as u8, e.can_be_removed_if_unused as u8
        )
        .unwrap(),
        E::EBoolean(e) => write!(out, "bool({})", e.value as u8).unwrap(),
        E::ENumber(e) => write!(out, "num({:016x})", e.value.to_bits()).unwrap(),
        E::EBigInt(e) => write!(out, "big({})", e.value).unwrap(),
        E::EString(e) => {
            write!(out, "{}({})", if e.prefer_template { "ticks" } else { "str" }, units(e.value)).unwrap();
        }
        E::EIdentifier(e) => write!(out, "id({})", e.r#ref.inner_index).unwrap(),
        E::ERegExp(e) => {
            let hex: String = e.value.iter().map(|b| format!("{b:02x}")).collect();
            write!(out, "re({hex})").unwrap();
        }
        E::EUnary(e) => {
            if e.was_originally_typeof_identifier {
                out.push_str("typeof(")
            } else {
                write!(out, "un({},", e.op as u8).unwrap();
            }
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
            write!(
                out,
                "dot({},{},{},",
                e.name,
                e.optional_chain as u8,
                e.is_symbol_instance as u8
                    + 2 * e.can_be_removed_if_unused as u8
                    + 4 * e.call_can_be_unwrapped_if_unused as u8
            )
            .unwrap();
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
            write!(out, "{}({},", if e.can_be_unwrapped_if_unused { "pure" } else { "call" }, e.optional_chain as u8)
                .unwrap();
            ser(out, &e.target);
            ser_all(out, &e.args);
            out.push(')');
        }
        E::EArray(e) => {
            out.push_str(if e.is_single_line { "line(" } else { "arr(" });
            ser_all(out, &e.items);
            out.push(')');
        }
        E::EObject(e) => {
            out.push_str("obj(");
            for p in &e.properties {
                write!(out, ",{},{},", p.kind as u8, p.flags.0).unwrap();
                ser(out, &p.key);
                out.push(',');
                out.push_str(&text(p.value_or_nil.as_ref()));
            }
            out.push(')');
        }
        E::ENew(e) => {
            write!(out, "new({},", e.can_be_unwrapped_if_unused as u8).unwrap();
            ser(out, &e.target);
            ser_all(out, &e.args);
            out.push(')');
        }
        E::EFunction(e) if !e.r#fn.args.is_empty() || !e.r#fn.body.block.stmts.is_empty() => {
            write!(out, "function({},{})", e.r#fn.args.len(), e.r#fn.body.block.stmts.len()).unwrap()
        }
        E::EFunction(_) => out.push_str("fn()"),
        E::EArrow(e) if e.is_async || !e.args.is_empty() || !e.body.block.stmts.is_empty() => {
            write!(out, "body({},{},{}", e.is_async as u8, e.prefer_expr as u8, e.args.len()).unwrap();
            for s in &e.body.block.stmts {
                match &s.data {
                    S::SExpr(v) => write!(out, ",expr,{}", text(Some(&v.value))).unwrap(),
                    S::SReturn(v) => write!(out, ",return,{}", text(v.value_or_nil.as_ref())).unwrap(),
                    S::SEmpty(_) => out.push_str(",empty,-"),
                    _ => panic!(),
                }
            }
            out.push(')');
        }
        E::EArrow(_) => out.push_str("arrow()"),
        E::ETemplate(e)
            if e.tag_or_nil.is_none()
                && !e.can_be_unwrapped_if_unused
                && e.head_loc.start == 0
                && e.head_cooked.is_empty()
                && e.parts.is_empty() =>
        {
            out.push_str("tpl()")
        }
        E::ETemplate(e) => {
            write!(
                out,
                "tpl({},{},{},{}",
                text(e.tag_or_nil.as_ref()),
                e.can_be_unwrapped_if_unused as u8,
                e.head_loc.start,
                units(e.head_cooked)
            )
            .unwrap();
            for p in &e.parts {
                write!(out, ",{},{},", p.tail_loc.start, units(p.tail_cooked)).unwrap();
                ser(out, &p.value);
            }
            out.push(')');
        }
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

// Call the public conversion directly, including for the empty string,
// which ToNumberWithoutSideEffects handles separately.
#[test]
fn short_decimal_strings_match_go() {
    let mut cases = std::collections::BTreeMap::new();
    for line in include_str!("golden/js_ast.tsv").lines() {
        if let Some(row) = line.strip_prefix("helper\tdecimal\t") {
            let (input, expected) = row.split_once('\t').unwrap();
            assert!(cases.insert(input, expected).is_none(), "duplicate decimal case {input:?}");
        }
    }
    let mut mismatches = Vec::new();
    for input in ["-0", "-1", "-2", "-3", "-4", "-5", "-6", "-7", "-8", "-9", "-", "-10", "--1", "5", ""] {
        let expected = cases.remove(input).unwrap_or_else(|| panic!("missing decimal case {input:?}"));
        let units = helpers::string_to_utf16(input.as_bytes());
        let actual = string_to_equivalent_number_value(&units)
            .map_or_else(|| "-".to_owned(), |n| format!("{:016x}", n.to_bits()));
        if actual != expected {
            mismatches.push((input, expected, actual));
        }
    }
    assert!(cases.is_empty(), "unreplayed decimal cases {cases:?}");
    assert!(mismatches.is_empty(), "decimal mismatches (input, Go, Rust) {mismatches:?}");
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/js_ast.tsv");
    let mut counts = std::collections::HashMap::new();
    let mut shift_sizes = std::collections::HashSet::new();
    let (mut simplified, mut not_simplified, mut eq_simplified) = (0, 0, 0);

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        *counts.entry(if f[0] == "helper" { f[1] } else { f[0] }).or_insert(0) += 1;

        // Each case gets its own arena
        let arena = Arena::new();
        let alloc = arena.alloc();
        let expr = |text: &str| parse(alloc, text).unwrap();

        match f[0] {
            // These are checked in "js_ast_test.rs"
            "number" | "name" | "enums" | "removal" => {}
            "helper" => {
                let ctx = make_helper_context(&|r| r.inner_index % 2 == 1);
                match f[1] {
                    "decimal" => {} // Checked by short_decimal_strings_match_go
                    "unused" => {
                        let result =
                            ctx.simplify_unused_expr(alloc, expr(f[2]), compat::JSFeature(f[3].parse().unwrap()));
                        assert_eq!(text(result.as_ref()), f[4], "{context}: {}", f[2]);
                    }

                    "int" => {
                        let x = f64::from_bits(u64::from_str_radix(f[2], 16).unwrap());
                        assert_eq!(to_int32(x).to_string(), f[3], "{context}");
                        assert_eq!(to_uint32(x).to_string(), f[4], "{context}");
                        let s = try_to_string_on_number_safely(x, f[5].parse().unwrap());
                        assert_eq!(s.is_some().to_string(), f[6], "{context}");
                        assert_eq!(s.as_deref().unwrap_or("-"), f[7], "{context}");
                    }
                    "convert" => {
                        let a = expr(f[2]);
                        let float =
                            |n: Option<f64>| n.map_or_else(|| "-".to_owned(), |n| format!("{:016x}", n.to_bits()));
                        assert_eq!(float(to_number_without_side_effects(&a.data)), f[3], "{context}");
                        let s = to_string_without_side_effects(&a.data);
                        assert_eq!(s.is_some().to_string(), f[4], "{context}");
                        let hex: String = s.unwrap_or_default().iter().map(|b| format!("{b:02x}")).collect();
                        assert_eq!(hex, f[5], "{context}");
                        if let E::EString(e) = a.data {
                            assert_eq!(float(string_to_equivalent_number_value(e.value)), f[6], "{context}");
                        }
                    }
                    "minify" => {
                        let E::EBinary(e) = expr(f[2]).data else { panic!() };
                        assert_eq!(
                            should_fold_binary_operator_when_minifying(&e).to_string(),
                            f[3],
                            "{context}: {}",
                            f[2]
                        );
                    }

                    "shift-size" => {
                        let mut a = expr(f[2]);
                        let E::EBinary(e) = &mut a.data else { panic!() };
                        let op = match e.op {
                            BinOpShl => "<<",
                            BinOpUShr => ">>>",
                            _ => panic!("{context}: unexpected shift"),
                        };
                        let decimal = |expr: &Expr| {
                            let E::ENumber(n) = &expr.data else { panic!() };
                            assert_eq!(n.value, n.value as i64 as f64, "{context}");
                            go_std::strconv::format_int(n.value as i64, 10)
                        };
                        let before = format!("{}{op}{}", decimal(&e.left), decimal(&e.right));
                        assert_eq!(before, f[3], "{context}");
                        assert_eq!(
                            should_fold_binary_operator_when_minifying(e).to_string(),
                            f[6],
                            "{context}: {before}"
                        );
                        let after = decimal(&fold_binary_operator(alloc, a.loc, e).unwrap());
                        assert_eq!(after, f[4], "{context}");
                        let delta = after.len() as isize - before.len() as isize;
                        assert_eq!(delta.to_string(), f[5], "{context}");
                        shift_sizes.insert((op, delta));
                    }
                    "fold" => {
                        let mut a = expr(f[2]);
                        let E::EBinary(e) = &mut a.data else { panic!() };
                        assert_eq!(
                            should_fold_binary_operator_when_minifying(e).to_string(),
                            f[3],
                            "{context}: {}",
                            f[2]
                        );
                        let folded = fold_binary_operator(alloc, a.loc, e);
                        assert_eq!(text(folded.as_ref()), f[4], "{context}: {}", f[2]);
                        if folded.is_none() {
                            assert_eq!(text(Some(&a)), f[2], "{context}");
                        }
                    }
                    "compare" => {
                        let (a, b) = (expr(f[2]), expr(f[3]));
                        for (kind, expected) in [(LooseEquality, f[4]), (StrictEquality, f[5])] {
                            assert_eq!(
                                check_equality_if_no_side_effects(&a.data, &b.data, kind)
                                    .map_or_else(|| "-".into(), |v| v.to_string()),
                                expected,
                                "{context}"
                            );
                        }
                        assert_eq!(values_look_the_same(&a.data, &b.data).to_string(), f[6], "{context}");
                    }
                    "chain" => {
                        let mut a = expr(f[3]);
                        assert_eq!(try_to_insert_optional_chain(&expr(f[2]), &mut a).to_string(), f[4], "{context}");
                        assert_eq!(text(Some(&a)), f[5], "{context}");
                    }
                    "nullpair" => {
                        let (a, b) = (expr(f[2]), expr(f[3]));
                        let result = is_binary_null_and_undefined(&a, &b, op_code(f[4]));
                        assert_eq!(result.is_some().to_string(), f[5], "{context}");
                        if let Some((left, right)) = result {
                            assert_eq!(text(Some(left)), f[6], "{context}");
                            assert_eq!(text(Some(right)), f[7], "{context}");
                        }
                    }

                    "concat" => {
                        let (mut a, mut b) = (expr(f[2]), expr(f[3]));
                        let kind = if f[4] == "0" { StringAdditionNormal } else { StringAdditionWithNestedLeft };
                        let folded = fold_string_addition(alloc, &mut a, &mut b, kind);
                        assert_eq!(text(folded.as_ref()), f[5], "{context}: {line}");
                        if folded.is_none() {
                            assert_eq!(text(Some(&a)), f[2], "{context}");
                            assert_eq!(text(Some(&b)), f[3], "{context}");
                        }
                    }
                    "inline" => {
                        let a = expr(f[2]);
                        let E::ETemplate(t) = a.data else { panic!() };
                        let result = inline_primitives_into_template(alloc, a.loc, t);
                        assert_eq!(text(Some(&result)), f[3], "{context}: {line}");
                    }

                    "effect" => {
                        let a = expr(f[2]);
                        let effect = |v: Option<(bool, SideEffects)>| {
                            v.map_or_else(|| "-".into(), |(value, effects)| format!("{value}/{}", effects as u8))
                        };
                        assert_eq!(effect(to_null_or_undefined_with_side_effects(&a.data)), f[3], "{context}: {line}");
                        assert_eq!(effect(to_boolean_with_side_effects(&a.data)), f[4], "{context}: {line}");
                    }

                    "boolean" => {
                        let a = expr(f[2]);
                        assert_eq!(ctx.expr_can_be_removed_if_unused(&a).to_string(), f[3], "{context}: {line}");
                        assert_eq!(text(Some(&ctx.simplify_boolean_expr(alloc, a))), f[4], "{context}: {line}");
                    }

                    "array" | "object" => {
                        let mut a = expr(f[2]);
                        match &mut a.data {
                            E::EArray(e) => {
                                e.items = inline_spreads_of_array_literals(alloc, std::mem::take(&mut e.items))
                            }
                            E::EObject(e) => {
                                e.properties = mangle_object_spread(alloc, std::mem::take(&mut e.properties))
                            }
                            _ => panic!(),
                        }
                        assert_eq!(text(Some(&a)), f[3], "{context}: {line}");
                    }
                    "if" => {
                        let a = expr(f[2]);
                        let E::EIf(e) = a.data else { panic!() };
                        let result =
                            ctx.mangle_if_expr(alloc, a.loc, e.into_inner(), compat::JSFeature(f[3].parse().unwrap()));
                        assert_eq!(text(Some(&result)), f[4], "{context}: {line}");
                    }
                    kind => panic!("unknown helper {kind}"),
                }
            }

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

    for op in ["<<", ">>>"] {
        for delta in [-1, 0, 1] {
            assert!(shift_sizes.contains(&(op, delta)), "missing {op} case with size change {delta}");
        }
    }
    for kind in ["not", "simplify_not", "info", "pair", "eq", "join", "comma", "assign"] {
        assert!(counts[kind] >= 2000, "not enough {kind:?} cases");
    }
    assert!(counts["bigint"] >= 10);
    for kind in [
        "unused", "int", "convert", "minify", "fold", "compare", "chain", "nullpair", "concat", "inline", "effect",
        "boolean", "array", "object", "if",
    ] {
        assert!(counts[kind] >= 40, "not enough {kind:?} cases");
    }

    // Both outcomes have to have been exercised
    assert!(simplified >= 300 && not_simplified >= 300 && eq_simplified >= 200);
}

// A template with no inlined text should reuse both UTF-16 slices. Copying
// either one into the arena is invisible in the serialized expression.
#[test]
fn unchanged_template_reuses_text() {
    let arena = Arena::new();
    let alloc = arena.alloc();
    let head = alloc.slice(&[b'h' as u16]);
    let tail = alloc.slice(&[b't' as u16]);
    let part = TemplatePart {
        value: Expr { data: E::EIdentifier(alloc.new_box(EIdentifier::default())), ..Default::default() },
        tail_cooked: tail,
        ..Default::default()
    };
    let template =
        alloc.new_box(ETemplate { head_cooked: head, parts: alloc.vec_from_std(vec![part]), ..Default::default() });
    let E::ETemplate(t) = inline_primitives_into_template(alloc, Loc::default(), template).data else { panic!() };
    assert!(std::ptr::eq(t.head_cooked, head));
    assert!(std::ptr::eq(t.parts[0].tail_cooked, tail));
}
