//! Compare results, messages and diagnostic locations to the real Go parsers.
//! Regenerate with tools/run_oracle.sh js_parser.

mod common;

use esbuild_js_parser::{is_valid_json, parse_json, JSONOptions};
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

fn json(log: logger::Log, source: &logger::Source, options: &str) -> String {
    let (flavor, flags) = options.split_once(',').unwrap();
    let flags = flags.parse::<u8>().unwrap();
    let options = JSONOptions {
        flavor: match flavor {
            "0" => js_lexer::JSON,
            "1" => js_lexer::TSConfigJSON,
            "2" => js_lexer::NotJSON,
            _ => panic!("unknown flavor"),
        },
        is_for_define: flags & 1 != 0,
        unsupported_js_features: if flags & 2 != 0 { compat::OBJECT_EXTENSIONS } else { Default::default() },
        error_suffix: if flags & 4 != 0 { " in custom input".into() } else { String::new() },
    };
    let arena = arena::Arena::new();
    let (expr, ok) = parse_json(arena.alloc(), log, source, options);
    let mut result = format!("{ok}/{}/", is_valid_json(&expr));
    common::expr_text(&mut result, &expr);
    result
}

#[test]
fn golden() {
    for (i, line) in include_str!("golden/js_parser.tsv").lines().enumerate() {
        let fields: Vec<_> = line.split('\t').collect();
        let &[kind, options, namespace, path, input, expected, diagnostics, ranges] = fields.as_slice() else {
            panic!("bad row {}", i + 1)
        };
        let mut source = test_util::source_for_test_bytes(&unhex(input));
        source.key_path.text = String::from_utf8(unhex(path)).unwrap();
        source.key_path.namespace = namespace.into();
        let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
        let result = match kind {
            // The in-crate tests exercise private parser state.
            "cases" | "scopes" | "define" | "options" | "init" | "esm" | "deferred" | "literals" | "usage"
            | "feature" => continue,
            "json" => json(log.clone(), &source, options),
            "map" => source_map(log.clone(), &source),
            "global" => global_name(log.clone(), &source),
            _ => panic!("unknown parser {kind}"),
        };
        let msgs = log.done();
        let context = || format!("line {}, {kind} {options} {}", i + 1, go_std::strconv::quote(&source.contents));
        assert_eq!(result, expected, "{}", context());
        assert_eq!(common::messages(&msgs).as_bytes(), unhex(diagnostics), "{}", context());
        assert_eq!(locations(&msgs), ranges, "{}", context());
    }
}

fn source_map(log: logger::Log, source: &logger::Source) -> String {
    let Some(sm) = esbuild_js_parser::parse_source_map(log, source) else { return "nil".into() };
    let mut b = String::new();
    for s in sm.sources {
        write!(b, "s({})", hex(s.as_bytes())).unwrap();
    }
    for c in sm.sources_content {
        if let Some(value) = c.value {
            write!(b, "c({},", hex(&c.quoted)).unwrap();
            common::utf16(&mut b, &value);
            b.push(')');
        } else {
            assert!(c.quoted.is_empty());
            b.push_str("null");
        }
    }
    for s in sm.names {
        write!(b, "n({})", hex(&s)).unwrap();
    }
    for m in sm.mappings {
        write!(
            b,
            "m({},{},{},{},{},{})",
            m.generated_line,
            m.generated_column,
            m.source_index,
            m.original_line,
            m.original_column,
            m.original_name.get_index()
        )
        .unwrap();
    }
    b
}

fn global_name(log: logger::Log, source: &logger::Source) -> String {
    let (parts, ok) = esbuild_js_parser::parse_global_name(log, source);
    let mut b = ok.to_string();
    for part in parts {
        b.push('/');
        b.push_str(&hex(&part));
    }
    b
}
