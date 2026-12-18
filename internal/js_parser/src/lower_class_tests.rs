//! Compare the complete class lowering result with the pinned Go package.
use super::js_parser_visit_stmts::StmtsKind;
use super::*;
use js_ast::{BinOpAdd, Part, AST, S};
use std::fmt::Write as _;

fn transcript(op: &str, flags: &str, features: u64, src: &[u8]) -> String {
    let mut source = test_util::source_for_test_bytes(src);
    source.index = 37;
    let mut cfg = config::Options { unsupported_js_features: compat::JSFeature(features), ..Default::default() };
    for ch in flags.bytes() {
        match ch {
            b't' => cfg.ts.parse = true,
            b'e' => cfg.ts.config.experimental_decorators = config::True,
            b'a' => cfg.ts.config.use_define_for_class_fields = config::False,
            b'm' => cfg.minify_syntax = true,
            b'B' => cfg.mode = config::ModeBundle,
            b'f' => cfg.output_format = config::FormatESModule,
            b'K' => cfg.keep_names = true,
            b'q' => {
                cfg.mangle_props = Some(config::Regexp::compile("_$").unwrap());
                cfg.reserve_props = Some(config::Regexp::compile("^keep").unwrap());
                cfg.mangle_quoted = true;
            }
            _ => panic!("unexpected flag {ch}"),
        }
    }
    if cfg.ts.parse && !flags.contains('a') {
        cfg.ts.config.use_define_for_class_fields = config::True;
    }
    let options = options_from_config(&cfg);
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let mut b = String::new();
    let parse = || -> LexResult<String> {
        let lexer = js_lexer::new_lexer(log.clone(), &source, options.ts)?;
        let mut p = new_parser(alloc, log.clone(), &source, lexer, options);
        p.fn_or_arrow_data_parse.r#await = AwaitOrYield::AllowExpr;
        p.fn_or_arrow_data_parse.is_top_level = true;
        let stmts = p.parse_stmts_up_to(
            js_lexer::TEndOfFile,
            ParseStmtOpts { is_module_scope: true, allow_directive_prologue: true, ..Default::default() },
        )?;
        p.prepare_for_visit_pass();
        p.current_part = Some(Part::default());
        let mut b = String::new();
        let mut stmts = if op.starts_with("direct:") {
            // Compare lowerClass on parsed classes with arrow subtrees, independently
            // of the lowerFunction pass that runs during arrow visitation.
            let r = super::js_parser_visit_class::VisitClassResult {
                body_scope: NO_SCOPE,
                inner_class_name_ref: ast::INVALID_REF,
                super_ctor_ref: ast::INVALID_REF,
                can_be_removed_if_unused: false,
            };
            let mut stmts = stmts;
            assert_eq!(stmts.len(), 1);
            if let S::SExpr(s) = &mut stmts[0].data {
                let value = &mut s.value;
                let expr = if let E::EBinary(e) = &mut value.data { &mut e.right } else { value };
                (_, *expr, _) = p.lower_class(Default::default(), expr.take(), r, b"");
                stmts
            } else {
                p.lower_class(stmts.remove(0), Expr::default(), r, b"").0
            }
        } else {
            p.visit_stmts(stmts, StmtsKind::Normal)
        };
        if op.starts_with("add") || op.starts_with("assign") || op.starts_with("call") {
            let S::SClass(c) = &mut stmts[0].data else { panic!() };
            let class = &mut c.class;
            let prop = class.properties.last_mut().unwrap();
            let E::EFunction(f) = &mut prop.value_or_nil.as_mut().unwrap().data else { panic!() };
            let S::SReturn(ret) = &mut f.r#fn.body.block.stmts[0].data else { panic!() };
            let value = ret.value_or_nil.as_mut().unwrap();
            p.options.unsupported_js_features = compat::CLASS_FIELD
                | compat::CLASS_PRIVATE_ACCESSOR
                | compat::CLASS_PRIVATE_BRAND_CHECK
                | compat::CLASS_PRIVATE_FIELD
                | compat::CLASS_PRIVATE_METHOD
                | compat::CLASS_PRIVATE_STATIC_ACCESSOR
                | compat::CLASS_PRIVATE_STATIC_FIELD
                | compat::CLASS_PRIVATE_STATIC_METHOD
                | compat::CLASS_STATIC_BLOCKS
                | compat::CLASS_STATIC_FIELD
                | compat::DECORATORS;
            p.fn_only_data_visit.inner_class_name_ref = Some(class.name.unwrap().r#ref);
            p.fn_only_data_visit.is_in_static_class_context = !op.ends_with('i');
            p.fn_only_data_visit.should_replace_this_with_inner_class_name_ref = op.ends_with('r');
            p.fn_or_arrow_data_visit.should_lower_super_property_access = true;
            if op.starts_with("call") {
                let E::ECall(call) = &mut value.data else { panic!() };
                p.maybe_lower_super_property_get_inside_call(call);
            } else if op.starts_with("add") {
                let E::EBinary(binary) = value.take().data else { panic!() };
                let mut binary = binary.into_inner();
                *value = if let Some((target, loc, private)) = p.extract_private_index(&mut binary.left) {
                    p.lower_private_set_bin_op(target, loc, &private, BinOpAdd, binary.right)
                } else {
                    let key = p.extract_super_property(&mut binary.left).unwrap();
                    p.lower_super_property_set_bin_op(binary.left.loc, key, BinOpAdd, binary.right)
                };
            } else {
                writeln!(b, "changed {}", p.lower_super_property_or_private_in_assign(value)).unwrap();
            }
        }
        let mut names: Vec<_> = p.runtime_imports.iter().collect();
        names.sort_by_key(|(name, _)| *name);
        for (name, it) in names {
            writeln!(b, "runtime {name} {}@{}", it.r#ref.inner_index, it.loc.start).unwrap();
        }
        writeln!(b, "temps {} {}", p.temp_ref_count, p.top_level_temp_ref_count).unwrap();
        for (i, refs) in [&p.temp_refs_to_declare, &p.top_level_temp_refs_to_declare].into_iter().enumerate() {
            for temp in refs {
                writeln!(b, "{i} {} {}", temp.r#ref.inner_index, temp.value_or_nil.is_some()).unwrap();
            }
        }
        for r in &p.temp_lets_to_declare {
            writeln!(b, "let {}", r.inner_index).unwrap();
        }
        for count in &p.ts_use_counts {
            write!(b, " {count}").unwrap();
        }
        b.push('\n');
        if op == "printedKey" {
            // Note: Only for Go EDot names that are not valid UTF-8, compare
            // the key as passed to printQuotedUTF16 and its source location.
            let S::SClass(c) = &stmts[0].data else { panic!() };
            let E::EFunction(f) = &c.class.properties[0].value_or_nil.as_ref().unwrap().data else { panic!() };
            let S::SExpr(s) = &f.r#fn.body.block.stmts[0].data else { panic!() };
            let E::EBinary(e) = &s.value.data else { panic!() };
            let E::EIndex(e) = &e.left.data else { panic!() };
            let E::EString(key) = &e.index.data else { panic!() };
            write!(b, "key@{}", e.index.loc.start).unwrap();
            for unit in key.value {
                write!(b, " {unit:04x}").unwrap();
            }
            return Ok(b);
        }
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
        Ok(b)
    };
    match parse() {
        Ok(result) => b = result,
        Err(_) => b.push_str("error\n"),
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
fn lower_class_golden() {
    let inspect = std::env::var("LOWER_CLASS_TRANSCRIPT").ok().and_then(|s| s.parse::<usize>().ok());
    let mut bad = 0;
    let mut count = 0;
    for (i, line) in include_str!("../tests/golden/lower_class.tsv").lines().enumerate() {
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
            eprintln!("mismatch {} {op} {flags} {features:x} {}", i + 1, go_std::strconv::quote(&src));
            if bad == 1 && inspect.is_none() {
                eprintln!("Rust {result}\nGo {full:?}");
            }
        }
        if inspect == Some(i + 1) {
            eprintln!("BEGIN ROW\n{result}\nEND ROW");
        }
    }
    assert!(count >= 8000);
    assert_eq!(bad, 0, "out of {count} cases");
}
