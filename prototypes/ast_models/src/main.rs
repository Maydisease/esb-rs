//! See "lib.rs" for what this is.
//!
//! Usage: tools/run_ast_models.sh bench/data/typescript.js

fn main() {
    let path = std::env::args().nth(1).expect("usage: ast_models <file.js>");
    let bytes = std::fs::read(&path).unwrap();
    print!("{}", ast_models::run_all(&bytes));
}
