//! Temporary graph-pass calls. Remove this module when merging the graph worktree.
#![allow(dead_code)]
use crate::types::*;

impl<'g> LinkerContext<'g> {
    // TODO: linker.go:3329 findImportedCSSFilesInJSOrder (linker_graph_pass).
    pub(crate) fn find_imported_css_files_in_js_order(&self, _entry_point: u32) -> Vec<u32> {
        vec![]
    }
    // TODO: linker.go:3411 findImportedFilesInCSSOrder (linker_graph_pass).
    pub(crate) fn find_imported_files_in_css_order(&self, entry_points: &[u32]) -> Vec<CSSImportOrder<'g>> {
        entry_points
            .iter()
            .map(|&source_index| CSSImportOrder {
                source_index,
                kind: CSSImportKind::CSSImportSourceIndex,
                ..Default::default()
            })
            .collect()
    }
    // TODO: linker.go:913 computeCrossChunkDependencies (linker_graph_pass).
    pub(crate) fn compute_cross_chunk_dependencies(&mut self) {}
    // TODO: linker.go:560 enforceNoCyclicChunkImports (linker_graph_pass).
    pub(crate) fn enforce_no_cyclic_chunk_imports(&self) {}
    // TODO: linker.go:3285 isExternalDynamicImport (linker_graph_pass).
    pub(crate) fn is_external_dynamic_import(&self, record: &ast::ImportRecord, source_index: u32) -> bool {
        self.options.code_splitting
            && record.kind == ast::ImportDynamic
            && self.graph.files[record.source_index.get_index() as usize].is_entry_point()
            && record.source_index.get_index() != source_index
    }
}
