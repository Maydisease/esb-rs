//! Switch, try and for arms of parseStmt (js_parser.go:7594–7934).
use super::*;
use js_ast::*;
use js_lexer::*;

// Note: Go keeps these locals across recursive parseStmt calls. Keep one
// per open switch while the statement driver parses the case bodies.
pub(super) struct SwitchState {
    found_default: bool,
    switch_scope_start: usize,
    case_scope_map: HashSet<ScopeId>,
}

impl<'a> Parser<'a> {
    pub(super) fn parse_switch_header(&mut self) -> LexResult<(SSwitch<'a>, SwitchState)> {
        self.lexer.next()?;
        self.lexer.expect(TOpenParen)?;
        let test = self.parse_expr(LLowest)?;
        self.lexer.expect(TCloseParen)?;
        let body_loc = self.lexer.loc();
        self.push_scope_for_parse_pass(ScopeBlock, body_loc);
        if let Err(err) = self.lexer.expect(TOpenBrace) {
            self.pop_scope();
            return Err(err);
        }
        Ok((
            SSwitch { test, body_loc, ..Default::default() },
            SwitchState {
                found_default: false,
                switch_scope_start: self.scopes_in_order.len(),
                case_scope_map: HashSet::default(),
            },
        ))
    }

    // Stop at each statement in a case body and resume after it.
    pub(super) fn parse_switch_cases(&mut self, switch: &mut SSwitch<'a>, state: &mut SwitchState) -> LexResult<bool> {
        while self.lexer.token != TCloseBrace {
            if !switch.cases.is_empty() && !matches!(self.lexer.token, TCase | TDefault) {
                return Ok(true);
            }
            let loc = self.save_expr_comments_here();
            let case_scope_start = self.scopes_in_order.len();
            let value_or_nil = if self.lexer.token == TDefault {
                if state.found_default {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        self.lexer.range(),
                        "Multiple default clauses are not allowed",
                    );
                    return Err(LexerPanic);
                }
                state.found_default = true;
                self.lexer.next()?;
                self.lexer.expect(TColon)?;
                None
            } else {
                self.lexer.expect(TCase)?;
                let value = self.parse_expr(LLowest)?;
                self.lexer.expect(TColon)?;
                Some(value)
            };

            // Keep track of any scopes created by case values. This can happen if
            // code uses anonymous functions inside a case value. For example:
            //
            //   switch (x) {
            //     case y.map(z => -z).join(':'):
            //       return y
            //   }
            //
            for it in &self.scopes_in_order[case_scope_start..] {
                state.case_scope_map.insert(it.scope);
            }

            switch.cases.push(self.alloc, Case { value_or_nil, body: self.alloc.new_vec(), loc });
        }
        reorder_case_scopes(&mut self.scopes_in_order[state.switch_scope_start..], &state.case_scope_map);
        switch.close_brace_loc = self.lexer.loc();
        self.lexer.expect(TCloseBrace)?;
        Ok(false)
    }

    pub(super) fn parse_try_header(&mut self, loc: Loc) -> LexResult<STry<'a>> {
        self.lexer.next()?;
        let block_loc = self.lexer.loc();
        self.lexer.expect(TOpenBrace)?;
        self.push_scope_for_parse_pass(ScopeBlock, loc);
        Ok(STry { block_loc, ..Default::default() })
    }

    // Note: The last clause started is the one being parsed. Empty clauses
    // can be finished immediately, without requesting a nested statement.
    pub(super) fn parse_try_clauses(&mut self, s: &mut STry<'a>, return_start: &mut i32) -> LexResult<bool> {
        loop {
            let block = try_block(s);
            self.preserve_legal_comments(&mut block.stmts);
            if self.lexer.token != TCloseBrace {
                return Ok(true);
            }
            block.close_brace_loc = self.lexer.loc();
            *return_start = -1;
            if s.finally.is_some() {
                self.lexer.next()?;
                self.pop_scope();
                return Ok(false);
            }
            self.pop_scope();
            self.lexer.next()?;
            if s.catch.is_some() {
                self.pop_scope();
            } else if self.lexer.token == TCatch {
                let catch_loc = self.lexer.loc();
                self.push_scope_for_parse_pass(ScopeCatchBinding, catch_loc);
                self.lexer.next()?;
                let mut binding_or_nil = None;

                // The catch binding is optional, and can be omitted
                if self.lexer.token == TOpenBrace {
                    if self.options.unsupported_js_features.has(compat::OPTIONAL_CATCH_BINDING) {
                        // Generate a new symbol for the catch binding for older browsers
                        let r#ref = self.new_symbol(ast::SymbolOther, b"e");
                        self.scopes[self.current_scope].generated.push(r#ref);
                        binding_or_nil =
                            Some(Binding { loc: self.lexer.loc(), data: B::BIdentifier(BIdentifier { r#ref }) });
                    }
                } else {
                    self.lexer.expect(TOpenParen)?;
                    let mut binding = self.parse_binding(ParseBindingOpts::default())?;

                    // Skip over types
                    if self.options.ts.parse && self.lexer.token == TColon {
                        self.lexer.expect(TColon)?;
                        self.skip_type_script_type(LLowest)?;
                    }
                    self.lexer.expect(TCloseParen)?;
                    // Bare identifiers are a special case
                    let kind = if matches!(binding.data, B::BIdentifier(_)) {
                        ast::SymbolCatchIdentifier
                    } else {
                        ast::SymbolOther
                    };
                    self.declare_binding(kind, &mut binding, &ParseStmtOpts::default());
                    binding_or_nil = Some(binding);
                }

                let block_loc = self.lexer.loc();
                self.lexer.expect(TOpenBrace)?;
                self.push_scope_for_parse_pass(ScopeBlock, block_loc);

                s.catch = Some(self.alloc.new_box(Catch {
                    loc: catch_loc,
                    binding_or_nil,
                    block_loc,
                    block: SBlock::default(),
                }));
                continue;
            }
            if self.lexer.token == TFinally || s.catch.is_none() {
                let loc = self.lexer.loc();
                self.push_scope_for_parse_pass(ScopeBlock, loc);
                self.lexer.expect(TFinally)?;
                self.lexer.expect(TOpenBrace)?;
                s.finally = Some(self.alloc.new_box(Finally { loc, block: SBlock::default() }));
                continue;
            }
            return Ok(false);
        }
    }

    // Note: The statement driver owns the scope and fills in the body.
    pub(super) fn parse_for_header(&mut self) -> LexResult<S<'a>> {
        self.lexer.next()?;
        // "for await (let x of y) {}"
        let mut await_range = Range::default();
        if self.lexer.is_contextual_keyword("await") {
            await_range = self.lexer.range();
            if self.fn_or_arrow_data_parse.r#await != AwaitOrYield::AllowExpr {
                self.log.add_error(
                    Some(&mut self.tracker),
                    await_range,
                    "Cannot use \"await\" outside an async function",
                );
                await_range = Range::default();
            } else {
                if self.fn_or_arrow_data_parse.is_top_level {
                    self.top_level_await_keyword = await_range;
                }
                if self.options.unsupported_js_features.has(compat::ASYNC_AWAIT)
                    && self.options.unsupported_js_features.has(compat::GENERATOR)
                {
                    // If for-await loops aren't supported, then we only support lowering
                    // if either async/await or generators is supported. Otherwise we
                    // cannot lower for-await loops.
                    self.mark_syntax_feature(compat::FOR_AWAIT, await_range);
                }
            }
            self.lexer.next()?;
        }
        self.lexer.expect(TOpenParen)?;

        // "in" expressions aren't allowed here
        self.allow_in = false;
        let mut bad_let_range = Range::default();
        if self.lexer.is_contextual_keyword("let") {
            bad_let_range = self.lexer.range();
        }
        // Note: Only the contextual keywords "await" and "let" can set these
        // ranges. Test their presence once instead of repeating the same guard.
        let is_for_await_loop_init = keyword_present(await_range);
        let init_loc = self.lexer.loc();
        let mut is_var = false;
        let init_or_nil = match self.lexer.token {
            TVar | TConst => {
                is_var = self.lexer.token == TVar;
                if !is_var {
                    self.mark_syntax_feature(compat::CONST_AND_LET, self.lexer.range());
                }
                self.lexer.next()?;
                let kind = if is_var { ast::SymbolHoisted } else { ast::SymbolConst };
                let decls = self.parse_and_declare_decls(kind, &ParseStmtOpts::default())?;
                let kind = if is_var { LocalVar } else { LocalConst };
                Some(Stmt {
                    loc: init_loc,
                    data: S::SLocal(self.alloc.new_box(SLocal { kind, decls, ..Default::default() })),
                })
            }
            TSemicolon => None,
            _ => {
                let (expr, stmt) = self.parse_expr_or_let_or_using_stmt(ParseStmtOpts {
                    lexical_decl: LexicalDecl::AllowAll,
                    is_for_loop_init: true,
                    is_for_await_loop_init,
                    ..Default::default()
                })?;
                if stmt.is_some() {
                    bad_let_range = Range::default();
                    stmt
                } else {
                    let value = expr.unwrap();
                    Some(Stmt {
                        loc: value.loc,
                        data: S::SExpr(self.alloc.new_box(SExpr { value, ..Default::default() })),
                    })
                }
            }
        };
        // "in" expressions are allowed again
        self.allow_in = true;
        let local = match &init_or_nil {
            Some(Stmt { data: S::SLocal(s), .. }) => Some(&**s),
            _ => None,
        };
        let decls = local.map_or(&[][..], |s| &s.decls[..]);

        // Detect for-of loops
        if self.lexer.is_contextual_keyword("of") || is_for_await_loop_init {
            if keyword_present(bad_let_range) {
                self.log.add_error(
                    Some(&mut self.tracker),
                    bad_let_range,
                    "\"let\" must be wrapped in parentheses to be used as an expression here:",
                );
            }
            if is_for_await_loop_init && !self.lexer.is_contextual_keyword("of") {
                return Err(if init_or_nil.is_some() {
                    self.lexer.expected_string("\"of\"")
                } else {
                    self.lexer.unexpected()
                });
            }
            self.forbid_initializers(decls, "of", false);
            self.mark_syntax_feature(compat::FOR_OF, self.lexer.range());
            self.lexer.next()?;
            let value = self.parse_expr(LComma)?;
            self.lexer.expect(TCloseParen)?;
            let is_single_line_body = self.is_single_line_body();
            return Ok(S::SForOf(self.alloc.new_box(SForOf {
                r#await: await_range,
                init: init_or_nil.unwrap(),
                value,
                is_single_line_body,
                ..Default::default()
            })));
        }

        // Detect for-in loops
        if self.lexer.token == TIn {
            self.forbid_initializers(decls, "in", is_var);
            if decls.len() == 1 {
                if let Some(local) = local {
                    if local.kind == LocalUsing {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            range_of_identifier(self.source, init_loc),
                            "\"using\" declarations are not allowed here",
                        );
                    } else if local.kind == LocalAwaitUsing {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            range_of_identifier(self.source, init_loc),
                            "\"await using\" declarations are not allowed here",
                        );
                    }
                }
            }
            self.lexer.next()?;
            let value = self.parse_expr(LLowest)?;
            self.lexer.expect(TCloseParen)?;
            let is_single_line_body = self.is_single_line_body();
            return Ok(S::SForIn(self.alloc.new_box(SForIn {
                init: init_or_nil.unwrap(),
                value,
                is_single_line_body,
                ..Default::default()
            })));
        }

        self.lexer.expect(TSemicolon)?;
        if let Some(local) = local {
            // "await using" declarations are only allowed in for-of loops
            if local.kind == LocalAwaitUsing {
                self.log.add_error(
                    Some(&mut self.tracker),
                    range_of_identifier(self.source, init_loc),
                    "\"await using\" declarations are not allowed here",
                );
            }
            // Only require "const" statement initializers when we know we're a normal for loop
            if matches!(local.kind, LocalConst | LocalUsing) {
                self.require_initializers(local.kind, decls);
            }
        }
        let test_or_nil = if self.lexer.token != TSemicolon { Some(self.parse_expr(LLowest)?) } else { None };
        self.lexer.expect(TSemicolon)?;
        let update_or_nil = if self.lexer.token != TCloseParen { Some(self.parse_expr(LLowest)?) } else { None };
        self.lexer.expect(TCloseParen)?;
        let is_single_line_body = self.is_single_line_body();
        Ok(S::SFor(self.alloc.new_box(SFor {
            init_or_nil,
            test_or_nil,
            update_or_nil,
            is_single_line_body,
            ..Default::default()
        })))
    }
}

fn reorder_case_scopes(scopes: &mut [ScopeOrder], case_scope_map: &HashSet<ScopeId>) {
    // If any case contains values that create a scope, reorder those scopes to
    // come first before any scopes created by case bodies. This reflects the
    // order in which we will visit the AST in our second parsing pass. The
    // second parsing pass visits things in a different order because it uses
    // case values to determine liveness, and then uses the liveness information
    // when visiting the case bodies (e.g. avoid "require()" calls in dead code).
    // For example:
    //
    //   switch (1) {
    //     case y(() => 1):
    //       z = () => 2;
    //       break;
    //
    //     case y(() => 3):
    //       z = () => 4;
    //       break;
    //   }
    //
    // This is parsed in the order 1,2,3,4 but visited in the order 1,3,2,4.
    if !case_scope_map.is_empty() {
        let mut case_scopes = Vec::with_capacity(case_scope_map.len());
        let mut body_scopes = Vec::with_capacity(scopes.len() - case_scope_map.len());
        for &it in scopes.iter() {
            if case_scope_map.contains(&it.scope) {
                case_scopes.push(it);
            } else {
                body_scopes.push(it);
            }
        }
        scopes[..case_scopes.len()].copy_from_slice(&case_scopes);
        scopes[case_scopes.len()..].copy_from_slice(&body_scopes);
    }
}

#[cfg(test)]
#[test]
fn switch_scope_order_boundaries() {
    // Functions and classes introduce at least two scopes. Check the
    // one-scope boundary directly, including a body scope before the value.
    for count in 0..=2 {
        let mut scopes = [0, 1, 2, 3].map(|i| ScopeOrder { scope: ScopeId(i), loc: Loc { start: i as i32 } });
        let case_scopes = [ScopeId(1), ScopeId(3)].into_iter().take(count).collect();
        reorder_case_scopes(&mut scopes, &case_scopes);
        assert_eq!(scopes.map(|item| item.loc.start), [[0, 1, 2, 3], [1, 0, 2, 3], [1, 3, 0, 2]][count]);
    }
}

fn keyword_present(range: Range) -> bool {
    range.len > 0
}

#[cfg(test)]
#[test]
fn keyword_range_boundaries() {
    // Actual tokens only give us lengths 0, 3 or 5 here.
    for (len, present) in [(-1, false), (0, false), (1, true), (3, true), (5, true)] {
        assert_eq!(keyword_present(Range { loc: Loc::default(), len }), present);
    }
}

pub(super) fn try_block<'a, 'b>(s: &'b mut STry<'a>) -> &'b mut SBlock<'a> {
    if let Some(finally) = &mut s.finally {
        &mut finally.block
    } else if let Some(catch) = &mut s.catch {
        &mut catch.block
    } else {
        &mut s.block
    }
}
