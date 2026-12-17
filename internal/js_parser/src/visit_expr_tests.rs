//! Replay visit_expr_test.go against individual expressions before linking.
//! The oracle names the dependency at every unported boundary in the table.
use super::*;
use std::fmt::Write as _;
use std::sync::OnceLock;

const JSX: u32 = 1;
const PRESERVE: u32 = 1 << 1;
const MINIFY: u32 = 1 << 2;
const MANGLE: u32 = 1 << 3;
const UNSUPPORTED: u32 = 1 << 4;
const NO_IN: u32 = 1 << 5;
const AWAIT_IDENT: u32 = 1 << 6;
const YIELD: u32 = 1 << 7;
const FORBID: u32 = 1 << 8;
const SUPER: u32 = 1 << 9;
const NO_THIS: u32 = 1 << 10;
const TS: u32 = 1 << 11;
const AUTOMATIC: u32 = 1 << 12;
const IGNORE_DCE: u32 = 1 << 13;
const DECORATOR: u32 = 1 << 14;
const NOT_TOP: u32 = 1 << 15;
const IIFE: u32 = 1 << 16;
const QUOTED: u32 = 1 << 17;

const STRICT: u32 = 1 << 18;
const ESM: u32 = 1 << 19;
const BUNDLE: u32 = 1 << 20;
const QUIET: u32 = 1 << 21;
const DEFINE: u32 = 1 << 22;
const FOLD: u32 = 1 << 23;
const ASSIGN: u32 = 1 << 24;
const NESTED: u32 = 1 << 25;
const INJECT: u32 = 1 << 26;

// Keep this in sync with exprOptions in the shared Go oracle.
fn config_for_expr<'a>(flags: u32) -> config::Options<'a> {
    let mut c = config::Options {
        minify_syntax: flags & MINIFY != 0,
        minify_whitespace: flags & MINIFY != 0,
        ignore_dce_annotations: flags & IGNORE_DCE != 0,
        mangle_quoted: flags & QUOTED != 0,
        ..Default::default()
    };
    c.ts.parse = flags & TS != 0;
    c.jsx.parse = flags & JSX != 0;
    c.jsx.preserve = flags & PRESERVE != 0;
    c.jsx.automatic_runtime = flags & AUTOMATIC != 0;
    c.jsx.factory.parts = vec!["React".into(), "createElement".into()];
    c.jsx.fragment.parts = vec!["React".into(), "Fragment".into()];
    c.jsx.import_source = "react".into();
    if flags & MANGLE != 0 {
        c.mangle_props = Some(config::Regexp::compile("_$").unwrap());
        c.reserve_props = Some(config::Regexp::compile("^keep").unwrap());
    }
    if flags & UNSUPPORTED != 0 {
        c.unsupported_js_features = compat::JSFeature(u64::MAX);
        c.original_target_env = "es5".into();
    }
    if flags & IIFE != 0 {
        c.output_format = config::FormatIIFE;
    }
    c
}

fn hex(b: &mut String, bytes: &[u8]) {
    for byte in bytes {
        write!(b, "{byte:02x}").unwrap();
    }
}

// The regular AST dump indents every node. Use linear preorder for deep
// stress cases and move the children out so dropping the tree is iterative too.
fn deep(b: &mut String, x: Expr<'_>) {
    let mut stack = vec![x];
    while let Some(x) = stack.pop() {
        write!(b, "@{}", x.loc.start).unwrap();
        match x.data {
            E::ECall(e) => {
                write!(
                    b,
                    "c{}.{}.{}.{}.{}.{}",
                    e.kind as u8,
                    e.optional_chain as u8,
                    e.close_paren_loc.start,
                    e.can_be_unwrapped_if_unused,
                    e.is_multi_line,
                    e.args.len()
                )
                .unwrap();
                assert!(e.args.is_empty(), "the Go stress cases only follow the call target");
                stack.push(e.into_inner().target);
            }
            E::EDot(e) => {
                b.push('d');
                hex(b, e.name.as_bytes());
                write!(
                    b,
                    ".{}.{}.{}.{}.{}",
                    e.name_loc.start,
                    e.optional_chain as u8,
                    e.can_be_removed_if_unused,
                    e.call_can_be_unwrapped_if_unused,
                    e.is_symbol_instance
                )
                .unwrap();
                stack.push(e.into_inner().target);
            }
            E::EUnary(e) => {
                write!(
                    b,
                    "u{}.{}.{}",
                    e.op as u8,
                    e.was_originally_typeof_identifier,
                    e.was_originally_delete_of_identifier_or_property_access
                )
                .unwrap();
                stack.push(e.into_inner().value);
            }
            E::EBinary(e) => {
                write!(b, "b{}.{}", e.op as u8, e.is_parenthesized).unwrap();
                let e = e.into_inner();
                stack.push(e.right);
                stack.push(e.left);
            }
            E::EIdentifier(e) => write!(
                b,
                "i{}.{}.{}.{}.{}",
                e.r#ref.source_index,
                e.r#ref.inner_index,
                e.must_keep_due_to_with_stmt,
                e.can_be_removed_if_unused,
                e.call_can_be_unwrapped_if_unused
            )
            .unwrap(),
            _ => panic!("unexpected deep node"),
        }
    }
}

fn dump_state<'a>(mut p: Parser<'a>, x: Option<Expr<'a>>, out: ExprOut<'a>, mode: &str, b: &mut String) {
    write!(
        b,
        "|{},{},{},{},{}|{},{},{},{},{}|",
        out.this_arg_func.is_some(),
        out.this_arg_wrap_func.is_some(),
        out.child_contains_optional_chain,
        out.call_must_be_replaced_with_undefined,
        out.method_call_must_be_replaced_with_undefined,
        p.fn_only_data_visit.has_this_usage,
        p.message_about_this_is_undefined,
        p.is_control_flow_dead,
        p.fn_or_arrow_data_visit.is_outside_fn_or_arrow,
        p.fn_only_data_visit.silence_message_about_this_being_undefined
    )
    .unwrap();
    for count in p.ts_use_counts {
        write!(b, "t{count},").unwrap();
    }
    let mut part = p.current_part.take().unwrap();
    if let Some(x) = x {
        if mode == "deep" {
            deep(b, x);
        } else {
            let stmt = Stmt {
                data: S::SExpr(p.alloc.new_box(SExpr { value: x, ..Default::default() })),
                ..Default::default()
            };
            part.stmts.push(p.alloc, stmt);
        }
    }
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
        ts_enums: Default::default(),
        const_values: Default::default(),
        mangled_props: p.mangled_props,
        reserved_props: p.reserved_props,
        import_records: p.import_records,
        named_imports: Default::default(),
        named_exports: Default::default(),
        export_star_import_records: Default::default(),
        source_map_comment: Default::default(),
        export_keyword: Default::default(),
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
    b.push_str(&js_ast_text::dump(&tree));
}

fn visit_transcript(mode: &str, flags: u32, input: &[u8]) -> String {
    if mode == "script" {
        return contains_closing_script_tag(input).to_string();
    }
    let mut source = test_util::source_for_test_bytes(input);
    source.index = 37;
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let cfg = config_for_expr(flags);
    let opts = options_from_config(&cfg);
    let arena = arena::Arena::new();
    let mut b = String::new();
    let result = js_lexer::new_lexer(log.clone(), &source, opts.ts).and_then(|lexer| {
        let p = new_parser(arena.alloc(), log.clone(), &source, lexer, opts);
        visit_one(p, flags, mode, &mut b)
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
                hex(&mut b, &l.line_text);
                b.push(',');
                hex(&mut b, l.suggestion.as_bytes());
            }
        }
        b.push(';');
    }
    b
}

fn visit_one<'a>(mut p: Parser<'a>, flags: u32, mode: &str, b: &mut String) -> LexResult<()> {
    if p.lexer.token == js_lexer::THashbang {
        p.lexer.next()?;
    }
    let ctx = &mut p.fn_or_arrow_data_parse;
    ctx.r#await = AwaitOrYield::AllowExpr;
    ctx.is_top_level = flags & NOT_TOP == 0;
    ctx.allow_super_call = flags & SUPER != 0;
    ctx.allow_super_property = flags & SUPER != 0;
    ctx.is_this_disallowed = flags & NO_THIS != 0;
    if flags & AWAIT_IDENT != 0 {
        ctx.r#await = AwaitOrYield::AllowIdent;
    }
    if flags & YIELD != 0 {
        ctx.r#yield = AwaitOrYield::AllowExpr;
    }
    if flags & FORBID != 0 {
        ctx.r#await = AwaitOrYield::ForbidAll;
        ctx.r#yield = AwaitOrYield::ForbidAll;
    }
    if flags & DECORATOR != 0 {
        p.parse_experimental_decorator_nesting = 1;
    }
    p.allow_in = flags & NO_IN == 0;

    let mut x = if matches!(mode, "regex" | "define") { Expr::default() } else { p.parse_expr(LLowest)? };
    p.module_scope = p.current_scope;
    p.scopes_in_order.reverse();
    p.scopes_in_order.pop();
    p.fn_or_arrow_data_visit.is_outside_fn_or_arrow = true;
    p.fn_only_data_visit.is_this_nested = flags & NESTED != 0;
    p.suppress_warnings_about_weird_code = flags & QUIET != 0;
    p.should_fold_type_script_constant_expressions = flags & FOLD != 0;
    p.current_part = Some(Part::default());
    if flags & STRICT != 0 {
        p.scopes[p.current_scope].strict_mode = ExplicitStrictMode;
    }
    if flags & ESM != 0 {
        p.is_file_considered_esm = true;
        p.is_file_considered_to_have_esm_exports = true;
        p.esm_export_keyword.len = 1;
    }
    if flags & BUNDLE != 0 {
        p.options.mode = config::ModeBundle;
        p.exports_ref = p.new_symbol(ast::SymbolHoisted, b"exports");
    }
    if flags & DEFINE != 0 {
        p.options.defines = Some(visit_defines());
    }
    if flags & INJECT != 0 {
        let r = p.new_symbol(ast::SymbolInjected, b"injected.foo");
        p.injected_define_symbols = vec![r];
        p.injected_dot_names
            .insert("foo", vec![InjectedDotName { parts: vec!["injected", "foo"], injected_define_index: 0 }]);
        p.injected_symbol_sources.insert(
            r,
            InjectedSymbolSource { source: test_util::source_for_test_bytes(b"injected.foo"), ..Default::default() },
        );
    }
    let mut input = ExprIn::default();
    if flags & ASSIGN != 0 {
        input.assign_target = AssignTargetReplace;
    }
    let mut out = ExprOut::default();
    let text = &p.source.contents[..];
    match mode {
        "regex" => {
            let (pattern, options, unsupported) = p.is_unsupported_regular_expression(Loc::default(), text);
            hex(b, pattern);
            b.push('/');
            hex(b, options);
            write!(b, "/{unsupported}").unwrap();
        }
        "define" => {
            let mut d = config::DefineExpr::default();
            if !text.is_empty() {
                d.parts = std::str::from_utf8(text).unwrap().split('.').map(String::from).collect();
            }
            if text == b"$injected" {
                d.injected_define_index = ast::make_index32(0);
            }
            x = p.instantiate_define_expr(
                Loc::default(),
                &d,
                IdentifierOpts {
                    match_against_defines: true,
                    assign_target: input.assign_target,
                    ..Default::default()
                },
            );
        }
        "args" => {
            let E::EFunction(e) = &mut x.data else { panic!("expected a function") };
            let f = &mut e.r#fn;
            p.visit_args(
                &mut f.args,
                VisitArgsOpts {
                    body: &f.body.block.stmts,
                    has_rest_arg: f.has_rest_arg,
                    is_unique_formal_parameters: flags & ASSIGN != 0,
                    ..Default::default()
                },
            );
        }
        "target" => write!(b, "{}", p.is_valid_assignment_target(&x)).unwrap(),
        "case" => {
            x = p.visit_expr(x);
            write!(b, "{}", p.warn_about_equality_check("case", &x, Loc::default())).unwrap();
        }
        "typeof" => {
            let E::EBinary(e) = &x.data else { panic!("expected a binary comparison") };
            p.warn_about_typeof_and_string(&e.left, &e.right, TypeofStringOrder::OnlyCheckOriginalOrder);
        }
        "match" => {
            let parts: &[&str] = match flags {
                0 => &[],
                1 => &["x"],
                2 => &["a", "x"],
                3 => &["b", "a", "x"],
                _ => unreachable!(),
            };
            write!(b, "{}", p.is_dot_or_index_define_match(&x, parts)).unwrap();
        }
        "commonjs" | "try" => {
            p.require_ref = p.new_symbol(ast::SymbolUnbound, b"require");
            p.module_ref = p.new_symbol(ast::SymbolHoisted, b"module");
            for (name, r) in
                [(b"require".as_slice(), p.require_ref), (b"exports", p.exports_ref), (b"module", p.module_ref)]
            {
                p.scopes[p.module_scope].members.insert(name, ScopeMember { r#ref: r, loc: Loc { start: -1 } });
            }
            if mode == "try" {
                p.fn_or_arrow_data_visit.try_body_count = 1;
                p.fn_or_arrow_data_visit.try_catch_loc = Loc { start: 2 };
            }
            (x, out) = p.visit_expr_in_out(x, input);
        }
        "jsx-dev" => {
            p.options.jsx.development = true;
            (x, out) = p.visit_expr_in_out(x, input);
        }
        "arrow-test" => {
            let E::EArrow(mut e) = x.data else { unreachable!() };
            let S::SReturn(stmt) = &mut e.body.block.stmts[0].data else { unreachable!() };
            input.suspicious_logical_operator_inside_arrow = true;
            (x, out) = p.visit_expr_in_out(stmt.value_or_nil.take().unwrap(), input);
        }
        "bound" => {
            for (name, kind) in [
                (b"C".as_slice(), ast::SymbolConst),
                (b"I", ast::SymbolInjected),
                (b"K", ast::SymbolClassInComputedPropertyKey),
                (b"ENV", ast::SymbolOther),
            ] {
                let r = p.new_symbol(kind, name);
                p.scopes[p.module_scope].members.insert(name, ScopeMember { r#ref: r, loc: Loc::default() });
                if name == b"I" {
                    p.injected_symbol_sources.insert(
                        r,
                        InjectedSymbolSource { source: test_util::source_for_test_bytes(b"I"), ..Default::default() },
                    );
                }
            }
            (x, out) = p.visit_expr_in_out(x, input);
        }
        "rewrite" => x = visit_rewrite(&mut p, x, flags).0,
        "visit" | "deep" => (x, out) = p.visit_expr_in_out(x, input),
        _ => panic!("unknown mode {mode}"),
    }
    // Go leaves the expression nil for the regexp helper and the empty define.
    let x = if mode == "regex" || (mode == "define" && text.is_empty()) { None } else { Some(x) };
    dump_state(p, x, out, mode, b);
    Ok(())
}

fn visit_defines() -> Arc<config::ProcessedDefines<'static>> {
    use config::DefineConstant;
    static DEFINES: OnceLock<Arc<config::ProcessedDefines<'static>>> = OnceLock::new();
    DEFINES
        .get_or_init(|| {
            let entry = |key: &str, constant| config::DefineData {
                key_parts: key.split('.').map(String::from).collect(),
                define_expr: Some(Arc::new(config::DefineExpr { constant: Some(constant), ..Default::default() })),
                ..Default::default()
            };
            config::process_defines(&[
                entry("FLAG", DefineConstant::EBoolean(EBoolean { value: true })),
                entry("ENV.DEBUG", DefineConstant::EBoolean(EBoolean { value: false })),
                entry(
                    "this",
                    DefineConstant::EString(EString {
                        value: &[100, 101, 102, 105, 110, 101, 100], // "defined"
                        ..Default::default()
                    }),
                ),
                entry("import.meta.env", DefineConstant::ENumber(ENumber { value: 123.0 })),
                config::DefineData {
                    key_parts: vec!["DROP".into()],
                    flags: config::METHOD_CALLS_MUST_BE_REPLACED_WITH_UNDEFINED,
                    ..Default::default()
                },
            ])
        })
        .clone()
}

fn decode_input(mode: &str, input: &str) -> Vec<u8> {
    let bytes: Vec<_> =
        (0..input.len()).step_by(2).map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap()).collect();
    if mode != "deep" {
        return bytes;
    }
    let pattern = std::str::from_utf8(&bytes).unwrap();
    let fields: Vec<_> = pattern.split('|').collect();
    let &[depth, prefix, middle, suffix] = fields.as_slice() else { panic!("bad deep pattern {pattern}") };
    let depth = depth.parse().unwrap();
    (prefix.repeat(depth) + middle + &suffix.repeat(depth)).into_bytes()
}

#[test]
fn visit_expr_golden() {
    let table = include_str!("../tests/golden/visit_expr.tsv");
    let mut checked = 0;
    let mut seams = 0;
    let mut mismatches = 0;
    let want = std::env::var("ORACLE_TRANSCRIPT").ok().and_then(|s| s.parse::<usize>().ok());
    for (i, line) in table.lines().enumerate() {
        let row = i + 1;
        let fields: Vec<_> = line.split('\t').collect();
        let &[mode, flags, input, expected] = fields.as_slice() else { panic!("bad visit_expr.tsv row {row}") };
        if let Some(dependency) = expected.strip_prefix('!') {
            assert!(!dependency.is_empty(), "missing seam name on row {row}");
            seams += 1;
            continue;
        }
        checked += 1;
        let bytes = decode_input(mode, input);
        let quoted = || go_std::strconv::quote(&bytes[..bytes.len().min(160)]);
        let result = std::panic::catch_unwind(|| visit_transcript(mode, flags.parse().unwrap(), &bytes));
        let Ok(transcript) = result else {
            panic!("visitor panicked on visit_expr.tsv row {row}, {mode} flags={flags}, {}", quoted());
        };
        if want == Some(row) {
            eprintln!("{transcript}");
        }
        let hash =
            transcript.bytes().fold(0xcbf29ce484222325u64, |h, byte| (h ^ u64::from(byte)).wrapping_mul(0x100000001b3));
        if hash != u64::from_str_radix(expected, 16).unwrap() {
            mismatches += 1;
            if mismatches <= 30 {
                eprintln!(
                    "visit_expr.tsv row {row}, {mode} flags={flags}, {} got {hash:016x}, expected {expected}",
                    quoted()
                );
            }
            if mismatches == 1 {
                eprintln!("{}", transcript.chars().take(5000).collect::<String>());
            }
        }
    }
    assert_eq!((checked, seams), (19_686, 919), "visit transcripts and unported dependencies");
    assert_eq!(mismatches, 0, "out of {checked} visit transcripts, {seams} dependencies");
}

// Mirror the import and namespace state from visit_expr_rewrite_test.go.
const REWRITE_CALL: u32 = 1 << 27;
const REWRITE_DELETE: u32 = 1 << 28;
const REWRITE_TWICE: u32 = 1 << 29;

fn visit_rewrite<'a>(p: &mut Parser<'a>, mut x: Expr<'a>, flags: u32) -> (Expr<'a>, Option<TSNamespaceMemberData<'a>>) {
    let (target, name, name_loc, prefer_quoted_key) = match &mut x.data {
        E::EDot(e) => {
            let e = &mut **e;
            (&mut e.target, e.name.as_bytes(), e.name_loc, false)
        }
        E::EIndex(e) => {
            let e = &mut **e;
            let E::EString(s) = &e.index.data else { panic!("expected a string index") };
            (&mut e.target, p.alloc.slice(&helpers::utf16_to_string(s.value)), e.index.loc, !p.options.minify_syntax)
        }
        _ => panic!("expected property access"),
    };
    let mut ns = None;
    if let E::EIdentifier(id) = &mut target.data {
        let base = p.load_name_from_ref(id.r#ref);
        let kind = if matches!(base, b"module" | b"ts") { ast::SymbolOther } else { ast::SymbolImport };
        let r = p.new_symbol(kind, base);
        id.r#ref = r;
        match base {
            b"ns" | b"json" => {
                let mut record = ast::ImportRecord::default();
                if base == b"json" {
                    record.flags = ast::ASSERT_TYPE_JSON;
                    record.assert_or_with = Some(Arc::new(ast::ImportAssertOrWith {
                        entries: vec![ast::AssertOrWithEntry {
                            key: helpers::string_to_utf16(b"type"),
                            value: helpers::string_to_utf16(b"json"),
                            key_loc: Loc { start: 2 },
                            value_loc: Loc { start: 7 },
                            ..Default::default()
                        }],
                        ..Default::default()
                    }));
                }
                p.import_records = vec![record];
                p.import_items_for_namespace.insert(r, NamespaceImportItems::default());
            }
            b"module" => {
                p.module_ref = r;
                p.require_ref = p.new_symbol(ast::SymbolUnbound, b"require");
            }
            b"item" | b"dead" => {
                target.data =
                    E::EImportIdentifier(p.alloc.new_box(EImportIdentifier { r#ref: r, ..Default::default() }));
                p.is_control_flow_dead = base == b"dead";
            }
            b"ts" => {
                let number =
                    |value| TSNamespaceMemberData::TSNamespaceMemberEnumNumber(TSNamespaceMemberEnumNumber { value });
                let string = TSNamespaceMemberData::TSNamespaceMemberEnumString(TSNamespaceMemberEnumString {
                    value: &[97, 0xd800],
                });
                let plain = TSNamespaceMemberData::TSNamespaceMemberProperty(TSNamespaceMemberProperty);
                let sub = rewrite_namespace(p, &[(b"answer", number(42.0))]);
                ns = Some(rewrite_namespace(
                    p,
                    &[
                        (b"number", number(-1.5)),
                        (b"string", string),
                        (b"plain", plain),
                        (b"*/", number(3.0)),
                        (b"\xed\xa0\x80", number(4.0)),
                        (b"sub", sub),
                        (b"a-b", sub),
                    ],
                ));
            }
            _ => unreachable!(),
        }
        p.record_usage(r);
        if flags & REWRITE_TWICE != 0 {
            p.record_usage(r);
            p.maybe_rewrite_property_access(
                x.loc,
                AssignTargetNone,
                false,
                target,
                name,
                name_loc,
                false,
                false,
                prefer_quoted_key,
                &mut ns,
            );
        }
    } else {
        (*target, ns) = visit_rewrite(p, target.take(), flags & !(ASSIGN | REWRITE_DELETE | REWRITE_CALL));
    }

    let assign = if flags & ASSIGN != 0 { AssignTargetReplace } else { AssignTargetNone };
    let result = p.maybe_rewrite_property_access(
        x.loc,
        assign,
        flags & REWRITE_DELETE != 0,
        target,
        name,
        name_loc,
        flags & REWRITE_CALL != 0,
        false,
        prefer_quoted_key,
        &mut ns,
    );
    (result.unwrap_or(x), ns)
}

fn rewrite_namespace<'a>(
    p: &mut Parser<'a>,
    members: &[(&'a [u8], TSNamespaceMemberData<'a>)],
) -> TSNamespaceMemberData<'a> {
    let exported_members = p.scopes.new_ts_namespace_members();
    for &(name, data) in members {
        p.scopes[exported_members].insert(name, TSNamespaceMember { data, loc: Loc::default(), is_enum_value: false });
    }
    TSNamespaceMemberData::TSNamespaceMemberNamespace(TSNamespaceMemberNamespace { exported_members })
}
