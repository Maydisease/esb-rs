//! Port of esbuild's Go package "internal/css_ast".
//!
//! Use the `equal` methods for CSS equivalence. Where available, `PartialEq`
//! checks the full structure, including source locations and payload indices.
//! Note: Go's interface methods are dispatched on `R`, `MQ` and `SS`. The
//! zero value of each represents a nil interface. Go's Clone methods become
//! `arena::CloneIn` so the caller chooses the storage for the copy.

mod css_ast;
mod css_decl_table;
mod media;
mod numeric;
mod rules;
mod selectors;

pub use css_ast::*;
pub use css_decl_table::*;
pub use media::*;
pub use numeric::*;
pub use rules::*;
pub use selectors::*;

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
