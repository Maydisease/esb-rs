//! Transcript for tools/oracle/js_parser/ts_types_test.go.
use super::ts_parser::*;
use super::*;
use std::fmt::Write;

fn hex(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len() * 2);
    for c in data {
        write!(out, "{c:02x}").unwrap();
    }
    out
}

fn lexer_state(b: &mut String, l: &Lexer<'_>) {
    write!(
        b,
        "/{}@{}+{}/{},{},{},{}/{}.{}/{:x},{},{}",
        l.token as u8,
        l.loc().start,
        l.range().len,
        l.is_log_disabled,
        l.has_newline_before,
        l.has_comment_before.0,
        l.approximate_newline_count,
        hex(l.identifier.string.as_bytes()),
        l.identifier.start.get_index(),
        l.number.to_bits(),
        l.is_legacy_octal_literal,
        l.legacy_octal_loc.start
    )
    .unwrap();
    for list in [&l.all_comments, &l.comments_before_token, &l.legal_comments_before_token] {
        b.push('/');
        for r in list {
            write!(b, "{}+{},", r.loc.start, r.len).unwrap();
        }
    }
    for s in [
        &l.jsx_factory_pragma_comment,
        &l.jsx_fragment_pragma_comment,
        &l.jsx_runtime_pragma_comment,
        &l.jsx_import_source_pragma_comment,
        &l.source_mapping_url,
    ] {
        write!(b, "/{}+{}:{}", s.range.loc.start, s.range.len, hex(s.text.as_bytes())).unwrap();
    }
}

fn probe(b: &mut String, l: &mut Lexer<'_>) -> LexResult<()> {
    l.is_log_disabled = true;
    if matches!(l.token, js_lexer::TStringLiteral | js_lexer::TNoSubstitutionTemplateLiteral) {
        b.push_str("/str=");
        for (i, c) in l.string_literal()?.iter().enumerate() {
            if i != 0 {
                b.push('.');
            }
            write!(b, "{c:x}").unwrap();
        }
    }
    l.next()?;
    lexer_state(b, l);
    Ok(())
}

#[doc(hidden)]
pub fn skip_ts_for_test(op: &str, flags: u8, level: u8, source: &Source) -> String {
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let mut options = Options::default();
    options.ts.parse = true;
    let mut b = String::new();
    if let Ok(lexer) = js_lexer::new_lexer(log.clone(), source, options.ts) {
        let mut p = new_parser(arena.alloc(), log.clone(), source, lexer, options);
        let mut run = || -> LexResult<String> {
            if p.lexer.token == js_lexer::THashbang {
                p.lexer.next()?;
            }
            p.fn_or_arrow_data_parse.r#await = AwaitOrYield::AllowExpr;
            p.fn_or_arrow_data_parse.is_top_level = true;
            p.lexer.is_log_disabled = flags & 128 != 0;
            let mut result = "-".to_string();
            match op {
                "binding" => p.skip_type_script_binding()?,
                "object" => p.skip_type_script_object_type()?,
                "fn" => p.skip_type_script_fn_args()?,
                "paren" => p.skip_type_script_paren_or_fn_type()?,
                "return" => p.skip_type_script_return_type()?,
                "type" => {
                    use js_ast::*;
                    let level = match level {
                        0 => LLowest,
                        8 => LLogicalAnd,
                        9 => LBitwiseOr,
                        10 => LBitwiseXor,
                        11 => LBitwiseAnd,
                        12 => LEquals,
                        18 => LPrefix,
                        _ => panic!("unknown level"),
                    };
                    p.skip_type_script_type_with_flags(level, SkipTypeFlags(flags & 15))?;
                }
                "params" => {
                    result = (p.skip_type_script_type_parameters(TypeParameterFlags(flags & 7))? as u8).to_string()
                }
                "args" => {
                    result = p
                        .skip_type_script_type_arguments(SkipTypeScriptTypeArgumentsOpts {
                            is_inside_jsx_element: flags & 1 != 0,
                            is_parse_type_arguments_in_expression: flags & 2 != 0,
                        })?
                        .to_string()
                }
                "tryArgs" => {
                    p.allow_in = flags & 1 == 0;
                    result = p.try_skip_type_arguments_in_expression_with_backtracking()?.to_string();
                }
                "tryParams" => {
                    result =
                        (p.try_skip_type_script_type_parameters_then_open_paren_with_backtracking()? as u8).to_string()
                }
                "tryReturn" => result = p.try_skip_type_script_arrow_return_type_with_backtracking()?.to_string(),
                "ternary" => {
                    result = p
                        .is_type_script_arrow_return_type_after_question_and_before_colon(AwaitOrYield::AllowExpr)?
                        .to_string()
                }
                "jsx" => result = p.is_ts_arrow_fn_jsx()?.to_string(),
                "pred" => {
                    p.lexer.next()?;
                    p.allow_in = flags & 1 == 0;
                    if flags & 2 != 0 {
                        p.fn_or_arrow_data_parse.r#await = AwaitOrYield::AllowIdent;
                    }
                    if flags & 4 != 0 {
                        p.fn_or_arrow_data_parse.r#yield = AwaitOrYield::ForbidAll;
                    }
                    result = format!(
                        "{}/{}/{}/{}/{}",
                        p.ts_can_follow_type_arguments_in_expression()?,
                        p.ts_is_binary_operator(),
                        p.ts_is_start_of_expression()?,
                        p.ts_is_start_of_left_hand_side_expression()?,
                        p.ts_is_identifier()
                    );
                }
                "interface" | "alias" => {
                    let opts = ParseStmtOpts {
                        is_module_scope: flags & 1 != 0,
                        is_export: flags & 2 != 0,
                        ..Default::default()
                    };
                    if op == "interface" {
                        p.skip_type_script_interface_stmt(&opts)?;
                    } else {
                        p.skip_type_script_type_stmt(&opts)?;
                    }
                }
                "arrowArgs" => result = p.try_skip_type_script_arrow_args_with_backtracking().to_string(),
                "infer" => {
                    result = p
                        .try_skip_type_script_constraint_of_infer_type_with_backtracking(SkipTypeFlags(flags & 15))
                        .to_string()
                }
                _ => panic!("unknown operation {op}"),
            }
            Ok(result)
        };
        b.push_str(&run().unwrap_or_else(|_| "error".to_string()));
        lexer_state(&mut b, &p.lexer);
        if matches!(op, "tryArgs" | "tryParams" | "tryReturn" | "arrowArgs" | "infer" | "ternary" | "jsx" | "pred")
            && probe(&mut b, &mut p.lexer).is_err()
        {
            b.push_str("/error");
        }
        for name in p.local_type_names.keys() {
            write!(b, "/local={}", hex(name)).unwrap();
        }
    } else {
        b.push_str("error");
    }
    for msg in log.done() {
        let text = msg.string(&logger::OutputOptions::default(), logger::TerminalInfo::default());
        write!(b, "/msg={},{},{}", msg.id.0, msg.kind as u8, hex(text.as_bytes())).unwrap();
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
    }
    b
}
