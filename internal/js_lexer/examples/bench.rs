//! Benchmark for the JS lexer. "tools/bench/js_lexer/main.go" is the same
//! benchmark for the Go implementation, and the two must be kept in sync.
//!
//! The lexer needs help from a parser to tell regular expressions and
//! template literals apart from other tokens. This uses a small heuristic for
//! that instead. It doesn't have to be right every time. It just has to make
//! both implementations do the same realistic work.
//!
//! Usage: cargo run --release -p esbuild_js_lexer --example bench -- <file.js>

use std::time::{Duration, Instant};

use config::TSOptions;
use esbuild_js_lexer::*;
use logger::{PrettyPaths, SharedBytes, Source};

fn regex_allowed(prev: T) -> bool {
    !matches!(
        prev,
        TIdentifier
            | TNumericLiteral
            | TStringLiteral
            | TBigIntegerLiteral
            | TCloseParen
            | TCloseBracket
            | TCloseBrace
            | TThis
            | TSuper
            | TTrue
            | TFalse
            | TNull
            | TNoSubstitutionTemplateLiteral
            | TTemplateTail
            | TPlusPlus
            | TMinusMinus
            | TPrivateIdentifier
    )
}

#[derive(Default, Debug)]
struct BenchResult {
    tokens: usize,
    checksum: u64,
    end: i32,
    ok: bool,
}

fn lex(source: &Source) -> BenchResult {
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let mut res = BenchResult::default();
    let mut lexer: Option<Lexer> = None;

    let run = || -> LexResult<()> {
        let lexer = lexer.insert(new_lexer(log, source, TSOptions::default())?);
        let mut prev = TEndOfFile;
        let mut braces: Vec<bool> = Vec::new();

        while lexer.token != TEndOfFile {
            let mut t = lexer.token;
            match t {
                TSlash | TSlashEquals => {
                    if regex_allowed(prev) {
                        lexer.scan_reg_exp()?;
                        t = TStringLiteral;
                    }
                }

                TOpenBrace => braces.push(false),

                TCloseBrace => {
                    if let Some(is_template) = braces.pop() {
                        if is_template {
                            lexer.rescan_close_brace_as_template_token()?;
                            t = lexer.token;
                        }
                    }
                }

                _ => {}
            }

            match t {
                TTemplateHead | TTemplateMiddle => {
                    braces.push(true);
                    res.checksum = res.checksum.wrapping_add(lexer.string_literal()?.len() as u64);
                }

                TStringLiteral | TNoSubstitutionTemplateLiteral | TTemplateTail => {
                    if lexer.token == t {
                        res.checksum = res.checksum.wrapping_add(lexer.string_literal()?.len() as u64);
                    }
                }

                TIdentifier => res.checksum = res.checksum.wrapping_add(lexer.identifier.string.len() as u64),

                TNumericLiteral => res.checksum = res.checksum.wrapping_add(lexer.number as u64),

                _ => {}
            }

            res.tokens += 1;
            res.checksum = res.checksum.wrapping_mul(31).wrapping_add(t as u64).wrapping_add(lexer.range().len as u64);
            prev = t;
            lexer.next()?;
        }
        Ok(())
    };
    res.ok = run().is_ok();
    if let Some(lexer) = &lexer {
        res.end = lexer.range().end();
    }
    res
}

fn main() {
    let path = std::env::args().nth(1).expect("usage: bench <file.js>");
    let bytes = std::fs::read(&path).unwrap();
    let source = Source {
        contents: SharedBytes::from(&bytes[..]),
        pretty_paths: PrettyPaths { abs: path.clone(), rel: path.clone() },
        ..Default::default()
    };

    let mut times: Vec<Duration> = Vec::new();
    let mut res = BenchResult::default();
    for _ in 0..30 {
        let start = Instant::now();
        res = lex(&source);
        times.push(start.elapsed());
    }
    times.sort();
    let mb = bytes.len() as f64 / (1024.0 * 1024.0);
    println!("tokens={} checksum={} end={}/{} ok={}", res.tokens, res.checksum, res.end, bytes.len(), res.ok);
    println!(
        "min={:.2}ms median={:.2}ms ({:.0} MB/s at min)",
        times[0].as_micros() as f64 / 1000.0,
        times[times.len() / 2].as_micros() as f64 / 1000.0,
        mb / times[0].as_secs_f64()
    );
}
