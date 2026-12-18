//! Compare the statement visitor directly with the pinned Go package.
use super::js_parser_visit_class::*;
use super::js_parser_visit_stmts::*;
use super::*;
use js_ast::{Part, AST, S};
use std::fmt::Write as _;

// Note: Only compare dispatch to the out-of-range lowerForAwaitLoop.
thread_local! {
    pub(super) static LOWER_FOR_AWAIT_CALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn transcript(op: &str, flags: &str, src: &[u8]) -> String {
    let mut source = test_util::source_for_test_bytes(src);
    source.index = 37;
    let mut cfg = config::Options::default();
    for ch in flags.bytes() {
        match ch {
            b't' => cfg.ts.parse = true,
            b'e' => cfg.ts.config.experimental_decorators = config::True,
            b'm' => cfg.minify_syntax = true,
            b'B' => cfg.mode = config::ModeBundle,
            b'f' => cfg.output_format = config::FormatESModule,
            _ => panic!("unexpected flag {ch}"),
        }
    }
    let options = options_from_config(&cfg);
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let lexer = js_lexer::new_lexer(log.clone(), &source, options.ts).unwrap();
    let mut p = new_parser(alloc, log.clone(), &source, lexer, options);
    p.fn_or_arrow_data_parse.r#await = AwaitOrYield::AllowExpr;
    p.fn_or_arrow_data_parse.is_top_level = true;
    let mut stmts = p
        .parse_stmts_up_to(
            js_lexer::TEndOfFile,
            ParseStmtOpts {
                is_module_scope: true,
                allow_directive_prologue: op != "primitive" && !op.starts_with("capture"),
                ..Default::default()
            },
        )
        .unwrap();
    p.prepare_for_visit_pass();
    p.current_part = Some(Part::default());
    let mut b = String::new();
    match op {
        "substitute" => {
            let mut refs = HashMap::default();
            for name in [b"x".as_slice(), b"a", b"b"] {
                refs.insert(name, p.find_symbol(Loc::default(), name).r#ref);
            }
            let S::SLocal(mut first) = stmts.remove(0).data else { panic!() };
            let mut value = first.decls[0].value_or_nil.take().unwrap();
            bind_names(&p, &mut value, &refs);
            let stmt = &mut stmts[0];
            match &mut stmt.data {
                S::SExpr(s) => bind_names(&p, &mut s.value, &refs),
                S::SThrow(s) => bind_names(&p, &mut s.value, &refs),
                S::SReturn(s) => {
                    if let Some(e) = &mut s.value_or_nil {
                        bind_names(&p, e, &refs);
                    }
                }
                S::SIf(s) => bind_names(&p, &mut s.test, &refs),
                S::SSwitch(s) => bind_names(&p, &mut s.test, &refs),
                S::SLocal(s) => {
                    for d in &mut s.decls {
                        if let Some(e) = &mut d.value_or_nil {
                            bind_names(&p, e, &refs);
                        }
                    }
                }
                S::SDebugger(_) => {}
                _ => panic!(),
            }
            writeln!(
                b,
                "substitute {}",
                p.substitute_single_use_symbol_in_stmt(stmt, refs[b"x".as_slice()], &mut value)
            )
            .unwrap();
        }
        "iife" => {
            let S::SExpr(s) = &mut stmts[0].data else { panic!() };
            let loc = s.value.loc;
            let E::ECall(e) = &mut s.value.data else { panic!() };
            if let E::EArrow(arrow) = &e.target.data {
                writeln!(b, "remove {}", p.iife_can_be_removed_if_unused(&arrow.args, &arrow.body)).unwrap();
            }
            let value = p.maybe_inline_iife(loc, e);
            writeln!(b, "inline {}", value.is_some()).unwrap();
            if let Some(value) = value {
                s.value = value;
            }
        }
        "primitive" => {
            let S::SExpr(s) = &mut stmts[0].data else { panic!() };
            writeln!(
                b,
                "primitive {} {}",
                is_unsightly_primitive(&s.value.data),
                is_safe_for_const_local_prefix(&s.value)
            )
            .unwrap();
            s.value =
                p.maybe_transpose_if_expr_chain(s.value.take(), |p, x| p.keep_expr_symbol_name(x, "name日".as_bytes()));
        }
        "temp0" | "temp1" | "temp2" => {
            p.temp_ref_count = 7;
            for (i, name) in [b"self".as_slice(), b"args", b"tmp"].into_iter().enumerate() {
                let r = p.new_symbol(ast::SymbolOther, name);
                match i {
                    0 => p.fn_only_data_visit.this_capture_ref = Some(r),
                    1 => {
                        p.fn_only_data_visit.arguments_ref = Some(p.require_ref);
                        p.fn_only_data_visit.arguments_capture_ref = Some(r);
                    }
                    _ => p.top_level_temp_refs_to_declare.push(TempRef { r#ref: r, ..Default::default() }),
                }
                for _ in b'0'..op.as_bytes()[4] {
                    p.record_usage(r);
                }
            }
            stmts = p.visit_stmts_and_prepend_temp_refs(
                stmts,
                PrependTempRefsOpts { fn_body_loc: Some(Loc { start: 3 }), ..Default::default() },
            );
        }
        op if op.starts_with("capture") => {
            let S::SExpr(s) = &mut stmts[0].data else { panic!() };
            let bytes = op.as_bytes();
            if bytes[7] == b'A' {
                p.push_scope_for_visit_pass(js_ast::ScopeFunctionArgs, p.scopes_in_order.last().unwrap().loc);
            }
            let mode = if bytes[8] == b'0' {
                CaptureValueMode::ValueDefinitelyNotMutated
            } else {
                CaptureValueMode::ValueCouldBeMutated
            };
            let count = usize::from(bytes[9] - b'0');
            let value = p.visit_expr(s.value.take());
            let mut c = p.capture_value_with_possible_side_effects(Loc { start: 4 }, count, value, mode);
            let mut result = None;
            for _ in 0..count {
                result = js_ast::join_with_comma(alloc, result, Some(c.value(&mut p)));
            }
            s.value = c.wrap(alloc, result);
        }
        op if op.starts_with("bind") => {
            let len = op[4..].parse().unwrap();
            let mut seen: HashMap<_, _> =
                [(b"x".as_slice(), Range { len, ..Default::default() })].into_iter().collect();
            let S::SLocal(s) = &mut stmts[0].data else { panic!() };
            for d in &mut s.decls {
                p.visit_binding(&mut d.binding, BindingOpts { duplicate_arg_check: Some(&mut seen) });
            }
        }
        op if op.starts_with("await") || op.starts_with("lower") => {
            let S::SForOf(s) = &mut stmts[0].data else { panic!() };
            s.r#await = Range { loc: Loc { start: 4 }, len: op[5..].parse().unwrap() };
            if op.starts_with("lower") {
                p.options.unsupported_js_features |= compat::FOR_AWAIT;
                LOWER_FOR_AWAIT_CALLED.set(false);
                p.visit_stmts(stmts, StmtsKind::Normal);
                return format!("lowerForAwaitLoop {}\n", LOWER_FOR_AWAIT_CALLED.get());
            }
            stmts = p.visit_stmts(stmts, StmtsKind::Normal);
        }
        "label" => {
            let S::SLabel(label) = &mut stmts[0].data else { panic!() };
            let S::STry(t) = &mut label.stmt.data else { panic!() };
            for child in &mut t.block.stmts {
                let S::SFor(f) = &mut child.data else { panic!() };
                f.is_lowered_for_await = true;
            }
            stmts = p.visit_stmts(stmts, StmtsKind::Normal);
        }
        "keep" => {
            p.options.keep_names = true;
            stmts = p.visit_stmts(stmts, StmtsKind::Normal);
        }
        "drop" => {
            p.options.drop_debugger = true;
            p.drop_labels_map.insert("DEV");
            stmts = p.visit_stmts(stmts, StmtsKind::Normal);
        }
        "visit" | "ts" | "upstream" => stmts = p.visit_stmts(stmts, StmtsKind::Normal),
        "class" => {
            let loc = stmts[0].loc;
            let S::SClass(c) = &mut stmts[0].data else { panic!() };
            let r = p.visit_class(loc, &mut c.class, ast::INVALID_REF, b"");
            writeln!(
                b,
                "class {} {} {} {}",
                r.inner_class_name_ref.inner_index,
                r.super_ctor_ref.inner_index,
                r.can_be_removed_if_unused,
                r.body_scope == p.scopes[p.scopes[p.module_scope].children[0]].children[0]
            )
            .unwrap();
        }
        "trim" => {
            for stmt in &mut stmts {
                writeln!(b, "keep={}", should_keep_stmt_in_dead_control_flow(alloc, stmt)).unwrap();
            }
        }
        "lookup" => {
            while let Some(o) = p.scopes_in_order.last() {
                p.push_scope_for_visit_pass(p.scopes[o.scope].kind, o.loc);
            }
            for name in [b"x".as_slice(), b"x", b"arguments", b"z", b"z", b"\xff"] {
                let r = p.find_symbol(Loc::default(), name);
                writeln!(b, "symbol {} {} {}", r.r#ref.inner_index, r.declare_loc.start, r.is_inside_with_scope)
                    .unwrap();
            }
            for name in [b"outer".as_slice(), b"inner", b"z"] {
                let (r, l, ok) = p.find_label_symbol(Loc::default(), name);
                writeln!(b, "label {} {} {}", r.inner_index, l, ok).unwrap();
            }
        }
        _ => panic!("unknown operation {op}"),
    }
    let mut part = p.current_part.take().unwrap();
    writeln!(
        b,
        "state {} {} {} {} {} {} {} {} {}",
        p.scopes_in_order.len(),
        p.is_control_flow_dead,
        p.has_top_level_return,
        p.is_file_considered_esm,
        p.is_file_considered_to_have_esm_exports,
        part.is_live,
        p.single_stmt_depth,
        p.temp_ref_count,
        p.top_level_temp_ref_count
    )
    .unwrap();
    writeln!(b, "try {} {}", p.fn_or_arrow_data_visit.try_body_count, p.fn_or_arrow_data_visit.try_catch_loc.start)
        .unwrap();
    for c in &p.ts_use_counts {
        write!(b, " {c}").unwrap();
    }
    b.push('\n');
    for v in &p.relocated_top_level_vars {
        writeln!(b, "reloc {}@{}", v.r#ref.inner_index, v.loc.start).unwrap();
    }
    part.stmts = stmts;
    let ts_enums = std::mem::take(&mut p.ts_enums);
    let tree = AST {
        module_type_data: Default::default(),
        parts: vec![part],
        symbols: p.symbols,
        expr_comments: p.expr_comments.unwrap_or_default(),
        scopes: p.scopes,
        module_scope: p.module_scope,
        char_freq: None,
        manifest_for_yarn_pnp: None,
        hashbang: b"",
        directives: Default::default(),
        url_for_css: Default::default(),
        top_level_symbol_to_parts_from_parser: Default::default(),
        ts_enums,
        const_values: p.const_values,
        mangled_props: p.mangled_props,
        reserved_props: p.reserved_props,
        import_records: p.import_records,
        named_imports: Default::default(),
        named_exports: Default::default(),
        export_star_import_records: Default::default(),
        source_map_comment: Default::default(),
        export_keyword: p.esm_export_keyword,
        top_level_await_keyword: p.top_level_await_keyword,
        live_top_level_await_keyword: p.live_top_level_await_keyword,
        exports_ref: Default::default(),
        module_ref: Default::default(),
        wrapper_ref: Default::default(),
        approximate_line_count: 0,
        nested_scope_slot_counts: Default::default(),
        has_lazy_export: false,
        uses_exports_ref: false,
        uses_module_ref: false,
        exports_kind: Default::default(),
    };
    b.push_str(&js_ast_text::dump(&tree));
    for msg in log.done() {
        write!(
            b,
            "{}/{}:{}",
            msg.id.0,
            msg.kind as u8,
            msg.string(&logger::OutputOptions::default(), logger::TerminalInfo::default())
        )
        .unwrap();
        for data in std::iter::once(&msg.data).chain(&msg.notes) {
            if let Some(l) = &data.location {
                write!(b, ":{},{},{},", l.line, l.column, l.length).unwrap();
                for byte in l.line_text.iter() {
                    write!(b, "{byte:02x}").unwrap();
                }
                b.push(',');
                for byte in l.suggestion.bytes() {
                    write!(b, "{byte:02x}").unwrap();
                }
            }
        }
        b.push(';');
    }
    b
}

#[test]
fn visit_stmts_golden() {
    let inspect = std::env::var("VISIT_STMTS_TRANSCRIPT").ok().and_then(|s| s.parse::<usize>().ok());
    let mut bad = 0;
    let mut count = 0;
    for (i, line) in include_str!("../tests/golden/visit_stmts.tsv").lines().enumerate() {
        count += 1;
        let mut fields = line.split('\t');
        let op = fields.next().unwrap();
        let flags = fields.next().unwrap();
        let src = fields.next().unwrap();
        let src: Vec<_> = (0..src.len()).step_by(2).map(|i| u8::from_str_radix(&src[i..i + 2], 16).unwrap()).collect();
        let expected = fields.next().unwrap();
        let full = fields.next();
        assert!(fields.next().is_none());
        let result = transcript(op, flags, &src);
        let hash =
            result.bytes().fold(0xcbf29ce484222325u64, |h, byte| (h ^ u64::from(byte)).wrapping_mul(0x100000001b3));
        if hash != u64::from_str_radix(expected, 16).unwrap()
            || full.is_some_and(|s| s != go_std::strconv::quote(result.as_bytes()))
        {
            bad += 1;
            eprintln!("mismatch {} {op} {flags} {}", i + 1, go_std::strconv::quote(&src));
            if bad == 1 && inspect.is_none() {
                eprintln!("Rust {result}\nGo {full:?}");
            }
        }
        if inspect == Some(i + 1) {
            eprintln!("BEGIN ROW\n{result}\nEND ROW");
        }
    }
    assert!(count >= 1000);
    assert_eq!(bad, 0, "out of {count} cases");
}

// The substitution harness binds identifiers without invoking other transforms.
fn bind_names(p: &Parser<'_>, expr: &mut Expr<'_>, refs: &HashMap<&[u8], Ref>) {
    let bind = |e: &mut Expr<'_>| bind_names(p, e, refs);
    match &mut expr.data {
        E::EIdentifier(id) => id.r#ref = refs[p.load_name_from_ref(id.r#ref)],
        E::EUnary(e) => bind(&mut e.value),
        E::EAwait(e) => bind(&mut e.value),
        E::ESpread(e) => bind(&mut e.value),
        E::EImportCall(e) => bind(&mut e.expr),
        E::EDot(e) => bind(&mut e.target),
        E::EIndex(e) => {
            bind(&mut e.target);
            bind(&mut e.index);
        }
        E::EBinary(e) => {
            bind(&mut e.left);
            bind(&mut e.right);
        }
        E::EIf(e) => {
            bind(&mut e.test);
            bind(&mut e.yes);
            bind(&mut e.no);
        }
        E::ECall(e) => {
            bind(&mut e.target);
            for arg in &mut e.args {
                bind(arg);
            }
        }
        E::ETemplate(e) => {
            if let Some(tag) = &mut e.tag_or_nil {
                bind(tag);
            }
            for part in &mut e.parts {
                bind(&mut part.value);
            }
        }
        E::EArray(e) => {
            for item in &mut e.items {
                bind(item);
            }
        }
        E::EObject(e) => {
            for prop in &mut e.properties {
                bind(&mut prop.key);
                if let Some(v) = &mut prop.value_or_nil {
                    bind(v);
                }
            }
        }
        _ => {}
    }
}
