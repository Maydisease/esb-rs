//! Port of visitFn in internal/js_parser/js_parser.go.
use super::js_parser_visit_expr::VisitArgsOpts;
use super::js_parser_visit_stmts::{PrependTempRefsOpts, StmtsKind};
use super::*;
use js_ast::{ScopeFunctionArgs, ScopeFunctionBody};
use std::mem::{replace, take};

#[derive(Default)]
pub(super) struct VisitFnOpts {
    pub(super) is_method: bool,
    pub(super) is_derived_class_ctor: bool,
    pub(super) is_lowered_private_method: bool,
}

impl<'a> Parser<'a> {
    pub(super) fn visit_fn(&mut self, f: &mut js_ast::Fn<'a>, scope_loc: Loc, opts: VisitFnOpts) {
        let mut decorator_scope = None;
        let unsupported = self.options.unsupported_js_features;
        let old_fn_or_arrow_data = replace(
            &mut self.fn_or_arrow_data_visit,
            FnOrArrowDataVisit {
                is_async: f.is_async,
                is_generator: f.is_generator,
                is_derived_class_ctor: opts.is_derived_class_ctor,
                should_lower_super_property_access: (f.is_async && unsupported.has(compat::ASYNC_AWAIT))
                    || opts.is_lowered_private_method,
                ..Default::default()
            },
        );
        let old_fn_only_data = replace(
            &mut self.fn_only_data_visit,
            FnOnlyDataVisit {
                is_this_nested: true,
                is_new_target_allowed: true,
                arguments_ref: Some(f.arguments_ref),
                ..Default::default()
            },
        );

        if opts.is_method {
            decorator_scope = self.prop_method_decorator_scope;
            self.fn_only_data_visit.inner_class_name_ref = old_fn_only_data.inner_class_name_ref;
            self.fn_only_data_visit.is_in_static_class_context = old_fn_only_data.is_in_static_class_context;
        }

        if let Some(name) = f.name {
            self.record_declared_symbol(name.r#ref);
        }

        self.push_scope_for_visit_pass(ScopeFunctionArgs, scope_loc);
        self.visit_args(
            &mut f.args,
            VisitArgsOpts {
                has_rest_arg: f.has_rest_arg,
                body: &f.body.block.stmts,
                is_unique_formal_parameters: f.is_unique_formal_parameters,
                decorator_scope,
            },
        );
        self.push_scope_for_visit_pass(ScopeFunctionBody, f.body.loc);
        if let Some(name) = f.name {
            self.validate_declared_symbol_name(name.loc, self.symbols[name.r#ref.inner_index as usize].original_name);
        }
        f.body.block.stmts = self.visit_stmts_and_prepend_temp_refs(
            take(&mut f.body.block.stmts),
            PrependTempRefsOpts { fn_body_loc: Some(f.body.loc), kind: StmtsKind::FnBody, ..Default::default() },
        );
        self.pop_scope();
        // Note: Skip the no-op path of lowerFunction while lowering lives in a separate worktree.
        if unsupported.has(compat::OBJECT_REST_SPREAD)
            || (f.is_async
                && (unsupported.has(compat::ASYNC_AWAIT)
                    || (f.is_generator && unsupported.has(compat::ASYNC_GENERATOR))))
        {
            self.lower_function(
                &mut f.is_async,
                Some(&mut f.is_generator),
                &mut f.args,
                f.body.loc,
                &mut f.body.block,
                None,
                &mut f.has_rest_arg,
                false, // isArrow
            );
        }
        self.pop_scope();

        self.fn_or_arrow_data_visit = old_fn_or_arrow_data;
        self.fn_only_data_visit = old_fn_only_data;
    }
}
