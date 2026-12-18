//! Compare lowering with the pinned Go visitor, before the linker or printer.
use super::js_parser_visit_stmts::*;
use super::*;
use js_ast::{Part, AST, S};
use std::fmt::Write as _;

fn transcript(op: &str, flags: &str, features: u64, src: &[u8]) -> String {
    let mut source = test_util::source_for_test_bytes(src);
    source.index = 37;
    let mut cfg = config::Options { unsupported_js_features: compat::JSFeature(features), ..Default::default() };
    for ch in flags.bytes() {
        match ch {
            b't' => cfg.ts.parse = true,
            b'm' => cfg.minify_syntax = true,
            b'f' => cfg.output_format = config::FormatESModule,
            b'B' => cfg.mode = config::ModeBundle,
            _ => panic!("unexpected flag {ch}"),
        }
    }
    let mut b = String::new();
    let options = options_from_config(&cfg);
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let result = js_lexer::new_lexer(log.clone(), &source, options.ts).and_then(|lexer| {
        let mut p = new_parser(alloc, log.clone(), &source, lexer, options);
        p.fn_or_arrow_data_parse.r#await = AwaitOrYield::AllowExpr;
        p.fn_or_arrow_data_parse.is_top_level = true;
        let mut stmts = p.parse_stmts_up_to(
            js_lexer::TEndOfFile,
            ParseStmtOpts { is_module_scope: true, allow_directive_prologue: true, ..Default::default() },
        )?;
        p.prepare_for_visit_pass();
        p.will_wrap_module_in_try_catch_for_using = p.should_lower_using_declarations(&stmts);
        p.current_part = Some(Part::default());
        match op {
            "capture" => {
                for _ in src {
                    p.capture_this();
                    p.capture_arguments();
                }
            }
            "fn" => {
                let S::SFunction(s) = &mut stmts[0].data else { panic!() };
                let loc = s.r#fn.open_paren_loc;
                visit_function(&mut p, &mut s.r#fn, loc);
            }
            "fn-expr" => {
                let S::SExpr(s) = &mut stmts[0].data else { panic!() };
                let value = &mut s.value;
                if let E::EObject(obj) = &mut value.data {
                    let value = obj.properties[0].value_or_nil.as_mut().unwrap();
                    let E::EFunction(f) = &mut value.data else { panic!() };
                    visit_function(&mut p, &mut f.r#fn, value.loc);
                } else {
                    let E::EFunction(f) = &mut value.data else { panic!() };
                    visit_function(&mut p, &mut f.r#fn, value.loc);
                }
            }
            "loop0" | "loop1" | "loop2" | "rest0" | "rest1" | "rest2" => {
                let loc = stmts[0].loc;
                let S::SForOf(loop_stmt) = &mut stmts[0].data else { panic!() };
                let s = &mut **loop_stmt;
                let S::SLocal(local) = &mut s.init.data else { panic!() };
                local.decls.truncate(usize::from(op.as_bytes()[4] - b'0'));
                if op.starts_with("loop") {
                    let S::SForOf(s) = stmts.remove(0).data else { panic!() };
                    stmts = p.lower_for_await_loop(loc, s.into_inner(), stmts);
                } else {
                    p.lower_object_rest_in_for_loop_init(&mut s.init, &mut s.body);
                }
            }
            "visit" => stmts = p.visit_stmts(stmts, StmtsKind::Normal),
            _ => panic!("{op}"),
        }
        writeln!(b, "temps {} {}", p.temp_ref_count, p.top_level_temp_ref_count).unwrap();
        for refs in [&p.temp_refs_to_declare, &p.top_level_temp_refs_to_declare] {
            for v in refs {
                write!(b, "{} ", v.r#ref.inner_index).unwrap();
            }
            b.push('\n');
        }
        let mut keys: Vec<_> = p.runtime_imports.keys().collect();
        keys.sort();
        for name in keys {
            let v = p.runtime_imports[name];
            writeln!(b, "{name} {}@{}", v.r#ref.inner_index, v.loc.start).unwrap();
        }
        for count in &p.ts_use_counts {
            write!(b, " {count}").unwrap();
        }
        b.push('\n');
        let mut part = p.current_part.take().unwrap();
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
        Ok(())
    });
    if result.is_err() {
        b.push_str("error");
    }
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
fn lower_golden() {
    let inspect = std::env::var("LOWER_TRANSCRIPT").ok().and_then(|s| s.parse::<usize>().ok());
    let mut bad = 0;
    let mut count = 0;
    for (i, line) in include_str!("../tests/golden/lower.tsv").lines().enumerate() {
        count += 1;
        let mut fields = line.split('\t');
        let op = fields.next().unwrap();
        let flags = fields.next().unwrap();
        let features = u64::from_str_radix(fields.next().unwrap(), 16).unwrap();
        let src = fields.next().unwrap();
        let src: Vec<_> = (0..src.len()).step_by(2).map(|i| u8::from_str_radix(&src[i..i + 2], 16).unwrap()).collect();
        let expected = fields.next().unwrap();
        let full = fields.next();
        assert!(fields.next().is_none());
        let result = transcript(op, flags, features, &src);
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

// Note: The temporary visit_fn seam omits the call to lowerFunction.
// Reproduce its scope and argument setup here until js_parser.go:17205 lands.
fn visit_function<'a>(p: &mut Parser<'a>, f: &mut js_ast::Fn<'a>, scope_loc: Loc) {
    let old = std::mem::replace(
        &mut p.fn_or_arrow_data_visit,
        FnOrArrowDataVisit {
            is_async: f.is_async,
            is_generator: f.is_generator,
            should_lower_super_property_access: f.is_async
                && p.options.unsupported_js_features.has(compat::ASYNC_AWAIT),
            ..Default::default()
        },
    );
    let only = std::mem::replace(
        &mut p.fn_only_data_visit,
        FnOnlyDataVisit {
            is_this_nested: true,
            is_new_target_allowed: true,
            arguments_ref: Some(f.arguments_ref),
            ..Default::default()
        },
    );
    if let Some(name) = f.name {
        p.record_declared_symbol(name.r#ref);
    }
    p.push_scope_for_visit_pass(js_ast::ScopeFunctionArgs, scope_loc);
    p.visit_args(
        &mut f.args,
        js_parser_visit_expr::VisitArgsOpts {
            body: &f.body.block.stmts,
            has_rest_arg: f.has_rest_arg,
            is_unique_formal_parameters: f.is_unique_formal_parameters,
            ..Default::default()
        },
    );
    p.push_scope_for_visit_pass(js_ast::ScopeFunctionBody, f.body.loc);
    if let Some(name) = f.name {
        p.validate_declared_symbol_name(name.loc, p.symbols[name.r#ref.inner_index as usize].original_name);
    }
    f.body.block.stmts = p.visit_stmts_and_prepend_temp_refs(
        std::mem::take(&mut f.body.block.stmts),
        PrependTempRefsOpts { fn_body_loc: Some(f.body.loc), kind: StmtsKind::FnBody, ..Default::default() },
    );
    p.pop_scope();
    p.lower_function(
        &mut f.is_async,
        Some(&mut f.is_generator),
        &mut f.args,
        f.body.loc,
        &mut f.body.block,
        None,
        &mut f.has_rest_arg,
        false,
    );
    p.pop_scope();
    p.fn_only_data_visit = only;
    p.fn_or_arrow_data_visit = old;
}

#[test]
fn deep_nullish_coalescing() {
    const DEPTH: usize = 20_000;
    let source = test_util::source_for_test(&format!("a(){}", " ?? b".repeat(DEPTH)));
    let arena = arena::Arena::new();
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let cfg = config::Options { unsupported_js_features: compat::NULLISH_COALESCING, ..Default::default() };
    let opts = options_from_config(&cfg);
    let lexer = js_lexer::new_lexer(log.clone(), &source, opts.ts).unwrap();
    let mut p = new_parser(arena.alloc(), log, &source, lexer, opts);
    let expr = p.parse_expr(js_ast::LLowest).unwrap();
    assert_eq!(p.lexer.token, js_lexer::TEndOfFile);
    p.prepare_for_visit_pass();
    p.current_part = Some(Part::default());
    let lowered = p.visit_expr(expr);
    assert!(matches!(lowered.data, E::EIf(_)));
    js_parser_visit_expr::binary::discard_expr(lowered);
    assert_eq!(p.temp_refs_to_declare.len(), DEPTH);
}

#[test]
fn deep_using_blocks() {
    use js_ast::*;
    const DEPTH: usize = 4096;
    let source = test_util::source_for_test("");
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let lexer = js_lexer::new_lexer(log.clone(), &source, Default::default()).unwrap();
    let mut p = new_parser(alloc, log, &source, lexer, Options::default());
    p.options.unsupported_js_features = compat::USING;
    p.prepare_for_visit_pass();
    p.current_part = Some(Part::default());
    let mut stmts = alloc.new_vec();
    // As the visitor unwinds, each scope wraps its already visited child.
    // Building and dismantling the tree iteratively isolates the lowering pass.
    for i in 0..DEPTH {
        let loc = Loc { start: i as i32 };
        let r = p.new_symbol(ast::SymbolOther, b"x");
        let local = Stmt {
            loc,
            data: S::SLocal(alloc.new_box(SLocal {
                kind: if i % 2 == 0 { LocalUsing } else { LocalAwaitUsing },
                decls: alloc.vec_from_iter([Decl {
                    binding: Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: r }) },
                    value_or_nil: Some(Expr { loc, data: E::ENull(ENull) }),
                }]),
                ..Default::default()
            })),
        };
        let child = Stmt { loc, data: S::SBlock(alloc.new_box(SBlock { stmts, ..Default::default() })) };
        stmts = p.finish_visit_stmts(alloc.vec_from_iter([local, child]), StmtsKind::Normal);
    }
    for i in (0..DEPTH).rev() {
        assert_eq!(stmts.len(), 2);
        let S::STry(mut t) = stmts.pop().unwrap().data else { panic!() };
        assert_eq!(t.finally.as_ref().unwrap().block.stmts.len(), 1 + i % 2);
        let S::SBlock(child) = t.block.stmts.pop().unwrap().data else { panic!() };
        stmts = child.into_inner().stmts;
    }
    assert!(stmts.is_empty());
}
