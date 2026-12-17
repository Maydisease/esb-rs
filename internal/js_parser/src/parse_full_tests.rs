//! Replay full Go Parse, LazyExportAST and GlobResolveAST results.
//! See tools/oracle/js_parser/parse_full_test.go for regeneration.
use super::*;
use js_ast::{EBoolean, ENumber, EObject, EString};
use std::fmt::Write as _;
use std::sync::{LazyLock, OnceLock};

fn config_for_full<'a>(flags: &str) -> config::Options<'a> {
    let mut c = config::Options::default();
    for option in flags.bytes() {
        match option {
            b't' => c.ts.parse = true,
            b'e' => c.ts.config.experimental_decorators = config::True,
            b'a' => c.ts.config.use_define_for_class_fields = config::False,
            b'v' => c.ts.config.preserve_value_imports = config::True,
            b'b' => c.ts.config.verbatim_module_syntax = config::True,
            b'n' => c.ts.no_ambiguous_less_than = true,
            b'j' => c.jsx.parse = true,
            b'k' => c.jsx.preserve = true,
            b'r' => c.jsx.automatic_runtime = true,
            b'd' => c.jsx.development = true,
            b's' => c.jsx.side_effects = true,
            b'p' => c.jsx.import_source = "preact".into(),
            b'l' => c.jsx.import_source = "my-jsx-lib".into(),
            b'o' => c.omit_jsx_runtime_for_tests = true,
            b'D' => c.ignore_dce_annotations = true,
            b'm' => c.minify_syntax = true,
            b'w' => c.minify_whitespace = true,
            b'u' => c.ascii_only = true,
            b'q' => {
                static MANGLE: LazyLock<config::Regexp> = LazyLock::new(|| config::Regexp::compile("_$").unwrap());
                static RESERVE: LazyLock<config::Regexp> = LazyLock::new(|| config::Regexp::compile("^keep").unwrap());
                c.mangle_props = Some(MANGLE.clone());
                c.reserve_props = Some(RESERVE.clone());
                c.mangle_quoted = true;
            }
            b'x' => {
                c.unsupported_js_features = compat::JSFeature(u64::MAX);
                c.original_target_env = "es5".into();
            }
            b'i' => c.output_format = config::FormatIIFE,
            b'c' => c.output_format = config::FormatCommonJS,
            b'f' => c.output_format = config::FormatESModule,
            b'B' => c.mode = config::ModeBundle,
            b'S' => {
                c.ts_always_strict = Some(Arc::new(config::TSAlwaysStrict {
                    value: true,
                    name: "alwaysStrict".into(),
                    ..Default::default()
                }))
            }
            b'T' => c.tree_shaking = true,
            b'I' => c.minify_identifiers = true,
            b'P' => c.ts.config.imports_not_used_as_values = config::TSImportsNotUsedAsValues_Preserve,
            b'E' => c.ts.config.imports_not_used_as_values = config::TSImportsNotUsedAsValues_Error,
            b'A' => c.unsupported_js_features = compat::ARROW | compat::LOGICAL_ASSIGNMENT,
            b'F' => c.defines = Some(full_defines()),
            b'Y' | b'N' => {}
            b'C' => c.module_type_data.r#type = js_ast::ModuleCommonJS_CJS,
            b'M' => c.module_type_data.r#type = js_ast::ModuleESM_MJS,
            b'L' => c.mode = config::ModeConvertFormat,
            b'J' => {
                let mut source = test_util::source_for_test("foo bar");
                source.index = 55;
                source.key_path.text = b"inject.js".to_vec();
                let export = |alias: &str, start| config::InjectableExport { alias: alias.into(), loc: Loc { start } };
                c.injected_files = vec![
                    config::InjectedFile {
                        source: source.clone(),
                        define_name: "defined".into(),
                        ..Default::default()
                    },
                    config::InjectedFile {
                        source: source.clone(),
                        exports: vec![export("foo", 0), export("bar.baz", 4), export("bad-name", 0), export("x.", 0)],
                        ..Default::default()
                    },
                    config::InjectedFile {
                        source,
                        exports: vec![export("other", 0)],
                        is_copy_loader: true,
                        ..Default::default()
                    },
                ]
            }
            _ => panic!("unknown option in {flags}"),
        }
    }
    c
}

fn full_defines() -> Arc<config::ProcessedDefines<'static>> {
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

fn hex(out: &mut String, value: &[u8]) {
    for b in value {
        write!(out, "{b:02x}").unwrap();
    }
}

fn transcript(op: &str, flags: &str, input: &[u8]) -> String {
    let mut source = test_util::source_for_test_bytes(input);
    source.index = 37;
    if flags.contains('N') {
        source.key_path.text = b"node_modules/pkg/test.js".to_vec();
    }
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let cfg = config_for_full(flags);
    let options = if flags == "Y" { options_for_yarn_pnp() } else { options_from_config(&cfg) };
    let (tree, ok) = match op {
        "runtime" => {
            source = runtime::source(Default::default());
            let (tree, ok) = parse(alloc, log.clone(), &source, options);
            assert!(ok && !log.has_errors(), "runtime failed to parse");
            (tree, ok)
        }
        "parse" | "upstream" => parse(alloc, log.clone(), &source, options),
        "glob" => {
            let records = (0..input.len())
                .map(|i| ast::ImportRecord {
                    kind: ast::ImportDynamic,
                    path: logger::Path { text: format!("./x{i}.js").into_bytes(), ..Default::default() },
                    ..Default::default()
                })
                .collect();
            let object = alloc.new_box(EObject { is_single_line: input.len() == 1, ..Default::default() });
            (glob_resolve_ast(alloc, log.clone(), &source, records, object, "glob_test"), true)
        }
        _ => {
            let helper = match op {
                "lazy" => None,
                "runtime-helper" => Some(HelperCall { runtime: "__toBinary", ..Default::default() }),
                "global" => Some(HelperCall { global: vec!["atob"], ..Default::default() }),
                "dot" => Some(HelperCall { global: vec!["Uint8Array", "from", "call"], ..Default::default() }),
                _ => panic!("bad operation {op}"),
            };
            let expr = Expr {
                loc: Loc { start: input.len() as i32 },
                data: E::ENumber(ENumber { value: input.len() as f64 }),
            };
            (lazy_export_ast(alloc, log.clone(), &source, options, expr, helper.as_ref()), true)
        }
    };
    let mut b = format!("{ok}\n{}", js_ast_text::dump(&tree));
    for msg in log.done() {
        write!(b, "{}/{}/", msg.id.0, msg.kind as u8).unwrap();
        hex(&mut b, msg.plugin_name.as_bytes());
        write!(b, ":{}", msg.string(&logger::OutputOptions::default(), logger::TerminalInfo::default())).unwrap();
        for data in std::iter::once(&msg.data).chain(&msg.notes) {
            write!(b, "|{},{},", data.disable_maximum_width, data.user_detail.is_some()).unwrap();
            hex(&mut b, data.text.as_bytes());
            if let Some(l) = &data.location {
                write!(b, ":{},{},{}", l.line, l.column, l.length).unwrap();
                for bytes in [
                    l.file.abs.as_bytes(),
                    l.file.rel.as_bytes(),
                    l.namespace.as_bytes(),
                    &l.line_text,
                    l.suggestion.as_bytes(),
                ] {
                    b.push(',');
                    hex(&mut b, bytes);
                }
            }
        }
        b.push(';');
    }
    b
}

#[test]
fn parse_full_golden() {
    std::thread::Builder::new().stack_size(32 << 20).spawn(replay).unwrap().join().unwrap();
}

fn checksum(result: &str) -> u64 {
    result.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))
}

fn replay() {
    let mut bad = 0;
    let mut count = 0;
    let mut diff = std::env::var_os("PARSE_FULL_DIFF").map(|p| std::fs::File::create(p).unwrap());
    for (i, line) in include_str!("../tests/golden/parse_full.tsv").lines().enumerate() {
        let mut fields = line.split('\t');
        let op = fields.next().unwrap();
        let flags = fields.next().unwrap();
        let src = fields.next().unwrap();
        let expected = fields.next().unwrap();
        let mut full = fields.next();
        assert!(fields.next().is_none());
        let src: Vec<_> = (0..src.len()).step_by(2).map(|i| u8::from_str_radix(&src[i..i + 2], 16).unwrap()).collect();
        if op == "runtime" {
            // Note: The first pass runs in the isolated worktree. Run the full
            // runtime transcript with PARSE_FULL_RUNTIME=1 in the combined
            // build, where lowerFunction is available for arrow functions.
            let reference = runtime::source(Default::default());
            let mut source = test_util::source_for_test_bytes(&reference.contents);
            source.index = 37;
            let arena = arena::Arena::new();
            let log = logger::new_defer_log(logger::DeferLogAll, None);
            let (mut result, tree) = parse_pass_for_test(arena.alloc(), log.clone(), &source, Options::default());
            assert!(log.done().is_empty());
            result.push_str(&js_ast_text::dump(&tree.unwrap()));
            assert_eq!(checksum(&result), u64::from_str_radix(full.take().unwrap(), 16).unwrap());
            if std::env::var_os("PARSE_FULL_RUNTIME").is_none() {
                continue;
            }
        }
        count += 1;
        let result = transcript(op, flags, &src);
        let hash = checksum(&result);
        if hash != u64::from_str_radix(expected, 16).unwrap()
            || full.is_some_and(|s| s != go_std::strconv::quote(result.as_bytes()))
        {
            bad += 1;
            eprintln!("mismatch {} {op} {flags} {}", i + 1, go_std::strconv::quote(&src));
            if let Some(f) = &mut diff {
                use std::io::Write;
                let mut s = String::new();
                hex(&mut s, result.as_bytes());
                writeln!(f, "{}\t{s}", i + 1).unwrap();
            }
        }
    }
    assert!(count > 5000);
    assert_eq!(bad, 0, "out of {count} cases");
}
