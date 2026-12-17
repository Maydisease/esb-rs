//! Benchmark for the JS parser. "tools/bench/js_parser/main.go" is the same
//! benchmark for the Go implementation, and the two must be kept in sync.
//!
//! Usage: cargo run --release -p esbuild_js_parser --example bench -- <file.js>

use std::collections::HashMap;
use std::time::{Duration, Instant};

use arena::Arena;
use esbuild_js_parser::{options_from_config, parse};
use logger::{PrettyPaths, Source};

fn checksum(text: &[u8]) -> u64 {
    // FNV-1a 64-bit matching Go's hash/fnv.New64a
    text.iter().fold(0xcbf29ce484222325, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(file), None) = (args.next(), args.next()) else {
        eprintln!("usage: bench <file.js>");
        std::process::exit(1);
    };
    let source = Source {
        contents: std::fs::read(&file).unwrap().into(),
        pretty_paths: PrettyPaths { abs: file.clone(), rel: file },
        ..Default::default()
    };
    let cases = [
        ("default", config::Options::default()),
        ("minify_syntax", config::Options { minify_syntax: true, ..Default::default() }),
        (
            "es2017",
            config::Options {
                original_target_env: "es2017".into(),
                unsupported_js_features: compat::unsupported_js_features(&HashMap::from([(
                    compat::ES,
                    compat::Semver { parts: vec![2017], ..Default::default() },
                )])),
                ..Default::default()
            },
        ),
    ];

    const RUNS: usize = 30;
    for (name, config) in &cases {
        let mut times = Vec::<Duration>::with_capacity(RUNS);
        for i in 0..RUNS {
            // Note: Each tree has its own arena, dropped outside the timed region.
            let arena = Arena::new();
            let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
            let options = options_from_config(config);
            let start = Instant::now();
            let (tree, ok) = parse(arena.alloc(), log.clone(), &source, options);
            times.push(start.elapsed());
            if !ok || log.has_errors() {
                for msg in log.done() {
                    eprint!("{}", msg.string(&logger::OutputOptions::default(), logger::TerminalInfo::default()));
                }
                std::process::exit(1);
            }

            // Hash the last complete AST outside the timed region.
            if i == RUNS - 1 {
                let sum = checksum(js_ast_text::dump(&tree).as_bytes());
                let stmts: usize = tree.parts.iter().map(|part| part.stmts.len()).sum();
                times.sort();
                let median = (times[RUNS / 2 - 1] + times[RUNS / 2]) / 2;
                println!(
                    "{name:<16} symbols={} parts={} stmts={stmts} imports={} checksum={sum:016x} min={:.2}ms median={:.2}ms",
                    tree.symbols.len(),
                    tree.parts.len(),
                    tree.import_records.len(),
                    times[0].as_micros() as f64 / 1000.0,
                    median.as_micros() as f64 / 1000.0,
                );
            }
        }
    }
}
