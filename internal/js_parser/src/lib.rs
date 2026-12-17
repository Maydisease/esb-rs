//! Port of esbuild's parsers in "internal/js_parser".

mod global_name_parser;
mod js_parser;
mod json_parser;
mod sourcemap_parser;

pub use global_name_parser::*;
pub use js_parser::*;
pub use json_parser::*;
pub use sourcemap_parser::*;
