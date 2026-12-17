//! Linear transcript and teardown of the deep cases in stmt_deep_test.go.
use super::*;
use std::fmt::Write;

fn source_for_depth(kind: &str, depth: usize) -> String {
    let (left, right) = match kind {
        "block" => ("{", "}"),
        "if" => ("if(x)", ""),
        "else" => ("if(x);else ", ""),
        "while" => ("while(x)", ""),
        "for" => ("for(;;)", ""),
        "do" => ("do ", "while(x);"),
        "with" => ("with(x)", ""),
        "label" => ("L:", ""),
        "switch" => ("switch(x){case y:", "}"),
        "try" => ("try{", "}catch{}"),
        "catch" => ("try{}catch{", "}"),
        "finally" => ("try{}finally{", "}"),
        "mixed" => ("{if(x)while(y)for(;;)L:", "}"),
        "array" => ("[", "]"),
        "object" => ("{a:", "}"),
        "pattern" => ("[{a:", "}]"),
        _ => panic!("unknown input {kind}"),
    };
    if matches!(kind, "array" | "object" | "pattern") {
        "let ".to_owned() + &left.repeat(depth) + "x" + &right.repeat(depth) + "=y;"
    } else {
        left.repeat(depth) + ";" + &right.repeat(depth)
    }
}

fn walk(b: &mut String, mut stmt: Stmt<'_>) {
    // Note: Each node is moved out of its parent to avoid a deep destructor
    // chain in heap mode, just as in the expression stress tests.
    loop {
        write!(b, "@{}", stmt.loc.start).unwrap();
        stmt = match stmt.data {
            S::SEmpty(_) => {
                b.push(';');
                return;
            }
            S::SBlock(mut x) => {
                write!(b, "{{{}/{}", x.close_brace_loc.start, x.stmts.len()).unwrap();
                x.stmts.pop().unwrap()
            }
            S::SSwitch(mut x) => {
                write!(
                    b,
                    "s{}/{}/{}/{}",
                    x.test.loc.start, x.body_loc.start, x.cases[0].loc.start, x.close_brace_loc.start
                )
                .unwrap();
                x.cases[0].body.pop().unwrap()
            }
            S::STry(x) => {
                let mut x = x.into_inner();
                write!(b, "t{}/{}", x.block_loc.start, x.block.close_brace_loc.start).unwrap();
                if let Some(mut f) = x.finally {
                    write!(b, "f{}/{}", f.loc.start, f.block.close_brace_loc.start).unwrap();
                    f.block.stmts.pop().unwrap()
                } else {
                    let mut c = x.catch.unwrap();
                    write!(b, "c{}/{}", c.loc.start, c.block.close_brace_loc.start).unwrap();
                    x.block.stmts.pop().unwrap_or_else(|| c.block.stmts.pop().unwrap())
                }
            }
            S::SIf(x) => {
                let x = x.into_inner();
                write!(b, "i{}/{}/{}", x.test.loc.start, x.is_single_line_yes, x.is_single_line_no).unwrap();
                if let Some(no) = x.no_or_nil {
                    write!(b, "e{}", x.yes.loc.start).unwrap();
                    no
                } else {
                    x.yes
                }
            }
            S::SWhile(x) => {
                write!(b, "w{}/{}", x.test.loc.start, x.is_single_line_body).unwrap();
                x.into_inner().body
            }
            S::SFor(x) => {
                write!(b, "f{}", x.is_single_line_body).unwrap();
                x.into_inner().body
            }
            S::SDoWhile(x) => {
                write!(b, "d{}", x.test.loc.start).unwrap();
                x.into_inner().body
            }
            S::SWith(x) => {
                write!(b, "v{}/{}/{}", x.value.loc.start, x.body_loc.start, x.is_single_line_body).unwrap();
                x.into_inner().body
            }
            S::SLabel(x) => {
                write!(b, "l{}/{}/{}", x.name.loc.start, x.name.r#ref.inner_index, x.is_single_line_stmt).unwrap();
                x.into_inner().stmt
            }
            S::SLocal(mut x) => {
                let decl = x.decls.pop().unwrap();
                write!(b, "k{}/{}", x.kind as u8, decl.value_or_nil.unwrap().loc.start).unwrap();
                let mut value = decl.binding;
                loop {
                    write!(b, "@{}", value.loc.start).unwrap();
                    value = match value.data {
                        B::BArray(mut x) => {
                            write!(b, "[{}/{}/{}", x.close_bracket_loc.start, x.is_single_line, x.has_spread).unwrap();
                            x.items.pop().unwrap().binding
                        }
                        B::BObject(mut x) => {
                            write!(b, "{{{}/{}", x.close_brace_loc.start, x.is_single_line).unwrap();
                            x.properties.pop().unwrap().value
                        }
                        B::BIdentifier(x) => {
                            write!(b, "x{}.{}", x.r#ref.source_index, x.r#ref.inner_index).unwrap();
                            return;
                        }
                        _ => panic!("unexpected binding"),
                    };
                }
            }
            _ => panic!("unexpected statement"),
        };
    }
}

fn temp_transcript(n: usize) -> String {
    let mut source = test_util::source_for_test("");
    source.index = 37;
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let cfg = config::Options::default();
    let opts = options_from_config(&cfg);
    let lexer = new_lexer(log.clone(), &source, opts.ts).unwrap();
    let mut p = new_parser(arena.alloc(), log, &source, lexer, opts);
    p.module_scope = p.current_scope;
    p.top_level_temp_ref_count = n;
    p.temp_ref_count = n;
    let mut b = String::new();
    for (i, kind) in [ScopeEntry, ScopeFunctionArgs, ScopeFunctionBody, ScopeBlock, ScopeLabel].into_iter().enumerate()
    {
        if i != 0 {
            p.push_scope_for_parse_pass(kind, Loc { start: i as i32 });
        }
        for mode in [TempRefNeedsDeclare, TempRefNoDeclare, TempRefNeedsDeclareMayBeCapturedInsideLoop] {
            p.generate_temp_ref(mode, b"");
            p.generate_temp_ref(mode, b"named\xff");
        }
        p.generate_top_level_temp_ref();
    }
    write!(b, "{}/{}", p.temp_ref_count, p.top_level_temp_ref_count).unwrap();
    for s in &p.symbols {
        write!(b, " {}:", s.kind as u8).unwrap();
        for byte in s.original_name {
            write!(b, "{byte:02x}").unwrap();
        }
    }
    for s in &p.scopes_in_order {
        b.push('|');
        for r in &p.scopes[s.scope].generated {
            write!(b, "{},", r.inner_index).unwrap();
        }
    }
    for r in &p.temp_refs_to_declare {
        write!(b, "v{}", r.r#ref.inner_index).unwrap();
    }
    for r in &p.temp_lets_to_declare {
        write!(b, "l{}", r.inner_index).unwrap();
    }
    for r in &p.top_level_temp_refs_to_declare {
        write!(b, "t{}", r.r#ref.inner_index).unwrap();
    }
    b
}

#[test]
fn deep_statements_and_temps_golden() {
    let mut count = 0;
    for line in include_str!("../tests/golden/stmt_deep.tsv").lines() {
        let mut fields = line.split('\t');
        let kind = fields.next().unwrap();
        let depth = fields.next().unwrap().parse().unwrap();
        let expected = u64::from_str_radix(fields.next().unwrap(), 16).unwrap();
        let transcript = if kind == "temps" {
            temp_transcript(depth)
        } else {
            let mut source = test_util::source_for_test(&source_for_depth(kind, depth));
            source.index = 37;
            let arena = arena::Arena::new();
            let log = logger::new_defer_log(logger::DeferLogAll, None);
            let cfg = config::Options::default();
            let opts = options_from_config(&cfg);
            let (mut state, tree) = parse_pass_for_test(arena.alloc(), log.clone(), &source, opts);
            let mut tree = tree.unwrap();
            let stmt = tree.parts[0].stmts.pop().unwrap();
            walk(&mut state, stmt);
            assert!(tree.parts[0].stmts.is_empty() && log.done().is_empty());
            state
        };
        let hash =
            transcript.bytes().fold(0xcbf29ce484222325u64, |h, byte| (h ^ u64::from(byte)).wrapping_mul(0x100000001b3));
        assert_eq!(hash, expected, "{kind} depth {depth}: {}", &transcript[..transcript.len().min(500)]);
        count += 1;
    }
    assert_eq!(count, 76);
}

#[test]
fn declaration_diagnostics_golden() {
    check_golden("declname", |mode, source, log| {
        let arena = arena::Arena::new();
        let lexer = new_lexer(log.clone(), source, Default::default()).unwrap();
        let mut p = new_parser(arena.alloc(), log, source, lexer, Options::default());
        match mode {
            "strict" => p.scopes[p.current_scope].strict_mode = ExplicitStrictMode,
            "esm" => p.options.output_format = config::FormatESModule,
            "class" => p.scopes[p.current_scope].strict_mode = ImplicitStrictModeClass,
            "sloppy" => {}
            _ => panic!("unexpected mode"),
        }
        p.validate_declared_symbol_name(Loc::default(), &source.contents[..source.contents.len() - 1]);
        "-".to_owned()
    });
    check_golden("parens", |_, source, _| text_for_parentheses_suggestion(&source.contents));
}
