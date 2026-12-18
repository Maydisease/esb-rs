//! Port of visitAndAppendStmt in internal/js_parser/js_parser.go.
use super::js_parser_visit_class::*;
use super::js_parser_visit_expr::{ExprIn, TypeofStringOrder};
use super::js_parser_visit_mangle::*;
use super::js_parser_visit_stmts::*;
use super::*;
use js_ast::*;
use std::mem::take;

type Stmts<'a> = arena::Vec<'a, Stmt<'a>>;

fn identifier<'a>(alloc: Alloc<'a>, loc: Loc, r#ref: Ref) -> Expr<'a> {
    Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref, ..Default::default() })) }
}

impl<'a> Parser<'a> {
    // Note: Keep the larger arms in separate functions so nested statements
    // don't reserve stack space for every temporary in the whole switch.
    pub(super) fn visit_and_append_stmt(&mut self, mut stmts: Stmts<'a>, stmt: Stmt<'a>) -> Stmts<'a> {
        // By default any statement ends the const local prefix
        let was_after_after_const_local_prefix = self.scopes[self.current_scope].is_after_const_local_prefix;
        self.scopes[self.current_scope].is_after_const_local_prefix = true;
        let alloc = self.alloc;
        let loc = stmt.loc;
        let data = match stmt.data {
            S::SEmpty(_) | S::SComment(_) => {
                // Comments do not end the const local prefix
                self.scopes[self.current_scope].is_after_const_local_prefix = was_after_after_const_local_prefix;
                stmt.data
            }
            S::SDebugger(_) => {
                // Debugger statements do not end the const local prefix
                self.scopes[self.current_scope].is_after_const_local_prefix = was_after_after_const_local_prefix;
                if self.options.drop_debugger {
                    return stmts;
                }
                stmt.data
            }
            S::STypeScript(_) => {
                // Type annotations do not end the const local prefix
                self.scopes[self.current_scope].is_after_const_local_prefix = was_after_after_const_local_prefix;

                // Erase TypeScript constructs from the output completely
                return stmts;
            }
            S::SDirective(ref s) => {
                // Directives do not end the const local prefix
                self.scopes[self.current_scope].is_after_const_local_prefix = was_after_after_const_local_prefix;
                if self.is_strict_mode() && s.legacy_octal_loc.start > 0 {
                    self.mark_strict_mode_feature(
                        StrictModeFeature::LegacyOctalEscape,
                        self.source.range_of_legacy_octal_escape(s.legacy_octal_loc),
                        b"",
                    );
                }
                stmt.data
            }
            S::SImport(ref s) => {
                self.record_declared_symbol(s.namespace_ref);
                if let Some(name) = s.default_name {
                    self.record_declared_symbol(name.r#ref);
                }
                if let Some(items) = &s.items {
                    for item in items {
                        self.record_declared_symbol(item.name.r#ref);
                    }
                }
                stmt.data
            }
            S::SExportClause(mut s) => {
                // "export {foo}"
                let mut end = 0;
                for i in 0..s.items.len() {
                    let item = &mut s.items[i];
                    let name = self.load_name_from_ref(item.name.r#ref);
                    let r = self.find_symbol(item.alias_loc, name).r#ref;
                    if self.symbols[r.inner_index as usize].kind == ast::SymbolUnbound {
                        // Silently strip exports of non-local symbols in TypeScript, since
                        // those likely correspond to type-only exports. But report exports of
                        // non-local symbols as errors in JavaScript.
                        if !self.options.ts.parse {
                            let range = js_lexer::range_of_identifier(self.source, item.name.loc);
                            self.log.add_error(
                                Some(&mut self.tracker),
                                range,
                                format!("{} is not declared in this file", go_std::strconv::quote(name)),
                            );
                        }
                        continue;
                    }
                    item.name.r#ref = r;
                    s.items.swap(end, i);
                    end += 1;
                }
                // Note: do not remove empty export statements since TypeScript uses them as module markers
                s.items.truncate(end);
                S::SExportClause(s)
            }
            S::SExportFrom(mut s) => {
                // "export {foo} from 'path'"
                let name = self.load_name_from_ref(s.namespace_ref);
                s.namespace_ref = self.new_symbol(ast::SymbolOther, name);
                self.scopes[self.current_scope].generated.push(s.namespace_ref);
                self.record_declared_symbol(s.namespace_ref);

                // This is a re-export and the symbols created here are used to reference
                // names in another file. This means the symbols are really aliases.
                for item in &mut s.items {
                    let name = self.load_name_from_ref(item.name.r#ref);
                    let r = self.new_symbol(ast::SymbolOther, name);
                    self.scopes[self.current_scope].generated.push(r);
                    self.record_declared_symbol(r);
                    item.name.r#ref = r;
                }
                S::SExportFrom(s)
            }
            S::SExportStar(mut s) => {
                // "export * from 'path'"
                // "export * as ns from 'path'"
                let name = self.load_name_from_ref(s.namespace_ref);
                s.namespace_ref = self.new_symbol(ast::SymbolOther, name);
                self.scopes[self.current_scope].generated.push(s.namespace_ref);
                self.record_declared_symbol(s.namespace_ref);

                // "export * as ns from 'path'"
                if let Some(alias) = &s.alias {
                    // "import * as ns from 'path'"
                    // "export {ns}"
                    if self.options.unsupported_js_features.has(compat::EXPORT_STAR_AS) {
                        self.record_usage(s.namespace_ref);
                        stmts.push(
                            alloc,
                            Stmt {
                                loc,
                                data: S::SImport(alloc.new_box(SImport {
                                    namespace_ref: s.namespace_ref,
                                    star_name_loc: Some(alias.loc),
                                    import_record_index: s.import_record_index,
                                    ..Default::default()
                                })),
                            },
                        );
                        stmts.push(
                            alloc,
                            Stmt {
                                loc,
                                data: S::SExportClause(alloc.new_box(SExportClause {
                                    items: alloc.vec_from_iter([ClauseItem {
                                        alias: alias.original_name,
                                        original_name: alias.original_name,
                                        alias_loc: alias.loc,
                                        name: ast::LocRef { loc: alias.loc, r#ref: s.namespace_ref },
                                    }]),
                                    is_single_line: true,
                                })),
                            },
                        );
                        return stmts;
                    }
                }
                S::SExportStar(s)
            }
            S::SExportDefault(s) => return self.visit_export_default(stmts, loc, s),
            S::SExportEquals(mut s) => {
                // "module.exports = value"
                stmts.push(
                    alloc,
                    assign_stmt(
                        alloc,
                        Expr {
                            loc,
                            data: E::EDot(alloc.new_box(EDot {
                                target: identifier(alloc, loc, self.module_ref),
                                name: "exports",
                                name_loc: loc,
                                ..Default::default()
                            })),
                        },
                        self.visit_expr(s.value.take()),
                    ),
                );
                self.record_usage(self.module_ref);
                return stmts;
            }
            S::SBreak(mut s) => {
                if let Some(label) = &mut s.label {
                    let name = self.load_name_from_ref(label.r#ref);
                    label.r#ref = self.find_label_symbol(label.loc, name).0;
                } else if !self.fn_or_arrow_data_visit.is_inside_loop && !self.fn_or_arrow_data_visit.is_inside_switch {
                    let r = js_lexer::range_of_identifier(self.source, loc);
                    self.log.add_error(Some(&mut self.tracker), r, "Cannot use \"break\" here:");
                }
                S::SBreak(s)
            }
            S::SContinue(mut s) => {
                if let Some(label) = &mut s.label {
                    let name = self.load_name_from_ref(label.r#ref);
                    let (r, is_loop, ok) = self.find_label_symbol(label.loc, name);
                    label.r#ref = r;
                    if ok && !is_loop {
                        let r = js_lexer::range_of_identifier(self.source, label.loc);
                        self.log.add_error(
                            Some(&mut self.tracker),
                            r,
                            format!("Cannot continue to label \"{}\"", String::from_utf8_lossy(name)),
                        );
                    }
                } else if !self.fn_or_arrow_data_visit.is_inside_loop {
                    let r = js_lexer::range_of_identifier(self.source, loc);
                    self.log.add_error(Some(&mut self.tracker), r, "Cannot use \"continue\" here:");
                }
                S::SContinue(s)
            }
            S::SLabel(_) => return self.visit_control_stmt(stmts, stmt),
            S::SLocal(s) => return self.visit_local(stmts, loc, s, was_after_after_const_local_prefix),
            S::SExpr(mut s) => {
                let should_trim_unsightly_primitives =
                    !self.options.minify_syntax && !is_unsightly_primitive(&s.value.data);
                s.value = self.visit_expr_in_out(s.value.take(), ExprIn { is_stmt_expr: true, ..Default::default() }).0;

                // Expressions that have been simplified down to a single primitive don't
                // have any effect, and are automatically removed during minification.
                // However, some people are really bothered by seeing them. Remove them
                // so we don't bother these people.
                if should_trim_unsightly_primitives && is_unsightly_primitive(&s.value.data) {
                    return stmts;
                }
                S::SExpr(s)
            }
            S::SThrow(mut s) => {
                s.value = self.visit_expr(s.value.take());
                S::SThrow(s)
            }
            S::SReturn(mut s) => {
                // Forbid top-level return inside modules with ECMAScript syntax
                if self.fn_or_arrow_data_visit.is_outside_fn_or_arrow {
                    if self.is_file_considered_esm {
                        let (_, notes) = self.why_es_module();
                        self.log.add_error_with_notes(
                            Some(&mut self.tracker),
                            js_lexer::range_of_identifier(self.source, loc),
                            "Top-level return cannot be used inside an ECMAScript module",
                            notes,
                        );
                    } else {
                        self.has_top_level_return = true;
                    }
                }
                if let Some(value) = s.value_or_nil.take() {
                    let suspicious = take(&mut self.suspicious_logical_operator_inside_arrow);
                    let value = if suspicious {
                        self.visit_expr_in_out(
                            value,
                            ExprIn { suspicious_logical_operator_inside_arrow: true, ..Default::default() },
                        )
                        .0
                    } else {
                        self.visit_expr(value)
                    };
                    // Returning undefined is implicit except when inside an async generator
                    // function, where "return undefined" behaves like "return await undefined"
                    // but just "return" has no "await".
                    if !self.options.minify_syntax
                        || !matches!(value.data, E::EUndefined(_))
                        || (self.fn_or_arrow_data_visit.is_async && self.fn_or_arrow_data_visit.is_generator)
                    {
                        s.value_or_nil = Some(value);
                    }
                }
                S::SReturn(s)
            }
            S::SBlock(s) => return self.visit_block(stmts, loc, s),
            S::SWith(_) | S::SWhile(_) | S::SDoWhile(_) | S::SIf(_) | S::SFor(_) | S::SForIn(_) | S::SForOf(_) => {
                return self.visit_control_stmt(stmts, stmt);
            }
            S::STry(s) => return self.visit_try(stmts, loc, s),
            S::SSwitch(s) => return self.visit_switch(stmts, loc, s),
            S::SFunction(s) => return self.visit_function_stmt(stmts, loc, s),
            S::SClass(s) => return self.visit_class_stmt(stmts, loc, s),
            S::SEnum(s) => {
                // Do not end the const local prefix after TypeScript enums. We process
                // them first within their scope so that they are inlined into all code in
                // that scope. We don't want that to cause the const local prefix to end.
                self.scopes[self.current_scope].is_after_const_local_prefix = was_after_after_const_local_prefix;
                return self.visit_enum(stmts, loc, s);
            }
            S::SNamespace(s) => return self.visit_namespace(stmts, loc, s),
            S::SLazyExport(_) => panic!("Internal error"),
        };
        stmts.push(alloc, Stmt { loc, data });
        stmts
    }
}

impl<'a> Parser<'a> {
    fn visit_export_default(
        &mut self,
        mut stmts: Stmts<'a>,
        loc: Loc,
        mut s: arena::Box<'a, SExportDefault<'a>>,
    ) -> Stmts<'a> {
        let alloc = self.alloc;
        let default_name = s.default_name;
        self.record_declared_symbol(default_name.r#ref);
        let value_loc = s.value.loc;
        match &mut s.value.data {
            S::SExpr(s2) => {
                // Propagate the name to keep from the export into the value
                s2.value = self
                    .visit_expr_in_out(s2.value.take(), ExprIn { name_to_keep: b"default", ..Default::default() })
                    .0;

                // Discard type-only export default statements
                if self.options.ts.parse {
                    if let E::EIdentifier(id) = &s2.value.data {
                        let symbol = &self.symbols[id.r#ref.inner_index as usize];
                        if symbol.kind == ast::SymbolUnbound
                            && self.local_type_names.get(symbol.original_name) == Some(&true)
                        {
                            return stmts;
                        }
                    }
                }

                // If there are lowered "using" declarations, change this into a "var"
                if self.scopes[self.current_scope].parent.is_none() && self.will_wrap_module_in_try_catch_for_using {
                    stmts.push(
                        alloc,
                        Stmt {
                            loc,
                            data: S::SLocal(alloc.new_box(SLocal {
                                decls: alloc.vec_from_iter([Decl {
                                    binding: Binding {
                                        loc: default_name.loc,
                                        data: B::BIdentifier(BIdentifier { r#ref: default_name.r#ref }),
                                    },
                                    value_or_nil: Some(s2.value.take()),
                                }]),
                                ..Default::default()
                            })),
                        },
                    );
                    stmts.push(
                        alloc,
                        Stmt {
                            loc,
                            data: S::SExportClause(alloc.new_box(SExportClause {
                                items: alloc.vec_from_iter([ClauseItem {
                                    alias: "default",
                                    alias_loc: default_name.loc,
                                    name: default_name,
                                    ..Default::default()
                                }]),
                                ..Default::default()
                            })),
                        },
                    );
                } else {
                    stmts.push(alloc, Stmt { loc, data: S::SExportDefault(s) });
                }
            }
            S::SFunction(s2) => {
                // If we need to preserve the name but there is no name, generate a name
                let mut name: &[u8] = b"";
                if self.options.keep_names {
                    if let Some(id) = s2.r#fn.name {
                        name = self.symbols[id.r#ref.inner_index as usize].original_name;
                    } else {
                        s2.r#fn.name = Some(default_name);
                        name = b"default";
                    }
                }
                let open_paren_loc = s2.r#fn.open_paren_loc;
                self.visit_fn(&mut s2.r#fn, open_paren_loc, VisitFnOpts::default());
                let fn_name = s2.r#fn.name;
                stmts.push(alloc, Stmt { loc, data: S::SExportDefault(s) });

                // Optionally preserve the name
                if self.options.keep_names {
                    let id = fn_name.unwrap();
                    self.symbols[id.r#ref.inner_index as usize].flags |= ast::DID_KEEP_NAME;
                    let f = identifier(alloc, id.loc, id.r#ref);
                    stmts.push(alloc, self.keep_class_or_fn_symbol_name(id.loc, f, name));
                }
            }
            S::SClass(s2) => {
                let result = self.visit_class(value_loc, &mut s2.class, default_name.r#ref, b"default");
                self.append_lowered_class(&mut stmts, Stmt { loc, data: S::SExportDefault(s) }, result);
            }
            _ => panic!("Internal error"),
        }

        // Use a more friendly name than "default" now that "--keep-names" has
        // been applied and has made sure to enforce the name "default"
        let symbol = &mut self.symbols[default_name.r#ref.inner_index as usize];
        if symbol.original_name == b"default" {
            symbol.original_name = alloc.slice(format!("{}_default", self.source.identifier_name).as_bytes());
        }
        stmts
    }

    fn begin_label(&mut self, loc: Loc, s: &mut SLabel<'a>) -> bool {
        // Forbid functions inside labels in strict mode
        if self.is_strict_mode() && matches!(s.stmt.data, S::SFunction(_)) {
            self.mark_strict_mode_feature(
                StrictModeFeature::LabelFunctionStmt,
                js_lexer::range_of_identifier(self.source, s.stmt.loc),
                b"",
            );
        }

        self.push_scope_for_visit_pass(ScopeLabel, loc);
        let name = self.load_name_from_ref(s.name.r#ref);
        if std::str::from_utf8(name).is_ok_and(js_lexer::strict_mode_reserved_words) {
            self.mark_strict_mode_feature(
                StrictModeFeature::ReservedWord,
                js_lexer::range_of_identifier(self.source, s.name.loc),
                name,
            );
        }
        let r = self.new_symbol(ast::SymbolLabel, name);
        s.name.r#ref = r;

        // Duplicate labels are an error
        let mut parent = self.scopes[self.current_scope].parent;
        while let Some(id) = parent {
            let scope = &self.scopes[id];
            if scope.label.r#ref != ast::INVALID_REF
                && name == self.symbols[scope.label.r#ref.inner_index as usize].original_name
            {
                let quoted = go_std::strconv::quote(name);
                let note = self.tracker.msg_data(
                    js_lexer::range_of_identifier(self.source, scope.label.loc),
                    format!("The original label {quoted} is here:"),
                );
                self.log.add_error_with_notes(
                    Some(&mut self.tracker),
                    js_lexer::range_of_identifier(self.source, s.name.loc),
                    format!("Duplicate label {quoted}"),
                    vec![note],
                );
                break;
            }
            if scope.kind == ScopeFunctionBody {
                // Labels are only visible within the function they are defined in.
                break;
            }
            parent = scope.parent;
        }

        self.scopes[self.current_scope].label = s.name;
        if matches!(s.stmt.data, S::SFor(_) | S::SForIn(_) | S::SForOf(_) | S::SWhile(_) | S::SDoWhile(_)) {
            self.scopes[self.current_scope].label_stmt_is_loop = true;
        }

        // If we're dropping this statement, consider control flow to be dead
        let should_drop_label = std::str::from_utf8(name).is_ok_and(|name| self.drop_labels_map.contains(name));
        if should_drop_label {
            self.is_control_flow_dead = true;
        }
        should_drop_label
    }

    fn finish_label(
        &mut self,
        mut stmts: Stmts<'a>,
        loc: Loc,
        mut s: arena::Box<'a, SLabel<'a>>,
        should_drop_label: bool,
    ) -> Stmts<'a> {
        let alloc = self.alloc;
        let r = s.name.r#ref;
        self.pop_scope();

        // Drop this entire statement if requested
        if should_drop_label {
            return stmts;
        }
        if self.options.minify_syntax {
            // Optimize "x: break x" which some people apparently write by hand
            if matches!(&s.stmt.data, S::SBreak(child) if child.label.is_some_and(|label| label.r#ref == s.name.r#ref))
            {
                return stmts;
            }

            // Remove the label if it's not necessary
            if self.symbols[r.inner_index as usize].use_count_estimate == 0 {
                return append_if_or_label_body_preserving_scope(alloc, stmts, s.into_inner().stmt);
            }
        }

        // Handle "for await" that has been lowered by moving this label inside the "try"
        let label = &mut *s;
        if let S::STry(t) = &mut label.stmt.data {
            if t.block.stmts.len() == 1 && matches!(&t.block.stmts[0].data, S::SFor(f) if f.is_lowered_for_await) {
                let body = take(&mut t.block.stmts[0]);
                t.block.stmts[0] = Stmt {
                    loc,
                    data: S::SLabel(alloc.new_box(SLabel {
                        stmt: body,
                        name: label.name,
                        is_single_line_stmt: label.is_single_line_stmt,
                    })),
                };
                stmts.push(alloc, s.into_inner().stmt);
                return stmts;
            }
        }
        stmts.push(alloc, Stmt { loc, data: S::SLabel(s) });
        stmts
    }

    fn visit_local(
        &mut self,
        mut stmts: Stmts<'a>,
        loc: Loc,
        mut s: arena::Box<'a, SLocal<'a>>,
        was_after_after_const_local_prefix: bool,
    ) -> Stmts<'a> {
        let alloc = self.alloc;
        // Silently remove unsupported top-level "await" in dead code branches
        if s.kind == LocalAwaitUsing && self.fn_or_arrow_data_visit.is_outside_fn_or_arrow {
            if self.is_control_flow_dead
                && (self.options.unsupported_js_features.has(compat::TOP_LEVEL_AWAIT)
                    || !self.options.output_format.keep_esm_import_export_syntax())
            {
                s.kind = LocalUsing;
            } else {
                self.live_top_level_await_keyword = Range { loc, len: 5 };
                self.mark_syntax_feature(compat::TOP_LEVEL_AWAIT, Range { loc, len: 5 });
            }
        }

        // Local statements do not end the const local prefix
        self.scopes[self.current_scope].is_after_const_local_prefix = was_after_after_const_local_prefix;

        let kind = s.kind;
        for d in &mut s.decls {
            self.visit_binding(&mut d.binding, BindingOpts::default());
            // Visit the initializer
            if let Some(value) = d.value_or_nil.take() {
                // Fold numeric constants in the initializer
                let old_should_fold_type_script_constant_expressions =
                    self.should_fold_type_script_constant_expressions;
                self.should_fold_type_script_constant_expressions =
                    self.options.minify_syntax && !self.scopes[self.current_scope].is_after_const_local_prefix;
                // Propagate the name to keep from the binding into the initializer
                let name_to_keep = match &d.binding.data {
                    B::BIdentifier(id) => self.symbols[id.r#ref.inner_index as usize].original_name,
                    _ => b"",
                };
                d.value_or_nil = Some(self.visit_expr_in_out(value, ExprIn { name_to_keep, ..Default::default() }).0);
                self.should_fold_type_script_constant_expressions = old_should_fold_type_script_constant_expressions;

                // Initializing to undefined is implicit, but be careful to not
                // accidentally cause a syntax error or behavior change by removing
                // the value
                //
                // Good:
                //   "let a = undefined;" => "let a;"
                //
                // Bad (a syntax error):
                //   "let {} = undefined;" => "let {};"
                //
                // Bad (a behavior change):
                //   "a = 123; var a = undefined;" => "a = 123; var a;"
                //
                if self.options.minify_syntax
                    && kind == LocalLet
                    && matches!(d.binding.data, B::BIdentifier(_))
                    && matches!(d.value_or_nil, Some(Expr { data: E::EUndefined(_), .. }))
                {
                    d.value_or_nil = None;
                }

                // Yarn's PnP data may be stored in a variable: https://github.com/yarnpkg/berry/pull/4320
                if self.options.decode_hydrate_runtime_state_yarn_pnp {
                    if let (Some(Expr { data: E::EString(string), loc }), B::BIdentifier(id)) =
                        (&d.value_or_nil, &d.binding.data)
                    {
                        self.string_locals_for_yarn_pnp
                            .insert(id.r#ref, StringLocalForYarnPnP { value: string.value, loc: *loc });
                    }
                }
            }

            // Attempt to continue the const local prefix
            if self.options.minify_syntax && !self.scopes[self.current_scope].is_after_const_local_prefix {
                if let B::BIdentifier(id) = &d.binding.data {
                    if let Some(expr) = &d.value_or_nil {
                        if kind == LocalConst {
                            let value = expr_to_const_value(expr);
                            if value.kind != ConstValueNone {
                                self.const_values.insert(id.r#ref, value);
                                continue;
                            }
                        }
                        if !is_safe_for_const_local_prefix(expr) {
                            self.scopes[self.current_scope].is_after_const_local_prefix = true;
                        }
                    }
                } else {
                    // A non-identifier binding ends the const local prefix
                    self.scopes[self.current_scope].is_after_const_local_prefix = true;
                }
            }
        }

        // Handle being exported inside a namespace
        if let (true, Some(arg)) = (s.is_export, self.enclosing_namespace_arg_ref) {
            for decl in s.into_inner().decls {
                if let Some(value) = decl.value_or_nil {
                    let mut wrap_identifier = |loc: Loc, r: Ref| {
                        self.record_usage(arg);
                        let name = std::str::from_utf8(self.symbols[r.inner_index as usize].original_name).unwrap();
                        Expr { loc, data: self.dot_or_mangled_prop_visit(identifier(alloc, loc, arg), name, loc) }
                    };
                    let target = convert_binding_to_expr(alloc, decl.binding, &mut Some(&mut wrap_identifier));
                    let value = match self.lower_assign(target, value, ObjRestMode::ReturnValueIsUnused) {
                        Ok(result) => result,
                        Err((target, value)) => assign(alloc, target, value),
                    };
                    stmts.push(
                        alloc,
                        Stmt { loc, data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })) },
                    );
                }
            }
            return stmts;
        }

        s.decls = self.lower_object_rest_in_decls(take(&mut s.decls));

        // Optimization: Avoid unnecessary "using" machinery by changing ones
        // initialized to "null" or "undefined" into a normal variable. Note that
        // "await using" still needs the "await", so we can't do it for those.
        if self.options.minify_syntax && s.kind == LocalUsing {
            s.kind = LocalConst;
            for decl in &s.decls {
                if !matches!(
                    known_primitive_type(&decl.value_or_nil.as_ref().unwrap().data),
                    PrimitiveNull | PrimitiveUndefined
                ) {
                    s.kind = LocalUsing;
                    break;
                }
            }
        }
        s.kind = self.select_local_kind(s.kind);

        // Potentially relocate "var" declarations to the top level
        if s.kind == LocalVar {
            if let Some(assign) = self.maybe_relocate_vars_to_top_level(&mut s.decls, RelocateVarsMode::Normal) {
                if let Some(assign) = assign {
                    stmts.push(alloc, assign);
                }
                return stmts;
            }
        }
        stmts.push(alloc, Stmt { loc, data: S::SLocal(s) });
        stmts
    }
}

impl<'a> Parser<'a> {
    fn visit_block(&mut self, mut stmts: Stmts<'a>, mut loc: Loc, mut s: arena::Box<'a, SBlock<'a>>) -> Stmts<'a> {
        // Note: Walk single-child blocks with an explicit stack. A nested block
        // cannot itself introduce temp declarations into its parent, and it
        // can't be a hoisted function, a TS enum, or an "export =" statement.
        let mut parents = Vec::new();
        loop {
            self.push_scope_for_visit_pass(ScopeBlock, loc);

            // Pass the "is loop body" status on to the direct children of a block used
            // as a loop body. This is used to enable optimizations specific to the
            // topmost scope in a loop body block.
            // Note: visit_single_stmt already handled direct loop-body blocks,
            // passing StmtsKind::LoopBody explicitly. All other blocks use Normal.
            let kind = StmtsKind::Normal;
            if !matches!(&s.stmts[..], [Stmt { data: S::SBlock(_), .. }]) {
                s.stmts = self.visit_stmts(take(&mut s.stmts), kind);
                break;
            }
            self.scopes[self.current_scope].is_after_const_local_prefix = true;
            let child = s.stmts.pop().unwrap();
            parents.push((loc, s, kind));
            loc = child.loc;
            let S::SBlock(inner) = child.data else { unreachable!() };
            s = inner;
        }
        loop {
            self.pop_scope();
            let stmt = if self.options.minify_syntax
                && s.stmts.len() == 1
                && !js_parser_helpers::stmt_cares_about_scope(&s.stmts[0])
            {
                // Unwrap blocks containing a single statement
                s.stmts.pop().unwrap()
            } else if self.options.minify_syntax && s.stmts.is_empty() {
                // Trim empty blocks
                Stmt { loc, data: S::SEmpty(SEmpty) }
            } else {
                Stmt { loc, data: S::SBlock(s) }
            };
            let Some((parent_loc, mut parent, kind)) = parents.pop() else {
                stmts.push(self.alloc, stmt);
                return stmts;
            };
            parent.stmts.push(self.alloc, stmt);
            parent.stmts = self.finish_visit_stmts(take(&mut parent.stmts), kind);
            loc = parent_loc;
            s = parent;
        }
    }

    fn simplify_loop_test(&self, test: Expr<'a>) -> Option<Expr<'a>> {
        let test =
            make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r)).simplify_boolean_expr(self.alloc, test);
        // A true value is implied
        if matches!(to_boolean_with_side_effects(&test.data), Some((true, NoSideEffects))) {
            None
        } else {
            Some(test)
        }
    }

    fn begin_for(&mut self, loc: Loc, s: &mut SFor<'a>) {
        self.push_scope_for_visit_pass(ScopeBlock, loc);
        if let Some(init) = s.init_or_nil.take() {
            s.init_or_nil = Some(self.visit_for_loop_init(init, false));
        }
        if let Some(test) = s.test_or_nil.take() {
            let test = self.visit_expr(test);
            s.test_or_nil = if self.options.minify_syntax { self.simplify_loop_test(test) } else { Some(test) };
        }
        if let Some(update) = s.update_or_nil.take() {
            s.update_or_nil = Some(self.visit_expr(update));
        }
    }

    fn finish_for(&mut self, mut stmts: Stmts<'a>, loc: Loc, mut s: arena::Box<'a, SFor<'a>>) -> Stmts<'a> {
        // Potentially relocate "var" declarations to the top level. Note that this
        // must be done inside the scope of the for loop or they won't be relocated.
        if let Some(Stmt { data: S::SLocal(init), .. }) = &mut s.init_or_nil {
            if init.kind == LocalVar {
                if let Some(assign) = self.maybe_relocate_vars_to_top_level(&mut init.decls, RelocateVarsMode::Normal) {
                    s.init_or_nil = assign;
                }
            }
        }
        self.pop_scope();
        if self.options.minify_syntax {
            mangle_for(self.alloc, &mut s);
        }
        stmts.push(self.alloc, Stmt { loc, data: S::SFor(s) });
        stmts
    }

    fn begin_for_in(&mut self, loc: Loc, s: &mut SForIn<'a>) {
        self.push_scope_for_visit_pass(ScopeBlock, loc);
        s.init = self.visit_for_loop_init(take(&mut s.init), true);
        s.value = self.visit_expr(s.value.take());
    }

    fn finish_for_in(&mut self, mut stmts: Stmts<'a>, loc: Loc, mut s: arena::Box<'a, SForIn<'a>>) -> Stmts<'a> {
        let alloc = self.alloc;

        // Check for a variable initializer
        if let S::SLocal(local) = &mut s.init.data {
            if local.kind == LocalVar && local.decls.len() == 1 {
                let decl = &mut local.decls[0];
                if let B::BIdentifier(id) = &decl.binding.data {
                    if let Some(value) = decl.value_or_nil.take() {
                        self.mark_strict_mode_feature(
                            StrictModeFeature::ForInVarInit,
                            self.source.range_of_operator_before(value.loc, "="),
                            b"",
                        );
                        // Lower for-in variable initializers in case the output is used in strict mode
                        stmts.push(
                            alloc,
                            Stmt {
                                loc,
                                data: S::SExpr(alloc.new_box(SExpr {
                                    value: assign(alloc, identifier(alloc, decl.binding.loc, id.r#ref), value),
                                    ..Default::default()
                                })),
                            },
                        );
                    }
                }
            }
        }

        self.relocate_for_in_or_of_init(&mut s.init);
        self.pop_scope();
        let loop_stmt = &mut *s;
        self.lower_object_rest_in_for_loop_init(&mut loop_stmt.init, &mut loop_stmt.body);
        stmts.push(alloc, Stmt { loc, data: S::SForIn(s) });
        stmts
    }

    fn relocate_for_in_or_of_init(&mut self, stmt: &mut Stmt<'a>) {
        // Potentially relocate "var" declarations to the top level. Note that this
        // must be done inside the scope of the for loop or they won't be relocated.
        if let S::SLocal(init) = &mut stmt.data {
            if init.kind == LocalVar {
                if let Some(replacement) =
                    self.maybe_relocate_vars_to_top_level(&mut init.decls, RelocateVarsMode::ForInOrForOf)
                {
                    *stmt = replacement.expect("Internal error");
                }
            }
        }
    }

    fn begin_for_of(&mut self, loc: Loc, s: &mut SForOf<'a>) {
        // Silently remove unsupported top-level "await" in dead code branches
        if s.r#await.len > 0 && self.fn_or_arrow_data_visit.is_outside_fn_or_arrow {
            if self.is_control_flow_dead
                && (self.options.unsupported_js_features.has(compat::TOP_LEVEL_AWAIT)
                    || !self.options.output_format.keep_esm_import_export_syntax())
            {
                s.r#await = Range::default();
            } else {
                self.live_top_level_await_keyword = s.r#await;
                self.mark_syntax_feature(compat::TOP_LEVEL_AWAIT, s.r#await);
            }
        }
        self.push_scope_for_visit_pass(ScopeBlock, loc);
        s.init = self.visit_for_loop_init(take(&mut s.init), true);
        s.value = self.visit_expr(s.value.take());
    }

    fn finish_for_of(&mut self, mut stmts: Stmts<'a>, loc: Loc, mut s: arena::Box<'a, SForOf<'a>>) -> Stmts<'a> {
        self.relocate_for_in_or_of_init(&mut s.init);

        // Handle "for (using x of y)" and "for (await using x of y)"
        let loop_stmt = &mut *s;
        if let S::SLocal(local) = &mut loop_stmt.init.data {
            let init_loc = loop_stmt.init.loc;
            if local.kind == LocalUsing && self.options.unsupported_js_features.has(compat::USING) {
                self.lower_using_declaration_in_for_of(init_loc, local, &mut loop_stmt.body);
            } else if local.kind == LocalAwaitUsing {
                if self.fn_or_arrow_data_visit.is_outside_fn_or_arrow {
                    if self.is_control_flow_dead
                        && (self.options.unsupported_js_features.has(compat::TOP_LEVEL_AWAIT)
                            || !self.options.output_format.keep_esm_import_export_syntax())
                    {
                        // Silently remove unsupported top-level "await" in dead code branches
                        local.kind = LocalUsing;
                    } else {
                        self.live_top_level_await_keyword = Range { loc: init_loc, len: 5 };
                        self.mark_syntax_feature(compat::TOP_LEVEL_AWAIT, self.live_top_level_await_keyword);
                    }
                    if self.options.unsupported_js_features.has(compat::USING) {
                        self.lower_using_declaration_in_for_of(init_loc, local, &mut loop_stmt.body);
                    }
                } else if self.options.unsupported_js_features.has(compat::USING)
                    || self.options.unsupported_js_features.has(compat::ASYNC_AWAIT)
                    || (self.options.unsupported_js_features.has(compat::ASYNC_GENERATOR)
                        && self.fn_or_arrow_data_visit.is_generator)
                {
                    self.lower_using_declaration_in_for_of(init_loc, local, &mut loop_stmt.body);
                }
            }
        }

        self.pop_scope();
        self.lower_object_rest_in_for_loop_init(&mut loop_stmt.init, &mut loop_stmt.body);

        // Lower "for await" if it's unsupported if it's in a lowered async generator
        if s.r#await.len > 0
            && (self.options.unsupported_js_features.has(compat::FOR_AWAIT)
                || (self.options.unsupported_js_features.has(compat::ASYNC_GENERATOR)
                    && self.fn_or_arrow_data_visit.is_generator))
        {
            return self.lower_for_await_loop(loc, s.into_inner(), stmts);
        }
        stmts.push(self.alloc, Stmt { loc, data: S::SForOf(s) });
        stmts
    }
}

impl<'a> Parser<'a> {
    fn visit_try(&mut self, mut stmts: Stmts<'a>, loc: Loc, mut s: arena::Box<'a, STry<'a>>) -> Stmts<'a> {
        let alloc = self.alloc;
        self.push_scope_for_visit_pass(ScopeBlock, loc);
        if self.fn_or_arrow_data_visit.try_body_count == 0 {
            self.fn_or_arrow_data_visit.try_catch_loc = s.catch.as_ref().map_or(loc, |catch| catch.loc);
        }
        self.fn_or_arrow_data_visit.try_body_count += 1;
        s.block.stmts = self.visit_stmts(take(&mut s.block.stmts), StmtsKind::Normal);
        self.fn_or_arrow_data_visit.try_body_count -= 1;
        self.pop_scope();

        let try_body_is_empty = s.block.stmts.is_empty();
        if let Some(catch) = &mut s.catch {
            let old = self.is_control_flow_dead;

            // If the try body is empty, then the catch body is dead
            if try_body_is_empty {
                self.is_control_flow_dead = true;
            }
            self.push_scope_for_visit_pass(ScopeCatchBinding, catch.loc);
            if let Some(binding) = &mut catch.binding_or_nil {
                self.visit_binding(binding, BindingOpts::default());
            }
            self.push_scope_for_visit_pass(ScopeBlock, catch.block_loc);
            catch.block.stmts = self.visit_stmts(take(&mut catch.block.stmts), StmtsKind::Normal);
            self.pop_scope();
            self.lower_object_rest_in_catch_binding(catch);
            self.pop_scope();
            self.is_control_flow_dead = old;
        }

        if let Some(finally) = &mut s.finally {
            self.push_scope_for_visit_pass(ScopeBlock, finally.loc);
            finally.block.stmts = self.visit_stmts(take(&mut finally.block.stmts), StmtsKind::Normal);
            self.pop_scope();
        }

        if self.options.minify_syntax {
            if try_body_is_empty {
                // Try to drop the whole thing if the try body is empty
                let mut keep_catch = false;

                // Certain "catch" blocks need to be preserved:
                //
                //   try {} catch { let foo } // Can be removed
                //   try {} catch { var foo } // Must be kept
                //
                if let Some(catch) = &mut s.catch {
                    for stmt2 in &mut catch.block.stmts {
                        if should_keep_stmt_in_dead_control_flow(alloc, stmt2) {
                            keep_catch = true;
                            break;
                        }
                    }
                }

                // Make sure to preserve the "finally" block if present
                if !keep_catch {
                    if let Some(finally) = s.finally.take() {
                        let finally = finally.into_inner();
                        if !stmts_care_about_scope(&finally.block.stmts) {
                            stmts.extend(alloc, finally.block.stmts);
                        } else {
                            stmts.push(alloc, Stmt { loc: finally.loc, data: S::SBlock(alloc.new_box(finally.block)) });
                        }
                    }
                    return stmts;
                }
            } else if s.finally.as_ref().is_some_and(|f| f.block.stmts.is_empty()) {
                if s.catch.is_some() {
                    // Just remove the "finally" block if there's a "catch"
                    s.finally = None;
                } else {
                    // Otherwise, try to unwrap the whole "try" statement
                    let loc = s.finally.as_ref().unwrap().loc;
                    if !stmts_care_about_scope(&s.block.stmts) {
                        stmts.extend(alloc, s.into_inner().block.stmts);
                    } else {
                        stmts.push(alloc, Stmt { loc, data: S::SBlock(alloc.new_box(s.into_inner().block)) });
                    }
                    return stmts;
                }
            }
        }
        stmts.push(alloc, Stmt { loc, data: S::STry(s) });
        stmts
    }

    fn visit_switch(&mut self, mut stmts: Stmts<'a>, loc: Loc, mut s: arena::Box<'a, SSwitch<'a>>) -> Stmts<'a> {
        s.test = self.visit_expr(s.test.take());
        self.push_scope_for_visit_pass(ScopeBlock, s.body_loc);
        let old_is_inside_switch = self.fn_or_arrow_data_visit.is_inside_switch;
        self.fn_or_arrow_data_visit.is_inside_switch = true;

        // Disable const inlining in switch cases. They all share the same scope
        // and can be evaluated in an unusual order. For example:
        //
        //   // This should not become "return 0"
        //   switch (1) {
        //     case 0:
        //       const x = 0
        //     case 1:
        //       return x
        //   }
        //
        //   // This should not become "return 0"
        //   switch (0) {
        //     case 0:
        //       return x
        //     case 1:
        //       const x = 0
        //   }
        //
        self.scopes[self.current_scope].is_after_const_local_prefix = true;

        // Visit case values first
        let switch = &mut *s;
        for c in &mut switch.cases {
            if let Some(value) = &mut c.value_or_nil {
                *value = self.visit_expr(value.take());
                self.warn_about_equality_check("case", value, value.loc);
                self.warn_about_typeof_and_string(&switch.test, value, TypeofStringOrder::OnlyCheckOriginalOrder);
            }
        }

        // Check for duplicate case values
        self.duplicate_case_checker.reset();
        for (i, c) in s.cases.iter().enumerate() {
            if c.value_or_nil.is_some() {
                self.check_duplicate_case(&s.cases, i);
            }
        }

        // Then analyze the cases to determine which ones are live and/or dead
        let cases = analyze_switch_cases_for_liveness(&s);

        // Then visit case bodies, and potentially filter out dead cases
        let mut end = 0;
        for (i, case) in cases.iter().enumerate() {
            let is_always_dead = case.status == LivenessStatus::AlwaysDead;
            let c = &mut s.cases[i];

            // Potentially treat the case body as dead code
            let old = self.is_control_flow_dead;
            if is_always_dead {
                self.is_control_flow_dead = true;
            }
            c.body = self.visit_stmts(take(&mut c.body), StmtsKind::Normal);
            self.is_control_flow_dead = old;

            // Filter out this case when minifying if it's known to be dead. Visiting
            // the body above should already have removed any statements that can be
            // removed safely, so if the body isn't empty then that means it contains
            // some statements that can't be removed safely (e.g. a hoisted "var").
            // So don't remove this case if the body isn't empty.
            if self.options.minify_syntax && is_always_dead && c.body.is_empty() {
                continue;
            }

            // Make sure the assignment to the body above is preserved
            s.cases.swap(end, i);
            end += 1;
        }
        s.cases.truncate(end);
        self.fn_or_arrow_data_visit.is_inside_switch = old_is_inside_switch;
        self.pop_scope();

        // Unwrap switch statements in dead code
        if self.options.minify_syntax && self.is_control_flow_dead {
            for c in s.into_inner().cases {
                stmts.extend(self.alloc, c.body);
            }
            return stmts;
        }
        if self.options.minify_syntax {
            return self.minify_switch_stmt(loc, s, stmts);
        }
        stmts.push(self.alloc, Stmt { loc, data: S::SSwitch(s) });
        stmts
    }

    fn visit_function_stmt(
        &mut self,
        mut stmts: Stmts<'a>,
        loc: Loc,
        mut s: arena::Box<'a, SFunction<'a>>,
    ) -> Stmts<'a> {
        let alloc = self.alloc;
        let open_paren_loc = s.r#fn.open_paren_loc;
        self.visit_fn(&mut s.r#fn, open_paren_loc, VisitFnOpts::default());

        // Strip this function declaration if it was overwritten
        let name = s.r#fn.name.expect("Internal error");
        let symbol = &mut self.symbols[name.r#ref.inner_index as usize];
        if symbol.flags.has(ast::REMOVE_OVERWRITTEN_FUNCTION_DECLARATION) && !s.is_export {
            return stmts;
        }

        let f = &s.r#fn;
        if self.options.minify_syntax && !f.is_generator && !f.is_async && !f.has_rest_arg {
            if f.body.block.stmts.is_empty() {
                // Mark if this function is an empty function
                if f.args.iter().all(|arg| matches!(arg.binding.data, B::BIdentifier(_))) {
                    symbol.flags |= ast::IS_EMPTY_FUNCTION;
                }
            } else if f.args.len() == 1 && f.body.block.stmts.len() == 1 {
                // Mark if this function is an identity function
                let arg = &f.args[0];
                if arg.default_or_nil.is_none() {
                    if let (B::BIdentifier(id), S::SReturn(ret)) = (&arg.binding.data, &f.body.block.stmts[0].data) {
                        if matches!(&ret.value_or_nil, Some(Expr { data: E::EIdentifier(ret_id), .. }) if id.r#ref == ret_id.r#ref)
                        {
                            symbol.flags |= ast::IS_IDENTITY_FUNCTION;
                        }
                    }
                }
            }
        }

        // Handle exporting this function from a namespace
        if let (true, Some(arg)) = (s.is_export, self.enclosing_namespace_arg_ref) {
            s.is_export = false;
            let name_to_export = symbol.original_name;
            stmts.push(alloc, Stmt { loc, data: S::SFunction(s) });
            stmts.push(alloc, self.assign_namespace_export(loc, arg, name_to_export, name));
        } else {
            stmts.push(alloc, Stmt { loc, data: S::SFunction(s) });
        }

        // Optionally preserve the name
        if self.options.keep_names {
            let symbol = &mut self.symbols[name.r#ref.inner_index as usize];
            symbol.flags |= ast::DID_KEEP_NAME;
            let f = identifier(alloc, name.loc, name.r#ref);
            let original_name = symbol.original_name;
            stmts.push(alloc, self.keep_class_or_fn_symbol_name(name.loc, f, original_name));
        }
        stmts
    }

    fn visit_class_stmt(&mut self, mut stmts: Stmts<'a>, loc: Loc, mut s: arena::Box<'a, SClass<'a>>) -> Stmts<'a> {
        let result = self.visit_class(loc, &mut s.class, ast::INVALID_REF, b"");

        // Remove the export flag inside a namespace
        let export = if let (true, Some(arg)) = (s.is_export, self.enclosing_namespace_arg_ref) {
            let name = s.class.name.unwrap();
            let name_to_export = self.symbols[name.r#ref.inner_index as usize].original_name;
            s.is_export = false;
            Some((arg, name_to_export))
        } else {
            None
        };
        let name = self.append_lowered_class(&mut stmts, Stmt { loc, data: S::SClass(s) }, result);

        // Handle exporting this class from a namespace
        if let Some((arg, name_to_export)) = export {
            stmts.push(self.alloc, self.assign_namespace_export(loc, arg, name_to_export, name.unwrap()));
        }
        stmts
    }

    fn append_lowered_class(
        &mut self,
        stmts: &mut Stmts<'a>,
        stmt: Stmt<'a>,
        result: VisitClassResult,
    ) -> Option<ast::LocRef> {
        // Lower class field syntax for browsers that don't support it
        let can_be_removed_if_unused = result.can_be_removed_if_unused;
        let (mut class_stmts, _, name) = self.lower_class(stmt, Expr::default(), result, b"");

        // Remember if the class was side-effect free before lowering
        if can_be_removed_if_unused {
            for class_stmt in &mut class_stmts {
                if let S::SExpr(s2) = &mut class_stmt.data {
                    s2.is_from_class_or_fn_that_can_be_removed_if_unused = true;
                }
            }
        }
        stmts.append(self.alloc, &mut class_stmts);
        name
    }

    fn assign_namespace_export(&mut self, loc: Loc, arg: Ref, name_to_export: &'a [u8], name: ast::LocRef) -> Stmt<'a> {
        let alloc = self.alloc;
        let data = self.dot_or_mangled_prop_visit(
            identifier(alloc, loc, arg),
            std::str::from_utf8(name_to_export).unwrap(),
            name.loc,
        );
        assign_stmt(alloc, Expr { loc, data }, identifier(alloc, name.loc, name.r#ref))
    }
}

impl<'a> Parser<'a> {
    fn visit_enum(&mut self, stmts: Stmts<'a>, loc: Loc, s: arena::Box<'a, SEnum<'a>>) -> Stmts<'a> {
        let alloc = self.alloc;
        let s = s.into_inner();

        // Track cross-module enum constants during bundling
        let mut ts_top_level_enum_values =
            (self.current_scope == self.module_scope && self.options.mode == config::ModeBundle).then(HashMap::default);

        self.record_declared_symbol(s.name.r#ref);
        self.push_scope_for_visit_pass(ScopeEntry, loc);
        self.record_declared_symbol(s.arg);

        // Scan ahead for any variables inside this namespace. This must be done
        // ahead of time before visiting any statements inside the namespace
        // because we may end up visiting the uses before the declarations.
        // We need to convert the uses into property accesses on the namespace.
        for value in &s.values {
            if value.r#ref != ast::INVALID_REF {
                self.is_exported_inside_namespace.insert(value.r#ref, s.arg);
            }
        }

        // Values without initializers are initialized to one more than the
        // previous value if the previous value is numeric. Otherwise values
        // without initializers are initialized to undefined.
        let mut next_numeric_value = 0.0;
        let mut has_numeric_value = true;
        let mut value_exprs = alloc.vec_with_capacity(s.values.len());
        let mut all_values_are_pure = true;

        // Update the exported members of this enum as we constant fold each one
        let exported_members = self.scopes[self.current_scope].ts_namespace.as_ref().unwrap().exported_members;

        // We normally don't fold numeric constants because they might increase code
        // size, but it's important to fold numeric constants inside enums since
        // that's what the TypeScript compiler does.
        let old_should_fold_type_script_constant_expressions = self.should_fold_type_script_constant_expressions;
        self.should_fold_type_script_constant_expressions = true;

        // Create an assignment for each enum value
        for value in s.values {
            let name = alloc.slice(&helpers::utf16_to_string(value.name));
            let mut has_string_value = false;
            let update_member =
                |scopes: &mut ScopeTree<'a>, refs: &mut HashMap<Ref, TSNamespaceMemberData<'a>>, data| {
                    // Note: The parse pass already registered every enum member in this shared map.
                    let member = scopes[exported_members].get_mut(name).expect("Internal error");
                    member.data = data;
                    refs.insert(value.r#ref, data);
                };
            let expr = if let Some(init) = value.value_or_nil {
                let init = self.visit_expr(init);
                has_numeric_value = false;

                // "See through" any wrapped comments
                let underlying_value = if let E::EInlinedEnum(inlined) = &init.data { &inlined.value } else { &init };
                match &underlying_value.data {
                    E::ENumber(e) => {
                        if let Some(values) = &mut ts_top_level_enum_values {
                            values.insert(name, TSEnumValue { number: e.value, ..Default::default() });
                        }
                        update_member(
                            &mut self.scopes,
                            &mut self.ref_to_ts_namespace_member_data,
                            TSNamespaceMemberData::TSNamespaceMemberEnumNumber(TSNamespaceMemberEnumNumber {
                                value: e.value,
                            }),
                        );
                        has_numeric_value = true;
                        next_numeric_value = e.value + 1.0;
                    }
                    E::EString(e) => {
                        if let Some(values) = &mut ts_top_level_enum_values {
                            values.insert(name, TSEnumValue { string: Some(e.value), ..Default::default() });
                        }
                        update_member(
                            &mut self.scopes,
                            &mut self.ref_to_ts_namespace_member_data,
                            TSNamespaceMemberData::TSNamespaceMemberEnumString(TSNamespaceMemberEnumString {
                                value: e.value,
                            }),
                        );
                        has_string_value = true;
                    }
                    _ => {
                        if known_primitive_type(&underlying_value.data) == PrimitiveString {
                            has_string_value = true;
                        }
                        if !make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                            .expr_can_be_removed_if_unused(underlying_value)
                        {
                            all_values_are_pure = false;
                        }
                    }
                }
                init
            } else if has_numeric_value {
                if let Some(values) = &mut ts_top_level_enum_values {
                    values.insert(name, TSEnumValue { number: next_numeric_value, ..Default::default() });
                }
                update_member(
                    &mut self.scopes,
                    &mut self.ref_to_ts_namespace_member_data,
                    TSNamespaceMemberData::TSNamespaceMemberEnumNumber(TSNamespaceMemberEnumNumber {
                        value: next_numeric_value,
                    }),
                );
                let init = Expr { loc: value.loc, data: E::ENumber(ENumber { value: next_numeric_value }) };
                next_numeric_value += 1.0;
                init
            } else {
                Expr { loc: value.loc, data: E::EUndefined(EUndefined) }
            };

            let string_name = || Expr {
                loc: value.loc,
                data: E::EString(alloc.new_box(EString { value: value.name, ..Default::default() })),
            };
            let arg = || identifier(alloc, value.loc, s.arg);
            let data = if self.options.minify_syntax && is_identifier(name) {
                // "Enum.Name = value"
                E::EDot(alloc.new_box(EDot {
                    target: arg(),
                    name: std::str::from_utf8(name).unwrap(),
                    name_loc: value.loc,
                    ..Default::default()
                }))
            } else {
                // "Enum['Name'] = value"
                E::EIndex(alloc.new_box(EIndex { target: arg(), index: string_name(), ..Default::default() }))
            };
            let assign_target = assign(alloc, Expr { loc: value.loc, data }, expr);
            self.record_usage(s.arg);

            // String-valued enums do not form a two-way map
            if has_string_value {
                value_exprs.push(alloc, assign_target);
            } else {
                // "Enum[assignTarget] = 'Name'"
                let data =
                    E::EIndex(alloc.new_box(EIndex { target: arg(), index: assign_target, ..Default::default() }));
                value_exprs.push(alloc, assign(alloc, Expr { loc: value.loc, data }, string_name()));
                self.record_usage(s.arg);
            }
        }

        self.pop_scope();
        self.should_fold_type_script_constant_expressions = old_should_fold_type_script_constant_expressions;

        // Track all exported top-level enums for cross-module inlining
        if let Some(values) = ts_top_level_enum_values {
            self.ts_enums.insert(s.name.r#ref, values);
        }

        // Wrap this enum definition in a closure
        self.generate_closure_for_type_script_enum(
            stmts,
            loc,
            s.is_export,
            s.name.loc,
            s.name.r#ref,
            s.arg,
            value_exprs,
            all_values_are_pure,
        )
    }

    fn visit_namespace(&mut self, stmts: Stmts<'a>, loc: Loc, s: arena::Box<'a, SNamespace<'a>>) -> Stmts<'a> {
        let s = s.into_inner();
        self.record_declared_symbol(s.name.r#ref);

        // Scan ahead for any variables inside this namespace. This must be done
        // ahead of time before visiting any statements inside the namespace
        // because we may end up visiting the uses before the declarations.
        // We need to convert the uses into property accesses on the namespace.
        for child_stmt in &s.stmts {
            if let S::SLocal(local) = &child_stmt.data {
                if local.is_export {
                    for_each_identifier_binding_in_decls(&local.decls, &mut |_, b| {
                        self.is_exported_inside_namespace.insert(b.r#ref, s.arg);
                    });
                }
            }
        }
        let old_enclosing_namespace_arg_ref = self.enclosing_namespace_arg_ref.replace(s.arg);
        self.push_scope_for_visit_pass(ScopeEntry, loc);
        self.record_declared_symbol(s.arg);
        let stmts_inside_namespace = self.visit_stmts_and_prepend_temp_refs(
            s.stmts,
            PrependTempRefsOpts { kind: StmtsKind::FnBody, ..Default::default() },
        );
        self.pop_scope();
        self.enclosing_namespace_arg_ref = old_enclosing_namespace_arg_ref;

        // Generate a closure for this namespace
        self.generate_closure_for_type_script_namespace_or_enum(
            stmts,
            loc,
            s.is_export,
            s.name.loc,
            s.name.r#ref,
            s.arg,
            stmts_inside_namespace,
        )
    }
}

// Note: These are the suspended calls to visitSingleStmt and visitLoopBody.
// Keep the control-flow state beside the owning statement so arbitrarily long
// chains of conditions, loops, and labels don't consume the native stack.
struct ControlStmt<'a> {
    stmt: Stmt<'a>,
    old_dead: bool,
    should_drop_label: bool,
    boolean: Option<bool>,
    visiting_no: bool,
    kind: StmtsKind,
}

struct SuspendedBody<'a> {
    control: ControlStmt<'a>,
    child_loc: Loc,
    block: Option<arena::Box<'a, SBlock<'a>>>,
    old_inside_loop: bool,
    old_temp_lets: Vec<Ref>,
}

fn is_control_stmt(s: &S<'_>) -> bool {
    matches!(
        s,
        S::SWith(_)
            | S::SWhile(_)
            | S::SDoWhile(_)
            | S::SIf(_)
            | S::SFor(_)
            | S::SForIn(_)
            | S::SForOf(_)
            | S::SLabel(_)
    )
}

impl<'a> Parser<'a> {
    fn begin_control_stmt(&mut self, stmt: Stmt<'a>) -> (ControlStmt<'a>, Stmt<'a>) {
        let loc = stmt.loc;
        let mut control = ControlStmt {
            stmt,
            old_dead: self.is_control_flow_dead,
            should_drop_label: false,
            boolean: None,
            visiting_no: false,
            kind: StmtsKind::Normal,
        };
        let child = match &mut control.stmt.data {
            S::SLabel(s) => {
                control.should_drop_label = self.begin_label(loc, s);
                take(&mut s.stmt)
            }
            S::SWith(s) => {
                self.mark_strict_mode_feature(
                    StrictModeFeature::WithStatement,
                    js_lexer::range_of_identifier(self.source, loc),
                    b"",
                );
                s.value = self.visit_expr(s.value.take());
                self.push_scope_for_visit_pass(ScopeWith, s.body_loc);
                take(&mut s.body)
            }
            S::SWhile(s) => {
                s.test = self.visit_expr(s.test.take());
                control.kind = StmtsKind::LoopBody;
                take(&mut s.body)
            }
            S::SDoWhile(s) => {
                control.kind = StmtsKind::LoopBody;
                take(&mut s.body)
            }
            S::SIf(s) => {
                s.test = self.visit_expr(s.test.take());
                if self.options.minify_syntax {
                    s.test = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                        .simplify_boolean_expr(self.alloc, s.test.take());
                }
                // Fold constants
                control.boolean = to_boolean_with_side_effects(&s.test.data).map(|(boolean, _)| boolean);
                // Mark the control flow as dead if the branch is never taken
                if control.boolean == Some(false) {
                    self.is_control_flow_dead = true;
                }
                take(&mut s.yes)
            }
            S::SFor(s) => {
                self.begin_for(loc, s);
                control.kind = StmtsKind::LoopBody;
                take(&mut s.body)
            }
            S::SForIn(s) => {
                self.begin_for_in(loc, s);
                control.kind = StmtsKind::LoopBody;
                take(&mut s.body)
            }
            S::SForOf(s) => {
                self.begin_for_of(loc, s);
                control.kind = StmtsKind::LoopBody;
                take(&mut s.body)
            }
            _ => unreachable!(),
        };
        (control, child)
    }

    fn visit_control_stmt(&mut self, stmts: Stmts<'a>, stmt: Stmt<'a>) -> Stmts<'a> {
        let alloc = self.alloc;
        let mut parents = Vec::new();
        let (mut control, mut body) = self.begin_control_stmt(stmt);
        'visit: loop {
            // Note: A single control statement inside a block can use the
            // same stack. The other lists go through the full visitStmts pass,
            // including preprocessed enums and hoisted function declarations.
            let block_child =
                matches!(&body.data,S::SBlock(b) if b.stmts.len()==1 && is_control_stmt(&b.stmts[0].data));
            if block_child || is_control_stmt(&body.data) {
                let old_inside_loop = self.fn_or_arrow_data_visit.is_inside_loop;
                if control.kind == StmtsKind::LoopBody {
                    self.fn_or_arrow_data_visit.is_inside_loop = true;
                }
                let child_loc = body.loc;
                let block = if let S::SBlock(mut block) = body.data {
                    self.push_scope_for_visit_pass(ScopeBlock, child_loc);
                    body = block.stmts.pop().unwrap();
                    Some(block)
                } else {
                    self.single_stmt_depth += 1;
                    None
                };
                parents.push(SuspendedBody {
                    control,
                    child_loc,
                    block,
                    old_inside_loop,
                    old_temp_lets: take(&mut self.temp_lets_to_declare),
                });
                self.scopes[self.current_scope].is_after_const_local_prefix = true;
                (control, body) = self.begin_control_stmt(body);
                continue;
            }

            let mut child = if control.kind == StmtsKind::LoopBody {
                self.visit_loop_body(body)
            } else {
                self.visit_single_stmt(body, StmtsKind::Normal)
            };
            loop {
                self.is_control_flow_dead = control.old_dead;
                // The "else" clause is optional
                if let S::SIf(s) = &mut control.stmt.data {
                    if !control.visiting_no && s.no_or_nil.is_some() {
                        s.yes = child;
                        control.visiting_no = true;
                        // Mark the control flow as dead if the branch is never taken
                        if control.boolean == Some(true) {
                            self.is_control_flow_dead = true;
                        }
                        body = s.no_or_nil.take().unwrap();
                        continue 'visit;
                    }
                }
                let Some(parent) = parents.pop() else {
                    return self.finish_control_stmt(stmts, control, child);
                };
                let mut visited = self.finish_control_stmt(alloc.vec_with_capacity(1), control, child);
                control = parent.control;

                // Note: A control statement is never a hoisted function or
                // a delayed export. Its only possible prefix is temporary lets.
                if !self.temp_lets_to_declare.is_empty() {
                    let decls = alloc.vec_from_iter(self.temp_lets_to_declare.iter().map(|&r| Decl {
                        binding: Binding { data: B::BIdentifier(BIdentifier { r#ref: r }), ..Default::default() },
                        ..Default::default()
                    }));
                    visited.insert(
                        alloc,
                        0,
                        Stmt {
                            loc: Loc::default(),
                            data: S::SLocal(alloc.new_box(SLocal { decls, kind: LocalLet, ..Default::default() })),
                        },
                    );
                }
                self.temp_lets_to_declare = parent.old_temp_lets;
                let visited = self.finish_visit_stmts(visited, control.kind);
                child = if let Some(mut block) = parent.block {
                    self.pop_scope();
                    if self.options.minify_syntax {
                        stmts_to_single_stmt(alloc, parent.child_loc, visited, block.close_brace_loc)
                    } else {
                        block.stmts = visited;
                        Stmt { loc: parent.child_loc, data: S::SBlock(block) }
                    }
                } else {
                    self.single_stmt_depth -= 1;
                    stmts_to_single_stmt(alloc, parent.child_loc, visited, Loc::default())
                };
                self.fn_or_arrow_data_visit.is_inside_loop = parent.old_inside_loop;
            }
        }
    }

    fn finish_control_stmt(&mut self, mut stmts: Stmts<'a>, control: ControlStmt<'a>, child: Stmt<'a>) -> Stmts<'a> {
        let alloc = self.alloc;
        let loc = control.stmt.loc;
        let data = match control.stmt.data {
            S::SLabel(mut s) => {
                s.stmt = child;
                return self.finish_label(stmts, loc, s, control.should_drop_label);
            }
            S::SWith(mut s) => {
                s.body = child;
                self.pop_scope();
                S::SWith(s)
            }
            S::SWhile(mut s) => {
                s.body = child;
                if self.options.minify_syntax {
                    let test_or_nil = self.simplify_loop_test(s.test.take());
                    // "while (a) {}" => "for (;a;) {}"
                    let mut for_s = alloc.new_box(SFor {
                        test_or_nil,
                        body: take(&mut s.body),
                        is_single_line_body: s.is_single_line_body,
                        ..Default::default()
                    });
                    mangle_for(alloc, &mut for_s);
                    S::SFor(for_s)
                } else {
                    S::SWhile(s)
                }
            }
            S::SDoWhile(mut s) => {
                s.body = child;
                s.test = self.visit_expr(s.test.take());
                if self.options.minify_syntax {
                    s.test = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                        .simplify_boolean_expr(alloc, s.test.take());
                }
                S::SDoWhile(s)
            }
            S::SIf(mut s) => {
                if control.visiting_no {
                    // Trim unnecessary "else" clauses
                    if !self.options.minify_syntax || !matches!(child.data, S::SEmpty(_)) {
                        s.no_or_nil = Some(child);
                    }
                } else {
                    s.yes = child;
                }
                if self.options.minify_syntax {
                    return self.mangle_if(stmts, loc, s);
                }
                S::SIf(s)
            }
            S::SFor(mut s) => {
                s.body = child;
                return self.finish_for(stmts, loc, s);
            }
            S::SForIn(mut s) => {
                s.body = child;
                return self.finish_for_in(stmts, loc, s);
            }
            S::SForOf(mut s) => {
                s.body = child;
                return self.finish_for_of(stmts, loc, s);
            }
            _ => unreachable!(),
        };
        stmts.push(alloc, Stmt { loc, data });
        stmts
    }
}

#[cfg(test)]
#[test]
fn check_dispatch_deep_stack() {
    for (before, after, depth) in [
        ("{", "}", 20000),
        ("if(1)", "", 20000),
        ("if(0);else ", "", 20000),
        ("while(1)", "", 20000),
        ("for(;;)", "", 20000),
        ("do ", "while(1);", 20000),
        ("with(1)", "", 20000),
        ("{if(1)while(1)for(;;)L:", "}", 1000),
    ] {
        let source = test_util::source_for_test(&(before.repeat(depth) + ";" + &after.repeat(depth)));
        let arena = arena::Arena::new();
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let lexer = js_lexer::new_lexer(log.clone(), &source, Default::default()).unwrap();
        let mut p = new_parser(arena.alloc(), log, &source, lexer, Options::default());
        let list = p
            .parse_stmts_up_to(
                js_lexer::TEndOfFile,
                ParseStmtOpts { is_module_scope: true, allow_directive_prologue: true, ..Default::default() },
            )
            .unwrap();
        // Note: Isolate the statement visit pass. These inputs have no
        // bindings to hoist, so the recursive preparatory symbol walk isn't needed.
        p.scopes_in_order.reverse();
        p.push_scope_for_visit_pass(ScopeEntry, Loc { start: LOC_MODULE_SCOPE });
        p.module_scope = p.current_scope;
        p.current_part = Some(Part::default());
        p.fn_or_arrow_data_visit.is_outside_fn_or_arrow = true;
        let mut output = p.visit_stmts(list, StmtsKind::Normal);
        assert!(p.scopes_in_order.is_empty());
        assert_eq!(p.current_scope, p.module_scope);
        assert!(!p.fn_or_arrow_data_visit.is_inside_loop && !p.is_control_flow_dead);
        assert_eq!(p.single_stmt_depth, 0);
        // Note: Remove one node at a time so heap-mode drop is also bounded.
        let mut stmt = output.pop().unwrap();
        let mut count = 0;
        loop {
            stmt = match stmt.data {
                S::SBlock(mut b) => b.stmts.pop().unwrap(),
                S::SIf(mut x) => x.no_or_nil.take().unwrap_or_else(|| take(&mut x.yes)),
                S::SFor(x) => x.into_inner().body,
                S::SWhile(x) => x.into_inner().body,
                S::SDoWhile(x) => x.into_inner().body,
                S::SWith(x) => x.into_inner().body,
                S::SLabel(x) => x.into_inner().stmt,
                S::SEmpty(_) => break,
                _ => unreachable!(),
            };
            count += 1;
        }
        assert_eq!(count, if before.starts_with("{if") { depth * 5 } else { depth });
    }
}
