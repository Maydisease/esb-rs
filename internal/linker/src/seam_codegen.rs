//! Temporary interface to the other half of internal/linker/linker.go.
use crate::types::{IntermediateOutput, LinkerContext, OutputPieceIndexKind};

impl LinkerContext<'_> {
    // TODO: Replace with computeChunks (linker.go:3875) when merging code generation.
    pub(crate) fn compute_chunks(&mut self) {
        panic!("computeChunks requires the linker code generation pass");
    }

    // TODO: Replace with generateChunksInParallel (linker.go:603) on merge.
    pub(crate) fn generate_chunks_in_parallel(
        &mut self,
        _additional_files: Vec<graph::OutputFile>,
    ) -> Vec<graph::OutputFile> {
        panic!("generateChunksInParallel requires the linker code generation pass");
    }

    // TODO: Replace with preventExportsFromBeingRenamed (linker.go:6927) on merge.
    pub(crate) fn prevent_exports_from_being_renamed(&mut self, _source_index: u32) {
        panic!("preventExportsFromBeingRenamed requires the linker code generation pass");
    }
}

// TODO: Use the sibling's joinWithPublicPath (linker.go:7271) after merging.
pub(crate) fn join_with_public_path(public_path: &[u8], mut rel_path: &[u8]) -> Vec<u8> {
    if let Some(rest) = rel_path.strip_prefix(b"./") {
        rel_path = rest;
        // Strip any amount of further no-op slashes (i.e. ".///././/x/y" => "x/y")
        while let Some(rest) = rel_path.strip_prefix(b"/").or_else(|| rel_path.strip_prefix(b"./")) {
            rel_path = rest;
        }
    }
    // Use a relative path if there is no public path
    let mut path = if public_path.is_empty() { b".".to_vec() } else { public_path.to_vec() };
    // Join with a slash
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(rel_path);
    path
}

// TODO: The sibling pass also owns linker.go:804-912. Drop this copy with the seam.
use OutputPieceIndexKind::*;

// Note: These helpers are called by the code generation half of the linker.
#[allow(dead_code)]
impl<'g> LinkerContext<'g> {
    // Given a set of output pieces (i.e. a buffer already divided into the spans
    // between import paths), substitute the final import paths in and then join
    // everything into a single byte buffer.
    pub(crate) fn substitute_final_paths(
        &self,
        output: IntermediateOutput<'g>,
        modify_path: impl Fn(&[u8]) -> Vec<u8>,
    ) -> (helpers::Joiner<'g>, Vec<sourcemap::SourceMapShift>) {
        // Optimization: If there can be no substitutions, just reuse the initial
        // joiner that was used when generating the intermediate chunk output
        // instead of creating another one and copying the whole file into it.
        let mut shift = sourcemap::SourceMapShift::default();
        let mut shifts = vec![shift];
        if output.pieces.is_empty() {
            return (output.joiner, shifts);
        }
        let mut joiner = helpers::Joiner::default();
        for piece in output.pieces {
            let mut data_offset = sourcemap::LineColumnOffset::default();
            data_offset.advance_bytes(&piece.data);
            joiner.add_bytes(piece.data);
            shift.before.add(data_offset);
            shift.after.add(data_offset);
            let (unique_key, import_path) = match piece.kind {
                OutputPieceAssetIndex => {
                    let file = self.graph.files[piece.index as usize].input_file;
                    let rel_path = self.asset_path(file);
                    (file.unique_key_for_additional_file.as_bytes(), modify_path(&rel_path))
                }
                OutputPieceChunkIndex => {
                    let chunk = &self.chunks[piece.index as usize];
                    (chunk.unique_key.as_slice(), modify_path(&chunk.final_rel_path))
                }
                OutputPieceNone => continue,
            };
            shift.before.advance_string(unique_key);
            shift.after.advance_string(&import_path);
            joiner.add_bytes(import_path);
            shifts.push(shift);
        }
        (joiner, shifts)
    }

    fn asset_path(&self, file: &graph::InputFile) -> Vec<u8> {
        let [additional] = file.additional_files.as_slice() else { panic!("Internal error") };
        let mut path = self.fs.rel(self.options.abs_output_dir.as_bytes(), &additional.abs_path).unwrap_or_default();
        // Make sure to always use forward slashes, even on Windows
        for b in &mut path {
            if *b == b'\\' {
                *b = b'/';
            }
        }
        path
    }

    pub(crate) fn accurate_final_byte_count(
        &self,
        output: &IntermediateOutput<'_>,
        chunk_final_rel_dir: &[u8],
    ) -> usize {
        let mut count = 0;
        // Note: The paths generated here must match "substituteFinalPaths" above
        for piece in &output.pieces {
            count += piece.data.len();
            match piece.kind {
                OutputPieceAssetIndex => {
                    let rel_path = self.asset_path(self.graph.files[piece.index as usize].input_file);
                    count += self.path_between_chunks(chunk_final_rel_dir, &rel_path).len();
                }
                OutputPieceChunkIndex => {
                    let chunk = &self.chunks[piece.index as usize];
                    count += self.path_between_chunks(chunk_final_rel_dir, &chunk.final_rel_path).len();
                }
                OutputPieceNone => {}
            }
        }
        count
    }

    pub(crate) fn path_between_chunks(&self, from_rel_dir: &[u8], to_rel_path: &[u8]) -> Vec<u8> {
        // Join with the public path if it has been configured
        if !self.options.public_path.is_empty() {
            return join_with_public_path(self.options.public_path.as_bytes(), to_rel_path);
        }
        // Otherwise, return a relative path
        let Some(mut path) = self.fs.rel(from_rel_dir, to_rel_path) else {
            self.log.add_error(
                None,
                Default::default(),
                format!(
                    "Cannot traverse from directory {} to chunk {}",
                    go_std::strconv::quote(from_rel_dir),
                    go_std::strconv::quote(to_rel_path)
                ),
            );
            return Vec::new();
        };
        // Make sure to always use forward slashes, even on Windows
        for b in &mut path {
            if *b == b'\\' {
                *b = b'/';
            }
        }
        // Make sure the relative path doesn't start with a name, since that could
        // be interpreted as a package path instead of a relative path
        if !path.starts_with(b"./") && !path.starts_with(b"../") {
            path.splice(..0, *b"./");
        }
        path
    }
}
