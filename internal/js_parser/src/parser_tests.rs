use super::*;
use std::fmt::Write;

fn hex(bytes: &[u8]) -> String {
    let mut b = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(b, "{byte:02x}").unwrap();
    }
    b
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn locations(msgs: &[logger::Msg]) -> String {
    let mut b = String::new();
    for msg in msgs {
        write!(b, "{}/{}", msg.id.0, msg.kind as u8).unwrap();
        for data in std::iter::once(&msg.data).chain(&msg.notes) {
            if let Some(l) = &data.location {
                write!(
                    b,
                    ":{},{},{},{},{}",
                    l.line,
                    l.column,
                    l.length,
                    hex(&l.line_text),
                    hex(l.suggestion.as_bytes())
                )
                .unwrap();
            }
        }
        b.push(';');
    }
    b
}

pub(super) fn check_golden(want: &str, run: impl Fn(&str, &Source, Log) -> String) {
    let mut count = 0;
    for (i, line) in include_str!("../tests/golden/js_parser.tsv").lines().enumerate() {
        if !line.starts_with(want) {
            continue;
        }
        let fields: Vec<_> = line.split('\t').collect();
        let &[kind, options, namespace, path, input, expected, diagnostics, ranges] = fields.as_slice() else {
            panic!("bad row {}", i + 1)
        };
        if kind != want {
            continue;
        }
        count += 1;
        let mut source = test_util::source_for_test_bytes(&unhex(input));
        source.key_path.text = String::from_utf8(unhex(path)).unwrap();
        source.key_path.namespace = namespace.into();
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let result = run(options, &source, log.clone());
        let msgs = log.done();
        let context = || format!("line {}, {kind} {options} {}", i + 1, go_std::strconv::quote(&source.contents));
        assert_eq!(result, expected, "{}", context());
        let messages: String =
            msgs.iter().map(|m| m.string(&logger::OutputOptions::default(), logger::TerminalInfo::default())).collect();
        assert_eq!(messages.as_bytes(), unhex(diagnostics), "{}", context());
        assert_eq!(locations(&msgs), if ranges == "-" { "" } else { ranges }, "{}", context());
    }
    assert_ne!(count, 0, "missing {want} golden data");
}

#[test]
fn options_golden() {
    use config::{DefineConstant::*, Options as Cfg};
    let file = |name: &str, alias: &str, loc, copy| {
        let mut f = config::InjectedFile { define_name: name.into(), is_copy_loader: copy, ..Default::default() };
        if !alias.is_empty() {
            f.exports.push(config::InjectableExport { alias: alias.into(), loc: Loc { start: loc } });
        }
        Cfg { injected_files: vec![f], ..Default::default() }
    };
    let re = config::Regexp(Arc::new(|s| s.contains('x')));
    let mut items = vec![
        Cfg::default(),
        Cfg { original_target_env: "es5".into(), ..Default::default() },
        Cfg { unsupported_js_features: compat::CONST_AND_LET, ..Default::default() },
        Cfg { unsupported_js_feature_overrides: compat::CONST_AND_LET, ..Default::default() },
        Cfg { unsupported_js_feature_overrides_mask: compat::CONST_AND_LET, ..Default::default() },
        Cfg {
            module_type_data: js_ast::ModuleTypeData { r#type: js_ast::ModuleESM_MJS, ..Default::default() },
            ..Default::default()
        },
        Cfg { ts: config::TSOptions { parse: true, ..Default::default() }, ..Default::default() },
        Cfg { mode: config::ModeBundle, ..Default::default() },
        Cfg { platform: config::PlatformNode, ..Default::default() },
        Cfg { output_format: config::FormatIIFE, ..Default::default() },
        Cfg { log_path_style: logger::AbsPath, ..Default::default() },
        Cfg { code_path_style: logger::AbsPath, ..Default::default() },
        Cfg { ascii_only: true, ..Default::default() },
        Cfg { keep_names: true, ..Default::default() },
        Cfg { minify_syntax: true, ..Default::default() },
        Cfg { minify_identifiers: true, ..Default::default() },
        Cfg { minify_whitespace: true, ..Default::default() },
        Cfg { omit_runtime_for_tests: true, ..Default::default() },
        Cfg { omit_jsx_runtime_for_tests: true, ..Default::default() },
        Cfg { ignore_dce_annotations: true, ..Default::default() },
        Cfg { tree_shaking: true, ..Default::default() },
        Cfg { drop_debugger: true, ..Default::default() },
        Cfg { mangle_quoted: true, ..Default::default() },
        Cfg { jsx: config::JSXOptions { parse: true, ..Default::default() }, ..Default::default() },
        Cfg {
            jsx: config::JSXOptions {
                development: true,
                import_source: "x".into(),
                preserve: true,
                automatic_runtime: true,
                side_effects: true,
                ..Default::default()
            },
            ..Default::default()
        },
        Cfg { ts_always_strict: Some(Arc::default()), ..Default::default() },
        Cfg {
            ts_always_strict: Some(Arc::new(config::TSAlwaysStrict { value: true, ..Default::default() })),
            ..Default::default()
        },
        Cfg {
            ts_always_strict: Some(Arc::new(config::TSAlwaysStrict { name: "a".into(), ..Default::default() })),
            ..Default::default()
        },
        Cfg {
            ts_always_strict: Some(Arc::new(config::TSAlwaysStrict { name: "a".into(), ..Default::default() })),
            ..Default::default()
        },
        Cfg {
            ts_always_strict: Some(Arc::new(config::TSAlwaysStrict {
                source: test_util::source_for_test("abc"),
                ..Default::default()
            })),
            ..Default::default()
        },
        Cfg { mangle_props: Some(re.clone()), ..Default::default() },
        Cfg { reserve_props: Some(re), ..Default::default() },
        Cfg { mangle_props: Some(config::Regexp(Arc::new(|s| s.contains('y')))), ..Default::default() },
        Cfg { reserve_props: Some(config::Regexp(Arc::new(|s| s.contains('y')))), ..Default::default() },
        Cfg { drop_labels: vec!["x".into()], ..Default::default() },
        Cfg { drop_labels: vec!["x".into(), "y".into()], ..Default::default() },
        Cfg { drop_labels: vec!["y".into(), "x".into()], ..Default::default() },
        file("a", "", 0, false),
        file("a", "x", 0, false),
        file("b", "x", 0, false),
        file("a", "x", 1, false),
        file("a", "y", 0, false),
        file("a", "x", 0, true),
        Cfg {
            injected_files: vec![config::InjectedFile {
                source: test_util::source_for_test("x"),
                ..Default::default()
            }],
            ..Default::default()
        },
    ];
    for c in [
        ENull(js_ast::ENull),
        EUndefined(js_ast::EUndefined),
        EBoolean(js_ast::EBoolean { value: false }),
        EBoolean(js_ast::EBoolean { value: true }),
        ENumber(js_ast::ENumber { value: 0.0 }),
        ENumber(js_ast::ENumber { value: -0.0 }),
        ENumber(js_ast::ENumber { value: f64::NAN }),
        EString(js_ast::EString { value: &[0xd800], ..Default::default() }),
        EString(js_ast::EString { value: &[0xd801], ..Default::default() }),
        EBigInt(js_ast::EBigInt { value: "0x1" }),
        EBigInt(js_ast::EBigInt { value: "1" }),
    ] {
        let mut cfg = Cfg::default();
        cfg.jsx.fragment.constant = Some(c);
        items.push(cfg);
    }
    for s in ["a", "b", "a"] {
        let mut cfg = Cfg::default();
        cfg.jsx.factory.parts = vec!["UI".into(), s.into()];
        items.push(cfg);
    }
    let all: Vec<_> = std::iter::once(options_for_yarn_pnp()).chain(items.iter().map(options_from_config)).collect();
    check_golden("options", |i, _, _| {
        let a = &all[i.parse::<usize>().unwrap()];
        all.iter().map(|b| if a.equal(b) { '1' } else { '0' }).collect()
    });
}

#[test]
fn init_golden() {
    check_golden("init", |options, source, log| {
        let flags = options.parse::<u8>().unwrap();
        let cfg = config::Options {
            minify_whitespace: flags & 2 != 0,
            mangle_props: (flags & 4 != 0).then(|| config::Regexp(Arc::new(|s| s.contains('x')))),
            reserve_props: (flags & 8 != 0).then(|| config::Regexp(Arc::new(|s| s.contains('y')))),
            drop_labels: if flags & 16 != 0 { vec!["a".into(), "b".into(), "a".into()] } else { vec![] },
            ..Default::default()
        };
        let arena = arena::Arena::new();
        let lexer = js_lexer::new_lexer(log.clone(), source, cfg.ts).unwrap();
        let mut p = new_parser(arena.alloc(), log, source, lexer, options_from_config(&cfg));
        let mut b = format!(
            "{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}",
            p.allow_in,
            p.expr_comments.is_some(),
            p.should_add_key_comment,
            p.suppress_warnings_about_weird_code,
            p.options.defines.is_some(),
            p.drop_labels_map.len(),
            p.first_jsx_element_loc.start,
            p.after_arrow_body_loc.start,
            p.scopes_in_order.len(),
            p.scopes_in_order[0].loc.start,
            p.scopes[p.current_scope].kind as u8
        );
        for r in [
            p.promise_ref,
            p.reg_exp_ref,
            p.big_int_ref,
            p.import_meta_ref,
            p.super_ctor_ref,
            p.weak_map_ref,
            p.weak_set_ref,
        ] {
            write!(b, "/{:x}.{:x}", r.source_index, r.inner_index).unwrap();
        }
        while p.lexer.token != js_lexer::TEndOfFile {
            let name = std::mem::take(&mut p.lexer.identifier);
            let r = p.store_name_in_ref(&name);
            p.lexer.next().unwrap();
            let loaded = p.load_name_from_ref(r);
            if name.start.is_valid() {
                assert!(source.contents.as_ptr_range().contains(&loaded.as_ptr()));
            }
            write!(b, "/{:x}.{:x}={}", r.source_index, r.inner_index, hex(loaded.as_bytes())).unwrap();
        }
        b
    });
}

#[test]
fn esm_golden() {
    check_golden("esm", |options, source, log| {
        let (kind, n) = options.split_once(',').unwrap();
        let n = n.parse::<i32>().unwrap();
        let arena = arena::Arena::new();
        let lexer = js_lexer::new_lexer(log.clone(), source, Default::default()).unwrap();
        let opts = Options {
            structural: OptionsThatSupportStructuralEquality {
                module_type_data: js_ast::ModuleTypeData {
                    r#type: match kind {
                        "0" => js_ast::ModuleUnknown,
                        "4" => js_ast::ModuleESM_MJS,
                        "5" => js_ast::ModuleESM_MTS,
                        "6" => js_ast::ModuleESM_PackageJSON,
                        _ => panic!("module type {kind}"),
                    },
                    source: Some(Arc::new(source.clone())),
                    range: Range { len: 1, ..Default::default() },
                },
                ..Default::default()
            },
            ..Default::default()
        };
        let mut p = new_parser(arena.alloc(), log, source, lexer, opts);
        let range = |start, len| Range { loc: Loc { start }, len };
        p.esm_export_keyword = range(0, n % 3 - 1);
        p.esm_import_meta = range(7, n / 3 % 3 - 1);
        p.top_level_await_keyword = range(19, n / 9 % 3 - 1);
        p.esm_import_statement_keyword = range(25, n / 27 % 3 - 1);
        let (why, notes) = p.why_es_module();
        p.log.add_error_with_notes(Some(&mut p.tracker), Range::default(), "test", notes);
        (why as u8).to_string()
    });
}
