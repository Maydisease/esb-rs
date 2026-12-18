//! Call expressions in visitExprInOut, js_parser.go:15026-15843.
use super::*;
use arena::CloneIn;

impl<'a> Parser<'a> {
    // js_parser.go:15026. The argument and options were visited, in order,
    // by the explicit stack in visit_call_expr.
    fn finish_import_call(
        &mut self,
        loc: Loc,
        mut e: arena::Box<'a, EImportCall<'a>>,
        is_await_target: bool,
        is_then_catch_target: bool,
    ) -> Expr<'a> {
        let mut assert_or_with = None;
        let mut flags = ast::ImportRecordFlags::default();
        if let Some(options) = &e.options_or_nil {
            // If there's an additional argument, this can't be split because the
            // additional argument requires evaluation and our AST nodes can't be
            // reused in different places in the AST (e.g. function scopes must be
            // unique). Also the additional argument may have side effects and we
            // don't currently account for that.
            //
            // However, make a special case for an additional argument that contains
            // only an "assert" or a "with" clause. In that case we can split this
            // AST node.
            let clause = (|| -> Result<_, (String, Loc)> {
                let E::EObject(object) = &options.data else {
                    return Err(("the second argument was not an object literal".into(), options.loc));
                };
                let [prop] = &object.properties[..] else {
                    return Err(("the second argument was not an object literal with a single property called \"assert\" or \"with\"".into(), options.loc));
                };
                if prop.kind != PropertyField || prop.flags.has(PROPERTY_IS_COMPUTED) {
                    return Err(("this property was invalid".into(), prop.key.loc));
                }
                let keyword = match &prop.key.data {
                    E::EString(s) if helpers::utf16_equals_string(s.value, "assert") => ast::AssertKeyword,
                    E::EString(s) if helpers::utf16_equals_string(s.value, "with") => ast::WithKeyword,
                    _ => return Err(("this property was not called \"assert\" or \"with\"".into(), prop.key.loc)),
                };
                let inner_loc = prop.value_or_nil.as_ref().map_or(Loc::default(), |v| v.loc);
                let Some(E::EObject(value)) = prop.value_or_nil.as_ref().map(|v| &v.data) else {
                    return Err(("the value for \"assert\" was not an object literal".into(), inner_loc));
                };
                let mut entries = Vec::with_capacity(value.properties.len());
                for p in &value.properties {
                    if p.kind != PropertyField || p.flags.has(PROPERTY_IS_COMPUTED) {
                        return Err(("this property was invalid".into(), p.key.loc));
                    }
                    let E::EString(key) = &p.key.data else {
                        return Err(("this property was not a string literal".into(), p.key.loc));
                    };
                    let value_loc = p.value_or_nil.as_ref().map_or(Loc::default(), |v| v.loc);
                    let Some(E::EString(value)) = p.value_or_nil.as_ref().map(|v| &v.data) else {
                        return Err((
                            format!(
                                "the value for the property {} was not a string literal",
                                go_std::strconv::quote(&helpers::utf16_to_string(key.value))
                            ),
                            value_loc,
                        ));
                    };
                    entries.push(ast::AssertOrWithEntry {
                        key: key.value.to_vec(),
                        key_loc: p.key.loc,
                        value: value.value.to_vec(),
                        value_loc,
                        prefer_quoted_key: p.flags.has(PROPERTY_PREFER_QUOTED_KEY),
                    });
                    if keyword == ast::AssertKeyword
                        && helpers::utf16_equals_string(key.value, "type")
                        && helpers::utf16_equals_string(value.value, "json")
                    {
                        flags |= ast::ASSERT_TYPE_JSON;
                    }
                }
                if keyword == ast::AssertKeyword {
                    self.maybe_warn_about_assert_keyword(prop.key.loc);
                }
                Ok(Arc::new(ast::ImportAssertOrWith {
                    entries,
                    keyword,
                    keyword_loc: prop.key.loc,
                    inner_open_brace_loc: inner_loc,
                    inner_close_brace_loc: value.close_brace_loc,
                    outer_open_brace_loc: options.loc,
                    outer_close_brace_loc: object.close_brace_loc,
                }))
            })();

            // Handle the case that isn't just an import assertion or attribute clause
            match clause {
                Ok(clause) => assert_or_with = Some(clause),
                Err((why, why_loc)) => {
                    // Only warn when bundling
                    if self.is_bundle_mode() {
                        let text = format!("This \"import()\" was not recognized because {why}");
                        let kind =
                            if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                        self.log.add_id(
                            logger::MSG_ID_JS_UNSUPPORTED_DYNAMIC_IMPORT,
                            kind,
                            Some(&mut self.tracker),
                            Range { loc: why_loc, len: 0 },
                            text,
                        );
                    }

                    // If import assertions and/attributes are both not supported in the
                    // target platform, then "import()" cannot accept a second argument
                    // and keeping them would be a syntax error, so we need to get rid of
                    // them. We can't just not print them because they may have important
                    // side effects. Attempt to discard them without changing side effects
                    // and generate an error if that isn't possible.
                    if self.options.unsupported_js_features.has(compat::IMPORT_ASSERTIONS)
                        && self.options.unsupported_js_features.has(compat::IMPORT_ATTRIBUTES)
                    {
                        if make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                            .expr_can_be_removed_if_unused(options)
                        {
                            e.options_or_nil = None;
                        } else {
                            self.mark_syntax_feature(compat::IMPORT_ATTRIBUTES, Range { loc: options.loc, len: 0 });
                        }
                    }

                    // Stop now so we don't try to split "?:" expressions below and
                    // potentially end up with an AST node reused multiple times
                    return Expr { loc, data: E::EImportCall(e) };
                }
            }
        }

        let split = matches!(e.expr.data, E::EIf(_));
        self.maybe_transpose_if_expr_chain(e.expr.take(), |p, arg| {
            // The argument must be a string
            if let E::EString(s) = &arg.data {
                // Ignore calls to import() if the control flow is provably dead here.
                // We don't want to spend time scanning the required files if they will
                // never be used.
                if p.is_control_flow_dead {
                    return Expr { loc: arg.loc, data: E::ENull(ENull) };
                }

                let import_record_index = p.add_import_record(
                    ast::ImportDynamic,
                    e.phase,
                    p.source.range_of_string(arg.loc),
                    helpers::utf16_to_string(s.value),
                    assert_or_with.clone(),
                    flags,
                );
                if is_await_target && p.fn_or_arrow_data_visit.try_body_count != 0 {
                    let record = &mut p.import_records[import_record_index as usize];
                    record.flags |= ast::HANDLES_IMPORT_ERRORS;
                    record.error_handler_loc = p.fn_or_arrow_data_visit.try_catch_loc;
                } else if is_then_catch_target {
                    let record = &mut p.import_records[import_record_index as usize];
                    record.flags |= ast::HANDLES_IMPORT_ERRORS;
                    record.error_handler_loc = p.then_catch_chain.catch_loc;
                }
                p.current_part.as_mut().unwrap().import_record_indices.push(import_record_index);
                return Expr {
                    loc,
                    data: E::EImportString(
                        p.alloc.new_box(EImportString { import_record_index, close_paren_loc: e.close_paren_loc }),
                    ),
                };
            }

            // Handle glob patterns
            if p.is_bundle_mode() {
                if let Some(value) =
                    p.handle_glob_pattern(&arg, ast::ImportDynamic, e.phase, "globImport", assert_or_with.clone())
                {
                    return value;
                }
            }

            // Use a debug log so people can see this if they want to
            let r = js_lexer::range_of_identifier(p.source, loc);
            p.log.add_id(
                logger::MSG_ID_JS_UNSUPPORTED_DYNAMIC_IMPORT,
                logger::Debug,
                Some(&mut p.tracker),
                r,
                "This \"import\" expression will not be bundled because the argument is not a string literal",
            );

            // We need to convert this into a call to "require()" if ES6 syntax is
            // not supported in the current output format. The full conversion:
            //
            //   Before:
            //     import(foo)
            //
            //   After:
            //     Promise.resolve().then(() => __toESM(require(foo)))
            //
            // This is normally done by the printer since we don't know during the
            // parsing stage whether this module is external or not. However, it's
            // guaranteed to be external if the argument isn't a string. We handle
            // this case here instead of in the printer because both the printer
            // and the linker currently need an import record to handle this case
            // correctly, and you need a string literal to get an import record.
            if p.options.unsupported_js_features.has(compat::DYNAMIC_IMPORT) {
                let arg_loc = arg.loc;
                let require = Expr {
                    loc,
                    data: E::ECall(p.alloc.new_box(ECall {
                        target: p.value_to_substitute_for_require(loc),
                        args: p.alloc.vec_from_iter([arg]),
                        close_paren_loc: e.close_paren_loc,
                        ..Default::default()
                    })),
                };
                let value = p.call_runtime(arg_loc, "__toESM", p.alloc.vec_from_iter([require]));
                let body = FnBody {
                    loc,
                    block: SBlock {
                        stmts: p.alloc.vec_from_iter([Stmt {
                            loc,
                            data: S::SReturn(p.alloc.new_box(SReturn { value_or_nil: Some(value) })),
                        }]),
                        ..Default::default()
                    },
                };
                let then = Expr {
                    loc,
                    data: if p.options.unsupported_js_features.has(compat::ARROW) {
                        E::EFunction(p.alloc.new_box(EFunction {
                            r#fn: js_ast::Fn { body, ..Default::default() },
                            ..Default::default()
                        }))
                    } else {
                        E::EArrow(p.alloc.new_box(EArrow { body, prefer_expr: true, ..Default::default() }))
                    },
                };
                let promise = Expr {
                    loc,
                    data: E::EIdentifier(
                        p.alloc.new_box(EIdentifier { r#ref: p.make_promise_ref(), ..Default::default() }),
                    ),
                };
                let resolve = Expr {
                    loc,
                    data: E::ECall(p.alloc.new_box(ECall {
                        target: Expr {
                            loc,
                            data: E::EDot(p.alloc.new_box(EDot {
                                target: promise,
                                name: "resolve",
                                name_loc: loc,
                                ..Default::default()
                            })),
                        },
                        kind: TargetWasOriginallyPropertyAccess,
                        ..Default::default()
                    })),
                };
                return Expr {
                    loc,
                    data: E::ECall(p.alloc.new_box(ECall {
                        target: Expr {
                            loc,
                            data: E::EDot(p.alloc.new_box(EDot {
                                target: resolve,
                                name: "then",
                                name_loc: loc,
                                ..Default::default()
                            })),
                        },
                        args: p.alloc.vec_from_iter([then]),
                        kind: TargetWasOriginallyPropertyAccess,
                        ..Default::default()
                    })),
                };
            }

            Expr {
                loc,
                data: E::EImportCall(p.alloc.new_box(EImportCall {
                    expr: arg,
                    // Note: Only the split branches can share an options node in Go.
                    options_or_nil: if split { e.options_or_nil.clone_in(p.alloc) } else { e.options_or_nil.take() },
                    close_paren_loc: e.close_paren_loc,
                    ..Default::default()
                })),
            }
        })
    }
}

// Note: Go's stack grows. Suspend the current visitor while processing nested
// calls, property accesses, and arguments so long chains use a fixed Rust stack.
// Only nested calls and accesses need to allocate space on the heap.
enum CallFrame<'a> {
    Property(Expr<'a>, ExprIn<'a>),
    Import {
        loc: Loc,
        e: arena::Box<'a, EImportCall<'a>>,
        is_await_target: bool,
        is_then_catch_target: bool,
        visiting_options: bool,
    },
    Call(CallVisitor<'a>),
    New {
        loc: Loc,
        e: arena::Box<'a, ENew<'a>>,
        arg_index: Option<usize>,
        has_spread: bool,
    },
}

struct CallVisitor<'a> {
    loc: Loc,
    e: arena::Box<'a, ECall<'a>>,
    input: ExprIn<'a>,
    was_identifier_before_visit: bool,
    is_parenthesized_optional_chain: bool,
    out: ExprOut<'a>,
    old_is_control_flow_dead: bool,
    arg_index: Option<usize>,
    has_spread: bool,
}

impl<'a> Parser<'a> {
    pub(super) fn visit_call_expr(&mut self, mut expr: Expr<'a>, mut input: ExprIn<'a>) -> (Expr<'a>, ExprOut<'a>) {
        let mut stack = Vec::new();
        let mut pending = None;
        'descend: loop {
            let loc = expr.loc;
            let (mut child, mut out) = match expr.data {
                E::EDot(_) | E::EIndex(_) => match self.prepare_property_chain(expr, input) {
                    Ok((target, target_in, parent)) => {
                        if let Some(outer) = pending.replace(CallFrame::Property(parent, input)) {
                            stack.push(outer);
                        }
                        expr = target;
                        input = target_in;
                        continue;
                    }
                    Err(result) => result,
                },
                E::EImportCall(mut e) => {
                    expr = e.expr.take();
                    let frame = CallFrame::Import {
                        loc,
                        e,
                        is_await_target: input.is_await_target,
                        is_then_catch_target: input.is_then_catch_target && self.then_catch_chain.has_catch,
                        visiting_options: false,
                    };
                    if let Some(outer) = pending.replace(frame) {
                        stack.push(outer);
                    }
                    input = ExprIn::default();
                    continue;
                }
                E::ECall(mut e) => {
                    // Track ".then().catch()" chains
                    self.then_catch_chain = ThenCatchChain {
                        has_multiple_args: e.args.len() >= 2,
                        has_catch: input.is_then_catch_target && self.then_catch_chain.has_catch,
                        catch_loc: self.then_catch_chain.catch_loc,
                    };
                    if self.then_catch_chain.has_multiple_args {
                        self.then_catch_chain.catch_loc = e.args[1].loc;
                    }

                    let was_identifier_before_visit = matches!(e.target.data, E::EIdentifier(_));
                    let is_parenthesized_optional_chain = e.optional_chain == OptionalChainNone
                        && match &e.target.data {
                            E::EDot(t) => t.optional_chain != OptionalChainNone,
                            E::EIndex(t) => t.optional_chain != OptionalChainNone,
                            _ => false,
                        };
                    let target_in = ExprIn {
                        is_call_target: true,
                        is_then_catch_target: true,
                        has_chain_parent: e.optional_chain == OptionalChainContinue,

                        // Signal to our child if this is an ECall at the start of an optional
                        // chain. If so, the child will need to stash the "this" context for us
                        // that we need for the ".call(this, ...args)".
                        store_this_arg_for_parent_optional_chain: e.optional_chain == OptionalChainStart
                            || is_parenthesized_optional_chain,
                        ..Default::default()
                    };
                    expr = e.target.take();
                    let frame = CallFrame::Call(CallVisitor {
                        loc,
                        e,
                        input,
                        was_identifier_before_visit,
                        is_parenthesized_optional_chain,
                        out: ExprOut::default(),
                        old_is_control_flow_dead: false,
                        arg_index: None,
                        has_spread: false,
                    });
                    if let Some(outer) = pending.replace(frame) {
                        stack.push(outer);
                    }
                    input = target_in;
                    continue;
                }
                E::ENew(mut e) => {
                    expr = e.target.take();
                    if let Some(outer) = pending.replace(CallFrame::New { loc, e, arg_index: None, has_spread: false })
                    {
                        stack.push(outer);
                    }
                    input = ExprIn::default();
                    continue;
                }
                _ => self.visit_expr_in_out(expr, input),
            };

            while let Some(frame) = pending.take() {
                (child, out) = match frame {
                    CallFrame::Property(parent, parent_in) => self.finish_property_chain(parent, parent_in, child, out),
                    CallFrame::Import { loc, mut e, is_await_target, is_then_catch_target, visiting_options } => {
                        if visiting_options {
                            e.options_or_nil = Some(child);
                        } else {
                            e.expr = child;
                            if let Some(options) = e.options_or_nil.take() {
                                expr = options;
                                input = ExprIn::default();
                                pending = Some(CallFrame::Import {
                                    loc,
                                    e,
                                    is_await_target,
                                    is_then_catch_target,
                                    visiting_options: true,
                                });
                                continue 'descend;
                            }
                        }
                        (self.finish_import_call(loc, e, is_await_target, is_then_catch_target), ExprOut::default())
                    }
                    CallFrame::Call(mut v) => {
                        let next = if let Some(i) = v.arg_index {
                            v.has_spread |= matches!(child.data, E::ESpread(_));
                            v.e.args[i] = child;
                            i + 1
                        } else {
                            v.e.target = child;
                            self.warn_about_import_namespace_call(&v.e.target, ImportNamespaceCallKind::ExprKindCall);

                            // Automatically mark immediately-invoked function expressions for eager compilation
                            if let E::EFunction(f) = &mut v.e.target.data {
                                f.is_parenthesized = true;
                            }
                            v.old_is_control_flow_dead = self.is_control_flow_dead;
                            // If we're removing this call, don't count any arguments as symbol uses
                            if out.call_must_be_replaced_with_undefined {
                                if is_property_access(&v.e.target) {
                                    self.is_control_flow_dead = true;
                                } else {
                                    out.call_must_be_replaced_with_undefined = false;
                                }
                            }
                            v.out = out;
                            0
                        };

                        // Visit the arguments
                        if next < v.e.args.len() {
                            expr = v.e.args[next].take();
                            input = ExprIn::default();
                            v.arg_index = Some(next);
                            pending = Some(CallFrame::Call(v));
                            continue 'descend;
                        }
                        self.finish_call(v)
                    }
                    CallFrame::New { loc, mut e, arg_index, mut has_spread } => {
                        let next = if let Some(i) = arg_index {
                            has_spread |= matches!(child.data, E::ESpread(_));
                            e.args[i] = child;
                            i + 1
                        } else {
                            e.target = child;
                            self.warn_about_import_namespace_call(&e.target, ImportNamespaceCallKind::ExprKindNew);
                            0
                        };
                        if next < e.args.len() {
                            expr = e.args[next].take();
                            input = ExprIn::default();
                            pending = Some(CallFrame::New { loc, e, arg_index: Some(next), has_spread });
                            continue 'descend;
                        }

                        // "new foo(1, ...[2, 3], 4)" => "new foo(1, 2, 3, 4)"
                        if self.options.minify_syntax && has_spread {
                            e.args = inline_spreads_of_array_literals(self.alloc, std::mem::take(&mut e.args));
                        }
                        self.maybe_mark_known_global_constructor_as_pure(&mut e);
                        (Expr { loc, data: E::ENew(e) }, ExprOut::default())
                    }
                };
                pending = stack.pop();
            }
            return (child, out);
        }
    }

    fn finish_call(&mut self, v: CallVisitor<'a>) -> (Expr<'a>, ExprOut<'a>) {
        let CallVisitor {
            loc,
            mut e,
            input,
            was_identifier_before_visit,
            is_parenthesized_optional_chain,
            out,
            old_is_control_flow_dead,
            has_spread,
            ..
        } = v;

        // Mark side-effect free IIFEs with "/* @__PURE__ */"
        if !e.can_be_unwrapped_if_unused {
            e.can_be_unwrapped_if_unused = match &e.target.data {
                E::EArrow(target) => !target.is_async && self.iife_can_be_removed_if_unused(&target.args, &target.body),
                E::EFunction(target) => {
                    !target.r#fn.is_async
                        && !target.r#fn.is_generator
                        && self.iife_can_be_removed_if_unused(&target.r#fn.args, &target.r#fn.body)
                }
                _ => false,
            };
        }

        // Our hack for reading Yarn PnP files is implemented here:
        if !cfg!(feature = "wasm-slim") && self.options.decode_hydrate_runtime_state_yarn_pnp {
            if let E::EIdentifier(id) = &e.target.data {
                if self.symbols[id.r#ref.inner_index as usize].original_name == b"hydrateRuntimeState"
                    && !e.args.is_empty()
                {
                    match &e.args[0].data {
                        E::EObject(_) => {
                            // "hydrateRuntimeState(<object literal>)"
                            if crate::is_valid_json(&e.args[0]) {
                                // Note: Go keeps this argument in both the call and the manifest.
                                self.manifest_for_yarn_pnp = e.args[0].clone_in(self.alloc);
                            }
                        }
                        E::ECall(arg) if arg.args.len() == 1 => {
                            // "hydrateRuntimeState(JSON.parse(<something>))"
                            if let E::EDot(dot) = &arg.target.data {
                                if dot.name == "parse" && self.is_unbound_call_target(&dot.target, b"JSON") {
                                    let arg = &arg.args[0];
                                    let text = match &arg.data {
                                        // "hydrateRuntimeState(JSON.parse(<string literal>))"
                                        E::EString(a) => Some((arg.loc, a.value)),
                                        // "hydrateRuntimeState(JSON.parse(<identifier>))"
                                        E::EIdentifier(a) => self
                                            .string_locals_for_yarn_pnp
                                            .get(&a.r#ref)
                                            .map(|data| (data.loc, data.value)),
                                        _ => None,
                                    };
                                    if let Some((loc, value)) = text {
                                        let source = Source {
                                            key_path: self.source.key_path.clone(),
                                            contents: helpers::utf16_to_string(value).into(),
                                            ..Default::default()
                                        };
                                        let table = logger::generate_string_in_js_table(
                                            &self.source.contents,
                                            loc,
                                            &source.contents,
                                        );
                                        let log = logger::new_string_in_js_log(
                                            self.log.clone(),
                                            self.tracker.clone(),
                                            table.clone(),
                                        );
                                        self.manifest_for_yarn_pnp =
                                            crate::parse_json(self.alloc, log, &source, Default::default()).0;
                                        remap_expr_locs_in_json(&mut self.manifest_for_yarn_pnp, &table);
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        // Stop now if this call must be removed
        if out.call_must_be_replaced_with_undefined {
            self.is_control_flow_dead = old_is_control_flow_dead;
            // Note: A discarded argument may itself be a deeply nested call chain.
            binary::discard_expr(Expr { loc, data: E::ECall(e) });
            return (Expr { loc, data: E::EUndefined(EUndefined) }, ExprOut::default());
        }

        if self.options.minify_syntax {
            // "foo(1, ...[2, 3], 4)" => "foo(1, 2, 3, 4)"
            if has_spread {
                e.args = inline_spreads_of_array_literals(self.alloc, std::mem::take(&mut e.args));
            }

            // "(() => x)()" => "x"
            if let Some(value) = self.maybe_inline_iife(loc, &mut e) {
                return (value, ExprOut::default());
            }
        }

        {
            let e = &mut *e;
            let alloc = self.alloc;
            let done = |data| (Expr { loc, data }, ExprOut::default());
            match &mut e.target.data {
                E::EImportIdentifier(t) => {
                    // If this function is inlined, allow it to be tree-shaken
                    if self.options.minify_syntax && !self.is_control_flow_dead {
                        self.convert_symbol_use_to_call(t.r#ref, e.args.len() == 1 && !has_spread);
                    }
                }

                E::EIdentifier(t) => {
                    // Detect if this is a direct eval. Note that "(1 ? eval : 0)(x)" will
                    // become "eval(x)" after we visit the target due to dead code elimination,
                    // but that doesn't mean it should become a direct eval.
                    //
                    // Note that "eval?.(x)" is considered an indirect eval. There was debate
                    // about this after everyone implemented it as a direct eval, but the
                    // language committee said it was indirect and everyone had to change it:
                    // https://github.com/tc39/ecma262/issues/2062.
                    if e.optional_chain == OptionalChainNone {
                        let symbol = &self.symbols[t.r#ref.inner_index as usize];
                        if was_identifier_before_visit && symbol.original_name == b"eval" {
                            e.kind = DirectEval;

                            // Pessimistically assume that if this looks like a CommonJS module
                            // (e.g. no "export" keywords), a direct call to "eval" means that
                            // code could potentially access "module" or "exports".
                            if self.is_bundle_mode() && !self.is_file_considered_to_have_esm_exports {
                                self.record_usage(self.module_ref);
                                self.record_usage(self.exports_ref);
                            }

                            // Mark this scope and all parent scopes as containing a direct eval.
                            // This will prevent us from renaming any symbols.
                            let mut s = Some(self.current_scope);
                            while let Some(id) = s {
                                self.scopes[id].contains_direct_eval = true;
                                s = self.scopes[id].parent;
                            }

                            // Warn when direct eval is used in an ESM file. There is no way we
                            // can guarantee that this will work correctly for top-level imported
                            // and exported symbols due to scope hoisting. Except don't warn when
                            // this code is in a 3rd-party library because there's nothing people
                            // will be able to do about the warning.
                            if !cfg!(feature = "wasm-slim") {
                                let text = "Using direct eval with a bundler is not recommended and may cause problems";
                                let kind = if self.is_bundle_mode()
                                    && self.is_file_considered_esm
                                    && !self.suppress_warnings_about_weird_code
                                {
                                    logger::Warning
                                } else {
                                    logger::Debug
                                };
                                self.log.add_id_with_notes(logger::MSG_ID_JS_DIRECT_EVAL, kind, Some(&mut self.tracker),
                                    js_lexer::range_of_identifier(self.source, e.target.loc), text,
                                    vec![logger::MsgData {
                                        text: "You can read more about direct eval and bundling here: https://esbuild.github.io/link/direct-eval".into(),
                                        ..Default::default()
                                    }]);
                            }
                        } else if symbol.flags.has(ast::CALL_CAN_BE_UNWRAPPED_IF_UNUSED) {
                            // Automatically add a "/* @__PURE__ */" comment to file-local calls
                            // of functions declared with a "/* @__NO_SIDE_EFFECTS__ */" comment
                            t.call_can_be_unwrapped_if_unused = true;
                        }
                    }

                    // Handle certain special cases
                    if e.args.len() <= 1 && !has_spread {
                        let symbol = &self.symbols[t.r#ref.inner_index as usize];
                        if symbol.kind == ast::SymbolUnbound {
                            // Calling the "Symbol()" constructor with a primitive will never throw
                            if symbol.original_name == b"Symbol"
                                && (e.args.is_empty() || known_primitive_type(&e.args[0].data) != PrimitiveUnknown)
                            {
                                e.can_be_unwrapped_if_unused = true;
                            }

                            // Optimize references to global constructors
                            if self.options.minify_syntax && t.can_be_removed_if_unused {
                                // Note: We construct expressions at "loc" so that the
                                // source map position for the constructor is preserved.
                                match symbol.original_name {
                                    b"Boolean" => {
                                        if e.args.is_empty() {
                                            return done(E::EBoolean(EBoolean { value: false }));
                                        }
                                        let value = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                                            .simplify_boolean_expr(alloc, e.args[0].take());
                                        let expr = Expr {
                                            loc,
                                            data: E::EUnary(alloc.new_box(EUnary {
                                                value,
                                                op: UnOpNot,
                                                ..Default::default()
                                            })),
                                        };
                                        return (not(alloc, expr), ExprOut::default());
                                    }
                                    b"Number" => {
                                        if e.args.is_empty() {
                                            return done(E::ENumber(ENumber { value: 0.0 }));
                                        }
                                        let arg = &mut e.args[0];
                                        match known_primitive_type(&arg.data) {
                                            PrimitiveNumber => return (arg.take(), ExprOut::default()),
                                            PrimitiveUndefined | // NaN
                                            PrimitiveNull |      // 0
                                            PrimitiveBoolean |   // 0 or 1
                                            PrimitiveString => { // StringToNumber
                                                if let Some(value) = to_number_without_side_effects(&arg.data) {
                                                    return done(E::ENumber(ENumber { value }));
                                                }
                                                return done(E::EUnary(alloc.new_box(EUnary {
                                                    value: arg.take(), op: UnOpPos, ..Default::default()
                                                })));
                                            }
                                            _ => {}
                                        }
                                    }
                                    b"String" => {
                                        if e.args.is_empty() {
                                            return done(E::EString(alloc.new_box(EString::default())));
                                        }
                                        if known_primitive_type(&e.args[0].data) == PrimitiveString {
                                            return (e.args[0].take(), ExprOut::default());
                                        }
                                    }
                                    b"BigInt"
                                        if e.args.len() == 1
                                            && known_primitive_type(&e.args[0].data) == PrimitiveBigInt =>
                                    {
                                        return (e.args[0].take(), ExprOut::default());
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }

                    // Copy the call side effect flag over if this is a known target
                    if t.call_can_be_unwrapped_if_unused {
                        e.can_be_unwrapped_if_unused = true;
                    }

                    // If this function is inlined, allow it to be tree-shaken
                    if self.options.minify_syntax && !self.is_control_flow_dead {
                        self.convert_symbol_use_to_call(t.r#ref, e.args.len() == 1 && !has_spread);
                    }
                }

                E::EDot(t) => {
                    if e.args.len() == 1 {
                        match t.name {
                            "resolve" => {
                                // Recognize "require.resolve()" calls
                                if t.optional_chain == OptionalChainNone
                                    && !self.is_pass_through_mode()
                                    && matches!(&t.target.data, E::EIdentifier(id) if id.r#ref == self.require_ref)
                                {
                                    self.ignore_usage(self.require_ref);
                                    // Note: Go tests the original argument, not the individual
                                    // branches supplied to the callback for a conditional.
                                    let string = match &e.args[0].data {
                                        E::EString(s) => Some((s.value, e.args[0].loc)),
                                        _ => None,
                                    };
                                    let value = self.maybe_transpose_if_expr_chain(e.args[0].take(), |p, arg| {
                                        if let Some((text, string_loc)) = string {
                                            // Ignore calls to require.resolve() if the control flow is provably
                                            // dead here. We don't want to spend time scanning the required files
                                            // if they will never be used.
                                            if p.is_control_flow_dead {
                                                return Expr { loc, data: E::ENull(ENull) };
                                            }
                                            let import_record_index = p.add_import_record(
                                                ast::ImportRequireResolve,
                                                ast::EvaluationPhase,
                                                p.source.range_of_string(string_loc),
                                                helpers::utf16_to_string(text),
                                                None,
                                                Default::default(),
                                            );
                                            if p.fn_or_arrow_data_visit.try_body_count != 0 {
                                                let record = &mut p.import_records[import_record_index as usize];
                                                record.flags |= ast::HANDLES_IMPORT_ERRORS;
                                                record.error_handler_loc = p.fn_or_arrow_data_visit.try_catch_loc;
                                            }
                                            p.current_part
                                                .as_mut()
                                                .unwrap()
                                                .import_record_indices
                                                .push(import_record_index);

                                            // Create a new expression to represent the operation
                                            return Expr {
                                                loc,
                                                data: E::ERequireResolveString(alloc.new_box(ERequireResolveString {
                                                    import_record_index,
                                                    close_paren_loc: e.close_paren_loc,
                                                })),
                                            };
                                        }

                                        // Otherwise just return a clone of the "require.resolve()" call
                                        Expr {
                                            loc,
                                            data: E::ECall(alloc.new_box(ECall {
                                                target: Expr {
                                                    loc: e.target.loc,
                                                    data: E::EDot(alloc.new_box(EDot {
                                                        target: p.value_to_substitute_for_require(t.target.loc),
                                                        name: t.name,
                                                        name_loc: t.name_loc,
                                                        ..Default::default()
                                                    })),
                                                },
                                                args: alloc.vec_from_iter([arg]),
                                                kind: e.kind,
                                                close_paren_loc: e.close_paren_loc,
                                                ..Default::default()
                                            })),
                                        }
                                    });
                                    return (value, ExprOut::default());
                                }
                            }
                            // Calling "Symbol.for()" with a primitive will never throw
                            "for" if self.is_unbound_call_target(&t.target, b"Symbol") => {
                                if known_primitive_type(&e.args[0].data) != PrimitiveUnknown {
                                    e.can_be_unwrapped_if_unused = true;
                                }
                            }
                            // Recognize "Object.create()" calls
                            "create" if self.is_unbound_call_target(&t.target, b"Object") => {
                                // Mark "Object.create(null)" and "Object.create({})" as pure
                                if matches!(e.args[0].data, E::ENull(_) | E::EObject(_)) {
                                    e.can_be_unwrapped_if_unused = true;
                                }
                            }
                            // Recognize "RegExp.escape()" calls
                            "escape" if self.is_unbound_call_target(&t.target, b"RegExp") => {
                                // Mark "RegExp.escape" with a string literal as pure
                                if known_primitive_type(&e.args[0].data) == PrimitiveString {
                                    e.can_be_unwrapped_if_unused = true;
                                }
                            }
                            _ => {}
                        }
                    }

                    if self.options.minify_syntax {
                        let string = |value: &[u16]| {
                            done(E::EString(alloc.new_box(EString { value: alloc.slice(value), ..Default::default() })))
                        };
                        match t.name {
                            "charCodeAt" => {
                                // Recognize "'string'.charCodeAt()" calls
                                if let E::EString(s) = &t.target.data {
                                    let index = match &e.args[..] {
                                        [] => Some(0),
                                        [Expr { data: E::ENumber(num), .. }]
                                            if num.value == num.value.trunc()
                                                && num.value.abs() <= 0x7FFF_FFFF as f64 =>
                                        {
                                            Some(num.value as isize)
                                        }
                                        _ => None,
                                    };
                                    if let Some(index) = index {
                                        let value = if index >= 0 && (index as usize) < s.value.len() {
                                            f64::from(s.value[index as usize])
                                        } else {
                                            go_std::math::NAN
                                        };
                                        return done(E::ENumber(ENumber { value }));
                                    }
                                }
                            }
                            // Recognize "String.fromCharCode()" calls
                            "fromCharCode" if self.is_unbound_call_target(&t.target, b"String") => {
                                let mut char_codes = Vec::with_capacity(e.args.len());
                                for arg in &e.args {
                                    let Some(arg) = to_number_without_side_effects(&arg.data) else { break };
                                    char_codes.push(to_int32(arg) as u16);
                                }
                                if char_codes.len() == e.args.len() {
                                    return string(&char_codes);
                                }
                            }
                            "toString" => match &t.target.data {
                                E::ENumber(target) => {
                                    let radix = match &e.args[..] {
                                        [] => 10,
                                        [Expr { data: E::ENumber(num), .. }]
                                            if num.value == num.value.trunc() && (2.0..=36.0).contains(&num.value) =>
                                        {
                                            num.value as isize
                                        }
                                        _ => 0,
                                    };
                                    if radix != 0 {
                                        if let Some(s) = try_to_string_on_number_safely(target.value, radix) {
                                            return string(&helpers::string_to_utf16(s.as_bytes()));
                                        }
                                    }
                                }
                                E::ERegExp(target) if e.args.is_empty() => {
                                    return string(&helpers::string_to_utf16(target.value));
                                }
                                E::EBoolean(target) if e.args.is_empty() => {
                                    return string(&helpers::string_to_utf16(if target.value {
                                        b"true"
                                    } else {
                                        b"false"
                                    }));
                                }
                                E::EString(_) if e.args.is_empty() => return (t.target.take(), ExprOut::default()),
                                _ => {}
                            },
                            _ => {}
                        }
                    }

                    // Copy the call side effect flag over if this is a known target
                    if t.call_can_be_unwrapped_if_unused {
                        e.can_be_unwrapped_if_unused = true;
                    }
                }
                E::EIndex(t) => {
                    // Copy the call side effect flag over if this is a known target
                    if t.call_can_be_unwrapped_if_unused {
                        e.can_be_unwrapped_if_unused = true;
                    }
                }
                E::ESuper(_) => {
                    // If we're shimming "super()" calls, replace this call with "__super()"
                    if self.super_ctor_ref != ast::INVALID_REF {
                        self.record_usage(self.super_ctor_ref);
                        e.target.data = E::EIdentifier(
                            alloc.new_box(EIdentifier { r#ref: self.super_ctor_ref, ..Default::default() }),
                        );
                    }
                }
                _ => {}
            }
        }

        // Handle parenthesized optional chains
        if is_parenthesized_optional_chain && out.this_arg_func.is_some() && out.this_arg_wrap_func.is_some() {
            return (self.lower_parenthesized_optional_chain(loc, e, out), ExprOut::default());
        }

        // Lower optional chaining if we're the top of the chain
        let contains_optional_chain = e.optional_chain == OptionalChainStart
            || (e.optional_chain == OptionalChainContinue && out.child_contains_optional_chain);
        if contains_optional_chain && !input.has_chain_parent {
            return self.lower_optional_chain(Expr { loc, data: E::ECall(e) }, input, out);
        }

        // If this is a plain call expression (instead of an optional chain), lower
        // private member access in the call target now if there is one
        if !contains_optional_chain {
            if let Some((target, loc, private)) = self.extract_private_index(&mut e.target) {
                // "foo.#bar(123)" => "__privateGet(_a = foo, #bar).call(_a, 123)"
                let target_loc = target.loc;
                let mut captured = self.capture_value_with_possible_side_effects(
                    target_loc,
                    2,
                    target,
                    CaptureValueMode::ValueCouldBeMutated,
                );
                let first = captured.value(self);
                let get = self.lower_private_get(first, loc, &private);
                let second = captured.value(self);
                e.args.insert(self.alloc, 0, second);
                return (
                    captured.wrap(
                        self.alloc,
                        Some(Expr {
                            loc: target_loc,
                            data: E::ECall(self.alloc.new_box(ECall {
                                target: Expr {
                                    loc: target_loc,
                                    data: E::EDot(self.alloc.new_box(EDot {
                                        target: get,
                                        name: "call",
                                        name_loc: target_loc,
                                        ..Default::default()
                                    })),
                                },
                                args: std::mem::take(&mut e.args),
                                can_be_unwrapped_if_unused: e.can_be_unwrapped_if_unused,
                                kind: TargetWasOriginallyPropertyAccess,
                                ..Default::default()
                            })),
                        }),
                    ),
                    ExprOut::default(),
                );
            }
            self.maybe_lower_super_property_get_inside_call(&mut e);
        }

        // Track calls to require() so we can use them while bundling
        if !self.is_pass_through_mode()
            && e.optional_chain == OptionalChainNone
            && matches!(&e.target.data, E::EIdentifier(id) if id.r#ref == self.require_ref)
        {
            // Heuristic: omit warnings inside try/catch blocks because presumably
            // the try/catch statement is there to handle the potential run-time
            // error from the unbundled require() call failing.
            let omit_warnings = self.fn_or_arrow_data_visit.try_body_count != 0;

            // There must be one argument
            if e.args.len() == 1 {
                self.ignore_usage(self.require_ref);
                let value = self.maybe_transpose_if_expr_chain(e.args[0].take(), |p, arg| {
                    // The argument must be a string
                    if let E::EString(s) = &arg.data {
                        // Ignore calls to require() if the control flow is provably dead here.
                        // We don't want to spend time scanning the required files if they will
                        // never be used.
                        if p.is_control_flow_dead {
                            return Expr { loc, data: E::ENull(ENull) };
                        }
                        let import_record_index = p.add_import_record(
                            ast::ImportRequire,
                            ast::EvaluationPhase,
                            p.source.range_of_string(arg.loc),
                            helpers::utf16_to_string(s.value),
                            None,
                            Default::default(),
                        );
                        if p.fn_or_arrow_data_visit.try_body_count != 0 {
                            let record = &mut p.import_records[import_record_index as usize];
                            record.flags |= ast::HANDLES_IMPORT_ERRORS;
                            record.error_handler_loc = p.fn_or_arrow_data_visit.try_catch_loc;
                        }
                        p.current_part.as_mut().unwrap().import_record_indices.push(import_record_index);

                        // Currently "require" is not converted into "import" for ESM
                        if !cfg!(feature = "wasm-slim")
                            && !p.is_bundle_mode()
                            && p.options.output_format == config::FormatESModule
                            && !omit_warnings
                        {
                            let r = js_lexer::range_of_identifier(p.source, e.target.loc);
                            p.log.add_id(
                                logger::MSG_ID_JS_UNSUPPORTED_REQUIRE_CALL,
                                logger::Warning,
                                Some(&mut p.tracker),
                                r,
                                "Converting \"require\" to \"esm\" is currently not supported",
                            );
                        }

                        // Create a new expression to represent the operation
                        return Expr {
                            loc,
                            data: E::ERequireString(
                                p.alloc.new_box(ERequireString {
                                    import_record_index,
                                    close_paren_loc: e.close_paren_loc,
                                }),
                            ),
                        };
                    }

                    // Handle glob patterns
                    if p.is_bundle_mode() {
                        if let Some(value) =
                            p.handle_glob_pattern(&arg, ast::ImportRequire, ast::EvaluationPhase, "globRequire", None)
                        {
                            return value;
                        }
                    }

                    // Use a debug log so people can see this if they want to
                    if !cfg!(feature = "wasm-slim") {
                        let r = js_lexer::range_of_identifier(p.source, e.target.loc);
                        p.log.add_id(
                            logger::MSG_ID_JS_UNSUPPORTED_REQUIRE_CALL,
                            logger::Debug,
                            Some(&mut p.tracker),
                            r,
                            "This call to \"require\" will not be bundled because the argument is not a string literal",
                        );
                    }

                    // Otherwise just return a clone of the "require()" call
                    Expr {
                        loc,
                        data: E::ECall(p.alloc.new_box(ECall {
                            target: p.value_to_substitute_for_require(e.target.loc),
                            args: p.alloc.vec_from_iter([arg]),
                            close_paren_loc: e.close_paren_loc,
                            ..Default::default()
                        })),
                    }
                });
                return (value, ExprOut::default());
            }

            // Use a debug log so people can see this if they want to
            if !cfg!(feature = "wasm-slim") {
                let r = js_lexer::range_of_identifier(self.source, e.target.loc);
                self.log.add_id_with_notes(
                    logger::MSG_ID_JS_UNSUPPORTED_REQUIRE_CALL,
                    logger::Debug,
                    Some(&mut self.tracker),
                    r,
                    format!("This call to \"require\" will not be bundled because it has {} arguments", e.args.len()),
                    vec![logger::MsgData {
                        text: "To be bundled by esbuild, a \"require\" call must have exactly 1 argument.".into(),
                        ..Default::default()
                    }],
                );
            }
            return (
                Expr {
                    loc,
                    data: E::ECall(self.alloc.new_box(ECall {
                        target: self.value_to_substitute_for_require(e.target.loc),
                        args: std::mem::take(&mut e.args),
                        close_paren_loc: e.close_paren_loc,
                        ..Default::default()
                    })),
                },
                ExprOut::default(),
            );
        }

        let mut out = ExprOut {
            child_contains_optional_chain: contains_optional_chain,
            this_arg_func: out.this_arg_func,
            this_arg_wrap_func: out.this_arg_wrap_func,
            ..Default::default()
        };
        if !input.has_chain_parent {
            out.this_arg_func = None;
            out.this_arg_wrap_func = None;
        }
        (Expr { loc, data: E::ECall(e) }, out)
    }

    fn is_unbound_call_target(&self, target: &Expr<'_>, name: &[u8]) -> bool {
        if let E::EIdentifier(id) = &target.data {
            let symbol = &self.symbols[id.r#ref.inner_index as usize];
            return symbol.kind == ast::SymbolUnbound && symbol.original_name == name;
        }
        false
    }
}
