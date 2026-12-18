//! Final parser pass and AST construction, js_parser.go:17815–18846.
use super::*;
use js_ast::*;
use std::mem::take;
use std::vec::Vec as StdVec;

pub fn parse<'a>(alloc: Alloc<'a>, log: Log, source: &'a Source, options: Options<'a>) -> (AST<'a>, bool) {
    #[cfg(test)]
    let _emit = super::ts_parser_emit::full_parse_scope();
    // Note: Go recovers lexer panics and returns a zero AST. Rust propagates LexResult.
    match parse_impl(alloc, log, source, options) {
        Ok(tree) => (tree, true),
        Err(_) => (empty_ast(), false),
    }
}

fn parse_impl<'a>(alloc: Alloc<'a>, log: Log, source: &'a Source, mut options: Options<'a>) -> LexResult<AST<'a>> {
    // Default options for JSX elements
    if options.jsx.factory.parts.is_empty() {
        options.jsx.factory =
            config::DefineExpr { parts: vec!["React".into(), "createElement".into()], ..Default::default() };
    }
    if options.jsx.fragment.parts.is_empty() && options.jsx.fragment.constant.is_none() {
        options.jsx.fragment =
            config::DefineExpr { parts: vec!["React".into(), "Fragment".into()], ..Default::default() };
    }
    if options.jsx.import_source.is_empty() {
        options.jsx.import_source = "react".into();
    }
    let lexer = js_lexer::new_lexer(log.clone(), source, options.ts)?;
    let mut p = new_parser(alloc, log, source, lexer, options);
    // Consume a leading hashbang comment
    let mut hashbang: &[u8] = b"";
    if p.lexer.token == js_lexer::THashbang {
        hashbang = p.lexer.raw();
        p.lexer.next()?;
    }
    // Allow top-level await
    p.fn_or_arrow_data_parse.r#await = AwaitOrYield::AllowExpr;
    p.fn_or_arrow_data_parse.is_top_level = true;
    // Parse the file in the first pass, but do not bind symbols
    let mut stmts = p.parse_stmts_up_to(
        js_lexer::TEndOfFile,
        ParseStmtOpts { is_module_scope: true, allow_directive_prologue: true, ..Default::default() },
    )?;
    p.prepare_for_visit_pass();
    // Insert a "use strict" directive if "alwaysStrict" is active
    let mut directives: StdVec<&'a [u8]> = StdVec::new();
    if p.options.ts_always_strict.as_ref().is_some_and(|s| s.value) {
        directives.push(b"use strict");
    }
    // Strip off all leading directives
    {
        let mut total_count = 0;
        let mut kept_count = 0;
        for i in 0..stmts.len() {
            match &stmts[i].data {
                S::SComment(_) => {
                    stmts.swap(kept_count, i);
                    kept_count += 1;
                    total_count += 1;
                }
                S::SDirective(s) => {
                    if p.is_strict_mode() && s.legacy_octal_loc.start > 0 {
                        p.mark_strict_mode_feature(
                            StrictModeFeature::LegacyOctalEscape,
                            source.range_of_legacy_octal_escape(s.legacy_octal_loc),
                            b"",
                        );
                    }
                    let directive = helpers::utf16_to_string(s.value);
                    // Remove duplicate directives
                    if !directives.contains(&directive.as_slice()) {
                        directives.push(alloc.slice(&directive));
                    }
                    // Remove this directive from the statement list
                    total_count += 1;
                }
                // Stop when the directive prologue ends
                _ => break,
            }
        }
        if kept_count < total_count {
            // Note: Rotate the discarded nodes to the end before dropping them.
            let len = stmts.len() - (total_count - kept_count);
            stmts[kept_count..].rotate_left(total_count - kept_count);
            stmts.truncate(len);
        }
    }
    // Add an empty part for the namespace export that we can fill in later
    let ns_export_part = Part { can_be_removed_if_unused: true, ..Default::default() };
    let mut before = vec![ns_export_part];
    let mut parts = StdVec::new();
    let mut after = StdVec::new();
    // Insert any injected import statements now that symbols have been declared
    for file in p.options.injected_files {
        let mut exports_no_conflict = StdVec::with_capacity(file.exports.len());
        let mut symbols = HashMap::default();
        if !file.define_name.is_empty() {
            let r = p.new_symbol(ast::SymbolOther, file.define_name.as_bytes());
            p.scopes[p.module_scope].generated.push(r);
            symbols.insert("default", ast::LocRef { r#ref: r, ..Default::default() });
            exports_no_conflict.push("default");
            p.injected_define_symbols.push(r);
        } else {
            for export in &file.exports {
                // Skip injecting this symbol if it's already declared locally (i.e. it's not a reference to a global)
                let alias = export.alias.as_str();
                if p.scopes[p.module_scope].members.contains_key(alias.as_bytes()) {
                    continue;
                }
                let parts: StdVec<_> = alias.split('.').collect();
                // The key must be a dot-separated identifier list
                if !parts.iter().all(|part| is_identifier(part.as_bytes())) {
                    continue;
                }
                let r = p.new_symbol(ast::SymbolInjected, alias.as_bytes());
                symbols.insert(alias, ast::LocRef { r#ref: r, ..Default::default() });
                if parts.len() == 1 {
                    // Handle the identifier case by generating an injected symbol directly
                    p.scopes[p.module_scope]
                        .members
                        .insert(alias.as_bytes(), ScopeMember { r#ref: r, ..Default::default() });
                } else {
                    // Handle the dot case using a map. This map is similar to the map
                    // "options.defines.DotDefines" but is kept separate instead of being
                    // implemented using the same mechanism because we allow you to use
                    // "define" to rewrite something to an injected symbol (i.e. we allow
                    // two levels of mappings). This was historically necessary to be able
                    // to map a dot name to an injected symbol because we previously didn't
                    // support dot names as injected symbols. But now dot names as injected
                    // symbols has been implemented, so supporting two levels of mappings
                    // is only for backward-compatibility.
                    let tail = *parts.last().unwrap();
                    p.injected_dot_names
                        .entry(tail)
                        .or_default()
                        .push(InjectedDotName { parts, injected_define_index: p.injected_define_symbols.len() as u32 });
                    p.injected_define_symbols.push(r);
                }
                exports_no_conflict.push(alias);
                p.injected_symbol_sources
                    .insert(r, InjectedSymbolSource { source: file.source.clone(), loc: export.loc });
            }
        }
        let (index, copy_index) =
            if file.is_copy_loader { (None, Some(file.source.index)) } else { (Some(file.source.index), None) };
        p.generate_import_stmt(
            file.source.key_path.text.clone(),
            Range::default(),
            &exports_no_conflict,
            &mut before,
            &symbols,
            index,
            copy_index,
        );
    }
    // When "using" declarations appear at the top level, we change all TDZ
    // variables in the top-level scope into "var" so that they aren't harmed
    // when they are moved into the try/catch statement that lowering will
    // generate.
    //
    // This is necessary because exported function declarations must be hoisted
    // outside of the try/catch statement because they can be evaluated before
    // this module is evaluated due to ESM cross-file function hoisting. And
    // these function bodies might reference anything else in this scope, which
    // must still work when those things are moved inside a try/catch statement.
    //
    // Before:
    //
    //   using foo = get()
    //   export function fn() {
    //     return [foo, new Bar]
    //   }
    //   class Bar {}
    //
    // After ("fn" is hoisted, "Bar" is converted to "var"):
    //
    //   export function fn() {
    //     return [foo, new Bar]
    //   }
    //   try {
    //     var foo = get();
    //     var Bar = class {};
    //   } catch (_) {
    //     ...
    //   } finally {
    //     ...
    //   }
    //
    // This is also necessary because other code might be appended to the code
    // that we're processing and expect to be able to access top-level variables.
    p.will_wrap_module_in_try_catch_for_using = p.should_lower_using_declarations(&stmts);
    // Bind symbols in a second pass over the AST. I started off doing this in a
    // single pass, but it turns out it's pretty much impossible to do this
    // correctly while handling arrow functions because of the grammar
    // ambiguities.
    //
    // Note that top-level lowered "using" declarations disable tree-shaking
    // because we only do tree-shaking on top-level statements and lowering
    // a top-level "using" declaration moves all top-level statements into a
    // nested scope.
    if !p.options.tree_shaking || p.will_wrap_module_in_try_catch_for_using {
        // When tree shaking is disabled, everything comes in a single part
        parts = p.append_part(parts, stmts);
    } else {
        let mut preprocessed_enums = HashMap::default();
        if !p.scopes_in_order_for_enum.is_empty() {
            // Preprocess TypeScript enums to improve code generation. Otherwise
            // uses of an enum before that enum has been declared won't be inlined:
            //
            //   console.log(Foo.FOO) // We want "FOO" to be inlined here
            //   const enum Foo { FOO = 0 }
            //
            // The TypeScript compiler itself contains code with this pattern, so
            // it's important to implement this optimization.
            for (i, stmt) in stmts.iter_mut().enumerate() {
                if matches!(stmt.data, S::SEnum(_)) {
                    // Note: Move each enum into its part now. Save its scope count
                    // to skip the same entries on the reversed visit stack below.
                    let mut order = p.scopes_in_order_for_enum[&stmt.loc].clone();
                    let count = order.len();
                    order.reverse();
                    let old = std::mem::replace(&mut p.scopes_in_order, order);
                    let generated = p.append_part(StdVec::new(), alloc.vec_from_iter([take(stmt)]));
                    preprocessed_enums.insert(i, (generated, count));
                    p.scopes_in_order = old;
                }
            }
        }
        // When tree shaking is enabled, each top-level statement is potentially a separate part
        for (i, stmt) in stmts.into_iter().enumerate() {
            if let Some((generated, count)) = preprocessed_enums.remove(&i) {
                parts.extend(generated);
                p.scopes_in_order.truncate(p.scopes_in_order.len() - count);
                continue;
            }
            match stmt.data {
                S::SLocal(s) => {
                    // Split up top-level multi-declaration variable statements
                    let mut s = s.into_inner();
                    for decl in take(&mut s.decls) {
                        let local = SLocal { decls: alloc.vec_from_iter([decl]), ..s };
                        parts = p.append_part(
                            parts,
                            alloc.vec_from_iter([Stmt { loc: stmt.loc, data: S::SLocal(alloc.new_box(local)) }]),
                        );
                    }
                }
                S::SImport(_) | S::SExportFrom(_) | S::SExportStar(_) => {
                    if !p.is_pass_through_mode() {
                        // Move imports (and import-like exports) to the top of the file to
                        // ensure that if they are converted to a require() call, the effects
                        // will take place before any other statements are evaluated.
                        before = p.append_part(before, alloc.vec_from_iter([stmt]));
                    } else {
                        // If we aren't doing any format conversion, just keep these statements
                        // inline where they were. Exports are sorted so order doesn't matter:
                        // https://262.ecma-international.org/6.0/#sec-module-namespace-exotic-objects.
                        // However, this is likely an aesthetic issue that some people will
                        // complain about. In addition, there are code transformation tools
                        // such as TypeScript and Babel with bugs where the order of exports
                        // in the file is incorrectly preserved instead of sorted, so preserving
                        // the order of exports ourselves here may be preferable.
                        parts = p.append_part(parts, alloc.vec_from_iter([stmt]));
                    }
                }
                S::SExportEquals(_) => {
                    // TypeScript "export = value;" becomes "module.exports = value;". This
                    // must happen at the end after everything is parsed because TypeScript
                    // moves this statement to the end when it generates code.
                    after = p.append_part(after, alloc.vec_from_iter([stmt]));
                }
                _ => parts = p.append_part(parts, alloc.vec_from_iter([stmt])),
            }
        }
    }
    // Insert a variable for "import.meta" at the top of the file if it was used.
    // We don't need to worry about "use strict" directives because this only
    // happens when bundling, in which case we are flatting the module scopes of
    // all modules together anyway so such directives are meaningless.
    if p.import_meta_ref != ast::INVALID_REF {
        let stmt = Stmt {
            data: S::SLocal(alloc.new_box(SLocal {
                kind: p.select_local_kind(LocalConst),
                decls: alloc.vec_from_iter([Decl {
                    binding: Binding {
                        data: B::BIdentifier(BIdentifier { r#ref: p.import_meta_ref }),
                        ..Default::default()
                    },
                    value_or_nil: Some(Expr {
                        data: E::EObject(alloc.new_box(EObject::default())),
                        ..Default::default()
                    }),
                }]),
                ..Default::default()
            })),
            ..Default::default()
        };
        before.push(Part {
            stmts: alloc.vec_from_iter([stmt]),
            declared_symbols: vec![DeclaredSymbol { r#ref: p.import_meta_ref, is_top_level: true }],
            can_be_removed_if_unused: true,
            ..Default::default()
        });
    }
    // Pop the module scope to apply the "ContainsDirectEval" rules
    p.pop_scope();
    let source_map_comment = take(&mut p.lexer.source_mapping_url);
    let mut tree = p.to_ast(before, parts, after, hashbang, directives);
    tree.source_map_comment = source_map_comment;
    Ok(tree)
}

fn empty_ast<'a>() -> AST<'a> {
    AST {
        module_type_data: Default::default(),
        parts: Default::default(),
        symbols: Default::default(),
        expr_comments: Default::default(),
        scopes: Default::default(),
        module_scope: NO_SCOPE,
        char_freq: Default::default(),
        manifest_for_yarn_pnp: Default::default(),
        hashbang: Default::default(),
        directives: Default::default(),
        url_for_css: Default::default(),
        top_level_symbol_to_parts_from_parser: Default::default(),
        ts_enums: Default::default(),
        const_values: Default::default(),
        mangled_props: Default::default(),
        reserved_props: Default::default(),
        import_records: Default::default(),
        named_imports: Default::default(),
        named_exports: Default::default(),
        export_star_import_records: Default::default(),
        source_map_comment: Default::default(),
        export_keyword: Default::default(),
        top_level_await_keyword: Default::default(),
        live_top_level_await_keyword: Default::default(),
        exports_ref: Default::default(),
        module_ref: Default::default(),
        wrapper_ref: Default::default(),
        approximate_line_count: Default::default(),
        nested_scope_slot_counts: Default::default(),
        has_lazy_export: Default::default(),
        uses_exports_ref: Default::default(),
        uses_module_ref: Default::default(),
        exports_kind: Default::default(),
    }
}

#[derive(Default)]
pub struct HelperCall<'a> {
    pub global: StdVec<&'a str>,
    pub runtime: &'a str,
}

// Note: Lexer borrows its source. Use the empty input for the equivalent of
// Go's zero lexer so arbitrary binary data never reaches the JS lexer.
pub(super) fn empty_lexer<'a>(log: Log) -> Lexer<'a> {
    static EMPTY: std::sync::OnceLock<Source> = std::sync::OnceLock::new();
    js_lexer::new_lexer(log, EMPTY.get_or_init(Source::default), Default::default()).unwrap()
}

pub fn lazy_export_ast<'a>(
    alloc: Alloc<'a>,
    log: Log,
    source: &'a Source,
    options: Options<'a>,
    mut expr: Expr<'a>,
    helper_call: Option<&HelperCall<'a>>,
) -> AST<'a> {
    // Don't create a new lexer using js_lexer.NewLexer() here since that will
    // actually attempt to parse the first token, which might cause a syntax
    // error.
    let mut p = new_parser(alloc, log.clone(), source, empty_lexer(log), options);
    p.prepare_for_visit_pass();
    // Defer the actual code generation until linking
    let mut part = Part::default();
    // Optionally call a runtime API function to transform the expression
    if let Some(helper) = helper_call {
        p.current_part = Some(part);
        if let Some((&first, rest)) = helper.global.split_first() {
            let r = p.new_symbol(ast::SymbolUnbound, first.as_bytes());
            p.record_usage(r);
            let mut target = Expr {
                data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref: r, ..Default::default() })),
                ..Default::default()
            };
            let mut kind = NormalCall;
            for &name in rest {
                target = Expr {
                    data: E::EDot(alloc.new_box(EDot { target, name, ..Default::default() })),
                    ..Default::default()
                };
                kind = TargetWasOriginallyPropertyAccess;
            }
            expr = Expr {
                loc: expr.loc,
                data: E::ECall(alloc.new_box(ECall {
                    target,
                    kind,
                    args: alloc.vec_from_iter([expr]),
                    ..Default::default()
                })),
            };
        } else {
            expr = p.call_runtime(expr.loc, helper.runtime, alloc.vec_from_iter([expr]));
        }
        part = p.current_part.take().unwrap();
    }
    part.stmts =
        alloc.vec_from_iter([Stmt { loc: expr.loc, data: S::SLazyExport(alloc.new_box(SLazyExport { value: expr })) }]);
    // Add an empty part for the namespace export that we can fill in later
    let ns_export_part = Part { can_be_removed_if_unused: true, ..Default::default() };
    let mut tree = p.to_ast(vec![ns_export_part], vec![part], StdVec::new(), b"", StdVec::new());
    tree.has_lazy_export = true;
    tree
}

pub fn glob_resolve_ast<'a>(
    alloc: Alloc<'a>,
    log: Log,
    source: &'a Source,
    import_records: StdVec<ast::ImportRecord>,
    object: arena::Box<'a, EObject<'a>>,
    name: &'a str,
) -> AST<'a> {
    // Don't create a new lexer using js_lexer.NewLexer() here since that will
    // actually attempt to parse the first token, which might cause a syntax
    // error.
    let mut p = new_parser(alloc, log.clone(), source, empty_lexer(log), Options::default());
    p.prepare_for_visit_pass();
    // Add an empty part for the namespace export that we can fill in later
    let ns_export_part = Part { can_be_removed_if_unused: true, ..Default::default() };
    assert!(p.import_records.is_empty(), "Internal error");
    p.import_records = import_records;
    let import_record_indices = (0..p.import_records.len() as u32).collect();
    let r = p.new_symbol(ast::SymbolOther, name.as_bytes());
    p.scopes[p.module_scope].generated.push(r);
    let part = Part { import_record_indices, ..Default::default() };
    p.current_part = Some(part);
    let value = p.call_runtime(
        Loc::default(),
        "__glob",
        alloc.vec_from_iter([Expr { data: E::EObject(object), ..Default::default() }]),
    );
    let mut part = p.current_part.take().unwrap();
    part.stmts = alloc.vec_from_iter([Stmt {
        data: S::SLocal(alloc.new_box(SLocal {
            is_export: true,
            decls: alloc.vec_from_iter([Decl {
                binding: Binding { data: B::BIdentifier(BIdentifier { r#ref: r }), ..Default::default() },
                value_or_nil: Some(value),
            }]),
            ..Default::default()
        })),
        ..Default::default()
    }]);
    p.esm_export_keyword.len = 1;
    p.to_ast(vec![ns_export_part], vec![part], StdVec::new(), b"", StdVec::new())
}

impl<'a> Parser<'a> {
    pub(super) fn prepare_for_visit_pass(&mut self) {
        // Note: The visit pass pops the next scope from the end.
        self.scopes_in_order.reverse();
        self.push_scope_for_visit_pass(ScopeEntry, Loc { start: LOC_MODULE_SCOPE });
        self.fn_or_arrow_data_visit.is_outside_fn_or_arrow = true;
        self.module_scope = self.current_scope;
        // Force-enable strict mode if that's the way TypeScript is configured
        if self.options.ts_always_strict.as_ref().is_some_and(|s| s.value) {
            self.scopes[self.current_scope].strict_mode = ImplicitStrictModeTSAlwaysStrict;
        }
        // Determine whether or not this file is ESM
        self.is_file_considered_to_have_esm_exports = self.esm_export_keyword.len > 0
            || self.esm_import_meta.len > 0
            || self.top_level_await_keyword.len > 0
            || self.options.module_type_data.r#type.is_esm();
        self.is_file_considered_esm =
            self.is_file_considered_to_have_esm_exports || self.esm_import_statement_keyword.len > 0;
        // Legacy HTML comments are not allowed in ESM files
        if self.is_file_considered_esm && self.lexer.legacy_html_comment_range.len > 0 {
            let (_, notes) = self.why_es_module();
            self.log.add_error_with_notes(
                Some(&mut self.tracker),
                self.lexer.legacy_html_comment_range,
                "Legacy HTML single-line comments are not allowed in ECMAScript modules",
                notes,
            );
        }
        // ECMAScript modules are always interpreted as strict mode. This has to be
        // done before "hoistSymbols" because strict mode can alter hoisting (!).
        if self.is_file_considered_esm {
            self.scopes.recursive_set_strict_mode(self.module_scope, ImplicitStrictModeESM);
        }
        self.hoist_symbols(self.module_scope);
        self.require_ref = if !self.is_pass_through_mode() {
            self.declare_common_js_symbol(ast::SymbolUnbound, b"require")
        } else {
            self.new_symbol(ast::SymbolUnbound, b"require")
        };
        // CommonJS-style exports are only enabled if this isn't using ECMAScript-
        // style exports. You can still use "require" in ESM, just not "module" or
        // "exports". You can also still use "import" in CommonJS.
        if !self.is_pass_through_mode() && !self.is_file_considered_to_have_esm_exports {
            // CommonJS-style exports
            self.exports_ref = self.declare_common_js_symbol(ast::SymbolHoisted, b"exports");
            self.module_ref = self.declare_common_js_symbol(ast::SymbolHoisted, b"module");
        } else {
            // ESM-style exports
            self.exports_ref = self.new_symbol(ast::SymbolHoisted, b"exports");
            self.module_ref = self.new_symbol(ast::SymbolHoisted, b"module");
        }
        // Handle "@jsx" and "@jsxFrag" pragmas now that lexing is done
        if self.options.jsx.parse {
            use logger::{Warning, MSG_ID_JS_UNSUPPORTED_JSX_COMMENT as ID};
            let runtime = &self.lexer.jsx_runtime_pragma_comment;
            match runtime.text.as_str() {
                "" => {}
                "automatic" => self.options.jsx.automatic_runtime = true,
                "classic" => self.options.jsx.automatic_runtime = false,
                text => {
                    if !cfg!(feature = "wasm-slim") {
                        self.log.add_id_with_notes(
                            ID,
                            Warning,
                            Some(&mut self.tracker),
                            runtime.range,
                            format!("Invalid JSX runtime: {}", go_std::strconv::quote_str(text)),
                            vec![logger::MsgData {
                                text: "The JSX runtime can only be set to either \"classic\" or \"automatic\".".into(),
                                ..Default::default()
                            }],
                        );
                    }
                }
            }
            let factory = &self.lexer.jsx_factory_pragma_comment;
            if !factory.text.is_empty() {
                if self.options.jsx.automatic_runtime {
                    if !cfg!(feature = "wasm-slim") {
                        self.log.add_id(
                            ID,
                            Warning,
                            Some(&mut self.tracker),
                            factory.range,
                            "The JSX factory cannot be set when using React's \"automatic\" JSX transform",
                        );
                    }
                } else {
                    let (expr, _) = parse_define_expr(self.alloc, factory.text.as_bytes());
                    if !expr.parts.is_empty() {
                        self.options.jsx.factory = expr
                    } else if !cfg!(feature = "wasm-slim") {
                        self.log.add_id(
                            ID,
                            Warning,
                            Some(&mut self.tracker),
                            factory.range,
                            format!("Invalid JSX factory: {}", factory.text),
                        );
                    }
                }
            }
            let fragment = &self.lexer.jsx_fragment_pragma_comment;
            if !fragment.text.is_empty() {
                if self.options.jsx.automatic_runtime {
                    if !cfg!(feature = "wasm-slim") {
                        self.log.add_id(
                            ID,
                            Warning,
                            Some(&mut self.tracker),
                            fragment.range,
                            "The JSX fragment cannot be set when using React's \"automatic\" JSX transform",
                        );
                    }
                } else {
                    let (expr, _) = parse_define_expr(self.alloc, fragment.text.as_bytes());
                    if !expr.parts.is_empty() || expr.constant.is_some() {
                        self.options.jsx.fragment = expr
                    } else if !cfg!(feature = "wasm-slim") {
                        self.log.add_id(
                            ID,
                            Warning,
                            Some(&mut self.tracker),
                            fragment.range,
                            format!("Invalid JSX fragment: {}", fragment.text),
                        );
                    }
                }
            }
            let source = &self.lexer.jsx_import_source_pragma_comment;
            if !source.text.is_empty() {
                if !self.options.jsx.automatic_runtime {
                    if !cfg!(feature = "wasm-slim") {
                        self.log.add_id_with_notes(
                            ID,
                            Warning,
                            Some(&mut self.tracker),
                            source.range,
                            "The JSX import source cannot be set without also enabling React's \"automatic\" JSX transform",
                            vec![logger::MsgData {
                                text: "You can enable React's \"automatic\" JSX transform for this file by using a \"@jsxRuntime automatic\" comment.".into(),
                                ..Default::default()
                            }],
                        );
                    }
                } else {
                    self.options.jsx.import_source.clone_from(&source.text);
                }
            }
        }
        // Force-enable strict mode if the JSX "automatic" runtime is enabled and
        // there is at least one JSX element. This is because the automatically-
        // generated import statement turns the file into an ES module. This behavior
        // matches TypeScript which also does this. See this PR for more information:
        // https://github.com/microsoft/TypeScript/pull/39199
        if self.scopes[self.current_scope].strict_mode == SloppyMode
            && self.options.jsx.automatic_runtime
            && self.first_jsx_element_loc.start != -1
        {
            self.scopes[self.current_scope].strict_mode = ImplicitStrictModeJSXAutomaticRuntime;
        }
    }

    fn declare_common_js_symbol(&mut self, kind: ast::SymbolKind, name: &'a [u8]) -> Ref {
        let member = self.scopes[self.module_scope].members.get(name).copied();
        // If the code declared this symbol using "var name", then this is actually
        // not a collision. For example, node will let you do this:
        //
        //   var exports;
        //   module.exports.foo = 123;
        //   console.log(exports.foo);
        //
        // This works because node's implementation of CommonJS wraps the entire
        // source file like this:
        //
        //   (function(require, exports, module, __filename, __dirname) {
        //     var exports;
        //     module.exports.foo = 123;
        //     console.log(exports.foo);
        //   })
        //
        // Both the "exports" argument and "var exports" are hoisted variables, so
        // they don't collide.
        if let Some(m) = member {
            if self.symbols[m.r#ref.inner_index as usize].kind == ast::SymbolHoisted
                && kind == ast::SymbolHoisted
                && !self.is_file_considered_to_have_esm_exports
            {
                return m.r#ref;
            }
        }
        // Create a new symbol if we didn't merge with an existing one above
        let r = self.new_symbol(kind, name);
        // If the variable wasn't declared, declare it now. This means any references
        // to this name will become bound to this symbol after this (since we haven't
        // run the visit pass yet).
        if member.is_none() {
            self.scopes[self.module_scope].members.insert(name, ScopeMember { r#ref: r, loc: Loc { start: -1 } });
            return r;
        }
        // If the variable was declared, then it shadows this symbol. The code in
        // this module will be unable to reference this symbol. However, we must
        // still add the symbol to the scope so it gets minified (automatically-
        // generated code may still reference the symbol).
        self.scopes[self.module_scope].generated.push(r);
        r
    }

    // Compute a character frequency histogram for everything that's not a bound
    // symbol. This is used to modify how minified names are generated for slightly
    // better gzip compression. Even though it's a very small win, we still do it
    // because it's simple to do and very cheap to compute.
    fn compute_character_frequency(&self) -> Option<std::boxed::Box<ast::CharFreq>> {
        if !self.options.minify_identifiers || self.source.index == runtime::SOURCE_INDEX {
            return None;
        }
        // Add everything in the file to the histogram
        let mut freq = std::boxed::Box::<ast::CharFreq>::default();
        freq.scan(&self.source.contents, 1);
        // Subtract out all comments
        for &range in &self.lexer.all_comments {
            freq.scan(self.source.text_for_range(range), -1);
        }
        // Subtract out all import paths
        for record in &self.import_records {
            if !record.source_index.is_valid() {
                freq.scan(&record.path.text, -1);
            }
        }
        // Subtract out all symbols that will be minified
        // Note: Traverse iteratively so deeply nested scopes don't consume the native stack.
        let mut pending = vec![self.module_scope];
        while let Some(id) = pending.pop() {
            let scope = &self.scopes[id];
            for member in scope.members.values() {
                let symbol = &self.symbols[member.r#ref.inner_index as usize];
                if symbol.slot_namespace() != ast::SlotMustNotBeRenamed {
                    freq.scan(symbol.original_name, (symbol.use_count_estimate as i32).wrapping_neg());
                }
            }
            if scope.label.r#ref != ast::INVALID_REF {
                let symbol = &self.symbols[scope.label.r#ref.inner_index as usize];
                if symbol.slot_namespace() != ast::SlotMustNotBeRenamed {
                    freq.scan(symbol.original_name, (symbol.use_count_estimate as i32).wrapping_neg().wrapping_sub(1));
                }
            }
            pending.extend(scope.children.iter().rev().copied());
        }
        // Subtract out all properties that will be mangled
        for r in self.mangled_props.values() {
            let symbol = &self.symbols[r.inner_index as usize];
            freq.scan(symbol.original_name, (symbol.use_count_estimate as i32).wrapping_neg());
        }
        Some(freq)
    }
}

impl<'a> Parser<'a> {
    #[allow(clippy::too_many_arguments)]
    fn generate_import_stmt(
        &mut self,
        path: StdVec<u8>,
        mut path_range: Range,
        imports: &[&'a str],
        parts: &mut StdVec<Part<'a>>,
        symbols: &HashMap<&'a str, ast::LocRef>,
        source_index: Option<u32>,
        copy_source_index: Option<u32>,
    ) -> u32 {
        if path_range.len == 0 {
            let mut is_first = true;
            for it in symbols.values() {
                if is_first || it.loc.start < path_range.loc.start {
                    path_range.loc = it.loc
                }
                is_first = false;
            }
        }
        // Note: Only the generated ASCII identifier needs a text view. The record keeps the original path bytes.
        let name = generate_non_unique_name_from_path(&go_std::utf8::to_string_like_go(&path));
        let namespace_ref = self.new_symbol(ast::SymbolOther, self.alloc.slice(format!("import_{name}").as_bytes()));
        self.scopes[self.module_scope].generated.push(namespace_ref);
        let mut declared_symbols = StdVec::with_capacity(1 + imports.len());
        let mut clause_items = self.alloc.new_vec();
        let import_record_index =
            self.add_import_record(ast::ImportStmt, ast::EvaluationPhase, path_range, path, None, Default::default());
        let record = &mut self.import_records[import_record_index as usize];
        if let Some(index) = source_index {
            record.source_index = ast::make_index32(index)
        }
        if let Some(index) = copy_source_index {
            record.copy_source_index = ast::make_index32(index)
        }
        declared_symbols.push(DeclaredSymbol { r#ref: namespace_ref, is_top_level: true });
        // Create per-import information
        for &alias in imports {
            let it = symbols[alias];
            declared_symbols.push(DeclaredSymbol { r#ref: it.r#ref, is_top_level: true });
            clause_items.push(self.alloc, ClauseItem { alias, alias_loc: it.loc, name: it, ..Default::default() });
            self.is_import_item.insert(it.r#ref, true);
            self.named_imports.insert(
                it.r#ref,
                NamedImport {
                    alias: alias.as_bytes(),
                    alias_loc: it.loc,
                    namespace_ref,
                    import_record_index,
                    ..Default::default()
                },
            );
        }
        // Append a single import to the end of the file (ES6 imports are hoisted
        // so we don't need to worry about where the import statement goes)
        parts.push(Part {
            declared_symbols,
            import_record_indices: vec![import_record_index],
            stmts: self.alloc.vec_from_iter([Stmt {
                loc: path_range.loc,
                data: S::SImport(self.alloc.new_box(SImport {
                    namespace_ref,
                    items: Some(clause_items),
                    import_record_index,
                    is_single_line: true,
                    ..Default::default()
                })),
            }]),
            ..Default::default()
        });
        import_record_index
    }
}

// Sort the keys for determinism
fn sorted_keys_of_map_string_loc_ref<'a>(map: &HashMap<&'a str, ast::LocRef>) -> StdVec<&'a str> {
    let mut keys: StdVec<_> = map.keys().copied().collect();
    keys.sort();
    keys
}

impl<'a> Parser<'a> {
    // Note: Consume the parser to transfer the scope tree and all symbol maps into the AST.
    #[allow(clippy::wrong_self_convention)]
    fn to_ast(
        mut self,
        mut before: StdVec<Part<'a>>,
        mut parts: StdVec<Part<'a>>,
        after: StdVec<Part<'a>>,
        hashbang: &'a [u8],
        directives: StdVec<&'a [u8]>,
    ) -> AST<'a> {
        // Insert an import statement for any runtime imports we generated
        if !self.runtime_imports.is_empty() && !self.options.omit_runtime_for_tests {
            let symbols = take(&mut self.runtime_imports);
            let keys = sorted_keys_of_map_string_loc_ref(&symbols);
            self.generate_import_stmt(
                b"<runtime>".to_vec(),
                Range::default(),
                &keys,
                &mut before,
                &symbols,
                Some(runtime::SOURCE_INDEX),
                None,
            );
        }
        // Insert an import statement for any jsx runtime imports we generated
        if !self.jsx_runtime_imports.is_empty() && !self.options.omit_jsx_runtime_for_tests {
            let symbols = take(&mut self.jsx_runtime_imports);
            let keys = sorted_keys_of_map_string_loc_ref(&symbols);
            // Determine the runtime source and whether it's prod or dev
            let suffix = if self.options.jsx.development { "/jsx-dev-runtime" } else { "/jsx-runtime" };
            let path = format!("{}{suffix}", self.options.jsx.import_source);
            self.generate_import_stmt(path.into_bytes(), Range::default(), &keys, &mut before, &symbols, None, None);
        }
        // Insert an import statement for any legacy jsx imports we generated (i.e., createElement)
        if !self.jsx_legacy_imports.is_empty() && !self.options.omit_jsx_runtime_for_tests {
            let symbols = take(&mut self.jsx_legacy_imports);
            let keys = sorted_keys_of_map_string_loc_ref(&symbols);
            let path = take(&mut self.options.jsx.import_source);
            self.generate_import_stmt(path.into_bytes(), Range::default(), &keys, &mut before, &symbols, None, None);
        }
        // Insert imports for each glob pattern
        for glob in take(&mut self.glob_pattern_imports) {
            let mut symbols = HashMap::default();
            symbols.insert(glob.name, ast::LocRef { loc: glob.approximate_range.loc, r#ref: glob.r#ref });
            let index = self.generate_import_stmt(
                helpers::glob_pattern_to_string(&glob.parts).into_bytes(),
                glob.approximate_range,
                &[glob.name],
                &mut before,
                &symbols,
                None,
                None,
            );
            let record = &mut self.import_records[index as usize];
            record.assert_or_with = glob.assert_or_with.map(Arc::new);
            record.phase = glob.phase;
            record.glob_pattern =
                Some(Arc::new(ast::GlobPattern { parts: glob.parts, export_alias: glob.name.into(), kind: glob.kind }));
        }
        // Generated imports are inserted before other code instead of appending them
        // to the end of the file. Appending them should work fine because JavaScript
        // import statements are "hoisted" to run before the importing file. However,
        // some buggy JavaScript toolchains such as the TypeScript compiler convert
        // ESM into CommonJS by replacing "import" statements inline without doing
        // any hoisting, which is incorrect. See the following issue for more info:
        // https://github.com/microsoft/TypeScript/issues/16166. Since JSX-related
        // imports are present in the generated code when bundling is disabled, and
        // could therefore be processed by these buggy tools, it's more robust to put
        // them at the top even though it means potentially reallocating almost the
        // entire array of parts.
        if !before.is_empty() {
            before.extend(parts);
            parts = before;
        }
        parts.extend(after);
        // Handle import paths after the whole file has been visited because we need
        // symbol usage counts to be able to remove unused type-only imports in
        // TypeScript code.
        let mut kept_import_equals = false;
        let mut removed_import_equals = false;
        // Note: Move each part into current_part while scanning. Retain in place.
        let mut part_index = 0;
        parts.retain_mut(|part| {
            let stmts = take(&mut part.stmts);
            self.current_part = Some(take(part));
            let result = self.scan_for_imports_and_exports(stmts);
            *part = self.current_part.take().unwrap();
            part.stmts = result.stmts;
            kept_import_equals |= result.kept_import_equals;
            removed_import_equals |= result.removed_import_equals;
            let keep = !part.stmts.is_empty() || part_index == NS_EXPORT_PART_INDEX;
            if keep && self.scopes[self.module_scope].contains_direct_eval && !part.declared_symbols.is_empty() {
                // If this file contains a direct call to "eval()", all parts that
                // declare top-level symbols must be kept since the eval'd code may
                // reference those symbols.
                part.can_be_removed_if_unused = false;
            }
            part_index += 1;
            keep
        });
        // We need to iterate multiple times if an import-equals statement was
        // removed and there are more import-equals statements that may be removed.
        // In the example below, a/b/c should be kept but x/y/z should be removed
        // (and removal requires multiple passes):
        //
        //   import a = foo.a
        //   import b = a.b
        //   import c = b.c
        //
        //   import x = foo.x
        //   import y = x.y
        //   import z = y.z
        //
        //   export let bar = c
        //
        // This is a smaller version of the general import/export scanning loop above.
        // We only want to repeat the code that eliminates TypeScript import-equals
        // statements, not the other code in the loop above.
        while kept_import_equals && removed_import_equals {
            kept_import_equals = false;
            removed_import_equals = false;
            part_index = 0;
            parts.retain_mut(|part| {
                let result = self.scan_for_unused_ts_import_equals(take(&mut part.stmts));
                part.stmts = result.stmts;
                kept_import_equals |= result.kept_import_equals;
                removed_import_equals |= result.removed_import_equals;
                let keep = !part.stmts.is_empty() || part_index == NS_EXPORT_PART_INDEX;
                part_index += 1;
                keep
            });
        }
        // Do a second pass for exported items now that imported items are filled out
        for part in &parts {
            for stmt in &part.stmts {
                if let S::SExportClause(s) = &stmt.data {
                    for item in &s.items {
                        // Mark re-exported imports as such
                        if let Some(import) = self.named_imports.get_mut(&item.name.r#ref) {
                            import.is_exported = true
                        }
                    }
                }
            }
        }
        // Analyze cross-part dependencies for tree shaking and code splitting
        {
            // Map locals to parts
            for (index, part) in parts.iter().enumerate() {
                for declared in &part.declared_symbols {
                    if declared.is_top_level {
                        // If this symbol was merged, use the symbol at the end of the
                        // linked list in the map. This is the case for multiple "var"
                        // declarations with the same name, for example.
                        let mut r = declared.r#ref;
                        loop {
                            let link = self.symbols[r.inner_index as usize].link();
                            if link == ast::INVALID_REF {
                                break;
                            }
                            r = link;
                        }
                        self.top_level_symbol_to_parts.entry(r).or_default().push(index as u32);
                    }
                }
            }
            // Pulling in the exports of this module always pulls in the export part
            self.top_level_symbol_to_parts.entry(self.exports_ref).or_default().push(NS_EXPORT_PART_INDEX);
        }
        // Make a wrapper symbol in case we need to be wrapped in a closure
        let wrapper_ref = self.new_symbol(
            ast::SymbolOther,
            self.alloc.slice(format!("require_{}", self.source.identifier_name).as_bytes()),
        );
        // Assign slots to symbols in nested scopes. This is some precomputation for
        // the symbol renaming pass that will happen later in the linker. It's done
        // now in the parser because we want it to be done in parallel per file and
        // we're already executing code in a dedicated goroutine for this file.
        let mut nested_scope_slot_counts = ast::SlotCounts::default();
        if self.options.minify_identifiers {
            nested_scope_slot_counts = assign_nested_scope_slots(&self.scopes, self.module_scope, &mut self.symbols);
        }
        let mut exports_kind = ExportsNone;
        let uses_exports_ref = self.symbols[self.exports_ref.inner_index as usize].use_count_estimate > 0;
        let uses_module_ref = self.symbols[self.module_ref.inner_index as usize].use_count_estimate > 0;
        if self.esm_export_keyword.len > 0 || self.esm_import_meta.len > 0 || self.top_level_await_keyword.len > 0 {
            exports_kind = ExportsESM
        } else if uses_exports_ref || uses_module_ref || self.has_top_level_return {
            exports_kind = ExportsCommonJS
        } else {
            // If this module has no exports, try to determine what kind of module it
            // is by looking at node's "type" field in "package.json" and/or whether
            // the file extension is ".mjs"/".mts" or ".cjs"/".cts".
            if self.options.module_type_data.r#type.is_common_js() {
                // ".cjs" or ".cts" or ("type: commonjs" and (".js" or ".jsx" or ".ts" or ".tsx"))
                exports_kind = ExportsCommonJS
            } else if self.options.module_type_data.r#type.is_esm() {
                // ".mjs" or ".mts" or ("type: module" and (".js" or ".jsx" or ".ts" or ".tsx"))
                exports_kind = ExportsESM
            } else {
                // Treat unknown modules containing an import statement as ESM. Otherwise
                // the bundler will treat this file as CommonJS if it's imported and ESM
                // if it's not imported.
                if self.esm_import_statement_keyword.len > 0 {
                    exports_kind = ExportsESM
                }
            }
        }
        AST {
            parts,
            char_freq: self.compute_character_frequency(),
            module_type_data: self.options.structural.module_type_data,
            scopes: self.scopes,
            module_scope: self.module_scope,
            symbols: self.symbols,
            exports_ref: self.exports_ref,
            module_ref: self.module_ref,
            wrapper_ref,
            hashbang,
            directives,
            named_imports: self.named_imports,
            named_exports: self.named_exports,
            ts_enums: self.ts_enums,
            const_values: self.const_values,
            expr_comments: self.expr_comments.unwrap_or_default(),
            nested_scope_slot_counts,
            top_level_symbol_to_parts_from_parser: self.top_level_symbol_to_parts,
            export_star_import_records: self.export_star_import_records,
            import_records: self.import_records,
            approximate_line_count: (self.lexer.approximate_newline_count as i32).wrapping_add(1),
            mangled_props: self.mangled_props,
            reserved_props: self.reserved_props,
            manifest_for_yarn_pnp: (!matches!(self.manifest_for_yarn_pnp.data, E::EMissing(_)))
                .then_some(self.manifest_for_yarn_pnp),
            url_for_css: Default::default(),
            has_lazy_export: false,
            source_map_comment: Default::default(),
            // CommonJS features
            uses_exports_ref,
            uses_module_ref,
            exports_kind,
            // ES6 features
            export_keyword: self.esm_export_keyword,
            top_level_await_keyword: self.top_level_await_keyword,
            live_top_level_await_keyword: self.live_top_level_await_keyword,
        }
    }
}

// Note: This crate currently has no dependency on renamer. Keep the same
// implementation as renamer::assign_nested_scope_slots (renamer.go:314–383)
// until the workspace adds that dependency.
use ast::SlotCounts;
fn assign_nested_scope_slots(tree: &ScopeTree, module_scope: ScopeId, symbols: &mut [ast::Symbol]) -> SlotCounts {
    let module_scope = &tree[module_scope];
    let top_level = || module_scope.members.values().map(|m| m.r#ref).chain(module_scope.generated.iter().copied());

    // Temporarily set the nested scope slots of top-level symbols to valid so
    // they aren't renamed in nested scopes. This prevents us from accidentally
    // assigning nested scope slots to variables declared using "var" in a nested
    // scope that are actually hoisted up to the module scope to become a top-
    // level symbol.
    let valid_slot = ast::make_index32(1);
    for r in top_level() {
        symbols[r.inner_index as usize].nested_scope_slot = valid_slot;
    }

    // Assign nested scope slots independently for each nested scope
    let mut slot_counts = SlotCounts::default();
    let mut pending = Vec::new();
    let mut sorted_members = Vec::new();
    for &child in &module_scope.children {
        pending.push((child, SlotCounts::default()));
        // Note: Fold the recursive UnionMax into a running maximum. Each child
        // inherits its parent's counts, never the counts of a preceding sibling.
        while let Some((id, mut slot)) = pending.pop() {
            let scope = &tree[id];
            assign_nested_scope_slots_helper(scope, symbols, &mut slot, &mut sorted_members);
            slot_counts.union_max(slot);

            // Assign slots for the symbols of child scopes
            pending.extend(scope.children.iter().rev().map(|&id| (id, slot)));
        }
    }

    // Then set the nested scope slots of top-level symbols back to zero. Top-
    // level symbols are not supposed to have nested scope slots.
    for r in top_level() {
        symbols[r.inner_index as usize].nested_scope_slot = ast::Index32::default();
    }
    slot_counts
}

fn assign_nested_scope_slots_helper(
    scope: &js_ast::Scope,
    symbols: &mut [ast::Symbol],
    slot: &mut SlotCounts,
    sorted_members: &mut Vec<u32>,
) {
    // Sort member map keys for determinism
    sorted_members.clear();
    sorted_members.extend(scope.members.values().map(|member| member.r#ref.inner_index));
    sorted_members.sort();

    // Assign slots for this scope's symbols. Only do this if the slot is
    // not already assigned. Nested scopes have copies of symbols from parent
    // scopes and we want to use the slot from the parent scope, not child scopes.
    for inner_index in sorted_members.iter().copied().chain(scope.generated.iter().map(|r| r.inner_index)) {
        let symbol = &mut symbols[inner_index as usize];
        let ns = symbol.slot_namespace();
        if ns != ast::SlotMustNotBeRenamed && !symbol.nested_scope_slot.is_valid() {
            let next = &mut slot.0[ns as usize];
            symbol.nested_scope_slot = ast::make_index32(*next);
            *next += 1;
        }
    }

    // Labels are always declared in a nested scope, so we don't need to check.
    if scope.label.r#ref != ast::INVALID_REF {
        let symbol = &mut symbols[scope.label.r#ref.inner_index as usize];
        let next = &mut slot.0[ast::SlotLabel as usize];
        symbol.nested_scope_slot = ast::make_index32(*next);
        *next += 1;
    }
}
