//! Compare the first pass of Parse with the pinned Go checkout. See
//! tools/oracle/js_parser/parse_pass_test.go for regeneration and transcripts.
use esbuild_js_parser::{options_from_config, parse_pass_for_test};
use std::fmt::Write as _;
use std::sync::{Arc, LazyLock};

fn config_for_pass<'a>(flags: &str, unsupported: u64) -> config::Options<'a> {
    let mut c = config::Options { unsupported_js_features: compat::JSFeature(unsupported), ..Default::default() };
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
            b'N' => {} // Set on source.key_path in the test below.
            _ => panic!("unknown option in {flags}"),
        }
    }
    c
}

fn transcript(input: &[u8], flags: &str, unsupported: u64) -> String {
    let mut source = test_util::source_for_test_bytes(input);
    source.index = 37;
    if flags.contains('N') {
        source.key_path.text = b"node_modules/pkg/test.js".to_vec();
    }
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let cfg = config_for_pass(flags, unsupported);
    let (mut b, tree) = parse_pass_for_test(arena.alloc(), log.clone(), &source, options_from_config(&cfg));
    if let Some(tree) = tree {
        b.push_str(&js_ast_text::dump(&tree));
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
fn parse_pass_golden() {
    let all = std::env::var_os("PARSE_PASS_ALL_MISMATCHES").is_some();
    let mut input = Vec::new();
    let mut count = 0;
    let mut samples = 0;
    let mut mismatches = 0;
    let inspect = std::env::var("PARSE_PASS_TRANSCRIPT").ok().and_then(|s| s.parse::<usize>().ok());
    for (i, line) in include_str!("golden/parse_pass.tsv").lines().enumerate() {
        let mut fields = line.split('\t');
        let flags = fields.next().unwrap();
        let unsupported = u64::from_str_radix(fields.next().unwrap(), 16).unwrap();
        let source = fields.next().unwrap();
        if source != "=" {
            input = (0..source.len()).step_by(2).map(|i| u8::from_str_radix(&source[i..i + 2], 16).unwrap()).collect();
        }
        let expected = fields.next().unwrap();
        let result = transcript(&input, flags, unsupported);
        count += 1;
        let hash =
            result.bytes().fold(0xcbf29ce484222325u64, |h, byte| (h ^ u64::from(byte)).wrapping_mul(0x100000001b3));
        let full = fields.next();
        samples += usize::from(full.is_some());
        assert!(fields.next().is_none());
        let inspect = inspect == Some(i + 1);
        if inspect {
            eprintln!("parse_pass.tsv line {}\n{result}", i + 1);
        }
        if hash != u64::from_str_radix(expected, 16).unwrap()
            || full.is_some_and(|s| s != go_std::strconv::quote(result.as_bytes()))
        {
            mismatches += 1;
            if all || mismatches <= 30 {
                eprintln!("parse_pass.tsv line {} {flags} unsupported={unsupported:x} {}: got {hash:016x}, expected {expected}",i+1,go_std::strconv::quote(&input));
            }
            if mismatches == 1 {
                eprintln!("{result}");
                if let Some(sample) = full {
                    eprintln!("Go: {sample}");
                }
            }
        }
    }
    assert!(count > 60_000 && samples >= 200);
    assert_eq!(mismatches, 0, "out of {count} parse-pass transcripts");
}
