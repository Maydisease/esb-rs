use super::*;
use std::fmt::Write;

#[test]
fn usage_golden() {
    check_golden("usage", |options, source, log| {
        let flags = options.parse::<u8>().unwrap();
        let mut source = source.clone();
        source.index = (flags & 1) as u32;
        let arena = arena::Arena::new();
        let alloc = arena.alloc();
        let cfg = config::Options {
            ts: config::TSOptions { parse: flags & 2 != 0, ..Default::default() },
            jsx: config::JSXOptions { development: flags & 4 != 0, ..Default::default() },
            mode: if flags & 8 != 0 { config::ModeBundle } else { config::ModePassThrough },
            output_format: if flags & 16 != 0 { config::FormatCommonJS } else { config::FormatPreserve },
            ..Default::default()
        };
        let lexer = js_lexer::new_lexer(log.clone(), &source, cfg.ts).unwrap();
        let mut p = new_parser(alloc, log, &source, lexer, options_from_config(&cfg));
        p.module_scope = p.current_scope;
        p.require_ref = p.new_symbol(ast::SymbolUnbound, b"require");
        p.is_control_flow_dead = flags & 32 != 0;
        if flags & 64 != 0 {
            p.current_part = Some(js_ast::Part::default());
        }
        let r = p.new_symbol(ast::SymbolOther, b"x");
        let mut b = String::new();
        for op in b"+-++-.+s+n?--+" {
            let id = Expr {
                data: E::EIdentifier(alloc.new_box(js_ast::EIdentifier { r#ref: r, ..Default::default() })),
                ..Default::default()
            };
            match op {
                b'+' => p.record_usage(r),
                b'-' => p.ignore_usage(r),
                b'.' => p.ignore_usage_of_identifier_in_dot_chain(&Expr {
                    data: E::EDot(alloc.new_box(js_ast::EDot { target: id, ..Default::default() })),
                    ..Default::default()
                }),
                b's' | b'n' => {
                    let data = if *op == b's' {
                        E::EString(alloc.new_box(js_ast::EString::default()))
                    } else {
                        E::ENumber(js_ast::ENumber::default())
                    };
                    let index = Expr { data, ..Default::default() };
                    p.ignore_usage_of_identifier_in_dot_chain(&Expr {
                        data: E::EIndex(alloc.new_box(js_ast::EIndex { target: id, index, ..Default::default() })),
                        ..Default::default()
                    });
                }
                b'?' => p.ignore_usage_of_identifier_in_dot_chain(&Expr {
                    data: E::ENull(js_ast::ENull),
                    ..Default::default()
                }),
                _ => unreachable!(),
            }
            let usage = p.current_part.as_ref().and_then(|part| part.symbol_uses.get(&r));
            write!(
                b,
                "{}/{}/{},",
                p.symbols[r.inner_index as usize].use_count_estimate,
                usage.is_some(),
                usage.map_or(0, |u| u.count_estimate)
            )
            .unwrap();
        }
        let mut stmts = alloc.new_vec();
        fn put<'a>(alloc: Alloc<'a>, stmts: &mut arena::Vec<'a, js_ast::Stmt<'a>>, value: Expr<'a>) {
            stmts.push(
                alloc,
                js_ast::Stmt {
                    loc: value.loc,
                    data: js_ast::S::SExpr(alloc.new_box(js_ast::SExpr { value, ..Default::default() })),
                },
            );
        }
        for start in 1..=2 {
            let loc = Loc { start };
            put(alloc, &mut stmts, p.value_to_substitute_for_require(loc));
            put(
                alloc,
                &mut stmts,
                p.call_runtime(
                    loc,
                    "__helper",
                    alloc.vec_from_std(vec![Expr { data: E::ENull(js_ast::ENull), ..Default::default() }]),
                ),
            );
            for jsx in [JSXImportJSX, JSXImportJSXS, JSXImportFragment, JSXImportCreateElement] {
                put(alloc, &mut stmts, p.import_jsx_symbol(loc, jsx));
            }
            write!(
                b,
                "{}/{}/{},",
                p.make_promise_ref().inner_index,
                p.make_reg_exp_ref().inner_index,
                p.make_big_int_ref().inner_index
            )
            .unwrap();
        }
        for n in &p.ts_use_counts {
            write!(b, "t{n}").unwrap();
        }
        for imports in [&p.runtime_imports, &p.jsx_legacy_imports, &p.jsx_runtime_imports] {
            b.push('|');
            for s in &p.symbols {
                let name = std::str::from_utf8(s.original_name).unwrap();
                if let Some(it) = imports.get(name) {
                    write!(b, "{name}={}.{},", it.loc.start, it.r#ref.inner_index).unwrap();
                }
            }
        }
        let mut part = p.current_part.take().unwrap_or_default();
        part.stmts = stmts;
        let tree = js_ast::AST {
            parts: vec![part],
            symbols: p.symbols,
            scopes: p.scopes,
            module_scope: p.module_scope,
            import_records: p.import_records,
            module_type_data: Default::default(),
            expr_comments: Default::default(),
            char_freq: None,
            manifest_for_yarn_pnp: None,
            hashbang: &[],
            directives: vec![],
            url_for_css: String::new(),
            top_level_symbol_to_parts_from_parser: HashMap::default(),
            ts_enums: HashMap::default(),
            const_values: HashMap::default(),
            mangled_props: HashMap::default(),
            reserved_props: HashMap::default(),
            named_imports: HashMap::default(),
            named_exports: HashMap::default(),
            export_star_import_records: vec![],
            source_map_comment: Default::default(),
            export_keyword: Default::default(),
            top_level_await_keyword: Default::default(),
            live_top_level_await_keyword: Default::default(),
            exports_ref: Default::default(),
            module_ref: Default::default(),
            wrapper_ref: Default::default(),
            approximate_line_count: 0,
            nested_scope_slot_counts: Default::default(),
            has_lazy_export: false,
            uses_exports_ref: false,
            uses_module_ref: false,
            exports_kind: js_ast::ExportsNone,
        };
        b.push_str(&js_ast_text::dump(&tree));
        if std::env::var("ORACLE_TRANSCRIPT").ok() == Some(format!("usage:{flags}")) {
            eprintln!("{b}");
        }
        let hash = b.bytes().fold(0xcbf29ce484222325_u64, |h, c| (h ^ u64::from(c)).wrapping_mul(0x100000001b3));
        format!("{hash:016x}")
    });
}

#[test]
fn feature_golden() {
    check_golden("feature", |opts, source, log| {
        let (feature, flags) = opts.split_once(',').unwrap();
        let feature = compat::JSFeature(feature.parse().unwrap());
        let flags = flags.parse::<i32>().unwrap();
        let arena = arena::Arena::new();
        let mut opts = Options::default();
        if flags & 1 != 0 {
            opts.unsupported_js_features = feature;
        }
        if flags & 2 != 0 {
            opts.output_format = config::FormatIIFE;
            opts.original_target_env = "es5".into();
            opts.unsupported_js_feature_overrides_mask = compat::ARROW;
        }
        let lexer = js_lexer::new_lexer(log.clone(), source, opts.ts).unwrap();
        let mut p = new_parser(arena.alloc(), log, source, lexer, opts);
        p.fn_or_arrow_data_visit.try_body_count = flags / 4 - 1;
        p.mark_syntax_feature(feature, Range { len: 5, ..Default::default() }).to_string()
    });
}
