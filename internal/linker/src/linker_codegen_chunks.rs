//! Chunk computation and JS dependency order from linker.go:3875–4239.
#![allow(dead_code)]
use crate::types::*;
use go_std::{FxHashMap as HashMap, FxHashSet as HashSet};

impl<'g> LinkerContext<'g, '_> {
    pub(crate) fn compute_chunks(&mut self) {
        self.timer.begin("Compute chunks");
        let mut js_chunks = HashMap::default();
        let mut css_chunks = HashMap::default();
        // Create chunks for entry points
        for (i, entry) in self.graph.entry_points().iter().enumerate() {
            let file = &self.graph.files[entry.source_index as usize];
            // Create a chunk for the entry point here to ensure that the chunk is
            // always generated even if the resulting file is empty
            let mut entry_bits = helpers::new_bit_set(self.graph.entry_points().len());
            entry_bits.set_bit(i);
            let key = entry_bits.string().to_vec();
            let new_entry = || ChunkInfo {
                entry_bits: entry_bits.clone(),
                is_entry_point: true,
                source_index: entry.source_index,
                entry_point_bit: i,
                ..Default::default()
            };
            let css_sources = match file.repr {
                graph::LinkerRepr::JS(_) => {
                    let chunk = js_chunks.entry(key.clone()).or_insert_with(new_entry);
                    // If this JS entry point has an associated CSS entry point, generate it
                    // now. This is essentially done by generating a virtual CSS file that
                    // only contains "@import" statements in the order that the files were
                    // discovered in JS source order, where JS source order is arbitrary but
                    // consistent for dynamic imports. Then we run the CSS import order
                    // algorithm to determine the final CSS file order for the chunk.
                    let sources = self.find_imported_css_files_in_js_order(entry.source_index);
                    if sources.is_empty() {
                        continue;
                    }
                    let ChunkRepr::JS(js) = &mut chunk.chunk_repr else { unreachable!() };
                    js.has_css_chunk = true;
                    sources
                }
                graph::LinkerRepr::CSS(_) => vec![entry.source_index],
                _ => continue,
            };
            let order = self.find_imported_files_in_css_order(&css_sources);
            let mut chunk = new_entry();
            for import in &order {
                if import.kind == CSSImportKind::CSSImportSourceIndex {
                    chunk.files_with_parts_in_chunk.insert(import.source_index, true);
                }
            }
            chunk.chunk_repr = ChunkRepr::CSS(Box::new(ChunkReprCSS { imports_in_chunk_in_order: order }));
            css_chunks.insert(key, chunk);
        }
        // Figure out which JS files are in which chunk
        for &source_index in &self.graph.reachable_files {
            let file = &self.graph.files[source_index as usize];
            if file.is_live && matches!(file.repr, graph::LinkerRepr::JS(_)) {
                let key = file.entry_bits.string();
                let chunk = js_chunks
                    .entry(key.to_vec())
                    .or_insert_with(|| ChunkInfo { entry_bits: file.entry_bits.clone(), ..Default::default() });
                chunk.files_with_parts_in_chunk.insert(source_index, true);
            }
        }
        // Sort the chunks for determinism. This matters because we use chunk indices
        // as sorting keys in a few places.
        let mut sorted = Vec::with_capacity(js_chunks.len() + css_chunks.len());
        let mut js_indices = HashMap::default();
        let mut js_chunks: Vec<_> = js_chunks.into_iter().collect();
        js_chunks.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, chunk) in js_chunks {
            if matches!(&chunk.chunk_repr,ChunkRepr::JS(js) if js.has_css_chunk) {
                js_indices.insert(key, sorted.len());
            }
            sorted.push(chunk);
        }
        let mut css_chunks: Vec<_> = css_chunks.into_iter().collect();
        css_chunks.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, chunk) in css_chunks {
            if let Some(&i) = js_indices.get(&key) {
                let index = sorted.len() as u32;
                let ChunkRepr::JS(js) = &mut sorted[i].chunk_repr else { unreachable!() };
                js.css_chunk_index = index;
            }
            sorted.push(chunk);
        }
        // Map from the entry point file to its chunk. We will need this later if
        // a file contains a dynamic import to this entry point, since we'll need
        // to look up the path for this chunk to use with the import.
        for (i, chunk) in sorted.iter().enumerate() {
            if chunk.is_entry_point {
                let file = &mut self.graph.files[chunk.source_index as usize];
                // JS entry points that import CSS files generate two chunks, a JS chunk
                // and a CSS chunk. Don't link the CSS chunk to the JS file since the CSS
                // chunk is secondary (the JS chunk is primary).
                if matches!(chunk.chunk_repr, ChunkRepr::CSS(_)) && matches!(file.repr, graph::LinkerRepr::JS(_)) {
                    continue;
                }
                file.entry_point_chunk_index = i as u32;
            }
        }
        // Determine the order of JS files (and parts) within the chunk ahead of time
        for chunk in &mut sorted {
            if matches!(chunk.chunk_repr, ChunkRepr::JS(_)) {
                let (files, parts) = self.find_imported_parts_in_js_order(chunk);
                let ChunkRepr::JS(js) = &mut chunk.chunk_repr else { unreachable!() };
                js.files_in_chunk_in_order = files;
                js.parts_in_chunk_in_order = parts;
            }
        }
        // Assign general information to each chunk
        let options = self.options;
        for (i, chunk) in sorted.iter_mut().enumerate() {
            // Assign a unique key to each chunk. This key encodes the index directly so
            // we can easily recover it later without needing to look it up in a map. The
            // last 8 numbers of the key are the chunk index.
            chunk.unique_key = format!("{}C{i:08}", self.unique_key_prefix).into_bytes();
            // Determine the standard file extension
            let std_ext = match chunk.chunk_repr {
                ChunkRepr::JS(_) => &options.output_extension_js,
                ChunkRepr::CSS(_) => &options.output_extension_css,
            };
            // Compute the template substitutions
            let mut template = options.chunk_path_template.clone();
            let (dir, base, ext) = if chunk.is_entry_point {
                // Only use the entry path template for user-specified entry points
                let file = &self.graph.files[chunk.source_index as usize];
                if file.is_user_specified_entry_point() {
                    template.clone_from(&options.entry_path_template);
                }
                if !options.abs_output_file.is_empty() {
                    // If the output path was configured explicitly, use it verbatim
                    let mut base = self.fs.base(options.abs_output_file.as_bytes());
                    let original_ext = self.fs.ext(&base);
                    base.truncate(base.len() - original_ext.len());
                    // Use the extension from the explicit output file path. However, don't do
                    // that if this is a CSS chunk but the entry point file is not CSS. In that
                    // case use the standard extension. This happens when importing CSS into JS.
                    let ext =
                        if matches!(file.repr, graph::LinkerRepr::CSS(_)) || std_ext != &options.output_extension_css {
                            String::from_utf8(original_ext).unwrap()
                        } else {
                            std_ext.clone()
                        };
                    (b"/".to_vec(), base, ext)
                } else {
                    // Otherwise, derive the output path from the input path
                    let (dir, base) = bundler::path_relative_to_outbase(
                        file.input_file,
                        options,
                        self.fs.as_ref(),
                        !file.is_user_specified_entry_point(),
                        &self.graph.entry_points()[chunk.entry_point_bit].output_path,
                    );
                    (dir, base, std_ext.clone())
                }
            } else {
                (b"/".to_vec(), b"chunk".to_vec(), std_ext.clone())
            };
            // Determine the output path template
            let template_ext = ext.strip_prefix('.').unwrap_or(&ext);
            template.push(config::PathTemplate { data: ext.clone(), ..Default::default() });
            chunk.final_template = substitute_entry_path(template, &dir, &base, template_ext);
        }
        self.chunks = sorted;
        self.timer.end("Compute chunks");
    }

    fn should_include_part(&self, repr: &graph::LinkerJSRepr<'_>, part: &graph::LinkerPart<'_>) -> bool {
        // As an optimization, ignore parts containing a single import statement to
        // an internal non-wrapped file. These will be ignored anyway and it's a
        // performance hit to spin up a goroutine only to discover this later.
        if let [js_ast::Stmt { data: js_ast::S::SImport(s), .. }] = part.stmts {
            let record = &repr.import_records[s.import_record_index as usize];
            if record.source_index.is_valid()
                && matches!(&self.graph.files[record.source_index.get_index() as usize].repr,graph::LinkerRepr::JS(other) if other.meta.wrap==graph::WrapNone)
            {
                return false;
            }
        }
        true
    }

    fn find_imported_parts_in_js_order(&self, chunk: &ChunkInfo<'_>) -> (Vec<u32>, Vec<PartRange>) {
        // Attach information to the files for use with sorting
        let mut sorted: Vec<_> = chunk
            .files_with_parts_in_chunk
            .keys()
            .map(|&source_index| ChunkOrder {
                source_index,
                distance: self.graph.files[source_index as usize].distance_from_entry_point,
                tie_breaker: self.graph.stable_source_indices[source_index as usize],
            })
            .collect();
        // Sort so files closest to an entry point come first. If two files are
        // equidistant to an entry point, then break the tie by sorting on the
        // stable source index derived from the DFS over all entry points.
        sorted.sort_by_key(|data| (data.distance, data.tie_breaker));
        let mut order = JSOrder::default();
        // Traverse the graph using this stable order and linearize the files with
        // dependencies before dependents
        fn visit(c: &LinkerContext<'_, '_>, chunk: &ChunkInfo<'_>, order: &mut JSOrder, source_index: u32) {
            if !order.visited.insert(source_index) {
                return;
            }
            let file = &c.graph.files[source_index as usize];
            if let graph::LinkerRepr::JS(repr) = &file.repr {
                let in_chunk = chunk.entry_bits.equals(&file.entry_bits);
                // Wrapped files can't be split because they are all inside the wrapper
                let can_split = repr.meta.wrap == graph::WrapNone;
                // Make sure the generated call to "__export(exports, ...)" comes first
                // before anything else in this file
                if can_split && in_chunk && repr.parts[js_ast::NS_EXPORT_PART_INDEX as usize].is_live {
                    append_or_extend_part_range(&mut order.parts, source_index, js_ast::NS_EXPORT_PART_INDEX);
                }
                for (part_index, part) in repr.parts.iter().enumerate() {
                    let part_in_chunk = in_chunk && part.is_live;
                    // Also traverse any files imported by this part
                    for &i in &part.import_record_indices {
                        let record = &repr.import_records[i as usize];
                        if record.source_index.is_valid() && (record.kind == ast::ImportStmt || part_in_chunk) {
                            if c.is_external_dynamic_import(record, source_index) {
                                // Don't follow import() dependencies
                                continue;
                            }
                            visit(c, chunk, order, record.source_index.get_index());
                        }
                    }
                    // Then include this part after the files it imports
                    if part_in_chunk
                        && can_split
                        && part_index as u32 != js_ast::NS_EXPORT_PART_INDEX
                        && c.should_include_part(repr, part)
                    {
                        let ranges =
                            if source_index == runtime::SOURCE_INDEX { &mut order.prefix } else { &mut order.parts };
                        append_or_extend_part_range(ranges, source_index, part_index as u32);
                    }
                }
                if in_chunk {
                    order.files.push(source_index);
                    // CommonJS files are all-or-nothing so all parts must be contiguous
                    if !can_split {
                        order.prefix.push(PartRange {
                            source_index,
                            part_index_begin: 0,
                            part_index_end: repr.parts.len() as u32,
                        });
                    }
                }
            }
        }
        // Always put the runtime code first before anything else
        visit(self, chunk, &mut order, runtime::SOURCE_INDEX);
        for data in sorted {
            visit(self, chunk, &mut order, data.source_index);
        }
        order.prefix.extend(order.parts);
        (order.files, order.prefix)
    }
}

struct ChunkOrder {
    source_index: u32,
    distance: u32,
    tie_breaker: u32,
}

#[derive(Default)]
struct JSOrder {
    visited: HashSet<u32>,
    files: Vec<u32>,
    prefix: Vec<PartRange>,
    parts: Vec<PartRange>,
}

fn append_or_extend_part_range(ranges: &mut Vec<PartRange>, source_index: u32, part_index: u32) {
    if let Some(r) = ranges.last_mut() {
        if r.source_index == source_index && r.part_index_end == part_index {
            r.part_index_end = part_index + 1;
            return;
        }
    }
    ranges.push(PartRange { source_index, part_index_begin: part_index, part_index_end: part_index + 1 });
}

// Note: config::PathTemplate has UTF-8 data. Leave non-UTF-8 directory
// and name placeholders unexpanded until we can substitute byte slices.
fn substitute_entry_path(
    template: Vec<config::PathTemplate>,
    dir: &[u8],
    base: &[u8],
    ext: &str,
) -> Vec<config::PathTemplate> {
    config::substitute_template(
        &template,
        config::PathPlaceholders {
            dir: std::str::from_utf8(dir).ok(),
            name: std::str::from_utf8(base).ok(),
            ext: Some(ext),
            hash: None,
        },
    )
    .into_owned()
}

// The final template has only hash placeholders. Preserve the same merged
// boundaries as config::substitute_template when inserting byte paths.
pub(crate) fn template_parts<'a>(
    fs: &dyn fs::FS,
    options: &config::Options<'_>,
    graph: &graph::LinkerGraph<'_>,
    chunk: &'a ChunkInfo<'_>,
) -> Vec<(std::borrow::Cow<'a, [u8]>, config::PathPlaceholder)> {
    use config::{DirPlaceholder, NamePlaceholder, NoPlaceholder};
    let mut paths = None;
    let mut result: Vec<(std::borrow::Cow<'a, [u8]>, config::PathPlaceholder)> = vec![];
    for part in &chunk.final_template {
        let data = part.data.as_bytes();
        let (bytes, placeholder) = match result.last_mut() {
            Some((bytes, ph)) if *ph == NoPlaceholder => {
                bytes.to_mut().extend_from_slice(data);
                *ph = part.placeholder;
                (bytes, ph)
            }
            _ => {
                result.push((std::borrow::Cow::Borrowed(data), part.placeholder));
                result.last_mut().map(|(bytes, ph)| (bytes, ph)).unwrap()
            }
        };
        if matches!(*placeholder, DirPlaceholder | NamePlaceholder) {
            let (dir, base) = paths.get_or_insert_with(|| {
                let file = &graph.files[chunk.source_index as usize];
                bundler::path_relative_to_outbase(
                    file.input_file,
                    options,
                    fs,
                    !file.is_user_specified_entry_point(),
                    &graph.entry_points()[chunk.entry_point_bit].output_path,
                )
            });
            bytes.to_mut().extend_from_slice(if *placeholder == DirPlaceholder { dir } else { base });
            *placeholder = NoPlaceholder;
        }
    }
    result
}

pub(crate) fn template_path(
    fs: &dyn fs::FS,
    options: &config::Options<'_>,
    graph: &graph::LinkerGraph<'_>,
    chunk: &ChunkInfo<'_>,
    hash: Option<&str>,
) -> Vec<u8> {
    let mut path = vec![];
    for (bytes, ph) in template_parts(fs, options, graph, chunk) {
        path.extend_from_slice(&bytes);
        if ph == config::HashPlaceholder {
            path.extend_from_slice(hash.unwrap_or("[hash]").as_bytes());
        }
    }
    path
}
