//! Port of esbuild's Go package "internal/css_parser".

#[cfg(test)]
#[path = "../tests/color/golden.rs"]
mod color_golden;
#[allow(dead_code)] // Called by the declaration pass once css_decls.go is merged.
mod css_color_spaces;
#[allow(dead_code)] // Called by the declaration pass once css_decls.go is merged.
mod css_decls_color;
#[allow(dead_code)] // Called by the declaration pass once css_decls.go is merged.
mod css_decls_gradient;
mod css_nesting;
mod css_parser;
mod css_parser_media;
mod css_parser_selector;
mod decls_seam;
#[allow(dead_code)]
mod seam_color;

pub use css_parser::{make_dead_rule_mangler, options_from_config, parse, DeadRuleRemover, Options};
