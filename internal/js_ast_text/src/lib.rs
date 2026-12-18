//! A lossless, deterministic, line-oriented text form of a complete JavaScript
//! AST (`js_ast::AST`). Used to test the parser and printer independently
//! against the Go implementation.

mod dump;
mod load;
mod tables;

pub use dump::{dump, dump_with_import_records};
pub use load::{load, try_load, LoadError};
