//! Replay parser operations from tools/oracle/js_parser/scopes_test.go.
use super::*;
use std::fmt::Write;

fn scope_state(p: &Parser<'_>, b: &mut String) {
    let mut ids: HashMap<_, _> = [(NO_SCOPE, -1)].into_iter().collect();
    for (i, entry) in p.scopes_in_order.iter().enumerate() {
        ids.insert(entry.scope, i as i32);
    }
    write!(b, "|{}", ids[&p.current_scope]).unwrap();
    for entry in &p.scopes_in_order {
        let s = &p.scopes[entry.scope];
        write!(
            b,
            "/{}:{}:{}:{}:{}:{}:{}.{}",
            entry.loc.start,
            s.kind as u8,
            ids[&s.parent.unwrap_or(NO_SCOPE)],
            s.strict_mode as u8,
            s.use_strict_loc.start,
            s.contains_direct_eval,
            s.label.r#ref.source_index,
            s.label.r#ref.inner_index
        )
        .unwrap();
        for child in &s.children {
            write!(b, "c{}", ids[child]).unwrap();
        }
        let mut members: Vec<_> = s.members.iter().collect();
        members.sort_by_key(|(&name, _)| name);
        for (name, m) in members {
            let name = std::str::from_utf8(name).unwrap();
            write!(b, "m{name}={}.{}@{}", m.r#ref.source_index, m.r#ref.inner_index, m.loc.start).unwrap();
        }
        for m in &s.replaced {
            write!(b, "r{}.{}@{}", m.r#ref.source_index, m.r#ref.inner_index, m.loc.start).unwrap();
        }
        for r in &s.generated {
            write!(b, "g{}.{}", r.source_index, r.inner_index).unwrap();
        }
    }
    b.push('|');
    for (i, s) in p.symbols.iter().enumerate() {
        write!(
            b,
            "{}:{}:{}:{}:{}.{}",
            std::str::from_utf8(s.original_name).unwrap(),
            s.kind as u8,
            s.flags.0,
            s.use_count_estimate,
            s.link().source_index,
            s.link().inner_index
        )
        .unwrap();
        if let Some(r) =
            p.hoisted_ref_for_sloppy_mode_block_fn.get(&Ref { source_index: p.source.index, inner_index: i as u32 })
        {
            write!(b, "h{}.{}", r.source_index, r.inner_index).unwrap();
        }
        b.push(';');
    }
    b.push('|');
    for count in &p.ts_use_counts {
        write!(b, "{count},").unwrap();
    }
}

const SCOPES: &[js_ast::ScopeKind] = &[
    js_ast::ScopeBlock,
    js_ast::ScopeWith,
    js_ast::ScopeLabel,
    js_ast::ScopeClassName,
    js_ast::ScopeClassBody,
    js_ast::ScopeCatchBinding,
    js_ast::ScopeEntry,
    js_ast::ScopeFunctionArgs,
    js_ast::ScopeFunctionBody,
    js_ast::ScopeClassStaticInit,
];

const SYMBOLS: &[ast::SymbolKind] = &[
    ast::SymbolUnbound,
    ast::SymbolHoisted,
    ast::SymbolHoistedFunction,
    ast::SymbolCatchIdentifier,
    ast::SymbolGeneratorOrAsyncFunction,
    ast::SymbolArguments,
    ast::SymbolClass,
    ast::SymbolClassInComputedPropertyKey,
    ast::SymbolPrivateField,
    ast::SymbolPrivateMethod,
    ast::SymbolPrivateGet,
    ast::SymbolPrivateSet,
    ast::SymbolPrivateGetSetPair,
    ast::SymbolPrivateStaticField,
    ast::SymbolPrivateStaticMethod,
    ast::SymbolPrivateStaticGet,
    ast::SymbolPrivateStaticSet,
    ast::SymbolPrivateStaticGetSetPair,
    ast::SymbolLabel,
    ast::SymbolTSEnum,
    ast::SymbolTSNamespace,
    ast::SymbolImport,
    ast::SymbolConst,
    ast::SymbolInjected,
    ast::SymbolMangledProp,
    ast::SymbolGlobalCSS,
    ast::SymbolLocalCSS,
    ast::SymbolOther,
];

#[test]
fn scopes_golden() {
    check_golden("scopes", |options, source, log| {
        let (flags, script) = options.split_once(':').unwrap();
        let flags = flags.parse::<u8>().unwrap();
        let mut source = source.clone();
        source.index = 37;
        let mut cfg = config::Options { minify_syntax: flags & 2 != 0, ..Default::default() };
        cfg.ts.parse = flags & 1 != 0;
        if flags & 4 != 0 {
            cfg.mode = config::ModeBundle;
        }
        if flags & 8 != 0 {
            cfg.unsupported_js_features = compat::CONST_AND_LET;
        }
        if flags & 64 != 0 {
            cfg.ascii_only = true;
            cfg.unsupported_js_features |= compat::UNICODE_ESCAPES;
        }
        let arena = arena::Arena::new();
        let opts = options_from_config(&cfg);
        let lexer = js_lexer::new_lexer(log.clone(), &source, opts.ts).unwrap();
        let mut p = new_parser(arena.alloc(), log, &source, lexer, opts);
        p.will_wrap_module_in_try_catch_for_using = flags & 16 != 0;
        p.is_file_considered_esm = flags & 32 != 0;
        if p.is_file_considered_esm {
            p.esm_export_keyword = Range { loc: Loc { start: 25 }, len: 6 };
        }
        let mut b = String::new();
        let mut mark = 0;
        for (i, op) in script.split_whitespace().enumerate() {
            let n = || op[1..].parse::<usize>().unwrap();
            match op.as_bytes()[0] {
                b'T' => {
                    let prev = p.scopes_in_order.last().unwrap();
                    for delta in [-1, 0, 1] {
                        write!(b, "{},", prev.precedes(Loc { start: prev.loc.start + delta })).unwrap();
                    }
                }
                b'L' => {
                    for kind in [
                        js_ast::LocalVar,
                        js_ast::LocalLet,
                        js_ast::LocalConst,
                        js_ast::LocalUsing,
                        js_ast::LocalAwaitUsing,
                    ] {
                        write!(b, "{}", p.select_local_kind(kind) as u8).unwrap();
                    }
                }
                b'P' => {
                    let j = p.push_scope_for_parse_pass(SCOPES[n()], Loc { start: i as i32 });
                    write!(b, "+{j}").unwrap();
                }
                b'Q' => p.pop_scope(),
                b'E' => p.scopes[p.current_scope].contains_direct_eval = true,
                b'S' => {
                    p.scopes[p.current_scope].strict_mode = js_ast::ExplicitStrictMode;
                    p.scopes[p.current_scope].use_strict_loc = Loc { start: 12 };
                }
                b'M' => mark = p.scopes_in_order.len(),
                b'F' => p.pop_and_flatten_scope(mark),
                b'D' => p.pop_and_discard_scope(mark),
                b'U' => p.discard_scopes_up_to(mark),
                b'C' => scope_state(&p, &mut b),
                b'R' => {
                    let scope = p.scopes.new_scope(js_ast::Scope { kind: SCOPES[n()], ..Default::default() });
                    for &a in SYMBOLS {
                        for &c in SYMBOLS {
                            write!(b, "{}", p.can_merge_symbols(scope, a, c) as u8).unwrap();
                        }
                    }
                }
                b'A' | b'B' | b'Y' | b'Z' | b'V' | b'W' => {
                    let start = match op.as_bytes()[0] {
                        b'A' => 0,
                        b'B' => 2,
                        b'Y' => 4,
                        b'Z' => 6,
                        b'V' => 32,
                        _ => 37,
                    };
                    let size = if start >= 32 { 4 } else { 1 };
                    let name = &source.contents[start..start + size];
                    let r = p.declare_symbol(SYMBOLS[n()], Loc { start: start as i32 }, name);
                    write!(b, "d{}.{}", r.source_index, r.inner_index).unwrap();
                }
                b'H' => p.hoist_symbols(p.scopes_in_order[0].scope),
                b'I' => {
                    let ident = |i: u32| js_ast::Binding {
                        loc: Loc { start: i as i32 },
                        data: js_ast::B::BIdentifier(js_ast::BIdentifier {
                            r#ref: Ref { source_index: u32::MAX, inner_index: i },
                        }),
                    };
                    let obj = js_ast::Binding {
                        data: js_ast::B::BObject(p.alloc.new_box(js_ast::BObject {
                            properties: p.alloc.vec_from_std(vec![
                                js_ast::PropertyBinding { value: ident(4), ..Default::default() },
                                js_ast::PropertyBinding { value: ident(6), ..Default::default() },
                            ]),
                            ..Default::default()
                        })),
                        ..Default::default()
                    };
                    let mut binding = js_ast::Binding {
                        data: js_ast::B::BArray(p.alloc.new_box(js_ast::BArray {
                            items: p.alloc.vec_from_std(vec![
                                js_ast::ArrayBinding { binding: ident(0), ..Default::default() },
                                js_ast::ArrayBinding::default(),
                                js_ast::ArrayBinding { binding: obj, ..Default::default() },
                            ]),
                            ..Default::default()
                        })),
                        ..Default::default()
                    };
                    p.declare_binding(
                        ast::SymbolConst,
                        &mut binding,
                        &ParseStmtOpts {
                            is_type_script_declare: n() & 1 != 0,
                            is_namespace_scope: n() & 2 != 0,
                            is_export: n() & 4 != 0,
                            ..Default::default()
                        },
                    );
                    js_ast::for_each_identifier_binding(&binding, &mut |loc, id| {
                        write!(b, "i{}.{}@{}", id.r#ref.source_index, id.r#ref.inner_index, loc.start).unwrap()
                    });
                }
                b'O' => {
                    let mut members = Vec::new();
                    for i in [1, 0, u32::MAX, 2] {
                        for j in [1, 0, u32::MAX, 2] {
                            members.push(js_ast::ScopeMember {
                                r#ref: Ref { inner_index: i, source_index: j },
                                ..Default::default()
                            });
                        }
                    }
                    members.sort_by_key(scope_member_order);
                    for m in members {
                        write!(b, "o{}.{}", m.r#ref.source_index, m.r#ref.inner_index).unwrap();
                    }
                }
                b'N' => {
                    for (i, name) in [&b"x"[..], b"y", b"z", b"f"].into_iter().enumerate() {
                        let r = p.new_symbol(ast::SymbolOther, name);
                        p.symbols[r.inner_index as usize].flags = ast::SymbolFlags(i as u16);
                        p.symbols[r.inner_index as usize].use_count_estimate = i as u32 + 1;
                    }
                }
                b'J' => {
                    let symbol =
                        |i: usize| Ref { source_index: source.index, inner_index: (op.as_bytes()[i] - b'0') as u32 };
                    let r = p.merge_symbols(symbol(1), symbol(2));
                    write!(b, "j{}.{}", r.source_index, r.inner_index).unwrap();
                }
                _ => panic!("Unknown scope operation {op}"),
            }
        }
        scope_state(&p, &mut b);
        b
    });
}

#[test]
fn flatten_reuses_leaf_slot() {
    let arena = arena::Arena::new();
    let cfg = config::Options::default();
    let source = test_util::source_for_test("()");
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let lexer = js_lexer::new_lexer(log.clone(), &source, cfg.ts).unwrap();
    let mut p = new_parser(arena.alloc(), log, &source, lexer, options_from_config(&cfg));
    for start in 0..1024 {
        let index = p.push_scope_for_parse_pass(js_ast::ScopeFunctionArgs, Loc { start });
        p.pop_and_flatten_scope(index);
        assert_eq!(p.scopes.scopes.len(), 1);
    }
}
