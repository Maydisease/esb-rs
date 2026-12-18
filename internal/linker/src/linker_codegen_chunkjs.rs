//! Symbol renaming and JavaScript chunks from "internal/linker/linker.go".
#![allow(dead_code)]

use crate::linker_codegen::{parallel_for, ChunkMetadata, LegalCommentEntry};
use crate::linker_codegen_chunks::template_path;
use crate::linker_codegen_js::{print_tree, CompileResultJS, PrintContext};
use crate::linker_codegen_sourcemap::CompileResultForSourceMap;
use crate::types::{ChunkInfo, ChunkRepr, LinkerContext};
use go_std::FxHashMap as HashMap;
use js_ast::S;

fn js_repr<'a, 'g>(file: &'a graph::LinkerFile<'g>) -> &'a graph::LinkerJSRepr<'g> {
    let graph::LinkerRepr::JS(repr) = &file.repr else { unreachable!() };
    repr
}

impl<'g> PrintContext<'_, 'g, '_> {
    pub(crate) fn rename_symbols_in_chunk(
        &self,
        chunk: &ChunkInfo<'g>,
        files_in_order: &[u32],
        timer: &helpers::Timer,
    ) -> Box<dyn renamer::Renamer + '_> {
        let phase = if self.options.minify_identifiers { "Minify symbols" } else { "Rename symbols" };
        timer.begin(phase);
        // Determine the reserved names (e.g. can't generate the name "if")
        timer.begin("Compute reserved names");
        let files = &self.graph.files;
        let modules: Vec<_> = files_in_order.iter().map(|&i| js_repr(&files[i as usize])).collect();
        // Note: Go copies the top-level scope. The cached AST is immutable here.
        // Include linker-generated names in the reserved names and in CJS scopes,
        // borrowing the parser's original scope tree whenever it is unchanged.
        let mut overlays = HashMap::default();
        for (&i, repr) in files_in_order.iter().zip(&modules) {
            let ast = repr.ast;
            if repr.module_scope_generated != ast.scopes[ast.module_scope].generated {
                let mut scopes = js_ast::ScopeTree {
                    scopes: ast
                        .scopes
                        .scopes
                        .iter()
                        .map(|s| js_ast::Scope {
                            members: s.members.clone(),
                            generated: s.generated.clone(),
                            children: s.children.clone(),
                            contains_direct_eval: s.contains_direct_eval,
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                };
                scopes[ast.module_scope].generated.clone_from(&repr.module_scope_generated);
                overlays.insert(i, scopes);
            }
        }
        let scope_tree = |i: u32| overlays.get(&i).unwrap_or(&js_repr(&files[i as usize]).ast.scopes);
        let module_scopes: Vec<_> =
            files_in_order.iter().zip(&modules).map(|(&i, repr)| (scope_tree(i), repr.ast.module_scope)).collect();
        let mut reserved_names = renamer::compute_reserved_names(&module_scopes, &self.graph.symbols);
        // Node contains code that scans CommonJS modules in an attempt to statically
        // detect the set of export names that a module will use. However, it doesn't
        // do any scope analysis so it can be fooled by local variables with the same
        // name as the CommonJS module-scope variables "exports" and "module". Avoid
        // using these names in this case even if there is not a risk of a name
        // collision because there is still a risk of node incorrectly detecting
        // something in a nested scope as a top-level export. Here's a case where
        // this happened: https://github.com/evanw/esbuild/issues/3544
        if self.options.output_format == config::FormatCommonJS && self.options.platform == config::PlatformNode {
            reserved_names.insert(b"exports".to_vec(), 1);
            reserved_names.insert(b"module".to_vec(), 1);
        }

        // These are used to implement bundling, and need to be free for use
        if self.options.mode != config::ModePassThrough {
            reserved_names.insert(b"require".to_vec(), 1);
            reserved_names.insert(b"Promise".to_vec(), 1);
        }
        timer.end("Compute reserved names");

        // Make sure imports get a chance to be renamed too
        let ChunkRepr::JS(chunk_repr) = &chunk.chunk_repr else { unreachable!() };
        let stable_source_indices = &self.graph.stable_source_indices;
        let mut sorted_imports_from_other_chunks: Vec<_> =
            chunk_repr.imports_from_other_chunks.values().flatten().map(|item| item.r#ref).collect();
        sorted_imports_from_other_chunks
            .sort_by_key(|r| (stable_source_indices[r.source_index as usize], r.inner_index));

        // Minification uses frequency analysis to give shorter names to more frequent symbols
        if self.options.minify_identifiers {
            // Determine the first top-level slot (i.e. not in a nested scope)
            let mut first_top_level_slots = ast::SlotCounts::default();
            for repr in &modules {
                first_top_level_slots.union_max(repr.ast.nested_scope_slot_counts);
            }
            let mut r = renamer::new_minify_renamer(&self.graph.symbols, first_top_level_slots, reserved_names);

            // Accumulate nested symbol usage counts
            timer.begin("Accumulate symbol counts");
            timer.begin("Parallel phase");
            let mut all_top_level_symbols = vec![Vec::new(); modules.len()];
            let mut freq = ast::CharFreq::default();
            for repr in &modules {
                // Do this outside of the goroutine because it's not atomic
                if let Some(char_freq) = &repr.ast.char_freq {
                    freq.include(char_freq);
                }
            }
            let count = |index: usize, top_level_symbols: &mut renamer::StableSymbolCountArray| {
                let repr = modules[index];
                if repr.uses_exports_ref {
                    r.accumulate_symbol_count(top_level_symbols, repr.ast.exports_ref, 1, stable_source_indices);
                }
                if repr.uses_module_ref {
                    r.accumulate_symbol_count(top_level_symbols, repr.ast.module_ref, 1, stable_source_indices);
                }
                for part in &repr.parts {
                    if !part.is_live {
                        // Skip the part if it's not in this chunk
                        continue;
                    }
                    // Accumulate symbol use counts
                    r.accumulate_symbol_use_counts(top_level_symbols, &part.symbol_uses, stable_source_indices);
                    // Make sure to also count the declaration in addition to the uses
                    for declared in &part.declared_symbols {
                        r.accumulate_symbol_count(top_level_symbols, declared.r#ref, 1, stable_source_indices);
                    }
                }
                top_level_symbols.sort_by_key(renamer::StableSymbolCount::sort_key);
            };
            // Note: Bound native workers instead of creating a thread per file.
            parallel_for(&mut all_top_level_symbols, count);
            timer.end("Parallel phase");

            // Accumulate top-level symbol usage counts
            timer.begin("Serial phase");
            let capacity =
                sorted_imports_from_other_chunks.len() + all_top_level_symbols.iter().map(Vec::len).sum::<usize>();
            let mut top_level_symbols = Vec::with_capacity(capacity);
            for stable in sorted_imports_from_other_chunks {
                r.accumulate_symbol_count(&mut top_level_symbols, stable, 1, stable_source_indices);
            }
            for array in all_top_level_symbols {
                top_level_symbols.extend(array);
            }
            r.allocate_top_level_symbol_slots(&top_level_symbols);
            timer.end("Serial phase");
            timer.end("Accumulate symbol counts");

            // Add all of the character frequency histograms for all files in this
            // chunk together, then use it to compute the character sequence used to
            // generate minified names. This results in slightly better gzip compression
            // over assigning minified names in order (i.e. "a b c ..."). Even though
            // it's a very small win, we still do it because it's simple to do and very
            // cheap to compute.
            let minifier = ast::default_name_minifier_js().shuffle_by_char_freq(&freq);
            timer.begin("Assign names by frequency");
            r.assign_names_by_frequency(&minifier);
            timer.end("Assign names by frequency");
            timer.end(phase);
            return Box::new(r);
        }

        // When we're not minifying, just append numbers to symbol names to avoid collisions
        let mut r = renamer::new_number_renamer(&self.graph.symbols, reserved_names);
        let mut nested_scopes = HashMap::default();

        timer.begin("Add top-level symbols");
        for stable in sorted_imports_from_other_chunks {
            r.add_top_level_symbol(stable);
        }
        for (&source_index, repr) in files_in_order.iter().zip(modules) {
            let mut scopes = Vec::new();
            // Modules wrapped in a CommonJS closure look like this:
            //
            //   // foo.js
            //   var require_foo = __commonJS((exports, module) => {
            //     exports.foo = 123;
            //   });
            //
            // The symbol "require_foo" is stored in "file.ast.WrapperRef". We want
            // to be able to minify everything inside the closure without worrying
            // about collisions with other CommonJS modules. Set up the scopes such
            // that it appears as if the file was structured this way all along. It's
            // not completely accurate (e.g. we don't set the parent of the module
            // scope to this new top-level scope) but it's good enough for the
            // renaming code.
            if repr.meta.wrap == graph::WrapCJS {
                r.add_top_level_symbol(repr.ast.wrapper_ref);

                // External import statements will be hoisted outside of the CommonJS
                // wrapper if the output format supports import statements. We need to
                // add those symbols to the top-level scope to avoid causing name
                // collisions. This code special-cases only those symbols.
                if self.options.output_format.keep_esm_import_export_syntax() {
                    let external = |index: u32| !repr.import_records[index as usize].source_index.is_valid();
                    for part in &repr.parts {
                        for stmt in part.stmts {
                            match &stmt.data {
                                S::SImport(s) if external(s.import_record_index) => {
                                    r.add_top_level_symbol(s.namespace_ref);
                                    if let Some(default_name) = s.default_name {
                                        r.add_top_level_symbol(default_name.r#ref);
                                    }
                                    if let Some(items) = &s.items {
                                        for item in items {
                                            r.add_top_level_symbol(item.name.r#ref);
                                        }
                                    }
                                }
                                S::SExportStar(s) if external(s.import_record_index) => {
                                    r.add_top_level_symbol(s.namespace_ref);
                                }
                                S::SExportFrom(s) if external(s.import_record_index) => {
                                    r.add_top_level_symbol(s.namespace_ref);
                                    for item in &s.items {
                                        r.add_top_level_symbol(item.name.r#ref);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                nested_scopes.insert(source_index, vec![repr.ast.module_scope]);
                continue;
            }

            // Modules wrapped in an ESM closure look like this:
            //
            //   // foo.js
            //   var foo, foo_exports = {};
            //   __export(foo_exports, {
            //     foo: () => foo
            //   });
            //   let init_foo = __esm(() => {
            //     foo = 123;
            //   });
            //
            // The symbol "init_foo" is stored in "file.ast.WrapperRef". We need to
            // minify everything inside the closure without introducing a new scope
            // since all top-level variables will be hoisted outside of the closure.
            if repr.meta.wrap == graph::WrapESM {
                r.add_top_level_symbol(repr.ast.wrapper_ref);
            }
            // Rename each top-level symbol declaration in this chunk
            for part in &repr.parts {
                if part.is_live {
                    for declared in &part.declared_symbols {
                        if declared.is_top_level {
                            r.add_top_level_symbol(declared.r#ref);
                        }
                    }
                    scopes.extend_from_slice(&part.scopes);
                }
            }
            nested_scopes.insert(source_index, scopes);
        }
        timer.end("Add top-level symbols");

        // Recursively rename symbols in child scopes now that all top-level
        // symbols have been renamed. This is done in parallel because the symbols
        // inside nested scopes are independent and can't conflict.
        timer.begin("Assign names by scope");
        let roots = nested_scopes.iter().map(|(&i, scopes)| (i, (scope_tree(i), scopes.as_slice()))).collect();
        r.assign_names_by_scope(&roots);
        timer.end("Assign names by scope");
        timer.end(phase);
        Box::new(r)
    }
}

impl<'g> PrintContext<'_, 'g, '_> {
    pub(crate) fn generate_chunk_js(&self, chunk: &mut ChunkInfo<'g>) -> Option<ChunkMetadata<'g>> {
        let timer = self.timer.fork();
        let template = template_path(self.fs.as_ref(), self.options, self.graph, chunk, None);
        let time_name = timer
            .is_enabled()
            .then(|| format!("Generate chunk {}", go_std::strconv::quote(go_std::path::clean(&template).as_ref())));
        if let Some(name) = &time_name {
            timer.begin(name);
        }

        let ChunkRepr::JS(chunk_repr) = &chunk.chunk_repr else { unreachable!() };
        let runtime = js_repr(&self.graph.files[runtime::SOURCE_INDEX as usize]).ast;
        let runtime_members = &runtime.scopes[runtime.module_scope].members;
        let follow = |name: &[u8]| {
            ast::follow_symbols(&self.graph.symbols, runtime_members.get(name).copied().unwrap_or_default().r#ref)
        };
        let to_common_js_ref = follow(b"__toCommonJS");
        let to_esm_ref = follow(b"__toESM");
        let runtime_require_ref = follow(b"__require");
        let renamer = self.rename_symbols_in_chunk(chunk, &chunk_repr.files_in_chunk_in_order, &timer);
        let r = renamer.as_ref();
        let data_for_source_maps = (self.data_for_source_maps)();
        let options = self.options;

        // Note: This contains placeholders instead of what the placeholders are
        // substituted with. That should be fine though because this should only
        // ever be used for figuring out how many "../" to add to a relative path
        // from a chunk whose final path hasn't been calculated yet to a chunk
        // whose final path has already been calculated. That and placeholders are
        // never substituted with something containing a "/" so substitution should
        // never change the "../" count.
        let chunk_abs_dir = self.fs.dir(&self.fs.join(&[options.abs_output_dir.as_bytes(), &template]));

        // Generate JavaScript for each file in parallel
        timer.begin("Print JavaScript files");
        let ranges: Vec<_> = chunk_repr
            .parts_in_chunk_in_order
            .iter()
            .copied()
            // Skip the runtime in test output
            .filter(|part| part.source_index != runtime::SOURCE_INDEX || !options.omit_runtime_for_tests)
            .collect();
        let mut compile_results: Vec<_> = ranges.iter().map(|_| CompileResultJS::default()).collect();
        // Note: Use bounded native workers and preserve the order of the ranges.
        parallel_for(&mut compile_results, |i, result| {
            *result = self
                .recover_internal_error(ranges[i].source_index, || {
                    self.generate_code_for_file_in_chunk_js(
                        r,
                        ranges[i],
                        to_common_js_ref,
                        to_esm_ref,
                        runtime_require_ref,
                        &data_for_source_maps,
                    )
                })
                .unwrap_or_default();
        });

        // Also generate the cross-chunk binding code
        let (cross_chunk_prefix, cross_chunk_suffix, json_metadata_imports) = {
            // Indent the file if everything is wrapped in an IIFE
            let print_options = || js_printer::Options {
                indent: isize::from(options.output_format == config::FormatIIFE),
                output_format: options.output_format,
                minify_identifiers: options.minify_identifiers,
                minify_whitespace: options.minify_whitespace,
                minify_syntax: options.minify_syntax,
                line_limit: options.line_limit,
                needs_metafile: options.needs_metafile,
                metafile_format: options.metafile_format,
                ..Default::default()
            };
            let records = chunk
                .cross_chunk_imports
                .iter()
                .map(|import| ast::ImportRecord {
                    kind: import.import_kind,
                    path: logger::Path {
                        text: self.chunk_keys[import.chunk_index as usize].clone(),
                        ..Default::default()
                    },
                    flags: ast::SHOULD_NOT_BE_EXTERNAL_IN_METAFILE | ast::CONTAINS_UNIQUE_KEY,
                    ..Default::default()
                })
                .collect();
            // Note: Print trees own their statements. Clone the cross-chunk
            // statements into a short-lived arena, leaving the chunk intact.
            let scratch = arena::Arena::new();
            let alloc = scratch.alloc();
            let prefix = print_tree(
                alloc
                    .vec_from_iter(chunk_repr.cross_chunk_prefix_stmts.iter().map(|stmt| stmt.clone_into_arena(alloc))),
                records,
            );
            let suffix = print_tree(
                alloc
                    .vec_from_iter(chunk_repr.cross_chunk_suffix_stmts.iter().map(|stmt| stmt.clone_into_arena(alloc))),
                vec![],
            );
            let result = js_printer::print(&prefix, &self.graph.symbols, r, print_options());
            (
                result.js,
                js_printer::print(&suffix, &self.graph.symbols, r, print_options()).js,
                result.json_metadata_imports,
            )
        };

        // Generate the exports for the entry point, if there are any
        let entry_point_tail = if chunk.is_entry_point {
            self.generate_entry_point_tail_js(r, to_common_js_ref, to_esm_ref, chunk.source_index)
        } else {
            CompileResultJS::default()
        };
        drop(renamer);

        timer.end("Print JavaScript files");
        timer.begin("Join JavaScript files");

        let mut j = helpers::Joiner::default();
        let mut prev_offset = sourcemap::LineColumnOffset::default();

        // Optionally strip whitespace
        let mut indent = "";
        let (space, newline) = if options.minify_whitespace { ("", "") } else { (" ", "\n") };
        let mut newline_before_comment = false;
        let mut is_executable = false;

        // Start with the hashbang if there is one. This must be done before the
        // banner because it only works if it's literally the first character.
        if chunk.is_entry_point {
            let repr = js_repr(&self.graph.files[chunk.source_index as usize]);
            if !repr.ast.hashbang.is_empty() {
                let mut hashbang = repr.ast.hashbang.to_vec();
                hashbang.push(b'\n');
                prev_offset.advance_bytes(&hashbang);
                j.add_bytes(hashbang);
                newline_before_comment = true;
                is_executable = true;
            }
        }

        // Then emit the banner after the hashbang. This must come before the
        // "use strict" directive below because some people use the banner to
        // emit a hashbang, which must be the first thing in the file.
        if !options.js_banner.is_empty() {
            prev_offset.advance_bytes(&options.js_banner);
            prev_offset.advance_string("\n");
            j.add_bytes(options.js_banner.as_ref());
            j.add_string("\n");
            newline_before_comment = true;
        }

        // Add the top-level directive if present (but omit "use strict" in ES
        // modules because all ES modules are automatically in strict mode)
        if chunk.is_entry_point {
            let repr = js_repr(&self.graph.files[chunk.source_index as usize]);
            for &directive in &repr.ast.directives {
                if directive != b"use strict" || options.output_format != config::FormatESModule {
                    let mut quoted = helpers::quote_for_json(directive, options.ascii_only);
                    quoted.push(b';');
                    quoted.extend_from_slice(newline.as_bytes());
                    prev_offset.advance_bytes(&quoted);
                    j.add_bytes(quoted);
                    newline_before_comment = true;
                }
            }
        }

        // Optionally wrap with an IIFE
        if options.output_format == config::FormatIIFE {
            indent = "  ";
            let mut text =
                if options.global_name.is_empty() { String::new() } else { self.generate_global_name_prefix() };
            if options.unsupported_js_features.has(compat::ARROW) {
                text += &format!("(function(){space}{{{newline}");
            } else {
                text += &format!("((){space}=>{space}{{{newline}");
            }
            prev_offset.advance_string(&text);
            j.add_string(text);
            newline_before_comment = false;
        }

        // Put the cross-chunk prefix inside the IIFE
        if !cross_chunk_prefix.is_empty() {
            newline_before_comment = true;
            prev_offset.advance_bytes(&cross_chunk_prefix);
            j.add_bytes(cross_chunk_prefix);
        }

        // Start the metadata
        let mut j_meta = helpers::Joiner::default();
        if options.needs_metafile {
            let fmt = |text: &'static [u8]| options.metafile_format.maybe_remove_whitespace(text);
            // Print imports
            let mut is_first_meta = true;
            j_meta.add_bytes(fmt(b"{\n      \"imports\": ["));
            for json in json_metadata_imports.into_iter().chain(
                compile_results
                    .iter_mut()
                    .flat_map(|result| std::mem::take(&mut result.print_result.json_metadata_imports)),
            ) {
                if is_first_meta {
                    is_first_meta = false;
                } else {
                    j_meta.add_string(",");
                }
                j_meta.add_string(json);
            }
            if !is_first_meta {
                j_meta.add_bytes(fmt(b"\n      "));
            }

            // Print exports
            j_meta.add_bytes(fmt(b"],\n      \"exports\": ["));
            let mut aliases = Vec::new();
            if options.output_format.keep_esm_import_export_syntax() {
                if chunk.is_entry_point {
                    let file_repr = js_repr(&self.graph.files[chunk.source_index as usize]);
                    if file_repr.meta.wrap == graph::WrapCJS {
                        aliases.push("default");
                    } else {
                        aliases.extend(file_repr.meta.resolved_exports.keys().copied());
                    }
                } else {
                    aliases.extend(chunk_repr.exports_to_other_chunks.values().map(String::as_str));
                }
            }
            aliases.sort(); // Sort for determinism
            for (i, alias) in aliases.iter().enumerate() {
                if i != 0 {
                    j_meta.add_string(",");
                }
                j_meta.add_bytes(fmt(b"\n        "));
                j_meta.add_bytes(helpers::quote_for_json(alias.as_bytes(), options.ascii_only));
            }
            if !aliases.is_empty() {
                j_meta.add_bytes(fmt(b"\n      "));
            }
            j_meta.add_bytes(fmt(b"],\n"));
            if chunk.is_entry_point {
                let path = self.graph.files[chunk.source_index as usize]
                    .input_file
                    .source
                    .pretty_paths
                    .select(options.metafile_path_style);
                j_meta.add_bytes(fmt(b"      \"entryPoint\": "));
                j_meta.add_bytes(helpers::quote_for_json(path.as_bytes(), options.ascii_only));
                j_meta.add_bytes(fmt(b",\n"));
            }
            if chunk_repr.has_css_chunk {
                j_meta.add_bytes(fmt(b"      \"cssBundle\": "));
                j_meta.add_bytes(helpers::quote_for_json(
                    &self.chunk_keys[chunk_repr.css_chunk_index as usize],
                    options.ascii_only,
                ));
                j_meta.add_bytes(fmt(b",\n"));
            }
            j_meta.add_bytes(fmt(b"      \"inputs\": {"));
        }

        // Concatenate the generated JavaScript chunks together
        let mut source_map_results: Vec<CompileResultForSourceMap> = Vec::new();
        let mut legal_comment_list = Vec::new();
        let mut meta_order = Vec::new();
        let mut meta_bytes = HashMap::<u32, Vec<_>>::default();
        let mut prev_file_name_comment = 0;
        for mut result in compile_results {
            let source_index = result.source_index;
            let file = self.graph.files[source_index as usize].input_file;
            let js_printer::PrintResult { js, extracted_legal_comments, source_map_chunk, .. } = result.print_result;
            if !extracted_legal_comments.is_empty() {
                legal_comment_list.push(LegalCommentEntry { source_index, comments: extracted_legal_comments });
            }

            // Add a comment with the file path before the file contents
            if options.mode == config::ModeBundle
                && !options.minify_whitespace
                && prev_file_name_comment != source_index
                && !js.is_empty()
            {
                if newline_before_comment {
                    prev_offset.advance_string("\n");
                    j.add_string("\n");
                }
                let path = file.source.pretty_paths.select(options.code_path_style);
                // Make sure newlines in the path can't cause a syntax error. This does
                // not minimize allocations because it's expected that this case never
                // comes up in practice.
                let path = path
                    .replace('\r', "\\r")
                    .replace('\n', "\\n")
                    .replace('\u{2028}', "\\u2028")
                    .replace('\u{2029}', "\\u2029");
                let text = format!("{indent}// {path}\n");
                prev_offset.advance_string(&text);
                j.add_string(text);
                prev_file_name_comment = source_index;
            }

            // Don't include the runtime in source maps
            if file.omit_from_source_maps_and_metafile {
                prev_offset.advance_bytes(&js);
            } else {
                // Save the offset to the start of the stored JavaScript
                result.generated_offset = prev_offset;
                // Ignore empty source map chunks
                if source_map_chunk.should_ignore {
                    prev_offset.advance_bytes(&js);
                    // Include a null entry in the source map
                    if !js.is_empty()
                        && options.source_map != config::SourceMapNone
                        && source_map_results.last().is_some_and(|prev| !prev.is_null_entry)
                    {
                        source_map_results.push(CompileResultForSourceMap {
                            source_index,
                            is_null_entry: true,
                            ..Default::default()
                        });
                    }
                } else {
                    prev_offset = sourcemap::LineColumnOffset::default();
                    // Include this file in the source map
                    if options.source_map != config::SourceMapNone {
                        source_map_results.push(CompileResultForSourceMap {
                            source_map_chunk,
                            generated_offset: result.generated_offset,
                            source_index,
                            ..Default::default()
                        });
                    }
                }

                // Include this file in the metadata
                if options.needs_metafile {
                    // Accumulate file sizes since a given file may be split into multiple parts
                    // Note: Split metadata pieces while the JS is still borrowed,
                    // before moving its backing buffer into the main joiner.
                    meta_bytes
                        .entry(source_index)
                        .or_insert_with(|| {
                            meta_order.push(source_index);
                            Vec::new()
                        })
                        .push(self.break_output_into_pieces(&js));
                }
            }

            // Put a newline before the next file path comment
            if !js.is_empty() {
                newline_before_comment = true;
            }
            j.add_bytes(js);
        }

        // Stick the entry point tail at the end of the file. Deliberately don't
        // include any source mapping information for this because it's automatically
        // generated and doesn't correspond to a location in the input file.
        j.add_bytes(entry_point_tail.print_result.js);

        // Put the cross-chunk suffix inside the IIFE
        if !cross_chunk_suffix.is_empty() {
            if newline_before_comment {
                j.add_string(newline);
            }
            j.add_bytes(cross_chunk_suffix);
        }

        // Optionally wrap with an IIFE
        if options.output_format == config::FormatIIFE {
            j.add_string(format!("}})();{newline}"));
        }
        // Make sure the file ends with a newline
        j.ensure_newline_at_end();
        let slash_tag: &[u8] =
            if options.unsupported_js_features.has(compat::INLINE_SCRIPT) { b"" } else { b"/script" };
        let external_legal_comments =
            self.maybe_append_legal_comments(options.legal_comments, legal_comment_list, &mut j, slash_tag);
        if !options.js_footer.is_empty() {
            j.add_bytes(options.js_footer.as_ref());
            j.add_string("\n");
        }

        // The JavaScript contents are done now that the source map comment is in
        let intermediate_output = self.break_joiner_into_pieces(j);
        timer.end("Join JavaScript files");

        if options.source_map != config::SourceMapNone {
            timer.begin("Generate source map");
            let can_have_shifts = !intermediate_output.pieces.is_empty();
            chunk.output_source_map = self.generate_source_map_for_chunk(
                &source_map_results,
                &chunk_abs_dir,
                &data_for_source_maps,
                can_have_shifts,
            );
            timer.end("Generate source map");
        }

        // End the metadata lazily. The final output size is not known until the
        // final import paths are substituted into the output pieces generated below.
        // Note: The final output job consumes the deferred metadata once paths
        // are known. Hashing is started by the chunk coordinator.
        let metadata = options.needs_metafile.then(|| ChunkMetadata {
            prefix: j_meta,
            has_results: !meta_order.is_empty(),
            inputs: meta_order.into_iter().map(|i| (i, meta_bytes.remove(&i).unwrap())).collect(),
        });
        chunk.intermediate_output = intermediate_output;
        chunk.external_legal_comments = external_legal_comments;
        chunk.is_executable = is_executable;
        if let Some(name) = &time_name {
            timer.end(name);
            self.timer.join(&timer);
        }
        metadata
    }
}

impl PrintContext<'_, '_, '_> {
    fn generate_global_name_prefix(&self) -> String {
        let mut text = String::new();
        let (first, mut global_name) = self.options.global_name.split_first().unwrap();
        let mut prefix = first.clone();
        let (space, join) = if self.options.minify_whitespace { ("", ";") } else { (" ", ";\n") };
        let unsupported = self.options.unsupported_js_features;
        let ascii_only = self.options.ascii_only;

        // Assume the "this" and "import.meta" objects always exist
        let mut is_existing_object = prefix == "this";
        if prefix == "import" && global_name.first().is_some_and(|name| name == "meta") {
            prefix = "import.meta".into();
            global_name = &global_name[1..];
            is_existing_object = true;
        }

        let escaped = |name: &str| {
            if ascii_only {
                let mut bytes = Vec::new();
                js_printer::quote_identifier(&mut bytes, name, unsupported);
                String::from_utf8(bytes).unwrap()
            } else {
                name.to_owned()
            }
        };
        let quoted = |name: &str| String::from_utf8(helpers::quote_for_json(name.as_bytes(), ascii_only)).unwrap();
        let dot_or_index = |name: &str| {
            if js_printer::can_escape_identifier(name, unsupported, ascii_only) {
                format!(".{}", escaped(name))
            } else {
                format!("[{}]", quoted(name))
            }
        };

        // Use "||=" to make the code more compact when it's supported
        if !global_name.is_empty() && !unsupported.has(compat::LOGICAL_ASSIGNMENT) {
            if is_existing_object {
                // Keep the prefix as it is
            } else if js_printer::can_escape_identifier(&prefix, unsupported, ascii_only) {
                prefix = escaped(&prefix);
                text = format!("var {prefix}{join}");
            } else {
                prefix = format!("this[{}]", quoted(&prefix));
            }
            for name in global_name {
                let dot_or_index = dot_or_index(name);
                if is_existing_object {
                    prefix += &dot_or_index;
                    is_existing_object = false;
                } else {
                    prefix = format!("({prefix}{space}||={space}{{}}){dot_or_index}");
                }
            }
            return format!("{text}{prefix}{space}={space}");
        }

        if is_existing_object {
            text = format!("{prefix}{space}={space}");
        } else if js_printer::can_escape_identifier(&prefix, unsupported, ascii_only) {
            prefix = escaped(&prefix);
            text = format!("var {prefix}{space}={space}");
        } else {
            prefix = format!("this[{}]", quoted(&prefix));
            text = format!("{prefix}{space}={space}");
        }

        for name in global_name {
            let old_prefix = prefix;
            prefix = format!("{old_prefix}{}", dot_or_index(name));
            text += &format!("{old_prefix}{space}||{space}{{}}{join}{prefix}{space}={space}");
        }
        text
    }
}
impl LinkerContext<'_, '_> {
    // Marking a symbol as unbound prevents it from being renamed or minified.
    // This is only used when a module is compiled independently. We use a very
    // different way of handling exports and renaming/minifying when bundling.
    pub(crate) fn prevent_exports_from_being_renamed(&mut self, source_index: u32) {
        let graph::LinkerRepr::JS(repr) = &self.graph.files[source_index as usize].repr else { return };
        let mut has_import_or_export = false;
        let symbols = &mut self.graph.symbols;
        for part in &repr.parts {
            for stmt in part.stmts {
                match &stmt.data {
                    S::SImport(s) => {
                        // Ignore imports from internal (i.e. non-external) code. Since this
                        // function is only called when we're not bundling, these imports are
                        // all for files that were generated automatically and aren't part of
                        // the original source code (e.g. the runtime or an injected file).
                        // We shouldn't consider the file a module if the only ESM imports or
                        // exports are automatically generated ones.
                        if repr.import_records[s.import_record_index as usize].source_index.is_valid() {
                            continue;
                        }
                        has_import_or_export = true;
                    }
                    S::SLocal(s) if s.is_export => {
                        js_ast::for_each_identifier_binding_in_decls(&s.decls, &mut |_, b| {
                            symbols.get_mut(b.r#ref).flags |= ast::MUST_NOT_BE_RENAMED;
                        });
                        has_import_or_export = true;
                    }
                    S::SFunction(s) if s.is_export => {
                        symbols.get_mut(s.r#fn.name.unwrap().r#ref).kind = ast::SymbolUnbound;
                        has_import_or_export = true;
                    }
                    S::SClass(s) if s.is_export => {
                        symbols.get_mut(s.class.name.unwrap().r#ref).kind = ast::SymbolUnbound;
                        has_import_or_export = true;
                    }
                    S::SExportClause(_) | S::SExportDefault(_) | S::SExportStar(_) | S::SExportFrom(_) => {
                        has_import_or_export = true;
                    }
                    _ => {}
                }
            }
        }
        // Heuristic: If this module has top-level import or export statements, we
        // consider this an ES6 module and only preserve the names of the exported
        // symbols. Everything else is minified since the names are private.
        //
        // Otherwise, we consider this potentially a script-type file instead of an
        // ES6 module. In that case, preserve the names of all top-level symbols
        // since they are all potentially exported (e.g. if this is used in a
        // <script> tag). All symbols in nested scopes are still minified.
        if !has_import_or_export {
            for member in repr.ast.scopes[repr.ast.module_scope].members.values() {
                symbols.get_mut(member.r#ref).flags |= ast::MUST_NOT_BE_RENAMED;
            }
        }
    }
}

#[cfg(test)]
#[path = "linker_codegen_chunkjs_tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::check_case;
