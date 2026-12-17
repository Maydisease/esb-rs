//! Interfaces to the expression and lowering passes. These are intentionally
//! limited to non-lowered inputs until the corresponding ports are integrated.
use super::js_parser_visit_stmts::*;
use super::*;
use js_ast::*;
use std::mem::take;

// TODO: Use exprIn/exprOut from visitExprInOut in js_parser.go.
#[derive(Default)]
pub(super) struct ExprIn<'a> {
    // Note: Pass identity-dependent flags with the owning expression. Go
    // compares pointers against stmtExprValue, nameToKeepIsFor and propDerivedCtorValue.
    pub(super) is_stmt_expr: bool,
    pub(super) name_to_keep: &'a [u8],
    pub(super) is_derived_class_ctor: bool,
    pub(super) assign_target: AssignTarget,
    pub(super) is_method: bool,
    pub(super) is_lowered_private_method: bool,
    pub(super) should_mangle_strings_as_props: bool,
}
pub(super) struct ExprOut;
#[derive(Default)]
pub(super) struct VisitFnOpts {
    pub(super) is_method: bool,
    pub(super) is_derived_class_ctor: bool,
    pub(super) is_lowered_private_method: bool,
}
#[derive(Default, PartialEq)]
pub(super) struct ClassLoweringInfo {
    pub(super) lower_all_static_fields: bool,
    pub(super) shim_super_ctor_calls: bool,
}
pub(super) enum ObjRestMode {
    ReturnValueIsUnused,
    MustReturnInitExpr,
}
pub(super) enum TypeofStringOrder {
    OnlyCheckOriginalOrder,
    CheckBothOrders,
}

impl<'a> Parser<'a> {
    // TODO: prepareForVisitPass in js_parser.go. Set up the scopes and
    // CommonJS symbols for non-JSX inputs with the default module type.
    pub(super) fn prepare_for_visit_pass(&mut self) {
        self.scopes_in_order.reverse();
        self.push_scope_for_visit_pass(ScopeEntry, Loc { start: LOC_MODULE_SCOPE });
        self.fn_or_arrow_data_visit.is_outside_fn_or_arrow = true;
        self.module_scope = self.current_scope;
        if self.options.ts_always_strict.as_ref().is_some_and(|s| s.value) {
            self.scopes[self.module_scope].strict_mode = ImplicitStrictModeTSAlwaysStrict;
        }
        self.is_file_considered_to_have_esm_exports = self.esm_export_keyword.len > 0
            || self.esm_import_meta.len > 0
            || self.top_level_await_keyword.len > 0
            || self.options.module_type_data.r#type.is_esm();
        self.is_file_considered_esm =
            self.is_file_considered_to_have_esm_exports || self.esm_import_statement_keyword.len > 0;
        if self.is_file_considered_esm {
            self.scopes.recursive_set_strict_mode(self.module_scope, ImplicitStrictModeESM);
        }
        self.hoist_symbols(self.module_scope);
        let common = self.options.mode != config::ModePassThrough;
        self.require_ref = self.visit_common_js_symbol(ast::SymbolUnbound, b"require", common);
        let exports = common && !self.is_file_considered_to_have_esm_exports;
        self.exports_ref = self.visit_common_js_symbol(ast::SymbolHoisted, b"exports", exports);
        self.module_ref = self.visit_common_js_symbol(ast::SymbolHoisted, b"module", exports);
    }
    // TODO: declareCommonJSSymbol in js_parser.go.
    fn visit_common_js_symbol(&mut self, kind: ast::SymbolKind, name: &'a [u8], declare: bool) -> Ref {
        if !declare {
            return self.new_symbol(kind, name);
        }
        let member = self.scopes[self.module_scope].members.get(name).copied();
        if let Some(m) = member {
            if kind == ast::SymbolHoisted && self.symbols[m.r#ref.inner_index as usize].kind == ast::SymbolHoisted {
                return m.r#ref;
            }
        }
        let r = self.new_symbol(kind, name);
        if member.is_none() {
            self.scopes[self.module_scope].members.insert(name, ScopeMember { r#ref: r, loc: Loc { start: -1 } });
        } else {
            self.scopes[self.module_scope].generated.push(r);
        }
        r
    }

    // TODO: visitExpr and visitExprInOut in js_parser.go. Resolve bare
    // identifiers to exercise the statement visitor and single-use counts.
    pub(super) fn visit_expr(&mut self, expr: Expr<'a>) -> Expr<'a> {
        self.visit_expr_in_out(expr, ExprIn::default()).0
    }
    pub(super) fn visit_expr_in_out(&mut self, mut expr: Expr<'a>, input: ExprIn<'a>) -> (Expr<'a>, ExprOut) {
        match &mut expr.data {
            E::EIdentifier(id) if id.r#ref.source_index & 0x80000000 != 0 => {
                let name = self.load_name_from_ref(id.r#ref);
                let found = self.find_symbol(expr.loc, name);
                id.r#ref = found.r#ref;
                id.must_keep_due_to_with_stmt = found.is_inside_with_scope;
                // TODO: handleIdentifier in js_parser.go.
                if input.assign_target != AssignTargetNone {
                    self.symbols[id.r#ref.inner_index as usize].flags |= ast::COULD_POTENTIALLY_BE_MUTATED;
                }
            }
            E::EUnary(e) => e.value = self.visit_expr(e.value.take()),
            E::EBinary(e) => {
                e.left = self.visit_expr(e.left.take());
                e.right = self.visit_expr(e.right.take());
            }
            E::EIf(e) => {
                e.test = self.visit_expr(e.test.take());
                e.yes = self.visit_expr(e.yes.take());
                e.no = self.visit_expr(e.no.take());
            }
            E::EDot(e) => e.target = self.visit_expr(e.target.take()),
            E::EIndex(e) => {
                e.target = self.visit_expr(e.target.take());
                e.index = self.visit_expr(e.index.take());
            }
            E::ECall(e) => {
                e.target = self.visit_expr(e.target.take());
                for arg in &mut e.args {
                    *arg = self.visit_expr(arg.take());
                }
                if self.options.minify_syntax && !self.is_control_flow_dead {
                    if let E::EIdentifier(id) = &e.target.data {
                        self.convert_symbol_use_to_call(
                            id.r#ref,
                            e.args.len() == 1 && !matches!(e.args[0].data, E::ESpread(_)),
                        );
                    }
                }
            }
            E::ENew(e) => {
                e.target = self.visit_expr(e.target.take());
                for arg in &mut e.args {
                    *arg = self.visit_expr(arg.take());
                }
            }
            E::EArray(e) => {
                for v in &mut e.items {
                    *v = self.visit_expr(v.take());
                }
            }
            E::EFunction(e) => {
                let loc = e.r#fn.open_paren_loc;
                self.visit_fn(
                    &mut e.r#fn,
                    loc,
                    VisitFnOpts {
                        is_method: input.is_method,
                        is_lowered_private_method: input.is_lowered_private_method,
                        is_derived_class_ctor: input.is_derived_class_ctor,
                    },
                );
            }
            _ => {}
        }
        (expr, ExprOut)
    }
    // TODO: convertSymbolUseToCall in js_parser.go.
    fn convert_symbol_use_to_call(&mut self, r: Ref, single: bool) {
        let Some(part) = &mut self.current_part else { return };
        let usage = part.symbol_uses.entry(r).or_default();
        usage.count_estimate = usage.count_estimate.wrapping_sub(1);
        if usage.count_estimate == 0 {
            part.symbol_uses.remove(&r);
        }
        let usage = part.symbol_call_uses.entry(r).or_default();
        usage.call_count_estimate += 1;
        if single {
            usage.single_arg_non_spread_call_count_estimate += 1;
        }
    }
    // TODO: visitFn and visitArgs in js_parser.go. Enter both scopes for
    // ordinary functions so their statements can be tested before lowering.
    pub(super) fn visit_fn(&mut self, f: &mut js_ast::Fn<'a>, scope_loc: Loc, opts: VisitFnOpts) {
        let old = std::mem::replace(
            &mut self.fn_or_arrow_data_visit,
            FnOrArrowDataVisit {
                is_async: f.is_async,
                is_generator: f.is_generator,
                is_derived_class_ctor: opts.is_derived_class_ctor,
                ..Default::default()
            },
        );
        let old_only = std::mem::replace(
            &mut self.fn_only_data_visit,
            FnOnlyDataVisit {
                arguments_ref: Some(f.arguments_ref),
                is_this_nested: true,
                is_new_target_allowed: true,
                ..Default::default()
            },
        );
        if let Some(name) = f.name {
            self.record_declared_symbol(name.r#ref);
        }
        self.push_scope_for_visit_pass(ScopeFunctionArgs, scope_loc);
        let mut seen = HashMap::new();
        let check = self.is_strict_mode()
            || f.is_unique_formal_parameters
            || f.has_rest_arg
            || f.args.iter().any(|arg| arg.default_or_nil.is_some() || !matches!(arg.binding.data, B::BIdentifier(_)));
        for arg in &mut f.args {
            if let Some(scope) = self.prop_method_decorator_scope {
                self.visit_decorators(&mut arg.decorators, scope);
            }
            self.visit_binding(&mut arg.binding, BindingOpts { duplicate_arg_check: check.then_some(&mut seen) });
            if let Some(value) = &mut arg.default_or_nil {
                *value = self.visit_expr(value.take());
            }
        }
        self.push_scope_for_visit_pass(ScopeFunctionBody, f.body.loc);
        if let Some(name) = f.name {
            self.validate_declared_symbol_name(name.loc, self.symbols[name.r#ref.inner_index as usize].original_name);
        }
        f.body.block.stmts = self.visit_stmts_and_prepend_temp_refs(
            take(&mut f.body.block.stmts),
            PrependTempRefsOpts { fn_body_loc: Some(f.body.loc), kind: StmtsKind::FnBody },
        );
        self.pop_scope();
        self.pop_scope();
        self.fn_or_arrow_data_visit = old;
        self.fn_only_data_visit = old_only;
    }
    // TODO: When integrating the parser in js_parser.go, change Parser.ts_enums
    // to the byte-keyed type already used by AST.ts_enums, and remove this adapter.
    // Note: The shared parser currently accepts only UTF-8 keys here. All
    // members (including lone surrogates) also live in the byte-keyed namespace
    // map. Leave non-UTF-8 keys there and recover them when building the AST.
    pub(super) fn cache_ts_enum(&mut self, r: Ref, members: HashMap<&'a [u8], TSEnumValue<'a>>) {
        self.ts_enums
            .insert(r, members.into_iter().filter_map(|(k, v)| std::str::from_utf8(k).ok().map(|s| (s, v))).collect());
    }

    pub(super) fn take_ts_enums(&mut self) -> HashMap<Ref, HashMap<&'a [u8], TSEnumValue<'a>>> {
        use TSNamespaceMemberData::*;
        let mut result = HashMap::new();
        for (r, entries) in take(&mut self.ts_enums) {
            let mut values: HashMap<_, _> = entries.into_iter().map(|(name, v)| (name.as_bytes(), v)).collect();
            if let Some(TSNamespaceMemberNamespace(ns)) = self.ref_to_ts_namespace_member_data.get(&r) {
                let members = &self.scopes[ns.exported_members];
                // Sibling enum declarations share a namespace. Only the last
                // declaration contributes to this particular cross-module map.
                let start = std::cell::OnceCell::new();
                for (&name, member) in members {
                    if std::str::from_utf8(name).is_ok() || !member.is_enum_value {
                        continue;
                    }
                    let last = *start.get_or_init(|| {
                        self.scopes_in_order_for_enum
                            .values()
                            .filter_map(|v| v.first())
                            .filter(|s| {
                                self.scopes[s.scope]
                                    .ts_namespace
                                    .as_ref()
                                    .is_some_and(|n| n.exported_members == ns.exported_members)
                            })
                            .map(|s| s.loc.start)
                            .max()
                            .unwrap_or_default()
                    });
                    if member.loc.start < last {
                        continue;
                    }
                    let value = match member.data {
                        TSNamespaceMemberEnumNumber(n) => TSEnumValue { number: n.value, ..Default::default() },
                        TSNamespaceMemberEnumString(s) => TSEnumValue { string: Some(s.value), ..Default::default() },
                        _ => continue,
                    };
                    values.insert(name, value);
                }
            }
            result.insert(r, values);
        }
        result
    }

    // TODO: shouldLowerUsingDeclarations and lowerUsingDeclarationContext in js_parser_lower.go.
    pub(super) fn should_lower_using_declarations(&self, _stmts: &[Stmt<'a>]) -> bool {
        false
    }
    pub(super) fn lower_using_declaration_context(&self) -> LowerUsingDeclarationContext {
        LowerUsingDeclarationContext
    }
    // TODO: lowerObjectRestInDecls, lowerObjectRestInForLoopInit,
    // lowerObjectRestInCatchBinding and lowerAssign in js_parser_lower.go.
    pub(super) fn lower_object_rest_in_decls(&mut self, decls: arena::Vec<'a, Decl<'a>>) -> arena::Vec<'a, Decl<'a>> {
        decls
    }
    pub(super) fn lower_object_rest_in_for_loop_init(&mut self, _init: &mut Stmt<'a>, _body: &mut Stmt<'a>) {}
    pub(super) fn lower_object_rest_in_catch_binding(&mut self, _catch: &mut Catch<'a>) {}
    pub(super) fn lower_assign(
        &mut self,
        target: Expr<'a>,
        value: Expr<'a>,
        _mode: ObjRestMode,
    ) -> Result<Expr<'a>, (Expr<'a>, Expr<'a>)> {
        Err((target, value))
    }
    // TODO: lowerUsingDeclarationInForOf and lowerForAwaitLoop in js_parser_lower.go.
    pub(super) fn lower_using_declaration_in_for_of(
        &mut self,
        _loc: Loc,
        _init: &mut SLocal<'a>,
        _body: &mut Stmt<'a>,
    ) {
    }
    pub(super) fn lower_for_await_loop(
        &mut self,
        loc: Loc,
        s: SForOf<'a>,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
    ) -> arena::Vec<'a, Stmt<'a>> {
        #[cfg(test)]
        super::visit_stmts_tests::LOWER_FOR_AWAIT_CALLED.set(true);
        stmts.push(self.alloc, Stmt { loc, data: S::SForOf(self.alloc.new_box(s)) });
        stmts
    }
    // TODO: computeClassLoweringInfo and privateSymbolNeedsToBeLowered in js_parser_lower_class.go.
    pub(super) fn compute_class_lowering_info(&self, _class: &Class<'a>) -> ClassLoweringInfo {
        ClassLoweringInfo::default()
    }
    pub(super) fn private_symbol_needs_to_be_lowered(&self, private: &EPrivateIdentifier) -> bool {
        self.symbols[private.r#ref.inner_index as usize].flags.has(ast::PRIVATE_SYMBOL_MUST_BE_LOWERED)
    }
    // TODO: warnAboutEqualityCheck and warnAboutTypeofAndString in js_parser.go.
    pub(super) fn warn_about_equality_check(&mut self, _op: &str, _value: &Expr<'a>, _loc: Loc) -> bool {
        false
    }
    pub(super) fn warn_about_typeof_and_string(&mut self, _a: &Expr<'a>, _b: &Expr<'a>, _order: TypeofStringOrder) {}
}

// TODO: lowerUsingDeclarationContext.scanStmts and .finalize in js_parser_lower.go.
pub(super) struct LowerUsingDeclarationContext;
impl LowerUsingDeclarationContext {
    pub(super) fn scan_stmts(&mut self, _p: &mut Parser<'_>, _stmts: &[Stmt<'_>]) {}
    pub(super) fn finalize<'a>(
        self,
        _p: &mut Parser<'a>,
        stmts: arena::Vec<'a, Stmt<'a>>,
        _hoist: bool,
    ) -> arena::Vec<'a, Stmt<'a>> {
        stmts
    }
}

impl<'a> Parser<'a> {
    // TODO: lowerClass in js_parser_lower_class.go. Only non-lowered classes.
    pub(super) fn lower_class(
        &mut self,
        mut stmt: Stmt<'a>,
        expr: Expr<'a>,
        _result: super::js_parser_visit_class::VisitClassResult,
        _name: &[u8],
    ) -> (arena::Vec<'a, Stmt<'a>>, Expr<'a>) {
        if let S::SExportDefault(s) = &mut stmt.data {
            s.value.loc = stmt.loc;
            if let S::SClass(c) = &mut s.value.data {
                c.is_export = false;
            }
        }
        (self.alloc.vec_from_iter([stmt]), expr)
    }
    // TODO: generateClosureForTypeScriptEnum in ts_parser.go. Preserve
    // the generated assignments until closure generation is integrated.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn generate_closure_for_type_script_enum(
        &mut self,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
        _loc: Loc,
        _export: bool,
        _name_loc: Loc,
        _name: Ref,
        _arg: Ref,
        exprs: arena::Vec<'a, Expr<'a>>,
        _pure: bool,
    ) -> arena::Vec<'a, Stmt<'a>> {
        for value in exprs {
            stmts.push(
                self.alloc,
                Stmt { loc: value.loc, data: S::SExpr(self.alloc.new_box(SExpr { value, ..Default::default() })) },
            );
        }
        stmts
    }
    // TODO: generateClosureForTypeScriptNamespaceOrEnum in ts_parser.go.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn generate_closure_for_type_script_namespace_or_enum(
        &mut self,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
        _loc: Loc,
        _export: bool,
        _name_loc: Loc,
        _name: Ref,
        _arg: Ref,
        body: arena::Vec<'a, Stmt<'a>>,
    ) -> arena::Vec<'a, Stmt<'a>> {
        stmts.extend(self.alloc, body);
        stmts
    }
}
