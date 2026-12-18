//! Import matching and tree shaking from "internal/linker/linker.go".

use crate::types::{ImportTracker, LinkerContext};
use go_std::strconv::quote;
use go_std::FxHashSet as HashSet;
use graph::LinkerRepr;

// Note: These are Go's type assertions on the mutable linker representation.
// Keep the borrow of that representation independent of the cached AST lifetime.
pub(crate) trait LinkerFileExt<'g> {
    fn js(&self) -> &graph::LinkerJSRepr<'g>;
    fn js_mut(&mut self) -> &mut graph::LinkerJSRepr<'g>;
}

impl<'g> LinkerFileExt<'g> for graph::LinkerFile<'g> {
    fn js(&self) -> &graph::LinkerJSRepr<'g> {
        let LinkerRepr::JS(repr) = &self.repr else { panic!("Internal error") };
        repr
    }

    fn js_mut(&mut self) -> &mut graph::LinkerJSRepr<'g> {
        let LinkerRepr::JS(repr) = &mut self.repr else { panic!("Internal error") };
        repr
    }
}

impl<'g> LinkerContext<'g, '_> {
    pub(crate) fn match_imports_with_exports_for_file(&mut self, source_index: u32) {
        let i = source_index as usize;
        let repr = self.graph.files[i].js();

        // Sort imports for determinism. Otherwise our unit tests will randomly
        // fail sometimes when error messages are reordered.
        let mut sorted_import_refs: Vec<_> = repr.named_imports.keys().map(|r| r.inner_index).collect();
        sorted_import_refs.sort();

        // Pair imports with their matching exports
        for inner_index in sorted_import_refs {
            // Re-use memory for the cycle detector
            self.cycle_detector.clear();

            let import_ref = ast::Ref { source_index, inner_index };
            let (result, re_exports) = self
                .match_import_with_export(ImportTracker { source_index, import_ref, ..Default::default() }, Vec::new());
            match result.kind {
                MatchImportIgnore => {}
                MatchImportNormal | MatchImportNamespace | MatchImportNormalAndNamespace => {
                    if result.kind != MatchImportNamespace {
                        self.graph.files[i].js_mut().meta.imports_to_bind.insert(
                            import_ref,
                            graph::ImportData {
                                re_exports,
                                source_index: result.source_index,
                                r#ref: result.r#ref,
                                ..Default::default()
                            },
                        );
                    }
                    if result.kind != MatchImportNormal {
                        self.graph.symbols.get_mut(import_ref).namespace_alias = Some(Box::new(ast::NamespaceAlias {
                            namespace_ref: result.namespace_ref,
                            alias: result.alias,
                        }));
                    }
                }
                MatchImportCycle => {
                    let file = &mut self.graph.files[i];
                    let named_import = &file.js().named_imports[&import_ref];
                    let r = js_lexer::range_of_identifier(&file.input_file.source, named_import.alias_loc);
                    let msg = format!("Detected cycle while resolving import {}", quote(named_import.alias));
                    self.log.add_error(Some(file.line_column_tracker()), r, msg);
                }
                MatchImportProbablyTypeScriptType => {
                    self.graph.files[i].js_mut().meta.is_probably_type_script_type.insert(import_ref, true);
                }
                MatchImportAmbiguous => {
                    let file = &self.graph.files[i];
                    let named_import = &file.js().named_imports[&import_ref];
                    let r = js_lexer::range_of_identifier(&file.input_file.source, named_import.alias_loc);
                    let alias = quote(named_import.alias);
                    let mut notes = Vec::new();

                    // Provide the locations of both ambiguous exports if possible
                    if result.name_loc.start != 0 && result.other_name_loc.start != 0 {
                        let a = &mut self.graph.files[result.source_index as usize];
                        let ra = js_lexer::range_of_identifier(&a.input_file.source, result.name_loc);
                        notes.push(a.line_column_tracker().msg_data(ra, "One matching export is here:"));
                        let b = &mut self.graph.files[result.other_source_index as usize];
                        let rb = js_lexer::range_of_identifier(&b.input_file.source, result.other_name_loc);
                        notes.push(b.line_column_tracker().msg_data(rb, "Another matching export is here:"));
                    }

                    let symbol = self.graph.symbols.get_mut(import_ref);
                    let file = &mut self.graph.files[i];
                    if symbol.import_item_status == ast::ImportItemGenerated {
                        // This is a warning instead of an error because although it appears
                        // to be a named import, it's actually an automatically-generated
                        // named import that was originally a property access on an import
                        // star namespace object. Normally this property access would just
                        // resolve to undefined at run-time instead of failing at binding-
                        // time, so we emit a warning and rewrite the value to the literal
                        // "undefined" instead of emitting an error.
                        symbol.import_item_status = ast::ImportItemMissing;
                        let msg = format!(
                            "Import {alias} will always be undefined because there are multiple matching exports"
                        );
                        self.log.add_id_with_notes(
                            logger::MSG_ID_BUNDLER_IMPORT_IS_UNDEFINED,
                            logger::Warning,
                            Some(file.line_column_tracker()),
                            r,
                            msg,
                            notes,
                        );
                    } else {
                        let msg = format!("Ambiguous import {alias} has multiple matching exports");
                        self.log.add_error_with_notes(Some(file.line_column_tracker()), r, msg, notes);
                    }
                }
            }
        }
    }
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum MatchImportKind {
    // The import is either external or undefined
    #[default]
    MatchImportIgnore,

    // "sourceIndex" and "ref" are in use
    MatchImportNormal,

    // "namespaceRef" and "alias" are in use
    MatchImportNamespace,

    // Both "matchImportNormal" and "matchImportNamespace"
    MatchImportNormalAndNamespace,

    // The import could not be evaluated due to a cycle
    MatchImportCycle,

    // The import is missing but came from a TypeScript file
    MatchImportProbablyTypeScriptType,

    // The import resolved to multiple symbols via "export * from"
    MatchImportAmbiguous,
}
use MatchImportKind::*;

#[derive(Default, PartialEq, Eq)]
struct MatchImportResult<'g> {
    alias: &'g [u8],
    kind: MatchImportKind,
    namespace_ref: ast::Ref,
    source_index: u32,
    name_loc: logger::Loc, // Optional, goes with sourceIndex, ignore if zero
    other_source_index: u32,
    other_name_loc: logger::Loc, // Optional, goes with otherSourceIndex, ignore if zero
    r#ref: ast::Ref,
}

impl<'g> LinkerContext<'g, '_> {
    fn match_import_with_export(
        &mut self,
        mut tracker: ImportTracker,
        mut re_exports: Vec<js_ast::Dependency>,
    ) -> (MatchImportResult<'g>, Vec<js_ast::Dependency>) {
        let mut ambiguous_results = Vec::new();
        let mut result = MatchImportResult::default();

        loop {
            // Make sure we avoid infinite loops trying to resolve cycles:
            //
            //   // foo.js
            //   export {a as b} from './foo.js'
            //   export {b as c} from './foo.js'
            //   export {c as a} from './foo.js'
            //
            // This uses a O(n^2) array scan instead of a O(n) map because the vast
            // majority of cases have one or two elements and Go arrays are cheap to
            // reuse without allocating.
            if self.cycle_detector.contains(&tracker) {
                result = MatchImportResult { kind: MatchImportCycle, ..Default::default() };
                break;
            }
            self.cycle_detector.push(tracker);

            // Resolve the import by one step
            let (next_tracker, status, potentially_ambiguous_export_star_refs) = self.advance_import_tracker(tracker);
            let i = tracker.source_index as usize;
            let next = next_tracker.source_index as usize;
            match status {
                ImportCommonJS | ImportCommonJSWithoutExports | ImportExternal | ImportDisabled => {
                    if status == ImportExternal && self.options.output_format.keep_esm_import_export_syntax() {
                        // Imports from external modules should not be converted to CommonJS
                        // if the output format preserves the original ES6 import statements
                        break;
                    }

                    // If it's a CommonJS or external file, rewrite the import to a
                    // property access. Don't do this if the namespace reference is invalid
                    // though. This is the case for star imports, where the import is the
                    // namespace.
                    let tracker_file = &self.graph.files[i];
                    let named_import = &tracker_file.js().named_imports[&tracker.import_ref];
                    if named_import.namespace_ref != ast::INVALID_REF {
                        if result.kind == MatchImportNormal {
                            result.kind = MatchImportNormalAndNamespace;
                            result.namespace_ref = named_import.namespace_ref;
                            result.alias = named_import.alias;
                        } else {
                            result = MatchImportResult {
                                kind: MatchImportNamespace,
                                namespace_ref: named_import.namespace_ref,
                                alias: named_import.alias,
                                ..Default::default()
                            };
                        }
                    }

                    // Warn about importing from a file that is known to not have any exports
                    if status == ImportCommonJSWithoutExports {
                        self.graph.symbols.get_mut(tracker.import_ref).import_item_status = ast::ImportItemMissing;
                        let mut kind = logger::Warning;
                        if helpers::is_inside_node_modules(&tracker_file.input_file.source.key_path.text) {
                            kind = logger::Debug;
                        }
                        let r = js_lexer::range_of_identifier(&tracker_file.input_file.source, named_import.alias_loc);
                        let msg = format!(
                            "Import {} will always be undefined because the file {} has no exports",
                            quote(named_import.alias),
                            quote(
                                self.graph.files[next]
                                    .input_file
                                    .source
                                    .pretty_paths
                                    .select(self.options.log_path_style)
                                    .as_bytes()
                            )
                        );
                        self.log.add_id(
                            logger::MSG_ID_BUNDLER_IMPORT_IS_UNDEFINED,
                            kind,
                            Some(self.graph.files[i].line_column_tracker()),
                            r,
                            msg,
                        );
                    }
                }
                ImportDynamicFallback => {
                    // If it's a file with dynamic export fallback, rewrite the import to a property access
                    let tracker_file = &self.graph.files[i];
                    let named_import = &tracker_file.js().named_imports[&tracker.import_ref];
                    if result.kind == MatchImportNormal {
                        result.kind = MatchImportNormalAndNamespace;
                        result.namespace_ref = next_tracker.import_ref;
                        result.alias = named_import.alias;
                    } else {
                        result = MatchImportResult {
                            kind: MatchImportNamespace,
                            namespace_ref: next_tracker.import_ref,
                            alias: named_import.alias,
                            ..Default::default()
                        };
                    }
                }
                ImportNoMatch => {
                    let symbol = self.graph.symbols.get_mut(tracker.import_ref);
                    let tracker_file = &self.graph.files[i];
                    let named_import = &tracker_file.js().named_imports[&tracker.import_ref];
                    let alias = named_import.alias;
                    let r = js_lexer::range_of_identifier(&tracker_file.input_file.source, named_import.alias_loc);

                    // Report mismatched imports and exports
                    if symbol.import_item_status == ast::ImportItemGenerated {
                        // This is not an error because although it appears to be a named
                        // import, it's actually an automatically-generated named import
                        // that was originally a property access on an import star
                        // namespace object:
                        //
                        //   import * as ns from 'foo'
                        //   const undefinedValue = ns.notAnExport
                        //
                        // If this code wasn't bundled, this property access would just resolve
                        // to undefined at run-time instead of failing at binding-time, so we
                        // emit rewrite the value to the literal "undefined" instead of
                        // emitting an error.
                        symbol.import_item_status = ast::ImportItemMissing;

                        // Don't emit a log message if this symbol isn't used, since then the
                        // log message isn't helpful. This can happen with "import" assignment
                        // statements in TypeScript code since they are ambiguously either a
                        // type or a value. We consider them to be a type if they aren't used.
                        //
                        //   import * as ns from 'foo'
                        //
                        //   // There's no warning here because this is dead code
                        //   if (false) ns.notAnExport
                        //
                        //   // There's no warning here because this is never used
                        //   import unused = ns.notAnExport
                        //
                        if symbol.use_count_estimate > 0 {
                            let next_file = self.graph.files[next].input_file;
                            let tracker_file = &mut self.graph.files[i];
                            let mut msg = logger::Msg {
                                kind: logger::Warning,
                                data: tracker_file.line_column_tracker().msg_data(
                                    r,
                                    format!(
                                        "Import {} will always be undefined because there is no matching export in {}",
                                        quote(alias),
                                        quote(
                                            next_file
                                                .source
                                                .pretty_paths
                                                .select(self.options.log_path_style)
                                                .as_bytes()
                                        )
                                    ),
                                ),
                                ..Default::default()
                            };
                            if helpers::is_inside_node_modules(&tracker_file.input_file.source.key_path.text) {
                                msg.kind = logger::Debug;
                            }
                            self.maybe_correct_obvious_typo(next, alias, &mut msg);
                            self.log.add_msg_id(logger::MSG_ID_BUNDLER_IMPORT_IS_UNDEFINED, msg);
                        }
                    } else {
                        let next_file = self.graph.files[next].input_file;
                        let mut msg = logger::Msg {
                            kind: logger::Error,
                            data: self.graph.files[i].line_column_tracker().msg_data(
                                r,
                                format!(
                                    "No matching export in {} for import {}",
                                    quote(next_file.source.pretty_paths.select(self.options.log_path_style).as_bytes()),
                                    quote(alias)
                                ),
                            ),
                            ..Default::default()
                        };
                        self.maybe_correct_obvious_typo(next, alias, &mut msg);
                        self.log.add_msg(msg);
                    }
                }
                ImportProbablyTypeScriptType => {
                    // Omit this import from any namespace export code we generate for
                    // import star statements (i.e. "import * as ns from 'path'")
                    result = MatchImportResult { kind: MatchImportProbablyTypeScriptType, ..Default::default() };
                }
                ImportFound => {
                    // If there are multiple ambiguous results due to use of "export * from"
                    // statements, trace them all to see if they point to different things.
                    for ambiguous_tracker in potentially_ambiguous_export_star_refs {
                        // If this is a re-export of another import, follow the import
                        if self.graph.files[ambiguous_tracker.source_index as usize]
                            .js()
                            .named_imports
                            .contains_key(&ambiguous_tracker.r#ref)
                        {
                            // Save and restore the cycle detector to avoid mixing information
                            let old_cycle_detector = self.cycle_detector.len();
                            let (ambiguous_result, new_re_export_files) = self.match_import_with_export(
                                ImportTracker {
                                    source_index: ambiguous_tracker.source_index,
                                    import_ref: ambiguous_tracker.r#ref,
                                    ..Default::default()
                                },
                                re_exports,
                            );
                            self.cycle_detector.truncate(old_cycle_detector);
                            ambiguous_results.push(ambiguous_result);
                            re_exports = new_re_export_files;
                        } else {
                            ambiguous_results.push(MatchImportResult {
                                kind: MatchImportNormal,
                                source_index: ambiguous_tracker.source_index,
                                r#ref: ambiguous_tracker.r#ref,
                                name_loc: ambiguous_tracker.name_loc,
                                ..Default::default()
                            });
                        }
                    }

                    // Defer the actual binding of this import until after we generate
                    // namespace export code for all files. This has to be done for all
                    // import-to-export matches, not just the initial import to the final
                    // export, since all imports and re-exports must be merged together
                    // for correctness.
                    result = MatchImportResult {
                        kind: MatchImportNormal,
                        source_index: next_tracker.source_index,
                        r#ref: next_tracker.import_ref,
                        name_loc: next_tracker.name_loc,
                        ..Default::default()
                    };

                    // Depend on the statement(s) that declared this import symbol in the
                    // original file
                    for &resolved_part_index in self.graph.files[i].js().top_level_symbol_to_parts(tracker.import_ref) {
                        re_exports.push(js_ast::Dependency {
                            source_index: tracker.source_index,
                            part_index: resolved_part_index,
                        });
                    }

                    // If this is a re-export of another import, continue for another
                    // iteration of the loop to resolve that import as well
                    if self.graph.files[next].js().named_imports.contains_key(&next_tracker.import_ref) {
                        tracker = next_tracker;
                        continue;
                    }
                }
            }

            // Stop now if we didn't explicitly "continue" above
            break;
        }

        // If there is a potential ambiguity, all results must be the same
        for ambiguous_result in ambiguous_results {
            if ambiguous_result != result {
                if result.kind == MatchImportNormal
                    && ambiguous_result.kind == MatchImportNormal
                    && result.name_loc.start != 0
                    && ambiguous_result.name_loc.start != 0
                {
                    return (
                        MatchImportResult {
                            kind: MatchImportAmbiguous,
                            source_index: result.source_index,
                            name_loc: result.name_loc,
                            other_source_index: ambiguous_result.source_index,
                            other_name_loc: ambiguous_result.name_loc,
                            ..Default::default()
                        },
                        Vec::new(),
                    );
                }
                return (MatchImportResult { kind: MatchImportAmbiguous, ..Default::default() }, Vec::new());
            }
        }

        (result, re_exports)
    }
}

impl LinkerContext<'_, '_> {
    pub(crate) fn maybe_forbid_arbitrary_module_namespace_identifier(
        &mut self,
        kind: &str,
        source_index: u32,
        loc: logger::Loc,
        alias: &str,
    ) {
        if !js_ast::is_identifier(alias) {
            let file = &mut self.graph.files[source_index as usize];
            let target = config::pretty_print_target_environment(
                &self.options.original_target_env,
                self.options.unsupported_js_feature_overrides_mask,
            );
            let r = file.input_file.source.range_of_string(loc);
            self.log.add_error(
                Some(file.line_column_tracker()),
                r,
                format!("Using the string {} as an {kind} name is not supported in {target}", quote(alias.as_bytes())),
            );
        }
    }

    // Attempt to correct an import name with a typo
    fn maybe_correct_obvious_typo(&mut self, source_index: usize, name: &[u8], msg: &mut logger::Msg) {
        let meta = &mut self.graph.files[source_index].js_mut().meta;
        if meta.resolved_export_typos.is_none() {
            let mut valid: Vec<_> = meta.resolved_exports.keys().copied().collect();
            valid.sort();
            let typos = helpers::make_typo_detector(&valid);
            meta.resolved_export_typos = Some(Box::new(typos));
        }

        if let Some(corrected) = meta.resolved_export_typos.as_ref().unwrap().maybe_correct_typo_bytes(name) {
            msg.data.location.as_mut().unwrap().suggestion = corrected.to_owned();
            let export = &meta.resolved_exports[corrected];
            let text = format!("Did you mean to import {} instead?", quote(corrected.as_bytes()));
            let name_loc = export.name_loc;
            let imported_index = export.source_index as usize;
            let imported_file = &mut self.graph.files[imported_index];
            let note = if name_loc.start == 0 {
                // Don't report a source location for definitions without one. This can
                // happen with automatically-generated exports from non-JavaScript files.
                logger::MsgData { text, ..Default::default() }
            } else {
                let r = if imported_file.input_file.loader.is_css() {
                    css_lexer::range_of_identifier(&imported_file.input_file.source, name_loc)
                } else {
                    js_lexer::range_of_identifier(&imported_file.input_file.source, name_loc)
                };
                imported_file.line_column_tracker().msg_data(r, text)
            };
            msg.notes.push(note);
        }
    }

    pub(crate) fn recursively_wrap_dependencies(&mut self, source_index: u32) {
        let i = source_index as usize;
        let repr = self.graph.files[i].js_mut();
        if repr.meta.did_wrap_dependencies {
            return;
        }
        repr.meta.did_wrap_dependencies = true;

        // Never wrap the runtime file since it always comes first
        if source_index == runtime::SOURCE_INDEX {
            return;
        }

        // This module must be wrapped
        if repr.meta.wrap == graph::WrapNone {
            repr.meta.wrap = if repr.exports_kind == js_ast::ExportsCommonJS { graph::WrapCJS } else { graph::WrapESM };
        }

        // All dependencies must also be wrapped
        for j in 0..repr.import_records.len() {
            let record = &self.graph.files[i].js().import_records[j];
            if record.source_index.is_valid() {
                self.recursively_wrap_dependencies(record.source_index.get_index());
            }
        }
    }

    pub(crate) fn has_dynamic_exports_due_to_export_star(
        &mut self,
        source_index: u32,
        visited: &mut HashSet<u32>,
    ) -> bool {
        // Terminate the traversal now if this file already has dynamic exports
        let i = source_index as usize;
        let repr = self.graph.files[i].js();
        if repr.exports_kind == js_ast::ExportsCommonJS || repr.exports_kind == js_ast::ExportsESMWithDynamicFallback {
            return true;
        }

        // Avoid infinite loops due to cycles in the export star graph
        if !visited.insert(source_index) {
            return false;
        }

        // Scan over the export star graph
        let ast = repr.ast;
        for &import_record_index in &ast.export_star_import_records {
            let record = &self.graph.files[i].js().import_records[import_record_index as usize];
            let other = record.source_index;

            // This file has dynamic exports if the exported imports are from a file
            // that either has dynamic exports directly or transitively by itself
            // having an export star from a file with dynamic exports.
            if (!other.is_valid()
                && (!self.graph.files[i].is_entry_point()
                    || !self.options.output_format.keep_esm_import_export_syntax()))
                || (other.is_valid()
                    && other.get_index() != source_index
                    && self.has_dynamic_exports_due_to_export_star(other.get_index(), visited))
            {
                self.graph.files[i].js_mut().exports_kind = js_ast::ExportsESMWithDynamicFallback;
                return true;
            }
        }

        false
    }

    pub(crate) fn add_exports_for_export_star(&mut self, source_index: u32, source_index_stack: &mut Vec<u32>) {
        // Avoid infinite loops due to cycles in the export star graph
        if source_index_stack.contains(&source_index) {
            return;
        }
        source_index_stack.push(source_index);
        let i = source_index as usize;
        let ast = self.graph.files[i].js().ast;

        // Note: The root of the stack owns the resolved exports map. Re-borrow
        // it by index so that we can also mutate the imports in the current file.
        let root = source_index_stack[0] as usize;
        for &import_record_index in &ast.export_star_import_records {
            let record = &self.graph.files[i].js().import_records[import_record_index as usize];
            if !record.source_index.is_valid() {
                // This will be resolved at run time instead
                continue;
            }
            let other_source_index = record.source_index.get_index();

            // Export stars from a CommonJS module don't work because they can't be
            // statically discovered. Just silently ignore them in this case.
            //
            // We could attempt to check whether the imported file still has ES6
            // exports even though it still uses CommonJS features. However, when
            // doing this we'd also have to rewrite any imports of these export star
            // re-exports as property accesses off of a generated require() call.
            let other_repr = self.graph.files[other_source_index as usize].js();
            if other_repr.exports_kind == js_ast::ExportsCommonJS {
                // All exports will be resolved at run time instead
                continue;
            }

            // Accumulate this file's exports
            let other_ast = other_repr.ast;
            'next_export: for (&alias, name) in &other_ast.named_exports {
                // ES6 export star statements ignore exports named "default"
                if alias == "default" {
                    continue;
                }

                // This export star is shadowed if any file in the stack has a matching real named export
                for &prev_source_index in source_index_stack.iter() {
                    let prev_repr = self.graph.files[prev_source_index as usize].js();
                    if prev_repr.ast.named_exports.contains_key(alias) {
                        continue 'next_export;
                    }
                }

                let resolved_exports = &mut self.graph.files[root].js_mut().meta.resolved_exports;
                if let Some(existing) = resolved_exports.get_mut(alias) {
                    if existing.source_index != other_source_index {
                        // Two different re-exports colliding makes it potentially ambiguous
                        existing.potentially_ambiguous_export_star_refs.push(graph::ImportData {
                            source_index: other_source_index,
                            r#ref: name.r#ref,
                            name_loc: name.alias_loc,
                            ..Default::default()
                        });
                    }
                } else {
                    // Initialize the re-export
                    resolved_exports.insert(
                        alias,
                        graph::ExportData {
                            r#ref: name.r#ref,
                            source_index: other_source_index,
                            name_loc: name.alias_loc,
                            ..Default::default()
                        },
                    );

                    // Make sure the symbol is marked as imported so that code splitting
                    // imports it correctly if it ends up being shared with another chunk
                    self.graph.files[i].js_mut().meta.imports_to_bind.insert(
                        name.r#ref,
                        graph::ImportData { r#ref: name.r#ref, source_index: other_source_index, ..Default::default() },
                    );
                }
            }

            // Search further through this file's export stars
            self.add_exports_for_export_star(other_source_index, source_index_stack);
        }
        source_index_stack.pop();
    }
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ImportStatus {
    // The imported file has no matching export
    ImportNoMatch,

    // The imported file has a matching export
    ImportFound,

    // The imported file is CommonJS and has unknown exports
    ImportCommonJS,

    // The import is missing but there is a dynamic fallback object
    ImportDynamicFallback,

    // The import was treated as a CommonJS import but the file is known to have no exports
    ImportCommonJSWithoutExports,

    // The imported file was disabled by mapping it to false in the "browser"
    // field of package.json
    #[allow(dead_code)] // Note: Go handles this status but never returns it.
    ImportDisabled,

    // The imported file is external and has unknown exports
    ImportExternal,

    // This is a missing re-export in a TypeScript file, so it's probably a type
    ImportProbablyTypeScriptType,
}
use ImportStatus::*;

impl LinkerContext<'_, '_> {
    // Note: Clone just the potential ambiguities, normally an empty list.
    // Recursing to resolve them mutates the graph and its diagnostic trackers.
    fn advance_import_tracker(&self, tracker: ImportTracker) -> (ImportTracker, ImportStatus, Vec<graph::ImportData>) {
        let file = &self.graph.files[tracker.source_index as usize];
        let repr = file.js();
        let named_import = &repr.named_imports[&tracker.import_ref];

        // Is this an external file?
        let record = &repr.import_records[named_import.import_record_index as usize];
        if !record.source_index.is_valid() {
            return (ImportTracker::default(), ImportExternal, Vec::new());
        }

        // Is this a named import of a file without any exports?
        let other_source_index = record.source_index.get_index();
        let other_repr = self.graph.files[other_source_index as usize].js();
        if !named_import.alias_is_star && !other_repr.ast.has_lazy_export &&
            // CommonJS exports
            other_repr.ast.export_keyword.len == 0 && named_import.alias != b"default" &&
            // ESM exports
            !other_repr.uses_exports_ref && !other_repr.uses_module_ref
        {
            // Just warn about it and replace the import with "undefined"
            return (
                ImportTracker { source_index: other_source_index, import_ref: ast::INVALID_REF, ..Default::default() },
                ImportCommonJSWithoutExports,
                Vec::new(),
            );
        }

        // Is this a CommonJS file?
        if other_repr.exports_kind == js_ast::ExportsCommonJS {
            return (
                ImportTracker { source_index: other_source_index, import_ref: ast::INVALID_REF, ..Default::default() },
                ImportCommonJS,
                Vec::new(),
            );
        }

        // Match this import star with an export star from the imported file
        if named_import.alias_is_star {
            if let Some(matching_export) = &other_repr.meta.resolved_export_star {
                // Check to see if this is a re-export of another import
                return (
                    ImportTracker {
                        source_index: matching_export.source_index,
                        import_ref: matching_export.r#ref,
                        name_loc: matching_export.name_loc,
                    },
                    ImportFound,
                    matching_export.potentially_ambiguous_export_star_refs.clone(),
                );
            }
        }

        // Match this import up with an export from the imported file
        if let Some(matching_export) =
            std::str::from_utf8(named_import.alias).ok().and_then(|alias| other_repr.meta.resolved_exports.get(alias))
        {
            // Check to see if this is a re-export of another import
            return (
                ImportTracker {
                    source_index: matching_export.source_index,
                    import_ref: matching_export.r#ref,
                    name_loc: matching_export.name_loc,
                },
                ImportFound,
                matching_export.potentially_ambiguous_export_star_refs.clone(),
            );
        }

        // Is this a file with dynamic exports?
        if other_repr.exports_kind == js_ast::ExportsESMWithDynamicFallback {
            return (
                ImportTracker {
                    source_index: other_source_index,
                    import_ref: other_repr.ast.exports_ref,
                    ..Default::default()
                },
                ImportDynamicFallback,
                Vec::new(),
            );
        }

        // Missing re-exports in TypeScript files are indistinguishable from types
        if file.input_file.loader.is_type_script() && named_import.is_exported {
            return (ImportTracker::default(), ImportProbablyTypeScriptType, Vec::new());
        }

        (ImportTracker { source_index: other_source_index, ..Default::default() }, ImportNoMatch, Vec::new())
    }
}

impl LinkerContext<'_, '_> {
    pub(crate) fn tree_shaking_and_code_splitting(&mut self) {
        // Tree shaking: Each entry point marks all files reachable from itself
        self.timer.begin("Tree shaking");
        for i in 0..self.graph.entry_points().len() {
            self.mark_file_live_for_tree_shaking(self.graph.entry_points()[i].source_index);
        }
        self.timer.end("Tree shaking");

        // Code splitting: Determine which entry points can reach which files. This
        // has to happen after tree shaking because there is an implicit dependency
        // between live parts within the same file. All liveness has to be computed
        // first before determining which entry points can reach which files.
        self.timer.begin("Code splitting");
        for i in 0..self.graph.entry_points().len() {
            self.mark_file_reachable_for_code_splitting(self.graph.entry_points()[i].source_index, i, 0);
        }
        self.timer.end("Code splitting");
    }

    pub(crate) fn mark_file_reachable_for_code_splitting(
        &mut self,
        source_index: u32,
        entry_point_bit: usize,
        mut distance_from_entry_point: u32,
    ) {
        let i = source_index as usize;
        let file = &mut self.graph.files[i];
        if !file.is_live {
            return;
        }
        let mut traverse_again = false;

        // Track the minimum distance to an entry point
        if distance_from_entry_point < file.distance_from_entry_point {
            file.distance_from_entry_point = distance_from_entry_point;
            traverse_again = true;
        }
        distance_from_entry_point = distance_from_entry_point.wrapping_add(1);

        // Don't mark this file more than once
        if file.entry_bits.has_bit(entry_point_bit) && !traverse_again {
            return;
        }
        file.entry_bits.set_bit(entry_point_bit);

        match &file.repr {
            LinkerRepr::JS(repr) => {
                // If the JavaScript stub for a CSS file is included, also include the CSS file
                let css_source_index = repr.css_source_index;
                if css_source_index.is_valid() {
                    self.mark_file_reachable_for_code_splitting(
                        css_source_index.get_index(),
                        entry_point_bit,
                        distance_from_entry_point,
                    );
                }

                // Traverse into all imported files
                for j in 0..self.graph.files[i].js().import_records.len() {
                    let record = &self.graph.files[i].js().import_records[j];
                    if record.source_index.is_valid() && !self.is_external_dynamic_import(record, source_index) {
                        self.mark_file_reachable_for_code_splitting(
                            record.source_index.get_index(),
                            entry_point_bit,
                            distance_from_entry_point,
                        );
                    }
                }

                // Traverse into all dependencies of all parts in this file
                for j in 0..self.graph.files[i].js().parts.len() {
                    for k in 0..self.graph.files[i].js().parts[j].dependencies.len() {
                        let dependency = self.graph.files[i].js().parts[j].dependencies[k];
                        if dependency.source_index != source_index {
                            self.mark_file_reachable_for_code_splitting(
                                dependency.source_index,
                                entry_point_bit,
                                distance_from_entry_point,
                            );
                        }
                    }
                }
            }
            LinkerRepr::CSS(repr) => {
                // Traverse into all dependencies
                for j in 0..repr.import_records.len() {
                    let record = &self.graph.files[i].repr.import_records().unwrap()[j];
                    if record.source_index.is_valid() {
                        self.mark_file_reachable_for_code_splitting(
                            record.source_index.get_index(),
                            entry_point_bit,
                            distance_from_entry_point,
                        );
                    }
                }
            }
            LinkerRepr::Copy(_) | LinkerRepr::None => {}
        }
    }

    fn mark_file_live_for_tree_shaking(&mut self, source_index: u32) {
        let i = source_index as usize;
        let file = &mut self.graph.files[i];

        // Don't mark this file more than once
        if file.is_live {
            return;
        }
        file.is_live = true;

        match &file.repr {
            LinkerRepr::JS(repr) => {
                // If the JavaScript stub for a CSS file is included, also include the CSS file
                let css_source_index = repr.css_source_index;
                if css_source_index.is_valid() {
                    self.mark_file_live_for_tree_shaking(css_source_index.get_index());
                }

                for part_index in 0..self.graph.files[i].js().parts.len() {
                    let part = &self.graph.files[i].js().parts[part_index];
                    let mut can_be_removed_if_unused = part.can_be_removed_if_unused;
                    let force_tree_shaking = part.force_tree_shaking;

                    // Also include any statement-level imports
                    for j in 0..part.import_record_indices.len() {
                        let repr = self.graph.files[i].js();
                        let import_record_index = repr.parts[part_index].import_record_indices[j];
                        let record = &repr.import_records[import_record_index as usize];
                        if record.kind != ast::ImportStmt {
                            continue;
                        }

                        if record.source_index.is_valid() {
                            let other_source_index = record.source_index.get_index();

                            // Don't include this module for its side effects if it can be
                            // considered to have no side effects
                            let other_file = &self.graph.files[other_source_index as usize];
                            if other_file.input_file.side_effects.kind != graph::HasSideEffects
                                && !self.options.ignore_dce_annotations
                            {
                                continue;
                            }

                            // Otherwise, include this module for its side effects
                            self.mark_file_live_for_tree_shaking(other_source_index);
                        } else if record.flags.has(ast::IS_EXTERNAL_WITHOUT_SIDE_EFFECTS) {
                            // This can be removed if it's unused
                            continue;
                        }

                        // If we get here then the import was included for its side effects, so
                        // we must also keep this part
                        can_be_removed_if_unused = false;
                    }

                    // Include all parts in this file with side effects, or just include
                    // everything if tree-shaking is disabled. Note that we still want to
                    // perform tree-shaking on the runtime even if tree-shaking is disabled.
                    if !can_be_removed_if_unused
                        || (!force_tree_shaking && !self.options.tree_shaking && self.graph.files[i].is_entry_point())
                    {
                        self.mark_part_live_for_tree_shaking(source_index, part_index as u32);
                    }
                }
            }

            LinkerRepr::CSS(repr) => {
                // Include all "@import" rules
                for j in 0..repr.import_records.len() {
                    let record = &self.graph.files[i].repr.import_records().unwrap()[j];
                    if record.source_index.is_valid() {
                        self.mark_file_live_for_tree_shaking(record.source_index.get_index());
                    }
                }
            }
            LinkerRepr::Copy(_) | LinkerRepr::None => {}
        }
    }

    pub(crate) fn is_external_dynamic_import(&self, record: &ast::ImportRecord, source_index: u32) -> bool {
        self.options.code_splitting
            && record.kind == ast::ImportDynamic
            && self.graph.files[record.source_index.get_index() as usize].is_entry_point()
            && record.source_index.get_index() != source_index
    }

    fn mark_part_live_for_tree_shaking(&mut self, source_index: u32, part_index: u32) {
        let i = source_index as usize;
        let j = part_index as usize;
        let part = &mut self.graph.files[i].js_mut().parts[j];

        // Don't mark this part more than once
        if part.is_live {
            return;
        }
        part.is_live = true;

        // Include the file containing this part
        self.mark_file_live_for_tree_shaking(source_index);

        // Also include any dependencies
        for k in 0..self.graph.files[i].js().parts[j].dependencies.len() {
            let dep = self.graph.files[i].js().parts[j].dependencies[k];
            self.mark_part_live_for_tree_shaking(dep.source_index, dep.part_index);
        }
    }
}
