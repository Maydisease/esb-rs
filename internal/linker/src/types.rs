//! Shared linker data structures from "internal/linker/linker.go".
#![allow(dead_code, clippy::enum_variant_names, clippy::upper_case_acronyms)]

use go_std::FxHashMap as HashMap;
use std::sync::Arc;

pub(crate) struct LinkerContext<'g, 'o> {
    pub(crate) alloc: arena::Alloc<'g>,
    pub(crate) options: &'g config::Options<'o>,
    pub(crate) timer: &'g mut helpers::Timer,
    pub(crate) log: logger::Log,
    pub(crate) fs: Arc<dyn fs::FS>,
    pub(crate) res: &'g resolver::Resolver,
    pub(crate) graph: graph::LinkerGraph<'g>,
    pub(crate) chunks: Vec<ChunkInfo<'g>>,

    // This helps avoid an infinite loop when matching imports to exports
    pub(crate) cycle_detector: Vec<ImportTracker>,

    // This represents the parallel computation of source map related data.
    // Calling this will block until the computation is done. The resulting value
    // is shared between threads and must be treated as immutable.
    pub(crate) data_for_source_maps: &'g (dyn Fn() -> Arc<[bundler::DataForSourceMap]> + Send + Sync),

    // This is passed to us from the bundling phase
    pub(crate) unique_key_prefix: String,
    pub(crate) unique_key_prefix_bytes: Vec<u8>,

    // Property mangling results go here
    pub(crate) mangled_props: HashMap<ast::Ref, &'g [u8]>,

    // We may need to refer to the CommonJS "module" symbol for exports
    pub(crate) unbound_module_ref: ast::Ref,

    // We may need to refer to the "__esm" and/or "__commonJS" runtime symbols
    pub(crate) cjs_runtime_ref: ast::Ref,
    pub(crate) esm_runtime_ref: ast::Ref,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct PartRange {
    pub(crate) source_index: u32,
    pub(crate) part_index_begin: u32,
    pub(crate) part_index_end: u32,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct ImportTracker {
    pub(crate) source_index: u32,
    pub(crate) name_loc: logger::Loc,
    pub(crate) import_ref: ast::Ref,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct CrossChunkImportItem {
    pub(crate) export_alias: String,
    pub(crate) r#ref: ast::Ref,
}

pub(crate) struct ChunkInfo<'g> {
    // This is a random string and is used to represent the output path of this
    // chunk before the final output path has been computed.
    pub(crate) unique_key: Vec<u8>,

    pub(crate) files_with_parts_in_chunk: HashMap<u32, bool>,
    pub(crate) entry_bits: helpers::BitSet,

    // For code splitting
    pub(crate) cross_chunk_imports: Vec<ChunkImport>,

    // This is the representation-specific information
    pub(crate) chunk_repr: ChunkRepr<'g>,

    // This is the final path of this chunk relative to the output directory, but
    // without the substitution of the final hash (since it hasn't been computed).
    pub(crate) final_template: Vec<config::PathTemplate>,

    // This is the final path of this chunk relative to the output directory. It
    // is the substitution of the final hash into "finalTemplate".
    pub(crate) final_rel_path: Vec<u8>,

    // If non-empty, this chunk needs to generate an external legal comments file.
    pub(crate) external_legal_comments: Vec<u8>,

    // Isolated hash for this chunk before merging transitive dependencies.
    pub(crate) isolated_hash: Vec<u8>,

    // Other fields relating to the output file for this chunk
    pub(crate) json_metadata_chunk_callback: Option<Box<dyn FnOnce(usize) -> helpers::Joiner<'g> + Send + 'g>>,
    pub(crate) output_source_map: sourcemap::SourceMapPieces,

    // When this chunk is initially generated in isolation, the output pieces
    // will contain slices of the output with the unique keys of other chunks
    // omitted.
    pub(crate) intermediate_output: IntermediateOutput<'g>,

    // This information is only useful if "isEntryPoint" is true
    pub(crate) entry_point_bit: usize,
    pub(crate) source_index: u32,
    pub(crate) is_entry_point: bool,

    pub(crate) is_executable: bool,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct ChunkImport {
    pub(crate) chunk_index: u32,
    pub(crate) import_kind: ast::ImportKind,
}

#[repr(u8)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum OutputPieceIndexKind {
    #[default]
    OutputPieceNone,
    OutputPieceAssetIndex,
    OutputPieceChunkIndex,
}

#[derive(Clone, Default, Debug)]
pub(crate) struct OutputPiece {
    pub(crate) data: Vec<u8>,
    pub(crate) index: u32,
    pub(crate) kind: OutputPieceIndexKind,
}

#[derive(Default)]
pub(crate) struct IntermediateOutput<'g> {
    pub(crate) pieces: Vec<OutputPiece>,
    pub(crate) joiner: helpers::Joiner<'g>,
}

pub(crate) enum ChunkRepr<'g> {
    JS(Box<ChunkReprJS<'g>>),
    CSS(Box<ChunkReprCSS<'g>>),
}

#[derive(Default)]
pub(crate) struct ChunkReprJS<'g> {
    pub(crate) files_in_chunk_in_order: Vec<u32>,
    pub(crate) parts_in_chunk_in_order: Vec<PartRange>,

    // For code splitting
    pub(crate) exports_to_other_chunks: HashMap<ast::Ref, String>,
    pub(crate) imports_from_other_chunks: HashMap<u32, Vec<CrossChunkImportItem>>,
    pub(crate) cross_chunk_prefix_stmts: Vec<js_ast::Stmt<'g>>,
    pub(crate) cross_chunk_suffix_stmts: Vec<js_ast::Stmt<'g>>,

    pub(crate) css_chunk_index: u32,
    pub(crate) has_css_chunk: bool,
}

#[derive(Default)]
pub(crate) struct ChunkReprCSS<'g> {
    pub(crate) imports_in_chunk_in_order: Vec<CSSImportOrder<'g>>,
}

#[repr(u8)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) enum CSSImportKind {
    #[default]
    CSSImportNone,
    CSSImportSourceIndex,
    CSSImportExternalPath,
    CSSImportLayers,
}

#[derive(Default)]
pub(crate) struct CSSImportOrder<'g> {
    pub(crate) conditions: Vec<css_ast::ImportConditions<'g>>,
    pub(crate) condition_import_records: Vec<ast::ImportRecord>,

    pub(crate) layers: Vec<Vec<&'g [u8]>>,
    pub(crate) external_path: logger::Path,
    pub(crate) source_index: u32,

    pub(crate) kind: CSSImportKind,
}

pub(crate) struct ExternalImportCSS<'g> {
    pub(crate) path: logger::Path,
    pub(crate) conditions: Vec<css_ast::ImportConditions<'g>>,
    pub(crate) condition_import_records: Vec<ast::ImportRecord>,
}
