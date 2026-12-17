//! JSX and template literals in visitExprInOut, js_parser.go:13801-14206.
use super::*;

impl<'a> Parser<'a> {
    pub(super) fn visit_jsx(&mut self, loc: Loc, mut e: arena::Box<'a, EJSXElement<'a>>) -> (Expr<'a>, ExprOut<'a>) {
        let alloc = self.alloc;
        let mut props_loc = loc;

        // Resolving the location index to a specific line and column in
        // development mode is not too expensive because we seek from the
        // previous JSX element. It amounts to at most a single additional
        // scan over the source code. Note that this has to happen before
        // we visit anything about this JSX element to make sure that we
        // only ever need to scan forward, not backward.
        let (mut jsx_source_line, mut jsx_source_column) = (0, 0);
        if self.options.jsx.development && self.options.jsx.automatic_runtime {
            while (self.jsx_source_loc as isize) < props_loc.start as isize {
                let (r, size) = go_std::utf8::decode_rune(&self.source.contents[self.jsx_source_loc..]);
                self.jsx_source_loc += size;
                if matches!(r, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    if r == '\r' && self.source.contents.get(self.jsx_source_loc) == Some(&b'\n') {
                        self.jsx_source_loc += 1; // Handle Windows-style CRLF newlines
                    }
                    self.jsx_source_line += 1;
                    self.jsx_source_column = 0;
                } else {
                    // Babel and TypeScript count columns in UTF-16 code units
                    self.jsx_source_column += if r < '\u{ffff}' { 1 } else { 2 };
                }
            }
            jsx_source_line = self.jsx_source_line;
            jsx_source_column = self.jsx_source_column;
        }

        if let Some(tag) = &mut e.tag_or_nil {
            props_loc = tag.loc;
            *tag = self.visit_expr(tag.take());
            self.warn_about_import_namespace_call(tag, ImportNamespaceCallKind::ExprKindJSXTag);
        }

        // Visit properties
        let mut has_spread = false;
        for property in &mut e.properties {
            if property.kind == PropertySpread {
                has_spread = true;
            } else if let E::ENameOfSymbol(mangled) = &mut property.key.data {
                mangled.r#ref = self.symbol_for_mangled_prop(self.load_name_from_ref(mangled.r#ref));
            } else {
                property.key = self.visit_expr(property.key.take());
            }
            if let Some(value) = &mut property.value_or_nil {
                *value = self.visit_expr(value.take());
            }
            if let Some(initializer) = &mut property.initializer_or_nil {
                *initializer = self.visit_expr(initializer.take());
            }
        }

        // "{a, ...{b, c}, d}" => "{a, b, c, d}"
        if self.options.minify_syntax && has_spread {
            e.properties = mangle_object_spread(alloc, std::mem::take(&mut e.properties));
        }

        // Visit children
        for child in &mut e.nullable_children {
            // Note: The parse pass represents a nil JSX child as EMissing.
            if !matches!(child.data, E::EMissing(_)) {
                *child = self.visit_expr(child.take());
            }
        }

        if self.options.jsx.preserve {
            // If the tag is an identifier, mark it as needing to be upper-case
            match e.tag_or_nil.as_ref().map(|tag| &tag.data) {
                Some(E::EIdentifier(tag)) => {
                    self.symbols[tag.r#ref.inner_index as usize].flags |= ast::MUST_START_WITH_CAPITAL_LETTER_FOR_JSX
                }
                Some(E::EImportIdentifier(tag)) => {
                    self.symbols[tag.r#ref.inner_index as usize].flags |= ast::MUST_START_WITH_CAPITAL_LETTER_FOR_JSX
                }
                _ => {}
            }
            return (Expr { loc, data: E::EJSXElement(e) }, ExprOut::default());
        }

        // Remove any nil children in the array (in place) before iterating over it
        let mut children = std::mem::take(&mut e.nullable_children);
        children.retain(|child| !matches!(child.data, E::EMissing(_)));

        // A missing tag is a fragment
        let tag = match e.tag_or_nil.take() {
            Some(tag) => tag,
            None if self.options.jsx.automatic_runtime => self.import_jsx_symbol(loc, JSXImportFragment),
            None => {
                // Note: Temporarily move the factory out of options to allow
                // symbol lookup to borrow the parser while instantiating it.
                let fragment = std::mem::take(&mut self.options.jsx.fragment);
                let value = self.instantiate_define_expr(
                    loc,
                    &fragment,
                    IdentifierOpts {
                        was_originally_identifier: true,
                        match_against_defines: true, // Allow defines to rewrite the JSX fragment factory
                        ..Default::default()
                    },
                );
                self.options.jsx.fragment = fragment;
                value
            }
        };

        let mut should_use_create_element = !self.options.jsx.automatic_runtime;
        if !should_use_create_element {
            // Even for runtime="automatic", <div {...props} key={key} /> is special cased to createElement
            // See https://github.com/babel/babel/blob/e482c763466ba3f44cb9e3467583b78b7f030b4a/packages/babel-plugin-transform-react-jsx/src/create-plugin.ts#L352
            let mut seen_props_spread = false;
            for property in &e.properties {
                if seen_props_spread && property.kind == PropertyField {
                    if matches!(&property.key.data, E::EString(s) if helpers::utf16_equals_string(s.value, "key")) {
                        should_use_create_element = true;
                        break;
                    }
                } else if property.kind == PropertySpread {
                    seen_props_spread = true;
                }
            }
        }

        if should_use_create_element {
            // Arguments to createElement()
            let mut args = alloc.vec_with_capacity(2 + children.len());
            args.push(alloc, tag);
            if !e.properties.is_empty() {
                args.push(
                    alloc,
                    self.lower_object_spread(
                        props_loc,
                        alloc.new_box(EObject {
                            properties: std::mem::take(&mut e.properties),
                            is_single_line: e.is_tag_single_line,
                            ..Default::default()
                        }),
                    ),
                );
            } else {
                args.push(alloc, Expr { loc: props_loc, data: E::ENull(ENull) });
            }
            args.extend(alloc, children);

            // Call createElement()
            let mut kind = NormalCall;
            let target = if self.options.jsx.automatic_runtime {
                self.import_jsx_symbol(loc, JSXImportCreateElement)
            } else {
                let factory = std::mem::take(&mut self.options.jsx.factory);
                let target = self.instantiate_define_expr(
                    loc,
                    &factory,
                    IdentifierOpts {
                        was_originally_identifier: true,
                        match_against_defines: true, // Allow defines to rewrite the JSX factory
                        ..Default::default()
                    },
                );
                self.options.jsx.factory = factory;
                if is_property_access(&target) {
                    kind = TargetWasOriginallyPropertyAccess;
                }
                self.warn_about_import_namespace_call(&target, ImportNamespaceCallKind::ExprKindCall);
                target
            };
            return (
                Expr {
                    loc,
                    data: E::ECall(alloc.new_box(ECall {
                        target,
                        args,
                        close_paren_loc: e.close_loc,
                        is_multi_line: !e.is_tag_single_line,
                        kind,
                        // Enable tree shaking
                        can_be_unwrapped_if_unused: !self.options.ignore_dce_annotations
                            && !self.options.jsx.side_effects,
                        ..Default::default()
                    })),
                },
                ExprOut::default(),
            );
        }

        // Arguments to jsx()
        let mut args = alloc.vec_with_capacity(if self.options.jsx.development { 6 } else { 3 });
        args.push(alloc, tag);

        // Props argument
        let mut properties = alloc.vec_with_capacity(e.properties.len() + 1);

        // For jsx(), "key" is passed in as a separate argument, so filter it out
        // from the props here. Also, check for __source and __self, which might have
        // been added by some upstream plugin. Their presence here would represent a
        // configuration error.
        let mut has_key = false;
        let mut key_property = Expr { loc, data: E::EUndefined(EUndefined) };
        for property in std::mem::take(&mut e.properties) {
            if let E::EString(s) = &property.key.data {
                let prop_name = helpers::utf16_to_string(s.value);
                match prop_name.as_slice() {
                    b"key" => {
                        if matches!(
                            &property.value_or_nil,
                            Some(Expr { data: E::EBoolean(EBoolean { value: true }), .. })
                        ) && property.flags.has(PROPERTY_WAS_SHORTHAND)
                        {
                            let r = js_lexer::range_of_identifier(self.source, property.loc);
                            let mut msg = logger::Msg {
                                kind: logger::Error,
                                data: self.tracker.msg_data(r, "Please provide an explicit value for \"key\":"),
                                notes: vec![logger::MsgData {
                                    text: "Using \"key\" as a shorthand for \"key={true}\" is not allowed when using React's \"automatic\" JSX transform.".into(),
                                    ..Default::default()
                                }],
                                ..Default::default()
                            };
                            msg.data.location.as_mut().unwrap().suggestion = "key={true}".into();
                            self.log.add_msg(msg);
                        } else {
                            key_property = property.value_or_nil.unwrap_or_default();
                            has_key = true;
                        }
                        continue;
                    }
                    b"__source" | b"__self" => {
                        let r = js_lexer::range_of_identifier(self.source, property.loc);
                        self.log.add_error_with_notes(Some(&mut self.tracker), r,
                            format!("Duplicate {} prop found:", go_std::strconv::quote(&prop_name)),
                            vec![logger::MsgData {
                                text: "Both \"__source\" and \"__self\" are set automatically by esbuild when using React's \"automatic\" JSX transform. This duplicate prop may have come from a plugin.".into(),
                                ..Default::default()
                            }]);
                        continue;
                    }
                    _ => {}
                }
            }
            properties.push(alloc, property);
        }

        let mut is_static_children = children.len() > 1;
        let string = |loc, text: &[u8]| Expr {
            loc,
            data: E::EString(
                alloc.new_box(EString { value: alloc.slice(&helpers::string_to_utf16(text)), ..Default::default() }),
            ),
        };

        // Children are passed in as an explicit prop
        if !children.is_empty() {
            let child_loc = children[0].loc;
            let children_value = if children.len() > 1 || matches!(children[0].data, E::ESpread(_)) {
                // TypeScript considers spread children to be static, but Babel considers
                // it to be an error ("Spread children are not supported in React.").
                // We'll follow TypeScript's behavior here because spread children may be
                // valid with non-React source runtimes.
                is_static_children = true;
                Expr {
                    loc: child_loc,
                    data: E::EArray(alloc.new_box(EArray { items: children, ..Default::default() })),
                }
            } else {
                children.pop().unwrap()
            };

            properties.push(
                alloc,
                Property {
                    key: string(child_loc, b"children"),
                    value_or_nil: Some(children_value),
                    kind: PropertyField,
                    loc: child_loc,
                    ..Default::default()
                },
            );
        }

        args.push(
            alloc,
            self.lower_object_spread(
                props_loc,
                alloc.new_box(EObject { properties, is_single_line: e.is_tag_single_line, ..Default::default() }),
            ),
        );

        // "key"
        if has_key || self.options.jsx.development {
            args.push(alloc, key_property);
        }

        if self.options.jsx.development {
            // "isStaticChildren"
            args.push(alloc, Expr { loc, data: E::EBoolean(EBoolean { value: is_static_children }) });

            // "__source"
            let field = |name: &[u8], value| Property {
                kind: PropertyField,
                key: string(loc, name),
                value_or_nil: Some(value),
                ..Default::default()
            };
            args.push(
                alloc,
                Expr {
                    loc,
                    data: E::EObject(alloc.new_box(EObject {
                        properties: alloc.vec_from_iter([
                            field(
                                b"fileName",
                                string(loc, self.source.pretty_paths.select(self.options.code_path_style).as_bytes()),
                            ),
                            field(
                                b"lineNumber",
                                Expr { loc, data: E::ENumber(ENumber { value: (jsx_source_line + 1) as f64 }) },
                            ), // 1-based lines
                            field(
                                b"columnNumber",
                                Expr { loc, data: E::ENumber(ENumber { value: (jsx_source_column + 1) as f64 }) },
                            ), // 1-based columns
                        ]),
                        ..Default::default()
                    })),
                },
            );

            // "__self"
            let mut this = Expr { loc, data: E::EThis(EThis) };
            if self.fn_only_data_visit.should_replace_this_with_inner_class_name_ref {
                // Substitute "this" if we're inside a static class context
                let r = self.fn_only_data_visit.inner_class_name_ref.unwrap();
                self.record_usage(r);
                this.data = E::EIdentifier(alloc.new_box(EIdentifier { r#ref: r, ..Default::default() }));
            } else if (!self.fn_only_data_visit.is_this_nested && self.options.mode != config::ModePassThrough)
                || self.fn_or_arrow_data_visit.is_derived_class_ctor
            {
                // Replace top-level "this" with "undefined" if there's an output format.
                // In a derived constructor we can't use "this" in case it comes before "super()".
                this.data = E::EUndefined(EUndefined);
            }
            // Omit "__self" entirely if it's undefined
            if !matches!(this.data, E::EUndefined(_)) {
                args.push(alloc, this);
            }
        }

        let jsx = if is_static_children { JSXImportJSXS } else { JSXImportJSX };
        (
            Expr {
                loc,
                data: E::ECall(alloc.new_box(ECall {
                    target: self.import_jsx_symbol(loc, jsx),
                    args,
                    close_paren_loc: e.close_loc,
                    is_multi_line: !e.is_tag_single_line,
                    // Enable tree shaking
                    can_be_unwrapped_if_unused: !self.options.ignore_dce_annotations && !self.options.jsx.side_effects,
                    ..Default::default()
                })),
            },
            ExprOut::default(),
        )
    }

    pub(super) fn visit_template(&mut self, loc: Loc, mut e: arena::Box<'a, ETemplate<'a>>) -> (Expr<'a>, ExprOut<'a>) {
        if e.legacy_octal_loc.start > 0 {
            self.log.add_error(
                Some(&mut self.tracker),
                self.source.range_of_legacy_octal_escape(e.legacy_octal_loc),
                "Legacy octal escape sequences cannot be used in template literals",
            );
        }

        let mut tag_this_func = None;
        let mut tag_wrap_func = None;
        if let Some(tag) = &mut e.tag_or_nil {
            // Capture the value for "this" if the tag is a lowered optional chain.
            // We'll need to manually apply this value later to preserve semantics.
            let tag_is_lowered_optional_chain = self.options.unsupported_js_features.has(compat::OPTIONAL_CHAIN)
                && match &tag.data {
                    E::EDot(target) => target.optional_chain != OptionalChainNone,
                    E::EIndex(target) => target.optional_chain != OptionalChainNone,
                    _ => false,
                };
            let (mut tag, tag_out) = self.visit_expr_in_out(
                tag.take(),
                ExprIn {
                    is_template_tag: true,
                    store_this_arg_for_parent_optional_chain: tag_is_lowered_optional_chain,
                    ..Default::default()
                },
            );
            tag_this_func = tag_out.this_arg_func;
            tag_wrap_func = tag_out.this_arg_wrap_func;

            // Copy the call side effect flag over if this is a known target
            if let E::EIdentifier(id) = &tag.data {
                if self.symbols[id.r#ref.inner_index as usize].flags.has(ast::CALL_CAN_BE_UNWRAPPED_IF_UNUSED) {
                    e.can_be_unwrapped_if_unused = true;
                }
            }

            // The value of "this" must be manually preserved for private member
            // accesses inside template tag expressions such as "this.#foo``".
            // The private member "this.#foo" must see the value of "this".
            if let Some((target, private_loc, private)) = self.extract_private_index(&mut tag) {
                // "foo.#bar`123`" => "__privateGet(_a = foo, #bar).bind(_a)`123`"
                let target_loc = target.loc;
                let mut captured = self.capture_value_with_possible_side_effects(
                    target_loc,
                    2,
                    target,
                    CaptureValueMode::ValueCouldBeMutated,
                );
                let first = captured.value(self);
                let get = self.lower_private_get(first, private_loc, &private);
                let second = captured.value(self);
                tag = captured.wrap(
                    self.alloc,
                    Some(Expr {
                        loc: target_loc,
                        data: E::ECall(self.alloc.new_box(ECall {
                            target: Expr {
                                loc: target_loc,
                                data: E::EDot(self.alloc.new_box(EDot {
                                    target: get,
                                    name: "bind",
                                    name_loc: target_loc,
                                    ..Default::default()
                                })),
                            },
                            args: self.alloc.vec_from_iter([second]),
                            kind: TargetWasOriginallyPropertyAccess,
                            ..Default::default()
                        })),
                    }),
                );
            }
            e.tag_or_nil = Some(tag);
        }

        for part in &mut e.parts {
            part.value = self.visit_expr(part.value.take());
        }

        // When mangling, inline string values into the template literal. Note that
        // it may no longer be a template literal after this point (it may turn into
        // a plain string literal instead).
        let expr = if self.should_fold_type_script_constant_expressions || self.options.minify_syntax {
            inline_primitives_into_template(self.alloc, loc, e)
        } else {
            Expr { loc, data: E::ETemplate(e) }
        };

        let mut should_lower_template_literal = self.options.unsupported_js_features.has(compat::TEMPLATE_LITERAL);

        // If the tag was originally an optional chaining property access, then
        // we'll need to lower this template literal as well to preserve the value
        // for "this".
        if tag_this_func.is_some() {
            should_lower_template_literal = true;
        }

        // Lower tagged template literals that include "</script"
        // since we won't be able to escape it without lowering it
        if !should_lower_template_literal && !self.options.unsupported_js_features.has(compat::INLINE_SCRIPT) {
            if let E::ETemplate(e) = &expr.data {
                if e.tag_or_nil.is_some()
                    && (contains_closing_script_tag(e.head_raw)
                        || e.parts.iter().any(|part| contains_closing_script_tag(part.tail_raw)))
                {
                    should_lower_template_literal = true;
                }
            }
        }

        // Convert template literals to older syntax if this is still a template literal
        if should_lower_template_literal {
            if let E::ETemplate(e) = expr.data {
                return (self.lower_template_literal(loc, e, tag_this_func, tag_wrap_func), ExprOut::default());
            }
        }
        (expr, ExprOut::default())
    }
}
