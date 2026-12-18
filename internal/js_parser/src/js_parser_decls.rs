//! Declarations, bindings, functions and classes (js_parser.go:5601–7074).
use super::js_parser_expr::*;
use super::ts_parser::*;
use super::*;
use js_ast::*;
use js_lexer::*;
use AwaitOrYield::*;

// js_parser.go:13364. This function exists to tie all of these checks together in one place.
pub(super) fn is_eval_or_arguments(name: &[u8]) -> bool {
    matches!(name, b"eval" | b"arguments")
}

impl<'a> Parser<'a> {
    pub(super) fn parse_and_declare_decls(
        &mut self,
        kind: ast::SymbolKind,
        opts: &ParseStmtOpts<'a>,
    ) -> LexResult<arena::Vec<'a, Decl<'a>>> {
        let mut decls = self.alloc.new_vec();
        let mut has_no_side_effects_comment = opts.has_no_side_effects_comment;
        loop {
            // Forbid "let let" and "const let" but not "var let"
            if matches!(kind, ast::SymbolOther | ast::SymbolConst) && self.lexer.is_contextual_keyword("let") {
                self.log.add_error(
                    Some(&mut self.tracker),
                    self.lexer.range(),
                    "Cannot use \"let\" as an identifier here:",
                );
            }

            let mut value_or_nil = None;
            let mut local = self.parse_binding(ParseBindingOpts { is_using_stmt: opts.is_using_stmt })?;
            self.declare_binding(kind, &mut local, opts);

            // Skip over types
            if self.options.ts.parse {
                // "let foo!"
                let is_definite_assignment_assertion =
                    self.lexer.token == TExclamation && !self.lexer.has_newline_before;
                if is_definite_assignment_assertion {
                    self.lexer.next()?;
                }

                // "let foo: number"
                if is_definite_assignment_assertion || self.lexer.token == TColon {
                    self.lexer.expect(TColon)?;
                    self.skip_type_script_type(LLowest)?;
                }
            }

            if self.lexer.token == TEquals {
                self.lexer.next()?;
                let mut value = self.parse_expr(LComma)?;

                // Rollup (the tool that invented the "@__NO_SIDE_EFFECTS__" comment) only
                // applies this to the first declaration, and only when it's a "const".
                // For more info see: https://github.com/rollup/rollup/pull/5024/files
                if !self.options.ignore_dce_annotations && kind == ast::SymbolConst {
                    let comment = match &mut value.data {
                        E::EArrow(e) => Some(&mut e.has_no_side_effects_comment),
                        E::EFunction(e) => Some(&mut e.r#fn.has_no_side_effects_comment),
                        _ => None,
                    };
                    if let Some(comment) = comment {
                        *comment |= has_no_side_effects_comment;
                        if *comment && !opts.is_type_script_declare {
                            if let B::BIdentifier(b) = &local.data {
                                self.symbols[b.r#ref.inner_index as usize].flags |=
                                    ast::CALL_CAN_BE_UNWRAPPED_IF_UNUSED;
                            }
                        }
                    }

                    // Only apply this to the first declaration
                    has_no_side_effects_comment = false;
                }
                value_or_nil = Some(value);
            }

            decls.push(self.alloc, Decl { binding: local, value_or_nil });
            if self.lexer.token != TComma {
                break;
            }
            self.lexer.next()?;
        }
        Ok(decls)
    }

    // js_parser.go:5675
    pub(super) fn require_initializers(&mut self, kind: js_ast::LocalKind, decls: &[js_ast::Decl<'a>]) {
        for d in decls {
            if d.value_or_nil.is_none() {
                let what = if kind == js_ast::LocalUsing { "declaration" } else { "constant" };
                if let js_ast::B::BIdentifier(id) = &d.binding.data {
                    let r = js_lexer::range_of_identifier(self.source, d.binding.loc);
                    let name = self.symbols[id.r#ref.inner_index as usize].original_name;
                    self.log.add_error(
                        Some(&mut self.tracker),
                        r,
                        format!("The {what} {} must be initialized", go_std::strconv::quote(name)),
                    );
                } else {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        Range { loc: d.binding.loc, len: 0 },
                        format!("This {what} must be initialized"),
                    );
                }
            }
        }
    }

    pub(super) fn forbid_initializers(&mut self, decls: &[Decl<'a>], loop_type: &str, is_var: bool) {
        if decls.len() > 1 {
            self.log.add_error(
                Some(&mut self.tracker),
                Range { loc: decls[0].binding.loc, len: 0 },
                format!("for-{loop_type} loops must have a single declaration"),
            );
        } else if let [Decl { binding, value_or_nil: Some(value) }] = decls {
            if is_var && matches!(binding.data, B::BIdentifier(_)) {
                // This is a weird special case. Initializers are allowed in "var"
                // statements with identifier bindings.
                return;
            }
            self.log.add_error(
                Some(&mut self.tracker),
                Range { loc: value.loc, len: 0 },
                format!("for-{loop_type} loop variables cannot have an initializer"),
            );
        }
    }

    pub(super) fn parse_clause_alias(&mut self, kind: &str) -> LexResult<MaybeSubstring<'a>> {
        let loc = self.lexer.loc();
        // The alias may now be a string (see https://github.com/tc39/ecma262/pull/2154)
        if self.lexer.token == TStringLiteral {
            let r = self.source.range_of_string(loc);
            let alias = match helpers::utf16_to_string_with_validation(self.lexer.string_literal()?) {
                Ok(alias) => alias,
                Err(problem) => {
                    self.log.add_error(Some(&mut self.tracker), r,
                        format!("This {kind} alias is invalid because it contains the unpaired Unicode surrogate U+{problem:X}"));
                    String::new()
                }
            };
            return Ok(MaybeSubstring { string: alias.into(), ..Default::default() });
        }

        // The alias may be a keyword
        if !self.lexer.is_identifier_or_keyword() {
            self.lexer.expect(TIdentifier)?;
        }

        let alias = self.lexer.identifier.clone();
        self.check_for_unrepresentable_identifier(loc, self.name_text(&alias).as_bytes());
        Ok(alias)
    }

    pub(super) fn parse_import_clause(&mut self) -> LexResult<(arena::Vec<'a, ClauseItem<'a>>, bool)> {
        let mut items = self.alloc.new_vec();
        self.lexer.expect(TOpenBrace)?;
        let mut is_single_line = !self.lexer.has_newline_before;

        while self.lexer.token != TCloseBrace {
            let is_identifier = self.lexer.token == TIdentifier;
            let alias_loc = self.lexer.loc();
            let alias = self.parse_clause_alias("import")?;
            let mut name = ast::LocRef { loc: alias_loc, r#ref: self.store_name_in_ref(&alias) };
            let alias = self.name_text(&alias);
            let mut original_name = alias;
            self.lexer.next()?;

            // "import { type xx } from 'mod'"
            // "import { type xx as yy } from 'mod'"
            // "import { type 'xx' as yy } from 'mod'"
            // "import { type as } from 'mod'"
            // "import { type as as } from 'mod'"
            // "import { type as as as } from 'mod'"
            if self.options.ts.parse && alias == "type" && !matches!(self.lexer.token, TComma | TCloseBrace) {
                if self.lexer.is_contextual_keyword("as") {
                    self.lexer.next()?;
                    if self.lexer.is_contextual_keyword("as") {
                        original_name = self.name_text(&self.lexer.identifier);
                        name = ast::LocRef { loc: self.lexer.loc(), r#ref: self.current_name_ref() };
                        self.lexer.next()?;
                        if self.lexer.token == TIdentifier {
                            // "import { type as as as } from 'mod'"
                            // "import { type as as foo } from 'mod'"
                            self.lexer.next()?;
                        } else {
                            // "import { type as as } from 'mod'"
                            items.push(self.alloc, ClauseItem { alias, alias_loc, name, original_name });
                        }
                    } else if self.lexer.token == TIdentifier {
                        // "import { type as xxx } from 'mod'"
                        original_name = self.name_text(&self.lexer.identifier);
                        name = ast::LocRef { loc: self.lexer.loc(), r#ref: self.current_name_ref() };
                        self.lexer.expect(TIdentifier)?;

                        // Reject forbidden names
                        if is_eval_or_arguments(original_name.as_bytes()) {
                            let r = range_of_identifier(self.source, name.loc);
                            self.log.add_error(
                                Some(&mut self.tracker),
                                r,
                                format!(
                                    "Cannot use {} as an identifier here:",
                                    go_std::strconv::quote_str(original_name)
                                ),
                            );
                        }
                        items.push(self.alloc, ClauseItem { alias, alias_loc, name, original_name });
                    }
                } else {
                    let is_identifier = self.lexer.token == TIdentifier;
                    // "import { type xx } from 'mod'"
                    // "import { type xx as yy } from 'mod'"
                    // "import { type if as yy } from 'mod'"
                    // "import { type 'xx' as yy } from 'mod'"
                    self.parse_clause_alias("import")?;
                    self.lexer.next()?;
                    if self.lexer.is_contextual_keyword("as") {
                        self.lexer.next()?;
                        self.lexer.expect(TIdentifier)?;
                    } else if !is_identifier {
                        // An import where the name is a keyword must have an alias
                        return Err(self.lexer.expected_string("\"as\""));
                    }
                }
            } else {
                if self.lexer.is_contextual_keyword("as") {
                    self.lexer.next()?;
                    original_name = self.name_text(&self.lexer.identifier);
                    name = ast::LocRef { loc: self.lexer.loc(), r#ref: self.current_name_ref() };
                    self.lexer.expect(TIdentifier)?;
                } else if !is_identifier {
                    // An import where the name is a keyword must have an alias
                    return Err(self.lexer.expected_string("\"as\""));
                }

                // Reject forbidden names
                if is_eval_or_arguments(original_name.as_bytes()) {
                    let r = range_of_identifier(self.source, name.loc);
                    self.log.add_error(
                        Some(&mut self.tracker),
                        r,
                        format!("Cannot use {} as an identifier here:", go_std::strconv::quote_str(original_name)),
                    );
                }
                items.push(self.alloc, ClauseItem { alias, alias_loc, name, original_name });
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
        self.lexer.expect(TCloseBrace)?;
        Ok((items, is_single_line))
    }

    pub(super) fn parse_export_clause(&mut self) -> LexResult<(arena::Vec<'a, ClauseItem<'a>>, bool)> {
        let mut items = self.alloc.new_vec();
        let mut first_non_identifier_loc = Loc::default();
        self.lexer.expect(TOpenBrace)?;
        let mut is_single_line = !self.lexer.has_newline_before;
        while self.lexer.token != TCloseBrace {
            let alias = self.parse_clause_alias("export")?;
            let mut alias_loc = self.lexer.loc();
            let name = ast::LocRef { loc: alias_loc, r#ref: self.store_name_in_ref(&alias) };
            let mut alias = self.name_text(&alias);
            let original_name = alias;

            // The name can actually be a keyword if we're really an "export from"
            // statement. However, we won't know until later. Allow keywords as
            // identifiers for now and throw an error later if there's no "from".
            //
            //   // This is fine
            //   export { default } from 'path'
            //
            //   // This is a syntax error
            //   export { default }
            //
            if self.lexer.token != TIdentifier && first_non_identifier_loc.start == 0 {
                first_non_identifier_loc = self.lexer.loc();
            }
            self.lexer.next()?;

            if self.options.ts.parse && alias == "type" && !matches!(self.lexer.token, TComma | TCloseBrace) {
                if self.lexer.is_contextual_keyword("as") {
                    self.lexer.next()?;
                    if self.lexer.is_contextual_keyword("as") {
                        let next = self.parse_clause_alias("export")?;
                        alias = self.name_text(&next);
                        alias_loc = self.lexer.loc();
                        self.lexer.next()?;

                        if !matches!(self.lexer.token, TComma | TCloseBrace) {
                            // "export { type as as as }"
                            // "export { type as as foo }"
                            // "export { type as as 'foo' }"
                            self.parse_clause_alias("export")?;
                            self.lexer.next()?;
                        } else {
                            // "export { type as as }"
                            items.push(self.alloc, ClauseItem { alias, alias_loc, name, original_name });
                        }
                    } else if !matches!(self.lexer.token, TComma | TCloseBrace) {
                        // "export { type as xxx }"
                        // "export { type as 'xxx' }"
                        let next = self.parse_clause_alias("export")?;
                        alias = self.name_text(&next);
                        alias_loc = self.lexer.loc();
                        self.lexer.next()?;
                        items.push(self.alloc, ClauseItem { alias, alias_loc, name, original_name });
                    }
                } else {
                    // The name can actually be a keyword if we're really an "export from"
                    // statement. However, we won't know until later. Allow keywords as
                    // identifiers for now and throw an error later if there's no "from".
                    //
                    //   // This is fine
                    //   export { type default } from 'path'
                    //
                    //   // This is a syntax error
                    //   export { type default }
                    //
                    if self.lexer.token != TIdentifier && first_non_identifier_loc.start == 0 {
                        first_non_identifier_loc = self.lexer.loc();
                    }

                    // "export { type xx }"
                    // "export { type xx as yy }"
                    // "export { type xx as if }"
                    // "export { type default } from 'path'"
                    // "export { type default as if } from 'path'"
                    // "export { type xx as 'yy' }"
                    // "export { type 'xx' } from 'mod'"
                    self.parse_clause_alias("export")?;
                    self.lexer.next()?;
                    if self.lexer.is_contextual_keyword("as") {
                        self.lexer.next()?;
                        self.parse_clause_alias("export")?;
                        self.lexer.next()?;
                    }
                }
            } else {
                if self.lexer.is_contextual_keyword("as") {
                    self.lexer.next()?;
                    let next = self.parse_clause_alias("export")?;
                    alias = self.name_text(&next);
                    alias_loc = self.lexer.loc();
                    self.lexer.next()?;
                }
                items.push(self.alloc, ClauseItem { alias, alias_loc, name, original_name });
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
        self.lexer.expect(TCloseBrace)?;

        // Throw an error here if we found a keyword earlier and this isn't an
        // "export from" statement after all
        if first_non_identifier_loc.start != 0 && !self.lexer.is_contextual_keyword("from") {
            let r = range_of_identifier(self.source, first_non_identifier_loc);
            self.log.add_error(
                Some(&mut self.tracker),
                r,
                format!("Expected identifier but found {}", go_std::strconv::quote(self.source.text_for_range(r))),
            );
            return Err(LexerPanic);
        }
        Ok((items, is_single_line))
    }
}

#[derive(Default)]
pub(super) struct ParseBindingOpts {
    pub(super) is_using_stmt: bool,
}

impl<'a> Parser<'a> {
    pub(super) fn parse_binding(&mut self, opts: ParseBindingOpts) -> LexResult<Binding<'a>> {
        // Note: Keep partially built array and object bindings on an explicit
        // stack. The final item in each is waiting for its nested binding.
        let mut parents: Vec<(Binding<'a>, bool)> = Vec::new();
        'binding: loop {
            let loc = self.lexer.loc();
            let mut old_allow_in = self.allow_in;
            let mut binding = match self.lexer.token {
                TIdentifier => {
                    let name = &self.lexer.identifier.string;
                    // Forbid invalid identifiers
                    if (self.fn_or_arrow_data_parse.r#await != AllowIdent && name == "await")
                        || (self.fn_or_arrow_data_parse.r#yield != AllowIdent && name == "yield")
                    {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            self.lexer.range(),
                            format!("Cannot use {} as an identifier here:", go_std::strconv::quote_str(name)),
                        );
                    }
                    let r#ref = self.current_name_ref();
                    self.lexer.next()?;
                    Binding { loc, data: B::BIdentifier(BIdentifier { r#ref }) }
                }
                TOpenBracket | TOpenBrace if !opts.is_using_stmt => {
                    let array = self.lexer.token == TOpenBracket;
                    self.mark_syntax_feature(compat::DESTRUCTURING, self.lexer.range());
                    self.lexer.next()?;
                    let is_single_line = !self.lexer.has_newline_before;
                    // "in" expressions are allowed
                    self.allow_in = true;
                    let data = if array {
                        B::BArray(self.alloc.new_box(BArray { is_single_line, ..Default::default() }))
                    } else {
                        B::BObject(self.alloc.new_box(BObject { is_single_line, ..Default::default() }))
                    };
                    Binding { loc, data }
                }
                _ => return Err(self.lexer.expected(TIdentifier)),
            };

            let mut child = None;
            loop {
                match &mut binding.data {
                    B::BArray(array) => {
                        let array = &mut **array;
                        loop {
                            if let Some(value) = child.take() {
                                let item = array.items.last_mut().unwrap();
                                item.binding = value;
                                if !array.has_spread && self.lexer.token == TEquals {
                                    self.lexer.next()?;
                                    item.default_value_or_nil = Some(self.parse_expr(LComma)?);
                                }

                                // Commas after spread elements are not allowed
                                if array.has_spread && self.lexer.token == TComma {
                                    self.log.add_error(
                                        Some(&mut self.tracker),
                                        self.lexer.range(),
                                        "Unexpected \",\" after rest pattern",
                                    );
                                    return Err(LexerPanic);
                                }
                            } else if self.lexer.token == TCloseBracket {
                                break;
                            } else {
                                let item_loc = self.save_expr_comments_here();
                                array.items.push(
                                    self.alloc,
                                    ArrayBinding {
                                        binding: Binding { loc: item_loc, data: B::BMissing(BMissing) },
                                        loc: item_loc,
                                        default_value_or_nil: None,
                                    },
                                );
                                if self.lexer.token != TComma {
                                    if self.lexer.token == TDotDotDot {
                                        self.lexer.next()?;
                                        array.has_spread = true;

                                        // This was a bug in the ES2015 spec that was fixed in ES2016
                                        if self.lexer.token != TIdentifier {
                                            self.mark_syntax_feature(compat::NESTED_REST_BINDING, self.lexer.range());
                                        }
                                    }
                                    self.save_expr_comments_here();
                                    parents.push((binding, old_allow_in));
                                    continue 'binding;
                                }
                            }

                            if self.lexer.token != TComma {
                                break;
                            }
                            if self.lexer.has_newline_before {
                                array.is_single_line = false;
                            }
                            self.lexer.next()?;
                            if self.lexer.has_newline_before {
                                array.is_single_line = false;
                            }
                        }

                        self.allow_in = old_allow_in;
                        if self.lexer.has_newline_before {
                            array.is_single_line = false;
                        }
                        array.close_bracket_loc = self.save_expr_comments_here();
                        self.lexer.expect(TCloseBracket)?;
                    }
                    B::BObject(object) => {
                        loop {
                            if let Some(value) = child.take() {
                                let property = object.properties.last_mut().unwrap();
                                property.value = value;
                                if self.lexer.token == TEquals {
                                    self.lexer.next()?;
                                    property.default_value_or_nil = Some(self.parse_expr(LComma)?);
                                }
                            } else if self.lexer.token == TCloseBrace {
                                break;
                            } else {
                                self.save_expr_comments_here();
                                let (property, needs_value) = self.parse_property_binding_head()?;
                                let is_spread = property.is_spread;
                                object.properties.push(self.alloc, property);
                                if needs_value {
                                    parents.push((binding, old_allow_in));
                                    continue 'binding;
                                }

                                // Commas after spread elements are not allowed
                                if is_spread && self.lexer.token == TComma {
                                    self.log.add_error(
                                        Some(&mut self.tracker),
                                        self.lexer.range(),
                                        "Unexpected \",\" after rest pattern",
                                    );
                                    return Err(LexerPanic);
                                }
                            }

                            if self.lexer.token != TComma {
                                break;
                            }
                            if self.lexer.has_newline_before {
                                object.is_single_line = false;
                            }
                            self.lexer.next()?;
                            if self.lexer.has_newline_before {
                                object.is_single_line = false;
                            }
                        }

                        self.allow_in = old_allow_in;
                        if self.lexer.has_newline_before {
                            object.is_single_line = false;
                        }
                        object.close_brace_loc = self.save_expr_comments_here();
                        self.lexer.expect(TCloseBrace)?;
                    }
                    _ => {}
                }
                let Some(parent) = parents.pop() else {
                    return Ok(binding);
                };
                child = Some(binding);
                (binding, old_allow_in) = parent;
            }
        }
    }

    pub(super) fn parse_fn(
        &mut self,
        name: Option<ast::LocRef>,
        class_keyword: Range,
        decorator_context: DecoratorContextFlags,
        data: FnOrArrowDataParse,
    ) -> LexResult<(js_ast::Fn<'a>, bool)> {
        let mut function = js_ast::Fn {
            name,
            has_rest_arg: false,
            is_async: data.r#await == AllowExpr,
            is_generator: data.r#yield == AllowExpr,
            arguments_ref: ast::INVALID_REF,
            open_paren_loc: self.lexer.loc(),
            ..Default::default()
        };
        self.lexer.expect(TOpenParen)?;

        // Await and yield are not allowed in function arguments
        // Note: Save only the modified fields so the enclosing arrow argument
        // error accumulator, a shared pointer in Go, stays in place.
        let outer = &mut self.fn_or_arrow_data_parse;
        let old_await = outer.r#await;
        let old_yield = outer.r#yield;
        let old_needs_async_loc = outer.needs_async_loc;
        let old_allow_super_call = outer.allow_super_call;
        let old_allow_super_property = outer.allow_super_property;
        outer.r#await = if data.r#await == AllowExpr { ForbidAll } else { AllowIdent };
        outer.r#yield = if data.r#yield == AllowExpr { ForbidAll } else { AllowIdent };

        // Don't suggest inserting "async" before anything if "await" is found
        outer.needs_async_loc.start = -1;

        // If "super" is allowed in the body, it's allowed in the arguments
        outer.allow_super_call = data.allow_super_call;
        outer.allow_super_property = data.allow_super_property;

        while self.lexer.token != TCloseParen {
            // Skip over "this" type annotations
            if self.options.ts.parse && self.lexer.token == TThis {
                self.lexer.next()?;
                if self.lexer.token == TColon {
                    self.lexer.next()?;
                    self.skip_type_script_type(LLowest)?;
                }
                if self.lexer.token != TComma {
                    break;
                }
                self.lexer.next()?;
                continue;
            }

            let mut decorators = self.alloc.new_vec();
            if let Some(scope) = data.decorator_scope {
                let arg_await = self.fn_or_arrow_data_parse.r#await;
                let arg_needs_async_loc = self.fn_or_arrow_data_parse.needs_async_loc;
                // While TypeScript parameter decorators are expressions, they are not
                // evaluated where they exist in the code. They are moved to after the
                // class declaration and evaluated there instead. Specifically this
                // TypeScript code:
                //
                //   class Foo {
                //     foo(@bar() baz) {}
                //   }
                //
                // becomes this JavaScript code:
                //
                //   class Foo {
                //     foo(baz) {}
                //   }
                //   __decorate([
                //     __param(0, bar())
                //   ], Foo.prototype, "foo", null);
                //
                // One consequence of this is that whether "await" is allowed or not
                // depends on whether the class declaration itself is inside an "async"
                // function or not. The TypeScript compiler allows code that does this:
                //
                //   async function fn(foo) {
                //     class Foo {
                //       foo(@bar(await foo) baz) {}
                //     }
                //     return Foo
                //   }
                //
                // because that becomes the following valid JavaScript:
                //
                //   async function fn(foo) {
                //     class Foo {
                //       foo(baz) {}
                //     }
                //     __decorate([
                //       __param(0, bar(await foo))
                //     ], Foo.prototype, "foo", null);
                //     return Foo;
                //   }
                //
                if old_await == AllowExpr {
                    self.fn_or_arrow_data_parse.r#await = AllowExpr;
                } else {
                    self.fn_or_arrow_data_parse.needs_async_loc = old_needs_async_loc;
                }
                decorators = self.parse_decorators(scope, class_keyword, decorator_context | DECORATOR_IN_FN_ARGS)?;
                self.fn_or_arrow_data_parse.r#await = arg_await;
                self.fn_or_arrow_data_parse.needs_async_loc = arg_needs_async_loc;
            }

            if !function.has_rest_arg && self.lexer.token == TDotDotDot {
                self.mark_syntax_feature(compat::REST_ARGUMENT, self.lexer.range());
                self.lexer.next()?;
                function.has_rest_arg = true;
            }

            let mut is_type_script_ctor_field = false;
            let is_identifier = self.lexer.token == TIdentifier;
            let mut text = self.name_text(&self.lexer.identifier);
            let mut arg = self.parse_binding(ParseBindingOpts::default())?;

            if self.options.ts.parse {
                // Skip over TypeScript accessibility modifiers, which turn this argument
                // into a class field when used inside a class constructor. This is known
                // as a "parameter property" in TypeScript.
                if is_identifier && data.is_constructor {
                    while matches!(self.lexer.token, TIdentifier | TOpenBrace | TOpenBracket) {
                        if !matches!(text, "public" | "private" | "protected" | "readonly" | "override") {
                            break;
                        }
                        is_type_script_ctor_field = true;

                        // TypeScript requires an identifier binding
                        if self.lexer.token != TIdentifier {
                            self.lexer.expect(TIdentifier)?;
                        }
                        text = self.name_text(&self.lexer.identifier);

                        // Re-parse the binding (the current binding is the TypeScript keyword)
                        arg = self.parse_binding(ParseBindingOpts::default())?;
                    }
                }

                // "function foo(a?) {}"
                if self.lexer.token == TQuestion {
                    self.lexer.next()?;
                }

                // "function foo(a: any) {}"
                if self.lexer.token == TColon {
                    self.lexer.next()?;
                    self.skip_type_script_type(LLowest)?;
                }
            }

            self.declare_binding(ast::SymbolHoisted, &mut arg, &ParseStmtOpts::default());

            let mut default_or_nil = None;
            if !function.has_rest_arg && self.lexer.token == TEquals {
                self.mark_syntax_feature(compat::DEFAULT_ARGUMENT, self.lexer.range());
                self.lexer.next()?;
                default_or_nil = Some(self.parse_expr(LComma)?);
            }

            function.args.push(
                self.alloc,
                Arg {
                    decorators,
                    binding: arg,
                    default_or_nil,
                    // We need to track this because it affects code generation
                    is_type_script_ctor_field,
                },
            );

            if self.lexer.token != TComma {
                break;
            }
            if function.has_rest_arg {
                // JavaScript does not allow a comma after a rest argument
                if data.is_type_script_declare {
                    // TypeScript does allow a comma after a rest argument in a "declare" context
                    self.lexer.next()?;
                } else {
                    self.lexer.expect(TCloseParen)?;
                }
                break;
            }
            self.lexer.next()?;
        }

        // Reserve the special name "arguments" in this scope. This ensures that it
        // shadows any variable called "arguments" in any parent scopes. But only do
        // this if it wasn't already declared above because arguments are allowed to
        // be called "arguments", in which case the real "arguments" is inaccessible.
        if !self.scopes[self.current_scope].members.contains_key(b"arguments".as_slice()) {
            function.arguments_ref = self.declare_symbol(ast::SymbolArguments, function.open_paren_loc, b"arguments");
            self.symbols[function.arguments_ref.inner_index as usize].flags |= ast::MUST_NOT_BE_RENAMED;
        }
        self.lexer.expect(TCloseParen)?;
        let outer = &mut self.fn_or_arrow_data_parse;
        outer.r#await = old_await;
        outer.r#yield = old_yield;
        outer.needs_async_loc = old_needs_async_loc;
        outer.allow_super_call = old_allow_super_call;
        outer.allow_super_property = old_allow_super_property;

        // "function foo(): any {}"
        if self.options.ts.parse && self.lexer.token == TColon {
            self.lexer.next()?;
            self.skip_type_script_return_type()?;
        }

        // "function foo(): any;"
        if data.allow_missing_body_for_type_script && self.lexer.token != TOpenBrace {
            self.lexer.expect_or_insert_semicolon()?;
            return Ok((function, false));
        }

        function.body = self.parse_fn_body(data)?;
        Ok((function, true))
    }
}

// js_parser.go:6367
#[derive(PartialEq, Eq)]
pub(super) enum FnKind {
    FnStmt,
    FnExpr,
}

impl<'a> Parser<'a> {
    // js_parser.go:6374
    pub(super) fn validate_function_name(&mut self, function: &js_ast::Fn<'a>, kind: FnKind) {
        // Prevent the function name from being the same as a function-specific keyword
        if let Some(name) = &function.name {
            if function.is_async && self.symbols[name.r#ref.inner_index as usize].original_name == b"await" {
                self.log.add_error(
                    Some(&mut self.tracker),
                    js_lexer::range_of_identifier(self.source, name.loc),
                    "An async function cannot be named \"await\"",
                );
            } else if function.is_generator
                && self.symbols[name.r#ref.inner_index as usize].original_name == b"yield"
                && kind == FnKind::FnExpr
            {
                self.log.add_error(
                    Some(&mut self.tracker),
                    js_lexer::range_of_identifier(self.source, name.loc),
                    "A generator function expression cannot be named \"yield\"",
                );
            }
        }
    }

    pub(super) fn validate_declared_symbol_name(&mut self, loc: Loc, name: &[u8]) {
        if js_lexer::strict_mode_reserved_words_bytes(name) {
            self.mark_strict_mode_feature(StrictModeFeature::ReservedWord, range_of_identifier(self.source, loc), name);
        } else if is_eval_or_arguments(name) {
            self.mark_strict_mode_feature(
                StrictModeFeature::EvalOrArguments,
                range_of_identifier(self.source, loc),
                name,
            );
        }
    }

    pub(super) fn parse_class_stmt(&mut self, loc: Loc, opts: ParseStmtOpts<'a>) -> LexResult<Stmt<'a>> {
        let mut name = None;
        let class_keyword = self.lexer.range();
        if self.lexer.token == TClass {
            self.mark_syntax_feature(compat::CLASS, class_keyword);
            self.lexer.next()?;
        } else {
            return Err(self.lexer.expected(TClass));
        }

        if !opts.is_name_optional
            || (self.lexer.token == TIdentifier
                && (!self.options.ts.parse || self.lexer.identifier.string != "implements"))
        {
            let name_loc = self.lexer.loc();
            let name_text = self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
            self.lexer.expect(TIdentifier)?;
            if self.fn_or_arrow_data_parse.r#await != AllowIdent && name_text == b"await" {
                self.log.add_error(
                    Some(&mut self.tracker),
                    range_of_identifier(self.source, name_loc),
                    "Cannot use \"await\" as an identifier here:",
                );
            }
            let mut r#ref = ast::INVALID_REF;
            if !opts.is_type_script_declare {
                r#ref = self.declare_symbol(ast::SymbolClass, name_loc, name_text);
            }
            name = Some(ast::LocRef { loc: name_loc, r#ref });
        }

        // Even anonymous classes can have TypeScript type parameters
        if self.options.ts.parse {
            self.skip_type_script_type_parameters(ALLOW_IN_OUT_VARIANCE_ANNOTATIONS | ALLOW_CONST_MODIFIER)?;
        }

        let class_opts = ParseClassOpts {
            is_type_script_declare: opts.is_type_script_declare,
            decorators: opts.deferred_decorators.unwrap_or_default(),
            ..Default::default()
        };
        let scope_index = self.push_scope_for_parse_pass(ScopeClassName, loc);
        let class = self.parse_class(class_keyword, name, class_opts)?;
        if opts.is_type_script_declare {
            self.pop_and_discard_scope(scope_index);

            if opts.is_namespace_scope && opts.is_export {
                self.has_non_local_export_declare_inside_namespace = true;
            }

            // Remember that this was a "declare class" so we can allow decorators on it
            return Ok(Stmt { loc, data: S::STypeScript(STypeScript { was_declare_class: true }) });
        }

        self.pop_scope();
        Ok(Stmt { loc, data: S::SClass(self.alloc.new_box(SClass { class, is_export: opts.is_export })) })
    }

    pub(super) fn parse_class_expr(&mut self, decorators: arena::Vec<'a, Decorator<'a>>) -> LexResult<Expr<'a>> {
        let class_keyword = self.lexer.range();
        self.mark_syntax_feature(compat::CLASS, class_keyword);
        self.lexer.expect(TClass)?;
        let mut name = None;

        let opts = ParseClassOpts { decorators, decorator_context: DECORATOR_IN_CLASS_EXPR, ..Default::default() };
        self.push_scope_for_parse_pass(ScopeClassName, class_keyword.loc);

        // Parse an optional class name
        if self.lexer.token == TIdentifier {
            let name_text = self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
            if !self.options.ts.parse || name_text != b"implements" {
                if self.fn_or_arrow_data_parse.r#await != AllowIdent && name_text == b"await" {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        self.lexer.range(),
                        "Cannot use \"await\" as an identifier here:",
                    );
                }
                name = Some(ast::LocRef { loc: self.lexer.loc(), r#ref: self.new_symbol(ast::SymbolOther, name_text) });
                self.lexer.next()?;
            }
        }

        // Even anonymous classes can have TypeScript type parameters
        if self.options.ts.parse {
            self.skip_type_script_type_parameters(ALLOW_IN_OUT_VARIANCE_ANNOTATIONS | ALLOW_CONST_MODIFIER)?;
        }
        let class = self.parse_class(class_keyword, name, opts)?;

        self.pop_scope();
        Ok(Expr { loc: class_keyword.loc, data: E::EClass(self.alloc.new_box(EClass { class })) })
    }
}

#[derive(Default)]
struct ParseClassOpts<'a> {
    decorators: arena::Vec<'a, Decorator<'a>>,
    decorator_context: DecoratorContextFlags,
    is_type_script_declare: bool,
}

impl<'a> Parser<'a> {
    // By the time we call this, the identifier and type parameters have already
    // been parsed. We need to start parsing from the "extends" clause.
    fn parse_class(
        &mut self,
        class_keyword: Range,
        name: Option<ast::LocRef>,
        class_opts: ParseClassOpts<'a>,
    ) -> LexResult<Class<'a>> {
        let mut extends_or_nil = None;
        if self.lexer.token == TExtends {
            self.lexer.next()?;
            extends_or_nil = Some(self.parse_expr(LNew)?);

            // TypeScript's type argument parser inside expressions backtracks if the
            // first token after the end of the type parameter list is "{", so the
            // parsed expression above will have backtracked if there are any type
            // arguments. This means we have to re-parse for any type arguments here.
            // This seems kind of wasteful to me but it's what the official compiler
            // does and it probably doesn't have that high of a performance overhead
            // because "extends" clauses aren't that frequent, so it should be ok.
            if self.options.ts.parse {
                self.skip_type_script_type_arguments(SkipTypeScriptTypeArgumentsOpts::default())?;
            }
        }

        if self.options.ts.parse && self.lexer.is_contextual_keyword("implements") {
            self.lexer.next()?;
            loop {
                self.skip_type_script_type(LLowest)?;
                if self.lexer.token != TComma {
                    break;
                }
                self.lexer.next()?;
            }
        }

        let body_loc = self.lexer.loc();
        self.lexer.expect(TOpenBrace)?;
        let mut properties = self.alloc.new_vec();
        let mut has_property_decorator = false;

        // Allow "in" and private fields inside class bodies
        let old_allow_in = self.allow_in;
        self.allow_in = true;

        // A scope is needed for private identifiers
        let scope_index = self.push_scope_for_parse_pass(ScopeClassBody, body_loc);
        let decorator_scope = self.current_scope;
        let mut has_constructor = false;
        while self.lexer.token != TCloseBrace {
            if self.lexer.token == TSemicolon {
                self.lexer.next()?;
                continue;
            }

            // Parse decorators for this property
            let first_decorator_loc = self.lexer.loc();
            let scope_index = self.scopes_in_order.len();
            let decorators = self.parse_decorators(self.current_scope, class_keyword, class_opts.decorator_context)?;
            let has_decorators = !decorators.is_empty();
            if has_decorators {
                has_property_decorator = true;
            }

            // Note: Move the decorators into the property instead of copying a Go slice.
            let opts = PropertyOpts {
                is_class: true,
                decorator_scope: Some(decorator_scope),
                decorator_context: class_opts.decorator_context,
                class_has_extends: extends_or_nil.is_some(),
                class_keyword,
                decorators,
                ..Default::default()
            };
            // This property may turn out to be a type in TypeScript, which should be ignored
            let start = self.save_expr_comments_here();
            if let Some(property) = self.parse_property(start, PropertyField, opts, None)? {
                // Forbid decorators on class constructors
                if matches!(&property.key.data, E::EString(key) if helpers::utf16_equals_string(key.value, "constructor"))
                {
                    if has_decorators {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            Range { loc: first_decorator_loc, len: 0 },
                            "Decorators are not allowed on class constructors",
                        );
                    }
                    if property.kind.is_method_definition()
                        && !property.flags.has(PROPERTY_IS_STATIC)
                        && !property.flags.has(PROPERTY_IS_COMPUTED)
                    {
                        if has_constructor {
                            self.log.add_error(
                                Some(&mut self.tracker),
                                range_of_identifier(self.source, property.key.loc),
                                "Classes cannot contain more than one constructor",
                            );
                        }
                        has_constructor = true;
                    }
                }
                properties.push(self.alloc, property);
            } else if !class_opts.is_type_script_declare && has_decorators {
                self.log.add_error(
                    Some(&mut self.tracker),
                    Range { loc: first_decorator_loc, len: 1 },
                    "Decorators are not valid here",
                );
                self.discard_scopes_up_to(scope_index);
            }
        }

        // Discard the private identifier scope inside a TypeScript "declare class"
        if class_opts.is_type_script_declare {
            self.pop_and_discard_scope(scope_index);
        } else {
            self.pop_scope();
        }

        self.allow_in = old_allow_in;
        let close_brace_loc = self.save_expr_comments_here();
        self.lexer.expect(TCloseBrace)?;

        // TypeScript has legacy behavior that uses assignment semantics instead of
        // define semantics for class fields when "useDefineForClassFields" is enabled
        // (in which case TypeScript behaves differently than JavaScript, which is
        // arguably "wrong").
        //
        // This legacy behavior exists because TypeScript added class fields to
        // TypeScript before they were added to JavaScript. They decided to go with
        // assignment semantics for whatever reason. Later on TC39 decided to go with
        // define semantics for class fields instead. This behaves differently if the
        // base class has a setter with the same name.
        //
        // The value of "useDefineForClassFields" defaults to false when it's not
        // specified and the target is earlier than "ES2022" since the class field
        // language feature was added in ES2022. However, TypeScript's "target"
        // setting currently defaults to "ES3" which unfortunately means that the
        // "useDefineForClassFields" setting defaults to false (i.e. to "wrong").
        //
        // We default "useDefineForClassFields" to true (i.e. to "correct") instead.
        // This is partially because our target defaults to "esnext", and partially
        // because this is a legacy behavior that no one should be using anymore.
        // Users that want the wrong behavior can either set "useDefineForClassFields"
        // to false in "tsconfig.json" explicitly, or set TypeScript's "target" to
        // "ES2021" or earlier in their in "tsconfig.json" file.
        let use_define_for_class_fields = !self.options.ts.parse
            || self.options.ts.config.use_define_for_class_fields == config::True
            || (self.options.ts.config.use_define_for_class_fields == config::Unspecified
                && self.options.ts.config.target != config::TSTargetBelowES2022);

        // Always lower standard decorators if they are present and TypeScript's
        // "useDefineForClassFields" setting is false even if the configured target
        // environment supports decorators. This setting changes the behavior of
        // class fields, and so we must lower decorators so they behave correctly.
        let should_lower_standard_decorators = (!class_opts.decorators.is_empty() || has_property_decorator)
            && ((!self.options.ts.parse && self.options.unsupported_js_features.has(compat::DECORATORS))
                || (self.options.ts.parse
                    && self.options.ts.config.experimental_decorators != config::True
                    && (self.options.unsupported_js_features.has(compat::DECORATORS) || !use_define_for_class_fields)));
        Ok(Class {
            class_keyword,
            decorators: class_opts.decorators,
            name,
            extends_or_nil,
            body_loc,
            properties,
            close_brace_loc,
            should_lower_standard_decorators,
            use_define_for_class_fields,
        })
    }

    pub(super) fn parse_label_name(&mut self) -> LexResult<Option<ast::LocRef>> {
        if self.lexer.token != TIdentifier || self.lexer.has_newline_before {
            return Ok(None);
        }
        let name = ast::LocRef { loc: self.lexer.loc(), r#ref: self.current_name_ref() };
        self.lexer.next()?;
        Ok(Some(name))
    }
}

type ParsedPath = (Range, Vec<u8>, Option<Arc<ast::ImportAssertOrWith>>, ast::ImportRecordFlags);

impl<'a> Parser<'a> {
    pub(super) fn parse_path(&mut self) -> LexResult<ParsedPath> {
        let mut flags = ast::ImportRecordFlags::default();
        let path_range = self.lexer.range();
        let path_text = helpers::utf16_to_string(self.lexer.string_literal()?);
        if self.lexer.token == TNoSubstitutionTemplateLiteral {
            self.lexer.next()?;
        } else {
            self.lexer.expect(TStringLiteral)?;
        }

        // See https://github.com/tc39/proposal-import-attributes for more info
        let mut assert_or_with = None;
        if self.lexer.token == TWith || (!self.lexer.has_newline_before && self.lexer.is_contextual_keyword("assert")) {
            // "import './foo.json' assert { type: 'json' }"
            // "import './foo.json' with { type: 'json' }"
            let mut entries = Vec::new();
            let mut duplicates = HashMap::default();
            let keyword = if self.lexer.token != TWith { ast::AssertKeyword } else { ast::WithKeyword };
            let keyword_loc = self.save_expr_comments_here();
            self.lexer.next()?;
            let inner_open_brace_loc = self.save_expr_comments_here();
            self.lexer.expect(TOpenBrace)?;

            while self.lexer.token != TCloseBrace {
                // Parse the key
                let key_loc = self.save_expr_comments_here();
                let mut prefer_quoted_key = false;
                let key;
                let key_text;
                if self.lexer.is_identifier_or_keyword() {
                    let bytes = self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
                    key_text = std::borrow::Cow::Borrowed(bytes);
                    key = helpers::string_to_utf16(bytes);
                } else if self.lexer.token == TStringLiteral {
                    key = self.lexer.string_literal()?.to_vec();
                    key_text = std::borrow::Cow::Owned(helpers::utf16_to_string(&key));
                    prefer_quoted_key = !self.options.minify_syntax;
                } else {
                    return Err(self.lexer.expected(TIdentifier));
                }
                if let Some(&prev_range) = duplicates.get(&key_text) {
                    let what = if keyword == ast::AssertKeyword { "assertion" } else { "attribute" };
                    let quoted = go_std::strconv::quote(&key_text);
                    let note = self.tracker.msg_data(prev_range, format!("The first {quoted} was here:"));
                    self.log.add_error_with_notes(
                        Some(&mut self.tracker),
                        self.lexer.range(),
                        format!("Duplicate import {what} {quoted}"),
                        vec![note],
                    );
                }
                duplicates.insert(key_text, self.lexer.range());
                self.lexer.next()?;
                self.lexer.expect(TColon)?;

                // Parse the value
                let value_loc = self.save_expr_comments_here();
                let value = self.lexer.string_literal()?.to_vec();
                self.lexer.expect(TStringLiteral)?;

                // Using "assert: { type: 'json' }" triggers special behavior
                if keyword == ast::AssertKeyword
                    && helpers::utf16_equals_string(&key, "type")
                    && helpers::utf16_equals_string(&value, "json")
                {
                    flags |= ast::ASSERT_TYPE_JSON;
                }
                entries.push(ast::AssertOrWithEntry { key, key_loc, value, value_loc, prefer_quoted_key });
                if self.lexer.token != TComma {
                    break;
                }
                self.lexer.next()?;
            }

            let inner_close_brace_loc = self.save_expr_comments_here();
            self.lexer.expect(TCloseBrace)?;
            if keyword == ast::AssertKeyword {
                self.maybe_warn_about_assert_keyword(keyword_loc);
            }
            assert_or_with = Some(Arc::new(ast::ImportAssertOrWith {
                entries,
                keyword,
                keyword_loc,
                inner_open_brace_loc,
                inner_close_brace_loc,
                ..Default::default()
            }));
        }

        Ok((path_range, path_text, assert_or_with, flags))
    }

    // Let people know if they probably should be using "with" instead of "assert"
    pub(super) fn maybe_warn_about_assert_keyword(&mut self, loc: Loc) {
        if cfg!(feature = "wasm-slim") {
            return;
        }
        if self.options.unsupported_js_features.has(compat::IMPORT_ASSERTIONS)
            && !self.options.unsupported_js_features.has(compat::IMPORT_ATTRIBUTES)
        {
            let where_ = config::pretty_print_target_environment(
                &self.options.original_target_env,
                self.options.unsupported_js_feature_overrides_mask,
            );
            let mut msg = logger::Msg {
                kind: logger::Warning,
                data: self.tracker.msg_data(
                    range_of_identifier(self.source, loc),
                    format!("The \"assert\" keyword is not supported in {where_}"),
                ),
                notes: vec![logger::MsgData {
                    text: "Did you mean to use \"with\" instead of \"assert\"?".into(),
                    ..Default::default()
                }],
                ..Default::default()
            };
            if let Some(location) = &mut msg.data.location {
                location.suggestion = "with".into();
            }
            self.log.add_msg_id(logger::MSG_ID_JS_ASSERT_TO_WITH, msg);
        }
    }

    // This assumes the "function" token has already been parsed
    pub(super) fn parse_fn_stmt(
        &mut self,
        loc: Loc,
        opts: &ParseStmtOpts<'a>,
        is_async: bool,
        async_range: Range,
    ) -> LexResult<Stmt<'a>> {
        let is_generator = self.lexer.token == TAsterisk;
        let has_error = is_async && self.mark_async_fn(async_range, is_generator);
        if is_generator {
            if !has_error {
                self.mark_syntax_feature(compat::GENERATOR, self.lexer.range());
            }
            self.lexer.next()?;
        }

        match opts.lexical_decl {
            LexicalDecl::Forbid => self.forbid_lexical_decl(loc),
            // Allow certain function statements in certain single-statement contexts
            LexicalDecl::AllowFnInsideIf | LexicalDecl::AllowFnInsideLabel
                if opts.is_type_script_declare || is_generator || is_async =>
            {
                self.forbid_lexical_decl(loc);
            }
            _ => {}
        }

        let mut name = None;
        let mut name_text: &[u8] = b"";
        // The name is optional for "export default function() {}" pseudo-statements
        if !opts.is_name_optional || self.lexer.token == TIdentifier {
            let name_loc = self.lexer.loc();
            name_text = self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
            if !is_async && self.fn_or_arrow_data_parse.r#await != AllowIdent && name_text == b"await" {
                self.log.add_error(
                    Some(&mut self.tracker),
                    range_of_identifier(self.source, name_loc),
                    "Cannot use \"await\" as an identifier here:",
                );
            }
            self.lexer.expect(TIdentifier)?;
            name = Some(ast::LocRef { loc: name_loc, r#ref: ast::INVALID_REF });
        }

        // Even anonymous functions can have TypeScript type parameters
        if self.options.ts.parse {
            self.skip_type_script_type_parameters(ALLOW_CONST_MODIFIER)?;
        }

        // Introduce a fake block scope for function declarations inside if statements
        let has_if_scope = opts.lexical_decl == LexicalDecl::AllowFnInsideIf;
        let if_stmt_scope_index = has_if_scope.then(|| self.push_scope_for_parse_pass(ScopeBlock, loc));
        let scope_index = self.push_scope_for_parse_pass(ScopeFunctionArgs, self.lexer.loc());

        let (mut function, had_body) = self.parse_fn(
            name,
            Range::default(),
            DecoratorContextFlags::default(),
            FnOrArrowDataParse {
                needs_async_loc: loc,
                async_range,
                r#await: if is_async { AllowExpr } else { AllowIdent },
                r#yield: if is_generator { AllowExpr } else { AllowIdent },
                is_type_script_declare: opts.is_type_script_declare,

                // Only allow omitting the body if we're parsing TypeScript
                allow_missing_body_for_type_script: self.options.ts.parse,
                ..Default::default()
            },
        )?;

        // Don't output anything if it's just a forward declaration of a function
        if opts.is_type_script_declare || !had_body {
            self.pop_and_discard_scope(scope_index);

            // Balance the fake block scope introduced above
            if let Some(index) = if_stmt_scope_index {
                self.pop_and_discard_scope(index);
            }

            if opts.is_type_script_declare && opts.is_namespace_scope && opts.is_export {
                self.has_non_local_export_declare_inside_namespace = true;
            }
            return Ok(Stmt { loc, data: S::STypeScript(STypeScript::default()) });
        }
        self.pop_scope();

        // Only declare the function after we know if it had a body or not. Otherwise
        // TypeScript code such as this will double-declare the symbol:
        //
        //     function foo(): void;
        //     function foo(): void {}
        //
        // Note: Update the owned name in the function (Go shares a LocRef pointer).
        if let Some(name) = &mut function.name {
            let kind =
                if is_generator || is_async { ast::SymbolGeneratorOrAsyncFunction } else { ast::SymbolHoistedFunction };
            name.r#ref = self.declare_symbol(kind, name.loc, name_text);
        }

        // Balance the fake block scope introduced above
        if has_if_scope {
            self.pop_scope();
        }

        function.has_if_scope = has_if_scope;
        self.validate_function_name(&function, FnKind::FnStmt);
        if opts.has_no_side_effects_comment && !self.options.ignore_dce_annotations {
            function.has_no_side_effects_comment = true;
            if let Some(name) = &function.name {
                if !opts.is_type_script_declare {
                    self.symbols[name.r#ref.inner_index as usize].flags |= ast::CALL_CAN_BE_UNWRAPPED_IF_UNUSED;
                }
            }
        }
        Ok(Stmt {
            loc,
            data: S::SFunction(self.alloc.new_box(SFunction { r#fn: function, is_export: opts.is_export })),
        })
    }
}

// Note: deferredDecorators is the optional decorator list in ParseStmtOpts.
go_std::go_flags! {
    pub(super) struct DecoratorContextFlags(u8);
    const DECORATOR_BEFORE_CLASS_EXPR = 1 << 0;
    const DECORATOR_IN_CLASS_EXPR = 1 << 1;
    const DECORATOR_IN_FN_ARGS = 1 << 2;
}

impl<'a> Parser<'a> {
    pub(super) fn parse_decorators(
        &mut self,
        decorator_scope: ScopeId,
        class_keyword: Range,
        context: DecoratorContextFlags,
    ) -> LexResult<arena::Vec<'a, Decorator<'a>>> {
        let mut decorators = self.alloc.new_vec();
        if self.lexer.token == TAt {
            if self.options.ts.parse {
                if self.options.ts.config.experimental_decorators == config::True {
                    if context.has(DECORATOR_IN_CLASS_EXPR) {
                        self.lexer.add_range_error_with_notes(
                            self.lexer.range(),
                            "TypeScript experimental decorators can only be used with class declarations",
                            vec![self
                                .tracker
                                .msg_data(class_keyword, "This is a class expression, not a class declaration:")],
                        );
                    } else if context.has(DECORATOR_BEFORE_CLASS_EXPR) {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            self.lexer.range(),
                            "TypeScript experimental decorators cannot be used in expression position",
                        );
                    }
                } else if context.has(DECORATOR_IN_FN_ARGS) {
                    self.log.add_error_with_notes(Some(&mut self.tracker), self.lexer.range(), "Parameter decorators only work when experimental decorators are enabled", vec![logger::MsgData {
                        text: "You can enable experimental decorators by adding \"experimentalDecorators\": true to your \"tsconfig.json\" file.".into(),
                        ..Default::default()
                    }]);
                }
            } else if context.has(DECORATOR_IN_FN_ARGS) {
                self.log.add_error(
                    Some(&mut self.tracker),
                    self.lexer.range(),
                    "Parameter decorators are not allowed in JavaScript",
                );
            }
        }

        // TypeScript decorators cause us to temporarily revert to the scope that
        // encloses the class declaration, since that's where the generated code
        // for TypeScript decorators will be inserted.
        let old_scope = self.current_scope;
        self.current_scope = decorator_scope;

        while self.lexer.token == TAt {
            let at_loc = self.lexer.loc();
            self.lexer.next()?;
            let value = if self.options.ts.parse && self.options.ts.config.experimental_decorators == config::True {
                // TypeScript's experimental decorator syntax is more permissive than
                // JavaScript. Parse a new/call expression with "exprFlagDecorator" so
                // we ignore EIndex expressions, since they may be part of a computed
                // property:
                //
                //   class Foo {
                //     @foo ['computed']() {}
                //   }
                //
                // This matches the behavior of the TypeScript compiler.
                self.parse_experimental_decorator_nesting += 1;
                let value = self.parse_expr_with_flags(LNew, EXPR_FLAG_DECORATOR)?;
                self.parse_experimental_decorator_nesting -= 1;
                value
            } else {
                // JavaScript's decorator syntax is more restrictive. Parse it using a
                // special parser that doesn't allow normal expressions (e.g. "?.").
                self.parse_decorator()?
            };
            decorators
                .push(self.alloc, Decorator { value, at_loc, omit_newline_after: !self.lexer.has_newline_before });
        }

        // Avoid "popScope" because this decorator scope is not hierarchical
        self.current_scope = old_scope;
        Ok(decorators)
    }

    fn parse_decorator(&mut self) -> LexResult<Expr<'a>> {
        if self.lexer.token == TOpenParen {
            self.lexer.next()?;
            let value = self.parse_expr(LLowest)?;
            self.lexer.expect(TCloseParen)?;
            return Ok(value);
        }

        let name = self.lexer.identifier.clone();
        let raw = self.lexer.raw();
        let name_range = self.lexer.range();
        self.lexer.expect(TIdentifier)?;

        // Forbid invalid identifiers
        if (self.fn_or_arrow_data_parse.r#await != AllowIdent && name.string == "await")
            || (self.fn_or_arrow_data_parse.r#yield != AllowIdent && name.string == "yield")
        {
            self.log.add_error(
                Some(&mut self.tracker),
                name_range,
                format!("Cannot use {} as an identifier here:", go_std::strconv::quote_str(&name.string)),
            );
        }

        let mut member_expr = Expr {
            loc: name_range.loc,
            data: E::EIdentifier(
                self.alloc
                    .new_box(EIdentifier { r#ref: self.store_identifier_in_ref(&name, raw), ..Default::default() }),
            ),
        };

        // Custom error reporting for error recovery
        let mut syntax_error = logger::MsgData::default();
        let mut wrap_range = name_range;
        loop {
            match self.lexer.token {
                TExclamation => {
                    // Skip over TypeScript non-null assertions
                    if self.lexer.has_newline_before {
                        break;
                    }
                    if !self.options.ts.parse {
                        return Err(self.lexer.unexpected());
                    }
                    wrap_range.len = self.lexer.range().end() - wrap_range.loc.start;
                    self.lexer.next()?;
                }

                TDot | TQuestionDot => {
                    // The grammar for "DecoratorMemberExpression" currently forbids "?."
                    if self.lexer.token == TQuestionDot && syntax_error.location.is_none() {
                        syntax_error = self
                            .tracker
                            .msg_data(self.lexer.range(), "JavaScript decorator syntax does not allow \"?.\" here");
                    }
                    self.lexer.next()?;
                    wrap_range.len = self.lexer.range().end() - wrap_range.loc.start;

                    if self.lexer.token == TPrivateIdentifier {
                        let r#ref = self.current_name_ref();
                        member_expr = Expr {
                            loc: member_expr.loc,
                            data: E::EIndex(self.alloc.new_box(EIndex {
                                target: member_expr,
                                index: Expr {
                                    loc: self.lexer.loc(),
                                    data: E::EPrivateIdentifier(self.alloc.new_box(EPrivateIdentifier { r#ref })),
                                },
                                ..Default::default()
                            })),
                        };
                        self.report_private_name_usage(self.load_name_from_ref(r#ref));
                        self.lexer.next()?;
                    } else {
                        member_expr = Expr {
                            loc: member_expr.loc,
                            data: E::EDot(self.alloc.new_box(EDot {
                                target: member_expr,
                                name: self.name_text(&self.lexer.identifier),
                                name_loc: self.lexer.loc(),
                                ..Default::default()
                            })),
                        };
                        self.lexer.expect(TIdentifier)?;
                    }
                }
                TOpenParen => {
                    let (args, close_paren_loc, is_multi_line) = self.parse_call_args()?;
                    member_expr = Expr {
                        loc: member_expr.loc,
                        data: E::ECall(self.alloc.new_box(ECall {
                            target: member_expr,
                            args,
                            close_paren_loc,
                            is_multi_line,
                            kind: TargetWasOriginallyPropertyAccess,
                            ..Default::default()
                        })),
                    };
                    wrap_range.len = close_paren_loc.start + 1 - wrap_range.loc.start;

                    // The grammar for "DecoratorCallExpression" currently forbids anything after it
                    if self.lexer.token == TDot {
                        if syntax_error.location.is_none() {
                            syntax_error = self.tracker.msg_data(
                                self.lexer.range(),
                                "JavaScript decorator syntax does not allow \".\" after a call expression",
                            );
                        }
                        continue;
                    }
                    break;
                }
                _ => {
                    // "@x<y>"
                    // "@x.y<z>"
                    if !self.skip_type_script_type_arguments(SkipTypeScriptTypeArgumentsOpts::default())? {
                        break;
                    }
                }
            }
        }

        // Suggest that non-decorator expressions be wrapped in parentheses
        if syntax_error.location.is_some() {
            let mut notes = Vec::new();
            let text = self.source.text_for_range(wrap_range);
            if !text.contains(&b'\n') {
                let mut note = self
                    .tracker
                    .msg_data(wrap_range, "Wrap this decorator in parentheses to allow arbitrary expressions:");
                if let Some(location) = &mut note.location {
                    location.suggestion = text_for_parentheses_suggestion(text);
                }
                notes.push(note);
            }
            self.log.add_msg(logger::Msg { kind: logger::Error, data: syntax_error, notes, ..Default::default() });
        }
        Ok(member_expr)
    }
}

// js_parser.go:7067
pub(super) fn text_for_parentheses_suggestion(text: &[u8]) -> String {
    let count = go_std::utf8::rune_count(text).saturating_sub(2).max(1);
    format!("({})", " ".repeat(count))
}
