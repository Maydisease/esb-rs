//! Compares this crate (and the identifier tables in "js_ast") against output
//! captured from the real Go implementation. Regenerate the data with
//! "tools/run_oracle.sh js_lexer".
//!
//! The lexer is driven by the parser, which calls different methods depending
//! on context. So each case is a source file plus a script of lexer
//! operations, and the expected result is a transcript of the lexer state
//! after every operation. See "tools/oracle/js_lexer/main.go".

use std::collections::HashMap;
use std::fmt::Write;

use config::TSOptions;
use esbuild_js_lexer as js_lexer;
use js_lexer::{LexResult, Lexer};
use logger::{Loc, PrettyPaths, Range, SharedBytes, Source, Span};

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// The same hash that the oracle uses (FNV-1a)
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn ranges(items: &[Range]) -> String {
    let parts: Vec<String> = items.iter().map(|item| format!("{},{}", item.loc.start, item.len)).collect();
    format!("[{}]", parts.join(" "))
}

fn u16s(items: &[u16]) -> String {
    let parts: Vec<String> = items.iter().map(|item| format!("{item:x}")).collect();
    format!("[{}]", parts.join(" "))
}

// Text that is a string here is only compared when it's valid UTF-8 in the source
fn span(s: &Span, contents: &[u8]) -> String {
    let text = &contents[s.range.loc.start as usize..s.range.end() as usize];
    if std::str::from_utf8(text).is_err() {
        return format!("{},{},invalid", s.range.loc.start, s.range.len);
    }
    format!("{},{},{}", s.range.loc.start, s.range.len, hex(s.text.as_bytes()))
}

fn state(op: char, lexer: &Lexer) -> String {
    let mut id = "-".to_string();
    let mut ids = "-".to_string();
    if lexer.token >= js_lexer::TPrivateIdentifier || lexer.token == js_lexer::TBigIntegerLiteral {
        id = hex(lexer.identifier.string.as_bytes());
        ids = if lexer.identifier.start.is_valid() {
            lexer.identifier.start.get_index().to_string()
        } else {
            "none".to_string()
        };
    }
    let r = lexer.range();
    format!(
        "{} tok={} r={},{} raw={} nl={} cb={} id={} ids={} num={:016x} oct={},{} c={} lc={} bq={},{} html={},{} nlc={}",
        op,
        lexer.token as u8,
        r.loc.start,
        r.len,
        hex(lexer.raw()),
        lexer.has_newline_before,
        lexer.has_comment_before.0,
        id,
        ids,
        lexer.number.to_bits(),
        lexer.is_legacy_octal_literal,
        lexer.legacy_octal_loc.start,
        ranges(&lexer.comments_before_token),
        ranges(&lexer.legal_comments_before_token),
        lexer.previous_backslash_quote_in_jsx.loc.start,
        lexer.previous_backslash_quote_in_jsx.len,
        lexer.legacy_html_comment_range.loc.start,
        lexer.legacy_html_comment_range.len,
        lexer.approximate_newline_count,
    )
}

fn run(mode: &str, contents: &[u8], ops: &str) -> Vec<u8> {
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let source = Source {
        contents: SharedBytes::from(contents),
        pretty_paths: PrettyPaths { abs: "/a.js".to_string(), rel: "a.js".to_string() },
        ..Default::default()
    };
    let mut lexer: Option<Lexer> = None;
    let mut transcript = String::new();

    // The Go program does this inside a function that recovers from the
    // panic for a syntax error. Here that's a closure that returns the error.
    let mut script = || -> LexResult<()> {
        let lexer = lexer.insert(match mode {
            "0" => js_lexer::new_lexer(log.clone(), &source, TSOptions::default()),
            "1" => js_lexer::new_lexer(log.clone(), &source, TSOptions { parse: true, ..Default::default() }),
            "2" => js_lexer::new_lexer_json(log.clone(), &source, js_lexer::JSON, ""),
            "3" => js_lexer::new_lexer_json(log.clone(), &source, js_lexer::TSConfigJSON, " in tsconfig"),
            "4" => js_lexer::new_lexer_global_name(log.clone(), &source),
            _ => panic!("unknown mode"),
        }?);
        writeln!(transcript, "{}", state('0', lexer)).unwrap();

        let mut saved = Vec::new();
        for op in ops.chars() {
            let mut extra = String::new();

            match op {
                '[' => {
                    saved.push(lexer.snapshot());
                    lexer.is_log_disabled = true;
                }
                ']' | '!' | 'A' | 'B' => {
                    let index = if matches!(op, 'A' | 'B') { 0 } else { saved.len() - 1 };
                    if matches!(op, ']' | 'A') {
                        lexer.restore(saved[index]);
                    } else {
                        lexer.commit(saved[index]);
                    }
                    saved.truncate(index);
                    extra = format!(" disabled={}", lexer.is_log_disabled);
                }
                'p' | 'q' => {
                    let old = lexer.snapshot();
                    lexer.is_log_disabled = true;
                    let failed = if op == 'p' { lexer.next().is_err() } else { lexer.string_literal().is_err() };
                    lexer.restore(old);
                    extra = format!(" failed={failed}");
                }
                'N' => lexer.next()?,
                'J' => lexer.next_inside_jsx_element()?,
                'C' => lexer.next_jsx_element_child(),
                'R' => lexer.scan_reg_exp()?,
                'T' => lexer.rescan_close_brace_as_template_token()?,
                'L' => lexer.expect_less_than(false)?,
                'l' => lexer.expect_less_than(true)?,
                'G' => lexer.expect_greater_than(false)?,
                'g' => lexer.expect_greater_than(true)?,
                'S' => extra = format!(" str={}", u16s(lexer.string_literal()?)),
                'K' => {
                    let (cooked, raw) = lexer.cooked_and_raw_template_contents();
                    extra = match cooked {
                        None => format!(" cooked=nil rawt={}", hex(&raw)),
                        Some(cooked) => format!(" cooked={} rawt={}", u16s(&cooked), hex(&raw)),
                    };
                }
                ';' => lexer.expect_or_insert_semicolon()?,
                'x' => {
                    extra = format!(
                        " kw={},{} idkw={}",
                        lexer.is_contextual_keyword("of"),
                        lexer.is_contextual_keyword("async"),
                        lexer.is_identifier_or_keyword()
                    );
                    lexer.expect_contextual_keyword("of")?;
                }
                'e' => lexer.expect(js_lexer::TSemicolon)?,
                'U' => return Err(lexer.unexpected()),
                'Y' => return Err(lexer.syntax_error()),
                'a' | 'b' => {
                    lexer.prev_token_was_await_keyword = true;
                    lexer.await_keyword_loc = lexer.loc();
                    if op == 'a' {
                        lexer.fn_or_arrow_start_loc = Loc { start: 0 };
                    }
                    lexer.expect(js_lexer::TSemicolon)?;
                }
                _ => panic!("unknown op {op:?}"),
            }
            writeln!(transcript, "{}{}", state(op, lexer), extra).unwrap();
        }
        Ok(())
    };
    let panicked = script().is_err();

    match &lexer {
        Some(lexer) => {
            let r = lexer.range();
            writeln!(
                transcript,
                "end panic={} tok={} r={},{} all={} jsx={} frag={} runtime={} import={} smap={} nlc={} oct={}",
                panicked,
                lexer.token as u8,
                r.loc.start,
                r.len,
                ranges(&lexer.all_comments),
                span(&lexer.jsx_factory_pragma_comment, contents),
                span(&lexer.jsx_fragment_pragma_comment, contents),
                span(&lexer.jsx_runtime_pragma_comment, contents),
                span(&lexer.jsx_import_source_pragma_comment, contents),
                span(&lexer.source_mapping_url, contents),
                lexer.approximate_newline_count,
                lexer.legacy_octal_loc.start,
            )
            .unwrap();
        }
        None => writeln!(transcript, "end panic={panicked} no lexer").unwrap(),
    }

    let mut transcript = transcript.into_bytes();
    transcript.extend_from_slice(b"msgs=");
    for msg in log.done() {
        transcript.extend_from_slice(format!("[{}:{}]", msg.kind as u8, msg.id.0).as_bytes());
        transcript.extend_from_slice(&msg.to_bytes(
            &logger::OutputOptions { include_source: true, ..Default::default() },
            logger::TerminalInfo::default(),
        ));
    }
    transcript
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/js_lexer.tsv");
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut ops_seen: HashMap<char, usize> = HashMap::new();

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        *counts.entry(f[0]).or_default() += 1;

        match f[0] {
            "lex" => {
                let contents = if let Some(counts) = f[2].strip_prefix("comments:") {
                    let (n, m) = counts.split_once(':').unwrap();
                    format!("{}x{}y/*!c*/z", "/*!a*/".repeat(n.parse().unwrap()), "/*!b*/".repeat(m.parse().unwrap()))
                        .into_bytes()
                } else {
                    unhex(f[2])
                };
                for op in f[3].chars() {
                    *ops_seen.entry(op).or_default() += 1;
                }
                let actual = run(f[1], &contents, f[3]);

                // The transcripts are long, so only a hash of each one is stored
                if format!("{:016x}", fnv1a64(&actual)) != f[4] {
                    panic!(
                        "{context}: mode {} ops {:?}\nsource: {:?}\n--- actual ---\n{}\n\n\
                         To see what the Go implementation does, run:\n\n  \
                         ORACLE_TRANSCRIPT={} tools/run_oracle.sh js_lexer\n",
                        f[1],
                        f[3],
                        String::from_utf8_lossy(&contents),
                        String::from_utf8_lossy(&actual),
                        line_index + 1,
                    );
                }
            }

            "ident" => {
                let contents = unhex(f[1]);
                let loc = Loc { start: f[2].parse().unwrap() };
                let source = Source { contents: SharedBytes::from(&contents[..]), ..Default::default() };
                assert_eq!(
                    js_lexer::range_of_identifier(&source, loc).len.to_string(),
                    f[3],
                    "{context}: {:?} at {}",
                    String::from_utf8_lossy(&contents),
                    loc.start
                );
            }

            "isident" => {
                let text = unhex(f[1]);
                assert_eq!(js_ast::is_identifier(&text).to_string(), f[2], "{context}: {text:x?}");
                assert_eq!(js_ast::is_identifier_es5_and_es_next(&text).to_string(), f[3], "{context}: {text:x?}");
                assert_eq!(hex(js_ast::force_valid_identifier("", &text).as_bytes()), f[4], "{context}: {text:x?}");
                assert_eq!(hex(js_ast::force_valid_identifier("#", &text).as_bytes()), f[5], "{context}: {text:x?}");

                // The UTF-16 versions have to agree with the UTF-8 versions
                let utf16 = helpers::string_to_utf16(&text);
                if helpers::utf16_to_string(&utf16) == text {
                    assert_eq!(js_ast::is_identifier_utf16(&utf16).to_string(), f[2], "{context}: {text:x?}");
                    assert_eq!(js_ast::is_identifier_es5_and_es_next_utf16(&utf16).to_string(), f[3], "{context}");
                }
            }

            "chars" => {
                let (lo, hi): (u32, u32) = (f[1].parse().unwrap(), f[2].parse().unwrap());
                let expected: u32 = f[3].parse().unwrap();
                for code_point in lo..=hi {
                    let Some(c) = char::from_u32(code_point) else { continue };
                    let mut bits = 0;
                    if js_ast::is_identifier_start(c) {
                        bits |= 1;
                    }
                    if js_ast::is_identifier_continue(c) {
                        bits |= 2;
                    }
                    if js_ast::is_identifier_start_es5_and_es_next(c) {
                        bits |= 4;
                    }
                    if js_ast::is_identifier_continue_es5_and_es_next(c) {
                        bits |= 8;
                    }
                    if js_ast::is_whitespace(c) {
                        bits |= 16;
                    }
                    assert_eq!(bits, expected, "{context}: U+{code_point:04X}");
                }
            }

            "word" => {
                let word = String::from_utf8(unhex(f[1])).unwrap();
                let keyword = js_lexer::keywords(word.as_bytes());
                assert_eq!(keyword.map_or(0, |t| t as u8).to_string(), f[2], "{context}: {word:?}");
                assert_eq!(keyword.is_some().to_string(), f[3], "{context}: {word:?}");
                assert_eq!(js_lexer::strict_mode_reserved_words(&word).to_string(), f[4], "{context}: {word:?}");
            }

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    for (kind, minimum) in [("lex", 4000), ("ident", 3000), ("isident", 2000), ("chars", 100), ("word", 20)] {
        assert!(counts.get(kind).copied().unwrap_or(0) >= minimum, "not enough {kind:?} cases");
    }

    // Every kind of operation has to have been exercised
    for op in "NJCRTLlGgSK;xeUYab[]!ABpq".chars() {
        assert!(ops_seen.get(&op).copied().unwrap_or(0) >= 20, "not enough {op:?} operations");
    }
}
