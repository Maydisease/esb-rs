//! Replay the Go parse pass before any visit-time transformations.
use super::js_parser_expr::{ExprFlag, PropertyOpts};
use super::*;
use js_ast::{Part, Stmt, AST, B, L, L::*, S};
use std::fmt::Write as _;

const LEVELS: &[L] = &[
    LLowest,
    LComma,
    LSpread,
    LYield,
    LAssign,
    LConditional,
    LNullishCoalescing,
    LLogicalOr,
    LLogicalAnd,
    LBitwiseOr,
    LBitwiseXor,
    LBitwiseAnd,
    LEquals,
    LCompare,
    LShift,
    LAdd,
    LMultiply,
    LExponentiation,
    LPrefix,
    LPostfix,
    LNew,
    LCall,
    LMember,
];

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
        c.mangle_props = Some(config::Regexp(Arc::new(|s| s.ends_with('_'))));
        c.reserve_props = Some(config::Regexp(Arc::new(|s| s.starts_with("keep"))));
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

// See exprDeep in the oracle. Moving both children onto the stack also avoids
// recursively dropping the heap version of the tree.
fn deep(b: &mut String, x: Expr<'_>) {
    let mut stack = vec![x];
    while let Some(x) = stack.pop() {
        write!(b, "@{}", x.loc.start).unwrap();
        match x.data {
            E::EAwait(e) => {
                b.push('a');
                stack.push(e.into_inner().value);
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

fn parse_one<'a>(
    p: &mut Parser<'a>,
    level: L,
    mode: &str,
    errors: &mut DeferredErrors,
    b: &mut String,
) -> LexResult<Option<Stmt<'a>>> {
    let a = p.alloc;
    let x = match mode {
        "e" | "corpus" | "deep" => p.parse_expr(level)?,
        "after-arrow" => {
            p.after_arrow_body_loc = Loc { start: 1 };
            p.parse_expr(level)?
        }
        "after-as" => {
            p.forbid_suffix_after_as_loc = Loc { start: 1 };
            p.parse_expr(level)?
        }
        "b" => p.parse_expr_or_bindings(level, errors)?,
        "prop" | "field" | "static" => {
            let opts = PropertyOpts { is_class: mode != "prop", is_static: mode == "static", ..Default::default() };
            let Some(prop) = p.parse_property(p.lexer.loc(), js_ast::PropertyField, opts, Some(errors))? else {
                b.push_str("skipped");
                return Ok(None);
            };
            Expr {
                data: E::EObject(
                    a.new_box(js_ast::EObject { properties: a.vec_from_std(vec![prop]), ..Default::default() }),
                ),
                ..Default::default()
            }
        }
        "let" | "for" | "forawait" => {
            let (x, stmt) = p.parse_expr_or_let_or_using_stmt(ParseStmtOpts {
                lexical_decl: LexicalDecl::AllowAll,
                is_for_loop_init: mode != "let",
                is_for_await_loop_init: mode == "forawait",
                ..Default::default()
            })?;
            if let Some(stmt) = stmt {
                return Ok(Some(stmt));
            }
            x.unwrap()
        }
        "visit" => {
            let target = Expr { data: E::EThis(js_ast::EThis), ..Default::default() };
            let name = std::str::from_utf8(&p.source.contents).unwrap();
            Expr { data: p.dot_or_mangled_prop_visit(target, name, p.lexer.loc()), ..Default::default() }
        }
        "binding" => {
            let property = p.parse_property_binding()?;
            let binding = js_ast::Binding {
                data: B::BObject(
                    a.new_box(js_ast::BObject { properties: a.vec_from_std(vec![property]), ..Default::default() }),
                ),
                ..Default::default()
            };
            let decls = a.vec_from_std(vec![js_ast::Decl { binding, value_or_nil: None }]);
            return Ok(Some(Stmt {
                data: S::SLocal(a.new_box(js_ast::SLocal { decls, ..Default::default() })),
                ..Default::default()
            }));
        }
        _ => p.parse_expr_with_flags(level, ExprFlag(mode.parse().unwrap()))?,
    };
    if mode == "deep" {
        deep(b, x);
        Ok(None)
    } else {
        Ok(Some(Stmt {
            data: S::SExpr(a.new_box(js_ast::SExpr { value: x, ..Default::default() })),
            ..Default::default()
        }))
    }
}

fn dump_state<'a>(p: Parser<'a>, errors: DeferredErrors, stmt: Option<Stmt<'a>>, b: &mut String) {
    let mut part = Part::default();
    if let Some(stmt) = stmt {
        part.stmts.push(p.alloc, stmt);
    }
    write!(
        b,
        "|{}@{}+{}|{}|{},{},{},{}|",
        p.lexer.token as u8,
        p.lexer.loc().start,
        p.lexer.range().len,
        p.allow_in,
        p.latest_arrow_arg_loc.start,
        p.forbid_suffix_after_as_loc.start,
        p.first_jsx_element_loc.start,
        p.after_arrow_body_loc.start
    )
    .unwrap();
    for r in [
        p.esm_import_meta,
        errors.invalid_expr_default_value,
        errors.invalid_expr_after_question,
        errors.array_spread_feature,
    ]
    .into_iter()
    .chain(errors.invalid_parens)
    {
        write!(b, "{}+{},", r.loc.start, r.len).unwrap();
    }
    write!(
        b,
        "lex{},{},{},jsx{}",
        p.lexer.prev_token_was_await_keyword,
        p.lexer.await_keyword_loc.start,
        p.lexer.fn_or_arrow_start_loc.start,
        p.options.jsx.parse
    )
    .unwrap();
    for (i, links) in [&p.private_getters, &p.private_setters].into_iter().enumerate() {
        let mut entries = links
            .iter()
            .map(|(k, v)| format!("m{i}.{}.{}.{}.{}", k.source_index, k.inner_index, v.source_index, v.inner_index))
            .collect::<Vec<_>>();
        entries.sort();
        for entry in entries {
            b.push_str(&entry);
        }
    }
    for s in &p.scopes_in_order {
        part.scopes.push(s.scope);
        write!(b, "s{}.{}", s.loc.start, s.scope == p.current_scope).unwrap();
    }
    for name in p.allocated_names {
        b.push('n');
        hex(b, name);
        b.push(',');
    }
    for count in p.ts_use_counts {
        write!(b, "t{count},").unwrap();
    }
    let mut octals: Vec<_> = p.legacy_octal_literals.values().collect();
    octals.sort_by_key(|r| r.loc.start);
    for r in octals {
        write!(b, "o{}+{}", r.loc.start, r.len).unwrap();
    }
    let mut names: Vec<_> = p.lower_all_of_these_private_names.keys().collect();
    names.sort_unstable();
    for name in names {
        b.push('p');
        hex(b, name);
        b.push(',');
    }
    let tree = AST {
        module_type_data: Default::default(),
        parts: vec![part],
        symbols: p.symbols,
        expr_comments: p.expr_comments.unwrap_or_default(),
        scopes: p.scopes,
        module_scope: p.scopes_in_order[0].scope,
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
    b.push('\n');
    b.push_str(&js_ast_text::dump(&tree));
}

#[doc(hidden)]
pub fn parse_expr_for_test(input: &[u8], flags: u32, level: L, mode: &str) -> String {
    let mut source = test_util::source_for_test_bytes(input);
    source.index = 37;
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let cfg = config_for_expr(flags);
    let opts = options_from_config(&cfg);
    let arena = arena::Arena::new();
    let mut b = String::new();
    let lexer = js_lexer::new_lexer(log.clone(), &source, opts.ts).and_then(|mut lexer| {
        if lexer.token == js_lexer::THashbang {
            lexer.next()?;
        }
        Ok(lexer)
    });
    if let Ok(lexer) = lexer {
        let mut p = new_parser(arena.alloc(), log.clone(), &source, lexer, opts);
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
        let mut errors = DeferredErrors::default();
        let stmt = parse_one(&mut p, level, mode, &mut errors, &mut b).unwrap_or_else(|_| {
            b.push_str("error");
            None
        });
        dump_state(p, errors, stmt, &mut b);
    } else {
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

fn replay(deep: bool) {
    let mut count = 0;
    let mut mismatches = 0;
    for (i, line) in include_str!("../tests/golden/expr.tsv").lines().enumerate() {
        let fields: Vec<_> = line.split('\t').collect();
        let &[mode, flags, level, input, expected] = fields.as_slice() else { panic!("bad row {}", i + 1) };
        if (mode == "deep") != deep || expected.starts_with("seam:") {
            continue;
        }
        count += 1;
        let bytes: Vec<_> =
            (0..input.len()).step_by(2).map(|i| u8::from_str_radix(&input[i..i + 2], 16).unwrap()).collect();
        let bytes = if deep {
            let pattern = std::str::from_utf8(&bytes).unwrap();
            let fields: Vec<_> = pattern.split('|').collect();
            let &[depth, prefix, middle, suffix] = fields.as_slice() else { panic!("bad deep pattern {pattern}") };
            let depth = depth.parse().unwrap();
            (prefix.repeat(depth) + middle + &suffix.repeat(depth)).into_bytes()
        } else {
            bytes
        };
        let transcript =
            parse_expr_for_test(&bytes, flags.parse().unwrap(), LEVELS[level.parse::<usize>().unwrap()], mode);
        let hash =
            transcript.bytes().fold(0xcbf29ce484222325u64, |h, byte| (h ^ u64::from(byte)).wrapping_mul(0x100000001b3));
        if hash != u64::from_str_radix(expected, 16).unwrap() {
            mismatches += 1;
            if mismatches <= 30 {
                eprintln!(
                    "expr.tsv line {} {mode} flags={flags} level={level} {}: got {hash:016x}, expected {expected}",
                    i + 1,
                    go_std::strconv::quote(&bytes[..bytes.len().min(160)])
                );
            }
            if mismatches == 1 {
                eprintln!("{}", transcript.chars().take(5000).collect::<String>());
            }
        }
    }
    assert!(count > 0);
    assert_eq!(mismatches, 0, "out of {count} expression transcripts");
}

#[test]
fn expressions_golden() {
    replay(false);
}

#[test]
fn deep_expressions_golden() {
    replay(true);
}
