use super::*;
use std::fmt::Write;

fn hex(b: &mut String, text: &[u8]) {
    for &x in text {
        write!(b, "{x:02x}").unwrap();
    }
}

fn literal_stream(log: Log, source: &Source, flags: u8, result: &mut String) -> LexResult<()> {
    let mut cfg = config::Options::default();
    if flags & 1 != 0 {
        cfg.mangle_props = Some(config::Regexp(Arc::new(|_| true)));
    }
    if flags & 2 != 0 {
        cfg.mangle_props = Some(config::Regexp(Arc::new(|s| s.ends_with('_'))));
    }
    if flags & 4 != 0 {
        cfg.reserve_props = Some(config::Regexp(Arc::new(|s| s.starts_with("keep"))));
    }
    if flags & 8 != 0 {
        cfg.unsupported_js_features = compat::BIGINT;
    }
    let arena = arena::Arena::new();
    let opts = options_from_config(&cfg);
    let lexer = js_lexer::new_lexer(log.clone(), source, opts.ts)?;
    let mut p = new_parser(arena.alloc(), log, source, lexer, opts);
    if flags >> 4 != 0 {
        p.lexer.legacy_octal_loc.start = p.lexer.loc().start + i32::from(flags >> 4) - 2;
    }
    while p.lexer.token != js_lexer::TEndOfFile {
        let x = match p.lexer.token {
            js_lexer::TStringLiteral | js_lexer::TNoSubstitutionTemplateLiteral => p.parse_string_literal()?,
            js_lexer::TBigIntegerLiteral => {
                let x = p.parse_big_int_or_string_if_unsupported();
                write!(result, "@{}.{}", p.lexer.token as u8, p.lexer.loc().start).unwrap();
                p.lexer.next()?;
                x
            }
            _ => return Err(p.lexer.unexpected()),
        };
        write!(result, "{}:", x.loc.start).unwrap();
        match x.data {
            E::EString(e) => {
                write!(result, "s{}.{}.{}.", e.legacy_octal_loc.start, e.prefer_template, e.has_property_key_comment)
                    .unwrap();
                for (i, c) in e.value.iter().enumerate() {
                    if i != 0 {
                        result.push('.');
                    }
                    write!(result, "{c:x}").unwrap();
                }
            }
            E::EBigInt(e) => write!(result, "b{}", e.value).unwrap(),
            E::ENameOfSymbol(e) => {
                let name = p.load_name_from_ref(e.r#ref);
                write!(result, "k{}.{}.{}.", e.r#ref.source_index, e.r#ref.inner_index, e.has_property_key_comment)
                    .unwrap();
                hex(result, name);
                for dead in [true, false, true, false] {
                    p.is_control_flow_dead = dead;
                    let r = p.symbol_for_mangled_prop(name);
                    let s = &p.symbols[r.inner_index as usize];
                    write!(result, "={}.{}.{}.{}.", r.source_index, r.inner_index, s.kind as u8, s.use_count_estimate)
                        .unwrap();
                    hex(result, s.original_name);
                }
            }
            _ => panic!("unexpected literal"),
        }
        result.push(';');
    }
    let mut names: Vec<_> = p.reserved_props.keys().collect();
    names.sort();
    for name in names {
        result.push('r');
        hex(result, name);
        write!(result, ".{}", p.reserved_props[name]).unwrap();
    }
    Ok(())
}

#[test]
fn literals_golden() {
    check_golden("literals", |opts, source, log| {
        let mut result = String::new();
        if literal_stream(log, source, opts.parse().unwrap(), &mut result).is_err() {
            result.push_str("error");
        }
        result
    });
}

#[test]
fn mangled_surrogate_keeps_its_bytes() {
    let source = test_util::source_for_test(r"/* @__KEY__ */ '\ud800_'");
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let mut result = String::new();
    literal_stream(log, &source, 1, &mut result).unwrap();
    // The name is what Go's "helpers.UTF16ToString" gives: three bytes that aren't UTF-8
    assert!(result.contains(".eda0805f="), "{result}");
}

#[test]
fn bigint_borrows_unseparated_digits() {
    let arena = arena::Arena::new();
    let cfg = config::Options::default();
    let source = test_util::source_for_test("0B10101n");
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let lexer = js_lexer::new_lexer(log.clone(), &source, cfg.ts).unwrap();
    let p = new_parser(arena.alloc(), log, &source, lexer, options_from_config(&cfg));
    let E::EBigInt(e) = p.parse_big_int_or_string_if_unsupported().data else { panic!("expected BigInt") };
    assert_eq!(e.value.as_ptr(), source.contents.as_ptr());
}

#[test]
fn mangling_disabled_and_use_count_overflow() {
    let arena = arena::Arena::new();
    let cfg = config::Options::default();
    let source = test_util::source_for_test("");
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let lexer = js_lexer::new_lexer(log.clone(), &source, cfg.ts).unwrap();
    let mut p = new_parser(arena.alloc(), log, &source, lexer, options_from_config(&cfg));
    assert!(!p.is_mangled_prop(b"x"));
    assert!(p.reserved_props.is_empty());
    let r = p.symbol_for_mangled_prop(b"x");
    p.symbols[r.inner_index as usize].use_count_estimate = u32::MAX - 1;
    for expected in [u32::MAX, 0, 1] {
        assert_eq!(r, p.symbol_for_mangled_prop(b"x"));
        assert_eq!(p.symbols[r.inner_index as usize].use_count_estimate, expected);
    }
}
