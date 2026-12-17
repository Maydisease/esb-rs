//! Benchmark for the JS printer. "tools/bench/js_printer/main.go" is the same
//! benchmark for the Go implementation, and the two must be kept in sync.
//!
//! Usage: cargo run --release -p esbuild_js_printer --example bench -- <file.js> <ast.txt>

use std::time::{Duration, Instant};

use arena::Arena;
use esbuild_js_printer::{print, Options};

fn checksum(js: &[u8], sm: &[u8]) -> u64 {
    // FNV-1a 64-bit matching Go's hash/fnv.New64a
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in js {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h ^= 0;
    h = h.wrapping_mul(0x100000001b3);
    for &b in sm {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn main() {
    let mut args = std::env::args().skip(1);
    let file = args.next().expect("usage: bench <file.js> <ast.txt>");
    let ast_path = args.next().expect("usage: bench <file.js> <ast.txt>");
    let source_bytes = std::fs::read(&file).unwrap();
    let ast_text = std::fs::read_to_string(&ast_path).unwrap();

    let arena = Arena::new();
    let mut tree = js_ast_text::load(&ast_text, arena.alloc());
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = std::mem::take(&mut tree.symbols);
    let r = renamer::new_no_op_renamer(&symbols);
    let line_offset_tables = sourcemap::generate_line_offset_tables(&source_bytes, tree.approximate_line_count);

    let cases: [(&str, bool, bool); 3] =
        [("default", false, false), ("minify_whitespace", true, false), ("minify_whitespace+sourcemap", true, true)];

    const RUNS: usize = 30;
    for (name, minify_whitespace, with_sm) in cases {
        let mut times: Vec<Duration> = Vec::with_capacity(RUNS);
        let mut last_js = Vec::new();
        let mut last_sm = Vec::new();
        for _ in 0..RUNS {
            let options = Options {
                minify_whitespace,
                source_map: if with_sm { config::SourceMapLinkedWithComment } else { config::SourceMapNone },
                add_source_mappings: with_sm,
                line_offset_tables: if with_sm { &line_offset_tables } else { &[] },
                ..Default::default()
            };
            let start = Instant::now();
            let res = print(&tree, &symbols, &r, options);
            times.push(start.elapsed());
            last_js = res.js;
            last_sm = res.source_map_chunk.buffer.data;
        }
        times.sort();
        let sum = checksum(&last_js, &last_sm);
        let mb = last_js.len() as f64 / (1024.0 * 1024.0);
        println!(
            "{name:<28} js={} sm={} checksum={sum:016x} min={:.2}ms median={:.2}ms ({:.0} MB/s at min)",
            last_js.len(),
            last_sm.len(),
            times[0].as_micros() as f64 / 1000.0,
            times[times.len() / 2].as_micros() as f64 / 1000.0,
            mb / times[0].as_secs_f64()
        );
    }
}
