//! The expression half of the parse pass (js_parser.go:2166–5600).
use super::ts_parser::*;
use super::*;
use js_ast::*;
use js_lexer::*;
use std::borrow::Cow;
use AwaitOrYield::*;

#[derive(Default)]
pub(super) struct PropertyOpts<'a> {
    pub(super) decorators: arena::Vec<'a, Decorator<'a>>,
    pub(super) decorator_scope: Option<ScopeId>,
    pub(super) decorator_context: DecoratorContextFlags,
    pub(super) async_range: Range,
    pub(super) generator_range: Range,
    pub(super) ts_declare_range: Range,
    pub(super) class_keyword: Range,
    pub(super) is_async: bool,
    pub(super) is_generator: bool,
    // Class-related options
    pub(super) is_static: bool,
    pub(super) is_ts_abstract: bool,
    pub(super) is_class: bool,
    pub(super) class_has_extends: bool,
}

impl<'a> Parser<'a> {
    // Note: An escaped identifier owns the decoded text. Only copy that case.
    pub(super) fn name_text(&self, name: &MaybeSubstring<'a>) -> &'a str {
        match &name.string {
            Cow::Borrowed(s) => s,
            Cow::Owned(s) => self.alloc.str(s),
        }
    }

    pub(super) fn current_name_ref(&mut self) -> Ref {
        let name = std::mem::take(&mut self.lexer.identifier);
        let r = self.store_identifier_in_ref(&name, self.lexer.raw());
        self.lexer.identifier = name;
        r
    }
}

impl<'a> Parser<'a> {
    pub(super) fn parse_property(
        &mut self,
        start_loc: Loc,
        mut kind: PropertyKind,
        mut opts: PropertyOpts<'a>,
        mut errors: Option<&mut DeferredErrors>,
    ) -> LexResult<Option<Property<'a>>> {
        let mut flags = PropertyFlags::default();
        let mut key;
        let mut close_bracket_loc = Loc::default();
        let key_range = self.lexer.range();
        match self.lexer.token {
            TNumericLiteral => {
                key = Expr { loc: self.lexer.loc(), data: E::ENumber(ENumber { value: self.lexer.number }) };
                self.check_for_legacy_octal_literal(&key);
                self.lexer.next()?;
            }
            TStringLiteral => {
                key = self.parse_string_literal()?;
                if !self.options.minify_syntax {
                    flags |= PROPERTY_PREFER_QUOTED_KEY;
                }
            }
            TBigIntegerLiteral => {
                key = self.parse_big_int_or_string_if_unsupported();
                self.lexer.next()?;
            }
            TPrivateIdentifier => {
                if self.options.ts.parse
                    && self.options.ts.config.experimental_decorators == config::True
                    && !opts.decorators.is_empty()
                {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        self.lexer.range(),
                        "TypeScript experimental decorators cannot be used on private identifiers",
                    );
                } else if !opts.is_class {
                    return Err(self.lexer.expected(TIdentifier));
                } else if opts.ts_declare_range.len != 0 {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        opts.ts_declare_range,
                        "\"declare\" cannot be used with a private identifier",
                    );
                }
                let r#ref = self.current_name_ref();
                key = Expr {
                    loc: self.lexer.loc(),
                    data: E::EPrivateIdentifier(self.alloc.new_box(EPrivateIdentifier { r#ref })),
                };
                self.report_private_name_usage(self.load_name_from_ref(r#ref));
                self.lexer.next()?;
            }
            TOpenBracket => {
                flags |= PROPERTY_IS_COMPUTED;
                self.mark_syntax_feature(compat::OBJECT_EXTENSIONS, self.lexer.range());
                self.lexer.next()?;
                let was_identifier = self.lexer.token == TIdentifier;
                let expr = self.parse_expr(LComma)?;

                // Handle index signatures
                if self.options.ts.parse
                    && self.lexer.token == TColon
                    && was_identifier
                    && opts.is_class
                    && matches!(expr.data, E::EIdentifier(_))
                {
                    if opts.ts_declare_range.len != 0 {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            opts.ts_declare_range,
                            "\"declare\" cannot be used with an index signature",
                        );
                    }

                    // "[key: string]: any;"
                    self.lexer.next()?;
                    self.skip_type_script_type(LLowest)?;
                    self.lexer.expect(TCloseBracket)?;
                    self.lexer.expect(TColon)?;
                    self.skip_type_script_type(LLowest)?;
                    self.lexer.expect_or_insert_semicolon()?;

                    // Skip this property entirely
                    return Ok(None);
                }
                close_bracket_loc = self.save_expr_comments_here();
                self.lexer.expect(TCloseBracket)?;
                key = expr;
            }
            TAsterisk => {
                if kind != PropertyField && (kind != PropertyMethod || opts.is_generator) {
                    return Err(self.lexer.unexpected());
                }
                opts.is_generator = true;
                opts.generator_range = self.lexer.range();
                self.lexer.next()?;
                return self.parse_property(start_loc, PropertyMethod, opts, errors);
            }
            _ => {
                let name = self.lexer.identifier.clone();
                let raw = self.lexer.raw();
                let name_range = self.lexer.range();
                if !self.lexer.is_identifier_or_keyword() {
                    self.lexer.expect(TIdentifier)?;
                }
                self.lexer.next()?;

                // Support contextual keywords
                if kind == PropertyField {
                    // Does the following token look like a key?
                    let could_be_modifier_keyword = self.lexer.is_identifier_or_keyword()
                        || match self.lexer.token {
                            TOpenBracket | TNumericLiteral | TStringLiteral | TPrivateIdentifier => true,
                            TAsterisk => opts.is_async || (raw != b"get" && raw != b"set"),
                            _ => false,
                        };
                    // If so, check for a modifier keyword
                    if could_be_modifier_keyword {
                        match raw {
                            b"get" if !opts.is_async => {
                                self.mark_syntax_feature(compat::OBJECT_ACCESSORS, name_range);
                                return self.parse_property(start_loc, PropertyGetter, opts, None);
                            }
                            b"set" if !opts.is_async => {
                                self.mark_syntax_feature(compat::OBJECT_ACCESSORS, name_range);
                                return self.parse_property(start_loc, PropertySetter, opts, None);
                            }
                            b"accessor" if !self.lexer.has_newline_before && !opts.is_async && opts.is_class => {
                                return self.parse_property(start_loc, PropertyAutoAccessor, opts, None);
                            }
                            b"async" if !self.lexer.has_newline_before && !opts.is_async => {
                                opts.is_async = true;
                                opts.async_range = name_range;
                                return self.parse_property(start_loc, PropertyMethod, opts, None);
                            }
                            b"static" if !opts.is_static && !opts.is_async && opts.is_class => {
                                opts.is_static = true;
                                return self.parse_property(start_loc, kind, opts, None);
                            }
                            b"declare" | b"abstract"
                                if !self.lexer.has_newline_before
                                    && opts.is_class
                                    && self.options.ts.parse
                                    && (if raw == b"declare" {
                                        opts.ts_declare_range.len == 0
                                    } else {
                                        !opts.is_ts_abstract
                                    }) =>
                            {
                                if raw == b"declare" {
                                    opts.ts_declare_range = name_range;
                                } else {
                                    opts.is_ts_abstract = true;
                                }
                                let scope_index = self.scopes_in_order.len();
                                let has_decorators = !opts.decorators.is_empty();
                                if let Some(mut prop) = self.parse_property(start_loc, kind, opts, None)? {
                                    if prop.kind == PropertyField
                                        && prop.value_or_nil.is_none()
                                        && self.options.ts.config.experimental_decorators == config::True
                                        && has_decorators
                                    {
                                        // If this is a well-formed class field with the "declare" keyword,
                                        // only keep the declaration to preserve its side-effects when
                                        // there are TypeScript experimental decorators present:
                                        //
                                        //   class Foo {
                                        //     // Remove this
                                        //     declare [(console.log('side effect 1'), 'foo')]
                                        //
                                        //     // Keep this
                                        //     @decorator(console.log('side effect 2')) declare bar
                                        //   }
                                        //
                                        // This behavior is surprisingly somehow valid with TypeScript
                                        // experimental decorators, which was possibly by accident.
                                        // TypeScript does not allow this with JavaScript decorators.
                                        //
                                        // References:
                                        //
                                        //   https://github.com/evanw/esbuild/issues/1675
                                        //   https://github.com/microsoft/TypeScript/issues/46345
                                        //
                                        // If this is a well-formed class field with the "abstract" keyword,
                                        // only keep the declaration to preserve its side-effects when
                                        // there are TypeScript experimental decorators present:
                                        //
                                        //   abstract class Foo {
                                        //     // Remove this
                                        //     abstract [(console.log('side effect 1'), 'foo')]
                                        //
                                        //     // Keep this
                                        //     @decorator(console.log('side effect 2')) abstract bar
                                        //   }
                                        //
                                        // This behavior is valid with TypeScript experimental decorators.
                                        // TypeScript does not allow this with JavaScript decorators.
                                        //
                                        // References:
                                        //
                                        //   https://github.com/evanw/esbuild/issues/3684
                                        //
                                        prop.kind = PropertyDeclareOrAbstract;
                                        return Ok(Some(prop));
                                    }
                                }
                                self.discard_scopes_up_to(scope_index);
                                return Ok(None);
                            }
                            b"private" | b"protected" | b"public" | b"readonly" | b"override"
                                if opts.is_class && self.options.ts.parse =>
                            {
                                // Skip over TypeScript keywords
                                return self.parse_property(start_loc, kind, opts, None);
                            }
                            _ => {}
                        }
                    } else if self.lexer.token == TOpenBrace && name.string == "static" && opts.decorators.is_empty() {
                        let loc = self.lexer.loc();
                        self.lexer.next()?;
                        let old = std::mem::replace(
                            &mut self.fn_or_arrow_data_parse,
                            FnOrArrowDataParse {
                                is_return_disallowed: true,
                                allow_super_property: true,
                                r#await: ForbidAll,
                                ..Default::default()
                            },
                        );
                        self.push_scope_for_parse_pass(ScopeClassStaticInit, loc);
                        let stmts = self.parse_stmts_up_to(TCloseBrace, ParseStmtOpts::default())?;
                        self.pop_scope();
                        self.fn_or_arrow_data_parse = old;
                        let close_brace_loc = self.lexer.loc();
                        self.lexer.expect(TCloseBrace)?;
                        return Ok(Some(Property {
                            kind: PropertyClassStaticBlock,
                            loc: start_loc,
                            class_static_block: Some(
                                self.alloc.new_box(ClassStaticBlock { loc, block: SBlock { stmts, close_brace_loc } }),
                            ),
                            ..Default::default()
                        }));
                    }
                }
                let bytes = self.identifier_bytes(&name, raw);
                let text = name.string.as_ref();
                key = if self.is_mangled_prop(bytes) {
                    Expr {
                        loc: name_range.loc,
                        data: E::ENameOfSymbol(self.alloc.new_box(ENameOfSymbol {
                            r#ref: self.store_identifier_in_ref(&name, raw),
                            has_property_key_comment: true,
                        })),
                    }
                } else {
                    Expr {
                        loc: name_range.loc,
                        data: E::EString(
                            self.alloc.new_box(EString { value: self.identifier_utf16(text), ..Default::default() }),
                        ),
                    }
                };

                // Parse a shorthand property
                if !opts.is_class
                    && kind == PropertyField
                    && !matches!(self.lexer.token, TColon | TOpenParen | TLessThan)
                    && keywords(text.as_bytes()).is_none()
                {
                    // Forbid invalid identifiers
                    if (self.fn_or_arrow_data_parse.r#await != AllowIdent && text == "await")
                        || (self.fn_or_arrow_data_parse.r#yield != AllowIdent && text == "yield")
                    {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            name_range,
                            format!("Cannot use {} as an identifier here:", go_std::strconv::quote_str(text)),
                        );
                    }
                    let r#ref = self.store_identifier_in_ref(&name, raw);
                    let value = Expr {
                        loc: key.loc,
                        data: E::EIdentifier(self.alloc.new_box(EIdentifier { r#ref, ..Default::default() })),
                    };
                    // Destructuring patterns have an optional default value
                    let mut initializer_or_nil = None;
                    if let Some(errors) = errors.as_mut() {
                        if self.lexer.token == TEquals {
                            errors.invalid_expr_default_value = self.lexer.range();
                            self.lexer.next()?;
                            initializer_or_nil = Some(self.parse_expr(LComma)?);
                        }
                    }
                    return Ok(Some(Property {
                        kind,
                        loc: start_loc,
                        key,
                        value_or_nil: Some(value),
                        initializer_or_nil,
                        flags: PROPERTY_WAS_SHORTHAND,
                        ..Default::default()
                    }));
                }
            }
        }

        let mut has_type_parameters = false;
        let mut has_definite_assignment_assertion_operator = false;
        if self.options.ts.parse {
            if opts.is_class {
                if self.lexer.token == TQuestion {
                    // "class X { foo?: number }"
                    // "class X { foo?(): number }"
                    self.lexer.next()?;
                } else if self.lexer.token == TExclamation
                    && !self.lexer.has_newline_before
                    && matches!(kind, PropertyField | PropertyAutoAccessor)
                {
                    // "class X { foo!: number }"
                    self.lexer.next()?;
                    has_definite_assignment_assertion_operator = true;
                }
            }
            // "class X { foo?<T>(): T }"
            // "const x = { foo<T>(): T {} }"
            if !has_definite_assignment_assertion_operator && kind != PropertyAutoAccessor {
                has_type_parameters =
                    self.skip_type_script_type_parameters(ALLOW_CONST_MODIFIER)? != DidNotSkipAnything;
            }
        }
        // Parse a class field with an optional initial value
        if kind == PropertyAutoAccessor
            || (opts.is_class
                && kind == PropertyField
                && !has_type_parameters
                && (self.lexer.token != TOpenParen || has_definite_assignment_assertion_operator))
        {
            let mut initializer_or_nil = None;

            // Forbid the names "constructor" and "prototype" in some cases
            if !flags.has(PROPERTY_IS_COMPUTED) {
                if let E::EString(s) = &key.data {
                    if helpers::utf16_equals_string(s.value, "constructor")
                        || (opts.is_static && helpers::utf16_equals_string(s.value, "prototype"))
                    {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            key_range,
                            format!(
                                "Invalid field name {}",
                                go_std::strconv::quote(&helpers::utf16_to_string(s.value))
                            ),
                        );
                    }
                }
            }

            // Skip over types
            if self.options.ts.parse && self.lexer.token == TColon {
                self.lexer.next()?;
                self.skip_type_script_type(LLowest)?;
            }
            if self.lexer.token == TEquals {
                self.lexer.next()?;
                // "this" and "super" property access is allowed in field initializers
                let old_this = self.fn_or_arrow_data_parse.is_this_disallowed;
                let old_super = self.fn_or_arrow_data_parse.allow_super_property;
                self.fn_or_arrow_data_parse.is_this_disallowed = false;
                self.fn_or_arrow_data_parse.allow_super_property = true;
                initializer_or_nil = Some(self.parse_expr(LComma)?);
                self.fn_or_arrow_data_parse.is_this_disallowed = old_this;
                self.fn_or_arrow_data_parse.allow_super_property = old_super;
            }
            // Special-case private identifiers
            if let E::EPrivateIdentifier(private) = &mut key.data {
                let name = self.load_name_from_ref(private.r#ref);
                if name == b"#constructor" {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        key_range,
                        format!("Invalid field name {}", go_std::strconv::quote(name)),
                    );
                }
                if kind == PropertyAutoAccessor {
                    let declare =
                        if opts.is_static { ast::SymbolPrivateStaticGetSetPair } else { ast::SymbolPrivateGetSetPair };
                    private.r#ref = self.declare_symbol(declare, key.loc, name);
                    let get = self.new_symbol(ast::SymbolOther, self.private_symbol_name(name, b"_get"));
                    let set = self.new_symbol(ast::SymbolOther, self.private_symbol_name(name, b"_set"));
                    self.private_getters.insert(private.r#ref, get);
                    self.private_setters.insert(private.r#ref, set);
                } else {
                    let declare = if opts.is_static { ast::SymbolPrivateStaticField } else { ast::SymbolPrivateField };
                    private.r#ref = self.declare_symbol(declare, key.loc, name);
                }
            }
            self.lexer.expect_or_insert_semicolon()?;
            if opts.is_static {
                flags |= PROPERTY_IS_STATIC;
            }
            return Ok(Some(Property {
                decorators: opts.decorators,
                loc: start_loc,
                kind,
                flags,
                key,
                initializer_or_nil,
                close_bracket_loc,
                ..Default::default()
            }));
        }

        // Parse a method expression
        if self.lexer.token == TOpenParen || kind.is_method_definition() || opts.is_class {
            let mut has_error = false;
            if opts.ts_declare_range.len != 0 {
                let what = match kind {
                    PropertyGetter => "getter",
                    PropertySetter => "setter",
                    _ => "method",
                };
                self.log.add_error(
                    Some(&mut self.tracker),
                    opts.ts_declare_range,
                    format!("\"declare\" cannot be used with a {what}"),
                );
                has_error = true;
            }
            if opts.is_async && self.mark_async_fn(opts.async_range, opts.is_generator) {
                has_error = true;
            }
            if !has_error && opts.is_generator && self.mark_syntax_feature(compat::GENERATOR, opts.generator_range) {
                has_error = true;
            }
            if !has_error && self.lexer.token == TOpenParen && !matches!(kind, PropertyGetter | PropertySetter) {
                self.mark_syntax_feature(compat::OBJECT_EXTENSIONS, self.lexer.range());
            }
            let loc = self.lexer.loc();
            let scope_index = self.push_scope_for_parse_pass(ScopeFunctionArgs, loc);
            let mut is_constructor = false;

            // Forbid the names "constructor" and "prototype" in some cases
            if opts.is_class && !flags.has(PROPERTY_IS_COMPUTED) {
                if let E::EString(s) = &key.data {
                    if !opts.is_static && helpers::utf16_equals_string(s.value, "constructor") {
                        let message = match kind {
                            PropertyGetter => Some("Class constructor cannot be a getter"),
                            PropertySetter => Some("Class constructor cannot be a setter"),
                            _ if opts.is_async => Some("Class constructor cannot be an async function"),
                            _ if opts.is_generator => Some("Class constructor cannot be a generator"),
                            _ => None,
                        };
                        if let Some(message) = message {
                            self.log.add_error(Some(&mut self.tracker), key_range, message);
                        } else {
                            is_constructor = true;
                        }
                    } else if opts.is_static && helpers::utf16_equals_string(s.value, "prototype") {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            key_range,
                            "Invalid static method name \"prototype\"",
                        );
                    }
                }
            }
            let (mut function, had_body) = self.parse_fn(
                None,
                opts.class_keyword,
                opts.decorator_context,
                FnOrArrowDataParse {
                    needs_async_loc: key.loc,
                    async_range: opts.async_range,
                    r#await: if opts.is_async { AllowExpr } else { AllowIdent },
                    r#yield: if opts.is_generator { AllowExpr } else { AllowIdent },
                    allow_super_call: opts.class_has_extends && is_constructor,
                    allow_super_property: true,
                    decorator_scope: opts.decorator_scope,
                    is_constructor,
                    // Only allow omitting the body if we're parsing TypeScript class
                    allow_missing_body_for_type_script: self.options.ts.parse && opts.is_class,
                    ..Default::default()
                },
            )?;

            // "class Foo { foo(): void; foo(): void {} }"
            if !had_body {
                // Skip this property entirely
                self.pop_and_discard_scope(scope_index);
                return Ok(None);
            }
            self.pop_scope();
            function.is_unique_formal_parameters = true;

            // Enforce argument rules for accessors
            match kind {
                PropertyGetter => {
                    if let Some(arg) = function.args.first() {
                        let r = range_of_identifier(self.source, arg.binding.loc);
                        let name = self.key_name_for_error(&key);
                        self.log.add_error(
                            Some(&mut self.tracker),
                            r,
                            format!("Getter {name} must have zero arguments"),
                        );
                    }
                }
                PropertySetter => {
                    if function.args.len() != 1 {
                        let r = range_of_identifier(
                            self.source,
                            function.args.get(1).map_or(key.loc, |arg| arg.binding.loc),
                        );
                        let name = self.key_name_for_error(&key);
                        self.log.add_error(
                            Some(&mut self.tracker),
                            r,
                            format!("Setter {name} must have exactly one argument"),
                        );
                    }
                }
                _ => kind = PropertyMethod,
            }

            // Special-case private identifiers
            if let E::EPrivateIdentifier(private) = &mut key.data {
                let (declare, suffix): (_, &[u8]) = match kind {
                    PropertyGetter => {
                        (if opts.is_static { ast::SymbolPrivateStaticGet } else { ast::SymbolPrivateGet }, b"_get")
                    }
                    PropertySetter => {
                        (if opts.is_static { ast::SymbolPrivateStaticSet } else { ast::SymbolPrivateSet }, b"_set")
                    }
                    _ => {
                        (if opts.is_static { ast::SymbolPrivateStaticMethod } else { ast::SymbolPrivateMethod }, b"_fn")
                    }
                };
                let name = self.load_name_from_ref(private.r#ref);
                if name == b"#constructor" {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        key_range,
                        format!("Invalid method name {}", go_std::strconv::quote(name)),
                    );
                }
                private.r#ref = self.declare_symbol(declare, key.loc, name);
                let method_ref = self.new_symbol(ast::SymbolOther, self.private_symbol_name(name, suffix));
                if kind == PropertySetter {
                    self.private_setters.insert(private.r#ref, method_ref);
                } else {
                    self.private_getters.insert(private.r#ref, method_ref);
                }
            }
            if opts.is_static {
                flags |= PROPERTY_IS_STATIC;
            }
            let value = Expr {
                loc,
                data: E::EFunction(self.alloc.new_box(EFunction { r#fn: function, ..Default::default() })),
            };
            return Ok(Some(Property {
                decorators: opts.decorators,
                loc: start_loc,
                kind,
                flags,
                key,
                value_or_nil: Some(value),
                close_bracket_loc,
                ..Default::default()
            }));
        }

        // Parse an object key/value pair
        self.lexer.expect(TColon)?;
        let value = self.parse_expr_common(LComma, errors, ExprFlag::default())?;
        Ok(Some(Property {
            loc: start_loc,
            kind,
            flags,
            key,
            value_or_nil: Some(value),
            close_bracket_loc,
            ..Default::default()
        }))
    }
}

impl<'a> Parser<'a> {
    #[cfg(test)]
    pub(super) fn parse_property_binding(&mut self) -> LexResult<PropertyBinding<'a>> {
        let (mut property, needs_value) = self.parse_property_binding_head()?;
        if needs_value {
            property.value = self.parse_binding(ParseBindingOpts::default())?;
            if self.lexer.token == TEquals {
                self.lexer.next()?;
                property.default_value_or_nil = Some(self.parse_expr(LComma)?);
            }
        }
        Ok(property)
    }

    // Note: Suspend after the colon so parse_binding can parse nested
    // patterns on an explicit stack. Shorthand and spread are already done.
    pub(super) fn parse_property_binding_head(&mut self) -> LexResult<(PropertyBinding<'a>, bool)> {
        let key;
        let mut close_bracket_loc = Loc::default();
        let mut is_computed = false;
        let mut prefer_quoted_key = false;
        let loc = self.lexer.loc();
        match self.lexer.token {
            TDotDotDot => {
                self.lexer.next()?;
                let value = Binding {
                    loc: self.save_expr_comments_here(),
                    data: B::BIdentifier(BIdentifier { r#ref: self.current_name_ref() }),
                };
                self.lexer.expect(TIdentifier)?;
                return Ok((PropertyBinding { loc, is_spread: true, value, ..Default::default() }, false));
            }
            TNumericLiteral => {
                key = Expr { loc: self.lexer.loc(), data: E::ENumber(ENumber { value: self.lexer.number }) };
                self.check_for_legacy_octal_literal(&key);
                self.lexer.next()?;
            }
            TStringLiteral => {
                key = self.parse_string_literal()?;
                prefer_quoted_key = !self.options.minify_syntax;
            }
            TBigIntegerLiteral => {
                key = self.parse_big_int_or_string_if_unsupported();
                self.lexer.next()?;
            }
            TOpenBracket => {
                is_computed = true;
                self.lexer.next()?;
                key = self.parse_expr(LComma)?;
                close_bracket_loc = self.save_expr_comments_here();
                self.lexer.expect(TCloseBracket)?;
            }
            _ => {
                let name = self.lexer.identifier.clone();
                let raw = self.lexer.raw();
                let name_range = self.lexer.range();
                if !self.lexer.is_identifier_or_keyword() {
                    self.lexer.expect(TIdentifier)?;
                }
                self.lexer.next()?;
                let bytes = self.identifier_bytes(&name, raw);
                let text = name.string.as_ref();
                key = if self.is_mangled_prop(bytes) {
                    Expr {
                        loc: name_range.loc,
                        data: E::ENameOfSymbol(self.alloc.new_box(ENameOfSymbol {
                            r#ref: self.store_identifier_in_ref(&name, raw),
                            ..Default::default()
                        })),
                    }
                } else {
                    Expr {
                        loc: name_range.loc,
                        data: E::EString(
                            self.alloc.new_box(EString { value: self.identifier_utf16(text), ..Default::default() }),
                        ),
                    }
                };
                if !matches!(self.lexer.token, TColon | TOpenParen) {
                    // Forbid invalid identifiers
                    if (self.fn_or_arrow_data_parse.r#await != AllowIdent && text == "await")
                        || (self.fn_or_arrow_data_parse.r#yield != AllowIdent && text == "yield")
                    {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            name_range,
                            format!("Cannot use {} as an identifier here:", go_std::strconv::quote_str(text)),
                        );
                    }
                    let r#ref = self.store_identifier_in_ref(&name, raw);
                    let value = Binding { loc: name_range.loc, data: B::BIdentifier(BIdentifier { r#ref }) };
                    let mut default_value_or_nil = None;
                    if self.lexer.token == TEquals {
                        self.lexer.next()?;
                        default_value_or_nil = Some(self.parse_expr(LComma)?);
                    }
                    return Ok((
                        PropertyBinding { loc, key, value, default_value_or_nil, ..Default::default() },
                        false,
                    ));
                }
            }
        }
        self.lexer.expect(TColon)?;
        Ok((
            PropertyBinding { loc, is_computed, prefer_quoted_key, key, close_bracket_loc, ..Default::default() },
            true,
        ))
    }

    // Note: Append the suffix directly in the arena, omitting the leading '#'.
    fn private_symbol_name(&self, name: &[u8], suffix: &[u8]) -> &'a [u8] {
        let stem = &name[1..];
        let mut bytes = stem.iter().chain(suffix);
        self.alloc.slice_from_iter((0..stem.len() + suffix.len()).map(|_| *bytes.next().unwrap()))
    }

    pub(super) fn identifier_utf16(&self, text: &str) -> &'a [u16] {
        // Note: Write directly into the arena instead of allocating a temporary Vec.
        if text.is_ascii() {
            return self.alloc.slice_from_iter(text.bytes().map(u16::from));
        }
        let mut units = text.encode_utf16();
        self.alloc.slice_from_iter((0..units.clone().count()).map(|_| units.next().unwrap()))
    }
}

#[derive(PartialEq, Eq)]
enum WasOriginallyDotOrIndex {
    WasOriginallyDot,
    WasOriginallyIndex,
}
use WasOriginallyDotOrIndex::*;

impl<'a> Parser<'a> {
    fn dot_or_mangled_prop_parse(
        &mut self,
        target: Expr<'a>,
        name: &MaybeSubstring<'a>,
        name_loc: Loc,
        optional_chain: OptionalChain,
        original: WasOriginallyDotOrIndex,
    ) -> E<'a> {
        let text = self.name_text(name);
        if (original != WasOriginallyIndex || self.options.mangle_quoted) && self.is_mangled_prop(text.as_bytes()) {
            return E::EIndex(self.alloc.new_box(EIndex {
                target,
                index: Expr {
                    loc: name_loc,
                    data: E::ENameOfSymbol(
                        self.alloc.new_box(ENameOfSymbol { r#ref: self.store_name_in_ref(name), ..Default::default() }),
                    ),
                },
                optional_chain,
                ..Default::default()
            }));
        }
        E::EDot(self.alloc.new_box(EDot { target, name: text, name_loc, optional_chain, ..Default::default() }))
    }

    pub(super) fn dot_or_mangled_prop_visit(&mut self, target: Expr<'a>, name: &'a str, name_loc: Loc) -> E<'a> {
        if self.is_mangled_prop(name.as_bytes()) {
            return E::EIndex(self.alloc.new_box(EIndex {
                target,
                index: Expr {
                    loc: name_loc,
                    data: E::ENameOfSymbol(self.alloc.new_box(ENameOfSymbol {
                        r#ref: self.symbol_for_mangled_prop(name.as_bytes()),
                        ..Default::default()
                    })),
                },
                ..Default::default()
            }));
        }
        E::EDot(self.alloc.new_box(EDot { target, name, name_loc, ..Default::default() }))
    }

    pub(super) fn parse_arrow_body(
        &mut self,
        mut args: arena::Vec<'a, Arg<'a>>,
        mut data: FnOrArrowDataParse,
    ) -> LexResult<arena::Box<'a, EArrow<'a>>> {
        let arrow_loc = self.lexer.loc();

        // Newlines are not allowed before "=>"
        if self.lexer.has_newline_before {
            self.log.add_error(Some(&mut self.tracker), self.lexer.range(), "Unexpected newline before \"=>\"");
            return Err(LexerPanic);
        }
        self.lexer.expect(TEqualsGreaterThan)?;
        for arg in args.iter_mut() {
            self.declare_binding(ast::SymbolHoisted, &mut arg.binding, &ParseStmtOpts::default());
        }

        // The ability to use "this" and "super" is inherited by arrow functions
        data.is_this_disallowed = self.fn_or_arrow_data_parse.is_this_disallowed;
        data.allow_super_call = self.fn_or_arrow_data_parse.allow_super_call;
        data.allow_super_property = self.fn_or_arrow_data_parse.allow_super_property;
        if self.lexer.token == TOpenBrace {
            let body = self.parse_fn_body(data)?;
            self.after_arrow_body_loc = self.lexer.loc();
            return Ok(self.alloc.new_box(EArrow { args, body, ..Default::default() }));
        }
        self.push_scope_for_parse_pass(ScopeFunctionBody, arrow_loc);
        let old = std::mem::replace(&mut self.fn_or_arrow_data_parse, data);
        let result = self.parse_expr(LComma);
        // Note: Only popScope is deferred in Go, even on a lexer error.
        if result.is_ok() {
            self.fn_or_arrow_data_parse = old;
        }
        self.pop_scope();
        let expr = result?;
        let stmts = self.alloc.vec_from_iter([Stmt {
            loc: expr.loc,
            data: S::SReturn(self.alloc.new_box(SReturn { value_or_nil: Some(expr) })),
        }]);
        Ok(self.alloc.new_box(EArrow {
            args,
            prefer_expr: true,
            body: FnBody { loc: arrow_loc, block: SBlock { stmts, ..Default::default() } },
            ..Default::default()
        }))
    }

    fn check_for_arrow_after_the_current_token(&mut self) -> bool {
        let old = self.lexer.snapshot();
        self.lexer.is_log_disabled = true;
        // Implement backtracking by restoring the lexer's memory to its original state
        let is_arrow = self.lexer.next().is_ok() && self.lexer.token == TEqualsGreaterThan;
        self.lexer.restore(old);
        is_arrow
    }

    // This parses an expression. This assumes we've already parsed the "async"
    // keyword and are currently looking at the following token.
    pub(super) fn parse_async_prefix_expr(
        &mut self,
        async_range: Range,
        level: L,
        flags: ExprFlag,
    ) -> LexResult<Expr<'a>> {
        let loc = async_range.loc;
        // "async function() {}"
        if !self.lexer.has_newline_before && self.lexer.token == TFunction {
            return self.parse_fn_expr(loc, true, async_range);
        }

        // Check the precedence level to avoid parsing an arrow function in
        // "new async () => {}". This also avoids parsing "new async()" as
        // "new (async())()" instead.
        if !self.lexer.has_newline_before && level < LMember {
            let token = self.lexer.token;
            match token {
                // "async => {}"
                TEqualsGreaterThan if level <= LAssign => {
                    let arg = Arg {
                        binding: Binding {
                            loc,
                            data: B::BIdentifier(BIdentifier { r#ref: self.store_allocated_name_in_ref(b"async") }),
                        },
                        ..Default::default()
                    };
                    self.push_scope_for_parse_pass(ScopeFunctionArgs, loc);
                    let result = self.parse_arrow_body(
                        self.alloc.vec_from_iter([arg]),
                        FnOrArrowDataParse { needs_async_loc: loc, ..Default::default() },
                    );
                    self.pop_scope();
                    return Ok(Expr { loc, data: E::EArrow(result?) });
                }
                // "async x => {}"
                TIdentifier if level <= LAssign => {
                    let mut is_arrow_fn = true;
                    if flags.has(EXPR_FLAG_FOR_LOOP_INIT) && self.lexer.identifier.string == "of" {
                        // See https://github.com/tc39/ecma262/issues/2034 for details

                        // "for (async of" is only an arrow function if the next token is "=>"
                        is_arrow_fn = self.check_for_arrow_after_the_current_token();

                        // Do not allow "for (async of []) ;" but do allow "for await (async of []) ;"
                        if !is_arrow_fn && !flags.has(EXPR_FLAG_FOR_AWAIT_LOOP_INIT) && self.lexer.raw() == b"of" {
                            let r = Range { loc, len: self.lexer.range().end() - loc.start };
                            self.log.add_error(
                                Some(&mut self.tracker),
                                r,
                                "For loop initializers cannot start with \"async of\"",
                            );
                            return Err(LexerPanic);
                        }
                    } else if self.options.ts.parse && self.lexer.token == TIdentifier {
                        // Make sure we can parse the following TypeScript code:
                        //
                        //   export function open(async?: boolean): void {
                        //     console.log(async as boolean)
                        //   }
                        //
                        // TypeScript solves this by using a two-token lookahead to check for
                        // "=>" after an identifier after the "async". This is done in
                        // "isUnParenthesizedAsyncArrowFunctionWorker" which was introduced
                        // here: https://github.com/microsoft/TypeScript/pull/8444
                        is_arrow_fn = self.check_for_arrow_after_the_current_token();
                    }
                    if is_arrow_fn {
                        self.mark_async_fn(async_range, false);
                        let r#ref = self.current_name_ref();
                        let needs_async_loc = self.lexer.loc();
                        let arg = Arg {
                            binding: Binding { loc: needs_async_loc, data: B::BIdentifier(BIdentifier { r#ref }) },
                            ..Default::default()
                        };
                        self.lexer.next()?;
                        self.push_scope_for_parse_pass(ScopeFunctionArgs, loc);
                        let result = self.parse_arrow_body(
                            self.alloc.vec_from_iter([arg]),
                            FnOrArrowDataParse { needs_async_loc, r#await: AllowExpr, ..Default::default() },
                        );
                        self.pop_scope();
                        let mut arrow = result?;
                        arrow.is_async = true;
                        return Ok(Expr { loc, data: E::EArrow(arrow) });
                    }
                }
                // "async()"
                // "async () => {}"
                TOpenParen => {
                    self.lexer.next()?;
                    return self.parse_paren_expr(loc, level, ParenExprOpts { async_range, ..Default::default() });
                }
                // "async<T>()"
                // "async <T>() => {}"
                TLessThan if self.options.ts.parse && (!self.options.jsx.parse || self.is_ts_arrow_fn_jsx()?) => {
                    let result = self.try_skip_type_script_type_parameters_then_open_paren_with_backtracking()?;
                    if result != DidNotSkipAnything {
                        self.lexer.next()?;
                        return self.parse_paren_expr(
                            loc,
                            level,
                            ParenExprOpts {
                                async_range,
                                force_arrow_fn: result == DefinitelyTypeParameters,
                                ..Default::default()
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        // "async"
        // "async + 1"
        Ok(Expr {
            loc,
            data: E::EIdentifier(
                self.alloc
                    .new_box(EIdentifier { r#ref: self.store_allocated_name_in_ref(b"async"), ..Default::default() }),
            ),
        })
    }

    fn parse_fn_expr(&mut self, loc: Loc, is_async: bool, async_range: Range) -> LexResult<Expr<'a>> {
        self.lexer.next()?;
        let is_generator = self.lexer.token == TAsterisk;
        let has_error = is_async && self.mark_async_fn(async_range, is_generator);
        if is_generator {
            if !has_error {
                self.mark_syntax_feature(compat::GENERATOR, self.lexer.range());
            }
            self.lexer.next()?;
        }
        let mut name = None;
        self.push_scope_for_parse_pass(ScopeFunctionArgs, loc);
        let result = (|| {
            // The name is optional
            if self.lexer.token == TIdentifier {
                // Don't declare the name "arguments" since it's shadowed and inaccessible
                let loc = self.lexer.loc();
                let text = self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
                let r#ref = if text != b"arguments" {
                    self.declare_symbol(ast::SymbolHoistedFunction, loc, text)
                } else {
                    self.new_symbol(ast::SymbolHoistedFunction, text)
                };
                name = Some(ast::LocRef { loc, r#ref });
                self.lexer.next()?;
            }

            // Even anonymous functions can have TypeScript type parameters
            if self.options.ts.parse {
                self.skip_type_script_type_parameters(ALLOW_CONST_MODIFIER)?;
            }
            let (function, _) = self.parse_fn(
                name,
                Range::default(),
                DecoratorContextFlags::default(),
                FnOrArrowDataParse {
                    needs_async_loc: loc,
                    async_range,
                    r#await: if is_async { AllowExpr } else { AllowIdent },
                    r#yield: if is_generator { AllowExpr } else { AllowIdent },
                    ..Default::default()
                },
            )?;
            self.validate_function_name(&function, FnKind::FnExpr);
            Ok(Expr { loc, data: E::EFunction(self.alloc.new_box(EFunction { r#fn: function, ..Default::default() })) })
        })();
        self.pop_scope();
        result
    }
}

#[derive(Default)]
struct ParenExprOpts {
    async_range: Range,
    force_arrow_fn: bool,
    is_after_question_and_before_colon: bool,
}

struct ParenFrame {
    loc: Loc,
    level: L,
    opts: ParenExprOpts,
    scope_index: usize,
    old_allow_in: bool,
    old_arrow_arg_errors: Option<DeferredArrowArgErrors>,
}

impl<'a> Parser<'a> {
    // This assumes that the open parenthesis has already been parsed by the caller
    fn parse_paren_expr(&mut self, mut loc: Loc, mut level: L, mut opts: ParenExprOpts) -> LexResult<Expr<'a>> {
        // Note: Go grows its stack for each nested parenthesis. Suspend the
        // first item of a parenthesized expression here and resume it after
        // its inner prefix has been parsed, including any following suffix.
        let mut outer = Vec::new();
        let mut frame = loop {
            // Push a scope assuming this is an arrow function. It may not be, in which
            // case we'll need to roll this change back. This has to be done ahead of
            // parsing the arguments instead of later on when we hit the "=>" token and
            // we know it's an arrow function because the arguments may have default
            // values that introduce new scopes and declare new symbols. If this is an
            // arrow function, then those new scopes will need to be parented under the
            // scope of the arrow function itself.
            let scope_index = self.push_scope_for_parse_pass(ScopeFunctionArgs, loc);
            // Allow "in" inside parentheses
            let old_allow_in = std::mem::replace(&mut self.allow_in, true);
            // Forbid "await" and "yield", but only for arrow functions
            let old_arrow_arg_errors =
                self.fn_or_arrow_data_parse.arrow_arg_errors.replace(DeferredArrowArgErrors::default());
            let frame = ParenFrame { loc, level, opts, scope_index, old_allow_in, old_arrow_arg_errors };
            if self.lexer.token != TOpenParen
                || self.lexer.has_comment_before.has(PURE_COMMENT_BEFORE | NO_SIDE_EFFECTS_COMMENT_BEFORE)
            {
                break frame;
            }
            self.latest_arrow_arg_loc = self.lexer.loc();
            loc = self.save_expr_comments_here();
            outer.push((frame, self.lexer.range()));
            self.lexer.next()?;
            level = LComma;
            opts = ParenExprOpts::default();
        };
        let mut inner = None;
        loop {
            let value = self.finish_paren_expr(frame, inner)?;
            let Some((parent, range)) = outer.pop() else { return Ok(value) };
            frame = parent;
            inner = Some((value, range));
        }
    }

    fn finish_paren_expr(&mut self, frame: ParenFrame, mut inner: Option<(Expr<'a>, Range)>) -> LexResult<Expr<'a>> {
        let ParenFrame { loc, level, opts, scope_index, old_allow_in, old_arrow_arg_errors } = frame;
        let mut items = self.alloc.new_vec();
        let mut errors = DeferredErrors::default();
        let mut spread_range = Range::default();
        let mut type_colon_range = Range::default();
        let mut comma_after_spread = Loc::default();
        let is_async = opts.async_range.len > 0;

        // Scan over the comma-separated arguments or expressions
        while inner.is_some() || self.lexer.token != TCloseParen {
            let item_loc = self.lexer.loc();
            let is_spread = inner.is_none() && self.lexer.token == TDotDotDot;
            if is_spread {
                spread_range = self.lexer.range();
                self.mark_syntax_feature(compat::REST_ARGUMENT, spread_range);
                self.lexer.next()?;
            }
            // We don't know yet whether these are arguments or expressions, so parse
            // a superset of the expression syntax. Errors about things that are valid
            // in one but not in the other are deferred.
            let mut item = if let Some((prefix, r)) = inner.take() {
                errors.invalid_parens.push(r);
                self.parse_suffix(prefix, LComma, Some(&mut errors), ExprFlag::default())?
            } else {
                self.latest_arrow_arg_loc = self.lexer.loc();
                self.parse_expr_or_bindings(LComma, &mut errors)?
            };
            if is_spread {
                item = Expr { loc: item_loc, data: E::ESpread(self.alloc.new_box(ESpread { value: item })) };
            }
            // Skip over types
            if self.options.ts.parse && self.lexer.token == TColon {
                type_colon_range = self.lexer.range();
                self.lexer.next()?;
                self.skip_type_script_type(LLowest)?;
            }
            // There may be a "=" after the type (but not after an "as" cast)
            if self.options.ts.parse
                && self.lexer.token == TEquals
                && self.lexer.loc() != self.forbid_suffix_after_as_loc
            {
                self.lexer.next()?;
                item = assign(self.alloc, item, self.parse_expr(LComma)?);
            }
            items.push(self.alloc, item);
            if self.lexer.token != TComma {
                break;
            }
            // Spread arguments must come last. If there's a spread argument followed
            // by a comma, throw an error if we use these expressions as bindings.
            if is_spread {
                comma_after_spread = self.lexer.loc();
            }
            // Eat the comma token
            self.lexer.next()?;
        }
        // The parenthetical construct must end with a close parenthesis
        self.lexer.expect(TCloseParen)?;
        // Restore "in" operator status before we parse the arrow function body
        self.allow_in = old_allow_in;
        // Also restore "await" and "yield" expression errors
        let arrow_arg_errors =
            std::mem::replace(&mut self.fn_or_arrow_data_parse.arrow_arg_errors, old_arrow_arg_errors).unwrap();

        // Are these arguments to an arrow function?
        let mut is_arrow_fn = self.lexer.token == TEqualsGreaterThan;
        if is_arrow_fn || opts.force_arrow_fn || (self.options.ts.parse && self.lexer.token == TColon) {
            // Arrow functions are not allowed inside certain expressions
            if level > LAssign {
                return Err(self.lexer.unexpected());
            }
            let mut invalid_log = InvalidLog::default();
            let mut args = self.alloc.vec_with_capacity(items.len());
            if is_async {
                self.mark_async_fn(opts.async_range, false);
            }
            // First, try converting the expressions to bindings
            // Note: Only speculative TypeScript return types can fall back
            // to the original expressions. Move all definite arrow arguments.
            for value in items.iter_mut() {
                let item = if is_arrow_fn || opts.force_arrow_fn {
                    value.take()
                } else {
                    arena::CloneIn::clone_in(value, self.alloc)
                };
                let (item, is_spread) = match item.data {
                    E::ESpread(e) => (e.into_inner().value, true),
                    _ => (item, false),
                };
                let (binding, default_or_nil) =
                    self.convert_expr_to_binding_and_initializer(item, &mut invalid_log, is_spread);
                args.push(self.alloc, Arg { binding, default_or_nil, ..Default::default() });
            }
            let r#await = if is_async { AllowExpr } else { AllowIdent };
            // Avoid parsing TypeScript code like "a ? (1 + 2) : (3 + 4)" as an arrow
            // function. The ":" after the ")" may be a return type annotation, so we
            // attempt to convert the expressions to bindings first before deciding
            // whether this is an arrow function, and only pick an arrow function if
            // there were no conversion errors.
            if self.options.ts.parse && self.lexer.token == TColon && invalid_log.invalid_tokens.is_empty() {
                if opts.is_after_question_and_before_colon {
                    // Only do this very expensive check if we must
                    is_arrow_fn = self.is_type_script_arrow_return_type_after_question_and_before_colon(r#await)?;
                    if is_arrow_fn {
                        // We know this will succeed because we've already done it once above
                        self.lexer.next()?;
                        self.skip_type_script_return_type()?;
                    }
                } else {
                    // Otherwise, do the less expensive check
                    is_arrow_fn = self.try_skip_type_script_arrow_return_type_with_backtracking()?;
                }
            }

            // Arrow function parsing may be forced if this parenthesized expression
            // was prefixed by a TypeScript type parameter list such as "<T,>()"
            if is_arrow_fn || opts.force_arrow_fn {
                if comma_after_spread.start != 0 {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        Range { loc: comma_after_spread, len: 1 },
                        "Unexpected \",\" after rest pattern",
                    );
                }
                self.log_arrow_arg_errors(&arrow_arg_errors);
                self.log_deferred_arrow_arg_errors(&errors);
                // Now that we've decided we're an arrow function, report binding pattern
                // conversion errors
                if !invalid_log.invalid_tokens.is_empty() {
                    for token in invalid_log.invalid_tokens {
                        self.log.add_error(Some(&mut self.tracker), token, "Invalid binding pattern");
                    }
                    return Err(LexerPanic);
                }
                // Also report syntax features used in bindings
                for entry in invalid_log.syntax_features {
                    self.mark_syntax_feature(entry.feature, entry.token);
                }
                let mut arrow = self.parse_arrow_body(
                    args,
                    FnOrArrowDataParse { needs_async_loc: loc, r#await, ..Default::default() },
                )?;
                arrow.is_async = is_async;
                arrow.has_rest_arg = spread_range.len > 0;
                self.pop_scope();
                return Ok(Expr { loc, data: E::EArrow(arrow) });
            }
        }

        // If we get here, it's not an arrow function so undo the pushing of the
        // scope we did earlier. This needs to flatten any child scopes into the
        // parent scope as if the scope was never pushed in the first place.
        self.pop_and_flatten_scope(scope_index);
        // If this isn't an arrow function, then types aren't allowed
        if type_colon_range.len > 0 {
            self.log.add_error(Some(&mut self.tracker), type_colon_range, "Unexpected \":\"");
            return Err(LexerPanic);
        }
        // Are these arguments for a call to a function named "async"?
        if is_async {
            self.log_expr_errors(&errors);
            let target =
                Expr {
                    loc,
                    data: E::EIdentifier(self.alloc.new_box(EIdentifier {
                        r#ref: self.store_allocated_name_in_ref(b"async"),
                        ..Default::default()
                    })),
                };
            return Ok(Expr {
                loc,
                data: E::ECall(self.alloc.new_box(ECall { target, args: items, ..Default::default() })),
            });
        }
        // Is this a chain of expressions and comma operators?
        if !items.is_empty() {
            self.log_expr_errors(&errors);
            if spread_range.len > 0 {
                self.log.add_error(Some(&mut self.tracker), spread_range, "Unexpected \"...\"");
                return Err(LexerPanic);
            }
            let mut value = join_all_with_comma(self.alloc, items).unwrap();
            self.mark_expr_as_parenthesized(&mut value, loc, is_async);
            return Ok(value);
        }
        // Indicate that we expected an arrow function
        Err(self.lexer.expected(TEqualsGreaterThan))
    }
}

#[derive(Default)]
struct InvalidLog {
    invalid_tokens: Vec<Range>,
    syntax_features: Vec<SyntaxFeature>,
}
struct SyntaxFeature {
    feature: compat::JSFeature,
    token: Range,
}

impl<'a> Parser<'a> {
    fn convert_expr_to_binding_and_initializer(
        &mut self,
        mut expr: Expr<'a>,
        invalid_log: &mut InvalidLog,
        is_spread: bool,
    ) -> (Binding<'a>, Option<Expr<'a>>) {
        let mut initializer_or_nil = None;
        if matches!(&expr.data,E::EBinary(e) if e.op==BinOpAssign) {
            let E::EBinary(e) = expr.data else { unreachable!() };
            let assign = e.into_inner();
            initializer_or_nil = Some(assign.right);
            expr = assign.left;
        }
        let binding = self.convert_expr_to_binding(expr, invalid_log);
        if let Some(init) = &initializer_or_nil {
            let equals_range = self.source.range_of_operator_before(init.loc, "=");
            if is_spread {
                self.log.add_error(
                    Some(&mut self.tracker),
                    equals_range,
                    "A rest argument cannot have a default initializer",
                );
            } else {
                invalid_log
                    .syntax_features
                    .push(SyntaxFeature { feature: compat::DEFAULT_ARGUMENT, token: equals_range });
            }
        }
        (binding, initializer_or_nil)
    }

    // Note: do not write to "p.log" in this function. Any errors due to conversion
    // from expression to binding should be written to "invalidLog" instead. That
    // way we can potentially keep this as an expression if it turns out it's not
    // needed as a binding after all.
    fn convert_expr_to_binding(&mut self, expr: Expr<'a>, invalid_log: &mut InvalidLog) -> Binding<'a> {
        let loc = expr.loc;
        let data = match expr.data {
            E::EMissing(_) => B::BMissing(BMissing),
            E::EIdentifier(e) => B::BIdentifier(BIdentifier { r#ref: e.r#ref }),
            E::EArray(e) => {
                let e = e.into_inner();
                if e.comma_after_spread.start != 0 {
                    invalid_log.invalid_tokens.push(Range { loc: e.comma_after_spread, len: 1 });
                }
                invalid_log.syntax_features.push(SyntaxFeature {
                    feature: compat::DESTRUCTURING,
                    token: self.source.range_of_operator_after(loc, "["),
                });
                let mut items = self.alloc.vec_with_capacity(e.items.len());
                let mut is_spread = false;
                for mut item in e.items {
                    if let E::ESpread(i) = item.data {
                        is_spread = true;
                        item = i.into_inner().value;
                        if !matches!(item.data, E::EIdentifier(_)) {
                            self.mark_syntax_feature(
                                compat::NESTED_REST_BINDING,
                                self.source.range_of_operator_after(item.loc, "["),
                            );
                        }
                    }
                    let loc = item.loc;
                    let (binding, default_value_or_nil) =
                        self.convert_expr_to_binding_and_initializer(item, invalid_log, is_spread);
                    items.push(self.alloc, ArrayBinding { binding, default_value_or_nil, loc });
                }
                B::BArray(self.alloc.new_box(BArray {
                    items,
                    has_spread: is_spread,
                    is_single_line: e.is_single_line,
                    close_bracket_loc: e.close_bracket_loc,
                }))
            }
            E::EObject(e) => {
                let e = e.into_inner();
                if e.comma_after_spread.start != 0 {
                    invalid_log.invalid_tokens.push(Range { loc: e.comma_after_spread, len: 1 });
                }
                invalid_log.syntax_features.push(SyntaxFeature {
                    feature: compat::DESTRUCTURING,
                    token: self.source.range_of_operator_after(loc, "{"),
                });
                let mut properties = self.alloc.vec_with_capacity(e.properties.len());
                for property in e.properties {
                    if property.kind.is_method_definition() {
                        invalid_log.invalid_tokens.push(range_of_identifier(self.source, property.key.loc));
                        continue;
                    }
                    let (value, initializer) = self.convert_expr_to_binding_and_initializer(
                        property.value_or_nil.unwrap_or_default(),
                        invalid_log,
                        false,
                    );
                    properties.push(
                        self.alloc,
                        PropertyBinding {
                            loc: property.loc,
                            is_spread: property.kind == PropertySpread,
                            is_computed: property.flags.has(PROPERTY_IS_COMPUTED),
                            key: property.key,
                            value,
                            default_value_or_nil: initializer.or(property.initializer_or_nil),
                            ..Default::default()
                        },
                    );
                }
                B::BObject(self.alloc.new_box(BObject {
                    properties,
                    is_single_line: e.is_single_line,
                    close_brace_loc: e.close_brace_loc,
                }))
            }
            _ => {
                invalid_log.invalid_tokens.push(Range { loc, len: 0 });
                return Binding::default();
            }
        };
        Binding { loc, data }
    }
    pub(super) fn save_expr_comments_here(&mut self) -> Loc {
        let loc = self.lexer.loc();
        if let Some(map) = &mut self.expr_comments {
            if !self.lexer.comments_before_token.is_empty() {
                let comments = self
                    .lexer
                    .comments_before_token
                    .iter()
                    .map(|&comment| match self.source.comment_text_without_indent(comment) {
                        Cow::Borrowed(text) => text,
                        Cow::Owned(text) => self.alloc.slice(&text),
                    })
                    .collect();
                map.insert(loc, comments);
                // Note: Go reslices with [0:], retaining all comments before this token.
            }
        }
        loc
    }
}

go_std::go_flags! {
    pub(super) struct ExprFlag(u8);
    const EXPR_FLAG_DECORATOR = 1 << 0;
    const EXPR_FLAG_FOR_LOOP_INIT = 1 << 1;
    const EXPR_FLAG_FOR_AWAIT_LOOP_INIT = 1 << 2;
    const EXPR_FLAG_AFTER_QUESTION_AND_BEFORE_COLON = 1 << 3;
    const EXPR_FLAG_IS_NEW_TARGET = 1 << 4;
}

impl<'a> Parser<'a> {
    pub(super) fn parse_prefix(
        &mut self,
        level: L,
        mut errors: Option<&mut DeferredErrors>,
        flags: ExprFlag,
    ) -> LexResult<Expr<'a>> {
        let loc = self.save_expr_comments_here();

        match self.lexer.token {
            TSuper => {
                let super_range = self.lexer.range();
                self.lexer.next()?;

                match self.lexer.token {
                    TOpenParen if level < LCall && self.fn_or_arrow_data_parse.allow_super_call => {
                        return Ok(Expr { loc, data: E::ESuper(ESuper) });
                    }
                    TDot | TOpenBracket if self.fn_or_arrow_data_parse.allow_super_property => {
                        return Ok(Expr { loc, data: E::ESuper(ESuper) });
                    }
                    _ => {}
                }

                self.log.add_error(Some(&mut self.tracker), super_range, "Unexpected \"super\"");
                Ok(Expr { loc, data: E::ESuper(ESuper) })
            }

            TOpenParen => {
                if let Some(errors) = errors {
                    errors.invalid_parens.push(self.lexer.range());
                }

                self.lexer.next()?;

                // Arrow functions aren't allowed in the middle of expressions
                if level > LAssign {
                    // Allow "in" inside parentheses
                    let old_allow_in = self.allow_in;
                    self.allow_in = true;

                    let mut value = self.parse_expr(LLowest)?;

                    // Don't consider the "@(...)" decorator syntax to be important parentheses to preserve
                    if !flags.has(EXPR_FLAG_DECORATOR) {
                        self.mark_expr_as_parenthesized(&mut value, loc, false);
                    }

                    self.lexer.expect(TCloseParen)?;

                    self.allow_in = old_allow_in;
                    return Ok(value);
                }

                self.parse_paren_expr(
                    loc,
                    level,
                    ParenExprOpts {
                        is_after_question_and_before_colon: flags.has(EXPR_FLAG_AFTER_QUESTION_AND_BEFORE_COLON),
                        ..Default::default()
                    },
                )
            }

            TFalse => {
                self.lexer.next()?;
                Ok(Expr { loc, data: E::EBoolean(EBoolean { value: false }) })
            }
            TTrue => {
                self.lexer.next()?;
                Ok(Expr { loc, data: E::EBoolean(EBoolean { value: true }) })
            }
            TNull => {
                self.lexer.next()?;
                Ok(Expr { loc, data: E::ENull(ENull) })
            }
            TThis => {
                if self.fn_or_arrow_data_parse.is_this_disallowed {
                    self.log.add_error(Some(&mut self.tracker), self.lexer.range(), "Cannot use \"this\" here:");
                }
                self.lexer.next()?;
                Ok(Expr { loc, data: E::EThis(EThis) })
            }

            TPrivateIdentifier => {
                if !self.allow_in || level >= LCompare {
                    return Err(self.lexer.unexpected());
                }

                let name = self.lexer.identifier.clone();
                let raw = self.lexer.raw();
                self.lexer.next()?;

                // Check for "#foo in bar"
                if self.lexer.token != TIn {
                    return Err(self.lexer.expected(TIn));
                }

                // Make sure to lower all matching private names
                let r#ref = self.store_identifier_in_ref(&name, raw);
                if self.options.unsupported_js_features.has(compat::CLASS_PRIVATE_BRAND_CHECK) {
                    self.lower_all_of_these_private_names.insert(self.load_name_from_ref(r#ref), true);
                }

                Ok(Expr { loc, data: E::EPrivateIdentifier(self.alloc.new_box(EPrivateIdentifier { r#ref })) })
            }

            TIdentifier if self.fn_or_arrow_data_parse.r#await == AllowExpr && self.lexer.raw() == b"await" => {
                self.parse_unary_prefix(loc)
            }

            TIdentifier => {
                let name = self.lexer.identifier.clone();
                let name_range = self.lexer.range();
                let raw = self.lexer.raw();
                self.lexer.next()?;

                // Handle async and await expressions
                match name.string.as_ref() {
                    "async" if raw == b"async" => return self.parse_async_prefix_expr(name_range, level, flags),

                    "await" => match self.fn_or_arrow_data_parse.r#await {
                        AwaitOrYield::ForbidAll => {
                            self.log.add_error(
                                Some(&mut self.tracker),
                                name_range,
                                "The keyword \"await\" cannot be used here:",
                            );
                        }
                        AwaitOrYield::AllowExpr => {
                            // Unescaped "await" is handled with the other unary operators above.
                            self.log.add_error(
                                Some(&mut self.tracker),
                                name_range,
                                "The keyword \"await\" cannot be escaped",
                            );
                        }
                        AwaitOrYield::AllowIdent => {
                            self.lexer.prev_token_was_await_keyword = true;
                            self.lexer.await_keyword_loc = loc;
                            self.lexer.fn_or_arrow_start_loc = self.fn_or_arrow_data_parse.needs_async_loc;
                        }
                    },

                    "yield" => match self.fn_or_arrow_data_parse.r#yield {
                        AwaitOrYield::ForbidAll => {
                            self.log.add_error(
                                Some(&mut self.tracker),
                                name_range,
                                "The keyword \"yield\" cannot be used here:",
                            );
                        }
                        AwaitOrYield::AllowExpr => {
                            if raw != b"yield" {
                                self.log.add_error(
                                    Some(&mut self.tracker),
                                    name_range,
                                    "The keyword \"yield\" cannot be escaped",
                                );
                            } else {
                                if level > LAssign {
                                    self.log.add_error(
                                        Some(&mut self.tracker),
                                        name_range,
                                        "Cannot use a \"yield\" expression here without parentheses:",
                                    );
                                }
                                if let Some(errors) = &mut self.fn_or_arrow_data_parse.arrow_arg_errors {
                                    errors.invalid_expr_yield = name_range;
                                }
                                return self.parse_yield_expr(loc);
                            }
                        }
                        AwaitOrYield::AllowIdent => {
                            if !self.lexer.has_newline_before {
                                // Try to gracefully recover if "yield" is used in the wrong place
                                match self.lexer.token {
                                    TNull | TIdentifier | TFalse | TTrue | TNumericLiteral | TBigIntegerLiteral
                                    | TStringLiteral => {
                                        self.log.add_error(
                                            Some(&mut self.tracker),
                                            name_range,
                                            "Cannot use \"yield\" outside a generator function",
                                        );
                                        return self.parse_yield_expr(loc);
                                    }
                                    _ => {}
                                }
                            }
                        }
                    },
                    _ => {}
                }

                // Handle the start of an arrow expression
                if self.lexer.token == TEqualsGreaterThan && level <= LAssign {
                    let r#ref = self.store_identifier_in_ref(&name, raw);
                    let arg = Arg {
                        binding: Binding { loc, data: B::BIdentifier(BIdentifier { r#ref }) },
                        ..Default::default()
                    };

                    self.push_scope_for_parse_pass(ScopeFunctionArgs, loc);
                    let result = self.parse_arrow_body(
                        self.alloc.vec_from_iter([arg]),
                        FnOrArrowDataParse { needs_async_loc: loc, ..Default::default() },
                    );
                    self.pop_scope();

                    return Ok(Expr { loc, data: E::EArrow(result?) });
                }

                let r#ref = self.store_identifier_in_ref(&name, raw);
                Ok(Expr { loc, data: E::EIdentifier(self.alloc.new_box(EIdentifier { r#ref, ..Default::default() })) })
            }

            TStringLiteral | TNoSubstitutionTemplateLiteral => self.parse_string_literal(),

            TTemplateHead => {
                let mut legacy_octal_loc = Loc::default();
                let head_loc = self.lexer.loc();
                let head_cooked = self.alloc.slice(self.lexer.string_literal()?);
                if self.lexer.legacy_octal_loc.start > loc.start {
                    legacy_octal_loc = self.lexer.legacy_octal_loc;
                }
                let (parts, tail_legacy_octal_loc) = self.parse_template_parts(false /* includeRaw */)?;
                if tail_legacy_octal_loc.start > 0 {
                    legacy_octal_loc = tail_legacy_octal_loc;
                }
                Ok(Expr {
                    loc,
                    data: E::ETemplate(self.alloc.new_box(ETemplate {
                        head_loc,
                        head_cooked,
                        parts,
                        legacy_octal_loc,
                        ..Default::default()
                    })),
                })
            }

            TNumericLiteral => {
                let value = Expr { loc, data: E::ENumber(ENumber { value: self.lexer.number }) };
                self.check_for_legacy_octal_literal(&value);
                self.lexer.next()?;
                Ok(value)
            }

            TBigIntegerLiteral => {
                let value = self.name_text(&self.lexer.identifier);
                self.lexer.next()?;
                Ok(Expr { loc, data: E::EBigInt(self.alloc.new_box(EBigInt { value })) })
            }

            TSlash | TSlashEquals => {
                self.lexer.scan_reg_exp()?;
                let value = self.lexer.raw();
                self.lexer.next()?;
                Ok(Expr { loc, data: E::ERegExp(self.alloc.new_box(ERegExp { value })) })
            }

            TVoid | TTypeof | TDelete | TPlus | TMinus | TTilde | TExclamation | TMinusMinus | TPlusPlus => {
                self.parse_unary_prefix(loc)
            }

            TFunction => self.parse_fn_expr(loc, false /* isAsync */, Range::default()),

            TClass => self.parse_class_expr(self.alloc.new_vec()),

            TAt => {
                // Parse decorators before class expressions
                let decorators =
                    self.parse_decorators(self.current_scope, Range::default(), DECORATOR_BEFORE_CLASS_EXPR)?;
                self.parse_class_expr(decorators)
            }

            TNew => {
                self.lexer.next()?;

                // Special-case the weird "new.target" expression here
                if self.lexer.token == TDot {
                    self.lexer.next()?;
                    if self.lexer.token != TIdentifier || self.lexer.raw() != b"target" {
                        return Err(self.lexer.unexpected());
                    }
                    let r = Range { loc, len: self.lexer.range().end() - loc.start };
                    self.mark_syntax_feature(compat::NEW_TARGET, r);
                    self.lexer.next()?;
                    return Ok(Expr { loc, data: E::ENewTarget(ENewTarget { range: r }) });
                }

                let target = self.parse_expr_with_flags(LMember, flags | EXPR_FLAG_IS_NEW_TARGET)?;
                let (args, close_paren_loc, is_multi_line) = if self.lexer.token == TOpenParen {
                    self.parse_call_args()?
                } else {
                    (self.alloc.new_vec(), Loc::default(), false)
                };

                Ok(Expr {
                    loc,
                    data: E::ENew(self.alloc.new_box(ENew {
                        target,
                        args,
                        close_paren_loc,
                        is_multi_line,
                        ..Default::default()
                    })),
                })
            }

            TOpenBracket => {
                self.lexer.next()?;
                let mut is_single_line = !self.lexer.has_newline_before;
                let mut items = self.alloc.new_vec();
                let mut self_errors = DeferredErrors::default();
                let mut comma_after_spread = Loc::default();

                // Allow "in" inside arrays
                let old_allow_in = self.allow_in;
                self.allow_in = true;

                while self.lexer.token != TCloseBracket {
                    match self.lexer.token {
                        TComma => items.push(self.alloc, Expr { loc: self.lexer.loc(), data: E::EMissing(EMissing) }),

                        TDotDotDot => {
                            if let Some(errors) = errors.as_deref_mut() {
                                errors.array_spread_feature = self.lexer.range();
                            } else {
                                self.mark_syntax_feature(compat::ARRAY_SPREAD, self.lexer.range());
                            }
                            let dots_loc = self.save_expr_comments_here();
                            self.lexer.next()?;
                            let item = self.parse_expr_or_bindings(LComma, &mut self_errors)?;
                            items.push(
                                self.alloc,
                                Expr { loc: dots_loc, data: E::ESpread(self.alloc.new_box(ESpread { value: item })) },
                            );

                            // Commas are not allowed here when destructuring
                            if self.lexer.token == TComma {
                                comma_after_spread = self.lexer.loc();
                            }
                        }

                        _ => {
                            let item = self.parse_expr_or_bindings(LComma, &mut self_errors)?;
                            items.push(self.alloc, item);
                        }
                    }

                    if self.lexer.token != TComma {
                        break;
                    }
                    if self.lexer.has_newline_before {
                        is_single_line = false;
                    }
                    self.lexer.next()?;
                    if self.lexer.has_newline_before {
                        is_single_line = false;
                    }
                }

                if self.lexer.has_newline_before {
                    is_single_line = false;
                }
                let close_bracket_loc = self.save_expr_comments_here();
                self.lexer.expect(TCloseBracket)?;
                self.allow_in = old_allow_in;

                if self.will_need_binding_pattern() {
                    // Is this a binding pattern?
                } else if let Some(errors) = errors {
                    // In this case, we can't distinguish between the two yet
                    self_errors.merge_into(errors);
                } else {
                    // Is this an expression?
                    self.log_expr_errors(&self_errors);
                }

                Ok(Expr {
                    loc,
                    data: E::EArray(self.alloc.new_box(EArray {
                        items,
                        comma_after_spread,
                        is_single_line,
                        close_bracket_loc,
                        ..Default::default()
                    })),
                })
            }

            TOpenBrace => {
                self.lexer.next()?;
                let mut is_single_line = !self.lexer.has_newline_before;
                let mut properties = self.alloc.new_vec();
                let mut self_errors = DeferredErrors::default();
                let mut comma_after_spread = Loc::default();

                // Allow "in" inside object literals
                let old_allow_in = self.allow_in;
                self.allow_in = true;

                while self.lexer.token != TCloseBrace {
                    if self.lexer.token == TDotDotDot {
                        let dot_loc = self.save_expr_comments_here();
                        self.lexer.next()?;
                        let value = self.parse_expr_or_bindings(LComma, &mut self_errors)?;
                        properties.push(
                            self.alloc,
                            Property {
                                kind: PropertySpread,
                                loc: dot_loc,
                                value_or_nil: Some(value),
                                ..Default::default()
                            },
                        );

                        // Commas are not allowed here when destructuring
                        if self.lexer.token == TComma {
                            comma_after_spread = self.lexer.loc();
                        }
                    } else {
                        // This property may turn out to be a type in TypeScript, which should be ignored
                        let start_loc = self.save_expr_comments_here();
                        if let Some(property) = self.parse_property(
                            start_loc,
                            PropertyField,
                            PropertyOpts::default(),
                            Some(&mut self_errors),
                        )? {
                            properties.push(self.alloc, property);
                        }
                    }

                    if self.lexer.token != TComma {
                        break;
                    }
                    if self.lexer.has_newline_before {
                        is_single_line = false;
                    }
                    self.lexer.next()?;
                    if self.lexer.has_newline_before {
                        is_single_line = false;
                    }
                }

                if self.lexer.has_newline_before {
                    is_single_line = false;
                }
                let close_brace_loc = self.save_expr_comments_here();
                self.lexer.expect(TCloseBrace)?;
                self.allow_in = old_allow_in;

                if self.will_need_binding_pattern() {
                    // Is this a binding pattern?
                } else if let Some(errors) = errors {
                    // In this case, we can't distinguish between the two yet
                    self_errors.merge_into(errors);
                } else {
                    // Is this an expression?
                    self.log_expr_errors(&self_errors);
                }

                Ok(Expr {
                    loc,
                    data: E::EObject(self.alloc.new_box(EObject {
                        properties,
                        comma_after_spread,
                        is_single_line,
                        close_brace_loc,
                        ..Default::default()
                    })),
                })
            }

            TLessThan => {
                // This is a very complicated and highly ambiguous area of TypeScript
                // syntax. Many similar-looking things are overloaded.
                //
                // TS:
                //
                //   A type cast:
                //     <A>(x)
                //     <[]>(x)
                //     <A[]>(x)
                //     <const>(x)
                //
                //   An arrow function with type parameters:
                //     <A>(x) => {}
                //     <A, B>(x) => {}
                //     <A = B>(x) => {}
                //     <A extends B>(x) => {}
                //     <const A>(x) => {}
                //     <const A extends B>(x) => {}
                //
                //   A syntax error:
                //     <>() => {}
                //
                // TSX:
                //
                //   A JSX element:
                //     <>() => {}</>
                //     <A>(x) => {}</A>
                //     <A extends/>
                //     <A extends>(x) => {}</A>
                //     <A extends={false}>(x) => {}</A>
                //     <const A extends/>
                //     <const A extends>(x) => {}</const>
                //
                //   An arrow function with type parameters:
                //     <A,>(x) => {}
                //     <A, B>(x) => {}
                //     <A = B>(x) => {}
                //     <A extends B>(x) => {}
                //     <const>(x)</const>
                //     <const A extends B>(x) => {}
                //
                //   A syntax error:
                //     <[]>(x)
                //     <A[]>(x)
                //     <>() => {}
                //     <A>(x) => {}

                if self.options.ts.parse && self.options.jsx.parse && self.is_ts_arrow_fn_jsx()? {
                    self.skip_type_script_type_parameters(ALLOW_CONST_MODIFIER)?;
                    self.lexer.expect(TOpenParen)?;
                    return self.parse_paren_expr(
                        loc,
                        level,
                        ParenExprOpts { force_arrow_fn: true, ..Default::default() },
                    );
                }

                // Print a friendly error message when parsing JSX as JavaScript
                if !self.options.jsx.parse && !self.options.ts.parse {
                    let how = match logger::api() {
                        logger::CLIAPI => " You can use \"--loader:.js=jsx\" to do that.",
                        logger::JSAPI => " You can use \"loader: { '.js': 'jsx' }\" to do that.",
                        logger::GoAPI => {
                            " You can use 'Loader: map[string]api.Loader{\".js\": api.LoaderJSX}' to do that."
                        }
                    };
                    self.log.add_error_with_notes(Some(&mut self.tracker), self.lexer.range(),
                        "The JSX syntax extension is not currently enabled", vec![logger::MsgData {
                            text: format!("The esbuild loader for this file is currently set to \"js\" but it must be set to \"jsx\" to be able to parse JSX syntax.{how}"),
                            ..Default::default()
                        }]);
                    self.options.jsx.parse = true;
                }

                if self.options.jsx.parse {
                    // Use NextInsideJSXElement() instead of Next() so we parse "<<" as "<"
                    self.lexer.next_inside_jsx_element()?;
                    let element = self.parse_jsx_element(loc)?;

                    // The call to parseJSXElement() above doesn't consume the last
                    // TGreaterThan because the caller knows what Next() function to call.
                    // Use Next() instead of NextInsideJSXElement() here since the next
                    // token is an expression.
                    self.lexer.next()?;
                    return Ok(element);
                }

                if self.options.ts.parse {
                    // This is either an old-style type cast or a generic lambda function

                    // TypeScript 4.5 introduced the ".mts" and ".cts" extensions that forbid
                    // the use of an expression starting with "<" that would be ambiguous
                    // when the file is in JSX mode.
                    if self.options.ts.no_ambiguous_less_than && !self.is_ts_arrow_fn_jsx()? {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            self.lexer.range(),
                            "This syntax is not allowed in files with the \".mts\" or \".cts\" extension",
                        );
                    }

                    // "<T>(x)"
                    // "<T>(x) => {}"
                    let result = self.try_skip_type_script_type_parameters_then_open_paren_with_backtracking()?;
                    if result != DidNotSkipAnything {
                        self.lexer.expect(TOpenParen)?;
                        return self.parse_paren_expr(
                            loc,
                            level,
                            ParenExprOpts { force_arrow_fn: result == DefinitelyTypeParameters, ..Default::default() },
                        );
                    }

                    // "<T>x"
                    self.lexer.next()?;
                    self.skip_type_script_type(LLowest)?;
                    self.lexer.expect_greater_than(false /* isInsideJSXElement */)?;
                    return self.parse_prefix(level, errors, flags);
                }

                Err(self.lexer.unexpected())
            }

            TImport => {
                self.lexer.next()?;
                self.parse_import_expr(loc, level)
            }
            _ => Err(self.lexer.unexpected()),
        }
    }

    pub(super) fn store_identifier_in_ref(&mut self, name: &MaybeSubstring<'a>, raw: &[u8]) -> Ref {
        if name.start.is_valid() {
            return self.store_name_in_ref(name);
        }
        self.store_allocated_name_in_ref(self.identifier_bytes(name, raw))
    }

    // Note: Lexer.identifier is UTF-8 and replaces an escaped lone surrogate
    // after diagnosing it. The parser still stores the original bytes in the
    // name table. Only re-decode escapes on this error path. The lexer has
    // already validated the syntax and range of each Unicode escape.
    pub(super) fn identifier_bytes(&self, name: &MaybeSubstring<'a>, raw: &[u8]) -> &'a [u8] {
        if name.start.is_valid() || !name.string.contains(go_std::utf8::RUNE_ERROR) || !raw.contains(&b'\\') {
            return self.name_text(name).as_bytes();
        }

        let mut units = Vec::with_capacity(raw.len());
        let mut chars = go_std::utf8::runes(raw).map(|(_, c)| c);
        while let Some(c) = chars.next() {
            if c != '\\' {
                units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
                continue;
            }
            chars.next(); // 'u'
            let first = chars.next().unwrap();
            let mut value = 0;
            if first == '{' {
                for digit in chars.by_ref().take_while(|&c| c != '}') {
                    value = value * 16 + digit.to_digit(16).unwrap();
                }
            } else {
                value = first.to_digit(16).unwrap();
                for digit in chars.by_ref().take(3) {
                    value = value * 16 + digit.to_digit(16).unwrap();
                }
            }
            if let Some(c) = char::from_u32(value) {
                units.extend_from_slice(c.encode_utf16(&mut [0; 2]));
            } else {
                units.push(value as u16);
            }
        }
        self.alloc.slice(&helpers::utf16_to_string(&units))
    }

    // Note: Go's stack grows with the number of prefix operators. Link the
    // unary nodes in reverse while scanning and reverse them back around the
    // operand instead, so even a long chain doesn't need a separate stack.
    fn parse_unary_prefix(&mut self, mut loc: Loc) -> LexResult<Expr<'a>> {
        let mut pending = Expr::default();
        let mut allow_exponentiation = true;
        let operand = loop {
            let op = match self.lexer.token {
                TVoid => UnOpVoid,
                TTypeof => UnOpTypeof,
                TDelete => UnOpDelete,
                TPlus => UnOpPos,
                TMinus => UnOpNeg,
                TTilde => UnOpCpl,
                TExclamation => UnOpNot,
                TMinusMinus => UnOpPreDec,
                TPlusPlus => UnOpPreInc,
                TIdentifier if self.fn_or_arrow_data_parse.r#await == AllowExpr && self.lexer.raw() == b"await" => {
                    if !matches!(pending.data, E::EMissing(_)) {
                        loc = self.save_expr_comments_here();
                    }
                    let name_range = self.lexer.range();
                    if let Err(err) = self.lexer.next() {
                        break Err(err);
                    }
                    if self.fn_or_arrow_data_parse.is_top_level {
                        self.top_level_await_keyword = name_range;
                    }
                    if let Some(errors) = &mut self.fn_or_arrow_data_parse.arrow_arg_errors {
                        errors.invalid_expr_await = name_range;
                    }
                    allow_exponentiation = false;
                    pending = Expr { loc, data: E::EAwait(self.alloc.new_box(EAwait { value: pending })) };
                    continue;
                }
                _ => break self.parse_expr(LPrefix),
            };
            if !matches!(pending.data, E::EMissing(_)) {
                loc = self.save_expr_comments_here();
            }
            allow_exponentiation &= matches!(op, UnOpPreDec | UnOpPreInc);
            pending =
                Expr { loc, data: E::EUnary(self.alloc.new_box(EUnary { op, value: pending, ..Default::default() })) };
            if let Err(err) = self.lexer.next() {
                break Err(err);
            }
        };

        // Note: Also unlink pending nodes iteratively on syntax errors.
        let mut value = match operand {
            Ok(value) if allow_exponentiation || self.lexer.token != TAsteriskAsterisk => value,
            result => {
                loop {
                    pending = match pending.data {
                        E::EUnary(mut unary) => unary.value.take(),
                        E::EAwait(mut e) => e.value.take(),
                        _ => break,
                    };
                }
                return Err(result.err().unwrap_or_else(|| self.lexer.unexpected()));
            }
        };
        loop {
            let loc = pending.loc;
            let mut unary = match pending.data {
                E::EAwait(mut e) => {
                    pending = e.value.take();
                    e.value = value;
                    value = Expr { loc, data: E::EAwait(e) };
                    continue;
                }
                E::EUnary(unary) => unary,
                _ => break,
            };
            pending = unary.value.take();
            match unary.op {
                UnOpTypeof => {
                    unary.was_originally_typeof_identifier = matches!(value.data, E::EIdentifier(_));
                }
                UnOpDelete => {
                    if let E::EIndex(index) = &value.data {
                        if let E::EPrivateIdentifier(private) = &index.index.data {
                            let name = self.load_name_from_ref(private.r#ref);
                            let r = Range { loc: index.index.loc, len: name.len() as i32 };
                            self.log.add_error(
                                Some(&mut self.tracker),
                                r,
                                format!("Deleting the private name {} is forbidden", go_std::strconv::quote(name)),
                            );
                        }
                    }
                    unary.was_originally_delete_of_identifier_or_property_access =
                        matches!(value.data, E::EIdentifier(_)) || js_ast::is_property_access(&value);
                }
                _ => {}
            }
            unary.value = value;
            value = Expr { loc, data: E::EUnary(unary) };
        }
        Ok(value)
    }

    pub(super) fn parse_yield_expr(&mut self, loc: Loc) -> LexResult<Expr<'a>> {
        // Parse a yield-from expression, which yields from an iterator
        let is_star = self.lexer.token == TAsterisk;
        if is_star && !self.lexer.has_newline_before {
            self.lexer.next()?;
        }

        // The yield expression only has a value in certain cases
        let value_or_nil = if is_star {
            Some(self.parse_expr(LYield)?)
        } else {
            match self.lexer.token {
                TCloseBrace | TCloseBracket | TCloseParen | TColon | TComma | TSemicolon => None,
                _ if !self.lexer.has_newline_before => Some(self.parse_expr(LYield)?),
                _ => None,
            }
        };

        Ok(Expr { loc, data: E::EYield(self.alloc.new_box(EYield { value_or_nil, is_star })) })
    }

    pub(super) fn will_need_binding_pattern(&self) -> bool {
        match self.lexer.token {
            // "[a] = b;"
            TEquals => true,
            // "for ([a] in b) {}"
            TIn => !self.allow_in,
            // "for ([a] of b) {}"
            TIdentifier => !self.allow_in && self.lexer.is_contextual_keyword("of"),
            _ => false,
        }
    }

    // Note: The caller has already parsed the "import" keyword
    pub(super) fn parse_import_expr(&mut self, loc: Loc, level: L) -> LexResult<Expr<'a>> {
        // Parse an "import.meta" expression
        let mut phase = ast::EvaluationPhase;
        if self.lexer.token == TDot {
            self.lexer.next()?;
            if self.lexer.is_contextual_keyword("meta") {
                self.esm_import_meta = Range { loc, len: self.lexer.range().end() - loc.start };
                self.lexer.next()?;
                return Ok(Expr { loc, data: E::EImportMeta(EImportMeta { range_len: self.esm_import_meta.len }) });
            } else if self.lexer.is_contextual_keyword("defer") {
                self.mark_syntax_feature(compat::IMPORT_DEFER, self.lexer.range());
                phase = ast::DeferPhase;
                self.lexer.next()?;
            } else if self.lexer.is_contextual_keyword("source") {
                self.mark_syntax_feature(compat::IMPORT_SOURCE, self.lexer.range());
                phase = ast::SourcePhase;
                self.lexer.next()?;
            } else {
                return Err(self.lexer.unexpected());
            }
        }

        if level > LCall {
            let r = js_lexer::range_of_identifier(self.source, loc);
            self.log.add_error(
                Some(&mut self.tracker),
                r,
                "Cannot use an \"import\" expression here without parentheses:",
            );
        }

        // Allow "in" inside call arguments
        let old_allow_in = self.allow_in;
        self.allow_in = true;

        self.lexer.expect(TOpenParen)?;

        let expr = self.parse_expr(LComma)?;
        let mut options_or_nil = None;

        if self.lexer.token == TComma {
            // "import('./foo.json', )"
            self.lexer.next()?;

            if self.lexer.token != TCloseParen {
                // "import('./foo.json', { assert: { type: 'json' } })"
                options_or_nil = Some(self.parse_expr(LComma)?);

                if self.lexer.token == TComma {
                    // "import('./foo.json', { assert: { type: 'json' } }, )"
                    self.lexer.next()?;
                }
            }
        }

        let close_paren_loc = self.save_expr_comments_here();
        self.lexer.expect(TCloseParen)?;

        self.allow_in = old_allow_in;
        Ok(Expr {
            loc,
            data: E::EImportCall(self.alloc.new_box(EImportCall { expr, options_or_nil, close_paren_loc, phase })),
        })
    }
}

impl<'a> Parser<'a> {
    pub(super) fn parse_expr_or_bindings(&mut self, level: L, errors: &mut DeferredErrors) -> LexResult<Expr<'a>> {
        self.parse_expr_common(level, Some(errors), ExprFlag(0))
    }

    pub(super) fn parse_expr(&mut self, level: L) -> LexResult<Expr<'a>> {
        self.parse_expr_common(level, None, ExprFlag(0))
    }

    pub(super) fn parse_expr_with_flags(&mut self, level: L, flags: ExprFlag) -> LexResult<Expr<'a>> {
        self.parse_expr_common(level, None, flags)
    }

    pub(super) fn parse_expr_common(
        &mut self,
        level: L,
        mut errors: Option<&mut DeferredErrors>,
        flags: ExprFlag,
    ) -> LexResult<Expr<'a>> {
        let expr = self.parse_prefix_with_comments(level, errors.as_deref_mut(), flags)?;
        self.parse_suffix(expr, level, errors, flags)
    }

    // Note: This part of parseExprCommon is also used for each right operand
    // when parsing a chain of right-associative operators iteratively.
    fn parse_prefix_with_comments(
        &mut self,
        level: L,
        mut errors: Option<&mut DeferredErrors>,
        flags: ExprFlag,
    ) -> LexResult<Expr<'a>> {
        let lexer_comment_flags = self.lexer.has_comment_before;
        let mut expr = self.parse_prefix(level, errors.as_deref_mut(), flags)?;

        if lexer_comment_flags.has(PURE_COMMENT_BEFORE | NO_SIDE_EFFECTS_COMMENT_BEFORE)
            && !self.options.ignore_dce_annotations
        {
            if lexer_comment_flags.has(NO_SIDE_EFFECTS_COMMENT_BEFORE) {
                match &mut expr.data {
                    E::EArrow(e) => e.has_no_side_effects_comment = true,
                    E::EFunction(e) => e.r#fn.has_no_side_effects_comment = true,
                    _ => {}
                }
            }

            // There is no formal spec for "__PURE__" comments but from reverse-
            // engineering, it looks like they apply to the next CallExpression or
            // NewExpression. So in "/* @__PURE__ */ a().b() + c()" the comment applies
            // to the expression "a().b()".
            if lexer_comment_flags.has(PURE_COMMENT_BEFORE) && level < LCall {
                expr = self.parse_suffix(expr, LNew, errors, flags)?;
                match &mut expr.data {
                    E::ECall(e) => e.can_be_unwrapped_if_unused = true,
                    E::ENew(e) => e.can_be_unwrapped_if_unused = true,
                    _ => {}
                }
            }
        }
        Ok(expr)
    }

    pub(super) fn parse_suffix(
        &mut self,
        mut left: Expr<'a>,
        level: L,
        errors: Option<&mut DeferredErrors>,
        mut flags: ExprFlag,
    ) -> LexResult<Expr<'a>> {
        let mut optional_chain = OptionalChainNone;
        let mut after_as_loc = Loc { start: -1 };

        loop {
            if self.lexer.loc() == self.after_arrow_body_loc {
                while self.lexer.token == TComma {
                    if level >= LComma {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpComma, LComma)?;
                }
                return Ok(left);
            }

            // Stop now if this token is forbidden to follow a TypeScript "as" cast
            let operator_range = self.lexer.range();
            if operator_range.loc == self.forbid_suffix_after_as_loc {
                return Ok(left);
            }
            let is_after_as = operator_range.loc == after_as_loc;

            // Reset the optional chain flag by default. That way we won't accidentally
            // treat "c.d" as OptionalChainContinue in "a?.b + c.d".
            let old_optional_chain = optional_chain;
            optional_chain = OptionalChainNone;

            match self.lexer.token {
                TDot => {
                    self.lexer.next()?;

                    if self.lexer.token == TPrivateIdentifier {
                        // "a.#b"
                        // "a?.b.#c"
                        if matches!(left.data, E::ESuper(_)) {
                            return Err(self.lexer.expected(TIdentifier));
                        }
                        left = self.parse_private_access(left, old_optional_chain)?;
                    } else {
                        // "a.b"
                        // "a?.b.c"
                        if !self.lexer.is_identifier_or_keyword() {
                            self.lexer.expect(TIdentifier)?;
                        }
                        let name = self.lexer.identifier.clone();
                        let name_loc = self.lexer.loc();
                        self.lexer.next()?;
                        left = Expr {
                            loc: left.loc,
                            data: self.dot_or_mangled_prop_parse(
                                left,
                                &name,
                                name_loc,
                                old_optional_chain,
                                WasOriginallyDot,
                            ),
                        };
                    }

                    optional_chain = old_optional_chain;
                }

                TQuestionDot => {
                    if flags.has(EXPR_FLAG_IS_NEW_TARGET) {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            self.lexer.range(),
                            "Cannot use an unparenthesized optional chain inside the target of \"new\"",
                        );
                        flags &= !EXPR_FLAG_IS_NEW_TARGET; // Don't report this error more than once in this spot
                    }

                    self.lexer.next()?;
                    let mut optional_start = OptionalChainStart;

                    // Remove unnecessary optional chains
                    if self.options.minify_syntax
                        && matches!(to_null_or_undefined_with_side_effects(&left.data), Some((false, _)))
                    {
                        optional_start = OptionalChainNone;
                    }

                    match self.lexer.token {
                        TOpenBracket => {
                            // "a?.[b]"
                            left = self.parse_index_suffix(left, optional_start)?;
                        }
                        TOpenParen => {
                            // "a?.()"
                            if level >= LCall {
                                return Ok(left);
                            }
                            left = self.parse_call_suffix(left, optional_start)?;
                        }
                        TLessThan | TLessThanLessThan => {
                            // "a?.<T>()"
                            // "a?.<<T>() => T>()"
                            if !self.options.ts.parse {
                                return Err(self.lexer.expected(TIdentifier));
                            }
                            self.skip_type_script_type_arguments(Default::default())?;
                            if self.lexer.token != TOpenParen {
                                return Err(self.lexer.expected(TOpenParen));
                            }
                            if level >= LCall {
                                return Ok(left);
                            }
                            left = self.parse_call_suffix(left, optional_start)?;
                        }
                        TPrivateIdentifier => {
                            // "a?.#b"
                            left = self.parse_private_access(left, optional_start)?;
                        }
                        _ => {
                            // "a?.b"
                            if !self.lexer.is_identifier_or_keyword() {
                                self.lexer.expect(TIdentifier)?;
                            }
                            let name = self.lexer.identifier.clone();
                            let name_loc = self.lexer.loc();
                            self.lexer.next()?;
                            left = Expr {
                                loc: left.loc,
                                data: self.dot_or_mangled_prop_parse(
                                    left,
                                    &name,
                                    name_loc,
                                    optional_start,
                                    WasOriginallyDot,
                                ),
                            };
                        }
                    }

                    // Only continue if we have started
                    if optional_start == OptionalChainStart {
                        optional_chain = OptionalChainContinue;
                    }
                }

                TNoSubstitutionTemplateLiteral | TTemplateHead => {
                    if old_optional_chain != OptionalChainNone {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            self.lexer.range(),
                            "Template literals cannot have an optional chain as a tag",
                        );
                    }
                    let head_loc = self.lexer.loc();
                    let (head_cooked, head_raw) = self.lexer.cooked_and_raw_template_contents();
                    let head_cooked = self.alloc.slice(head_cooked.as_deref().unwrap_or_default());
                    let head_raw = match head_raw {
                        std::borrow::Cow::Borrowed(raw) => raw,
                        std::borrow::Cow::Owned(raw) => self.alloc.slice(&raw),
                    };
                    let parts = if self.lexer.token == TTemplateHead {
                        self.parse_template_parts(true /* includeRaw */)?.0
                    } else {
                        self.lexer.next()?;
                        self.alloc.new_vec()
                    };
                    left = Expr {
                        loc: left.loc,
                        data: E::ETemplate(self.alloc.new_box(ETemplate {
                            tag_was_originally_property_access: is_property_access(&left),
                            tag_or_nil: Some(left),
                            head_loc,
                            head_cooked,
                            head_raw,
                            parts,
                            ..Default::default()
                        })),
                    };
                }

                TOpenBracket => {
                    // When parsing a decorator, ignore EIndex expressions since they may be
                    // part of a computed property:
                    //
                    //   class Foo {
                    //     @foo ['computed']() {}
                    //   }
                    //
                    // This matches the behavior of the TypeScript compiler.
                    if flags.has(EXPR_FLAG_DECORATOR) {
                        return Ok(left);
                    }
                    left = self.parse_index_suffix(left, old_optional_chain)?;
                    optional_chain = old_optional_chain;
                }

                TOpenParen => {
                    if level >= LCall {
                        return Ok(left);
                    }
                    left = self.parse_call_suffix(left, old_optional_chain)?;
                    optional_chain = old_optional_chain;
                }

                TQuestion => {
                    if level >= LConditional {
                        return Ok(left);
                    }
                    self.lexer.next()?;

                    // Stop now if we're parsing one of these:
                    // "(a?) => {}"
                    // "(a?: b) => {}"
                    // "(a?, b?) => {}"
                    if self.options.ts.parse
                        && left.loc == self.latest_arrow_arg_loc
                        && matches!(self.lexer.token, TColon | TCloseParen | TComma)
                    {
                        let Some(errors) = errors else {
                            return Err(self.lexer.unexpected());
                        };
                        errors.invalid_expr_after_question = self.lexer.range();
                        return Ok(left);
                    }

                    // Allow "in" in between "?" and ":"
                    let old_allow_in = self.allow_in;
                    self.allow_in = true;

                    let yes = self.parse_expr_with_flags(LComma, EXPR_FLAG_AFTER_QUESTION_AND_BEFORE_COLON)?;

                    self.allow_in = old_allow_in;

                    self.lexer.expect(TColon)?;
                    let no = self.parse_expr_with_flags(LComma, flags & EXPR_FLAG_AFTER_QUESTION_AND_BEFORE_COLON)?;
                    left = Expr { loc: left.loc, data: E::EIf(self.alloc.new_box(EIf { test: left, yes, no })) };
                }

                TExclamation => {
                    // Skip over TypeScript non-null assertions
                    if self.lexer.has_newline_before {
                        return Ok(left);
                    }
                    if !self.options.ts.parse {
                        return Err(self.lexer.unexpected());
                    }
                    self.lexer.next()?;
                    optional_chain = old_optional_chain;
                }

                TMinusMinus | TPlusPlus => {
                    if self.lexer.has_newline_before || level >= LPostfix {
                        return Ok(left);
                    }
                    let op = if self.lexer.token == TMinusMinus { UnOpPostDec } else { UnOpPostInc };
                    self.lexer.next()?;
                    left = Expr {
                        loc: left.loc,
                        data: E::EUnary(self.alloc.new_box(EUnary { op, value: left, ..Default::default() })),
                    };
                }

                TComma => {
                    if level >= LComma {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpComma, LComma)?;
                }

                TPlus => {
                    if level >= LAdd {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpAdd, LAdd)?;
                }

                TPlusEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpAddAssign)?;
                }

                TMinus => {
                    if level >= LAdd {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpSub, LAdd)?;
                }

                TMinusEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpSubAssign)?;
                }

                TAsterisk => {
                    if level >= LMultiply {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpMul, LMultiply)?;
                }

                TAsteriskAsterisk => {
                    if level >= LExponentiation {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpPow)?;
                }

                TAsteriskAsteriskEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpPowAssign)?;
                }

                TAsteriskEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpMulAssign)?;
                }

                TPercent => {
                    if level >= LMultiply {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpRem, LMultiply)?;
                }

                TPercentEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpRemAssign)?;
                }

                TSlash => {
                    if level >= LMultiply {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpDiv, LMultiply)?;
                }

                TSlashEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpDivAssign)?;
                }

                TEqualsEquals => {
                    if level >= LEquals {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpLooseEq, LEquals)?;
                }

                TExclamationEquals => {
                    if level >= LEquals {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpLooseNe, LEquals)?;
                }

                TEqualsEqualsEquals => {
                    if level >= LEquals {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpStrictEq, LEquals)?;
                }

                TExclamationEqualsEquals => {
                    if level >= LEquals {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpStrictNe, LEquals)?;
                }

                TLessThan => {
                    // TypeScript allows type arguments to be specified with angle brackets
                    // inside an expression. Unlike in other languages, this unfortunately
                    // appears to require backtracking to parse.
                    if self.options.ts.parse && self.try_skip_type_arguments_in_expression_with_backtracking()? {
                        optional_chain = old_optional_chain;
                        continue;
                    }

                    if level >= LCompare {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpLt, LCompare)?;
                }

                TLessThanEquals => {
                    if level >= LCompare {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpLe, LCompare)?;
                }

                TGreaterThan => {
                    if level >= LCompare {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpGt, LCompare)?;
                }

                TGreaterThanEquals => {
                    if level >= LCompare {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpGe, LCompare)?;
                }

                TLessThanLessThan => {
                    // TypeScript allows type arguments to be specified with angle brackets
                    // inside an expression. Unlike in other languages, this unfortunately
                    // appears to require backtracking to parse.
                    if self.options.ts.parse && self.try_skip_type_arguments_in_expression_with_backtracking()? {
                        optional_chain = old_optional_chain;
                        continue;
                    }

                    if level >= LShift {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpShl, LShift)?;
                }

                TLessThanLessThanEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpShlAssign)?;
                }

                TGreaterThanGreaterThan => {
                    if level >= LShift {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpShr, LShift)?;
                }

                TGreaterThanGreaterThanEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpShrAssign)?;
                }

                TGreaterThanGreaterThanGreaterThan => {
                    if level >= LShift {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpUShr, LShift)?;
                }

                TGreaterThanGreaterThanGreaterThanEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpUShrAssign)?;
                }

                TQuestionQuestion => {
                    if level >= LNullishCoalescing {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpNullishCoalescing, LNullishCoalescing)?;
                }

                TQuestionQuestionEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpNullishCoalescingAssign)?;
                }

                TBarBar => {
                    if level >= LLogicalOr {
                        return Ok(left);
                    }

                    // Prevent "||" inside "??" from the right
                    if level == LNullishCoalescing {
                        self.log_nullish_coalescing_error_precedence_error("||");
                    }

                    left = self.binary_expr(left, BinOpLogicalOr, LLogicalOr)?;

                    // Prevent "||" inside "??" from the left
                    if level < LNullishCoalescing {
                        left = self.parse_suffix(left, LLogicalOr, None, flags)?;
                        if self.lexer.token == TQuestionQuestion {
                            self.log_nullish_coalescing_error_precedence_error("||");
                        }
                    }
                }

                TBarBarEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpLogicalOrAssign)?;
                }

                TAmpersandAmpersand => {
                    if level >= LLogicalAnd {
                        return Ok(left);
                    }

                    // Prevent "&&" inside "??" from the right
                    if level == LNullishCoalescing {
                        self.log_nullish_coalescing_error_precedence_error("&&");
                    }

                    left = self.binary_expr(left, BinOpLogicalAnd, LLogicalAnd)?;

                    // Prevent "&&" inside "??" from the left
                    if level < LNullishCoalescing {
                        left = self.parse_suffix(left, LLogicalOr, None, flags)?;
                        if self.lexer.token == TQuestionQuestion {
                            self.log_nullish_coalescing_error_precedence_error("&&");
                        }
                    }
                }

                TAmpersandAmpersandEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpLogicalAndAssign)?;
                }

                TBar => {
                    if level >= LBitwiseOr {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpBitwiseOr, LBitwiseOr)?;
                }

                TBarEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpBitwiseOrAssign)?;
                }

                TAmpersand => {
                    if level >= LBitwiseAnd {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpBitwiseAnd, LBitwiseAnd)?;
                }

                TAmpersandEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpBitwiseAndAssign)?;
                }

                TCaret => {
                    if level >= LBitwiseXor {
                        return Ok(left);
                    }
                    left = self.binary_expr(left, BinOpBitwiseXor, LBitwiseXor)?;
                }

                TCaretEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpBitwiseXorAssign)?;
                }

                TEquals => {
                    if level >= LAssign {
                        return Ok(left);
                    }
                    left = self.parse_right_associative(left, BinOpAssign)?;
                }

                TIn => {
                    if level >= LCompare || !self.allow_in {
                        return Ok(left);
                    }

                    // Warn about "!a in b" instead of "!(a in b)"
                    self.warn_suspicious_boolean_not(&left, "in");
                    left = self.binary_expr(left, BinOpIn, LCompare)?;
                }

                TInstanceof => {
                    if level >= LCompare {
                        return Ok(left);
                    }

                    // Warn about "!a instanceof b" instead of "!(a instanceof b)". Here's an
                    // example of code with this problem: https://github.com/mrdoob/three.js/pull/11182.
                    self.warn_suspicious_boolean_not(&left, "instanceof");
                    left = self.binary_expr(left, BinOpInstanceof, LCompare)?;
                }

                _ => {
                    // Handle the TypeScript "as"/"satisfies" operator
                    if self.options.ts.parse
                        && level < LCompare
                        && !self.lexer.has_newline_before
                        && (self.lexer.is_contextual_keyword("as") || self.lexer.is_contextual_keyword("satisfies"))
                    {
                        self.lexer.next()?;
                        self.skip_type_script_type(LLowest)?;

                        // These tokens are not allowed to follow a cast expression. This isn't
                        // an outright error because it may be on a new line, in which case it's
                        // the start of a new expression when it's after a cast:
                        //
                        //   x = y as z
                        //   (something);
                        //
                        if matches!(
                            self.lexer.token,
                            TPlusPlus
                                | TMinusMinus
                                | TNoSubstitutionTemplateLiteral
                                | TTemplateHead
                                | TOpenParen
                                | TOpenBracket
                                | TQuestionDot
                        ) || self.lexer.token.is_assign()
                        {
                            self.forbid_suffix_after_as_loc = self.lexer.loc();
                            return Ok(left);
                        }
                        after_as_loc = self.lexer.loc();
                        continue;
                    }
                    return Ok(left);
                }
            }

            // See: https://github.com/microsoft/TypeScript/issues/63527
            if !cfg!(feature = "wasm-slim") && is_after_as {
                if let E::EBinary(binary) = &left.data {
                    if let E::EBinary(binary_left) = &binary.left.data {
                        let right_level = binary.op.entry().level as u8 + u8::from(binary.op.is_right_associative());
                        if !binary_left.is_parenthesized && right_level > binary_left.op.entry().level as u8 {
                            let start = binary.left.loc;
                            let end = self.source.loc_before_whitespace(operator_range.loc);
                            let wrap_range = Range { loc: start, len: end.start - start.start };
                            let mut note = logger::MsgData { text: "This is a syntax error in newer versions of TypeScript because the type cast has unintuitive precedence in this case.".into(), ..Default::default() };
                            let text = self.source.text_for_range(wrap_range);
                            if !text.contains(&b'\n') {
                                note = self.tracker.msg_data(
                                    wrap_range,
                                    note.text
                                        + " Surround the inner expression in parentheses to silence this warning:",
                                );
                                if let Some(location) = &mut note.location {
                                    location.suggestion = text_for_parentheses_suggestion(text);
                                }
                            }
                            self.log.add_id_with_notes(logger::MSG_ID_JS_CONFUSING_TYPE_SCRIPT_CAST, logger::Warning, Some(&mut self.tracker), operator_range,
                                format!("Operator {} should not directly follow a TypeScript type cast after the {} operator",
                                    go_std::strconv::quote_str(binary.op.entry().text), go_std::strconv::quote_str(binary_left.op.entry().text)),
                                vec![note]);
                        }
                    }
                }
            }
        }
    }

    // Note: Share the identical optional and non-optional cases from parseSuffix.
    fn parse_private_access(&mut self, left: Expr<'a>, optional_chain: OptionalChain) -> LexResult<Expr<'a>> {
        let name = self.lexer.identifier.clone();
        let name_loc = self.lexer.loc();
        let raw = self.lexer.raw();
        self.report_private_name_usage(self.identifier_bytes(&name, raw));
        self.lexer.next()?;
        let r#ref = self.store_identifier_in_ref(&name, raw);
        Ok(Expr {
            loc: left.loc,
            data: E::EIndex(self.alloc.new_box(EIndex {
                target: left,
                index: Expr {
                    loc: name_loc,
                    data: E::EPrivateIdentifier(self.alloc.new_box(EPrivateIdentifier { r#ref })),
                },
                optional_chain,
                ..Default::default()
            })),
        })
    }

    fn parse_index_suffix(&mut self, left: Expr<'a>, optional_chain: OptionalChain) -> LexResult<Expr<'a>> {
        self.lexer.next()?;

        // Allow "in" inside the brackets
        let old_allow_in = self.allow_in;
        self.allow_in = true;

        let index = self.parse_expr(LLowest)?;

        self.allow_in = old_allow_in;

        let close_bracket_loc = self.save_expr_comments_here();
        self.lexer.expect(TCloseBracket)?;
        Ok(Expr {
            loc: left.loc,
            data: E::EIndex(self.alloc.new_box(EIndex {
                target: left,
                index,
                optional_chain,
                close_bracket_loc,
                ..Default::default()
            })),
        })
    }

    fn parse_call_suffix(&mut self, left: Expr<'a>, optional_chain: OptionalChain) -> LexResult<Expr<'a>> {
        let kind = if is_property_access(&left) { TargetWasOriginallyPropertyAccess } else { NormalCall };
        let (args, close_paren_loc, is_multi_line) = self.parse_call_args()?;
        Ok(Expr {
            loc: left.loc,
            data: E::ECall(self.alloc.new_box(ECall {
                target: left,
                args,
                close_paren_loc,
                optional_chain,
                is_multi_line,
                kind,
                ..Default::default()
            })),
        })
    }

    // Note: A syntax error while parsing the next operand must not cause a
    // recursive drop of the partial tree. Rotate each left child up until the
    // root can be removed, then continue with its right child.
    #[cold]
    fn discard_binary_tree(mut expr: Expr<'a>) {
        while let E::EBinary(mut root) = expr.data {
            if let E::EBinary(mut left) = root.left.take().data {
                root.left = left.right.take();
                left.right.data = E::EBinary(root);
                expr.data = E::EBinary(left);
            } else {
                expr = root.right.take();
            }
        }
    }

    fn binary_expr(&mut self, left: Expr<'a>, op: OpCode, level: L) -> LexResult<Expr<'a>> {
        let right = match self.lexer.next().and_then(|()| self.parse_expr(level)) {
            Ok(right) => right,
            Err(err) => {
                Self::discard_binary_tree(left);
                return Err(err);
            }
        };
        Ok(Expr {
            loc: left.loc,
            data: E::EBinary(self.alloc.new_box(EBinary { op, left, right, ..Default::default() })),
        })
    }

    // Note: Go's stack grows with the depth of an assignment or exponentiation
    // chain. Instead, fill in each right operand in place without a temporary
    // stack. Parse each prefix at the original level (LAssign-1 or
    // LExponentiation-1), and stop the suffix before the next operator of
    // equal precedence. Only those operators can extend this chain.
    fn parse_right_associative(&mut self, mut left: Expr<'a>, mut op: OpCode) -> LexResult<Expr<'a>> {
        let (prefix_level, suffix_level) =
            if op == BinOpPow { (LMultiply, LExponentiation) } else { (LYield, LAssign) };
        let mut result = Expr::default();
        let mut slot = &mut result;
        loop {
            let right = self
                .lexer
                .next()
                .and_then(|()| self.parse_prefix_with_comments(prefix_level, None, ExprFlag(0)))
                .and_then(|right| self.parse_suffix(right, suffix_level, None, ExprFlag(0)));
            let right = match right {
                Ok(right) => right,
                Err(err) => {
                    Self::discard_binary_tree(left);
                    Self::discard_binary_tree(result);
                    return Err(err);
                }
            };

            *slot = Expr {
                loc: left.loc,
                data: E::EBinary(self.alloc.new_box(EBinary { op, left, right, ..Default::default() })),
            };
            let E::EBinary(binary) = &mut slot.data else { unreachable!() };
            if self.lexer.loc() == self.after_arrow_body_loc || self.lexer.loc() == self.forbid_suffix_after_as_loc {
                break;
            }
            if op == BinOpPow {
                if self.lexer.token != TAsteriskAsterisk {
                    break;
                }
            } else {
                op = match self.lexer.token {
                    TPlusEquals => BinOpAddAssign,
                    TMinusEquals => BinOpSubAssign,
                    TAsteriskAsteriskEquals => BinOpPowAssign,
                    TAsteriskEquals => BinOpMulAssign,
                    TPercentEquals => BinOpRemAssign,
                    TSlashEquals => BinOpDivAssign,
                    TLessThanLessThanEquals => BinOpShlAssign,
                    TGreaterThanGreaterThanEquals => BinOpShrAssign,
                    TGreaterThanGreaterThanGreaterThanEquals => BinOpUShrAssign,
                    TQuestionQuestionEquals => BinOpNullishCoalescingAssign,
                    TBarBarEquals => BinOpLogicalOrAssign,
                    TAmpersandAmpersandEquals => BinOpLogicalAndAssign,
                    TBarEquals => BinOpBitwiseOrAssign,
                    TAmpersandEquals => BinOpBitwiseAndAssign,
                    TCaretEquals => BinOpBitwiseXorAssign,
                    TEquals => BinOpAssign,
                    _ => break,
                };
            }
            slot = &mut binary.right;
            left = slot.take();
        }
        Ok(result)
    }

    fn warn_suspicious_boolean_not(&mut self, left: &Expr<'a>, op: &str) {
        if cfg!(feature = "wasm-slim") {
            return;
        }
        let kind = if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
        if matches!(&left.data, E::EUnary(e) if e.op == UnOpNot) {
            let r = Range {
                loc: left.loc,
                len: self.source.loc_before_whitespace(self.lexer.loc()).start - left.loc.start,
            };
            let mut data =
                self.tracker.msg_data(r, format!("Suspicious use of the \"!\" operator inside the \"{op}\" operator"));
            if let Some(location) = &mut data.location {
                location.suggestion = text_for_parentheses_suggestion(self.source.text_for_range(r));
            }
            self.log.add_msg_id(logger::MSG_ID_JS_SUSPICIOUS_BOOLEAN_NOT, logger::Msg {
                kind,
                data,
                notes: vec![logger::MsgData {
                    text: format!("The code \"!x {op} y\" is parsed as \"(!x) {op} y\". You need to insert parentheses to get \"!(x {op} y)\" instead."),
                    ..Default::default()
                }],
                ..Default::default()
            });
        }
    }

    // Note: The declaration slice returned separately in Go is owned by SLocal.
    // Callers can borrow it from the returned statement instead of copying it.
    pub(super) fn parse_expr_or_let_or_using_stmt(
        &mut self,
        mut opts: ParseStmtOpts<'a>,
    ) -> LexResult<(Option<Expr<'a>>, Option<Stmt<'a>>)> {
        let mut could_be_let = false;
        let mut could_be_using = false;
        let mut could_be_await_using = false;
        let token_range = self.lexer.range();

        if self.lexer.token == TIdentifier {
            let raw = self.lexer.raw();
            could_be_let = raw == b"let";
            could_be_using = raw == b"using";
            could_be_await_using = raw == b"await" && self.fn_or_arrow_data_parse.r#await == AwaitOrYield::AllowExpr;
        }

        if !could_be_let && !could_be_using && !could_be_await_using {
            let mut flags = ExprFlag(0);
            if opts.is_for_loop_init {
                flags |= EXPR_FLAG_FOR_LOOP_INIT;
            }
            if opts.is_for_await_loop_init {
                flags |= EXPR_FLAG_FOR_AWAIT_LOOP_INIT;
            }
            return Ok((Some(self.parse_expr_common(LLowest, None, flags)?), None));
        }

        let name = self.lexer.identifier.clone();
        self.lexer.next()?;

        if could_be_let {
            let mut is_let = opts.is_export;
            if matches!(self.lexer.token, TIdentifier | TOpenBracket | TOpenBrace)
                && (matches!(opts.lexical_decl, LexicalDecl::AllowAll)
                    || !self.lexer.has_newline_before
                    || self.lexer.token == TOpenBracket)
            {
                is_let = true;
            }
            if is_let {
                // Handle a "let" declaration
                if !matches!(opts.lexical_decl, LexicalDecl::AllowAll) {
                    self.forbid_lexical_decl(token_range.loc);
                }
                self.mark_syntax_feature(compat::CONST_AND_LET, token_range);
                let is_export = opts.is_export;
                let decls = self.parse_and_declare_decls(ast::SymbolOther, &opts)?;
                return Ok((
                    None,
                    Some(Stmt {
                        loc: token_range.loc,
                        data: S::SLocal(self.alloc.new_box(SLocal {
                            kind: LocalLet,
                            decls,
                            is_export,
                            ..Default::default()
                        })),
                    }),
                ));
            }
        } else if could_be_using
            && self.lexer.token == TIdentifier
            && !self.lexer.has_newline_before
            && (!opts.is_for_loop_init || self.lexer.raw() != b"of")
        {
            // Handle a "using" declaration
            if opts.is_case_body {
                self.forbid_using_in_switch(token_range.loc);
            } else if !matches!(opts.lexical_decl, LexicalDecl::AllowAll) {
                self.forbid_lexical_decl(token_range.loc);
            }
            opts.is_using_stmt = true;
            let is_export = opts.is_export;
            let is_for_loop_init = opts.is_for_loop_init;
            let decls = self.parse_and_declare_decls(ast::SymbolConst, &opts)?;
            if !is_for_loop_init {
                self.require_initializers(LocalUsing, &decls);
            }
            return Ok((
                None,
                Some(Stmt {
                    loc: token_range.loc,
                    data: S::SLocal(self.alloc.new_box(SLocal {
                        kind: LocalUsing,
                        decls,
                        is_export,
                        ..Default::default()
                    })),
                }),
            ));
        } else if could_be_await_using {
            // Handle an "await using" declaration
            if self.fn_or_arrow_data_parse.is_top_level {
                self.top_level_await_keyword = token_range;
            }
            let mut value = if self.lexer.token == TIdentifier && self.lexer.raw() == b"using" {
                let using_loc = self.save_expr_comments_here();
                let using_range = self.lexer.range();
                self.lexer.next()?;
                if self.lexer.token == TIdentifier && !self.lexer.has_newline_before {
                    // It's an "await using" declaration if we get here
                    if opts.is_case_body {
                        self.forbid_using_in_switch(using_range.loc);
                    } else if !matches!(opts.lexical_decl, LexicalDecl::AllowAll) {
                        self.forbid_lexical_decl(using_range.loc);
                    }
                    opts.is_using_stmt = true;
                    let is_export = opts.is_export;
                    let is_for_loop_init = opts.is_for_loop_init;
                    let decls = self.parse_and_declare_decls(ast::SymbolConst, &opts)?;
                    if !is_for_loop_init {
                        self.require_initializers(LocalAwaitUsing, &decls);
                    }
                    return Ok((
                        None,
                        Some(Stmt {
                            loc: token_range.loc,
                            data: S::SLocal(self.alloc.new_box(SLocal {
                                kind: LocalAwaitUsing,
                                decls,
                                is_export,
                                ..Default::default()
                            })),
                        }),
                    ));
                }
                let r#ref = self.store_allocated_name_in_ref(b"using");
                Expr {
                    loc: using_loc,
                    data: E::EIdentifier(self.alloc.new_box(EIdentifier { r#ref, ..Default::default() })),
                }
            } else {
                self.parse_expr(LPrefix)?
            };
            if self.lexer.token == TAsteriskAsterisk {
                return Err(self.lexer.unexpected());
            }
            value = self.parse_suffix(value, LPrefix, None, ExprFlag(0))?;
            let expr = Expr { loc: token_range.loc, data: E::EAwait(self.alloc.new_box(EAwait { value })) };
            return Ok((Some(self.parse_suffix(expr, LLowest, None, ExprFlag(0))?), None));
        }

        // Parse the remainder of this expression that starts with an identifier
        let r#ref = self.store_name_in_ref(&name);
        let expr = Expr {
            loc: token_range.loc,
            data: E::EIdentifier(self.alloc.new_box(EIdentifier { r#ref, ..Default::default() })),
        };
        Ok((Some(self.parse_suffix(expr, LLowest, None, ExprFlag(0))?), None))
    }

    pub(super) fn parse_call_args(&mut self) -> LexResult<(arena::Vec<'a, Expr<'a>>, Loc, bool)> {
        let mut args = self.alloc.new_vec();
        let mut is_multi_line = false;
        // Allow "in" inside call arguments
        let old_allow_in = self.allow_in;
        self.allow_in = true;

        self.lexer.expect(TOpenParen)?;

        while self.lexer.token != TCloseParen {
            if self.lexer.has_newline_before {
                is_multi_line = true;
            }
            let loc = self.lexer.loc();
            let is_spread = self.lexer.token == TDotDotDot;
            if is_spread {
                self.mark_syntax_feature(compat::REST_ARGUMENT, self.lexer.range());
                self.lexer.next()?;
            }
            let mut arg = self.parse_expr(LComma)?;
            if is_spread {
                arg = Expr { loc, data: E::ESpread(self.alloc.new_box(ESpread { value: arg })) };
            }
            args.push(self.alloc, arg);
            if self.lexer.token != TComma {
                break;
            }
            if self.lexer.has_newline_before {
                is_multi_line = true;
            }
            self.lexer.next()?;
        }

        if self.lexer.has_newline_before {
            is_multi_line = true;
        }
        let close_paren_loc = self.save_expr_comments_here();
        self.lexer.expect(TCloseParen)?;
        self.allow_in = old_allow_in;
        Ok((args, close_paren_loc, is_multi_line))
    }
}

impl<'a> Parser<'a> {
    fn parse_jsx_namespaced_name(&mut self) -> LexResult<(Range, MaybeSubstring<'a>)> {
        let mut name_range = self.lexer.range();
        let name = self.lexer.identifier.clone();
        self.lexer.expect_inside_jsx_element(TIdentifier)?;

        // Parse JSX namespaces. These are not supported by React or TypeScript
        // but someone using JSX syntax in more obscure ways may find a use for
        // them. A namespaced name is just always turned into a string so you
        // can't use this feature to reference JavaScript identifiers.
        if self.lexer.token == TColon {
            // Parse the colon
            name_range.len = self.lexer.range().end() - name_range.loc.start;
            let mut ns = name.string.into_owned();
            ns.push(':');
            self.lexer.next_inside_jsx_element()?;

            // Parse the second identifier
            if self.lexer.token == TIdentifier {
                name_range.len = self.lexer.range().end() - name_range.loc.start;
                ns.push_str(&self.lexer.identifier.string);
                self.lexer.next_inside_jsx_element()?;
            } else {
                self.log.add_error(
                    Some(&mut self.tracker),
                    Range { loc: Loc { start: name_range.end() }, len: 0 },
                    format!("Expected identifier after {} in namespaced JSX name", go_std::strconv::quote_str(&ns)),
                );
                return Err(LexerPanic);
            }
            return Ok((name_range, MaybeSubstring { string: Cow::Owned(ns), ..Default::default() }));
        }

        Ok((name_range, name))
    }
}

fn tag_or_fragment_help_text(tag: &str) -> String {
    if tag.is_empty() {
        return "fragment tag".into();
    }
    format!("{} tag", go_std::strconv::quote_str(tag))
}

impl<'a> Parser<'a> {
    fn parse_jsx_tag(&mut self) -> LexResult<(Range, Cow<'a, str>, Option<Expr<'a>>)> {
        let loc = self.lexer.loc();

        // A missing tag is a fragment
        if self.lexer.token == TGreaterThan {
            return Ok((Range { loc, len: 0 }, Cow::Borrowed(""), None));
        }

        // The tag is an identifier
        let (mut tag_range, tag_name) = self.parse_jsx_namespaced_name()?;

        // Certain identifiers are strings
        if tag_name.string.contains(['-', ':'])
            || (self.lexer.token != TDot && tag_name.string.as_bytes()[0].is_ascii_lowercase())
        {
            let value = self.identifier_utf16(&tag_name.string);
            return Ok((
                tag_range,
                tag_name.string,
                Some(Expr { loc, data: E::EString(self.alloc.new_box(EString { value, ..Default::default() })) }),
            ));
        }

        // Otherwise, this is an identifier
        let mut tag = Expr {
            loc,
            data: E::EIdentifier(
                self.alloc.new_box(EIdentifier { r#ref: self.store_name_in_ref(&tag_name), ..Default::default() }),
            ),
        };

        // Parse a member expression chain
        let mut chain = tag_name.string;
        while self.lexer.token == TDot {
            self.lexer.next_inside_jsx_element()?;
            let member_range = self.lexer.range();
            let member = self.lexer.identifier.clone();
            self.lexer.expect_inside_jsx_element(TIdentifier)?;

            // Dashes are not allowed in member expression chains
            if let Some(index) = member.string.find('-') {
                self.log.add_error(
                    Some(&mut self.tracker),
                    Range { loc: Loc { start: member_range.loc.start + index as i32 }, len: 0 },
                    "Unexpected \"-\"",
                );
                return Err(LexerPanic);
            }

            chain.to_mut().push('.');
            chain.to_mut().push_str(&member.string);
            tag = Expr {
                loc,
                data: self.dot_or_mangled_prop_parse(
                    tag,
                    &member,
                    member_range.loc,
                    OptionalChainNone,
                    WasOriginallyDot,
                ),
            };
            tag_range.len = member_range.loc.start + member_range.len - tag_range.loc.start;
        }

        Ok((tag_range, chain, Some(tag)))
    }

    pub(super) fn parse_jsx_element(&mut self, loc: Loc) -> LexResult<Expr<'a>> {
        // Keep track of the location of the first JSX element for error messages
        if self.first_jsx_element_loc.start == -1 {
            self.first_jsx_element_loc = loc;
        }

        // Parse the tag
        let (start_range, start_text, start_tag_or_nil) = self.parse_jsx_tag()?;

        // The tag may have TypeScript type arguments: "<Foo<T>/>"
        if self.options.ts.parse {
            // Pass a flag to the type argument skipper because we need to call
            // js_lexer.NextInsideJSXElement() after we hit the closing ">". The next
            // token after the ">" might be an attribute name with a dash in it
            // like this: "<Foo<T> data-disabled/>"
            self.skip_type_script_type_arguments(SkipTypeScriptTypeArgumentsOpts {
                is_inside_jsx_element: true,
                ..Default::default()
            })?;
        }

        // Parse attributes
        let mut previous_string_with_backslash_loc = Loc::default();
        let mut properties = self.alloc.new_vec();
        let mut is_single_line = true;
        if start_tag_or_nil.is_some() {
            loop {
                if self.lexer.has_newline_before {
                    is_single_line = false;
                }

                match self.lexer.token {
                    TIdentifier => {
                        // Parse the key
                        let (key_range, key_name) = self.parse_jsx_namespaced_name()?;
                        let key = if self.options.mangle_props.is_some()
                            && self.is_mangled_prop(self.name_text(&key_name).as_bytes())
                            && !key_name.string.contains(':')
                        {
                            Expr {
                                loc: key_range.loc,
                                data: E::ENameOfSymbol(self.alloc.new_box(ENameOfSymbol {
                                    r#ref: self.store_name_in_ref(&key_name),
                                    ..Default::default()
                                })),
                            }
                        } else {
                            Expr {
                                loc: key_range.loc,
                                data: E::EString(self.alloc.new_box(EString {
                                    value: self.identifier_utf16(&key_name.string),
                                    ..Default::default()
                                })),
                            }
                        };

                        // Parse the value
                        let value;
                        let mut flags = PropertyFlags::default();
                        if self.lexer.token != TEquals {
                            // Implicitly true value
                            flags |= PROPERTY_WAS_SHORTHAND;
                            value = Expr {
                                loc: Loc { start: key_range.loc.start + key_range.len },
                                data: E::EBoolean(EBoolean { value: true }),
                            };
                        } else {
                            // Use NextInsideJSXElement() not Next() so we can parse a JSX-style string literal
                            self.lexer.next_inside_jsx_element()?;
                            if self.lexer.token == TStringLiteral {
                                let string_loc = self.lexer.loc();
                                if self.lexer.previous_backslash_quote_in_jsx.loc.start > string_loc.start {
                                    previous_string_with_backslash_loc = string_loc;
                                }
                                if self.options.jsx.preserve {
                                    value = Expr {
                                        loc: string_loc,
                                        data: E::EJSXText(self.alloc.new_box(EJSXText { raw: self.lexer.raw() })),
                                    };
                                } else {
                                    value = Expr {
                                        loc: string_loc,
                                        data: E::EString(self.alloc.new_box(EString {
                                            value: self.alloc.slice(self.lexer.string_literal()?),
                                            ..Default::default()
                                        })),
                                    };
                                }
                                self.lexer.next_inside_jsx_element()?;
                            } else if self.lexer.token == TLessThan {
                                // This may be removed in the future: https://github.com/facebook/jsx/issues/53
                                let loc = self.lexer.loc();
                                self.lexer.next_inside_jsx_element()?;
                                flags |= PROPERTY_WAS_SHORTHAND;
                                value = self.parse_jsx_element(loc)?;

                                // The call to parseJSXElement() above doesn't consume the last
                                // TGreaterThan because the caller knows what Next() function to call.
                                // Use NextJSXElementChild() here since the next token is inside a JSX
                                // element.
                                self.lexer.next_inside_jsx_element()?;
                            } else {
                                // Use Expect() not ExpectInsideJSXElement() so we can parse expression tokens
                                self.lexer.expect(TOpenBrace)?;
                                value = self.parse_expr(LLowest)?;
                                self.lexer.expect_inside_jsx_element(TCloseBrace)?;
                            }
                        }

                        // Add a property
                        properties.push(
                            self.alloc,
                            Property {
                                loc: key_range.loc,
                                key,
                                value_or_nil: Some(value),
                                flags,
                                ..Default::default()
                            },
                        );
                    }

                    TOpenBrace => {
                        // Use Next() not ExpectInsideJSXElement() so we can parse "..."
                        self.lexer.next()?;
                        let dot_loc = self.save_expr_comments_here();
                        self.lexer.expect(TDotDotDot)?;
                        let value = self.parse_expr(LComma)?;
                        properties.push(
                            self.alloc,
                            Property {
                                kind: PropertySpread,
                                loc: dot_loc,
                                value_or_nil: Some(value),
                                ..Default::default()
                            },
                        );

                        // Use NextInsideJSXElement() not Next() so we can parse ">>" as ">"
                        self.lexer.next_inside_jsx_element()?;
                    }
                    _ => break,
                }
            }

            // Check for and warn about duplicate attributes
            if properties.len() > 1 && !self.suppress_warnings_about_weird_code {
                // Note: Borrow the original UTF-16 keys as in warn_about_duplicate_properties.
                let mut keys = HashMap::default();
                for property in &properties {
                    if property.kind != PropertySpread {
                        if let E::EString(string) = &property.key.data {
                            if let Some(prev_loc) = keys.insert(string.value, property.key.loc) {
                                let r = js_lexer::range_of_identifier(self.source, property.key.loc);
                                let quoted = go_std::strconv::quote(&helpers::utf16_to_string(string.value));
                                let note = self.tracker.msg_data(
                                    js_lexer::range_of_identifier(self.source, prev_loc),
                                    format!("The original {quoted} attribute is here:"),
                                );
                                self.log.add_id_with_notes(
                                    logger::MSG_ID_JS_DUPLICATE_OBJECT_KEY,
                                    logger::Warning,
                                    Some(&mut self.tracker),
                                    r,
                                    format!("Duplicate {quoted} attribute in JSX element"),
                                    vec![note],
                                );
                            }
                        }
                    }
                }
            }
        }
        // People sometimes try to use the output of "JSON.stringify()" as a JSX
        // attribute when automatically-generating JSX code. Doing so is incorrect
        // because JSX strings work like XML instead of like JS (since JSX is XML-in-
        // JS). Specifically, using a backslash before a quote does not cause it to
        // be escaped:
        //
        //   JSX ends the "content" attribute here and sets "content" to 'some so-called \\'
        //                                          v
        //         <Button content="some so-called \"button text\"" />
        //                                                      ^
        //       There is no "=" after the JSX attribute "text", so we expect a ">"
        //
        // This code special-cases this error to provide a less obscure error message.
        if self.lexer.token == TSyntaxError && self.lexer.raw() == b"\\" && previous_string_with_backslash_loc.start > 0
        {
            let mut msg = logger::Msg {
                kind: logger::Error,
                data: self.tracker.msg_data(self.lexer.range(), "Unexpected backslash in JSX element"),
                ..Default::default()
            };

            // Option 1: Suggest using an XML escape
            let js_escape = self.source.text_for_range(self.lexer.previous_backslash_quote_in_jsx);
            let xml_escape = match js_escape {
                b"\\\"" => "&quot;",
                b"\\'" => "&apos;",
                _ => "",
            };
            if !xml_escape.is_empty() {
                let mut data = self.tracker.msg_data(
                    self.lexer.previous_backslash_quote_in_jsx,
                    "Quoted JSX attributes use XML-style escapes instead of JavaScript-style escapes:",
                );
                if let Some(location) = &mut data.location {
                    location.suggestion = xml_escape.into();
                }
                msg.notes.push(data);
            }

            // Option 2: Suggest using a JavaScript string
            let string_range = self.source.range_of_string(previous_string_with_backslash_loc);
            if string_range.len > 0 {
                let mut data = self.tracker.msg_data(
                    string_range,
                    "Consider using a JavaScript string inside {...} instead of a quoted JSX attribute:",
                );
                if let Some(location) = &mut data.location {
                    location.suggestion =
                        format!("{{{}}}", go_std::utf8::to_string_like_go(self.source.text_for_range(string_range)));
                }
                msg.notes.push(data);
            }

            self.log.add_msg(msg);
            return Err(LexerPanic);
        }

        // A slash here is a self-closing element
        if self.lexer.token == TSlash {
            // Use NextInsideJSXElement() not Next() so we can parse ">>" as ">"
            let close_loc = self.lexer.loc();
            self.lexer.next_inside_jsx_element()?;
            if self.lexer.token != TGreaterThan {
                return Err(self.lexer.expected(TGreaterThan));
            }
            return Ok(Expr {
                loc,
                data: E::EJSXElement(self.alloc.new_box(EJSXElement {
                    tag_or_nil: start_tag_or_nil,
                    properties,
                    close_loc,
                    is_tag_single_line: is_single_line,
                    ..Default::default()
                })),
            });
        }

        // Attempt to provide a better error message for people incorrectly trying to
        // use arrow functions in TSX (which doesn't work because they are JSX elements)
        let mut old_arrow = None;
        if self.options.ts.parse
            && properties.is_empty()
            && !start_text.is_empty()
            && self.lexer.token == TGreaterThan
            && self.source.contents[self.lexer.loc().start as usize..].starts_with(b">(")
        {
            old_arrow =
                Some((self.lexer.bad_arrow_in_tsx_range, std::mem::take(&mut self.lexer.bad_arrow_in_tsx_suggestion)));

            self.lexer.could_be_bad_arrow_in_tsx += 1;
            self.lexer.bad_arrow_in_tsx_range = Range { loc, len: self.lexer.range().end() - loc.start };
            self.lexer.bad_arrow_in_tsx_suggestion = format!("<{start_text},>");
        }

        // Note: Restore TSX hints on syntax errors too, as in Go's defer.
        let result =
            (|| {
                // Use ExpectJSXElementChild() so we parse child strings
                self.lexer.expect_jsx_element_child(TGreaterThan)?;

                // Parse the children of this element
                let mut nullable_children = self.alloc.new_vec();
                loop {
                    match self.lexer.token {
                        TStringLiteral => {
                            let child_loc = self.lexer.loc();
                            if self.options.jsx.preserve {
                                nullable_children.push(
                                    self.alloc,
                                    Expr {
                                        loc: child_loc,
                                        data: E::EJSXText(self.alloc.new_box(EJSXText { raw: self.lexer.raw() })),
                                    },
                                );
                            } else {
                                let text = self.lexer.string_literal()?;
                                // Skip this token if it turned out to be empty after trimming
                                if !text.is_empty() {
                                    nullable_children.push(
                                        self.alloc,
                                        Expr {
                                            loc: child_loc,
                                            data: E::EString(self.alloc.new_box(EString {
                                                value: self.alloc.slice(text),
                                                ..Default::default()
                                            })),
                                        },
                                    );
                                }
                            }
                            self.lexer.next_jsx_element_child();
                        }

                        TOpenBrace => {
                            // Use Next() instead of NextJSXElementChild() here since the next token is an expression
                            self.lexer.next()?;

                            // The expression is optional, and may be absent
                            if self.lexer.token == TCloseBrace {
                                // Save comments even for absent expressions
                                // Note: The AST represents a nil JSX child as EMissing, retaining its location.
                                nullable_children.push(
                                    self.alloc,
                                    Expr { loc: self.save_expr_comments_here(), data: E::EMissing(EMissing) },
                                );
                            } else if self.lexer.token == TDotDotDot {
                                // TypeScript preserves "..." before JSX child expressions here.
                                // Babel gives the error "Spread children are not supported in React"
                                // instead, so it should be safe to support this TypeScript-specific
                                // behavior. Note that TypeScript's behavior changed in TypeScript 4.5.
                                // Before that, the "..." was omitted instead of being preserved.
                                let item_loc = self.lexer.loc();
                                self.mark_syntax_feature(compat::REST_ARGUMENT, self.lexer.range());
                                self.lexer.next()?;
                                let value = self.parse_expr(LLowest)?;
                                nullable_children.push(
                                    self.alloc,
                                    Expr { loc: item_loc, data: E::ESpread(self.alloc.new_box(ESpread { value })) },
                                );
                            } else {
                                nullable_children.push(self.alloc, self.parse_expr(LLowest)?);
                            }

                            // Use ExpectJSXElementChild() so we parse child strings
                            self.lexer.expect_jsx_element_child(TCloseBrace)?;
                        }

                        TLessThan => {
                            let less_than_loc = self.lexer.loc();
                            self.lexer.next_inside_jsx_element()?;

                            if self.lexer.token != TSlash {
                                // This is a child element
                                nullable_children.push(self.alloc, self.parse_jsx_element(less_than_loc)?);

                                // The call to parseJSXElement() above doesn't consume the last
                                // TGreaterThan because the caller knows what Next() function to call.
                                // Use NextJSXElementChild() here since the next token is an element
                                // child.
                                self.lexer.next_jsx_element_child();
                                continue;
                            }

                            // This is the closing element
                            self.lexer.next_inside_jsx_element()?;
                            let (end_range, end_text, _) = self.parse_jsx_tag()?;
                            if start_text != end_text {
                                let start_tag = tag_or_fragment_help_text(&start_text);
                                let end_tag = tag_or_fragment_help_text(&end_text);
                                let mut msg = logger::Msg {
                                    kind: logger::Error,
                                    data: self.tracker.msg_data(
                                        end_range,
                                        format!("Unexpected closing {end_tag} does not match opening {start_tag}"),
                                    ),
                                    notes: vec![self
                                        .tracker
                                        .msg_data(start_range, format!("The opening {start_tag} is here:"))],
                                    ..Default::default()
                                };
                                if let Some(location) = &mut msg.data.location {
                                    location.suggestion = start_text.into_owned();
                                }
                                self.log.add_msg(msg);
                            }
                            if self.lexer.token != TGreaterThan {
                                return Err(self.lexer.expected(TGreaterThan));
                            }

                            return Ok(Expr {
                                loc,
                                data: E::EJSXElement(self.alloc.new_box(EJSXElement {
                                    tag_or_nil: start_tag_or_nil,
                                    properties,
                                    nullable_children,
                                    close_loc: less_than_loc,
                                    is_tag_single_line: is_single_line,
                                })),
                            });
                        }

                        TEndOfFile => {
                            let start_tag = tag_or_fragment_help_text(&start_text);
                            let mut msg = logger::Msg {
                                kind: logger::Error,
                                data: self.tracker.msg_data(
                                    self.lexer.range(),
                                    format!("Unexpected end of file before a closing {start_tag}"),
                                ),
                                notes: vec![self
                                    .tracker
                                    .msg_data(start_range, format!("The opening {start_tag} is here:"))],
                                ..Default::default()
                            };
                            if let Some(location) = &mut msg.data.location {
                                location.suggestion = format!("</{start_text}>");
                            }
                            self.log.add_msg(msg);
                            return Err(LexerPanic);
                        }
                        _ => return Err(self.lexer.unexpected()),
                    }
                }
            })();

        if let Some((range, suggestion)) = old_arrow {
            self.lexer.could_be_bad_arrow_in_tsx -= 1;
            self.lexer.bad_arrow_in_tsx_range = range;
            self.lexer.bad_arrow_in_tsx_suggestion = suggestion;
        }
        result
    }

    pub(super) fn parse_template_parts(
        &mut self,
        include_raw: bool,
    ) -> LexResult<(arena::Vec<'a, TemplatePart<'a>>, Loc)> {
        // Allow "in" inside template literals
        let old_allow_in = self.allow_in;
        self.allow_in = true;
        let mut parts = self.alloc.new_vec();
        let mut legacy_octal_loc = Loc::default();

        loop {
            self.lexer.next()?;
            let value = self.parse_expr(LLowest)?;
            let tail_loc = self.lexer.loc();
            self.lexer.rescan_close_brace_as_template_token()?;
            if include_raw {
                let (tail_cooked, tail_raw) = self.lexer.cooked_and_raw_template_contents();
                // Note: The AST stores both nil and empty cooked values as an
                // empty slice. The raw bytes retain invalid escapes for the
                // lowering pass (js_parser_lower.go:1826).
                parts.push(
                    self.alloc,
                    TemplatePart {
                        value,
                        tail_loc,
                        tail_cooked: self.alloc.slice(tail_cooked.as_deref().unwrap_or_default()),
                        tail_raw: match tail_raw {
                            Cow::Borrowed(raw) => raw,
                            Cow::Owned(raw) => self.alloc.slice(&raw),
                        },
                    },
                );
            } else {
                parts.push(
                    self.alloc,
                    TemplatePart {
                        value,
                        tail_loc,
                        tail_cooked: self.alloc.slice(self.lexer.string_literal()?),
                        ..Default::default()
                    },
                );
                if self.lexer.legacy_octal_loc.start > tail_loc.start {
                    legacy_octal_loc = self.lexer.legacy_octal_loc;
                }
            }
            if self.lexer.token == TTemplateTail {
                self.lexer.next()?;
                break;
            }
        }

        self.allow_in = old_allow_in;
        Ok((parts, legacy_octal_loc))
    }
}
