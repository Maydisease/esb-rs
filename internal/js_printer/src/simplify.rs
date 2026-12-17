use super::*;

impl<'a> Printer<'a> {
    // Call this before printing an expression to see if it turned out to be empty.
    // We use this to do inlining of empty functions at print time. It can't happen
    // during parse time because a) parse time only has two passes and we only know
    // if a function can be inlined at the end of the second pass (due to is-mutated
    // analysis) and b) we want to enable cross-module inlining of empty functions
    // which has to happen after linking.
    //
    // This function returns "nil" to indicate that the expression should be removed
    // completely.
    //
    // This function doesn't need to search everywhere inside the entire expression
    // for calls to inline. Calls are automatically inlined when printed. However,
    // the printer replaces the call with "undefined" since the result may still
    // be needed by the caller. If the caller knows that it doesn't need the result,
    // it should call this function first instead so we don't print "undefined".
    //
    // This is a separate function instead of trying to work this logic into the
    // printer because it's too late to eliminate the expression entirely when we're
    // in the printer. We may have already printed the leading indent, for example.
    //
    // Note: None means unchanged, Some(None) means removed. Only build a
    // scratch copy when the result changes or a helper takes ownership.
    pub(super) fn simplify_unused_expr<'tree: 'a>(&self, expr: &Expr<'tree>) -> Option<Option<Expr<'a>>> {
        match &expr.data {
            E::EBinary(e) if e.op == BinOpComma => {
                // Calls to be inlined may be hidden inside a comma operator chain
                let left = self.simplify_unused_expr(&e.left);
                let right = self.simplify_unused_expr(&e.right);
                if left.is_some() || right.is_some() {
                    // Note: unchanged children are still owned by the input tree.
                    return Some(join_with_comma(
                        self.alloc,
                        left.unwrap_or_else(|| Some(e.left.clone_into_arena(self.alloc))),
                        right.unwrap_or_else(|| Some(e.right.clone_into_arena(self.alloc))),
                    ));
                }
            }
            E::ECall(e) => {
                let symbol_flags = match &e.target.data {
                    E::EIdentifier(target) => self.symbols.get(target.r#ref).flags,
                    E::EImportIdentifier(target) => self.symbols.get(follow_symbols(self.symbols, target.r#ref)).flags,
                    _ => Default::default(),
                };
                // Replace non-mutated empty functions with their arguments at print time
                if (symbol_flags & (ast::IS_EMPTY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED))
                    == ast::IS_EMPTY_FUNCTION
                {
                    let mut replacement = None;
                    for arg in &e.args {
                        let value = if matches!(arg.data, E::ESpread(_)) {
                            // Note: the new array owns its element.
                            Some(Expr {
                                loc: arg.loc,
                                data: E::EArray(self.alloc.new_box(EArray {
                                    items: self.alloc.vec_from_iter([arg.clone_into_arena(self.alloc)]),
                                    is_single_line: true,
                                    ..Default::default()
                                })),
                            })
                        } else {
                            self.simplify_unused_expr(arg).unwrap_or_else(|| Some(arg.clone_into_arena(self.alloc)))
                        };
                        replacement = join_with_comma(
                            self.alloc,
                            replacement,
                            value.and_then(|arg| {
                                self.ast_helpers.simplify_unused_expr(
                                    self.alloc,
                                    arg,
                                    self.options.unsupported_features,
                                )
                            }),
                        );
                    }
                    return Some(replacement); // Don't add "undefined" here because the result isn't used
                }

                // Inline non-mutated identity functions at print time
                if (symbol_flags & (ast::IS_IDENTITY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED))
                    == ast::IS_IDENTITY_FUNCTION
                    && e.args.len() == 1
                {
                    let arg = &e.args[0];
                    if !matches!(arg.data, E::ESpread(_)) {
                        // Note: the helper can take its argument apart.
                        let arg =
                            self.simplify_unused_expr(arg).unwrap_or_else(|| Some(arg.clone_into_arena(self.alloc)));
                        return Some(arg.and_then(|arg| {
                            self.ast_helpers.simplify_unused_expr(self.alloc, arg, self.options.unsupported_features)
                        }));
                    }
                }
            }
            _ => {}
        }
        None
    }

    // This assumes the original expression was some form of indirect value, such
    // as a value returned from a function call or the result of a comma operator.
    // In this case, there is no special behavior with the "delete" operator or
    // with function calls. If we substitute this indirect value for another value
    // due to inlining, we have to make sure we don't accidentally introduce special
    // behavior.
    pub(super) fn guard_against_behavior_change_due_to_substitution<'tree: 'a>(
        &self,
        expr: &Expr<'tree>,
        flags: PrintExprFlags,
    ) -> Option<Expr<'a>> {
        let mut wrap = false;
        if flags.has(IS_DELETE_TARGET) {
            // "delete id(x)" must not become "delete x"
            // "delete (empty(), x)" must not become "delete x"
            wrap = !matches!(&expr.data, E::EBinary(binary) if binary.op == BinOpComma);
        } else if flags.has(IS_CALL_TARGET_OR_TEMPLATE_TAG) {
            // "id(x.y)()" must not become "x.y()"
            // "id(x.y)``" must not become "x.y``"
            // "(empty(), x.y)()" must not become "x.y()"
            // "(empty(), eval)()" must not become "eval()"
            match expr.data {
                E::EDot(_) | E::EIndex(_) => wrap = true,
                E::EIdentifier(_) => wrap = self.is_unbound_eval_identifier(expr),
                _ => {}
            }
        }
        if wrap {
            // Note: the comma expression must own a copy of its right operand.
            return Some(Expr {
                loc: expr.loc,
                data: E::EBinary(self.alloc.new_box(EBinary {
                    op: BinOpComma,
                    left: Expr { loc: expr.loc, data: E::ENumber(ENumber { value: 0. }) },
                    right: expr.clone_into_arena(self.alloc),
                    ..Default::default()
                })),
            });
        }
        None
    }

    // Constant folding is already implemented once in the parser. A smaller form
    // of constant folding (just for numbers) is implemented here to clean up cross-
    // module numeric constants and bitwise operations. This is not a general-
    // purpose/optimal approach and never will be. For example, we can't affect
    // tree shaking at this stage because it has already happened.
    // Note: None represents the original expression (unchanged).
    pub(super) fn late_constant_fold_unary_or_binary_or_if_expr<'tree: 'a>(
        &self,
        expr: &Expr<'tree>,
    ) -> Option<Expr<'a>> {
        // Note: without any imported constants or enum values, nothing can
        // start a fold. Skip this recursive walk for deep binary expressions.
        if self.options.const_values.is_empty() && self.options.ts_enums.is_empty() {
            return None;
        }
        let loc = expr.loc;
        match &expr.data {
            E::EImportIdentifier(e) => {
                let r = follow_symbols(self.symbols, e.r#ref);
                if let Some(&value) = self.options.const_values.get(&r).filter(|value| value.kind != ConstValueNone) {
                    return Some(const_value_to_expr(self.alloc, loc, value));
                }
            }
            E::EDot(e) => {
                if let Some(value) = self.try_to_get_imported_enum_value(&e.target, e.name) {
                    let data = if let Some(value) = value.string {
                        E::EString(self.alloc.new_box(EString { value, ..Default::default() }))
                    } else {
                        E::ENumber(ENumber { value: value.number })
                    };
                    let inlined_value = Expr { loc, data };
                    if e.name.contains("*/") {
                        // Don't wrap with a comment
                        return Some(inlined_value);
                    }
                    // Wrap with a comment
                    return Some(Expr {
                        loc,
                        data: E::EInlinedEnum(
                            self.alloc.new_box(EInlinedEnum { value: inlined_value, comment: e.name.as_bytes() }),
                        ),
                    });
                }
            }
            E::EUnary(e) => {
                // Only fold again if something chained
                let value = self.late_constant_fold_unary_or_binary_or_if_expr(&e.value)?;
                // Only fold certain operations (just like the parser)
                if let Some(v) = to_number_without_side_effects(&value.data) {
                    let result = match e.op {
                        UnOpPos => Some(v),
                        UnOpNeg => Some(-v),
                        UnOpCpl => Some(f64::from(!to_int32(v))),
                        _ => None,
                    };
                    if let Some(value) = result {
                        return Some(Expr { loc, data: E::ENumber(ENumber { value }) });
                    }
                }
                // Don't mutate the original AST
                return Some(Expr {
                    loc,
                    data: E::EUnary(self.alloc.new_box(EUnary { op: e.op, value, ..Default::default() })),
                });
            }
            E::EBinary(e) => {
                let left = self.late_constant_fold_unary_or_binary_or_if_expr(&e.left);
                let right = self.late_constant_fold_unary_or_binary_or_if_expr(&e.right);
                // Only fold again if something changed
                if left.is_some() || right.is_some() {
                    // Note: own both children before passing them to FoldBinaryOperator.
                    let mut binary = EBinary {
                        op: e.op,
                        left: left.unwrap_or_else(|| e.left.clone_into_arena(self.alloc)),
                        right: right.unwrap_or_else(|| e.right.clone_into_arena(self.alloc)),
                        ..Default::default()
                    };
                    // Only fold certain operations (just like the parser)
                    if should_fold_binary_operator_when_minifying(&binary) {
                        if let Some(result) = fold_binary_operator(self.alloc, loc, &mut binary) {
                            return Some(result);
                        }
                    }
                    // Don't mutate the original AST
                    return Some(Expr { loc, data: E::EBinary(self.alloc.new_box(binary)) });
                }
            }
            E::EIf(e) => {
                // Only fold again if something changed
                let test = self.late_constant_fold_unary_or_binary_or_if_expr(&e.test)?;
                if let Some((boolean, NoSideEffects)) = to_boolean_with_side_effects(&test.data) {
                    let branch = if boolean { &e.yes } else { &e.no };
                    // Note: even an unchanged branch replaces the original conditional.
                    return Some(
                        self.late_constant_fold_unary_or_binary_or_if_expr(branch)
                            .unwrap_or_else(|| branch.clone_into_arena(self.alloc)),
                    );
                }
                // Don't mutate the original AST
                // Note: clone both branches into the scratch tree.
                return Some(Expr {
                    loc,
                    data: E::EIf(self.alloc.new_box(EIf {
                        test,
                        yes: e.yes.clone_into_arena(self.alloc),
                        no: e.no.clone_into_arena(self.alloc),
                    })),
                });
            }
            _ => {}
        }
        None
    }

    pub(super) fn is_unbound_identifier(&self, expr: &Expr) -> bool {
        matches!(&expr.data, E::EIdentifier(id) if self.symbols.get(follow_symbols(self.symbols,id.r#ref)).kind == ast::SymbolUnbound)
    }

    pub(super) fn is_identifier_or_numeric_constant_or_property_access(&self, expr: &Expr) -> bool {
        match &expr.data {
            E::EIdentifier(_) | E::EDot(_) | E::EIndex(_) => true,
            E::ENumber(e) => e.value == f64::INFINITY || e.value.is_nan(),
            _ => false,
        }
    }
}
