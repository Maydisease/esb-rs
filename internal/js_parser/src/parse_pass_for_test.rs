//! Parse once and expose all first-pass state to the integration test. The
//! caller owns the arena and serializes the AST with the js_ast_text dev dependency.
use super::*;
use js_ast::{Part, AST};
use std::fmt::Write as _;

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

fn pass_state(p: &Parser<'_>, b: &mut String) {
    let l = &p.lexer;
    writeln!(
        b,
        "token {}@{}+{} {} {} {} {}",
        l.token as u8,
        l.loc().start,
        l.range().len,
        l.prev_token_was_await_keyword,
        l.await_keyword_loc.start,
        l.fn_or_arrow_start_loc.start,
        p.options.jsx.parse
    )
    .unwrap();
    write!(
        b,
        "loc {} {} {} {}",
        p.latest_arrow_arg_loc.start,
        p.forbid_suffix_after_as_loc.start,
        p.first_jsx_element_loc.start,
        p.after_arrow_body_loc.start
    )
    .unwrap();
    for r in [
        p.esm_import_statement_keyword,
        p.esm_import_meta,
        p.esm_export_keyword,
        p.enclosing_class_keyword,
        p.top_level_await_keyword,
        p.live_top_level_await_keyword,
    ] {
        write!(b, " {}+{}", r.loc.start, r.len).unwrap();
    }
    write!(b, "\nflags {} {}", p.single_stmt_depth, p.parse_experimental_decorator_nesting).unwrap();
    for flag in [
        p.allow_in,
        p.has_top_level_return,
        p.latest_return_had_semicolon,
        p.has_non_local_export_declare_inside_namespace,
        p.should_fold_type_script_constant_expressions,
        p.is_file_considered_to_have_esm_exports,
        p.is_file_considered_esm,
        p.will_wrap_module_in_try_catch_for_using,
        p.should_add_key_comment,
        p.suppress_warnings_about_weird_code,
    ] {
        b.push_str(if flag { " 1" } else { " 0" });
    }
    let ctx = &p.fn_or_arrow_data_parse;
    write!(
        b,
        "\nfn {} {} {}+{} {}",
        ctx.r#await as u8, ctx.r#yield as u8, ctx.async_range.loc.start, ctx.async_range.len, ctx.needs_async_loc.start
    )
    .unwrap();
    for flag in [
        ctx.allow_super_call,
        ctx.allow_super_property,
        ctx.is_top_level,
        ctx.is_constructor,
        ctx.is_type_script_declare,
        ctx.is_this_disallowed,
        ctx.is_return_disallowed,
        ctx.allow_missing_body_for_type_script,
    ] {
        b.push_str(if flag { " 1" } else { " 0" });
    }
    if let Some(e) = &ctx.arrow_arg_errors {
        write!(
            b,
            " deferred {}+{} {}+{}",
            e.invalid_expr_await.loc.start,
            e.invalid_expr_await.len,
            e.invalid_expr_yield.loc.start,
            e.invalid_expr_yield.len
        )
        .unwrap();
    }
    b.push_str("\norder");
    // Scope IDs and namespace identities must survive discarded scopes and
    // shared namespace maps. Use the position in scopesInOrder, not addresses.
    let mut indices = HashMap::new();
    let mut namespaces = HashMap::new();
    for (i, s) in p.scopes_in_order.iter().enumerate() {
        indices.insert(s.scope, i + 1);
        write!(b, " {}", s.loc.start).unwrap();
        if let Some(ns) = &p.scopes[s.scope].ts_namespace {
            namespaces.entry(ns.exported_members).or_insert(i + 1);
        }
    }
    let decorator = ctx.decorator_scope.and_then(|id| indices.get(&id)).copied().unwrap_or(0);
    writeln!(b, " current={} decorator={decorator}", indices.get(&p.current_scope).copied().unwrap_or(0)).unwrap();
    for name in &p.allocated_names {
        writeln!(b, "name {}", hex(name)).unwrap();
    }
    if !p.ts_use_counts.is_empty() {
        b.push_str("uses");
        for count in &p.ts_use_counts {
            write!(b, " {count}").unwrap();
        }
        b.push('\n');
    }
    let mut entries = Vec::new();
    for r in p.legacy_octal_literals.values() {
        entries.push(format!("octal {}+{}", r.loc.start, r.len));
    }
    for name in p.lower_all_of_these_private_names.keys() {
        entries.push(format!("private {}", hex(name)));
    }
    for name in p.local_type_names.keys() {
        entries.push(format!("type {}", hex(name)));
    }
    for name in &p.unrepresentable_identifiers {
        entries.push(format!("unicode {}", hex(name)));
    }
    for (i, links) in
        [&p.private_getters, &p.private_setters, &p.hoisted_ref_for_sloppy_mode_block_fn].into_iter().enumerate()
    {
        for (k, v) in links {
            entries.push(format!("map{i} {}.{} {}.{}", k.source_index, k.inner_index, v.source_index, v.inner_index));
        }
    }
    for (i, links) in [&p.jsx_runtime_imports, &p.jsx_legacy_imports, &p.runtime_imports].into_iter().enumerate() {
        for (k, v) in links {
            entries.push(format!(
                "runtime{i} {} {}.{}@{}",
                hex(k.as_bytes()),
                v.r#ref.source_index,
                v.r#ref.inner_index,
                v.loc.start
            ));
        }
    }
    for r in p.is_import_item.keys() {
        entries.push(format!("item {}.{}", r.source_index, r.inner_index));
    }
    for (r, items) in &p.import_items_for_namespace {
        let key = format!("import {}.{} {}", r.source_index, r.inner_index, items.import_record_index);
        for (alias, v) in &items.entries {
            entries.push(format!(
                "{key} {} {}.{}@{}",
                hex(alias.as_bytes()),
                v.r#ref.source_index,
                v.r#ref.inner_index,
                v.loc.start
            ));
        }
        entries.push(key);
    }
    for (loc, scopes) in &p.scopes_in_order_for_enum {
        let mut line = format!("enum {}", loc.start);
        for s in scopes {
            write!(line, " {}@{}", indices.get(&s.scope).copied().unwrap_or(0), s.loc.start).unwrap();
        }
        entries.push(line);
    }
    for (r, data) in &p.ref_to_ts_namespace_member_data {
        use js_ast::TSNamespaceMemberData::*;
        let key = format!("member {}.{}", r.source_index, r.inner_index);
        match data {
            TSNamespaceMemberProperty(_) => entries.push(format!("{key} property")),
            TSNamespaceMemberNamespace(m) => {
                entries.push(format!("{key} namespace {}", namespaces.get(&m.exported_members).copied().unwrap_or(0)))
            }
            _ => panic!("unexpected member {data:?}"),
        }
    }
    entries.sort();
    for line in entries {
        b.push_str(&line);
        b.push('\n');
    }
}

#[doc(hidden)]
pub fn parse_pass_for_test<'a>(
    alloc: Alloc<'a>,
    log: Log,
    source: &'a Source,
    mut options: Options<'a>,
) -> (String, Option<AST<'a>>) {
    // Default options for JSX elements
    if options.jsx.factory.parts.is_empty() {
        options.jsx.factory =
            config::DefineExpr { parts: vec!["React".into(), "createElement".into()], ..Default::default() };
    }
    if options.jsx.fragment.parts.is_empty() && options.jsx.fragment.constant.is_none() {
        options.jsx.fragment =
            config::DefineExpr { parts: vec!["React".into(), "Fragment".into()], ..Default::default() };
    }
    if options.jsx.import_source.is_empty() {
        options.jsx.import_source = "react".into();
    }

    let Ok(lexer) = js_lexer::new_lexer(log.clone(), source, options.ts) else {
        return ("error\n".into(), None);
    };
    let mut p = new_parser(alloc, log, source, lexer, options);
    let mut hashbang: &'a [u8] = b"";
    let mut run = || {
        // Consume a leading hashbang comment
        if p.lexer.token == js_lexer::THashbang {
            hashbang = p.lexer.raw();
            p.lexer.next()?;
        }

        // Allow top-level await
        p.fn_or_arrow_data_parse.r#await = AwaitOrYield::AllowExpr;
        p.fn_or_arrow_data_parse.is_top_level = true;

        // Parse the file in the first pass, but do not bind symbols
        p.parse_stmts_up_to(
            js_lexer::TEndOfFile,
            ParseStmtOpts { is_module_scope: true, allow_directive_prologue: true, ..Default::default() },
        )
    };
    let mut state = String::new();
    let stmts = run().unwrap_or_else(|_| {
        state.push_str("error\n");
        alloc.new_vec()
    });
    pass_state(&p, &mut state);
    let part = Part { stmts, scopes: p.scopes_in_order.iter().map(|s| s.scope).collect(), ..Default::default() };
    let tree = AST {
        module_type_data: Default::default(),
        parts: vec![part],
        symbols: p.symbols,
        expr_comments: p.expr_comments.unwrap_or_default(),
        scopes: p.scopes,
        module_scope: p.scopes_in_order[0].scope,
        char_freq: None,
        manifest_for_yarn_pnp: None,
        hashbang,
        directives: Default::default(),
        url_for_css: Default::default(),
        top_level_symbol_to_parts_from_parser: Default::default(),
        ts_enums: Default::default(),
        const_values: Default::default(),
        mangled_props: p.mangled_props,
        reserved_props: p.reserved_props,
        import_records: p.import_records,
        named_imports: Default::default(),
        named_exports: Default::default(),
        export_star_import_records: Default::default(),
        source_map_comment: Default::default(),
        export_keyword: p.esm_export_keyword,
        top_level_await_keyword: p.top_level_await_keyword,
        live_top_level_await_keyword: Default::default(),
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
    (state, Some(tree))
}
