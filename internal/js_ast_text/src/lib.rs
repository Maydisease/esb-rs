//! A lossless, deterministic, line-oriented text form of a complete JavaScript
//! AST (`js_ast::AST`). Used to test the parser and printer independently
//! against the Go implementation.

mod dump;
mod load;
mod tables;

pub use dump::dump;
pub use load::{load, try_load, LoadError};
