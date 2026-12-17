//! Property access and the EUnary through EObject cases in js_parser.go.

use super::*;
use go_std::strconv::quote;

impl<'a> Parser<'a> {
    // Note: The target is only consumed on success. Pass the namespace metadata
    // along with the expression instead of comparing Go interface pointers.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn maybe_rewrite_property_access(
        &mut self,
        loc: Loc,
        assign_target: AssignTarget,
        is_delete_target: bool,
        target: &mut Expr<'a>,
        name: &'a [u8],
        name_loc: Loc,
        is_call_target: bool,
        is_template_tag: bool,
        prefer_quoted_key: bool,
        ts_namespace: &mut Option<TSNamespaceMemberData<'a>>,
    ) -> Option<Expr<'a>> {
        let target_namespace = ts_namespace.take();
        if let E::EIdentifier(id) = &target.data {
            // Rewrite property accesses on explicit namespace imports as an identifier.
            // This lets us replace them easily in the printer to rebind them to
            // something else without paying the cost of a whole-tree traversal during
            // module linking just to rewrite these EDot expressions.
            if self.options.mode == config::ModeBundle {
                if let Some(import_items) = self.import_items_for_namespace.get(&id.r#ref) {
                    // Cache translation so each property access resolves to the same import
                    let text = std::str::from_utf8(name).ok();
                    let item = if let Some(&item) = text.and_then(|key| import_items.entries.get(key)) {
                        item
                    } else {
                        // Replace non-default imports with "undefined" for JSON import assertions
                        let record = &self.import_records[import_items.import_record_index as usize];
                        if record.flags.has(ast::ASSERT_TYPE_JSON) && name != b"default" {
                            let kind =
                                if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                            // Note: The diagnostic helper takes a UTF-8 identifier. Quote
                            // the original bytes in the note for a lone surrogate too.
                            let mut notes = self.notes_for_assert_type_json(&record.clone(), text.unwrap_or(""));
                            if text.is_none() {
                                notes[1].text = format!(
                                    "You can either keep the import assertion and only use the \"default\" import, \
                                     or you can remove the import assertion and use the {} import.",
                                    quote(name),
                                );
                            }
                            self.log.add_id_with_notes(
                                logger::MSG_ID_JS_ASSERT_TYPE_JSON,
                                kind,
                                Some(&mut self.tracker),
                                js_lexer::range_of_identifier(self.source, name_loc),
                                format!("Non-default import {} is undefined with a JSON import assertion", quote(name)),
                                notes,
                            );
                            self.ignore_usage(id.r#ref);
                            return Some(Expr { loc, data: E::EUndefined(EUndefined) });
                        }

                        if let Some(text) = text {
                            // Generate a new import item symbol in the module scope
                            let item = ast::LocRef { loc: name_loc, r#ref: self.new_symbol(ast::SymbolImport, name) };
                            self.scopes[self.module_scope].generated.push(item.r#ref);

                            // Link the namespace import and the import item together
                            self.import_items_for_namespace.get_mut(&id.r#ref).unwrap().entries.insert(text, item);
                            self.is_import_item.insert(item.r#ref, true);

                            let symbol = &mut self.symbols[item.r#ref.inner_index as usize];
                            if self.options.mode == config::ModePassThrough {
                                // Make sure the printer prints this as a property access
                                symbol.namespace_alias =
                                    Some(Box::new(ast::NamespaceAlias { namespace_ref: id.r#ref, alias: text }));
                            } else {
                                // Mark this as generated in case it's missing. We don't want to
                                // generate errors for missing import items that are automatically
                                // generated.
                                symbol.import_item_status = ast::ImportItemGenerated;
                            }
                            item
                        } else {
                            self.non_utf8_namespace_import(name_loc, id.r#ref, name)
                        }
                    };

                    // Undo the usage count for the namespace itself. This is used later
                    // to detect whether the namespace symbol has ever been "captured"
                    // or whether it has just been used to read properties off of.
                    //
                    // The benefit of doing this is that if both this module and the
                    // imported module end up in the same module group and the namespace
                    // symbol has never been captured, then we don't need to generate
                    // any code for the namespace at all.
                    self.ignore_usage(id.r#ref);

                    // Track how many times we've referenced this symbol
                    self.record_usage(item.r#ref);
                    return Some(self.handle_identifier(
                        name_loc,
                        self.alloc.new_box(EIdentifier { r#ref: item.r#ref, ..Default::default() }),
                        IdentifierOpts {
                            assign_target,
                            is_call_target,
                            is_delete_target,
                            prefer_quoted_key,
                            // If this expression is used as the target of a call expression, make
                            // sure the value of "this" is preserved.
                            was_originally_identifier: false,
                            ..Default::default()
                        },
                    ));
                }

                // Rewrite "module.require()" to "require()" for Webpack compatibility.
                // See https://github.com/webpack/webpack/pull/7750 for more info.
                if is_call_target && id.r#ref == self.module_ref && name == b"require" {
                    self.ignore_usage(self.module_ref);

                    // This uses "require" instead of a reference to our "__require"
                    // function so that the code coming up that detects calls to
                    // "require" will recognize it.
                    self.record_usage(self.require_ref);
                    return Some(Expr {
                        loc: name_loc,
                        data: E::EIdentifier(
                            self.alloc.new_box(EIdentifier { r#ref: self.require_ref, ..Default::default() }),
                        ),
                    });
                }
            }
        }

        // Attempt to simplify statically-determined object literal property accesses
        if !is_call_target && !is_template_tag && self.options.minify_syntax && assign_target == AssignTargetNone {
            if let E::EObject(object) = &mut target.data {
                let mut replace = None;
                let mut has_proto_null = false;
                let mut is_unsafe = false;
                let is_unbound = |r| (self.ast_helpers)(&self.symbols, r);
                let ast_helpers = make_helper_context(&is_unbound);

                // Check that doing this is safe
                for (i, prop) in object.properties.iter().enumerate() {
                    // "{ ...a }.a" must be preserved
                    // "new ({ a() {} }.a)" must throw
                    // "{ get a() {} }.a" must be preserved
                    // "{ set a(b) {} }.a = 1" must be preserved
                    // "{ a: 1, [String.fromCharCode(97)]: 2 }.a" must be 2
                    if prop.kind == PropertySpread
                        || prop.flags.has(PROPERTY_IS_COMPUTED)
                        || prop.kind.is_method_definition()
                    {
                        is_unsafe = true;
                        break;
                    }

                    // Do not attempt to compare against numeric keys
                    let E::EString(key) = &prop.key.data else {
                        is_unsafe = true;
                        break;
                    };

                    // The "__proto__" key has special behavior
                    if helpers::utf16_equals_string(key.value, "__proto__")
                        && matches!(prop.value_or_nil.as_ref().map(|v| &v.data), Some(E::ENull(_)))
                    {
                        // Replacing "{__proto__: null}.a" with undefined should be safe
                        has_proto_null = true;
                    }

                    // This entire object literal must have no side effects
                    if prop.value_or_nil.as_ref().is_some_and(|value| !ast_helpers.expr_can_be_removed_if_unused(value))
                    {
                        is_unsafe = true;
                        break;
                    }

                    // Note that we need to take the last value if there are duplicate keys
                    if helpers::utf16_equals_string(key.value, name) {
                        replace = Some(i);
                    }
                }

                if !is_unsafe {
                    // If the key was found, return the value for that key. Note
                    // that "{__proto__: null}.__proto__" is undefined, not null.
                    if name != b"__proto__" {
                        if let Some(value) = replace.and_then(|i| object.properties[i].value_or_nil.take()) {
                            return Some(value);
                        }
                    }

                    // We can only return "undefined" when a key is missing if the prototype is null
                    if has_proto_null {
                        return Some(Expr { loc: target.loc, data: E::EUndefined(EUndefined) });
                    }
                }
            }
        }

        // Handle references to namespaces or namespace members
        if assign_target == AssignTargetNone && !is_delete_target {
            if let Some(TSNamespaceMemberData::TSNamespaceMemberNamespace(ns)) = target_namespace {
                if let Some(&member) = self.scopes[ns.exported_members].get(name) {
                    match member.data {
                        TSNamespaceMemberData::TSNamespaceMemberEnumNumber(m) => {
                            self.ignore_usage_of_identifier_in_dot_chain(target);
                            return Some(
                                self.wrap_inlined_enum(
                                    Expr { loc, data: E::ENumber(ENumber { value: m.value }) },
                                    name,
                                ),
                            );
                        }
                        TSNamespaceMemberData::TSNamespaceMemberEnumString(m) => {
                            self.ignore_usage_of_identifier_in_dot_chain(target);
                            let data = E::EString(self.alloc.new_box(EString { value: m.value, ..Default::default() }));
                            return Some(self.wrap_inlined_enum(Expr { loc, data }, name));
                        }
                        TSNamespaceMemberData::TSNamespaceMemberNamespace(_) => {
                            // If this isn't a constant, return a clone of this property access
                            // but with the namespace member data associated with it so that
                            // more property accesses off of this property access are recognized.
                            let data = if prefer_quoted_key || !is_identifier(name) {
                                E::EIndex(self.alloc.new_box(EIndex {
                                    target: target.take(),
                                    index: Expr {
                                        loc: name_loc,
                                        data: E::EString(self.alloc.new_box(EString {
                                            value: self.alloc.slice(&helpers::string_to_utf16(name)),
                                            ..Default::default()
                                        })),
                                    },
                                    ..Default::default()
                                }))
                            } else {
                                self.dot_or_mangled_prop_visit(
                                    target.take(),
                                    std::str::from_utf8(name).unwrap(),
                                    name_loc,
                                )
                            };
                            *ts_namespace = Some(member.data);
                            return Some(Expr { loc, data });
                        }
                        TSNamespaceMemberData::TSNamespaceMemberProperty(_) => {}
                    }
                }
            }
        }

        // Symbol uses due to a property access off of an imported symbol are tracked
        // specially. This lets us do tree shaking for cross-file TypeScript enums.
        if self.options.mode == config::ModeBundle && !self.is_control_flow_dead {
            if let E::EImportIdentifier(id) = &target.data {
                // Remove the normal symbol use
                let part = self.current_part.as_mut().unwrap();
                let usage = part.symbol_uses.entry(id.r#ref).or_default();
                usage.count_estimate = usage.count_estimate.wrapping_sub(1);
                if usage.count_estimate == 0 {
                    part.symbol_uses.remove(&id.r#ref);
                }

                // Add a special symbol use instead
                let properties = part.import_symbol_property_uses.entry(id.r#ref).or_default();
                let usage = properties.entry(name).or_default();
                usage.count_estimate = usage.count_estimate.wrapping_add(1);
            }
        }

        // Minify "foo".length
        if self.options.minify_syntax && assign_target == AssignTargetNone && name == b"length" {
            let value = match &target.data {
                E::EInlinedEnum(t) => &t.value.data,
                data => data,
            };
            if let E::EString(s) = value {
                return Some(Expr { loc, data: E::ENumber(ENumber { value: s.value.len() as f64 }) });
            }
        }

        None
    }
}

// Note: The call visitor suspends each dot/index node while visiting its
// target. This keeps mixed chains such as "a().b[c]().d" off the Rust stack.
type PropertyStep<'a> = Result<(Expr<'a>, ExprIn<'a>, Expr<'a>), (Expr<'a>, ExprOut<'a>)>;

impl<'a> Parser<'a> {
    // js_parser.go:14279 (EDot) and 14411 (EIndex).
    pub(super) fn prepare_property_chain(&mut self, mut expr: Expr<'a>, mut input: ExprIn<'a>) -> PropertyStep<'a> {
        let loc = expr.loc;
        loop {
            // Check both user-specified defines and known globals
            let index_name;
            let name = match &expr.data {
                E::EDot(e) => Some(e.name),
                E::EIndex(e) => match &e.index.data {
                    E::EString(index) => {
                        // Note: Define keys are UTF-8 so a lone surrogate cannot match one.
                        index_name = helpers::utf16_to_string_with_validation(index.value).ok();
                        index_name.as_deref()
                    }
                    _ => None,
                },
                _ => unreachable!(),
            };
            if let Some(defines) = self.options.defines.clone() {
                if let Some(defines) = name.and_then(|name| defines.dot_defines.get(name)) {
                    for define in defines {
                        if self.is_dot_or_index_define_match(&expr, &define.key_parts) {
                            // Substitute user-specified defines
                            if let Some(define_expr) = &define.define_expr {
                                let new = self.instantiate_define_expr(
                                    loc,
                                    define_expr,
                                    IdentifierOpts {
                                        assign_target: input.assign_target,
                                        is_call_target: input.is_call_target,
                                        is_delete_target: input.is_delete_target,
                                        ..Default::default()
                                    },
                                );
                                if input.assign_target == AssignTargetNone
                                    || define_value_can_be_used_in_assign_target(&new.data)
                                {
                                    // Note: We don't need to "ignoreRef" on the underlying identifier
                                    // because we have only parsed it but not visited it yet
                                    return Err((new, ExprOut::default()));
                                }
                                let len = match &expr.data {
                                    E::EDot(e) => {
                                        js_lexer::range_of_identifier(self.source, e.name_loc).end() - loc.start
                                    }
                                    E::EIndex(e) => {
                                        let after_index = Loc { start: self.source.range_of_string(e.index.loc).end() };
                                        let close_bracket = self.source.range_of_operator_after(after_index, "]");
                                        if close_bracket.len > 0 {
                                            close_bracket.end() - loc.start
                                        } else {
                                            0
                                        }
                                    }
                                    _ => unreachable!(),
                                };
                                self.log_assign_to_define(Range { loc, len }, "", Some(&expr));
                            }

                            // Copy the side effect flags over in case this expression is unused
                            let (can_remove, can_unwrap, is_symbol) = match &mut expr.data {
                                E::EDot(e) => {
                                    let e = &mut **e;
                                    (
                                        &mut e.can_be_removed_if_unused,
                                        &mut e.call_can_be_unwrapped_if_unused,
                                        &mut e.is_symbol_instance,
                                    )
                                }
                                E::EIndex(e) => {
                                    let e = &mut **e;
                                    (
                                        &mut e.can_be_removed_if_unused,
                                        &mut e.call_can_be_unwrapped_if_unused,
                                        &mut e.is_symbol_instance,
                                    )
                                }
                                _ => unreachable!(),
                            };
                            *can_remove |= define.flags.has(config::CAN_BE_REMOVED_IF_UNUSED);
                            *can_unwrap |= define.flags.has(config::CALL_CAN_BE_UNWRAPPED_IF_UNUSED)
                                && !self.options.ignore_dce_annotations;
                            *is_symbol |= define.flags.has(config::IS_SYMBOL_INSTANCE);
                            break;
                        }
                    }
                }
            }

            let mut child_in = ExprIn { is_dot_or_index_target: true, ..Default::default() };
            let target = match &expr.data {
                E::EDot(e) => {
                    // Check injected dot names
                    if let Some(names) = self.injected_dot_names.get(e.name) {
                        for i in 0..names.len() {
                            // Note: Copy just the parts slice and index so that symbol
                            // lookup can mutably borrow the parser.
                            let name = &self.injected_dot_names[e.name][i];
                            let name = InjectedDotName {
                                parts: name.parts.clone(),
                                injected_define_index: name.injected_define_index,
                            };
                            if self.is_dot_or_index_define_match(&expr, &name.parts) {
                                // Note: We don't need to "ignoreRef" on the underlying identifier
                                // because we have only parsed it but not visited it yet
                                return Err((
                                    self.instantiate_inject_dot_name(loc, &name, input.assign_target),
                                    ExprOut::default(),
                                ));
                            }
                        }
                    }

                    // Track ".then().catch()" chains
                    if input.is_call_target && input.is_then_catch_target {
                        if e.name == "catch" {
                            self.then_catch_chain =
                                ThenCatchChain { has_catch: true, catch_loc: e.name_loc, ..Default::default() };
                            child_in.is_then_catch_target = true;
                        } else if e.name == "then" {
                            self.then_catch_chain = ThenCatchChain {
                                has_catch: self.then_catch_chain.has_catch || self.then_catch_chain.has_multiple_args,
                                catch_loc: self.then_catch_chain.catch_loc,
                                ..Default::default()
                            };
                            child_in.is_then_catch_target = true;
                        }
                    }
                    child_in.has_chain_parent = e.optional_chain == OptionalChainContinue;
                    let E::EDot(e) = &mut expr.data else { unreachable!() };
                    e.target.take()
                }
                E::EIndex(e) => {
                    // "a['b']" => "a.b"
                    if self.options.minify_syntax {
                        if let E::EString(s) = &e.index.data {
                            if is_identifier_utf16(s.value) {
                                // Note: This is the WasOriginallyIndex branch of the parse
                                // pass's private dotOrMangledPropParse helper. Keep a temporary
                                // name ref here because this expression hasn't been visited yet.
                                let name = self.alloc.str(name.unwrap());
                                let E::EIndex(e) = &mut expr.data else { unreachable!() };
                                let name_loc = e.index.loc;
                                let optional_chain = e.optional_chain;
                                let target = e.target.take();
                                expr.data = if self.options.mangle_quoted && self.is_mangled_prop(name.as_bytes()) {
                                    let r#ref = self.store_allocated_name_in_ref(name.as_bytes());
                                    E::EIndex(self.alloc.new_box(EIndex {
                                        target,
                                        index: Expr {
                                            loc: name_loc,
                                            data: E::ENameOfSymbol(
                                                self.alloc.new_box(ENameOfSymbol { r#ref, ..Default::default() }),
                                            ),
                                        },
                                        optional_chain,
                                        ..Default::default()
                                    }))
                                } else {
                                    E::EDot(self.alloc.new_box(EDot {
                                        target,
                                        name,
                                        name_loc,
                                        optional_chain,
                                        ..Default::default()
                                    }))
                                };

                                // Note: Re-enter visitExprInOut without recursing. The Go code
                                // transfers call, template, and delete targets to the new node,
                                // but leaves the "then"/"catch" pointer on the original index.
                                input.is_then_catch_target = false;
                                if input.assign_target != AssignTargetNone && optional_chain != OptionalChainNone {
                                    self.log.add_error(
                                        Some(&mut self.tracker),
                                        Range { loc, len: 0 },
                                        "Invalid assignment target",
                                    );
                                }
                                continue;
                            }
                        }
                    }
                    child_in.has_chain_parent = e.optional_chain == OptionalChainContinue;
                    let E::EIndex(e) = &mut expr.data else { unreachable!() };
                    e.target.take()
                }
                _ => unreachable!(),
            };
            return Ok((target, child_in, expr));
        }
    }

    pub(super) fn finish_property_chain(
        &mut self,
        mut expr: Expr<'a>,
        input: ExprIn<'a>,
        child: Expr<'a>,
        mut out: ExprOut<'a>,
    ) -> (Expr<'a>, ExprOut<'a>) {
        let loc = expr.loc;
        let (target, optional_chain) = match &mut expr.data {
            E::EDot(e) => {
                e.target = child;
                (&e.target, e.optional_chain)
            }
            E::EIndex(e) => {
                let e = &mut **e;
                e.target = child;

                // Special-case private identifiers
                if let E::EPrivateIdentifier(private) = &mut e.index.data {
                    let name = self.load_name_from_ref(private.r#ref);
                    let result = self.find_symbol(e.index.loc, name);
                    private.r#ref = result.r#ref;

                    // Unlike regular identifiers, there are no unbound private identifiers
                    let kind = self.symbols[result.r#ref.inner_index as usize].kind;
                    let r = Range { loc: e.index.loc, len: name.len() as i32 };
                    if !kind.is_private() {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            r,
                            format!("Private name {} must be declared in an enclosing class", quote(name)),
                        );
                    } else {
                        let text = match kind {
                            ast::SymbolPrivateMethod | ast::SymbolPrivateStaticMethod
                                if input.assign_target != AssignTargetNone =>
                            {
                                Some(format!("Writing to read-only method {} will throw", quote(name)))
                            }
                            ast::SymbolPrivateGet | ast::SymbolPrivateStaticGet
                                if input.assign_target != AssignTargetNone =>
                            {
                                Some(format!("Writing to getter-only property {} will throw", quote(name)))
                            }
                            ast::SymbolPrivateSet | ast::SymbolPrivateStaticSet
                                if input.assign_target != AssignTargetReplace =>
                            {
                                Some(format!("Reading from setter-only property {} will throw", quote(name)))
                            }
                            _ => None,
                        };
                        if let Some(text) = text {
                            let kind =
                                if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                            self.log.add_id(
                                logger::MSG_ID_JS_PRIVATE_NAME_WILL_THROW,
                                kind,
                                Some(&mut self.tracker),
                                r,
                                text,
                            );
                        }
                    }

                    // Lower private member access only if we're sure the target isn't needed
                    // for the value of "this" for a call expression. All other cases will be
                    // taken care of by the enclosing call expression.
                    if self.private_symbol_needs_to_be_lowered(private)
                        && e.optional_chain == OptionalChainNone
                        && input.assign_target == AssignTargetNone
                        && !input.is_call_target
                        && !input.is_template_tag
                    {
                        // "foo.#bar" => "__privateGet(foo, #bar)"
                        return (self.lower_private_get(e.target.take(), e.index.loc, private), ExprOut::default());
                    }
                } else {
                    e.index = self
                        .visit_expr_in_out(
                            e.index.take(),
                            ExprIn { should_mangle_strings_as_props: true, ..Default::default() },
                        )
                        .0;
                }
                (&e.target, e.optional_chain)
            }
            _ => unreachable!(),
        };

        // Lower "super.prop" or "super[prop]" if necessary
        if optional_chain == OptionalChainNone
            && input.assign_target == AssignTargetNone
            && !input.is_call_target
            && self.should_lower_super_property_access(target)
        {
            let key = match &mut expr.data {
                // "super.foo" => "__superGet('foo')"
                E::EDot(e) => Expr {
                    loc: e.name_loc,
                    data: E::EString(
                        self.alloc.new_box(EString { value: self.identifier_utf16(e.name), ..Default::default() }),
                    ),
                },
                // "super[foo]" => "__superGet(foo)"
                E::EIndex(e) => e.index.take(),
                _ => unreachable!(),
            };
            let mut value = self.lower_super_property_get(loc, key);
            if input.is_template_tag {
                let loc = value.loc;
                value = Expr {
                    loc,
                    data: E::ECall(self.alloc.new_box(ECall {
                        target: Expr {
                            loc,
                            data: E::EDot(self.alloc.new_box(EDot {
                                target: value,
                                name: "bind",
                                name_loc: loc,
                                ..Default::default()
                            })),
                        },
                        args: self.alloc.vec_from_iter([Expr { loc, data: E::EThis(EThis) }]),
                        kind: TargetWasOriginallyPropertyAccess,
                        ..Default::default()
                    })),
                };
            }
            return (value, ExprOut::default());
        }

        // Lower optional chaining if we're the top of the chain
        let contains_optional_chain = optional_chain == OptionalChainStart
            || (optional_chain == OptionalChainContinue && out.child_contains_optional_chain);
        if contains_optional_chain && !input.has_chain_parent {
            return self.lower_optional_chain(expr, input, out);
        }

        // Also erase "console.log.call(console, 123)" and "console.log.bind(console)"
        if let E::EDot(e) = &mut expr.data {
            if out.call_must_be_replaced_with_undefined {
                if e.name == "call" || e.name == "apply" {
                    out.method_call_must_be_replaced_with_undefined = true;
                } else if self.options.unsupported_js_features.has(compat::ARROW) {
                    e.target.data = E::EFunction(self.alloc.new_box(EFunction::default()));
                } else {
                    e.target.data = E::EArrow(self.alloc.new_box(EArrow::default()));
                }
            }
        }

        // Potentially rewrite this property access
        let mut namespace = out.ts_namespace;
        out = ExprOut {
            child_contains_optional_chain: contains_optional_chain,
            call_must_be_replaced_with_undefined: out.method_call_must_be_replaced_with_undefined,
            this_arg_func: out.this_arg_func,
            this_arg_wrap_func: out.this_arg_wrap_func,
            ..Default::default()
        };
        if !input.has_chain_parent {
            out.this_arg_func = None;
            out.this_arg_wrap_func = None;
        }
        if optional_chain == OptionalChainNone {
            let access = match &mut expr.data {
                E::EDot(e) => {
                    let e = &mut **e;
                    Some((&mut e.target, e.name.as_bytes(), e.name_loc, false))
                }
                E::EIndex(e) => {
                    let e = &mut **e;
                    if let E::EString(s) = &e.index.data {
                        Some((
                            &mut e.target,
                            self.alloc.slice(&helpers::utf16_to_string(s.value)),
                            e.index.loc,
                            !self.options.minify_syntax,
                        ))
                    } else {
                        None
                    }
                }
                _ => unreachable!(),
            };
            if let Some((target, name, name_loc, prefer_quoted_key)) = access {
                if let Some(value) = self.maybe_rewrite_property_access(
                    loc,
                    input.assign_target,
                    input.is_delete_target,
                    target,
                    name,
                    name_loc,
                    input.is_call_target,
                    input.is_template_tag,
                    prefer_quoted_key,
                    &mut namespace,
                ) {
                    out.ts_namespace = namespace;
                    return (value, out);
                }
            }
        }

        if let E::EIndex(e) = &mut expr.data {
            // Create an error for assigning to an import namespace when bundling. Even
            // though this is a run-time error, we make it a compile-time error when
            // bundling because scope hoisting means these will no longer be run-time
            // errors.
            if self.options.mode == config::ModeBundle
                && (input.assign_target != AssignTargetNone || input.is_delete_target)
            {
                if let E::EIdentifier(id) = &e.target.data {
                    let symbol = &self.symbols[id.r#ref.inner_index as usize];
                    if symbol.kind == ast::SymbolImport {
                        let r = js_lexer::range_of_identifier(self.source, e.target.loc);
                        self.log.add_error_with_notes(Some(&mut self.tracker), r,
                            format!("Cannot assign to property on import {}", quote(symbol.original_name)),
                            vec![logger::MsgData {
                                text: "Imports are immutable in JavaScript. To modify the value of this import, you must export a setter function in the imported file and then import and call that function here instead.".into(),
                                ..Default::default()
                            }]);
                    }
                }
            }

            if self.options.minify_syntax {
                match &e.index.data {
                    E::EString(index) => {
                        // "a['x' + 'y']" => "a.xy" (this is done late to allow for constant folding)
                        if is_identifier_utf16(index.value) {
                            let name = self.alloc.str(&helpers::utf16_to_string_with_validation(index.value).unwrap());
                            return (
                                Expr {
                                    loc,
                                    data: E::EDot(self.alloc.new_box(EDot {
                                        target: e.target.take(),
                                        name,
                                        name_loc: e.index.loc,
                                        optional_chain,
                                        can_be_removed_if_unused: e.can_be_removed_if_unused,
                                        call_can_be_unwrapped_if_unused: e.call_can_be_unwrapped_if_unused,
                                        ..Default::default()
                                    })),
                                },
                                out,
                            );
                        }

                        // "a['123']" => "a[123]" (this is done late to allow "'123'" to be mangled)
                        if let Some(value) = string_to_equivalent_number_value(index.value) {
                            e.index.data = E::ENumber(ENumber { value });
                        }
                    }
                    E::ENumber(index) => {
                        // "'abc'[1]" => "'b'"
                        if let E::EString(target) = &e.target.data {
                            let int_value = index.value.floor();
                            if index.value == int_value && int_value >= 0.0 && int_value < target.value.len() as f64 {
                                let i = int_value as usize;
                                return (
                                    Expr {
                                        loc,
                                        data: E::EString(
                                            self.alloc.new_box(EString {
                                                value: &target.value[i..i + 1],
                                                ..Default::default()
                                            }),
                                        ),
                                    },
                                    out,
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        (expr, out)
    }
}

impl<'a> Parser<'a> {
    // Note: Go relies on its growing stack for prefix operators. Suspend
    // only the nested operators, so one unary expression needs no allocation.
    fn visit_unary_chain(
        &mut self,
        mut loc: Loc,
        mut e: arena::Box<'a, EUnary<'a>>,
        mut input: ExprIn<'a>,
    ) -> (Expr<'a>, ExprOut<'a>) {
        let mut parents = Vec::new();
        let mut result = loop {
            let child_in = if e.op == UnOpDelete {
                // Warn about code that tries to do "delete super.foo"
                let super_prop_loc = match &e.value.data {
                    E::EDot(dot) if matches!(dot.target.data, E::ESuper(_)) => dot.target.loc,
                    E::EIndex(index) if matches!(index.target.data, E::ESuper(_)) => index.target.loc,
                    E::EIdentifier(_) => {
                        self.mark_strict_mode_feature(
                            StrictModeFeature::DeleteBareName,
                            js_lexer::range_of_identifier(self.source, e.value.loc),
                            b"",
                        );
                        Loc::default()
                    }
                    _ => Loc::default(),
                };
                if super_prop_loc.start != 0 {
                    let r = js_lexer::range_of_identifier(self.source, super_prop_loc);
                    let text = "Attempting to delete a property of \"super\" will throw a ReferenceError";
                    let kind = if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                    self.log.add_id(logger::MSG_ID_JS_DELETE_SUPER_PROPERTY, kind, Some(&mut self.tracker), r, text);
                }
                ExprIn { is_delete_target: true, has_chain_parent: true, ..Default::default() }
            } else {
                ExprIn { assign_target: e.op.unary_assign_target(), ..Default::default() }
            };

            let child = e.value.take();
            if let E::EUnary(nested) = child.data {
                // Note: Preserve the assignment check at the start of visitExprInOut.
                // A unary expression is never a valid target.
                if child_in.assign_target != AssignTargetNone {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        Range { loc: child.loc, len: 0 },
                        "Invalid assignment target",
                    );
                }
                parents.push((loc, e, input));
                (loc, e, input) = (child.loc, nested, child_in);
                continue;
            }
            let (value, out) = self.visit_expr_in_out(child, child_in);
            e.value = value;
            break self.finish_unary(loc, e, input, out);
        };

        while let Some((loc, mut e, input)) = parents.pop() {
            // Note: A surviving "!" in an unminified chain has already failed
            // the side-effect-free boolean test below. A surviving "void"
            // when minifying likewise has a non-removable operand. Don't walk
            // these chains recursively through the AST helpers a second time.
            let unchanged = matches!(&result.0.data, E::EUnary(child) if child.op == e.op &&
                ((!self.options.minify_syntax && e.op == UnOpNot) || (self.options.minify_syntax && e.op == UnOpVoid)));
            e.value = result.0;
            result = if unchanged {
                (Expr { loc, data: E::EUnary(e) }, ExprOut::default())
            } else {
                self.finish_unary(loc, e, input, result.1)
            };
        }
        result
    }

    fn finish_unary(
        &mut self,
        loc: Loc,
        mut e: arena::Box<'a, EUnary<'a>>,
        input: ExprIn<'a>,
        out: ExprOut<'a>,
    ) -> (Expr<'a>, ExprOut<'a>) {
        let done = |data| (Expr { loc, data }, ExprOut::default());
        match e.op {
            UnOpTypeof => {
                // Compile-time "typeof" evaluation
                if let Some(type_of) = typeof_without_side_effects(&e.value.data) {
                    return done(E::EString(
                        self.alloc.new_box(EString { value: self.identifier_utf16(type_of), ..Default::default() }),
                    ));
                }
            }
            UnOpDelete => {
                // Lower optional chaining if present since we're guaranteed to be the
                // end of the chain
                if out.child_contains_optional_chain {
                    return self.lower_optional_chain(Expr { loc, data: E::EUnary(e) }, input, out);
                }
            }

            // Post-process the unary expression
            UnOpNot => {
                if self.options.minify_syntax {
                    e.value = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                        .simplify_boolean_expr(self.alloc, e.value.take());
                }
                if let Some((boolean, NoSideEffects)) = to_boolean_with_side_effects(&e.value.data) {
                    return done(E::EBoolean(EBoolean { value: !boolean }));
                }
                if self.options.minify_syntax {
                    match maybe_simplify_not(self.alloc, e.value.take()) {
                        Ok(result) => return (result, ExprOut::default()),
                        Err(value) => e.value = value,
                    }
                }
            }
            UnOpVoid => {
                let should_remove = if self.options.minify_syntax {
                    make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                        .expr_can_be_removed_if_unused(&e.value)
                } else {
                    // This special case was added for a very obscure reason. There's a
                    // custom dialect of JavaScript called Svelte that uses JavaScript
                    // syntax with different semantics. Specifically variable accesses
                    // have side effects (!). And someone wants to use "void x" instead
                    // of just "x" to trigger the side effect for some reason.
                    //
                    // Arguably this should not be supported, because you shouldn't be
                    // running esbuild on weird kinda-JavaScript-but-not languages and
                    // expecting it to work correctly. But this one special case seems
                    // harmless enough. This is definitely not fully supported though.
                    //
                    // More info: https://github.com/evanw/esbuild/issues/4041
                    is_unsightly_primitive(&e.value.data)
                };
                if should_remove {
                    binary::discard_expr(e.value.take());
                    return done(E::EUndefined(EUndefined));
                }
            }
            UnOpPos => {
                if let Some(value) = to_number_without_side_effects(&e.value.data) {
                    return done(E::ENumber(ENumber { value }));
                }
            }
            UnOpNeg => {
                if let Some(number) = to_number_without_side_effects(&e.value.data) {
                    return done(E::ENumber(ENumber { value: -number }));
                }
            }
            UnOpCpl => {
                if self.should_fold_type_script_constant_expressions || self.options.minify_syntax {
                    // Minification folds complement operations since they are unlikely to result in larger output
                    if let Some(number) = to_number_without_side_effects(&e.value.data) {
                        return done(E::ENumber(ENumber { value: f64::from(!to_int32(number)) }));
                    }
                }
            }

            ////////////////////////////////////////////////////////////////////////////////
            // All assignment operators below here
            UnOpPreDec | UnOpPreInc | UnOpPostDec | UnOpPostInc => {
                if let Some((target, loc, private)) = self.extract_private_index(&mut e.value) {
                    return (self.lower_private_set_un_op(target, loc, &private, e.op), ExprOut::default());
                }
                if let Some(property) = self.extract_super_property(&mut e.value) {
                    e.value = self.call_super_property_wrapper(loc, property);
                }
            }
            _ => unreachable!(),
        }

        // "-(a, b)" => "a, -b"
        if self.options.minify_syntax && e.op != UnOpDelete && e.op != UnOpTypeof {
            let op = e.op;
            if let E::EBinary(comma) = &mut e.value.data {
                if comma.op == BinOpComma {
                    let right = Expr {
                        loc: comma.right.loc,
                        data: E::EUnary(self.alloc.new_box(EUnary {
                            op,
                            value: comma.right.take(),
                            ..Default::default()
                        })),
                    };
                    return (
                        join_with_comma(self.alloc, Some(comma.left.take()), Some(right)).unwrap(),
                        ExprOut::default(),
                    );
                }
            }
        }

        done(E::EUnary(e))
    }

    pub(super) fn visit_property_expr(&mut self, expr: Expr<'a>, input: ExprIn<'a>) -> (Expr<'a>, ExprOut<'a>) {
        let loc = expr.loc;
        let data = match expr.data {
            E::EUnary(e) => return self.visit_unary_chain(loc, e, input),

            E::EIf(mut e) => {
                e.test = self.visit_expr(e.test.take());
                if self.options.minify_syntax {
                    e.test = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                        .simplify_boolean_expr(self.alloc, e.test.take());
                }

                // Propagate these flags into the branches
                let child_in = ExprIn {
                    should_mangle_strings_as_props: input.should_mangle_strings_as_props,
                    ..Default::default()
                };

                // Fold constants
                if let Some((boolean, side_effects)) = to_boolean_with_side_effects(&e.test.data) {
                    // Mark the control flow as dead if the branch is never taken
                    if boolean {
                        // "true ? live : dead"
                        e.yes = self.visit_expr_in_out(e.yes.take(), child_in).0;
                        let old = self.is_control_flow_dead;
                        self.is_control_flow_dead = true;
                        e.no = self.visit_expr_in_out(e.no.take(), child_in).0;
                        self.is_control_flow_dead = old;
                    } else {
                        // "false ? dead : live"
                        let old = self.is_control_flow_dead;
                        self.is_control_flow_dead = true;
                        e.yes = self.visit_expr_in_out(e.yes.take(), child_in).0;
                        self.is_control_flow_dead = old;
                        e.no = self.visit_expr_in_out(e.no.take(), child_in).0;
                    }
                    if self.options.minify_syntax {
                        let (live, dead) =
                            if boolean { (e.yes.take(), e.no.take()) } else { (e.no.take(), e.yes.take()) };
                        binary::discard_expr(dead);
                        // "(a, true) ? b : c" => "a, b"
                        // "(a, false) ? b : c" => "a, c"
                        if side_effects == CouldHaveSideEffects {
                            let test = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                                .simplify_unused_expr(self.alloc, e.test.take(), self.options.unsupported_js_features);
                            return (join_with_comma(self.alloc, test, Some(live)).unwrap(), ExprOut::default());
                        }
                        return (live, ExprOut::default());
                    }
                } else {
                    e.yes = self.visit_expr_in_out(e.yes.take(), child_in).0;
                    e.no = self.visit_expr_in_out(e.no.take(), child_in).0;
                }

                if self.options.minify_syntax {
                    let value = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r)).mangle_if_expr(
                        self.alloc,
                        loc,
                        e.into_inner(),
                        self.options.unsupported_js_features,
                    );
                    return (value, ExprOut::default());
                }
                E::EIf(e)
            }

            E::EAwait(mut e) => {
                // Silently remove unsupported top-level "await" in dead code branches
                if self.fn_or_arrow_data_visit.is_outside_fn_or_arrow {
                    if self.is_control_flow_dead
                        && (self.options.unsupported_js_features.has(compat::TOP_LEVEL_AWAIT)
                            || !self.options.output_format.keep_esm_import_export_syntax())
                    {
                        return self.visit_expr_in_out(e.value.take(), input);
                    }
                    self.live_top_level_await_keyword = Range { loc, len: 5 };
                    self.mark_syntax_feature(compat::TOP_LEVEL_AWAIT, Range { loc, len: 5 });
                }

                e.value =
                    self.visit_expr_in_out(e.value.take(), ExprIn { is_await_target: true, ..Default::default() }).0;

                // "await" expressions turn into "yield" expressions when lowering
                return (self.maybe_lower_await(loc, e), ExprOut::default());
            }

            E::EYield(mut e) => {
                if let Some(value) = &mut e.value_or_nil {
                    *value = self.visit_expr(value.take());
                }

                // "yield* x" turns into "yield* __yieldStar(x)" when lowering async generator functions
                if e.is_star
                    && self.options.unsupported_js_features.has(compat::ASYNC_GENERATOR)
                    && self.fn_or_arrow_data_visit.is_generator
                {
                    let args = self.alloc.vec_from_iter([e.value_or_nil.take().unwrap()]);
                    e.value_or_nil = Some(self.call_runtime(loc, "__yieldStar", args));
                }
                E::EYield(e)
            }

            E::EArray(mut e) => {
                if input.assign_target != AssignTargetNone {
                    if e.comma_after_spread.start != 0 {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            Range { loc: e.comma_after_spread, len: 1 },
                            "Unexpected \",\" after rest pattern",
                        );
                    }
                    self.mark_syntax_feature(compat::DESTRUCTURING, Range { loc, len: 1 });
                }
                let mut has_spread = false;
                let child_in = ExprIn { assign_target: input.assign_target, ..Default::default() };
                for item in e.items.iter_mut() {
                    match &mut item.data {
                        E::EMissing(_) => {}
                        E::ESpread(spread) => {
                            spread.value = self.visit_expr_in_out(spread.value.take(), child_in).0;
                            has_spread = true;
                        }
                        E::EBinary(binary) if input.assign_target != AssignTargetNone && binary.op == BinOpAssign => {
                            binary.left = self
                                .visit_expr_in_out(
                                    binary.left.take(),
                                    ExprIn { assign_target: AssignTargetReplace, ..Default::default() },
                                )
                                .0;

                            // Propagate the name to keep from the binding into the initializer
                            let mut init_in = ExprIn::default();
                            if let E::EIdentifier(id) = &binary.left.data {
                                init_in.name_to_keep = self.symbols[id.r#ref.inner_index as usize].original_name;
                            }
                            binary.right = self.visit_expr_in_out(binary.right.take(), init_in).0;
                        }
                        _ => *item = self.visit_expr_in_out(item.take(), child_in).0,
                    }
                }

                // "[1, ...[2, 3], 4]" => "[1, 2, 3, 4]"
                if self.options.minify_syntax && has_spread && input.assign_target == AssignTargetNone {
                    e.items = inline_spreads_of_array_literals(self.alloc, std::mem::take(&mut e.items));
                }
                E::EArray(e)
            }

            E::EObject(e) => return (self.visit_object_expr(loc, e, input), ExprOut::default()),
            _ => unreachable!(),
        };
        (Expr { loc, data }, ExprOut::default())
    }

    fn visit_object_expr(&mut self, loc: Loc, mut e: arena::Box<'a, EObject<'a>>, input: ExprIn<'a>) -> Expr<'a> {
        if input.assign_target != AssignTargetNone {
            if e.comma_after_spread.start != 0 {
                self.log.add_error(
                    Some(&mut self.tracker),
                    Range { loc: e.comma_after_spread, len: 1 },
                    "Unexpected \",\" after rest pattern",
                );
            }
            self.mark_syntax_feature(compat::DESTRUCTURING, Range { loc, len: 1 });
        }

        let mut has_spread = false;
        let mut proto_range = Range::default();
        let mut inner_class_name_ref = ast::INVALID_REF;

        for property in e.properties.iter_mut() {
            if property.kind != PropertySpread {
                let key = &mut property.key;
                if let E::ENameOfSymbol(mangled) = &mut key.data {
                    mangled.r#ref = self.symbol_for_mangled_prop(self.load_name_from_ref(mangled.r#ref));
                } else {
                    *key = self
                        .visit_expr_in_out(
                            key.take(),
                            ExprIn { should_mangle_strings_as_props: true, ..Default::default() },
                        )
                        .0;
                }

                // Forbid duplicate "__proto__" properties according to the specification
                if !property.flags.has(PROPERTY_IS_COMPUTED)
                    && !property.flags.has(PROPERTY_WAS_SHORTHAND)
                    && property.kind == PropertyField
                    && input.assign_target == AssignTargetNone
                    && matches!(&key.data, E::EString(s) if helpers::utf16_equals_string(s.value, "__proto__"))
                {
                    let r = js_lexer::range_of_identifier(self.source, key.loc);
                    if proto_range.len > 0 {
                        let note = self.tracker.msg_data(proto_range, "The earlier \"__proto__\" property is here:");
                        self.log.add_error_with_notes(
                            Some(&mut self.tracker),
                            r,
                            "Cannot specify the \"__proto__\" property more than once per object",
                            vec![note],
                        );
                    } else {
                        proto_range = r;
                    }
                }

                // "{['x']: y}" => "{x: y}"
                if self.options.minify_syntax && property.flags.has(PROPERTY_IS_COMPUTED) {
                    if let E::EInlinedEnum(inlined) = &mut key.data {
                        if matches!(inlined.value.data, E::EString(_) | E::ENumber(_)) {
                            key.data = inlined.value.take().data;
                        }
                    }
                    match &key.data {
                        E::ENumber(_) | E::ENameOfSymbol(_) => property.flags &= !PROPERTY_IS_COMPUTED,
                        E::EString(k) if !helpers::utf16_equals_string(k.value, "__proto__") => {
                            property.flags &= !PROPERTY_IS_COMPUTED
                        }
                        _ => {}
                    }
                }
            } else {
                has_spread = true;
            }

            // Extract the initializer for expressions like "({ a: b = c } = d)"
            if input.assign_target != AssignTargetNone && property.initializer_or_nil.is_none() {
                if let Some(Expr { data: E::EBinary(binary), .. }) = &mut property.value_or_nil {
                    if binary.op == BinOpAssign {
                        property.initializer_or_nil = Some(binary.right.take());
                        property.value_or_nil = Some(binary.left.take());
                    }
                }
            }

            if let Some(value) = &mut property.value_or_nil {
                let old_is_in_static_class_context = self.fn_only_data_visit.is_in_static_class_context;
                let old_inner_class_name_ref = self.fn_only_data_visit.inner_class_name_ref;

                // If this is an async method and async methods are unsupported,
                // generate a temporary variable in case this async method contains a
                // "super" property reference. If that happens, the "super" expression
                // must be lowered which will need a reference to this object literal.
                if property.kind == PropertyMethod
                    && self.options.unsupported_js_features.has(compat::ASYNC_AWAIT)
                    && matches!(&value.data, E::EFunction(f) if f.r#fn.is_async)
                {
                    if inner_class_name_ref == ast::INVALID_REF {
                        inner_class_name_ref = self.generate_temp_ref(
                            js_parser_stmts::GenerateTempRefArg::TempRefNeedsDeclareMayBeCapturedInsideLoop,
                            b"",
                        );
                    }
                    self.fn_only_data_visit.is_in_static_class_context = true;
                    self.fn_only_data_visit.inner_class_name_ref = Some(inner_class_name_ref);
                }

                // Propagate the name to keep from the property into the value
                let mut child_in = ExprIn {
                    is_method: property.kind.is_method_definition(),
                    assign_target: input.assign_target,
                    ..Default::default()
                };
                if let E::EString(s) = &property.key.data {
                    child_in.name_to_keep = self.alloc.slice(&helpers::utf16_to_string(s.value));
                }
                *value = self.visit_expr_in_out(value.take(), child_in).0;

                self.fn_only_data_visit.inner_class_name_ref = old_inner_class_name_ref;
                self.fn_only_data_visit.is_in_static_class_context = old_is_in_static_class_context;
            }

            if let Some(initializer) = &mut property.initializer_or_nil {
                // Propagate the name to keep from the binding into the initializer
                let mut init_in = ExprIn::default();
                if let Some(Expr { data: E::EIdentifier(id), .. }) = &property.value_or_nil {
                    init_in.name_to_keep = self.symbols[id.r#ref.inner_index as usize].original_name;
                }
                *initializer = self.visit_expr_in_out(initializer.take(), init_in).0;
            }

            // "{ '123': 4 }" => "{ 123: 4 }" (this is done late to allow "'123'" to be mangled)
            if self.options.minify_syntax {
                if let E::EString(s) = &property.key.data {
                    if let Some(value) = string_to_equivalent_number_value(s.value).filter(|v| *v >= 0.0) {
                        property.key.data = E::ENumber(ENumber { value });
                    }
                }
            }
        }

        // Check for and warn about duplicate keys in object literals
        if !self.suppress_warnings_about_weird_code {
            self.warn_about_duplicate_properties(&e.properties, DuplicatePropertiesIn::Object);
        }

        if input.assign_target == AssignTargetNone {
            // "{a, ...{b, c}, d}" => "{a, b, c, d}"
            if self.options.minify_syntax && has_spread {
                e.properties = mangle_object_spread(self.alloc, std::mem::take(&mut e.properties));
            }

            // Object expressions represent both object literals and binding patterns.
            // Only lower object spread if we're an object literal, not a binding pattern.
            let mut value = self.lower_object_spread(loc, e);

            // If we generated and used the temporary variable for a lowered "super"
            // property reference inside a lowered "async" method, then initialize
            // the temporary with this object literal.
            if inner_class_name_ref != ast::INVALID_REF
                && self.symbols[inner_class_name_ref.inner_index as usize].use_count_estimate > 0
            {
                self.record_usage(inner_class_name_ref);
                let id = Expr {
                    loc,
                    data: E::EIdentifier(
                        self.alloc.new_box(EIdentifier { r#ref: inner_class_name_ref, ..Default::default() }),
                    ),
                };
                value = assign(self.alloc, id, value);
            }
            return value;
        }

        Expr { loc, data: E::EObject(e) }
    }
}
