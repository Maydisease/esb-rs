//! Port of esbuild's Go package "internal/css_parser".

mod css_nesting;
mod css_parser;
mod css_parser_media;
mod css_parser_selector;
mod decls_seam;

pub use css_parser::{make_dead_rule_mangler, options_from_config, parse, DeadRuleRemover, Options};
