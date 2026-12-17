// Note: js_ast_text depends on this crate. Reuse its test codec directly
// here so js_ast does not have to depend on the codec in turn.
extern crate esbuild_js_ast as js_ast;
#[path = "../../js_ast_text/src/dump.rs"]
mod dump;
#[path = "../../js_ast_text/src/load.rs"]
mod load;
#[path = "../../js_ast_text/src/tables.rs"]
mod tables;

use arena::{Arena, CloneIn};

#[test]
fn clone_every_golden_tree() {
    let data =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../js_ast_text/tests/golden/js_ast_text.tsv"))
            .unwrap();
    let mut count = 0;
    for (index, line) in data.lines().enumerate() {
        let mut chars = line.split('\t').nth(2).unwrap().chars();
        let mut expected = String::new();
        while let Some(c) = chars.next() {
            expected.push(if c == '\\' {
                match chars.next().unwrap() {
                    'n' => '\n',
                    '\\' => '\\',
                    escape => panic!("bad escape {escape}"),
                }
            } else {
                c
            });
        }
        let original = Arena::new();
        let scratch = Arena::new();
        let mut tree = load::load(&expected, original.alloc());
        // Note: keep the file metadata and replace every owned tree with
        // a copy in a different arena, dropping the original nodes.
        for part in &mut tree.parts {
            part.stmts = part.stmts.clone_in(scratch.alloc());
        }
        tree.manifest_for_yarn_pnp = tree.manifest_for_yarn_pnp.clone_in(scratch.alloc());
        assert_eq!(dump::dump(&tree), expected, "js_ast_text case {}", index + 1);
        count += 1;
    }
    assert!(count >= 5000);
}
