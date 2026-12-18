//! The first half of internal/linker/linker.go.
use go_std::{FxHashMap as HashMap, FxHashSet as HashSet};
use std::sync::{Arc, Mutex};

use crate::linker_graph_match::LinkerFileExt;
use crate::linker_graph_scan::ScanStorage;
use crate::types::*;
use graph::LinkerRepr;

// Returns a log where "log.HasErrors()" only returns true if any errors have
// been logged since this call. This is useful when there have already been
// errors logged by other linkers that share the same log.
pub(crate) fn wrapped_log(mut log: logger::Log) -> logger::Log {
    let has_errors = Arc::new(Mutex::new(false));
    let errors = has_errors.clone();
    let add_msg = log.add_msg;
    log.add_msg = Arc::new(move |msg| {
        if msg.kind == logger::MsgKind::Error {
            let mut guard = errors.lock().unwrap();
            *guard = true;
            add_msg(msg);
        } else {
            add_msg(msg);
        }
    });
    log.has_errors = Arc::new(move || *has_errors.lock().unwrap());
    log
}

#[allow(clippy::too_many_arguments)]
pub fn link_bundle(
    options: &mut config::Options<'_>,
    timer: &mut helpers::Timer,
    log: logger::Log,
    fs: Arc<dyn fs::FS>,
    res: &resolver::Resolver,
    input_files: &bundler::LinkerInputFiles,
    entry_points: &[graph::EntryPoint],
    unique_key_prefix: &str,
    reachable_files: &[u32],
    data_for_source_maps: &(dyn Fn() -> Arc<[bundler::DataForSourceMap]> + Send + Sync),
) -> Vec<graph::OutputFile> {
    let arena = arena::Arena::new();
    let mut storage = ScanStorage::default();
    let graph = input_files.clone_linker_graph(reachable_files.to_vec(), entry_points, options.code_splitting);
    link_with_graph(
        arena.alloc(),
        &mut storage,
        options,
        timer,
        log,
        fs,
        res,
        graph,
        entry_points,
        unique_key_prefix.to_string(),
        data_for_source_maps,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn link<'g, 'o>(
    // Note: Options and the owned syntax trees have invariant lifetimes.
    // The caller keeps the link's arena and generated lists alive together.
    alloc: arena::Alloc<'g>,
    storage: &'g mut ScanStorage<'g>,
    options: &'g config::Options<'o>,
    timer: &'g mut helpers::Timer,
    log: logger::Log,
    fs: Arc<dyn fs::FS>,
    res: &'g resolver::Resolver,
    input_files: &'g [graph::InputFile],
    entry_points: &[graph::EntryPoint],
    unique_key_prefix: String,
    reachable_files: Vec<u32>,
    data_for_source_maps: &'g (dyn Fn() -> Arc<[bundler::DataForSourceMap]> + Send + Sync),
) -> Vec<graph::OutputFile> {
    timer.begin("Link");
    let log = wrapped_log(log);

    timer.begin("Clone linker graph");
    let graph = graph::clone_linker_graph(input_files, reachable_files, entry_points, options.code_splitting);
    timer.end("Clone linker graph");
    link_after_clone(
        alloc,
        storage,
        options,
        timer,
        log,
        fs,
        res,
        graph,
        entry_points,
        unique_key_prefix,
        data_for_source_maps,
    )
}

#[allow(clippy::too_many_arguments)]
fn link_with_graph<'g, 'o>(
    alloc: arena::Alloc<'g>,
    storage: &'g mut ScanStorage<'g>,
    options: &'g config::Options<'o>,
    timer: &'g mut helpers::Timer,
    log: logger::Log,
    fs: Arc<dyn fs::FS>,
    res: &'g resolver::Resolver,
    graph: graph::LinkerGraph<'g>,
    entry_points: &[graph::EntryPoint],
    unique_key_prefix: String,
    data_for_source_maps: &'g (dyn Fn() -> Arc<[bundler::DataForSourceMap]> + Send + Sync),
) -> Vec<graph::OutputFile> {
    timer.begin("Link");
    let log = wrapped_log(log);
    link_after_clone(
        alloc,
        storage,
        options,
        timer,
        log,
        fs,
        res,
        graph,
        entry_points,
        unique_key_prefix,
        data_for_source_maps,
    )
}

#[allow(clippy::too_many_arguments)]
fn link_after_clone<'g, 'o>(
    alloc: arena::Alloc<'g>,
    storage: &'g mut ScanStorage<'g>,
    options: &'g config::Options<'o>,
    timer: &'g mut helpers::Timer,
    log: logger::Log,
    fs: Arc<dyn fs::FS>,
    res: &'g resolver::Resolver,
    graph: graph::LinkerGraph<'g>,
    entry_points: &[graph::EntryPoint],
    unique_key_prefix: String,
    data_for_source_maps: &'g (dyn Fn() -> Arc<[bundler::DataForSourceMap]> + Send + Sync),
) -> Vec<graph::OutputFile> {
    let mut c = LinkerContext {
        alloc,
        options,
        timer,
        log,
        fs,
        res,
        data_for_source_maps,
        unique_key_prefix_bytes: unique_key_prefix.as_bytes().to_vec(),
        unique_key_prefix,
        graph,
        chunks: Vec::new(),
        cycle_detector: Vec::new(),
        mangled_props: HashMap::default(),
        unbound_module_ref: ast::INVALID_REF,
        cjs_runtime_ref: ast::INVALID_REF,
        esm_runtime_ref: ast::INVALID_REF,
    };
    let additional_files = c.prepare_entry_points(entry_points);
    c.scan_imports_and_exports(storage);

    // Stop now if there were errors
    if c.log.has_errors() {
        if let Some(update) = &options.exclusive_mangle_cache_update {
            // Always do this so that we don't cause other entry points to hang when there are errors
            update(&mut |_, _| {});
        }
        c.timer.end("Link");
        return Vec::new();
    }
    c.tree_shaking_and_code_splitting();

    if options.mode == config::ModePassThrough {
        for i in 0..c.graph.entry_points().len() {
            c.prevent_exports_from_being_renamed(c.graph.entry_points()[i].source_index);
        }
    }

    c.compute_chunks();
    c.compute_cross_chunk_dependencies();

    // Merge mangled properties before chunks are generated since the names must
    // be consistent across all chunks, or the generated code will break
    c.timer.begin("Waiting for mangle cache");
    {
        let mut mangle = |cache: Option<&mut config::MangleCache>,
                          used: &mut std::collections::HashMap<Vec<u8>, bool>| {
            c.timer.end("Waiting for mangle cache");
            c.mangle_props(cache);
            c.mangle_local_css(used);
        };
        if let Some(update) = &options.exclusive_mangle_cache_update {
            update(&mut mangle);
        } else {
            // Note: A standalone caller may omit the shared cache callback.
            mangle(None, &mut std::collections::HashMap::new());
        }
    }

    // Make sure calls to "ast.FollowSymbols()" in parallel goroutines after this
    // won't hit concurrent map mutation hazards
    ast::follow_all_symbols(&c.graph.symbols);
    let result = c.generate_chunks_in_parallel(additional_files);
    c.timer.end("Link");
    result
}

impl<'g> LinkerContext<'g, '_> {
    pub(crate) fn prepare_entry_points(&mut self, entry_points: &[graph::EntryPoint]) -> Vec<graph::OutputFile> {
        // Use a smaller version of these functions if we don't need profiler names
        let LinkerRepr::JS(runtime) = &self.graph.files[runtime::SOURCE_INDEX as usize].repr else {
            panic!("Internal error")
        };
        let names = if self.options.profiler_names { ["__commonJS", "__esm"] } else { ["__commonJSMin", "__esmMin"] };
        [self.cjs_runtime_ref, self.esm_runtime_ref] =
            names.map(|name| runtime.ast.named_exports.get(name).map_or(ast::Ref::default(), |export| export.r#ref));

        let mut additional_files = Vec::new();
        for entry_point in entry_points {
            let file = &mut self.graph.files[entry_point.source_index as usize];
            match &mut file.repr {
                LinkerRepr::JS(repr) => {
                    // Loaders default to CommonJS when they are the entry point and the output
                    // format is not ESM-compatible since that avoids generating the ESM-to-CJS
                    // machinery.
                    if repr.ast.has_lazy_export
                        && (self.options.mode == config::ModePassThrough
                            || (self.options.mode == config::ModeConvertFormat
                                && !self.options.output_format.keep_esm_import_export_syntax()))
                    {
                        repr.exports_kind = js_ast::ExportsCommonJS;
                    }

                    // Entry points with ES6 exports must generate an exports object when
                    // targeting non-ES6 formats. Note that the IIFE format only needs this
                    // when the global name is present, since that's the only way the exports
                    // can actually be observed externally.
                    if repr.ast.export_keyword.len > 0
                        && (self.options.output_format == config::FormatCommonJS
                            || (self.options.output_format == config::FormatIIFE
                                && !self.options.global_name.is_empty()))
                    {
                        repr.uses_exports_ref = true;
                        repr.meta.force_include_exports_for_entry_point = true;
                    }
                }
                LinkerRepr::Copy(_) => {
                    // If an entry point uses the copy loader, then copy the file manually
                    // here. Other uses of the copy loader will automatically be included
                    // along with the corresponding bundled chunk but that doesn't happen
                    // for entry points.
                    additional_files.extend_from_slice(&file.input_file.additional_files);
                }
                _ => {}
            }
        }
        // Allocate a new unbound symbol called "module" in case we need it later
        self.unbound_module_ref = if self.options.output_format == config::FormatCommonJS {
            self.graph.generate_new_symbol(runtime::SOURCE_INDEX, ast::SymbolUnbound, b"module")
        } else {
            ast::INVALID_REF
        };
        additional_files
    }

    pub(crate) fn mangle_props(&mut self, mut mangle_cache: Option<&mut config::MangleCache>) {
        self.timer.begin("Mangle props");
        self.mangled_props.clear();

        // Reserve all JS keywords
        // Note: js_lexer::keywords is a match, so query it while generating names.
        let mut reserved_props = HashSet::default();

        // Reserve all target properties in the cache
        if let Some(cache) = mangle_cache.as_deref() {
            for (original, remapped) in cache {
                reserved_props.insert(self.alloc.slice(remapped.as_ref().unwrap_or(original)));
            }
        }

        // Merge all mangled property symbols together
        let mut freq = ast::CharFreq::default();
        let mut merged_props = HashMap::default();
        for &source_index in &self.graph.reachable_files {
            // Don't mangle anything in the runtime code
            if source_index == runtime::SOURCE_INDEX {
                continue;
            }
            // For each file
            if let LinkerRepr::JS(repr) = &self.graph.files[source_index as usize].repr {
                // Reserve all non-mangled properties
                reserved_props.extend(repr.ast.reserved_props.keys().copied());

                // Merge each mangled property with other ones of the same name
                for (&name, &r) in &repr.ast.mangled_props {
                    if let Some(&existing) = merged_props.get(name) {
                        ast::merge_symbols(&mut self.graph.symbols, r, existing);
                    } else {
                        merged_props.insert(name, r);
                    }
                }

                // Include this file's frequency histogram, which affects the mangled names
                if let Some(histogram) = &repr.ast.char_freq {
                    freq.include(histogram);
                }
            }
        }

        // Sort by use count (note: does not currently account for live vs. dead code)
        let sorted = self.sorted_symbol_counts(merged_props.into_values());

        // Assign names in order of use count
        let minifier = ast::default_name_minifier_js().shuffle_by_char_freq(&freq);
        let mut next_name = 0;
        for symbol_count in sorted {
            let symbol = self.graph.symbols.get(symbol_count.r#ref);
            // Don't change existing mappings
            if let Some(existing) = mangle_cache.as_deref().and_then(|cache| cache.get(symbol.original_name)) {
                if let Some(existing) = existing {
                    self.mangled_props.insert(symbol_count.r#ref, self.alloc.slice(existing));
                }
                continue;
            }

            // Generate a new name
            let mut name = minifier.number_to_minified_name(next_name);
            next_name += 1;

            // Avoid reserved properties
            while reserved_props.contains(name.as_bytes()) || js_lexer::keywords(name.as_bytes()).is_some() {
                name = minifier.number_to_minified_name(next_name);
                next_name += 1;
            }

            // Track the new mapping
            self.mangled_props.insert(symbol_count.r#ref, self.alloc.slice(name.as_bytes()));
            if let Some(cache) = mangle_cache.as_deref_mut() {
                cache.insert(symbol.original_name.to_vec(), Some(name.into_bytes()));
            }
        }
        self.timer.end("Mangle props");
    }

    fn sorted_symbol_counts(&self, refs: impl Iterator<Item = ast::Ref>) -> Vec<renamer::StableSymbolCount> {
        let mut sorted: Vec<_> = refs
            .map(|r| renamer::StableSymbolCount {
                stable_source_index: self.graph.stable_source_indices[r.source_index as usize],
                r#ref: r,
                count: self.graph.symbols.get(r).use_count_estimate,
            })
            .collect();
        sorted.sort_by_key(renamer::StableSymbolCount::sort_key);
        sorted
    }

    pub(crate) fn mangle_local_css(&mut self, used_local_names: &mut std::collections::HashMap<Vec<u8>, bool>) {
        self.timer.begin("Mangle local CSS");
        let mut global_names = HashSet::default();
        let mut local_names = HashSet::default();

        // Collect all local and global CSS names
        let mut freq = ast::CharFreq::default();
        for &source_index in &self.graph.reachable_files {
            if let LinkerRepr::CSS(repr) = &self.graph.files[source_index as usize].repr {
                for (inner_index, symbol) in
                    self.graph.symbols.symbols_for_source[source_index as usize].iter().enumerate()
                {
                    if symbol.kind == ast::SymbolGlobalCSS {
                        global_names.insert(symbol.original_name);
                    } else {
                        let r = ast::Ref { source_index, inner_index: inner_index as u32 };
                        local_names.insert(ast::follow_symbols(&self.graph.symbols, r));
                    }
                }
                // Include this file's frequency histogram, which affects the mangled names
                if let Some(histogram) = &repr.ast.char_freq {
                    freq.include(histogram);
                }
            }
        }

        // Sort by use count (note: does not currently account for live vs. dead code)
        let sorted = self.sorted_symbol_counts(local_names.into_iter());

        // Rename all local names to avoid collisions
        if self.options.minify_identifiers {
            let minifier = ast::default_name_minifier_css().shuffle_by_char_freq(&freq);
            let mut next_name = 0;
            for symbol_count in sorted {
                let mut name = minifier.number_to_minified_name(next_name).into_bytes();
                while global_names.contains(name.as_slice()) || used_local_names.get(&name) == Some(&true) {
                    next_name += 1;
                    name = minifier.number_to_minified_name(next_name).into_bytes();
                }
                // Turn this local name into a global one
                self.mangled_props.insert(symbol_count.r#ref, self.alloc.slice(&name));
                used_local_names.insert(name, true);
            }
        } else {
            let mut name_counts = HashMap::default();
            for symbol_count in sorted {
                let r = symbol_count.r#ref;
                let symbol = self.graph.symbols.get(r);
                let mut name =
                    self.graph.files[r.source_index as usize].input_file.source.identifier_name.as_bytes().to_vec();
                name.push(b'_');
                name.extend_from_slice(symbol.original_name);

                // If the name is already in use, generate a new name by appending a number
                if global_names.contains(name.as_slice()) || used_local_names.get(&name) == Some(&true) {
                    // To avoid O(n^2) behavior, the number must start off being the number
                    // that we used last time there was a collision with this name. Otherwise
                    // if there are many collisions with the same name, each name collision
                    // would have to increment the counter past all previous name collisions
                    // which is a O(n^2) time algorithm.
                    let mut tries = *name_counts.get(&name).unwrap_or(&1u32);
                    let prefix = name;
                    // Keep incrementing the number until the name is unused
                    loop {
                        tries = tries.wrapping_add(1);
                        name = prefix.clone();
                        name.extend_from_slice(tries.to_string().as_bytes());
                        // Make sure this new name is unused
                        if !global_names.contains(name.as_slice()) && used_local_names.get(&name) != Some(&true) {
                            // Store the count so we can start here next time instead of starting
                            // from 1. This means we avoid O(n^2) behavior.
                            name_counts.insert(prefix, tries);
                            break;
                        }
                    }
                }
                // Turn this local name into a global one
                self.mangled_props.insert(r, self.alloc.slice(&name));
                used_local_names.insert(name, true);
            }
        }
        self.timer.end("Mangle local CSS");
    }

    // Currently the automatic chunk generation algorithm should by construction
    // never generate chunks that import each other since files are allocated to
    // chunks based on which entry points they are reachable from.
    //
    // This will change in the future when we allow manual chunk labels. But before
    // we allow manual chunk labels, we'll need to rework module initialization to
    // allow code splitting chunks to be lazily-initialized.
    //
    // Since that work hasn't been finished yet, cycles in the chunk import graph
    // can cause initialization bugs. So let's forbid these cycles for now to guard
    // against code splitting bugs that could cause us to generate buggy chunks.
    #[allow(dead_code)] // Called from generateChunksInParallel.
    pub(crate) fn enforce_no_cyclic_chunk_imports(&self) {
        // DFS memoization with 3-colors, more space efficient
        // 0: white (unvisited), 1: gray (visiting), 2: black (visited)
        fn validate(c: &LinkerContext<'_, '_>, index: usize, colors: &mut [u8]) -> bool {
            if colors[index] == 1 {
                c.log.add_error(None, Default::default(), "Internal error: generated chunks contain a circular import");
                return true;
            }
            if colors[index] == 2 {
                return false;
            }
            colors[index] = 1;
            for import in &c.chunks[index].cross_chunk_imports {
                // Ignore cycles caused by dynamic "import()" expressions. These are fine
                // because they don't necessarily cause initialization order issues and
                // they don't indicate a bug in our chunk generation algorithm. They arise
                // normally in real code (e.g. two files that import each other).
                if import.import_kind != ast::ImportDynamic && validate(c, import.chunk_index as usize, colors) {
                    return true;
                }
            }
            colors[index] = 2;
            false
        }
        let mut colors = vec![0; self.chunks.len()];
        for i in 0..self.chunks.len() {
            if validate(self, i, &mut colors) {
                break;
            }
        }
    }
}

impl<'g> LinkerContext<'g, '_> {
    pub(crate) fn compute_cross_chunk_dependencies(&mut self) {
        self.timer.begin("Compute cross-chunk dependencies");
        if !self.options.code_splitting {
            // No need to compute cross-chunk dependencies if there can't be any
            self.timer.end("Compute cross-chunk dependencies");
            return;
        }

        #[derive(Default)]
        struct ChunkMeta {
            imports: HashSet<ast::Ref>,
            exports: HashSet<ast::Ref>,
            dynamic_imports: HashSet<u32>,
        }
        let mut metas: Vec<_> = (0..self.chunks.len()).map(|_| ChunkMeta::default()).collect();

        // For each chunk, see what symbols it uses from other chunks. Do this in
        // parallel because it's the most expensive part of this function.
        // Note: The chunks share one mutable symbol map and file array. Visit
        // them in order instead of racing writes to these structures.
        for (chunk_index, chunk) in self.chunks.iter().enumerate() {
            let meta = &mut metas[chunk_index];
            // Go over each file in this chunk
            for &source_index in chunk.files_with_parts_in_chunk.keys() {
                let i = source_index as usize;
                let LinkerRepr::JS(repr) = &self.graph.files[i].repr else { continue };
                // Go over each part in this file that's marked for inclusion in this chunk
                for part_index in 0..repr.parts.len() {
                    let part = &self.graph.files[i].js().parts[part_index];
                    if !part.is_live {
                        continue;
                    }

                    // Rewrite external dynamic imports to point to the chunk for that entry point
                    for k in 0..part.import_record_indices.len() {
                        let js = self.graph.files[i].js();
                        let index = js.parts[part_index].import_record_indices[k] as usize;
                        let record = &js.import_records[index];
                        if record.source_index.is_valid() && self.is_external_dynamic_import(record, source_index) {
                            let other =
                                self.graph.files[record.source_index.get_index() as usize].entry_point_chunk_index;
                            let record = &mut self.graph.files[i].js_mut().import_records[index];
                            record.path.text.clone_from(&self.chunks[other as usize].unique_key);
                            record.source_index = Default::default();
                            record.flags |= ast::SHOULD_NOT_BE_EXTERNAL_IN_METAFILE | ast::CONTAINS_UNIQUE_KEY;

                            // Track this cross-chunk dynamic import so we make sure to
                            // include its hash when we're calculating the hashes of all
                            // dependencies of this chunk.
                            if other as usize != chunk_index {
                                meta.dynamic_imports.insert(other);
                            }
                        }
                    }

                    // Remember what chunk each top-level symbol is declared in. Symbols
                    // with multiple declarations such as repeated "var" statements with
                    // the same name should already be marked as all being in a single
                    // chunk. In that case this will overwrite the same value below which
                    // is fine.
                    let repr = self.graph.files[i].js();
                    let part = &repr.parts[part_index];
                    for declared in &part.declared_symbols {
                        if declared.is_top_level {
                            self.graph.symbols.get_mut(declared.r#ref).chunk_index =
                                ast::make_index32(chunk_index as u32);
                        }
                    }

                    // Record each symbol used in this part. This will later be matched up
                    // with our map of which chunk a given symbol is declared in to
                    // determine if the symbol needs to be imported from another chunk.
                    for &r in part.symbol_uses.keys() {
                        let mut r = r;
                        let mut symbol = self.graph.symbols.get(r);
                        // Ignore unbound symbols, which don't have declarations
                        if symbol.kind == ast::SymbolUnbound {
                            continue;
                        }
                        // Ignore symbols that are going to be replaced by undefined
                        if symbol.import_item_status == ast::ImportItemMissing {
                            continue;
                        }

                        // If this is imported from another file, follow the import
                        // reference and reference the symbol in that file instead
                        if let Some(import) = repr.meta.imports_to_bind.get(&r) {
                            r = import.r#ref;
                            symbol = self.graph.symbols.get(r);
                        } else if repr.meta.wrap == graph::WrapCJS && r != repr.ast.wrapper_ref {
                            // The only internal symbol that wrapped CommonJS files export
                            // is the wrapper itself.
                            continue;
                        }
                        // If this is an ES6 import from a CommonJS file, it will become a
                        // property access off the namespace symbol instead of a bare
                        // identifier. In that case we want to pull in the namespace symbol
                        // instead. The namespace symbol stores the result of "require()".
                        if let Some(alias) = &symbol.namespace_alias {
                            r = alias.namespace_ref;
                        }

                        // We must record this relationship even for symbols that are not
                        // imports. Due to code splitting, the definition of a symbol may
                        // be moved to a separate chunk than the use of a symbol even if
                        // the definition and use of that symbol are originally from the
                        // same source file.
                        meta.imports.insert(r);
                    }
                }
            }

            // Include the exports if this is an entry point chunk
            if chunk.is_entry_point {
                if let LinkerRepr::JS(repr) = &self.graph.files[chunk.source_index as usize].repr {
                    if repr.meta.wrap != graph::WrapCJS {
                        for alias in &repr.meta.sorted_and_filtered_export_aliases {
                            let export = &repr.meta.resolved_exports[alias];
                            let mut target = export.r#ref;
                            // If this is an import, then target what the import points to
                            if let Some(import) =
                                self.graph.files[export.source_index as usize].js().meta.imports_to_bind.get(&target)
                            {
                                target = import.r#ref;
                            }
                            // If this is an ES6 import from a CommonJS file, it will become a
                            // property access off the namespace symbol instead of a bare
                            // identifier. In that case we want to pull in the namespace symbol
                            // instead. The namespace symbol stores the result of "require()".
                            if let Some(alias) = &self.graph.symbols.get(target).namespace_alias {
                                target = alias.namespace_ref;
                            }
                            meta.imports.insert(target);
                        }
                    }
                    // Ensure "exports" is included if the current output format needs it
                    if repr.meta.force_include_exports_for_entry_point {
                        meta.imports.insert(repr.ast.exports_ref);
                    }
                    // Include the wrapper if present
                    if repr.meta.wrap != graph::WrapNone {
                        meta.imports.insert(repr.ast.wrapper_ref);
                    }
                }
            }
        }

        // Mark imported symbols as exported in the chunk from which they are declared
        for index in 0..self.chunks.len() {
            let chunk = &self.chunks[index];
            if !matches!(chunk.chunk_repr, ChunkRepr::JS(_)) {
                continue;
            }
            // Find all uses in this chunk of symbols from other chunks
            let mut imports: HashMap<u32, Vec<CrossChunkImportItem>> = HashMap::default();
            for r in std::mem::take(&mut metas[index].imports) {
                // Ignore uses that aren't top-level symbols
                let other = self.graph.symbols.get(r).chunk_index;
                if other.is_valid() && other.get_index() as usize != index {
                    imports
                        .entry(other.get_index())
                        .or_default()
                        .push(CrossChunkImportItem { r#ref: r, ..Default::default() });
                    metas[other.get_index() as usize].exports.insert(r);
                }
            }
            // If this is an entry point, make sure we import all chunks belonging to
            // this entry point, even if there are no imports. We need to make sure
            // these chunks are evaluated for their side effects too.
            if chunk.is_entry_point {
                for (other_index, other) in self.chunks.iter().enumerate() {
                    if matches!(other.chunk_repr, ChunkRepr::JS(_))
                        && index != other_index
                        && other.entry_bits.has_bit(chunk.entry_point_bit)
                    {
                        imports.entry(other_index as u32).or_default();
                    }
                }
            }
            let chunk = &mut self.chunks[index];
            let ChunkRepr::JS(js) = &mut chunk.chunk_repr else { unreachable!() };
            js.imports_from_other_chunks = imports;

            // Make sure we also track dynamic cross-chunk imports. These need to be
            // tracked so we count them as dependencies of this chunk for the purpose
            // of hash calculation.
            let mut dynamic: Vec<_> = metas[index].dynamic_imports.drain().collect();
            dynamic.sort();
            for chunk_index in dynamic {
                chunk.cross_chunk_imports.push(ChunkImport { import_kind: ast::ImportDynamic, chunk_index });
            }
        }

        // Generate cross-chunk exports. These must be computed before cross-chunk
        // imports because of export alias renaming, which must consider all export
        // aliases simultaneously to avoid collisions.
        for (index, meta) in metas.iter().enumerate() {
            if !matches!(self.chunks[index].chunk_repr, ChunkRepr::JS(_)) {
                continue;
            }
            let sorted = self.sorted_cross_chunk_export_items(&meta.exports);
            let ChunkRepr::JS(repr) = &mut self.chunks[index].chunk_repr else { unreachable!() };
            repr.exports_to_other_chunks.clear();
            assert_eq!(self.options.output_format, config::FormatESModule, "Internal error");
            let mut renamer = renamer::ExportRenamer::default();
            let mut items = self.alloc.new_vec();
            for r in sorted {
                let alias = if self.options.minify_identifiers {
                    renamer.next_minified_name()
                } else {
                    // Note: ClauseItem and the shared chunk alias map store UTF-8.
                    // Keep raw bytes in the renamer even for lazy JSON keys.
                    String::from_utf8(renamer.next_renamed_name(self.graph.symbols.get(r).original_name))
                        .unwrap_or_else(|err| go_std::utf8::to_string_like_go(err.as_bytes()).into_owned())
                };
                items.push(
                    self.alloc,
                    js_ast::ClauseItem {
                        name: ast::LocRef { r#ref: r, ..Default::default() },
                        alias: self.alloc.str(&alias),
                        ..Default::default()
                    },
                );
                repr.exports_to_other_chunks.insert(r, alias);
            }
            if !items.is_empty() {
                repr.cross_chunk_suffix_stmts = vec![js_ast::Stmt {
                    data: js_ast::S::SExportClause(
                        self.alloc.new_box(js_ast::SExportClause { items, ..Default::default() }),
                    ),
                    ..Default::default()
                }];
            }
        }

        // Generate cross-chunk imports. These must be computed after cross-chunk
        // exports because the export aliases must already be finalized so they can
        // be embedded in the generated import statements.
        for index in 0..self.chunks.len() {
            let ChunkRepr::JS(repr) = &mut self.chunks[index].chunk_repr else { continue };
            let mut imports = std::mem::take(&mut repr.imports_from_other_chunks);
            let sorted = self.sorted_cross_chunk_imports(&mut imports);
            let chunk = &mut self.chunks[index];
            let mut prefix = Vec::new();
            for chunk_index in sorted {
                let import_items = &imports[&chunk_index];
                let items = self.alloc.vec_from_iter(import_items.iter().map(|item| js_ast::ClauseItem {
                    name: ast::LocRef { r#ref: item.r#ref, ..Default::default() },
                    alias: self.alloc.str(&item.export_alias),
                    ..Default::default()
                }));
                let import_record_index = chunk.cross_chunk_imports.len() as u32;
                chunk.cross_chunk_imports.push(ChunkImport { import_kind: ast::ImportStmt, chunk_index });
                // "import {a, b} from './chunk.js'" or "import './chunk.js'"
                prefix.push(js_ast::Stmt {
                    data: js_ast::S::SImport(self.alloc.new_box(js_ast::SImport {
                        items: (!items.is_empty()).then_some(items),
                        import_record_index,
                        ..Default::default()
                    })),
                    ..Default::default()
                });
            }
            let ChunkRepr::JS(repr) = &mut chunk.chunk_repr else { unreachable!() };
            repr.imports_from_other_chunks = imports;
            repr.cross_chunk_prefix_stmts = prefix;
        }
        self.timer.end("Compute cross-chunk dependencies");
    }

    // Sort cross-chunk imports by chunk name for determinism
    fn sorted_cross_chunk_imports(&self, imports: &mut HashMap<u32, Vec<CrossChunkImportItem>>) -> Vec<u32> {
        let mut result = Vec::with_capacity(imports.len());
        for (&other, items) in imports {
            // Sort imports from a single chunk by alias for determinism
            let ChunkRepr::JS(repr) = &self.chunks[other as usize].chunk_repr else { panic!("Internal error") };
            for item in items.iter_mut() {
                item.export_alias.clone_from(&repr.exports_to_other_chunks[&item.r#ref]);
            }
            items.sort_by(|a, b| a.export_alias.cmp(&b.export_alias));
            result.push(other);
        }
        result.sort();
        result
    }

    // The sort order here is arbitrary but needs to be consistent between builds.
    // The InnerIndex should be stable because the parser for a single file is
    // single-threaded and deterministically assigns out InnerIndex values
    // sequentially. But the SourceIndex should be unstable because the main thread
    // assigns out source index values sequentially to newly-discovered dependencies
    // in a multi-threaded producer/consumer relationship. So instead we use the
    // index of the source in the DFS order over all entry points for stability.
    //
    // Sort cross-chunk exports by chunk name for determinism
    fn sorted_cross_chunk_export_items(&self, exports: &HashSet<ast::Ref>) -> Vec<ast::Ref> {
        let mut result: Vec<_> = exports.iter().copied().collect();
        result.sort_by_key(|r| (self.graph.stable_source_indices[r.source_index as usize], r.inner_index));
        result
    }
}
