//! Port of esbuild's "internal/graph/input.go".

// The code in this file mainly represents data that passes from the scan phase
// to the compile phase of the bundler. There is currently one exception: the
// "meta" member of the JavaScript file representation. That could have been
// stored separately but is stored together for convenience and to avoid an
// extra level of indirection. Instead it's kept in a separate type to keep
// things organized.

use go_std::FxHashMap as HashMap;
use std::sync::Arc;

use crate::JSReprMeta;

#[derive(Clone, Default, Debug)]
pub struct InputFile {
    pub repr: InputFileRepr,
    pub input_source_map: Option<Arc<sourcemap::SourceMap>>,

    // If this file ends up being used in the bundle, these are additional files
    // that must be written to the output directory. It's used by the "file" and
    // "copy" loaders.
    pub additional_files: Vec<OutputFile>,
    pub unique_key_for_additional_file: String,

    pub side_effects: SideEffects,
    pub source: Arc<logger::Source>,
    pub loader: config::Loader,

    pub omit_from_source_maps_and_metafile: bool,
}

#[derive(Clone, Default, Debug)]
pub struct OutputFile {
    // If "AbsMetadataFile" is present, this will be filled out with information
    // about this file in JSON format. This is a partial JSON file that will be
    // fully assembled later.
    pub json_metadata_chunk: String,

    pub abs_path: Vec<u8>,
    pub contents: Vec<u8>,
    pub is_executable: bool,
    pub can_be_merged: bool,
}

#[derive(Clone, Default, Debug)]
pub struct SideEffects {
    // This is optional additional information for use in error messages
    pub data: Option<Arc<resolver::SideEffectsData>>,
    pub kind: SideEffectsKind,
}

pub use SideEffectsKind::*;

#[allow(non_camel_case_types)]
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum SideEffectsKind {
    // The default value conservatively considers all files to have side effects.
    #[default]
    HasSideEffects,

    // This file was listed as not having side effects by a "package.json"
    // file in one of our containing directories with a "sideEffects" field.
    NoSideEffects_PackageJSON,

    // This file is considered to have no side effects because the AST was empty
    // after parsing finished. This should be the case for ".d.ts" files.
    NoSideEffects_EmptyAST,

    // This file was loaded using a data-oriented loader (e.g. "text") that is
    // known to not have side effects.
    NoSideEffects_PureData,

    // Same as above but it came from a plugin. We don't want to warn about
    // unused imports to these files since running the plugin is a side effect.
    // Removing the import would not call the plugin which is observable.
    NoSideEffects_PureData_FromPlugin,
}

// Note: Go uses the same interface for the scan and link phases. A scan owns
// frozen trees. Each linker borrows those trees and owns the fields it changes.
#[derive(Clone, Default, Debug)]
pub enum InputFileRepr {
    JS(InputJSRepr),
    CSS(InputCSSRepr),
    Copy(CopyRepr),
    #[default]
    None,
}

impl InputFileRepr {
    pub fn import_records(&self) -> Option<&[ast::ImportRecord]> {
        match self {
            Self::JS(repr) => Some(repr.import_records()),
            Self::CSS(repr) => Some(repr.import_records()),
            Self::Copy(_) | Self::None => None,
        }
    }
}

#[derive(Default, Debug)]
pub enum LinkerRepr<'g> {
    JS(Box<LinkerJSRepr<'g>>),
    CSS(Box<LinkerCSSRepr<'g>>),
    Copy(CopyRepr),
    #[default]
    None,
}

impl LinkerRepr<'_> {
    pub fn import_records(&self) -> Option<&[ast::ImportRecord]> {
        match self {
            Self::JS(repr) => Some(&repr.import_records),
            Self::CSS(repr) => Some(&repr.import_records),
            Self::Copy(_) | Self::None => None,
        }
    }

    pub fn import_records_mut(&mut self) -> Option<&mut Vec<ast::ImportRecord>> {
        match self {
            Self::JS(repr) => Some(&mut repr.import_records),
            Self::CSS(repr) => Some(&mut repr.import_records),
            Self::Copy(_) | Self::None => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct InputJSRepr {
    pub ast: Arc<arena::Frozen<cache::CachedJS>>,

    // Note: Resolved import records installed by the bundler without cloning
    // the immutable cached AST. When `None`, `ast.get().import_records` is used.
    pub import_records: Option<Arc<[ast::ImportRecord]>>,

    // If present, this is the CSS file that this JavaScript stub corresponds to.
    // A JavaScript stub is automatically generated for a CSS file when it's
    // imported from a JavaScript file.
    pub css_source_index: ast::Index32,
}

impl InputJSRepr {
    pub fn import_records(&self) -> &[ast::ImportRecord] {
        self.import_records.as_deref().unwrap_or(&self.ast.get().import_records)
    }
}

#[derive(Debug)]
pub struct LinkerJSRepr<'g> {
    pub meta: JSReprMeta<'g>,
    pub ast: &'g js_ast::AST<'g>,
    pub css_source_index: ast::Index32,

    // Note: Read these fields here instead of on the immutable parser AST.
    // The mutable symbols are in LinkerGraph.symbols.
    pub parts: Vec<LinkerPart<'g>>,
    pub import_records: Vec<ast::ImportRecord>,
    pub named_imports: HashMap<ast::Ref, js_ast::NamedImport<'g>>,
    pub module_scope_generated: Vec<ast::Ref>,
    pub exports_kind: js_ast::ExportsKind,
    pub uses_exports_ref: bool,
    pub uses_module_ref: bool,
}

// Note: The statements are borrowed from the parser or from a list built
// with the linker's Alloc and kept alive by the caller for this link. Lazy
// exports can replace the slice without changing any cached statements.
#[derive(Default, Debug)]
pub struct LinkerPart<'g> {
    pub stmts: &'g [js_ast::Stmt<'g>],
    pub scopes: Vec<js_ast::ScopeId>,
    pub import_record_indices: Vec<u32>,
    pub declared_symbols: Vec<js_ast::DeclaredSymbol>,
    pub symbol_uses: HashMap<ast::Ref, js_ast::SymbolUse>,
    pub symbol_call_uses: HashMap<ast::Ref, js_ast::SymbolCallUse>,
    pub import_symbol_property_uses: HashMap<ast::Ref, HashMap<&'g [u8], js_ast::SymbolUse>>,
    pub dependencies: Vec<js_ast::Dependency>,
    pub can_be_removed_if_unused: bool,
    pub force_tree_shaking: bool,
    pub is_live: bool,
}

impl LinkerJSRepr<'_> {
    pub fn top_level_symbol_to_parts(&self, r: ast::Ref) -> &[u32] {
        // Overlay the mutable map from the linker
        if let Some(parts) = self.meta.top_level_symbol_to_parts_overlay.get(&r) {
            return parts;
        }

        // Fall back to the immutable map from the parser
        self.ast.top_level_symbol_to_parts_from_parser.get(&r).map_or(&[], Vec::as_slice)
    }
}

#[derive(Clone, Debug)]
pub struct InputCSSRepr {
    pub ast: Arc<arena::Frozen<cache::CachedCSS>>,

    // Note: Resolved import records installed by the bundler without cloning
    // the immutable cached AST. When `None`, `ast.get().import_records` is used.
    pub import_records: Option<Arc<[ast::ImportRecord]>>,

    // If present, this is the JavaScript stub corresponding to this CSS file.
    // A JavaScript stub is automatically generated for a CSS file when it's
    // imported from a JavaScript file.
    pub js_source_index: ast::Index32,
}

impl InputCSSRepr {
    pub fn import_records(&self) -> &[ast::ImportRecord] {
        self.import_records.as_deref().unwrap_or(&self.ast.get().import_records)
    }
}

#[derive(Debug)]
pub struct LinkerCSSRepr<'g> {
    pub ast: &'g css_ast::AST<'g>,
    pub js_source_index: ast::Index32,
    pub import_records: Vec<ast::ImportRecord>,
}

#[derive(Clone, Default, Debug)]
pub struct CopyRepr {
    // The URL that replaces the contents of any import record paths for this file
    pub url_for_code: Vec<u8>,
}
