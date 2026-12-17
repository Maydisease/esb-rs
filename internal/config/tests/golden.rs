//! Replay the pinned Go package's output. Regenerate with tools/run_oracle.sh config.
use esbuild_config::*;

const GOLDEN: &str = include_str!("golden/config.tsv");

fn rows(tag: &str) -> impl Iterator<Item = Vec<&'static str>> + '_ {
    let prefix = format!("{tag}\t");
    assert!(GOLDEN.lines().any(|s| s.starts_with(&prefix)), "missing cases for {tag}");
    GOLDEN.lines().filter_map(move |line| line.strip_prefix(&prefix).map(|s| s.split('\t').collect()))
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn text(s: &str) -> String {
    String::from_utf8(unhex(s)).unwrap()
}

fn index(s: &str) -> usize {
    s.parse().unwrap()
}

fn ts(s: &str) -> TSConfig {
    let b = [Unspecified, True, False];
    let imports = [
        TSImportsNotUsedAsValues_None,
        TSImportsNotUsedAsValues_Remove,
        TSImportsNotUsedAsValues_Preserve,
        TSImportsNotUsedAsValues_Error,
    ];
    let targets = [TSTargetUnspecified, TSTargetBelowES2022, TSTargetAtOrAboveES2022];
    let d = |i: usize| (s.as_bytes()[i] - b'0') as usize;
    TSConfig {
        experimental_decorators: b[d(0)],
        imports_not_used_as_values: imports[d(1)],
        preserve_value_imports: b[d(2)],
        target: targets[d(3)],
        use_define_for_class_fields: b[d(4)],
        verbatim_module_syntax: b[d(5)],
    }
}

fn parts(s: &str) -> Vec<String> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split('.').map(String::from).collect()
    }
}

fn jsx(s: &str) -> TSConfigJSX {
    let v: Vec<_> = s.split(',').collect();
    let modes = [TSJSXNone, TSJSXPreserve, TSJSXReactNative, TSJSXReact, TSJSXReactJSX, TSJSXReactJSXDev];
    TSConfigJSX {
        jsx: modes[index(v[0])],
        jsx_factory: (v[1] != "-").then(|| parts(v[1])),
        jsx_fragment_factory: (v[2] != "-").then(|| parts(v[2])),
        jsx_import_source: (v[3] != "-").then(|| v[3].into()),
    }
}

#[test]
fn ts_settings() {
    for f in rows("ts") {
        let mut cfg = ts(f[0]);
        cfg.apply_extended_config(ts(f[1]));
        assert_eq!(cfg, ts(f[2]), "{f:?}");
        assert_eq!(cfg.unused_import_flags().0 as usize, index(f[3]), "{f:?}");
    }
}

#[test]
fn jsx_settings() {
    for f in rows("jsx") {
        let mut cfg = jsx(f[0]);
        cfg.apply_extended_config(&jsx(f[1]));
        assert_eq!(cfg, jsx(f[3]), "{f:?}");
        let bits = index(f[2]);
        let mut opts = JSXOptions {
            factory: DefineExpr { parts: parts("old.f"), ..Default::default() },
            fragment: DefineExpr { parts: parts("old.g"), ..Default::default() },
            import_source: "old".into(),
            parse: bits & 1 != 0,
            preserve: bits & 2 != 0,
            automatic_runtime: bits & 4 != 0,
            development: bits & 8 != 0,
            side_effects: bits & 16 != 0,
        };
        if bits & 32 != 0 {
            opts.factory = DefineExpr { injected_define_index: ast::make_index32(17), ..Default::default() };
            opts.fragment = DefineExpr { constant: Some(DefineConstant::ENull(js_ast::ENull)), ..Default::default() };
        }
        cfg.apply_to(&mut opts);
        let old_parts = |s: &str| if s == "-" { Vec::new() } else { parts(s) };
        assert_eq!(opts.factory.parts, old_parts(f[4]), "{f:?}");
        assert_eq!(opts.fragment.parts, old_parts(f[5]), "{f:?}");
        assert_eq!(opts.import_source, f[6], "{f:?}");
        let actual = [opts.parse, opts.preserve, opts.automatic_runtime, opts.development, opts.side_effects];
        assert_eq!(actual.map(|b| b.to_string()), f[7..12], "{f:?}");
        assert_eq!(opts.factory.injected_define_index.get_index().to_string(), f[12], "{f:?}");
        assert_eq!(matches!(opts.fragment.constant, Some(DefineConstant::ENull(_))).to_string(), f[13], "{f:?}");
    }
}

const LOADERS: [Loader; 19] = [
    LoaderNone,
    LoaderBase64,
    LoaderBinary,
    LoaderCopy,
    LoaderCSS,
    LoaderDataURL,
    LoaderDefault,
    LoaderEmpty,
    LoaderFile,
    LoaderGlobalCSS,
    LoaderJS,
    LoaderJSON,
    LoaderWithTypeJSON,
    LoaderJSX,
    LoaderLocalCSS,
    LoaderText,
    LoaderTS,
    LoaderTSNoAmbiguousLessThan,
    LoaderTSX,
];

#[test]
fn loaders() {
    for f in rows("loader") {
        let i = index(f[0]);
        let l = LOADERS[i];
        assert_eq!(l as usize, i);
        assert_eq!(LOADER_TO_STRING[i], f[1]);
        assert_eq!([l.is_type_script(), l.is_css(), l.can_have_source_map()].map(|b| b.to_string()), f[2..], "{f:?}");
    }
    for f in rows("extension") {
        let ext = f[1]
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|s| {
                let (suffix, l) = s.split_once(':').unwrap();
                (suffix.to_string(), LOADERS[index(l)])
            })
            .collect();
        assert_eq!(loader_from_file_extension(&ext, &text(f[0])), LOADERS[index(f[2])], "{f:?}");
    }
}

#[test]
fn formats_and_matchers() {
    for f in rows("format") {
        let format = [FormatPreserve, FormatIIFE, FormatCommonJS, FormatESModule][index(f[1])];
        let mode = [ModePassThrough, ModeConvertFormat, ModeBundle][index(f[0])];
        assert_eq!(should_call_runtime_require(mode, format).to_string(), f[4], "{f:?}");
        assert_eq!(format.string(), f[2]);
        assert_eq!(format.keep_esm_import_export_syntax().to_string(), f[3]);
    }
    for f in rows("legal") {
        let lc = [
            LegalCommentsInline,
            LegalCommentsNone,
            LegalCommentsEndOfFile,
            LegalCommentsLinkedWithComment,
            LegalCommentsExternalWithoutComment,
        ][index(f[0])];
        assert_eq!(lc.has_external_file().to_string(), f[1]);
    }
    for f in rows("external") {
        let mut e = ExternalMatchers::default();
        if index(f[0]) & 1 != 0 {
            e.exact.insert(String::new(), false);
        }
        if index(f[0]) & 2 != 0 {
            e.patterns.push(WildcardPattern::default());
        }
        assert_eq!(e.has_matchers().to_string(), f[1]);
    }
}

#[test]
fn cancellation() {
    for f in rows("cancel") {
        assert_eq!(CancelFlag::did_cancel(None).to_string(), f[0]);
        let flag = CancelFlag::default();
        assert_eq!(CancelFlag::did_cancel(Some(&flag)).to_string(), f[1]);
        for expected in &f[2..] {
            std::thread::scope(|s| {
                s.spawn(|| flag.cancel());
            });
            assert_eq!(CancelFlag::did_cancel(Some(&flag)).to_string(), *expected);
        }
    }
}

const PLACEHOLDERS: [PathPlaceholder; 5] =
    [NoPlaceholder, DirPlaceholder, NamePlaceholder, HashPlaceholder, ExtPlaceholder];

fn template(s: &str) -> Vec<PathTemplate> {
    s.split(',')
        .filter(|s| !s.is_empty())
        .map(|part| {
            let (ph, data) = part.split_once(':').unwrap();
            PathTemplate { data: text(data), placeholder: PLACEHOLDERS[index(ph)] }
        })
        .collect()
}

#[test]
fn templates() {
    for f in rows("template") {
        let input = template(f[0]);
        let values = [1, 2, 3, 4, 5].map(|i| (f[i] != "-").then(|| text(f[i])));
        let [_, dir, name, hash, ext] = values.each_ref().map(Option::as_deref);
        let p = PathPlaceholders { dir, name, hash, ext };
        for (i, ph) in PLACEHOLDERS.into_iter().enumerate() {
            assert_eq!(p.get(ph), values[i].as_deref(), "{f:?}");
            assert_eq!(has_placeholder(&input, ph), index(f[6]) & (1 << i) != 0, "{f:?}");
        }
        assert_eq!(template_to_string(&input), text(f[7]), "{f:?}");
        let result = substitute_template(&input, p);
        assert_eq!(&*result, template(f[8]), "{f:?}");
        assert_eq!(template_to_string(&result), text(f[9]), "{f:?}");
        assert_eq!(matches!(result, std::borrow::Cow::Borrowed(_)).to_string(), f[10], "{f:?}");
    }
}

// Supply matchers for the oracle's finite set of valid filters. The Go
// implementation independently compiles the patterns and evaluates them.
fn matcher(pattern: &str) -> Option<Regexp> {
    let f: fn(&str) -> bool = match pattern {
        ".*" => |_| true,
        "^$" => str::is_empty,
        "\\.js$" => |s| s.ends_with(".js"),
        "^@/" => |s| s.starts_with("@/"),
        "猫" => |s| s.contains('猫'),
        "(?i)^foo$" => |s| s.eq_ignore_ascii_case("foo"),
        "[" | "(?=x)" | "(?<" | "(x)\\1" | "[\"\n" | "\\" => return None,
        _ => panic!("unexpected pattern {pattern:?}"),
    };
    Some(Regexp(std::sync::Arc::new(f)))
}

#[test]
fn plugins() {
    for f in rows("invalid") {
        let err = compile_filter_for_plugin(&text(f[0]), &text(f[1]), unhex(f[2]), matcher).err().unwrap();
        assert_eq!(err, text(f[3]), "{f:?}");
    }
    for f in rows("filter") {
        let re = compile_filter_for_plugin(&text(f[0]), &text(f[1]), unhex(f[2]), matcher).unwrap();
        let path = logger::Path {
            text: text(f[5]),
            namespace: f[4].into(),
            ignored_suffix: ".js".into(),
            ..Default::default()
        };
        assert_eq!(plugin_applies_to_path(&path, &re, f[3]).to_string(), f[6], "{f:?}");
    }
}

#[test]
fn target_environment() {
    for f in rows("env") {
        let mask = compat::JSFeature(f[1].parse().unwrap());
        assert_eq!(pretty_print_target_environment(&text(f[0]), mask), text(f[2]), "{f:?}");
    }
}

#[test]
fn metafile_whitespace() {
    for f in rows("whitespace") {
        let mf = [UnminifiedMetafile, MinifiedMetafile][index(f[2])];
        let input = unhex(f[0]);
        assert_eq!(&*mf.maybe_remove_whitespace(&input), unhex(f[1]), "{f:?}");
    }
}

#[test]
fn define_flags() {
    for f in rows("flags") {
        let flags = DefineFlags(f[0].parse().unwrap());
        let bits = unhex(f[1]);
        for mask in 0..=u8::MAX {
            assert_eq!(flags.has(DefineFlags(mask)), bits[usize::from(mask / 8)] & (1 << (mask % 8)) != 0);
        }
        let named = [
            CAN_BE_REMOVED_IF_UNUSED,
            CALL_CAN_BE_UNWRAPPED_IF_UNUSED,
            METHOD_CALLS_MUST_BE_REPLACED_WITH_UNDEFINED,
            IS_SYMBOL_INSTANCE,
        ];
        assert_eq!(named.map(|flag| flags.has(flag).to_string()), f[2..]);
    }
}

fn parse_define<'a>(s: &str, alloc: arena::Alloc<'a>) -> DefineData<'a> {
    use DefineConstant::*;
    let mut fields = s.split(':');
    let key = fields.next().unwrap();
    let flags = DefineFlags(fields.next().unwrap().parse().unwrap());
    let expr = fields.next().unwrap();
    let mut e = DefineExpr::default();
    e.constant = match expr {
        "-" | "p-" => None,
        "undefined" => Some(EUndefined(js_ast::EUndefined)),
        "null" => Some(ENull(js_ast::ENull)),
        "true" | "false" => Some(EBoolean(js_ast::EBoolean { value: expr == "true" })),
        _ => match &expr[..1] {
            "i" => {
                e.injected_define_index = ast::make_index32(expr[1..].parse().unwrap());
                None
            }
            "p" => {
                e.parts = parts(&expr[1..]);
                None
            }
            "n" => {
                Some(ENumber(js_ast::ENumber { value: f64::from_bits(u64::from_str_radix(&expr[1..], 16).unwrap()) }))
            }
            "b" => Some(EBigInt(js_ast::EBigInt { value: alloc.str(&expr[1..]) })),
            "s" => {
                let units: Vec<u16> =
                    (1..expr.len()).step_by(4).map(|i| u16::from_str_radix(&expr[i..i + 4], 16).unwrap()).collect();
                Some(EString(js_ast::EString { value: alloc.slice(&units), ..Default::default() }))
            }
            _ => panic!("bad define {s}"),
        },
    };
    DefineData {
        key_parts: key.split('.').map(String::from).collect(),
        flags,
        define_expr: (expr != "-").then(|| std::sync::Arc::new(e)),
    }
}

fn define_text(data: &DefineData<'_>) -> String {
    use DefineConstant::*;
    let key = if data.key_parts.is_empty() { "-".into() } else { data.key_parts.join(".") };
    let expr = match data.define_expr.as_deref() {
        None => "-".into(),
        Some(e) => match &e.constant {
            Some(EUndefined(_)) => "undefined".into(),
            Some(ENull(_)) => "null".into(),
            Some(EBoolean(b)) => b.value.to_string(),
            Some(ENumber(n)) => format!("n{:016x}", n.value.to_bits()),
            Some(EBigInt(b)) => format!("b{}", b.value),
            Some(EString(s)) => {
                use std::fmt::Write;
                let mut out = String::from("s");
                for unit in s.value {
                    write!(out, "{unit:04x}").unwrap();
                }
                out
            }
            None if e.injected_define_index.is_valid() => format!("i{}", e.injected_define_index.get_index()),
            None if e.parts.is_empty() => "p-".into(),
            None => format!("p{}", e.parts.join(".")),
        },
    };
    format!("{key}:{}:{expr}", data.flags.0)
}

fn bucket(defines: &ProcessedDefines<'_>, key: &str) -> String {
    match &key[..1] {
        "I" => define_text(&defines.identifier_defines[&key[1..]]),
        "D" => defines.dot_defines[&key[1..]].iter().map(define_text).collect::<Vec<_>>().join("|"),
        _ => panic!("bad bucket {key}"),
    }
}

#[test]
fn built_in_defines() {
    let globals = process_defines(&[]);
    let mut count = 0;
    for f in rows("global") {
        assert_eq!(bucket(&globals, f[0]), f[1], "{f:?}");
        count += 1;
    }
    assert_eq!(globals.identifier_defines.len() + globals.dot_defines.len(), count);
    let cached = std::thread::spawn(|| process_defines(&[])).join().unwrap();
    assert!(std::sync::Arc::ptr_eq(&globals, &cached));
}

#[test]
fn user_defines() {
    let globals = rows("global").map(|f| (f[0], f[1])).collect::<std::collections::HashMap<_, _>>();
    for f in rows("defines") {
        let arena = arena::Arena::new();
        let input: Vec<_> = f[0].split('|').map(|s| parse_define(s, arena.alloc())).collect();
        let result = process_defines(&input);
        assert_eq!(result.identifier_defines.len(), index(f[1]), "{f:?}");
        assert_eq!(result.dot_defines.len(), index(f[2]), "{f:?}");
        let mut expected = globals.clone();
        for entry in &f[3..] {
            let (key, value) = entry.split_once('=').unwrap();
            expected.insert(key, value);
        }
        assert_eq!(expected.len(), index(f[1]) + index(f[2]));
        for (key, value) in expected {
            assert_eq!(bucket(&result, key), value, "{key} with {}", f[0]);
        }
    }
}

#[test]
fn empty_key_parts() {
    let panicked = std::panic::catch_unwind(|| process_defines(&[DefineData::default()])).is_err();
    assert_eq!(panicked.to_string(), rows("emptyKeyParts").next().unwrap()[0]);
}
