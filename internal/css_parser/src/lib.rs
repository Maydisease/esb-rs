//! Port of esbuild's Go package "internal/css_parser".

#[cfg(test)]
#[path = "../tests/color/golden.rs"]
mod color_golden;
mod css_color_spaces;
mod css_decls;
mod css_decls_animation;
mod css_decls_border_radius;
mod css_decls_box;
mod css_decls_box_shadow;
mod css_decls_color;
mod css_decls_composes;
mod css_decls_container;
mod css_decls_font;
mod css_decls_font_family;
mod css_decls_font_weight;
mod css_decls_gradient;
mod css_decls_list_style;
mod css_decls_transform;
mod css_nesting;
mod css_parser;
mod css_parser_media;
mod css_parser_selector;
mod css_reduce_calc;

pub use css_parser::{make_dead_rule_mangler, options_from_config, parse, DeadRuleRemover, Options};
