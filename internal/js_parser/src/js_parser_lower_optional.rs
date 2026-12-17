//! Optional chain lowering, js_parser_lower.go:495–815.
use super::js_parser_visit_class::CaptureValueMode::ValueDefinitelyNotMutated;
use super::js_parser_visit_expr::{binary::discard_expr, ExprIn, ExprOut};
use super::*;
use arena::CloneIn;
use js_ast::*;

impl<'a> Parser<'a> {
    pub(super) fn lower_optional_chain(
        &mut self,
        mut expr: Expr<'a>,
        input: ExprIn<'a>,
        mut child_out: ExprOut<'a>,
    ) -> (Expr<'a>, ExprOut<'a>) {
        let alloc = self.alloc;
        let mut value_when_undefined = Expr { loc: expr.loc, data: E::EUndefined(EUndefined) };
        let mut ends_with_property_access = false;
        let mut contains_private_name = false;
        let mut starts_with_call = false;
        let mut chain = Vec::new();
        let loc = expr.loc;

        // Step 1: Get an array of all expressions in the chain. We're traversing the
        // chain from the outside in, so the array will be filled in "backwards".
        // Note: Detach each target, avoiding both aliases and recursion on long chains.
        loop {
            let (next, start) = match &mut expr.data {
                E::EDot(e) => {
                    if chain.is_empty() {
                        ends_with_property_access = true;
                    }
                    (e.target.take(), e.optional_chain == OptionalChainStart)
                }
                E::EIndex(e) => {
                    if chain.is_empty() {
                        ends_with_property_access = true;
                    }

                    // If this is a private name that needs to be lowered, the entire chain
                    // itself will have to be lowered even if the language target supports
                    // optional chaining. This is because there's no way to use our shim
                    // function for private names with optional chaining syntax.
                    if matches!(&e.index.data, E::EPrivateIdentifier(p) if self.private_symbol_needs_to_be_lowered(p)) {
                        contains_private_name = true;
                    }
                    (e.target.take(), e.optional_chain == OptionalChainStart)
                }
                E::ECall(e) => {
                    starts_with_call = e.optional_chain == OptionalChainStart;
                    (e.target.take(), starts_with_call)
                }
                E::EUnary(e) => {
                    // UnOpDelete
                    value_when_undefined = Expr { loc, data: E::EBoolean(EBoolean { value: true }) };
                    (e.value.take(), false)
                }
                _ => unreachable!(),
            };
            chain.push(expr);
            expr = next;
            if start {
                break;
            }
        }

        // Stop now if we can strip the whole chain as dead code. Since the chain is
        // lazily evaluated, it's safe to just drop the code entirely.
        let effects = if self.options.minify_syntax {
            to_null_or_undefined_with_side_effects(&expr.data)
        } else if matches!(expr.data, E::ENull(_) | E::EUndefined(_)) {
            Some((true, NoSideEffects))
        } else {
            None
        };
        if let Some((true, effects)) = effects {
            for node in chain {
                discard_expr(node);
            }
            if effects == CouldHaveSideEffects {
                let left = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r)).simplify_unused_expr(
                    alloc,
                    expr,
                    self.options.unsupported_js_features,
                );
                return (join_with_comma(alloc, left, Some(value_when_undefined)).unwrap(), ExprOut::default());
            }
            discard_expr(expr);
            return (value_when_undefined, ExprOut::default());
        }

        // We need to lower this if this is an optional call off of a private name
        // such as "foo.#bar?.()" because the value of "this" must be captured.
        // Note: Inspect the index without consuming it in extract_private_index.
        if let E::EIndex(e) = &expr.data {
            if matches!(&e.index.data, E::EPrivateIdentifier(p) if self.private_symbol_needs_to_be_lowered(p)) {
                contains_private_name = true;
            }
        }

        // Don't lower this if we don't need to. This check must be done here instead
        // of earlier so we can do the dead code elimination above when the target is
        // null or undefined.
        if !self.options.unsupported_js_features.has(compat::OPTIONAL_CHAIN) && !contains_private_name {
            // Note: Restore the original nodes that were separated in step 1.
            while let Some(mut node) = chain.pop() {
                match &mut node.data {
                    E::EDot(e) => e.target = expr,
                    E::EIndex(e) => e.target = expr,
                    E::ECall(e) => e.target = expr,
                    E::EUnary(e) => e.value = expr,
                    _ => unreachable!(),
                }
                expr = node;
            }
            return (expr, ExprOut::default());
        }

        // Step 2: Figure out if we need to capture the value for "this" for the
        // initial ECall. This will be passed to ".call(this, ...args)" later.
        let mut this_arg = None;
        let mut target_wrap = None;
        if starts_with_call {
            if let Some(mut this_arg_func) = child_out.this_arg_func.take() {
                // The initial value is a nested optional chain that ended in a property
                // access. The nested chain was processed first and has saved the
                // appropriate value for "this". The callback here will return a
                // reference to that saved location.
                this_arg = Some(this_arg_func(self));
            } else {
                // The initial value is a normal expression. If it's a property access,
                // strip the property off and save the target of the property access to
                // be used as the value for "this".
                match &mut expr.data {
                    E::EDot(e) => {
                        if matches!(e.target.data, E::ESuper(_)) {
                            // Lower "super.prop" if necessary
                            if self.should_lower_super_property_access(&e.target) {
                                let key = Expr {
                                    loc: e.name_loc,
                                    data: E::EString(alloc.new_box(EString {
                                        value: self.identifier_utf16(e.name),
                                        ..Default::default()
                                    })),
                                };
                                expr = self.lower_super_property_get(expr.loc, key);
                            }

                            // Special-case "super.foo?.()" to avoid a syntax error. Without this,
                            // we would generate:
                            //
                            //   (_b = (_a = super).foo) == null ? void 0 : _b.call(_a)
                            //
                            // which is a syntax error. Now we generate this instead:
                            //
                            //   (_a = super.foo) == null ? void 0 : _a.call(this)
                            //
                            this_arg = Some(Expr { loc, data: E::EThis(EThis) });
                        } else {
                            let mut target = self.capture_value_with_possible_side_effects(
                                loc,
                                2,
                                e.target.take(),
                                ValueDefinitelyNotMutated,
                            );
                            expr = Expr {
                                loc,
                                data: E::EDot(alloc.new_box(EDot {
                                    target: target.value_for_wrap(self),
                                    name: e.name,
                                    name_loc: e.name_loc,
                                    ..Default::default()
                                })),
                            };
                            this_arg = Some(target.value(self));
                            target_wrap = Some(target);
                        }
                    }
                    E::EIndex(e) => {
                        if matches!(e.target.data, E::ESuper(_)) {
                            // Lower "super[prop]" if necessary
                            if self.should_lower_super_property_access(&e.target) {
                                expr = self.lower_super_property_get(expr.loc, e.index.take());
                            }

                            // See the comment above about a similar special case for EDot
                            this_arg = Some(Expr { loc, data: E::EThis(EThis) });
                        } else {
                            let mut target = self.capture_value_with_possible_side_effects(
                                loc,
                                2,
                                e.target.take(),
                                ValueDefinitelyNotMutated,
                            );
                            let first = target.value_for_wrap(self);

                            // Capture the value of "this" if the target of the starting call
                            // expression is a private property access
                            expr = match &e.index.data {
                                E::EPrivateIdentifier(private) if self.private_symbol_needs_to_be_lowered(private) => {
                                    // "foo().#bar?.()" must capture "foo()" for "this"
                                    self.lower_private_get(first, e.index.loc, private)
                                }
                                _ => Expr {
                                    loc,
                                    data: E::EIndex(alloc.new_box(EIndex {
                                        target: first,
                                        index: e.index.take(),
                                        ..Default::default()
                                    })),
                                },
                            };
                            this_arg = Some(target.value(self));
                            target_wrap = Some(target);
                        }
                    }
                    _ => {}
                }
            }
        }

        // Step 3: Figure out if we need to capture the starting value. We don't need
        // to capture it if it doesn't have any side effects (e.g. it's just a bare
        // identifier). Skipping the capture reduces code size and matches the output
        // of the TypeScript compiler.
        let mut captured = self.capture_value_with_possible_side_effects(loc, 2, expr, ValueDefinitelyNotMutated);
        expr = captured.value_for_wrap(self);
        let mut result = captured.value(self);

        // Step 4: Wrap the starting value by each expression in the chain. We
        // traverse the chain in reverse because we want to go from the inside out
        // and the chain was built from the outside in.
        let mut out = ExprOut::default();
        let mut private_this = None;
        while let Some(node) = chain.pop() {
            // Save a reference to the value of "this" for our parent ECall
            if chain.is_empty() && input.store_this_arg_for_parent_optional_chain && ends_with_property_access {
                let mut parent =
                    self.capture_value_with_possible_side_effects(result.loc, 2, result, ValueDefinitelyNotMutated);
                result = parent.value_for_wrap(self);
                // Note: Go's two callbacks share a capture. The second use is either
                // the temporary on the left of the assignment or a simple value.
                // Give the parent its own copy and count it only when actually used.
                let mut saved = match &result.data {
                    E::EBinary(e) => e.left.clone_in(alloc),
                    _ => result.clone_in(alloc),
                };
                out.this_arg_func = Some(Box::new(move |p| {
                    if let E::EIdentifier(id) = &saved.data {
                        p.record_usage(id.r#ref);
                    }
                    saved.take()
                }));
                let mut parent = Some(parent);
                out.this_arg_wrap_func = Some(Box::new(move |x| parent.take().unwrap().wrap(alloc, Some(x))));
            }

            match node.data {
                E::EDot(e) => {
                    result = Expr {
                        loc,
                        data: E::EDot(alloc.new_box(EDot {
                            target: result,
                            name: e.name,
                            name_loc: e.name_loc,
                            ..Default::default()
                        })),
                    };
                }
                E::EIndex(e) => {
                    let e = e.into_inner();
                    if let E::EPrivateIdentifier(private) = &e.index.data {
                        if self.private_symbol_needs_to_be_lowered(private) {
                            // If this is private name property access inside a call expression and
                            // the call expression is part of this chain, then the call expression
                            // is going to need a copy of the property access target as the value
                            // for "this" for the call. Example for this case: "foo.#bar?.()"
                            if matches!(chain.last(), Some(Expr { data: E::ECall(_), .. })) {
                                let mut target = self.capture_value_with_possible_side_effects(
                                    loc,
                                    2,
                                    result,
                                    ValueDefinitelyNotMutated,
                                );
                                result = target.value_for_wrap(self);
                                private_this = Some(target);
                            }
                            result = self.lower_private_get(result, e.index.loc, private);
                            continue;
                        }
                    }
                    result = Expr {
                        loc,
                        data: E::EIndex(alloc.new_box(EIndex { target: result, index: e.index, ..Default::default() })),
                    };
                }
                E::ECall(e) => {
                    let mut e = e.into_inner();

                    // If this is the initial ECall in the chain and it's being called off of
                    // a property access, invoke the function using ".call(this, ...args)" to
                    // explicitly provide the value for "this".
                    if let Some(this_arg) = this_arg.take() {
                        e.args.insert(alloc, 0, this_arg);
                        result = optional_chain_call(
                            alloc,
                            loc,
                            result,
                            e.args,
                            e.is_multi_line,
                            e.can_be_unwrapped_if_unused,
                        );
                        continue;
                    }

                    // If the target of this call expression is a private name property
                    // access that's also part of this chain, then we must use the copy of
                    // the property access target that was stashed away earlier as the value
                    // for "this" for the call. Example for this case: "foo.#bar?.()"
                    if let Some(mut target) = private_this.take() {
                        e.args.insert(alloc, 0, target.value(self));
                        result = optional_chain_call(
                            alloc,
                            loc,
                            result,
                            e.args,
                            e.is_multi_line,
                            e.can_be_unwrapped_if_unused,
                        );
                        result = target.wrap(alloc, Some(result));
                        continue;
                    }

                    result = Expr {
                        loc,
                        data: E::ECall(alloc.new_box(ECall {
                            target: result,
                            args: e.args,
                            can_be_unwrapped_if_unused: e.can_be_unwrapped_if_unused,
                            is_multi_line: e.is_multi_line,
                            kind: e.kind,
                            ..Default::default()
                        })),
                    };
                }
                E::EUnary(e) => {
                    result = Expr {
                        loc,
                        data: E::EUnary(alloc.new_box(EUnary {
                            op: UnOpDelete,
                            value: result,

                            // If a delete of an optional chain takes place, it behaves as if the
                            // optional chain isn't there with regard to the "delete" semantics.
                            was_originally_delete_of_identifier_or_property_access:
                                e.was_originally_delete_of_identifier_or_property_access,
                            ..Default::default()
                        })),
                    };
                }
                _ => unreachable!(),
            }
        }

        // Step 5: Wrap it all in a conditional that returns the chain or the default
        // value if the initial value is null/undefined. The default value is usually
        // "undefined" but is "true" if the chain ends in a "delete" operator.
        // "x?.y" => "x == null ? void 0 : x.y"
        // "x()?.y()" => "(_a = x()) == null ? void 0 : _a.y()"
        result = Expr {
            loc,
            data: E::EIf(alloc.new_box(EIf {
                test: Expr {
                    loc,
                    data: E::EBinary(alloc.new_box(EBinary {
                        op: BinOpLooseEq,
                        left: expr,
                        right: Expr { loc, data: E::ENull(ENull) },
                        ..Default::default()
                    })),
                },
                yes: value_when_undefined,
                no: result,
            })),
        };
        result = captured.wrap(alloc, Some(result));
        if let Some(target) = target_wrap {
            result = target.wrap(alloc, Some(result));
        }
        if let Some(mut wrap) = child_out.this_arg_wrap_func {
            result = wrap(result);
        }
        (result, out)
    }

    pub(super) fn lower_parenthesized_optional_chain(
        &mut self,
        loc: Loc,
        e: arena::Box<'a, ECall<'a>>,
        child_out: ExprOut<'a>,
    ) -> Expr<'a> {
        let mut e = e.into_inner();
        e.args.insert(self.alloc, 0, child_out.this_arg_func.unwrap()(self));
        child_out.this_arg_wrap_func.unwrap()(optional_chain_call(
            self.alloc,
            loc,
            e.target,
            e.args,
            e.is_multi_line,
            false,
        ))
    }
}

// Note: The two ECall cases above and parenthesized calls all construct
// the same ".call" target, with the receiver already prepended to the arguments.
fn optional_chain_call<'a>(
    alloc: Alloc<'a>,
    loc: Loc,
    target: Expr<'a>,
    args: arena::Vec<'a, Expr<'a>>,
    is_multi_line: bool,
    can_be_unwrapped_if_unused: bool,
) -> Expr<'a> {
    Expr {
        loc,
        data: E::ECall(alloc.new_box(ECall {
            target: Expr {
                loc,
                data: E::EDot(alloc.new_box(EDot { target, name: "call", name_loc: loc, ..Default::default() })),
            },
            args,
            is_multi_line,
            can_be_unwrapped_if_unused,
            kind: TargetWasOriginallyPropertyAccess,
            ..Default::default()
        })),
    }
}

#[test]
fn deep_optional_chains() {
    // Exercise both a single long chain and repeated captures of the preceding
    // chain. Recursively copying or dropping either tree exhausts the stack.
    const DEPTH: usize = 10_000;
    for (head, tail, temps) in
        [("x?.y", ".z", 0), ("x", "?.y", DEPTH - 1), ("x", "?.()", DEPTH - 1), ("delete null?.y", ".z", 0)]
    {
        let source = test_util::source_for_test(&format!("{head}{}", tail.repeat(DEPTH)));
        let arena = arena::Arena::new();
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let cfg = config::Options { unsupported_js_features: compat::OPTIONAL_CHAIN, ..Default::default() };
        let opts = options_from_config(&cfg);
        let lexer = js_lexer::new_lexer(log.clone(), &source, opts.ts).unwrap();
        let mut p = new_parser(arena.alloc(), log, &source, lexer, opts);
        let expr = p.parse_expr(LLowest).unwrap();
        assert_eq!(p.lexer.token, js_lexer::TEndOfFile);
        p.prepare_for_visit_pass();
        let lowered = p.visit_expr(expr);
        if head.starts_with("delete") {
            assert!(matches!(lowered.data, E::EBoolean(EBoolean { value: true })));
        } else {
            assert!(matches!(lowered.data, E::EIf(_)));
        }
        discard_expr(lowered);
        assert_eq!(p.temp_refs_to_declare.len(), temps);
    }
}
