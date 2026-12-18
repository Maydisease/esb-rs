//! Import/export scanning and synthesized parts from internal/linker/linker.go.

use go_std::{FxHashMap as HashMap, FxHashSet as HashSet};

use arena::CloneIn;
use go_std::strconv::quote;
use graph::{LinkerPart, LinkerRepr, WrapCJS, WrapESM, WrapNone};
use js_ast::{
    Dependency, ExportsCommonJS, ExportsESM, ExportsESMWithDynamicFallback, ExportsNone, Expr, Stmt, E,
    NS_EXPORT_PART_INDEX, S,
};

use crate::linker_graph_match::LinkerFileExt;
use crate::types::LinkerContext;

// Note: The graph borrows statement slices and input files. Keep their owners
// outside the context, so both sorts of allocation are dropped after linking.
// Slots are indexed by reachable file order, never by the full input file set.
#[derive(Default)]
pub struct ScanStorage<'g> {
    changed_inputs: Vec<Option<Box<graph::InputFile>>>,
    lazy_exports: Vec<arena::Vec<'g, Stmt<'g>>>,
    namespace_exports: Vec<arena::Vec<'g, Stmt<'g>>>,
}

impl<'g> LinkerContext<'g, '_> {
    pub(crate) fn scan_imports_and_exports(&mut self, storage: &'g mut ScanStorage<'g>) {
        self.timer.begin("Scan imports and exports");
        let count = self.graph.reachable_files.len();

        // Step 1: Figure out what modules must be CommonJS
        self.timer.begin("Step 1");
        storage.changed_inputs.resize_with(count, Default::default);
        for (index, slot) in storage.changed_inputs.iter_mut().enumerate() {
            let i = self.graph.reachable_files[index] as usize;
            let file = &self.graph.files[i];
            let mut additional_files = Vec::new();

            match &file.repr {
                LinkerRepr::CSS(css) => {
                    let ast = css.ast;
                    // Inline URLs for non-CSS files into the CSS file
                    for j in 0..css.import_records.len() {
                        let record = &self.graph.files[i].repr.import_records().unwrap()[j];
                        if record.source_index.is_valid() {
                            let other = &self.graph.files[record.source_index.get_index() as usize];
                            if let LinkerRepr::JS(js) = &other.repr {
                                let url = &js.ast.url_for_css;
                                let input = other.input_file;
                                let record = &mut self.graph.files[i].repr.import_records_mut().unwrap()[j];
                                record.path.text = url.as_bytes().to_vec();
                                record.path.namespace.clear();
                                record.source_index = Default::default();
                                if input.loader == config::LoaderEmpty {
                                    record.flags |= ast::WAS_LOADED_WITH_EMPTY_LOADER;
                                } else {
                                    record.flags |= ast::SHOULD_NOT_BE_EXTERNAL_IN_METAFILE;
                                }
                                if url.contains(&self.unique_key_prefix) {
                                    record.flags |= ast::CONTAINS_UNIQUE_KEY;
                                }

                                // Copy the additional files to the output directory
                                additional_files.extend_from_slice(&input.additional_files);
                            }
                        } else if record.copy_source_index.is_valid() {
                            self.inline_copy_url(i, j, &mut additional_files);
                        }
                    }

                    // Validate cross-file "composes: ... from" named imports
                    let mut composes: Vec<_> = ast.composes.iter().collect();
                    composes.sort_by_key(|(r, _)| r.inner_index);
                    for (_, composes) in composes {
                        for name in &composes.imported_names {
                            let record =
                                &self.graph.files[i].repr.import_records().unwrap()[name.import_record_index as usize];
                            if !record.source_index.is_valid() {
                                continue;
                            }
                            let other_index = record.source_index.get_index() as usize;
                            let other = &self.graph.files[other_index];
                            let LinkerRepr::CSS(css) = &other.repr else { continue };
                            if css.ast.local_scope.contains_key(name.alias) {
                                continue;
                            }
                            let input = other.input_file;
                            let path = quote(input.source.pretty_paths.select(self.options.log_path_style).as_bytes());
                            let alias = quote(name.alias);
                            let range =
                                css_lexer::range_of_identifier(&self.graph.files[i].input_file.source, name.alias_loc);
                            if let Some(global) = css.ast.global_scope.get(name.alias) {
                                let hint = if input.loader == config::LoaderCSS {
                                    format!("Use the \"local-css\" loader for {path} to enable local names.")
                                } else {
                                    format!("Use the \":local\" selector to change {alias} into a local name.")
                                };
                                let range2 = css_lexer::range_of_identifier(&input.source, global.loc);
                                let note = self.graph.files[other_index]
                                    .line_column_tracker()
                                    .msg_data(range2, format!("The global name {alias} is defined here:"));
                                self.log.add_error_with_notes(
                                    Some(self.graph.files[i].line_column_tracker()),
                                    range,
                                    format!("Cannot use global name {alias} with \"composes\""),
                                    vec![note, logger::MsgData { text: hint, ..Default::default() }],
                                );
                            } else {
                                self.log.add_error(
                                    Some(self.graph.files[i].line_column_tracker()),
                                    range,
                                    format!("The name {alias} never appears in {path}"),
                                );
                            }
                        }
                    }
                    self.validate_composes_from_properties(i);
                }
                LinkerRepr::JS(js) => {
                    for j in 0..js.import_records.len() {
                        let record = &self.graph.files[i].js().import_records[j];
                        if !record.source_index.is_valid() {
                            if record.copy_source_index.is_valid() {
                                self.inline_copy_url(i, j, &mut additional_files);
                            }
                            continue;
                        }
                        let (kind, flags, other_index) =
                            (record.kind, record.flags, record.source_index.get_index() as usize);
                        let other = self.graph.files[other_index].js_mut();
                        match kind {
                            ast::ImportStmt => {
                                // Importing using ES6 syntax from a file without any ES6 syntax
                                // causes that module to be considered CommonJS-style, even if it
                                // doesn't have any CommonJS exports.
                                //
                                // That means the ES6 imports will become undefined instead of
                                // causing errors. This is for compatibility with older CommonJS-
                                // style bundlers.
                                //
                                // We emit a warning in this case but try to avoid turning the module
                                // into a CommonJS module if possible. This is possible with named
                                // imports (the module stays an ECMAScript module but the imports are
                                // rewritten with undefined) but is not possible with star or default
                                // imports:
                                //
                                //   import * as ns from './empty-file'
                                //   import defVal from './empty-file'
                                //   console.log(ns, defVal)
                                //
                                // In that case the module *is* considered a CommonJS module because
                                // the namespace object must be created.
                                if (flags.has(ast::CONTAINS_IMPORT_STAR) || flags.has(ast::CONTAINS_DEFAULT_ALIAS))
                                    && other.exports_kind == ExportsNone
                                    && !other.ast.has_lazy_export
                                {
                                    other.meta.wrap = WrapCJS;
                                    other.exports_kind = ExportsCommonJS;
                                }
                            }
                            // Files that are imported with require() must be wrapped so that
                            // they can be lazily-evaluated
                            // If we're not splitting, then import() is just a require() that
                            // returns a promise, so the imported file must also be wrapped
                            ast::ImportRequire | ast::ImportDynamic
                                if kind == ast::ImportRequire || !self.options.code_splitting =>
                            {
                                if other.exports_kind == ExportsESM {
                                    other.meta.wrap = WrapESM;
                                } else {
                                    other.meta.wrap = WrapCJS;
                                    other.exports_kind = ExportsCommonJS;
                                }
                            }
                            _ => {}
                        }
                    }

                    // If the output format doesn't have an implicit CommonJS wrapper, any file
                    // that uses CommonJS features will need to be wrapped, even though the
                    // resulting wrapper won't be invoked by other files. An exception is made
                    // for entry point files in CommonJS format (or when in pass-through mode).
                    let file = &mut self.graph.files[i];
                    if file.js().exports_kind == ExportsCommonJS
                        && (!file.is_entry_point()
                            || matches!(self.options.output_format, config::FormatIIFE | config::FormatESModule))
                    {
                        file.js_mut().meta.wrap = WrapCJS;
                    }
                }
                _ => {}
            }

            // Note: Preserve the scan's shared InputFile. Only links with new
            // additional files need a private copy.
            if !additional_files.is_empty() {
                let file = &mut self.graph.files[i];
                let changed = slot.insert(Box::new(file.input_file.clone()));
                changed.additional_files.append(&mut additional_files);
                file.input_file = changed;
            }
        }
        self.timer.end("Step 1");

        // Step 2: Propagate dynamic export status for export star statements that
        // are re-exports from a module whose exports are not statically analyzable.
        // In this case the export star must be evaluated at run time instead of at
        // bundle time.
        self.timer.begin("Step 2");
        for index in 0..count {
            let source_index = self.graph.reachable_files[index];
            let i = source_index as usize;
            let LinkerRepr::JS(js) = &self.graph.files[i].repr else { continue };
            let ast = js.ast;
            if js.meta.wrap != WrapNone {
                self.recursively_wrap_dependencies(source_index);
            }
            if !ast.export_star_import_records.is_empty() {
                self.has_dynamic_exports_due_to_export_star(source_index, &mut HashSet::default());
            }

            // Even if the output file is CommonJS-like, we may still need to wrap
            // CommonJS-style files. Any file that imports a CommonJS-style file will
            // cause that file to need to be wrapped. This is because the import
            // method, whatever it is, will need to invoke the wrapper. Note that
            // this can include entry points (e.g. an entry point that imports a file
            // that imports that entry point).
            for j in 0..self.graph.files[i].js().import_records.len() {
                let other = self.graph.files[i].js().import_records[j].source_index;
                if other.is_valid() && self.graph.files[other.get_index() as usize].js().exports_kind == ExportsCommonJS
                {
                    self.recursively_wrap_dependencies(other.get_index());
                }
            }
        }
        self.timer.end("Step 2");

        // Step 3: Resolve "export * from" statements. This must be done after we
        // discover all modules that can have dynamic exports because export stars
        // are ignored for those modules.
        self.timer.begin("Step 3");
        let mut export_star_stack = Vec::with_capacity(32);
        storage.lazy_exports.resize_with(count, || self.alloc.new_vec());
        for (index, slot) in storage.lazy_exports.iter_mut().enumerate() {
            let source_index = self.graph.reachable_files[index];
            let i = source_index as usize;
            let LinkerRepr::JS(js) = &self.graph.files[i].repr else { continue };
            let ast = js.ast;

            // Expression-style loaders defer code generation until linking. Code
            // generation is done here because at this point we know that the
            // "ExportsKind" field has its final value and will not be changed.
            if ast.has_lazy_export {
                self.generate_code_for_lazy_export(source_index, slot);
            }

            // Propagate exports for export star statements
            if !ast.export_star_import_records.is_empty() {
                self.add_exports_for_export_star(source_index, &mut export_star_stack);
            }

            // Also add a special export so import stars can bind to it. This must be
            // done in this step because it must come after CommonJS module discovery
            // but before matching imports with exports.
            self.graph.files[i].js_mut().meta.resolved_export_star =
                Some(Box::new(graph::ExportData { r#ref: ast.exports_ref, source_index, ..Default::default() }));
        }
        self.timer.end("Step 3");

        // Step 4: Match imports with exports. This must be done after we process all
        // export stars because imports can bind to export star re-exports.
        self.timer.begin("Step 4");
        for index in 0..count {
            let source_index = self.graph.reachable_files[index];
            let i = source_index as usize;
            let LinkerRepr::JS(js) = &self.graph.files[i].repr else { continue };
            if !js.named_imports.is_empty() {
                self.match_imports_with_exports_for_file(source_index);
            }

            // If we're exporting as CommonJS and this file was originally CommonJS,
            // then we'll be using the actual CommonJS "exports" and/or "module"
            // symbols. In that case make sure to mark them as such so they don't
            // get minified.
            let file = &mut self.graph.files[i];
            let entry = file.is_entry_point();
            let js = file.js_mut();
            if entry
                && js.exports_kind == ExportsCommonJS
                && js.meta.wrap == WrapNone
                && matches!(self.options.output_format, config::FormatPreserve | config::FormatCommonJS)
            {
                let exports_ref = ast::follow_symbols(&self.graph.symbols, js.ast.exports_ref);
                let module_ref = ast::follow_symbols(&self.graph.symbols, js.ast.module_ref);
                self.graph.symbols.get_mut(exports_ref).kind = ast::SymbolUnbound;
                self.graph.symbols.get_mut(module_ref).kind = ast::SymbolUnbound;
            } else if js.meta.force_include_exports_for_entry_point || js.exports_kind != ExportsCommonJS {
                js.meta.needs_exports_variable = true;
            }

            // Create the wrapper part for wrapped files. This is needed by a later step.
            self.create_wrapper_for_file(source_index);
        }
        self.timer.end("Step 4");

        // Step 5: Create namespace exports for every file. This is always necessary
        // for CommonJS files, and is also necessary for other files if they are
        // imported using an import star statement.
        self.timer.begin("Step 5");
        storage.namespace_exports.resize_with(count, || self.alloc.new_vec());
        for (index, slot) in storage.namespace_exports.iter_mut().enumerate() {
            let source_index = self.graph.reachable_files[index];
            let i = source_index as usize;
            let file = &self.graph.files[i];
            let LinkerRepr::JS(js) = &file.repr else { continue };

            // This is the slowest step and is also parallelizable, so do this in parallel.
            // Note: The linker allocator is local to this thread. Process the
            // files in stable order instead, preserving the phase boundary.
            // Now that all exports have been resolved, sort and filter them to create
            // something we can iterate over later.
            let mut aliases: Vec<_> = js.meta.resolved_exports.keys().copied().collect();
            // Note: Sort first for deterministic diagnostics.
            aliases.sort();
            let check_names = self.options.output_format == config::FormatESModule
                && self.options.unsupported_js_features.has(compat::ARBITRARY_MODULE_NAMESPACE_NAMES)
                && file.is_entry_point();
            aliases.retain(|alias| {
                let export = &self.graph.files[i].js().meta.resolved_exports[alias];
                let other = &self.graph.files[export.source_index as usize];
                let other_js = other.js();

                // Re-exporting multiple symbols with the same name causes an ambiguous
                // export. These names cannot be used and should not end up in generated code.
                if !export.potentially_ambiguous_export_star_refs.is_empty() {
                    let (main_ref, main_loc) = other_js
                        .meta
                        .imports_to_bind
                        .get(&export.r#ref)
                        .map_or((export.r#ref, export.name_loc), |data| (data.r#ref, data.name_loc));
                    for ambiguous in &export.potentially_ambiguous_export_star_refs {
                        let ambiguous_file = &self.graph.files[ambiguous.source_index as usize];
                        let (ambiguous_ref, ambiguous_loc) = ambiguous_file
                            .js()
                            .meta
                            .imports_to_bind
                            .get(&ambiguous.r#ref)
                            .map_or((ambiguous.r#ref, ambiguous.name_loc), |data| (data.r#ref, data.name_loc));
                        if main_ref != ambiguous_ref {
                            let path = |file: &graph::LinkerFile| {
                                quote(
                                    file.input_file.source.pretty_paths.select(self.options.log_path_style).as_bytes(),
                                )
                            };
                            let name = quote(alias.as_bytes());
                            let note = |file: &graph::LinkerFile, loc, which| {
                                let source = &file.input_file.source;
                                logger::make_line_column_tracker(Some(source)).msg_data(
                                    js_lexer::range_of_identifier(source, loc),
                                    format!("{which} definition of {name} comes from {} here:", path(file)),
                                )
                            };
                            self.log.add_id_with_notes(
                                logger::MSG_ID_BUNDLER_AMBIGUOUS_REEXPORT,
                                logger::Debug,
                                None,
                                Default::default(),
                                format!(
                                    "Re-export of {name} in {} is ambiguous and has been removed",
                                    path(&self.graph.files[i])
                                ),
                                vec![note(other, main_loc, "One"), note(ambiguous_file, ambiguous_loc, "Another")],
                            );
                            return false;
                        }
                    }
                }

                // Ignore re-exported imports in TypeScript files that failed to be
                // resolved. These are probably just type-only imports so the best thing to
                // do is to silently omit them from the export list.
                if other_js.meta.is_probably_type_script_type.get(&export.r#ref).copied().unwrap_or(false) {
                    return false;
                }
                if check_names {
                    self.maybe_forbid_arbitrary_module_namespace_identifier(
                        "export",
                        export.source_index,
                        export.name_loc,
                        alias,
                    );
                }
                true
            });
            self.graph.files[i].js_mut().meta.sorted_and_filtered_export_aliases = aliases;

            // Export creation uses "sortedAndFilteredExportAliases" so this must
            // come second after we fill in that array
            self.create_exports_for_file(source_index, slot);

            // Each part tracks the other parts it depends on within this file
            let mut local_dependencies = HashMap::default();
            let graph = &mut self.graph;
            let repr = graph.files[i].js_mut();
            for (part_index, part) in repr.parts.iter_mut().enumerate() {
                let part_index = part_index as u32;
                // Now that all files have been parsed, determine which property
                // accesses off of imported symbols are inlined enum values and
                // which ones aren't
                for (&r, properties) in &part.import_symbol_property_uses {
                    let mut usage = part.symbol_uses.get(&r).copied().unwrap_or_default();

                    // Rare path: this import is a TypeScript enum
                    if let Some(import) = repr.meta.imports_to_bind.get(&r) {
                        if graph.symbols.get(import.r#ref).kind == ast::SymbolTSEnum {
                            if let Some(values) = graph.ts_enums.get(&import.r#ref) {
                                let mut found_non_inlined_enum = false;
                                for (name, property_use) in properties {
                                    if !values.contains_key(name) {
                                        found_non_inlined_enum = true;
                                        usage.count_estimate =
                                            usage.count_estimate.wrapping_add(property_use.count_estimate);
                                    }
                                }
                                if found_non_inlined_enum {
                                    part.symbol_uses.insert(r, usage);
                                }
                            }
                            continue;
                        }
                    }

                    // Common path: this import isn't a TypeScript enum
                    for property_use in properties.values() {
                        usage.count_estimate = usage.count_estimate.wrapping_add(property_use.count_estimate);
                    }
                    part.symbol_uses.insert(r, usage);
                }

                // Also determine which function calls will be inlined (and so should
                // not count as uses), and which ones will not be (and so should count
                // as uses)
                for (&r, &original_call_use) in &part.symbol_call_uses {
                    let mut call_use = original_call_use;
                    let mut usage = part.symbol_uses.get(&r).copied().unwrap_or_default();

                    // Find the symbol that was called
                    let mut symbol = graph.symbols.get(r);
                    if symbol.kind == ast::SymbolImport {
                        if let Some(import) = repr.meta.imports_to_bind.get(&r) {
                            symbol = graph.symbols.get(import.r#ref);
                        }
                    }
                    let flags = symbol.flags;

                    // Rare path: this is a function that will be inlined
                    if (flags & (ast::IS_EMPTY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED)) == ast::IS_EMPTY_FUNCTION
                    {
                        // Every call will be inlined
                        continue;
                    } else if (flags & (ast::IS_IDENTITY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED))
                        == ast::IS_IDENTITY_FUNCTION
                    {
                        // Every single-argument call will be inlined as long as it's not a spread
                        call_use.call_count_estimate = call_use
                            .call_count_estimate
                            .wrapping_sub(call_use.single_arg_non_spread_call_count_estimate);
                        if call_use.call_count_estimate == 0 {
                            continue;
                        }
                    }

                    // Common path: this isn't a function that will be inlined
                    usage.count_estimate = usage.count_estimate.wrapping_add(call_use.call_count_estimate);
                    part.symbol_uses.insert(r, usage);
                }

                // Now that we know this, we can determine cross-part dependencies
                let mut refs: Vec<_> = part.symbol_uses.keys().copied().collect();
                refs.sort_by_key(|r| (graph.stable_source_indices[r.source_index as usize], r.inner_index));
                for r in refs {
                    // Rare path: this import is an inlined const value
                    if let Some(import) = repr.meta.imports_to_bind.get(&r) {
                        if graph.const_values.contains_key(&import.r#ref) {
                            part.symbol_uses.remove(&import.r#ref);
                            continue;
                        }
                    }

                    // Note: Same lookup as TopLevelSymbolToParts with a disjoint borrow of parts.
                    if let Some(part_indices) = repr
                        .meta
                        .top_level_symbol_to_parts_overlay
                        .get(&r)
                        .or_else(|| repr.ast.top_level_symbol_to_parts_from_parser.get(&r))
                    {
                        for &other_part_index in part_indices {
                            if local_dependencies.insert(other_part_index, part_index) != Some(part_index) {
                                part.dependencies.push(Dependency { source_index, part_index: other_part_index });
                            }
                        }
                    }

                    // Also map from imports to parts that use them
                    if let Some(named_import) = repr.named_imports.get_mut(&r) {
                        named_import.local_parts_with_uses.push(part_index);
                    }
                }
            }
        }
        self.timer.end("Step 5");

        // Step 6: Bind imports to exports. This adds non-local dependencies on the
        // parts that declare the export to all parts that use the import. Also
        // generate wrapper parts for wrapped files.
        self.timer.begin("Step 6");
        for index in 0..count {
            let source_index = self.graph.reachable_files[index];
            let i = source_index as usize;
            let file = &self.graph.files[i];
            let LinkerRepr::JS(js) = &file.repr else { continue };
            let entry = file.is_entry_point();
            let ast = js.ast;
            let name = &file.input_file.source.identifier_name;

            // Pre-generate symbols for re-exports CommonJS symbols in case they
            // are necessary later. This is done now because the symbols map cannot be
            // mutated later due to parallelism.
            if entry && self.options.output_format == config::FormatESModule {
                let n = js.meta.sorted_and_filtered_export_aliases.len();
                let mut copies = Vec::with_capacity(n);
                for j in 0..n {
                    let alias = self.graph.files[i].js().meta.sorted_and_filtered_export_aliases[j];
                    copies.push(self.graph.generate_new_symbol(
                        source_index,
                        ast::SymbolOther,
                        self.alloc.str(&format!("export_{alias}")).as_bytes(),
                    ));
                }
                self.graph.files[i].js_mut().meta.cjs_export_copies = copies;
            }

            // Use "init_*" for ESM wrappers instead of "require_*"
            let js = self.graph.files[i].js();
            if js.meta.wrap == WrapESM {
                self.graph.symbols.get_mut(ast.wrapper_ref).original_name =
                    self.alloc.str(&format!("init_{name}")).as_bytes();
            }

            // If this isn't CommonJS, then rename the unused "exports" and "module"
            // variables to avoid them causing the identically-named variables in
            // actual CommonJS files from being renamed. This is purely about
            // aesthetics and is not about correctness. This is done here because by
            // this point, we know the CommonJS status will not change further.
            if js.meta.wrap != WrapCJS && js.exports_kind != ExportsCommonJS {
                self.graph.symbols.get_mut(ast.exports_ref).original_name =
                    self.alloc.str(&format!("{name}_exports")).as_bytes();
                self.graph.symbols.get_mut(ast.module_ref).original_name =
                    self.alloc.str(&format!("{name}_module")).as_bytes();
            }

            // Include the "__export" symbol from the runtime if it was used in the
            // previous step. The previous step can't do this because it's running in
            // parallel and can't safely mutate the "importsToBind" map of another file.
            if js.meta.needs_export_symbol_from_runtime {
                let export_ref = self.runtime_export_ref();
                self.graph.generate_symbol_import_and_use(
                    source_index,
                    NS_EXPORT_PART_INDEX,
                    export_ref,
                    1,
                    runtime::SOURCE_INDEX,
                );
            }

            // Note: Move the parts out while looking up target declarations.
            // The target can be this same file in a cycle.
            let mut parts = std::mem::take(&mut self.graph.files[i].js_mut().parts);
            let js = self.graph.files[i].js();
            let mut imports: Vec<_> = js.meta.imports_to_bind.iter().collect();
            imports.sort_by_key(|(r, _)| (self.graph.stable_source_indices[r.source_index as usize], r.inner_index));
            for (&import_ref, import_data) in imports {
                let resolved = self.graph.files[import_data.source_index as usize].js();
                let declaring = resolved.top_level_symbol_to_parts(import_data.r#ref);
                if let Some(import) = js.named_imports.get(&import_ref) {
                    for &part_index in &import.local_parts_with_uses {
                        let part = &mut parts[part_index as usize];

                        // Depend on the file containing the imported symbol
                        for &part_index in declaring {
                            part.dependencies.push(Dependency { source_index: import_data.source_index, part_index });
                        }

                        // Also depend on any files that re-exported this symbol in between the
                        // file containing the import and the file containing the imported symbol
                        part.dependencies.extend_from_slice(&import_data.re_exports);
                    }
                }

                // Merge these symbols so they will share the same name
                ast::merge_symbols(&mut self.graph.symbols, import_ref, import_data.r#ref);
            }
            self.graph.files[i].js_mut().parts = parts;

            // If this is an entry point, depend on all exports so they are included
            if entry {
                let js = self.graph.files[i].js();
                let mut dependencies = Vec::new();
                for alias in &js.meta.sorted_and_filtered_export_aliases {
                    let export = &js.meta.resolved_exports[alias];
                    let mut target_source_index = export.source_index;
                    let mut target_ref = export.r#ref;

                    // If this is an import, then target what the import points to
                    let mut target = self.graph.files[target_source_index as usize].js();
                    if let Some(data) = target.meta.imports_to_bind.get(&target_ref) {
                        target_source_index = data.source_index;
                        target_ref = data.r#ref;
                        target = self.graph.files[target_source_index as usize].js();
                        dependencies.extend_from_slice(&data.re_exports);
                    }

                    // Pull in all declarations of this symbol
                    for &part_index in target.top_level_symbol_to_parts(target_ref) {
                        dependencies.push(Dependency { source_index: target_source_index, part_index });
                    }
                }

                // Ensure "exports" is included if the current output format needs it
                let force = js.meta.force_include_exports_for_entry_point;
                if force {
                    dependencies.push(Dependency { source_index, part_index: NS_EXPORT_PART_INDEX });
                }

                // Include the wrapper if present
                if js.meta.wrap != WrapNone {
                    dependencies.push(Dependency { source_index, part_index: js.meta.wrapper_part_index.get_index() });
                }

                // Represent these constraints with a dummy part
                let part_index = self.graph.add_part_to_file(
                    source_index,
                    LinkerPart { dependencies, can_be_removed_if_unused: false, ..Default::default() },
                );
                self.graph.files[i].js_mut().meta.entry_point_part_index = ast::make_index32(part_index);

                // Pull in the "__toCommonJS" symbol if we need it due to being an entry point
                if force {
                    self.graph.generate_runtime_symbol_import_and_use(source_index, part_index, "__toCommonJS", 1);
                }
            }

            // Encode import-specific constraints in the dependency graph
            for p in 0..self.graph.files[i].js().parts.len() {
                let part_index = p as u32;
                let mut to_esm_uses = 0;
                let mut to_common_js_uses = 0;
                let mut runtime_require_uses = 0;

                // Imports of wrapped files must depend on the wrapper
                for n in 0..self.graph.files[i].js().parts[p].import_record_indices.len() {
                    let js = self.graph.files[i].js();
                    let j = js.parts[p].import_record_indices[n] as usize;
                    let record = &js.import_records[j];

                    // Don't follow external imports (this includes import() expressions)
                    if !record.source_index.is_valid() || self.is_external_dynamic_import(record, source_index) {
                        // This is an external import. Check if it will be a "require()" call.
                        let record = &mut self.graph.files[i].js_mut().import_records[j];
                        if record.kind == ast::ImportRequire
                            || !self.options.output_format.keep_esm_import_export_syntax()
                            || (record.kind == ast::ImportDynamic
                                && self.options.unsupported_js_features.has(compat::DYNAMIC_IMPORT))
                        {
                            // We should use "__require" instead of "require" if we're not
                            // generating a CommonJS output file, since it won't exist otherwise
                            if config::should_call_runtime_require(self.options.mode, self.options.output_format) {
                                record.flags |= ast::CALL_RUNTIME_REQUIRE;
                                runtime_require_uses += 1;
                            }

                            // If this wasn't originally a "require()" call, then we may need
                            // to wrap this in a call to the "__toESM" wrapper to convert from
                            // CommonJS semantics to ESM semantics.
                            //
                            // Unfortunately this adds some additional code since the conversion
                            // is somewhat complex. As an optimization, we can avoid this if the
                            // following things are true:
                            //
                            // - The import is an ES module statement (e.g. not an "import()" expression)
                            // - The ES module namespace object must not be captured
                            // - The "default" and "__esModule" exports must not be accessed
                            //
                            if record.kind != ast::ImportRequire
                                && (record.kind != ast::ImportStmt
                                    || record.flags.has(ast::CONTAINS_IMPORT_STAR)
                                    || record.flags.has(ast::CONTAINS_DEFAULT_ALIAS)
                                    || record.flags.has(ast::CONTAINS_ES_MODULE_ALIAS))
                            {
                                record.flags |= ast::WRAP_WITH_TO_ESM;
                                to_esm_uses += 1;
                            }
                        }
                        continue;
                    }

                    let kind = record.kind;
                    let other_index = record.source_index.get_index();
                    let other = self.graph.files[other_index as usize].js();
                    let (wrap, exports_kind, other_ast) = (other.meta.wrap, other.exports_kind, other.ast);
                    if wrap != WrapNone {
                        // Depend on the automatically-generated require wrapper symbol
                        self.graph.generate_symbol_import_and_use(
                            source_index,
                            part_index,
                            other_ast.wrapper_ref,
                            1,
                            other_index,
                        );

                        // This is an ES6 import of a CommonJS module, so it needs the
                        // "__toESM" wrapper as long as it's not a bare "require()"
                        if kind != ast::ImportRequire && exports_kind == ExportsCommonJS {
                            self.graph.files[i].js_mut().import_records[j].flags |= ast::WRAP_WITH_TO_ESM;
                            to_esm_uses += 1;
                        }

                        // If this is an ESM wrapper, also depend on the exports object
                        // since the final code will contain an inline reference to it.
                        // This must be done for "require()" and "import()" expressions
                        // but does not need to be done for "import" statements since
                        // those just cause us to reference the exports directly.
                        if wrap == WrapESM && kind != ast::ImportStmt {
                            self.graph.generate_symbol_import_and_use(
                                source_index,
                                part_index,
                                other_ast.exports_ref,
                                1,
                                other_index,
                            );

                            // If this is a "require()" call, then we should add the
                            // "__esModule" marker to behave as if the module was converted
                            // from ESM to CommonJS. This is done via a wrapper instead of
                            // by modifying the exports object itself because the same ES
                            // module may be simultaneously imported and required, and the
                            // importing code should not see "__esModule" while the requiring
                            // code should see "__esModule". This is an extremely complex
                            // and subtle set of bundler interop issues. See for example
                            // https://github.com/evanw/esbuild/issues/1591.
                            if kind == ast::ImportRequire {
                                self.graph.files[i].js_mut().import_records[j].flags |= ast::WRAP_WITH_TO_CJS;
                                to_common_js_uses += 1;
                            }
                        }
                    } else if kind == ast::ImportStmt && exports_kind == ExportsESMWithDynamicFallback {
                        // This is an import of a module that has a dynamic export fallback
                        // object. In that case we need to depend on that object in case
                        // something ends up needing to use it later. This could potentially
                        // be omitted in some cases with more advanced analysis if this
                        // dynamic export fallback object doesn't end up being needed.
                        self.graph.generate_symbol_import_and_use(
                            source_index,
                            part_index,
                            other_ast.exports_ref,
                            1,
                            other_index,
                        );
                    }
                }

                // If there's an ES6 import of a non-ES6 module, then we're going to need the
                // "__toESM" symbol from the runtime to wrap the result of "require()"
                self.graph.generate_runtime_symbol_import_and_use(source_index, part_index, "__toESM", to_esm_uses);

                // If there's a CommonJS require of an ES6 module, then we're going to need the
                // "__toCommonJS" symbol from the runtime to wrap the exports object
                self.graph.generate_runtime_symbol_import_and_use(
                    source_index,
                    part_index,
                    "__toCommonJS",
                    to_common_js_uses,
                );

                // If there are unbundled calls to "require()" and we're not generating
                // code for node, then substitute a "__require" wrapper for "require".
                self.graph.generate_runtime_symbol_import_and_use(
                    source_index,
                    part_index,
                    "__require",
                    runtime_require_uses,
                );

                // If there's an ES6 export star statement of a non-ES6 module, then we're
                // going to need the "__reExport" symbol from the runtime
                let mut re_export_uses = 0;
                for &j in &ast.export_star_import_records {
                    let record = &self.graph.files[i].js().import_records[j as usize];

                    // Is this export star evaluated at run time?
                    let mut happens_at_run_time = !record.source_index.is_valid()
                        && (!entry || !self.options.output_format.keep_esm_import_export_syntax());
                    if record.source_index.is_valid() {
                        let other_index = record.source_index.get_index();
                        let other = self.graph.files[other_index as usize].js();
                        if other_index != source_index && other.exports_kind.is_dynamic() {
                            happens_at_run_time = true;
                        }
                        if other.exports_kind == ExportsESMWithDynamicFallback {
                            // This looks like "__reExport(exports_a, exports_b)". Make sure to
                            // pull in the "exports_b" symbol into this export star. This matters
                            // in code splitting situations where the "export_b" symbol might live
                            // in a different chunk than this export star.
                            self.graph.generate_symbol_import_and_use(
                                source_index,
                                part_index,
                                other.ast.exports_ref,
                                1,
                                other_index,
                            );
                        }
                    }
                    if happens_at_run_time {
                        // Depend on this file's "exports" object for the first argument to "__reExport"
                        self.graph.generate_symbol_import_and_use(
                            source_index,
                            part_index,
                            ast.exports_ref,
                            1,
                            source_index,
                        );
                        let js = self.graph.files[i].js_mut();
                        js.import_records[j as usize].flags |= ast::CALLS_RUN_TIME_RE_EXPORT_FN;
                        js.uses_exports_ref = true;
                        re_export_uses += 1;
                    }
                }
                self.graph.generate_runtime_symbol_import_and_use(
                    source_index,
                    part_index,
                    "__reExport",
                    re_export_uses,
                );
            }
        }
        self.timer.end("Step 6");
        self.timer.end("Scan imports and exports");
    }

    fn inline_copy_url(&mut self, i: usize, j: usize, additional_files: &mut Vec<graph::OutputFile>) {
        let other = self.graph.files[i].repr.import_records().unwrap()[j].copy_source_index.get_index() as usize;
        let file = &self.graph.files[other];
        if let LinkerRepr::Copy(copy) = &file.repr {
            let url = copy.url_for_code.clone();
            // Copy the additional files to the output directory
            additional_files.extend_from_slice(&file.input_file.additional_files);
            let record = &mut self.graph.files[i].repr.import_records_mut().unwrap()[j];
            record.path.text = url;
            record.path.namespace.clear();
            record.copy_source_index = Default::default();
            record.flags |= ast::SHOULD_NOT_BE_EXTERNAL_IN_METAFILE | ast::CONTAINS_UNIQUE_KEY;
        }
    }
}

impl<'g> LinkerContext<'g, '_> {
    fn runtime_export_ref(&self) -> ast::Ref {
        let ast = self.graph.files[runtime::SOURCE_INDEX as usize].js().ast;
        ast.scopes[ast.module_scope]
            .members
            .get(b"__export".as_slice())
            .map_or(ast::Ref::default(), |member| member.r#ref)
    }

    fn validate_composes_from_properties(&self, root: usize) {
        let LinkerRepr::CSS(css) = &self.graph.files[root].repr else { return };
        for &local in &css.ast.local_symbols {
            let mut visited = HashSet::default();
            let mut properties = HashMap::default();
            self.visit_composes(root, local.r#ref, &mut visited, &mut |i, r| {
                let LinkerRepr::CSS(css) = &self.graph.files[i].repr else { return };
                let Some(composes) = css.ast.composes.get(&r) else { return };

                // Warn about cross-file composition with the same CSS properties
                let mut keys: Vec<_> = composes.properties.iter().collect();
                keys.sort_by_key(|(_, loc)| loc.start);
                for (&key_text, &key_loc) in keys {
                    let property = match properties.entry(key_text) {
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            entry.insert(Some((i, key_loc)));
                            continue;
                        }
                        std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                    };
                    let Some((previous, loc)) = *property else { continue };
                    if previous == i { continue; }

                    let name = quote(self.graph.symbols.get(local.r#ref).original_name);
                    let key = quote(key_text);
                    let note = |index: usize, loc, text| {
                        let source = &self.graph.files[index].input_file.source;
                        logger::make_line_column_tracker(Some(source)).msg_data(
                            css_lexer::range_of_identifier(source, loc), text)
                    };
                    self.log.add_msg_id(logger::MSG_ID_CSS_UNDEFINED_COMPOSES_FROM, logger::Msg {
                        kind: logger::Warning,
                        data: note(root, local.loc, format!("The value of {key} in the {name} class is undefined")),
                        notes: vec![
                            note(previous, loc, format!("The first definition of {key} is here:")),
                            note(i, key_loc, format!("The second definition of {key} is here:")),
                            logger::MsgData {
                                text: format!("The specification of \"composes\" does not define an order when class declarations from separate files are composed together. \
                                    The value of the {key} property for {name} may change unpredictably as the code is edited. \
                                    Make sure that all definitions of {key} for {name} are in a single file."),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    });

                    // Don't warn more than once
                    *property = None;
                }
            });
        }
    }

    // Note: Both validation and CSS stub generation walk "composes" in
    // post-order, visiting imported names first and each name only once.
    fn visit_composes(
        &self,
        i: usize,
        r: ast::Ref,
        visited: &mut HashSet<ast::Ref>,
        visit: &mut impl FnMut(usize, ast::Ref),
    ) {
        if !visited.insert(r) {
            return;
        }
        let LinkerRepr::CSS(css) = &self.graph.files[i].repr else { return };
        if let Some(composes) = css.ast.composes.get(&r) {
            for name in &composes.imported_names {
                let record = &css.import_records[name.import_record_index as usize];
                if record.source_index.is_valid() {
                    let other = record.source_index.get_index() as usize;
                    if let LinkerRepr::CSS(repr) = &self.graph.files[other].repr {
                        if let Some(name) = repr.ast.local_scope.get(name.alias) {
                            self.visit_composes(other, name.r#ref, visited, visit);
                        }
                    }
                }
            }
            for name in &composes.names {
                self.visit_composes(i, name.r#ref, visited, visit);
            }
        }
        visit(i, r);
    }

    fn generate_code_for_lazy_export(&mut self, source_index: u32, stmts: &'g mut arena::Vec<'g, Stmt<'g>>) {
        let i = source_index as usize;
        let file = &self.graph.files[i];
        let js = file.js();
        let alloc = self.alloc;
        let input = file.input_file;
        let entry = file.is_entry_point();
        let module_ref = js.ast.module_ref;

        // Grab the lazy expression
        let part = js.parts.last().expect("Internal error");
        let [stmt] = part.stmts else { panic!("Internal error") };
        let S::SLazyExport(lazy) = &stmt.data else { panic!("Internal error") };
        // Note: This tree is cached and shared across links.
        let mut lazy_value = lazy.value.clone_in(alloc);

        // If this JavaScript file is a stub from a CSS file, populate the exports of
        // this JavaScript stub with the local names from that CSS file. This is done
        // now instead of earlier because we need the whole bundle to be present.
        if js.css_source_index.is_valid() {
            let css_index = js.css_source_index.get_index() as usize;
            if let LinkerRepr::CSS(css) = &self.graph.files[css_index].repr {
                let mut exports = js_ast::EObject::default();
                for &local in &css.ast.local_symbols {
                    let name_of_symbol = |r, loc| Expr {
                        loc,
                        data: E::ENameOfSymbol(alloc.new_box(js_ast::ENameOfSymbol { r#ref: r, ..Default::default() })),
                    };
                    let mut value = name_of_symbol(local.r#ref, local.loc);
                    let mut parts = alloc.new_vec();
                    self.visit_composes(css_index, local.r#ref, &mut HashSet::default(), &mut |_, r| {
                        if r != local.r#ref {
                            parts.push(
                                alloc,
                                js_ast::TemplatePart {
                                    value: name_of_symbol(r, Default::default()),
                                    tail_cooked: &[b' ' as u16],
                                    ..Default::default()
                                },
                            );
                        }
                    });

                    if !parts.is_empty() {
                        parts.push(alloc, js_ast::TemplatePart { value, ..Default::default() });
                        value = Expr {
                            loc: local.loc,
                            data: E::ETemplate(alloc.new_box(js_ast::ETemplate { parts, ..Default::default() })),
                        };
                    }
                    exports.properties.push(
                        alloc,
                        js_ast::Property {
                            key: Expr {
                                loc: local.loc,
                                data: E::EString(alloc.new_box(js_ast::EString {
                                    value: alloc.slice(&helpers::string_to_utf16(
                                        self.graph.symbols.get(local.r#ref).original_name,
                                    )),
                                    ..Default::default()
                                })),
                            },
                            value_or_nil: Some(value),
                            ..Default::default()
                        },
                    );
                }
                lazy_value.data = E::EObject(alloc.new_box(exports));
            }
        }

        // Use "module.exports = value" for CommonJS-style modules
        if js.exports_kind == ExportsCommonJS {
            let loc = lazy_value.loc;
            stmts.push(
                alloc,
                js_ast::assign_stmt(
                    alloc,
                    Expr {
                        loc,
                        data: E::EDot(alloc.new_box(js_ast::EDot {
                            target: Expr {
                                loc,
                                data: E::EIdentifier(
                                    alloc.new_box(js_ast::EIdentifier { r#ref: module_ref, ..Default::default() }),
                                ),
                            },
                            name: "exports",
                            name_loc: loc,
                            ..Default::default()
                        })),
                    },
                    lazy_value,
                ),
            );
            self.graph.files[i].js_mut().parts.last_mut().unwrap().stmts = stmts;
            self.graph.generate_symbol_import_and_use(source_index, 0, module_ref, 1, source_index);
            return;
        }

        // Otherwise, generate ES6 export statements. These are added as additional
        // parts so they can be tree shaken individually.
        let begin = js.parts.len();
        self.graph.files[i].js_mut().parts.last_mut().unwrap().stmts = &[];

        // Generate a new symbol and link the export into the graph for tree shaking
        let mut generate_export = |loc, name: &'g [u8], alias: &'g str| {
            let r = self.graph.generate_new_symbol(source_index, ast::SymbolOther, name);
            let part_index = self.graph.add_part_to_file(
                source_index,
                LinkerPart {
                    declared_symbols: vec![js_ast::DeclaredSymbol { r#ref: r, is_top_level: true }],
                    can_be_removed_if_unused: true,
                    ..Default::default()
                },
            );
            self.graph.generate_symbol_import_and_use(source_index, part_index, module_ref, 1, source_index);
            let meta = &mut self.graph.files[i].js_mut().meta;
            meta.top_level_symbol_to_parts_overlay.insert(r, vec![part_index]);
            meta.resolved_exports
                .insert(alias, graph::ExportData { r#ref: r, name_loc: loc, source_index, ..Default::default() });
            r
        };

        // Unwrap JSON objects into separate top-level variables. This improves tree-
        // shaking by letting you only import part of a JSON file.
        //
        // But don't do this for files loaded via "with { type: 'json' }" as that
        // behavior is specified to not export anything except for the "default"
        // export: https://github.com/tc39/proposal-json-modules
        if let E::EObject(object) = &lazy_value.data {
            if input.loader != config::LoaderWithTypeJSON {
                for property in &object.properties {
                    let E::EString(key) = &property.key.data else { continue };
                    if entry
                        && !js_ast::is_identifier_utf16(key.value)
                        && self.options.unsupported_js_features.has(compat::ARBITRARY_MODULE_NAMESPACE_NAMES)
                    {
                        continue;
                    }
                    let name = helpers::utf16_to_string(key.value);
                    if name == b"default" {
                        continue;
                    }
                    let name = alloc.slice(&name);
                    // Note: Symbols retain arbitrary bytes. The shared graph's
                    // export aliases are &str, even for invalid UTF-16 JSON keys.
                    let alias =
                        std::str::from_utf8(name).unwrap_or_else(|_| alloc.str(&go_std::utf8::to_string_like_go(name)));
                    let loc = property.key.loc;
                    let r = generate_export(loc, name, alias);

                    // This initializes the generated variable with a copy of the property
                    // value, which is INCORRECT for values that are objects/arrays because
                    // they will have separate object identity. This is fixed up later in
                    // "generateCodeForFileInChunkJS" by changing the object literal to
                    // reference this generated variable instead.
                    //
                    // Changing the object literal is deferred until that point instead of
                    // doing it now because we only want to do this for top-level variables
                    // that actually end up being used, and we don't know which ones will
                    // end up actually being used at this point (since import binding hasn't
                    // happened yet). So we need to wait until after tree shaking happens.
                    // Note: Clone the property value as the default object owns the original.
                    stmts.push(
                        alloc,
                        Stmt {
                            loc,
                            data: S::SLocal(alloc.new_box(js_ast::SLocal {
                                is_export: true,
                                decls: alloc.vec_from_iter([js_ast::Decl {
                                    binding: js_ast::Binding {
                                        loc,
                                        data: js_ast::B::BIdentifier(js_ast::BIdentifier { r#ref: r }),
                                    },
                                    value_or_nil: property.value_or_nil.clone_in(alloc),
                                }]),
                                ..Default::default()
                            })),
                        },
                    );
                }
            }
        }

        // Generate the default export
        let loc = lazy_value.loc;
        let r =
            generate_export(loc, alloc.str(&format!("{}_default", input.source.identifier_name)).as_bytes(), "default");
        stmts.push(
            alloc,
            Stmt {
                loc,
                data: S::SExportDefault(alloc.new_box(js_ast::SExportDefault {
                    default_name: ast::LocRef { loc, r#ref: r },
                    value: Stmt {
                        loc,
                        data: S::SExpr(alloc.new_box(js_ast::SExpr { value: lazy_value, ..Default::default() })),
                    },
                })),
            },
        );

        // Note: One owned vector per file, with a one-statement slice for each
        // generated part. No slice is borrowed until the vector stops growing.
        for (part, stmt) in self.graph.files[i].js_mut().parts[begin..].iter_mut().zip(stmts.iter()) {
            part.stmts = std::slice::from_ref(stmt);
        }
    }
}

impl<'g> LinkerContext<'g, '_> {
    fn create_exports_for_file(&mut self, source_index: u32, stmts: &'g mut arena::Vec<'g, Stmt<'g>>) {
        ////////////////////////////////////////////////////////////////////////////////
        // WARNING: This method is run in parallel over all files. Do not mutate data
        // for other files within this method or you will create a data race.
        ////////////////////////////////////////////////////////////////////////////////
        let i = source_index as usize;
        let repr = self.graph.files[i].js();
        let alloc = self.alloc;
        let identifier = |r| Expr {
            data: E::EIdentifier(alloc.new_box(js_ast::EIdentifier { r#ref: r, ..Default::default() })),
            ..Default::default()
        };

        // Generate a getter per export
        let mut properties = alloc.vec_with_capacity(repr.meta.sorted_and_filtered_export_aliases.len());
        let mut dependencies = Vec::new();
        let mut symbol_uses = HashMap::default();
        for &alias in &repr.meta.sorted_and_filtered_export_aliases {
            let export = &repr.meta.resolved_exports[alias];
            let (mut r, mut index) = (export.r#ref, export.source_index);

            // If this is an export of an import, reference the symbol that the import
            // was eventually resolved to. We need to do this because imports have
            // already been resolved by this point, so we can't generate a new import
            // and have that be resolved later.
            if let Some(data) = self.graph.files[index as usize].js().meta.imports_to_bind.get(&r) {
                r = data.r#ref;
                index = data.source_index;
                dependencies.extend_from_slice(&data.re_exports);
            }

            // Exports of imports need EImportIdentifier in case they need to be re-
            // written to a property access later on
            let value = if self.graph.symbols.get(r).namespace_alias.is_some() {
                Expr {
                    data: E::EImportIdentifier(
                        alloc.new_box(js_ast::EImportIdentifier { r#ref: r, ..Default::default() }),
                    ),
                    ..Default::default()
                }
            } else {
                identifier(r)
            };

            // Add a getter property
            let body = js_ast::FnBody {
                block: js_ast::SBlock {
                    stmts: alloc.vec_from_iter([Stmt {
                        loc: value.loc,
                        data: S::SReturn(alloc.new_box(js_ast::SReturn { value_or_nil: Some(value) })),
                    }]),
                    ..Default::default()
                },
                ..Default::default()
            };
            let getter = if self.options.unsupported_js_features.has(compat::ARROW) {
                E::EFunction(alloc.new_box(js_ast::EFunction {
                    r#fn: js_ast::Fn { body, ..Default::default() },
                    ..Default::default()
                }))
            } else {
                E::EArrow(alloc.new_box(js_ast::EArrow { prefer_expr: true, body, ..Default::default() }))
            };

            // Special case for __proto__ property: use a computed property
            // name to avoid it being treated as the object's prototype
            let mut flags = js_ast::PropertyFlags::default();
            if alias == "__proto__" && !self.options.unsupported_js_features.has(compat::OBJECT_EXTENSIONS) {
                flags |= js_ast::PROPERTY_IS_COMPUTED;
            }

            properties.push(
                alloc,
                js_ast::Property {
                    flags,
                    key: Expr {
                        data: E::EString(alloc.new_box(js_ast::EString {
                            value: alloc.slice(&helpers::string_to_utf16(alias.as_bytes())),
                            ..Default::default()
                        })),
                        ..Default::default()
                    },
                    value_or_nil: Some(Expr { data: getter, ..Default::default() }),
                    ..Default::default()
                },
            );
            symbol_uses.insert(r, js_ast::SymbolUse { count_estimate: 1 });

            // Make sure the part that declares the export is included
            for &part_index in self.graph.files[index as usize].js().top_level_symbol_to_parts(r) {
                // Use a non-local dependency since this is likely from a different
                // file if it came in through an export star
                dependencies.push(Dependency { source_index: index, part_index });
            }
        }

        let mut declared_symbols = Vec::new();
        let exports_ref = repr.ast.exports_ref;

        // Prefix this part with "var exports = {}" if this isn't a CommonJS entry point
        if repr.meta.needs_exports_variable {
            stmts.push(
                alloc,
                Stmt {
                    data: S::SLocal(alloc.new_box(js_ast::SLocal {
                        decls: alloc.vec_from_iter([js_ast::Decl {
                            binding: js_ast::Binding {
                                data: js_ast::B::BIdentifier(js_ast::BIdentifier { r#ref: exports_ref }),
                                ..Default::default()
                            },
                            value_or_nil: Some(Expr {
                                data: E::EObject(alloc.new_box(js_ast::EObject::default())),
                                ..Default::default()
                            }),
                        }]),
                        ..Default::default()
                    })),
                    ..Default::default()
                },
            );
            declared_symbols.push(js_ast::DeclaredSymbol { r#ref: exports_ref, is_top_level: true });
        }

        // "__export(exports, { foo: () => foo })"
        let mut export_ref = ast::INVALID_REF;
        let has_properties = !properties.is_empty();
        if has_properties {
            let runtime = self.graph.files[runtime::SOURCE_INDEX as usize].js();
            export_ref = self.runtime_export_ref();
            let call = js_ast::ECall {
                target: identifier(export_ref),
                args: alloc.vec_from_iter([
                    identifier(exports_ref),
                    Expr {
                        data: E::EObject(alloc.new_box(js_ast::EObject { properties, ..Default::default() })),
                        ..Default::default()
                    },
                ]),
                ..Default::default()
            };
            stmts.push(
                alloc,
                Stmt {
                    data: S::SExpr(alloc.new_box(js_ast::SExpr {
                        value: Expr { data: E::ECall(alloc.new_box(call)), ..Default::default() },
                        ..Default::default()
                    })),
                    ..Default::default()
                },
            );

            // Make sure this file depends on the "__export" symbol
            for &part_index in runtime.top_level_symbol_to_parts(export_ref) {
                dependencies.push(Dependency { source_index: runtime::SOURCE_INDEX, part_index });
            }
        }

        // Decorate "module.exports" with the "__esModule" flag to indicate that
        // we used to be an ES module. This is done by wrapping the exports object
        // instead of by mutating the exports object because other modules in the
        // bundle (including the entry point module) may do "import * as" to get
        // access to the exports object and should NOT see the "__esModule" flag.
        if repr.meta.force_include_exports_for_entry_point && self.options.output_format == config::FormatCommonJS {
            let runtime = self.graph.files[runtime::SOURCE_INDEX as usize].js();
            let to_common_js = runtime.ast.named_exports.get("__toCommonJS").copied().unwrap_or_default().r#ref;

            // "module.exports = __toCommonJS(exports);"
            stmts.push(
                alloc,
                js_ast::assign_stmt(
                    alloc,
                    Expr {
                        data: E::EDot(alloc.new_box(js_ast::EDot {
                            target: identifier(self.unbound_module_ref),
                            name: "exports",
                            ..Default::default()
                        })),
                        ..Default::default()
                    },
                    Expr {
                        data: E::ECall(alloc.new_box(js_ast::ECall {
                            target: identifier(to_common_js),
                            args: alloc.vec_from_iter([identifier(exports_ref)]),
                            ..Default::default()
                        })),
                        ..Default::default()
                    },
                ),
            );
        }

        // No need to generate a part if it'll be empty
        if !stmts.is_empty() {
            let repr = self.graph.files[i].js_mut();
            // Make sure the CommonJS closure, if there is one, includes "exports"
            if has_properties {
                repr.uses_exports_ref = true;
            }
            // Initialize the part that was allocated for us earlier. The information
            // here will be used after this during tree shaking.
            repr.parts[NS_EXPORT_PART_INDEX as usize] = LinkerPart {
                stmts,
                symbol_uses,
                dependencies,
                declared_symbols,
                // This can be removed if nothing uses it
                can_be_removed_if_unused: true,

                // Make sure this is trimmed if unused even if tree shaking is disabled
                force_tree_shaking: true,
                ..Default::default()
            };

            // Pull in the "__export" symbol if it was used
            if export_ref != ast::INVALID_REF {
                repr.meta.needs_export_symbol_from_runtime = true;
            }
        }
    }

    fn create_wrapper_for_file(&mut self, source_index: u32) {
        let i = source_index as usize;
        let js = self.graph.files[i].js();
        let ast = js.ast;
        let top_level = |r| js_ast::DeclaredSymbol { r#ref: r, is_top_level: true };
        let (runtime_ref, declared_symbols) = match js.meta.wrap {
            // If this is a CommonJS file, we're going to need to generate a wrapper
            // for the CommonJS closure. That will end up looking something like this:
            //
            //   var require_foo = __commonJS((exports, module) => {
            //     ...
            //   });
            //
            // However, that generation is special-cased for various reasons and is
            // done later on. Still, we're going to need to ensure that this file
            // both depends on the "__commonJS" symbol and declares the "require_foo"
            // symbol. Instead of special-casing this during the reachability analysis
            // below, we just append a dummy part to the end of the file with these
            // dependencies and let the general-purpose reachability analysis take care
            // of it.
            WrapCJS => (
                self.cjs_runtime_ref,
                vec![top_level(ast.exports_ref), top_level(ast.module_ref), top_level(ast.wrapper_ref)],
            ),
            // If this is a lazily-initialized ESM file, we're going to need to
            // generate a wrapper for the ESM closure. That will end up looking
            // something like this:
            //
            //   var init_foo = __esm(() => {
            //     ...
            //   });
            //
            // This depends on the "__esm" symbol and declares the "init_foo" symbol
            // for similar reasons to the CommonJS closure above.
            WrapESM => (self.esm_runtime_ref, vec![top_level(ast.wrapper_ref)]),
            WrapNone => return,
        };

        // Generate the dummy part
        let runtime = self.graph.files[runtime::SOURCE_INDEX as usize].js();
        let dependencies = runtime
            .top_level_symbol_to_parts(runtime_ref)
            .iter()
            .map(|&part_index| Dependency { source_index: runtime::SOURCE_INDEX, part_index })
            .collect();
        let part_index = self.graph.add_part_to_file(
            source_index,
            LinkerPart {
                symbol_uses: [(ast.wrapper_ref, js_ast::SymbolUse { count_estimate: 1 })].into_iter().collect(),
                declared_symbols,
                dependencies,
                ..Default::default()
            },
        );
        self.graph.files[i].js_mut().meta.wrapper_part_index = ast::make_index32(part_index);
        self.graph.generate_symbol_import_and_use(source_index, part_index, runtime_ref, 1, runtime::SOURCE_INDEX);
    }
}
