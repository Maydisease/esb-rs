//! Port of esbuild's Go package "internal/css_ast".
//!
//! TODO: Only "css_decl_table.go" has been ported so far (the "compat"
//! package depends on it). "css_ast.go" itself is still to come.

mod css_decl_table;

pub use css_decl_table::*;

// Go constants are package-level names (e.g. "css_ast.DColor"). Enum variants
// keep their Go names and are re-exported here so that they can be referred
// to the same way (e.g. "css_ast::DColor").
pub use D::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_declarations() {
        assert_eq!(known_declaration("color"), Some(DColor));
        assert_eq!(known_declaration("z-index"), Some(DZIndex));
        assert_eq!(known_declaration("Color"), None);
        assert_eq!(known_declaration(""), None);
        assert_eq!(DUnknown as u16, 0);
        assert_eq!(D::default(), DUnknown);

        // The table and the lookup function are generated from the same data
        for (i, &(name, d)) in KNOWN_DECLARATIONS.iter().enumerate() {
            assert_eq!(known_declaration(name), Some(d));
            assert_eq!(d as usize, i + 1);
        }
    }

    #[test]
    fn typos() {
        assert_eq!(maybe_correct_declaration_typo("backgroud"), Some("background"));
        assert_eq!(maybe_correct_declaration_typo("colr"), Some("color"));
        assert_eq!(maybe_correct_declaration_typo("--colr"), None);
        assert_eq!(maybe_correct_declaration_typo("definitely-not-a-property"), None);
    }
}
