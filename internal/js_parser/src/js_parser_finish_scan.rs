//! Import/export scanning and part construction, js_parser.go:17251–17736.
use super::*;
use js_ast::*;
use std::vec::Vec as StdVec;

impl<'a> Parser<'a> {
    pub(super) fn record_export(&mut self, loc: Loc, alias: &'a str, r: Ref) {
        if let Some(name) = self.named_exports.get(alias) {
            // Duplicate exports are an error
            let note = self.tracker.msg_data(
                js_lexer::range_of_identifier(self.source, name.alias_loc),
                format!("The name {} was originally exported here:", go_std::strconv::quote_str(alias)),
            );
            self.log.add_error_with_notes(
                Some(&mut self.tracker),
                js_lexer::range_of_identifier(self.source, loc),
                format!("Multiple exports with the same name {}", go_std::strconv::quote_str(alias)),
                vec![note],
            );
        } else {
            self.named_exports.insert(alias, NamedExport { alias_loc: loc, r#ref: r });
        }
    }
}

#[derive(Default)]
pub(super) struct ImportsExportsScanResult<'a> {
    pub(super) stmts: arena::Vec<'a, Stmt<'a>>,
    pub(super) kept_import_equals: bool,
    pub(super) removed_import_equals: bool,
}

impl<'a> Parser<'a> {
    // Returns true if this is an unused TypeScript import-equals statement
    pub(super) fn check_for_unused_ts_import_equals(
        &mut self,
        s: &SLocal<'a>,
        result: &mut ImportsExportsScanResult<'a>,
    ) -> bool {
        if s.was_ts_import_equals && !s.is_export {
            let decl = &s.decls[0];

            // Skip to the underlying reference
            let Some(mut value) = decl.value_or_nil.as_ref() else { return false };
            while let E::EDot(dot) = &value.data {
                value = &dot.target;
            }

            // Is this an identifier reference and not a require() call?
            let value_ref = match &value.data {
                E::EIdentifier(v) => v.r#ref,
                E::EImportIdentifier(v) => v.r#ref,
                _ => ast::INVALID_REF,
            };
            if value_ref != ast::INVALID_REF {
                // Is this import statement unused?
                let B::BIdentifier(id) = decl.binding.data else { unreachable!() };
                if self.symbols[id.r#ref.inner_index as usize].use_count_estimate == 0 {
                    // Also don't count the referenced identifier
                    self.ignore_usage(value_ref);

                    // Import-equals statements can come in any order. Removing one
                    // could potentially cause another one to be removable too.
                    // Continue iterating until a fixed point has been reached to make
                    // sure we get them all.
                    result.removed_import_equals = true;
                    return true;
                } else {
                    result.kept_import_equals = true;
                }
            }
        }
        false
    }

    pub(super) fn scan_for_unused_ts_import_equals(
        &mut self,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
    ) -> ImportsExportsScanResult<'a> {
        let mut result = ImportsExportsScanResult::default();

        // Filter out statements we skipped over
        stmts.retain(|stmt| {
            // Remove unused import-equals statements, since those likely
            // correspond to types instead of values
            !matches!(&stmt.data, S::SLocal(s) if self.check_for_unused_ts_import_equals(s, &mut result))
        });
        result.stmts = stmts;
        result
    }
}

impl<'a> Parser<'a> {
    pub(super) fn scan_for_imports_and_exports(
        &mut self,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
    ) -> ImportsExportsScanResult<'a> {
        let mut result = ImportsExportsScanResult::default();
        let unused_import_flags = self.options.ts.config.unused_import_flags();
        let mut stmts_end = 0;

        for i in 0..stmts.len() {
            match &mut stmts[i].data {
                S::SImport(s) => {
                    let index = s.import_record_index as usize;

                    // We implement TypeScript's "preserveValueImports" tsconfig.json setting
                    // to support the use case of compiling partial modules for compile-to-
                    // JavaScript languages such as Svelte. These languages try to reference
                    // imports in ways that are impossible for TypeScript and esbuild to know
                    // about when they are only given a partial module to compile. Here is an
                    // example of some Svelte code that contains a TypeScript snippet:
                    //
                    //   <script lang="ts">
                    //     import Counter from './Counter.svelte';
                    //     export let name: string = 'world';
                    //   </script>
                    //   <main>
                    //     <h1>Hello {name}!</h1>
                    //     <Counter />
                    //   </main>
                    //
                    // Tools that use esbuild to compile TypeScript code inside a Svelte
                    // file like this only give esbuild the contents of the <script> tag.
                    // The "preserveValueImports" setting avoids removing unused import
                    // names, which means additional code appended after the TypeScript-
                    // to-JavaScript conversion can still access those unused imports.
                    //
                    // There are two scenarios where we don't do this:
                    //
                    //   * If we're bundling, then we know we aren't being used to compile
                    //     a partial module. The parser is seeing the entire code for the
                    //     module so it's safe to remove unused imports. And also we don't
                    //     want the linker to generate errors about missing imports if the
                    //     imported file is also in the bundle.
                    //
                    //   * If identifier minification is enabled, then using esbuild as a
                    //     partial-module transform library wouldn't work anyway because
                    //     the names wouldn't match. And that means we're minifying so the
                    //     user is expecting the output to be as small as possible. So we
                    //     should omit unused imports.
                    //
                    let keep_unused_imports = self.options.ts.parse
                        && unused_import_flags.has(config::TS_UNUSED_IMPORT_KEEP_VALUES)
                        && self.options.mode != config::ModeBundle
                        && !self.options.minify_identifiers;

                    // Forbid non-default imports for JSON import assertions
                    if self.import_records[index].flags.has(ast::ASSERT_TYPE_JSON)
                        && self.options.mode == config::ModeBundle
                    {
                        if let Some(items) = &s.items {
                            for item in items {
                                if self.options.ts.parse
                                    && self.ts_use_counts[item.name.r#ref.inner_index as usize] == 0
                                    && !unused_import_flags.has(config::TS_UNUSED_IMPORT_KEEP_VALUES)
                                {
                                    // Do not count imports that TypeScript interprets as type annotations
                                    continue;
                                }
                                if item.alias != "default" {
                                    let notes = self.notes_for_assert_type_json(
                                        &self.import_records[index].clone(),
                                        item.alias.as_bytes(),
                                    );
                                    self.log.add_error_with_notes(
                                        Some(&mut self.tracker),
                                        js_lexer::range_of_identifier(self.source, item.alias_loc),
                                        format!(
                                            "Cannot use non-default import {} with a JSON import assertion",
                                            go_std::strconv::quote_str(item.alias)
                                        ),
                                        notes,
                                    );
                                }
                            }
                        }
                    }

                    // TypeScript always trims unused imports. This is important for
                    // correctness since some imports might be fake (only in the type
                    // system and used for type-only imports).
                    let record = &mut self.import_records[index];
                    if (self.options.minify_syntax || self.options.ts.parse) && !keep_unused_imports {
                        let mut found_imports = false;
                        let mut is_unused_in_type_script = true;

                        // Remove the default name if it's unused
                        if let Some(default_name) = s.default_name {
                            found_imports = true;
                            let inner = default_name.r#ref.inner_index as usize;
                            let symbol = &self.symbols[inner];

                            // TypeScript has a separate definition of unused
                            if self.options.ts.parse
                                && (self.ts_use_counts[inner] != 0
                                    || unused_import_flags.has(config::TS_UNUSED_IMPORT_KEEP_VALUES))
                            {
                                is_unused_in_type_script = false;
                            }

                            // Remove the symbol if it's never used outside a dead code region
                            if symbol.use_count_estimate == 0
                                && (self.options.ts.parse || !self.scopes[self.module_scope].contains_direct_eval)
                            {
                                s.default_name = None;
                            }
                        }

                        // Remove the star import if it's unused
                        if s.star_name_loc.is_some() {
                            found_imports = true;
                            let inner = s.namespace_ref.inner_index as usize;
                            let symbol = &self.symbols[inner];

                            // TypeScript has a separate definition of unused
                            if self.options.ts.parse
                                && (self.ts_use_counts[inner] != 0
                                    || unused_import_flags.has(config::TS_UNUSED_IMPORT_KEEP_VALUES))
                            {
                                is_unused_in_type_script = false;
                            }

                            // Remove the symbol if it's never used outside a dead code region
                            // Make sure we don't remove this if it was used for a property
                            // access while bundling
                            if symbol.use_count_estimate == 0
                                && (self.options.ts.parse || !self.scopes[self.module_scope].contains_direct_eval)
                                && self
                                    .import_items_for_namespace
                                    .get(&s.namespace_ref)
                                    .is_some_and(|import_items| import_items.entries.is_empty())
                            {
                                s.star_name_loc = None;
                            }
                        }

                        // Remove items if they are unused
                        if let Some(items) = &mut s.items {
                            found_imports = true;
                            items.retain(|item| {
                                let inner = item.name.r#ref.inner_index as usize;
                                let symbol = &self.symbols[inner];

                                // TypeScript has a separate definition of unused
                                if self.options.ts.parse
                                    && (self.ts_use_counts[inner] != 0
                                        || unused_import_flags.has(config::TS_UNUSED_IMPORT_KEEP_VALUES))
                                {
                                    is_unused_in_type_script = false;
                                }

                                // Remove the symbol if it's never used outside a dead code region
                                symbol.use_count_estimate != 0
                                    || (!self.options.ts.parse && self.scopes[self.module_scope].contains_direct_eval)
                            });

                            // Filter the array by taking a slice
                            if items.is_empty() {
                                s.items = None;
                            }
                        }

                        // Omit this statement if we're parsing TypeScript and all imports are
                        // unused. Note that this is distinct from the case where there were
                        // no imports at all (e.g. "import 'foo'"). In that case we want to keep
                        // the statement because the user is clearly trying to import the module
                        // for side effects.
                        //
                        // This culling is important for correctness when parsing TypeScript
                        // because a) the TypeScript compiler does ths and we want to match it
                        // and b) this may be a fake module that only exists in the type system
                        // and doesn't actually exist in reality.
                        //
                        // We do not want to do this culling in JavaScript though because the
                        // module may have side effects even if all imports are unused.
                        //
                        // Ignore import records with a pre-filled source index. These are
                        // for injected files and we definitely do not want to trim these.
                        if self.options.ts.parse
                            && found_imports
                            && is_unused_in_type_script
                            && !unused_import_flags.has(config::TS_UNUSED_IMPORT_KEEP_STMT)
                            && !record.source_index.is_valid()
                            && !record.copy_source_index.is_valid()
                        {
                            record.flags |= ast::IS_UNUSED;
                            continue;
                        }
                    }

                    if self.options.mode != config::ModePassThrough {
                        if s.star_name_loc.is_some() {
                            // "importItemsForNamespace" has property accesses off the namespace
                            if let Some(import_items) = self
                                .import_items_for_namespace
                                .get(&s.namespace_ref)
                                .filter(|items| !items.entries.is_empty())
                            {
                                // Sort keys for determinism
                                let mut sorted: StdVec<_> = import_items.entries.keys().copied().collect();
                                sorted.sort();

                                // Create named imports for these property accesses. This will
                                // cause missing imports to generate useful warnings.
                                //
                                // It will also improve bundling efficiency for internal imports
                                // by still converting property accesses off the namespace into
                                // bare identifiers even if the namespace is still needed.
                                for alias in sorted {
                                    let name = import_items.entries[alias];
                                    self.named_imports.insert(
                                        name.r#ref,
                                        NamedImport {
                                            alias,
                                            alias_loc: name.loc,
                                            namespace_ref: s.namespace_ref,
                                            import_record_index: s.import_record_index,
                                            ..Default::default()
                                        },
                                    );

                                    // Make sure the printer prints this as a property access
                                    self.symbols[name.r#ref.inner_index as usize].namespace_alias =
                                        Some(std::boxed::Box::new(ast::NamespaceAlias {
                                            namespace_ref: s.namespace_ref,
                                            alias,
                                        }));

                                    // Also record these automatically-generated top-level namespace alias symbols
                                    self.current_part
                                        .as_mut()
                                        .unwrap()
                                        .declared_symbols
                                        .push(DeclaredSymbol { r#ref: name.r#ref, is_top_level: true });
                                }
                            }
                        }

                        if let Some(default_name) = s.default_name {
                            self.named_imports.insert(
                                default_name.r#ref,
                                NamedImport {
                                    alias: b"default",
                                    alias_loc: default_name.loc,
                                    namespace_ref: s.namespace_ref,
                                    import_record_index: s.import_record_index,
                                    ..Default::default()
                                },
                            );
                        }

                        if let Some(star_name_loc) = s.star_name_loc {
                            self.named_imports.insert(
                                s.namespace_ref,
                                NamedImport {
                                    alias_is_star: true,
                                    alias_loc: star_name_loc,
                                    namespace_ref: ast::INVALID_REF,
                                    import_record_index: s.import_record_index,
                                    ..Default::default()
                                },
                            );
                        }

                        if let Some(items) = &s.items {
                            for item in items {
                                self.named_imports.insert(
                                    item.name.r#ref,
                                    NamedImport {
                                        alias: item.alias.as_bytes(),
                                        alias_loc: item.alias_loc,
                                        namespace_ref: s.namespace_ref,
                                        import_record_index: s.import_record_index,
                                        ..Default::default()
                                    },
                                );
                            }
                        }
                    }

                    self.current_part.as_mut().unwrap().import_record_indices.push(s.import_record_index);

                    if s.star_name_loc.is_some() {
                        record.flags |= ast::CONTAINS_IMPORT_STAR;
                    }

                    if s.default_name.is_some() {
                        record.flags |= ast::CONTAINS_DEFAULT_ALIAS;
                    } else if let Some(items) = &s.items {
                        for item in items {
                            if item.alias == "default" {
                                record.flags |= ast::CONTAINS_DEFAULT_ALIAS;
                            } else if item.alias == "__esModule" {
                                record.flags |= ast::CONTAINS_ES_MODULE_ALIAS;
                            }
                        }
                    }
                }
                S::SFunction(s) if s.is_export => {
                    let name = s.r#fn.name.unwrap();
                    // Note: Declaration names are identifiers, hence valid UTF-8.
                    let alias =
                        std::str::from_utf8(self.symbols[name.r#ref.inner_index as usize].original_name).unwrap();
                    self.record_export(name.loc, alias, name.r#ref);
                }
                S::SClass(s) if s.is_export => {
                    let name = s.class.name.unwrap();
                    let alias =
                        std::str::from_utf8(self.symbols[name.r#ref.inner_index as usize].original_name).unwrap();
                    self.record_export(name.loc, alias, name.r#ref);
                }
                S::SLocal(s) => {
                    if s.is_export {
                        for_each_identifier_binding_in_decls(&s.decls, &mut |loc, b| {
                            let alias =
                                std::str::from_utf8(self.symbols[b.r#ref.inner_index as usize].original_name).unwrap();
                            self.record_export(loc, alias, b.r#ref);
                        });
                    }

                    // Remove unused import-equals statements, since those likely
                    // correspond to types instead of values
                    if self.check_for_unused_ts_import_equals(s, &mut result) {
                        continue;
                    }
                }
                S::SExportDefault(s) => {
                    self.record_export(s.default_name.loc, "default", s.default_name.r#ref);
                }
                S::SExportClause(s) => {
                    for item in &s.items {
                        self.record_export(item.alias_loc, item.alias, item.name.r#ref);
                    }
                }
                S::SExportStar(s) => {
                    self.current_part.as_mut().unwrap().import_record_indices.push(s.import_record_index);
                    if let Some(alias) = &s.alias {
                        // "export * as ns from 'path'"
                        self.named_imports.insert(
                            s.namespace_ref,
                            NamedImport {
                                alias_is_star: true,
                                alias_loc: alias.loc,
                                namespace_ref: ast::INVALID_REF,
                                import_record_index: s.import_record_index,
                                is_exported: true,
                                ..Default::default()
                            },
                        );
                        self.record_export(alias.loc, alias.original_name, s.namespace_ref);
                        self.import_records[s.import_record_index as usize].flags |= ast::CONTAINS_IMPORT_STAR;
                    } else {
                        // "export * from 'path'"
                        self.export_star_import_records.push(s.import_record_index);
                    }
                }
                S::SExportFrom(s) => {
                    let index = s.import_record_index as usize;
                    self.current_part.as_mut().unwrap().import_record_indices.push(s.import_record_index);

                    for item in &s.items {
                        // Note that the imported alias is not item.Alias, which is the
                        // exported alias. This is somewhat confusing because each
                        // SExportFrom statement is basically SImport + SExportClause in one.
                        self.named_imports.insert(
                            item.name.r#ref,
                            NamedImport {
                                alias: item.original_name.as_bytes(),
                                alias_loc: item.name.loc,
                                namespace_ref: s.namespace_ref,
                                import_record_index: s.import_record_index,
                                is_exported: true,
                                ..Default::default()
                            },
                        );
                        self.record_export(item.name.loc, item.alias, item.name.r#ref);

                        if item.original_name == "default" {
                            self.import_records[index].flags |= ast::CONTAINS_DEFAULT_ALIAS;
                        } else if item.original_name == "__esModule" {
                            self.import_records[index].flags |= ast::CONTAINS_ES_MODULE_ALIAS;
                        }
                    }

                    // Forbid non-default imports for JSON import assertions
                    if self.import_records[index].flags.has(ast::ASSERT_TYPE_JSON)
                        && self.options.mode == config::ModeBundle
                    {
                        for item in &s.items {
                            if item.original_name != "default" {
                                let notes = self.notes_for_assert_type_json(
                                    &self.import_records[index].clone(),
                                    item.original_name.as_bytes(),
                                );
                                self.log.add_error_with_notes(
                                    Some(&mut self.tracker),
                                    js_lexer::range_of_identifier(self.source, item.name.loc),
                                    format!(
                                        "Cannot use non-default import {} with a JSON import assertion",
                                        go_std::strconv::quote_str(item.original_name)
                                    ),
                                    notes,
                                );
                            }
                        }
                    }

                    // TypeScript always trims unused re-exports. This is important for
                    // correctness since some re-exports might be fake (only in the type
                    // system and used for type-only stuff).
                    if self.options.ts.parse
                        && s.items.is_empty()
                        && !unused_import_flags.has(config::TS_UNUSED_IMPORT_KEEP_STMT)
                    {
                        continue;
                    }
                }
                _ => {}
            }

            // Filter out statements we skipped over
            if i != stmts_end {
                stmts.swap(stmts_end, i);
            }
            stmts_end += 1;
        }

        stmts.truncate(stmts_end);
        result.stmts = stmts;
        result
    }
}

impl<'a> Parser<'a> {
    pub(super) fn append_part(
        &mut self,
        mut parts: StdVec<Part<'a>>,
        stmts: arena::Vec<'a, Stmt<'a>>,
    ) -> StdVec<Part<'a>> {
        self.current_part = Some(Part::default());
        let stmts = self.visit_stmts_and_prepend_temp_refs(stmts, Default::default());

        // Sanity check
        if self.current_scope != self.module_scope {
            panic!("Internal error: Scope stack imbalance")
        }

        let part = self.current_part.as_mut().unwrap();
        part.stmts = stmts;

        // Insert any relocated variable statements now
        if !self.relocated_top_level_vars.is_empty() {
            let mut already_declared = HashSet::default();
            for mut local in std::mem::take(&mut self.relocated_top_level_vars) {
                // Follow links because "var" declarations may be merged due to hoisting
                loop {
                    let link = self.symbols[local.r#ref.inner_index as usize].link.load();
                    if link == ast::INVALID_REF {
                        break;
                    }
                    local.r#ref = link;
                }

                // Only declare a given relocated variable once
                if already_declared.insert(local.r#ref) {
                    part.stmts.push(
                        self.alloc,
                        Stmt {
                            loc: local.loc,
                            data: S::SLocal(self.alloc.new_box(SLocal {
                                decls: self.alloc.vec_from_iter([Decl {
                                    binding: Binding {
                                        loc: local.loc,
                                        data: B::BIdentifier(BIdentifier { r#ref: local.r#ref }),
                                    },
                                    ..Default::default()
                                }]),
                                ..Default::default()
                            })),
                        },
                    );
                }
            }
        }

        // Reset the state for this part so we don't accidentally mutate it
        let mut part = self.current_part.take().unwrap();
        if !part.stmts.is_empty() {
            let mut flags = StmtsCanBeRemovedIfUnusedFlags::default();
            if self.options.mode == config::ModePassThrough {
                // Exports are tracked separately, so export clauses can normally always
                // be removed. Except we should keep them if we're not doing any format
                // conversion because exports are not re-emitted in that case.
                flags |= KEEP_EXPORT_CLAUSES;
            }
            part.can_be_removed_if_unused = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                .stmts_can_be_removed_if_unused(&part.stmts, flags);
            parts.push(part);
        }

        parts
    }
}
