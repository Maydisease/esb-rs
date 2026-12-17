use arena::Arena;
use esbuild_js_ast_text::{dump, load};

fn unescape_dump(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next().expect("dangling backslash in golden TSV") {
                '\\' => out.push('\\'),
                'n' => out.push('\n'),
                other => panic!("unexpected escape \\{other} in golden TSV"),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[test]
fn golden_round_trip() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/js_ast_text.tsv");
    let data = std::fs::read_to_string(path).expect("failed to read golden/js_ast_text.tsv");
    let mut count = 0usize;
    for (line_idx, line) in data.lines().enumerate() {
        let mut cols = line.split('\t');
        let opts = cols.next().expect("missing options column");
        let _source_hex = cols.next().expect("missing source column");
        let dump_escaped = cols.next().expect("missing dump column");
        assert!(cols.next().is_none(), "extra TSV column on line {}", line_idx + 1);

        let expected = unescape_dump(dump_escaped);
        let arena = Arena::new();
        let tree = load(&expected, arena.alloc());
        let actual = dump(&tree);
        if actual != expected {
            // Find the first differing line for a helpful failure message
            let exp_lines: Vec<&str> = expected.lines().collect();
            let act_lines: Vec<&str> = actual.lines().collect();
            let mut diff_msg = format!("round-trip mismatch on golden case {} (opts={opts}):\n", line_idx + 1);
            for (i, (e, a)) in exp_lines.iter().zip(act_lines.iter()).enumerate() {
                if e != a {
                    diff_msg
                        .push_str(&format!("first diff at line {}:\n  expected: {e:?}\n  actual:   {a:?}\n", i + 1));
                    break;
                }
            }
            if exp_lines.len() != act_lines.len() {
                diff_msg.push_str(&format!(
                    "line counts differ: expected {}, actual {}\n",
                    exp_lines.len(),
                    act_lines.len()
                ));
            }
            panic!("{diff_msg}");
        }
        count += 1;
    }
    assert!(count >= 5000, "expected at least 5000 golden cases, found {count}");
}
