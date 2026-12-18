//! Chunk generation, import-path substitution and hashing from linker.go.
#![allow(dead_code)]
use crate::linker_codegen_js::PrintContext;
use crate::types::*;
use go_std::{FxHashMap as HashMap, FxHashSet as HashSet};
use helpers::Joiner;
use OutputPieceIndexKind::*;

impl Default for ChunkInfo<'_> {
    fn default() -> Self {
        Self {
            unique_key: vec![],
            files_with_parts_in_chunk: HashMap::default(),
            entry_bits: Default::default(),
            cross_chunk_imports: vec![],
            chunk_repr: ChunkRepr::JS(Box::default()),
            final_template: vec![],
            final_rel_path: vec![],
            external_legal_comments: vec![],
            isolated_hash: vec![],
            json_metadata_chunk_callback: None,
            output_source_map: Default::default(),
            intermediate_output: Default::default(),
            entry_point_bit: 0,
            source_index: 0,
            is_entry_point: false,
            is_executable: false,
        }
    }
}

pub(crate) struct LegalCommentEntry {
    pub(crate) source_index: u32,
    pub(crate) comments: Vec<Vec<u8>>,
}

// Note: A callback stored in a chunk cannot borrow the context that owns it.
// Keep its inputs until all final paths are known, then finish it in the output job.
pub(crate) struct ChunkMetadata<'g> {
    pub(crate) prefix: Joiner<'g>,
    pub(crate) inputs: Vec<(u32, Vec<IntermediateOutput<'g>>)>,
    pub(crate) has_results: bool,
}

// Note: Only immutable path data is shared with final output workers. In
// particular they don't borrow the arena or other chunks' FnOnce callbacks.
pub(crate) struct FinalPaths<'a, 'g, 'o> {
    fs: &'a dyn fs::FS,
    log: &'a logger::Log,
    options: &'a config::Options<'o>,
    files: &'a [graph::LinkerFile<'g>],
    chunks: Vec<(&'a [u8], &'a [u8])>,
    prefix: &'a str,
}

fn forward_slashes(mut path: Vec<u8>) -> Vec<u8> {
    for c in &mut path {
        if *c == b'\\' {
            *c = b'/';
        }
    }
    path
}

fn asset_path(fs: &dyn fs::FS, out_dir: &[u8], file: &graph::InputFile) -> Vec<u8> {
    let [asset] = &*file.additional_files else { panic!("Internal error") };
    // Make sure to always use forward slashes, even on Windows
    forward_slashes(fs.rel(out_dir, &asset.abs_path).unwrap_or_default())
}

impl FinalPaths<'_, '_, '_> {
    fn import_path(&self, piece: &OutputPiece, modify_path: &impl Fn(&[u8]) -> Vec<u8>) -> Option<(&[u8], Vec<u8>)> {
        match piece.kind {
            OutputPieceAssetIndex => {
                let file = self.files[piece.index as usize].input_file;
                let rel = asset_path(self.fs, self.options.abs_output_dir.as_bytes(), file);
                Some((file.unique_key_for_additional_file.as_bytes(), modify_path(&rel)))
            }
            OutputPieceChunkIndex => {
                let (key, rel) = self.chunks[piece.index as usize];
                Some((key, modify_path(rel)))
            }
            OutputPieceNone => None,
        }
    }

    // Given a set of output pieces (i.e. a buffer already divided into the spans
    // between import paths), substitute the final import paths in and then join
    // everything into a single byte buffer.
    pub(crate) fn substitute_final_paths<'g>(
        &self,
        output: IntermediateOutput<'g>,
        modify_path: impl Fn(&[u8]) -> Vec<u8>,
    ) -> (Joiner<'g>, Vec<sourcemap::SourceMapShift>) {
        // Optimization: If there can be no substitutions, just reuse the initial
        // joiner that was used when generating the intermediate chunk output
        // instead of creating another one and copying the whole file into it.
        if output.pieces.is_empty() {
            return (output.joiner, vec![Default::default()]);
        }
        let mut j = Joiner::default();
        let mut shift = sourcemap::SourceMapShift::default();
        let mut shifts = Vec::with_capacity(output.pieces.len());
        shifts.push(shift);
        for piece in output.pieces {
            let mut offset = sourcemap::LineColumnOffset::default();
            offset.advance_bytes(&piece.data);
            shift.before.add(offset);
            shift.after.add(offset);
            let path = self.import_path(&piece, &modify_path);
            j.add_bytes(piece.data);
            if let Some((key, path)) = path {
                shift.before.advance_string(key);
                shift.after.advance_string(&path);
                j.add_bytes(path);
                shifts.push(shift);
            }
        }
        (j, shifts)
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
            if let Some((_, path)) = self.import_path(piece, &|p| self.path_between_chunks(chunk_final_rel_dir, p)) {
                count += path.len();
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
        let Some(rel_path) = self.fs.rel(from_rel_dir, to_rel_path) else {
            self.log.add_error(
                None,
                Default::default(),
                format!(
                    "Cannot traverse from directory {} to chunk {}",
                    go_std::strconv::quote(from_rel_dir),
                    go_std::strconv::quote(to_rel_path)
                ),
            );
            return vec![];
        };
        // Make sure to always use forward slashes, even on Windows
        let rel_path = forward_slashes(rel_path);
        // Make sure the relative path doesn't start with a name, since that could
        // be interpreted as a package path instead of a relative path
        if !rel_path.starts_with(b"./") && !rel_path.starts_with(b"../") {
            return [b"./".as_slice(), &rel_path].concat();
        }
        rel_path
    }
}

impl<'g, 'o> LinkerContext<'g, 'o> {
    pub(crate) fn final_paths(&self) -> FinalPaths<'_, 'g, 'o> {
        FinalPaths {
            fs: self.fs.as_ref(),
            log: &self.log,
            options: self.options,
            files: &self.graph.files,
            chunks: self.chunks.iter().map(|c| (c.unique_key.as_slice(), c.final_rel_path.as_slice())).collect(),
            prefix: &self.unique_key_prefix,
        }
    }
}
impl<'g> PrintContext<'_, 'g, '_> {
    pub(crate) fn break_joiner_into_pieces(&self, j: Joiner<'g>) -> IntermediateOutput<'g> {
        // Optimization: If there can be no substitutions, just reuse the initial
        // joiner that was used when generating the intermediate chunk output
        // instead of creating another one and copying the whole file into it.
        if !j.contains(self.unique_key_prefix, self.unique_key_prefix_bytes) {
            return IntermediateOutput { joiner: j, ..Default::default() };
        }
        self.break_output_into_pieces(&j.done())
    }
    pub(crate) fn break_output_into_pieces(&self, output: &[u8]) -> IntermediateOutput<'g> {
        break_output_into_pieces(output, self.unique_key_prefix_bytes, self.graph.files.len(), self.chunk_keys.len())
    }

    // Recover from a panic by logging it as an internal error instead of crashing.
    // Note: wasm32 has no unwinder. Fallible user input is handled by the
    // parsers and printers before reaching this internal invariant guard.
    pub(crate) fn recover_internal_error<T>(&self, source_index: u32, run: impl FnOnce() -> T) -> Result<T, ()> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).map_err(|payload| {
                let error = payload
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| payload.downcast_ref::<&str>().copied())
                    .unwrap_or("Internal error");
                self.report_internal_error(source_index, error);
            })
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = source_index;
            Ok(run())
        }
    }

    pub(crate) fn report_internal_error(&self, source_index: u32, error: &str) {
        let mut text = format!("panic: {error}");
        if source_index != runtime::SOURCE_INDEX {
            let path = self.graph.files[source_index as usize]
                .input_file
                .source
                .pretty_paths
                .select(self.options.log_path_style);
            text.push_str(&format!(" (while printing {})", go_std::strconv::quote(path.as_bytes())));
        }
        self.log.add_error_with_notes(
            None,
            Default::default(),
            text,
            vec![logger::MsgData { text: helpers::pretty_printed_stack(), ..Default::default() }],
        );
    }
}

fn break_output_into_pieces<'g>(
    mut output: &[u8],
    prefix: &[u8],
    file_count: usize,
    chunk_count: usize,
) -> IntermediateOutput<'g> {
    let mut pieces = Vec::new();
    loop {
        // Scan for the next piece boundary
        let boundary =
            if prefix.is_empty() { Some(0) } else { output.windows(prefix.len()).position(|part| part == prefix) };
        // Try to parse the piece boundary
        let parsed = boundary.and_then(|boundary| {
            let start = boundary + prefix.len();
            if start + 9 > output.len() {
                return None;
            }
            let kind = match output[start] {
                b'A' => OutputPieceAssetIndex,
                b'C' => OutputPieceChunkIndex,
                _ => return None,
            };
            let mut index = 0;
            for &c in &output[start + 1..start + 9] {
                if !c.is_ascii_digit() {
                    return None;
                }
                index = index * 10 + u32::from(c - b'0');
            }
            // Validate the boundary
            if (kind == OutputPieceAssetIndex && index >= file_count as u32)
                || (kind == OutputPieceChunkIndex && index >= chunk_count as u32)
            {
                return None;
            }
            Some((boundary, index, kind))
        });
        // If we're at the end, generate one final piece
        let Some((boundary, index, kind)) = parsed else {
            pieces.push(OutputPiece { data: output.to_vec(), ..Default::default() });
            break;
        };
        // Otherwise, generate an interior piece and continue
        pieces.push(OutputPiece { data: output[..boundary].to_vec(), index, kind });
        output = &output[boundary + prefix.len() + 9..];
    }
    IntermediateOutput { pieces, ..Default::default() }
}

pub(crate) fn join_with_public_path(mut public_path: &[u8], mut rel_path: &[u8]) -> Vec<u8> {
    if let Some(rest) = rel_path.strip_prefix(b"./") {
        rel_path = rest;
        // Strip any amount of further no-op slashes (i.e. ".///././/x/y" => "x/y")
        while let Some(rest) = rel_path.strip_prefix(b"/").or_else(|| rel_path.strip_prefix(b"./")) {
            rel_path = rest;
        }
    }
    // Use a relative path if there is no public path
    if public_path.is_empty() {
        public_path = b".";
    }
    // Join with a slash
    let slash: &[u8] = if public_path.ends_with(b"/") { b"" } else { b"/" };
    [public_path, slash, rel_path].concat()
}

#[cfg(test)]
pub(crate) fn check_paths(fields: &[&str]) {
    use crate::linker_codegen_tests::{hex, unhex, with_context};
    use std::fmt::Write;
    let options = config::Options {
        public_path: String::from_utf8(unhex(fields[1])).unwrap(),
        abs_output_dir: "/out".into(),
        ..Default::default()
    };
    let files: Vec<_> = (0..3)
        .map(|i| graph::InputFile {
            unique_key_for_additional_file: format!("KEYA{i:08}"),
            additional_files: vec![graph::OutputFile {
                abs_path: [format!("/out/图{i}\\a b").as_bytes(), b"\xff.png"].concat(),
                ..Default::default()
            }],
            ..Default::default()
        })
        .collect();
    with_context(&options, &files, &[], |c| {
        c.chunks = (0..2)
            .map(|i| ChunkInfo {
                unique_key: format!("KEYC{i:08}").into_bytes(),
                final_rel_path: format!("dir/{i}.js").into_bytes(),
                ..Default::default()
            })
            .collect();
        let paths = c.final_paths();
        if fields[0] == "path" {
            let from = unhex(fields[2]);
            let to = unhex(fields[3]);
            assert_eq!(hex(&join_with_public_path(options.public_path.as_bytes(), &to)), fields[4], "{fields:?}");
            assert_eq!(hex(&paths.path_between_chunks(&from, &to)), fields[5], "{fields:?}");
        } else {
            let pieces = PrintContext::from(&*c).break_output_into_pieces(&unhex(fields[2]));
            assert_eq!(paths.accurate_final_byte_count(&pieces, b"dir").to_string(), fields[3], "{fields:?}");
            let (j, shifts) = paths.substitute_final_paths(pieces, |p| paths.path_between_chunks(b"dir", p));
            assert_eq!(hex(&j.done()), fields[4], "{fields:?}");
            let mut data = String::new();
            for s in shifts {
                write!(data, "{}:{}>{}:{},", s.before.lines, s.before.columns, s.after.lines, s.after.columns).unwrap();
            }
            assert_eq!(data, fields[5], "{fields:?}");
        }
    });
}

impl PrintContext<'_, '_, '_> {
    // Add all unique legal comments to the end of the file. These are
    // deduplicated because some projects have thousands of files with the same
    // comment. The comment must be preserved in the output for legal reasons but
    // at the same time we want to generate a small bundle when minifying.
    pub(crate) fn maybe_append_legal_comments(
        &self,
        legal_comments: config::LegalComments,
        list: Vec<LegalCommentEntry>,
        j: &mut Joiner<'_>,
        slash_tag: &[u8],
    ) -> Vec<u8> {
        if matches!(legal_comments, config::LegalCommentsNone | config::LegalCommentsInline) {
            return vec![];
        }
        struct ThirdPartyEntry {
            package_paths: Vec<Vec<u8>>,
            comments: Vec<Vec<u8>>,
        }
        let mut unique_first_party_comments = vec![];
        let mut third_party_comments = Vec::<ThirdPartyEntry>::new();
        let mut has_first_party_comment = HashSet::default();
        let mut identical = HashMap::default();
        for entry in list {
            let source = &self.graph.files[entry.source_index as usize].input_file.source;
            let mut package_path = vec![];
            // Try to extract a package name from the source path. If we can find a
            // "node_modules" path component in the path, then assume this is a legal
            // comment in third-party code and that everything after "node_modules" is
            // the package name and subpath. If we can't, then assume this is a legal
            // comment in first-party code.
            //
            // The rationale for this behavior: If we just include third-party comments
            // as-is and the third-party comments don't say what package they're from
            // (which isn't uncommon), then it'll look like that comment applies to
            // all code in the file which is very wrong. So we need to somehow say
            // where the comment comes from. But we don't want to say where every
            // comment comes from because people probably won't appreciate this for
            // first-party comments. And we don't want to include the whole path to
            // each third-part module because a) that could contain information about
            // the local machine that people don't want in their bundle and b) that
            // could differ depending on unimportant details like the package manager
            // used to install the packages (npm vs. pnpm vs. yarn).
            if source.key_path.namespace != "dataurl" {
                let path = &source.key_path.text;
                // Note: rsplit also yields empty path components, which
                // cannot match the package directory name.
                let mut previous = path.len();
                for component in path.rsplit(|&b| matches!(b, b'\\' | b'/')) {
                    if component == b"node_modules" {
                        if previous < path.len() {
                            package_path = forward_slashes(path[previous + 1..].to_vec())
                        }
                        break;
                    }
                    previous = previous.saturating_sub(component.len() + 1);
                }
            }
            if !package_path.is_empty() {
                // Merge package paths with identical comments
                let key = entry.comments.join(&0);
                let i = *identical.entry(key).or_insert(third_party_comments.len());
                if i == third_party_comments.len() {
                    third_party_comments
                        .push(ThirdPartyEntry { package_paths: vec![package_path], comments: entry.comments });
                } else {
                    third_party_comments[i].package_paths.push(package_path);
                }
            } else {
                for comment in entry.comments {
                    if has_first_party_comment.insert(comment.clone()) {
                        unique_first_party_comments.push(comment);
                    }
                }
            }
        }
        let slash_tag = std::str::from_utf8(slash_tag).unwrap();
        let escape = |bytes: &[u8]| helpers::escape_closing_tag(bytes, slash_tag).into_owned();
        fn add_indented(j: &mut Joiner<'_>, bytes: &[u8]) {
            for (i, line) in bytes.split(|&b| b == b'\n').enumerate() {
                if i != 0 {
                    j.add_string("\n  ");
                }
                j.add_bytes(line.to_vec());
            }
        }
        if legal_comments == config::LegalCommentsEndOfFile {
            for comment in unique_first_party_comments {
                j.add_bytes(escape(&comment));
                j.add_string("\n");
            }
            if !third_party_comments.is_empty() {
                j.add_string("/*! Bundled license information:\n");
                for entry in third_party_comments {
                    j.add_string("\n");
                    for path in entry.package_paths {
                        j.add_bytes(escape(&path));
                        j.add_string(":\n");
                    }
                    for comment in entry.comments {
                        let comment = escape(&comment);
                        if let Some(rest) = comment.strip_prefix(b"//") {
                            j.add_string("  (*");
                            j.add_bytes(rest.to_vec());
                            j.add_string(" *)\n");
                        } else if comment.starts_with(b"/*") && comment.ends_with(b"*/") {
                            j.add_string("  (");
                            add_indented(j, &comment[1..comment.len() - 1]);
                            j.add_string(")\n");
                        }
                    }
                }
                j.add_string("*/\n");
            }
            return vec![];
        }
        let mut comments = Joiner::default();
        for comment in &unique_first_party_comments {
            comments.add_bytes(comment.as_slice());
            comments.add_string("\n");
        }
        if !third_party_comments.is_empty() {
            if !unique_first_party_comments.is_empty() {
                comments.add_string("\n");
            }
            comments.add_string("Bundled license information:\n");
            for entry in third_party_comments {
                comments.add_string("\n");
                for path in entry.package_paths {
                    comments.add_bytes(path);
                    comments.add_string(":\n");
                }
                for comment in entry.comments {
                    comments.add_string("  ");
                    add_indented(&mut comments, &comment);
                    comments.add_string("\n");
                }
            }
        }
        comments.done()
    }
}

// Note: Scope worker lifetimes to the borrowed graph, and bound native
// threads by the available parallelism. The wasm build runs the same loop.
pub(crate) fn parallel_for<T: Send>(items: &mut [T], work: impl Fn(usize, &mut T) + Sync) {
    // Note: Chunk generation also invokes this loop for individual files.
    // Don't recursively create a second set of native threads per worker.
    #[cfg(not(target_arch = "wasm32"))]
    thread_local! {static IN_WORKER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };}
    #[cfg(not(target_arch = "wasm32"))]
    if items.len() > 1 && !IN_WORKER.get() {
        let n = std::thread::available_parallelism().map_or(1, usize::from);
        let step = items.len().div_ceil(n);
        let work = &work;
        std::thread::scope(|scope| {
            for (i, group) in items.chunks_mut(step).enumerate() {
                scope.spawn(move || {
                    IN_WORKER.set(true);
                    for (j, item) in group.iter_mut().enumerate() {
                        work(i * step + j, item)
                    }
                });
            }
        });
        return;
    }
    for (i, item) in items.iter_mut().enumerate() {
        work(i, item);
    }
}

impl LinkerContext<'_, '_> {
    fn append_isolated_hashes_for_imported_chunks(
        &self,
        hash: &mut xxhash::Digest,
        chunk_index: u32,
        visited: &mut [u32],
        visited_key: u32,
    ) {
        // Only visit each chunk at most once. This is important because there may be
        // cycles in the chunk import graph. If there's a cycle, we want to include
        // the hash of every chunk involved in the cycle (along with all of their
        // dependencies). This depth-first traversal will naturally do that.
        if visited[chunk_index as usize] == visited_key {
            return;
        }
        visited[chunk_index as usize] = visited_key;
        let chunk = &self.chunks[chunk_index as usize];
        // Visit the other chunks that this chunk imports before visiting this chunk
        for import in &chunk.cross_chunk_imports {
            self.append_isolated_hashes_for_imported_chunks(hash, import.chunk_index, visited, visited_key);
        }
        // Mix in hashes for referenced asset paths (i.e. the "file" loader)
        for piece in &chunk.intermediate_output.pieces {
            if piece.kind == OutputPieceAssetIndex {
                let file = self.graph.files[piece.index as usize].input_file;
                let path = asset_path(self.fs.as_ref(), self.options.abs_output_dir.as_bytes(), file);
                // Mix in the hash for the relative path, which ends up as a JS string
                hash_write_length_prefixed(hash, &path);
            }
        }
        // Mix in the hash for this chunk
        hash.write(&chunk.isolated_hash);
    }

    pub(crate) fn generate_isolated_hash_in_parallel(&mut self) {
        // Compute the hash in parallel. This is a speedup when it turns out the hash
        // isn't needed (well, as long as there are threads to spare).
        // Note: The shared Rust chunk stores the digest instead of a channel.
        let graph = &self.graph;
        let options = self.options;
        let fs = self.fs.as_ref();
        parallel_for(&mut self.chunks, |_, chunk| {
            chunk.isolated_hash = generate_isolated_hash(graph, options, fs, chunk);
        });
    }

    fn finalize_chunk_paths(&mut self) {
        // Compute the final hashes of each chunk, then use those to create the final
        // paths of each chunk. This can technically be done in parallel but it
        // probably doesn't matter so much because we're not hashing that much data.
        let mut visited = vec![0; self.chunks.len()];
        for i in 0..self.chunks.len() {
            let mut hash_substitution = None;
            // Only wait for the hash if necessary
            if config::has_placeholder(&self.chunks[i].final_template, config::HashPlaceholder) {
                // Compute the final hash using the isolated hashes of the dependencies
                let mut hash = xxhash::new();
                self.append_isolated_hashes_for_imported_chunks(&mut hash, i as u32, &mut visited, !(i as u32));
                hash_substitution = Some(bundler::hash_for_file_name(&hash.sum(vec![])));
            }
            // Render the last remaining placeholder in the template
            let chunk = &mut self.chunks[i];
            chunk.final_rel_path = crate::linker_codegen_chunks::template_path(
                self.fs.as_ref(),
                self.options,
                &self.graph,
                chunk,
                hash_substitution.as_deref(),
            );
        }
    }
}

fn generate_isolated_hash(
    graph: &graph::LinkerGraph<'_>,
    options: &config::Options<'_>,
    fs: &dyn fs::FS,
    chunk: &mut ChunkInfo<'_>,
) -> Vec<u8> {
    let files = &graph.files;
    let public_path = options.public_path.as_bytes();
    let mut hash = xxhash::new();
    // Mix the file names and part ranges of all of the files in this chunk into
    // the hash. Objects that appear identical but that live in separate files or
    // that live in separate parts in the same file must not be merged. This only
    // needs to be done for JavaScript files, not CSS files.
    if let ChunkRepr::JS(repr) = &chunk.chunk_repr {
        for range in &repr.parts_in_chunk_in_order {
            let source = &files[range.source_index as usize].input_file.source;
            let file_path = if source.key_path.namespace == "file" {
                // Use the pretty path as the file name since it should be platform-
                // independent (relative paths and the "/" path separator)
                source.pretty_paths.rel.as_bytes()
            } else {
                // If this isn't in the "file" namespace, just use the full path text
                // verbatim. This could be a source of cross-platform differences if
                // plugins are storing platform-specific information in here, but then
                // that problem isn't caused by esbuild itself.
                &source.key_path.text
            };
            // Include the path namespace in the hash
            hash_write_length_prefixed(&mut hash, source.key_path.namespace.as_bytes());
            // Then include the file path
            hash_write_length_prefixed(&mut hash, file_path);
            // Also write the part range. These numbers are deterministic and allocated
            // per-file so this should be a well-behaved base for a hash.
            hash_write_uint32(&mut hash, range.part_index_begin);
            hash_write_uint32(&mut hash, range.part_index_end);
        }
    }
    // Hash the output path template as part of the content hash because we want
    // any import to be considered different if the import's output path has changed.
    for (data, _) in crate::linker_codegen_chunks::template_parts(fs, options, graph, chunk) {
        hash_write_length_prefixed(&mut hash, &data);
    }
    // Also hash the public path. If provided, this is used whenever files
    // reference each other such as cross-chunk imports, asset file references,
    // and source map comments. We always include the hash in all chunks instead
    // of trying to figure out which chunks will include the public path for
    // simplicity and for robustness to code changes in the future.
    if !public_path.is_empty() {
        hash_write_length_prefixed(&mut hash, public_path);
    }
    // Include the generated output content in the hash. This excludes the
    // randomly-generated import paths (the unique keys) and only includes the
    // data in the spans between them.
    let output = &mut chunk.intermediate_output;
    if !output.pieces.is_empty() {
        for piece in &output.pieces {
            hash_write_length_prefixed(&mut hash, &piece.data);
        }
    } else {
        // Note: Joiner::done consumes its input. Keep the joined buffer as
        // the sole piece so final assembly can reuse the allocation.
        let bytes = std::mem::take(&mut output.joiner).done();
        hash_write_length_prefixed(&mut hash, &bytes);
        output.joiner.add_bytes(bytes);
    }
    // Also include the source map data in the hash. The source map is named the
    // same name as the chunk name for ease of discovery. So we want the hash to
    // change if the source map data changes even if the chunk data doesn't change.
    // Otherwise the output path for the source map wouldn't change and the source
    // map wouldn't end up being updated.
    //
    // Note that this means the contents of all input files are included in the
    // hash because of "sourcesContent", so changing a comment in an input file
    // can now change the hash of the output file. This only happens when you
    // have source maps enabled (and "sourcesContent", which is on by default).
    //
    // The generated positions in the mappings here are in the output content
    // *before* the final paths have been substituted. This may seem weird.
    // However, I think this shouldn't cause issues because a) the unique key
    // values are all always the same length so the offsets are deterministic
    // and b) the final paths will be folded into the final hash later.
    hash_write_length_prefixed(&mut hash, &chunk.output_source_map.prefix);
    hash_write_length_prefixed(&mut hash, &chunk.output_source_map.mappings);
    hash_write_length_prefixed(&mut hash, &chunk.output_source_map.suffix);
    // Store the hash so far. All other chunks that import this chunk will mix
    // this hash into their final hash to ensure that the import path changes
    // if this chunk (or any dependencies of this chunk) is changed.
    hash.sum(vec![])
}

fn hash_write_uint32(hash: &mut xxhash::Digest, value: u32) {
    hash.write(&value.to_le_bytes());
}

// Hash the data in length-prefixed form because boundary locations are
// important. We don't want "a" + "bc" to hash the same as "ab" + "c".
fn hash_write_length_prefixed(hash: &mut xxhash::Digest, bytes: &[u8]) {
    hash_write_uint32(hash, bytes.len() as u32);
    hash.write(bytes);
}

struct OutputJob<'g> {
    files: Vec<graph::OutputFile>,
    css: bool,
    executable: bool,
    legal: Vec<u8>,
    source_map: sourcemap::SourceMapPieces,
    output: IntermediateOutput<'g>,
    metadata: Option<ChunkMetadata<'g>>,
    debug: Vec<String>,
}

impl<'g> LinkerContext<'g, '_> {
    pub(crate) fn generate_chunks_in_parallel(
        &mut self,
        additional_files: Vec<graph::OutputFile>,
    ) -> Vec<graph::OutputFile> {
        self.timer.begin("Generate chunks");
        // Generate each chunk on a separate goroutine. When a chunk needs to
        // reference the path of another chunk, it will use a temporary path called
        // the "uniqueKey" since the final path hasn't been computed yet (and is
        // in general uncomputable at this point because paths have hashes that
        // include information about chunk dependencies, and chunk dependencies
        // can be cyclic due to dynamic imports).
        // Note: Each job owns one chunk. The graph and the table of unique
        // keys stay immutable and only the owner thread allocates shared CSS nodes.
        let chunks = std::mem::take(&mut self.chunks);
        let mut context = PrintContext::from(&*self);
        context.chunk_keys = chunks.iter().map(|chunk| chunk.unique_key.clone()).collect();
        let mut work = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            let prepared = if matches!(chunk.chunk_repr, ChunkRepr::CSS(_)) {
                let Ok(prepared) = context.recover_internal_error(runtime::SOURCE_INDEX, || self.prepare_css(&chunk))
                else {
                    self.timer.end("Generate chunks");
                    return vec![];
                };
                Some(prepared)
            } else {
                None
            };
            work.push((chunk, prepared, None));
        }
        parallel_for(&mut work, |_, (chunk, prepared, metadata)| {
            *metadata = Some(context.recover_internal_error(runtime::SOURCE_INDEX, || match prepared.take() {
                Some(css) => context.generate_chunk_css(chunk, css),
                None => context.generate_chunk_js(chunk),
            }));
        });
        let mut metadata = Vec::with_capacity(work.len());
        self.chunks.reserve(work.len());
        for (chunk, _, result) in work {
            self.chunks.push(chunk);
            let Ok(result) = result.unwrap() else {
                self.timer.end("Generate chunks");
                return vec![];
            };
            metadata.push(result);
        }
        self.enforce_no_cyclic_chunk_imports();
        self.generate_isolated_hash_in_parallel();
        self.finalize_chunk_paths();
        // Generate the final output files by joining file pieces together and
        // substituting the temporary paths for the final paths. This substitution
        // can be done in parallel for each chunk.
        self.timer.begin("Generate final output files");
        let mut jobs: Vec<_> = metadata
            .into_iter()
            .enumerate()
            .map(|(i, metadata)| {
                let mut files = vec![];
                // Each file may optionally contain additional files to be copied to the
                // output directory. This is used by the "file" and "copy" loaders.
                let mut add =
                    |index: u32| files.extend_from_slice(&self.graph.files[index as usize].input_file.additional_files);
                let css = match &self.chunks[i].chunk_repr {
                    ChunkRepr::JS(js) => {
                        for &source in &js.files_in_chunk_in_order {
                            add(source);
                        }
                        false
                    }
                    ChunkRepr::CSS(css) => {
                        for entry in &css.imports_in_chunk_in_order {
                            if entry.kind == CSSImportKind::CSSImportSourceIndex {
                                add(entry.source_index);
                            }
                        }
                        true
                    }
                };
                let debug = metadata
                    .iter()
                    .flat_map(|m| &m.inputs)
                    .map(|(source, _)| if css { String::new() } else { self.generate_extra_data_for_file_js(*source) })
                    .collect();
                let chunk = &mut self.chunks[i];
                OutputJob {
                    files,
                    css,
                    executable: chunk.is_executable,
                    legal: std::mem::take(&mut chunk.external_legal_comments),
                    source_map: std::mem::take(&mut chunk.output_source_map),
                    output: std::mem::take(&mut chunk.intermediate_output),
                    metadata,
                    debug,
                }
            })
            .collect();
        let paths = self.final_paths();
        parallel_for(&mut jobs, |i, job| paths.assemble_output(i, job));
        self.timer.end("Generate final output files");
        // Merge the output files from the different goroutines together in order
        let mut output_files =
            Vec::with_capacity(additional_files.len() + jobs.iter().map(|job| job.files.len()).sum::<usize>());
        output_files.extend(additional_files);
        for job in jobs {
            output_files.extend(job.files);
        }
        self.timer.end("Generate chunks");
        output_files
    }
}

impl FinalPaths<'_, '_, '_> {
    fn assemble_output(&self, index: usize, job: &mut OutputJob<'_>) {
        let opts = self.options;
        let (comment_prefix, comment_suffix) = if job.css { ("/*", " */") } else { ("//", "") };
        // Path substitution for the chunk itself
        let rel_path = self.chunks[index].1;
        let dir = self.fs.dir(rel_path);
        let (mut output, shifts) =
            self.substitute_final_paths(std::mem::take(&mut job.output), |path| self.path_between_chunks(&dir, path));
        let absolute = |path: &[u8]| self.fs.join(&[opts.abs_output_dir.as_bytes(), path]);
        let linked = |path: &[u8]| {
            let import = self.path_between_chunks(&dir, path);
            import.strip_prefix(b"./").unwrap_or(&import).to_vec()
        };
        let sidecar = |path: &[u8], contents: Vec<u8>| {
            let meta=format!("{{\n      \"imports\": [],\n      \"exports\": [],\n      \"inputs\": {{}},\n      \"bytes\": {}\n    }}",contents.len());
            graph::OutputFile {
                abs_path: absolute(path),
                contents,
                json_metadata_chunk: String::from_utf8(
                    opts.metafile_format.maybe_remove_whitespace(meta.as_bytes()).into_owned(),
                )
                .unwrap(),
                can_be_merged: true,
                ..Default::default()
            }
        };
        // Generate the optional legal comments file for this chunk
        if !job.legal.is_empty() {
            let legal_path = [rel_path, b".LEGAL.txt"].concat();
            // Link the file to the legal comments
            if opts.legal_comments == config::LegalCommentsLinkedWithComment {
                output.ensure_newline_at_end();
                output.add_string("/*! For license information please see ");
                output.add_bytes(linked(&legal_path));
                output.add_string(" */\n");
            }
            // Write the external legal comments file
            job.files.push(sidecar(&legal_path, std::mem::take(&mut job.legal)));
        }
        // Generate the optional source map for this chunk
        if opts.source_map != config::SourceMapNone && job.source_map.has_content() {
            let map = std::mem::take(&mut job.source_map).finalize(&shifts);
            let map_path = [rel_path, b".map"].concat();
            // Potentially write a trailing source map comment
            if matches!(
                opts.source_map,
                config::SourceMapLinkedWithComment | config::SourceMapInline | config::SourceMapInlineAndExternal
            ) {
                output.ensure_newline_at_end();
                output.add_string(comment_prefix);
                output.add_string("# sourceMappingURL=");
                if opts.source_map == config::SourceMapLinkedWithComment {
                    let url = go_url::URL { path: linked(&map_path), ..Default::default() };
                    output.add_bytes(url.escaped_path().into_owned());
                } else {
                    output.add_string("data:application/json;base64,");
                    output.add_string(go_std::base64::std_encode_to_string(&map));
                }
                output.add_string(comment_suffix);
                output.add_string("\n");
            }
            // Potentially write the external source map file
            if matches!(
                opts.source_map,
                config::SourceMapLinkedWithComment
                    | config::SourceMapInlineAndExternal
                    | config::SourceMapExternalWithoutComment
            ) {
                job.files.push(sidecar(&map_path, map));
            }
        }
        // Finalize the output contents
        let contents = output.done();
        // Path substitution for the JSON metadata
        let mut json_metadata_chunk = String::new();
        if opts.needs_metafile {
            let metadata = job.metadata.take().unwrap();
            let j = self.finish_metadata(metadata, &dir, contents.len(), &job.debug);
            let pieces = if j.contains(self.prefix, self.prefix.as_bytes()) {
                break_output_into_pieces(&j.done(), self.prefix.as_bytes(), self.files.len(), self.chunks.len())
            } else {
                IntermediateOutput { joiner: j, ..Default::default() }
            };
            let (bytes, _) = self.substitute_final_paths(pieces, |path| {
                let paths = resolver::make_pretty_paths(
                    self.fs,
                    &logger::Path { text: absolute(path), namespace: "file".into(), ..Default::default() },
                );
                paths.select(opts.metafile_path_style).as_bytes().to_vec()
            });
            json_metadata_chunk = String::from_utf8(bytes.done()).unwrap();
        }
        // Generate the output file for this chunk
        job.files.push(graph::OutputFile {
            abs_path: absolute(rel_path),
            contents,
            json_metadata_chunk,
            is_executable: job.executable,
            can_be_merged: job.css,
        });
    }

    // End the metadata lazily. The final output size is not known until the
    // final import paths are substituted into the output pieces generated below.
    fn finish_metadata<'g>(
        &self,
        metadata: ChunkMetadata<'g>,
        dir: &[u8],
        size: usize,
        debug: &[String],
    ) -> Joiner<'g> {
        let format = self.options.metafile_format;
        let mut j = metadata.prefix;
        for (i, (source, pieces)) in metadata.inputs.iter().enumerate() {
            if i > 0 {
                j.add_string(",");
            }
            let count: usize = pieces.iter().map(|p| self.accurate_final_byte_count(p, dir)).sum();
            let path =
                self.files[*source as usize].input_file.source.pretty_paths.select(self.options.metafile_path_style);
            j.add_bytes(format.maybe_remove_whitespace(b"\n        "));
            j.add_bytes(helpers::quote_for_json(path.as_bytes(), self.options.ascii_only));
            j.add_bytes(format.maybe_remove_whitespace(b": {\n          \"bytesInOutput\": "));
            j.add_string(count.to_string());
            j.add_bytes(format.maybe_remove_whitespace(b"\n        "));
            j.add_string(debug[i].clone());
            j.add_string("}");
        }
        if metadata.has_results {
            j.add_bytes(format.maybe_remove_whitespace(b"\n      "));
        }
        j.add_bytes(format.maybe_remove_whitespace(b"},\n      \"bytes\": "));
        j.add_string(size.to_string());
        j.add_bytes(format.maybe_remove_whitespace(b"\n    }"));
        j
    }
}
