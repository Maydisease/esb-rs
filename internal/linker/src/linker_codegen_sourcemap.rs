//! Joining per-file source maps, from internal/linker/linker.go.
#![allow(dead_code)]

use crate::linker_codegen_js::PrintContext;
use go_std::FxHashMap as HashMap;
use sourcemap::{LineColumnOffset, MappingsBuffer, SourceMapPieces, SourceMapState};

#[derive(Default)]
pub(crate) struct CompileResultForSourceMap {
    pub(crate) source_map_chunk: sourcemap::Chunk,
    pub(crate) generated_offset: LineColumnOffset,
    pub(crate) source_index: u32,
    pub(crate) is_null_entry: bool,
}

impl PrintContext<'_, '_, '_> {
    pub(crate) fn generate_source_map_for_chunk(
        &self,
        results: &[CompileResultForSourceMap],
        chunk_abs_dir: &[u8],
        data_for_source_maps: &[bundler::DataForSourceMap],
        can_have_shifts: bool,
    ) -> SourceMapPieces {
        let mut j = helpers::Joiner::default();
        j.add_string("{\n  \"version\": 3");

        // Only write out the sources for a given source index once
        let mut source_index_to_sources_index = HashMap::default();

        // Generate the "sources" and "sourcesContent" arrays
        struct Item<'a> {
            source: Vec<u8>,
            quoted_contents: &'a [u8],
        }
        let mut items = Vec::with_capacity(results.len());
        let mut next_sources_index = 0;
        for result in results {
            if result.is_null_entry {
                continue;
            }
            if source_index_to_sources_index.contains_key(&result.source_index) {
                continue;
            }
            source_index_to_sources_index.insert(result.source_index, next_sources_index);
            let index = result.source_index as usize;
            let file = self.graph.files[index].input_file;
            let quoted_contents = |i: usize| -> &[u8] {
                if self.options.exclude_sources_content {
                    &[]
                } else {
                    &data_for_source_maps[index].quoted_contents[i]
                }
            };

            // Simple case: no nested source map
            let Some(sm) = &file.input_source_map else {
                let path = &file.source.key_path;
                let source = if path.namespace == "file" {
                    // Serialize the file path as a "file://" URL, since source maps encode
                    // sources as URLs. While we could output absolute "file://" URLs, it
                    // will be turned into a relative path when it's written out below for
                    // better readability and to be independent of build directory.
                    helpers::file_url_from_file_path(&path.text).string()
                } else {
                    // If the path for this file isn't in the "file" namespace, then write
                    // out something arbitrary instead. Source maps encode sources as URLs
                    // but plugins are allowed to put almost anything in the "namespace"
                    // and "path" fields, so we don't attempt to control whether this forms
                    // a valid URL or not.
                    //
                    // The approach used here is to join the namespace with the path text
                    // using a ":" character. It's important to include the namespace
                    // because esbuild considers paths with different namespaces to have
                    // separate identities. And using a ":" means that the path is more
                    // likely to form a valid URL in the source map.
                    //
                    // For example, you could imagine a plugin that uses the "https"
                    // namespace and path text like "//example.com/foo.js", which would
                    // then be joined into the URL "https://example.com/foo.js" here.
                    //
                    // Note that this logic is currently mostly the same as the pretty-
                    // printed paths that esbuild shows to humans in error messages.
                    // However, this code has been forked below as these source map URLs
                    // are intended for code instead of humans, and we don't want the
                    // changes for humans to unintentionally break code that uses them.
                    //
                    // See https://github.com/evanw/esbuild/issues/4078 for more info.
                    let mut source = Vec::new();
                    if !path.namespace.is_empty() {
                        source.extend_from_slice(path.namespace.as_bytes());
                        source.push(b':');
                    }
                    source.extend_from_slice(&path.text);
                    source.extend_from_slice(path.ignored_suffix.as_bytes());
                    source
                };
                items.push(Item { source, quoted_contents: quoted_contents(0) });
                next_sources_index += 1;
                continue;
            };

            // Complex case: nested source map
            for (i, source) in sm.sources.iter().enumerate() {
                items.push(Item { source: source.as_bytes().to_vec(), quoted_contents: quoted_contents(i) });
            }
            next_sources_index += sm.sources.len() as isize;
        }

        // Write the sources
        j.add_string(",\n  \"sources\": [");
        for (i, item) in items.iter_mut().enumerate() {
            if i != 0 {
                j.add_string(", ");
            }

            // Modify the absolute path to the original file to be relative to the
            // directory that will contain the output file for this chunk
            if let Some(source_url) = go_url::parse(&item.source).ok().filter(helpers::is_file_url) {
                let source_path = helpers::file_path_from_file_url(self.fs.as_ref(), &source_url);
                if let Some(mut path) = self.fs.rel(chunk_abs_dir, &source_path) {
                    // Make sure to always use forward slashes, even on Windows
                    for byte in &mut path {
                        if *byte == b'\\' {
                            *byte = b'/';
                        }
                    }
                    let relative_url = go_url::URL { path, ..Default::default() };

                    // Replace certain percent encodings for better readability
                    // Note: The URL path was just percent-encoded and is ASCII.
                    item.source = String::from_utf8(relative_url.string()).unwrap().replace("%20", " ").into_bytes();
                }
            }
            j.add_bytes(helpers::quote_for_json(&item.source, self.options.ascii_only));
        }
        j.add_string("]");

        if !self.options.source_root.is_empty() {
            j.add_string(",\n  \"sourceRoot\": ");
            j.add_bytes(helpers::quote_for_json(self.options.source_root.as_bytes(), self.options.ascii_only));
        }

        // Write the sourcesContent
        if !self.options.exclude_sources_content {
            j.add_string(",\n  \"sourcesContent\": [");
            for (i, item) in items.iter().enumerate() {
                if i != 0 {
                    j.add_string(", ");
                }
                j.add_bytes(item.quoted_contents);
            }
            j.add_string("]");
        }
        j.add_string(",\n  \"mappings\": \"");

        // Write the mappings
        let mappings_start = j.length() as usize;
        let mut prev_end_state = SourceMapState::default();
        let mut prev_column_offset = 0;
        let mut total_quoted_name_len = 0;
        let null_buffer = MappingsBuffer { data: vec![b'A'], ..Default::default() };
        for result in results {
            let chunk = &result.source_map_chunk;
            let offset = result.generated_offset;
            let sources_index = source_index_to_sources_index.get(&result.source_index).copied().unwrap_or_else(|| {
                // If there's no sourcesIndex, then every mapping for this result's
                // sourceIndex were null mappings. We still need to emit the null
                // mapping, but its source index won't matter.
                assert!(result.is_null_entry, "Internal error");
                0
            });

            // This should have already been checked earlier
            assert!(!chunk.should_ignore, "Internal error");

            // Because each file for the bundle is converted to a source map once,
            // the source maps are shared between all entry points in the bundle.
            // The easiest way of getting this to work is to have all source maps
            // generate as if their source index is 0. We then adjust the source
            // index per entry point by modifying the first source mapping. This
            // is done by AppendSourceMapChunk() using the source index passed
            // here.
            let mut start_state = SourceMapState {
                source_index: sources_index,
                generated_line: offset.lines,
                generated_column: offset.columns,
                original_name: total_quoted_name_len,
                ..Default::default()
            };
            if offset.lines == 0 {
                start_state.generated_column += prev_column_offset;
            }
            if result.is_null_entry {
                // Emit a "null" mapping
                sourcemap::append_source_map_chunk(&mut j, prev_end_state, start_state, &null_buffer);

                // Only the generated position was advanced
                prev_end_state.generated_line = start_state.generated_line;
                prev_end_state.generated_column = start_state.generated_column;
            } else {
                // Append the precomputed source map chunk
                sourcemap::append_source_map_chunk(&mut j, prev_end_state, start_state, &chunk.buffer);

                // Generate the relative offset to start from next time
                let prev_original_name = prev_end_state.original_name;
                prev_end_state = chunk.end_state;
                prev_end_state.source_index += sources_index;
                if chunk.buffer.first_name_offset.is_valid() {
                    prev_end_state.original_name += total_quoted_name_len;
                } else {
                    // It's possible for a chunk to have mappings but for none of those
                    // mappings to have an associated name. The name is optional and is
                    // omitted when the mapping is for a non-name token or if the final
                    // and original names are the same. In that case we need to restore
                    // the previous original name end state since it wasn't modified after
                    // all. If we don't do this, then files after this will adjust their
                    // name offsets assuming that the previous generated mapping has this
                    // file's offset, which is wrong.
                    prev_end_state.original_name = prev_original_name;
                }
                prev_column_offset = chunk.final_generated_column;
                total_quoted_name_len += chunk.quoted_names.len() as isize;
            }

            // If this was all one line, include the column offset from the start
            if prev_end_state.generated_line == 0 {
                prev_end_state.generated_column += start_state.generated_column;
                prev_column_offset += start_state.generated_column;
            }
        }
        let mappings_end = j.length() as usize;

        // Write the names
        let mut is_first_name = true;
        j.add_string("\",\n  \"names\": [");
        for result in results {
            for quoted_name in &result.source_map_chunk.quoted_names {
                if is_first_name {
                    is_first_name = false;
                } else {
                    j.add_string(", ");
                }
                j.add_bytes(quoted_name.as_slice());
            }
        }
        j.add_string("]");

        // Finish the source map
        j.add_string("\n}\n");
        let mut bytes = j.done();
        if !can_have_shifts {
            // If there cannot be any shifts, then we can avoid doing extra work later
            // on by preserving the source map as a single memory allocation throughout
            // the pipeline. That way we won't need to reallocate it.
            SourceMapPieces { prefix: bytes, ..Default::default() }
        } else {
            // Otherwise if there can be shifts, then we need to split this into several
            // slices so that the shifts in the mappings array can be processed. This is
            // more expensive because everything will need to be recombined into a new
            // memory allocation at the end.
            let suffix = bytes.split_off(mappings_end);
            let mappings = bytes.split_off(mappings_start);
            SourceMapPieces { prefix: bytes, mappings, suffix }
        }
    }
}
