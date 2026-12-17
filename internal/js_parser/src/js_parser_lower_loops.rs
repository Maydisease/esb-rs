//! Port of js_parser_lower.go:1069–1276 and 1906–2152.
use super::js_parser_stmts::GenerateTempRefArg::TempRefNoDeclare;
use super::*;
use js_ast::*;

type Stmts<'a> = arena::Vec<'a, Stmt<'a>>;

fn identifier<'a>(alloc: Alloc<'a>, loc: Loc, r#ref: Ref) -> Expr<'a> {
    Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref, ..Default::default() })) }
}

fn binding<'a>(loc: Loc, r#ref: Ref) -> Binding<'a> {
    Binding { loc, data: B::BIdentifier(BIdentifier { r#ref }) }
}

fn expr_stmt<'a>(alloc: Alloc<'a>, value: Expr<'a>) -> Stmt<'a> {
    Stmt { loc: value.loc, data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })) }
}

fn logical_and<'a>(alloc: Alloc<'a>, left: Expr<'a>, right: Expr<'a>) -> Expr<'a> {
    Expr {
        loc: left.loc,
        data: E::EBinary(alloc.new_box(EBinary { op: BinOpLogicalAnd, left, right, ..Default::default() })),
    }
}

impl<'a> Parser<'a> {
    pub(super) fn maybe_lower_await(&mut self, loc: Loc, e: arena::Box<'a, EAwait<'a>>) -> Expr<'a> {
        let alloc = self.alloc;
        let unsupported = self.options.unsupported_js_features;
        // "await x" turns into "yield __await(x)" when lowering async generator functions
        if self.fn_or_arrow_data_visit.is_generator
            && (unsupported.has(compat::ASYNC_AWAIT) || unsupported.has(compat::ASYNC_GENERATOR))
        {
            return Expr {
                loc,
                data: E::EYield(alloc.new_box(EYield {
                    value_or_nil: Some(Expr {
                        loc,
                        data: E::ENew(alloc.new_box(ENew {
                            target: self.import_from_runtime(loc, "__await"),
                            args: alloc.vec_from_iter([e.into_inner().value]),
                            ..Default::default()
                        })),
                    }),
                    ..Default::default()
                })),
            };
        }

        // "await x" turns into "yield x" when lowering async functions
        if unsupported.has(compat::ASYNC_AWAIT) {
            return Expr {
                loc,
                data: E::EYield(
                    alloc.new_box(EYield { value_or_nil: Some(e.into_inner().value), ..Default::default() }),
                ),
            };
        }

        Expr { loc, data: E::EAwait(e) }
    }

    pub(super) fn lower_for_await_loop(&mut self, loc: Loc, mut s: SForOf<'a>, mut stmts: Stmts<'a>) -> Stmts<'a> {
        // Note: Retain the existing visit-pass test's dispatch probe.
        #[cfg(test)]
        super::visit_stmts_tests::LOWER_FOR_AWAIT_CALLED.set(true);

        // This code:
        //
        //   for await (let x of y) z()
        //
        // is transformed into the following code:
        //
        //   try {
        //     for (var iter = __forAwait(y), more, temp, error; more = !(temp = await iter.next()).done; more = false) {
        //       let x = temp.value;
        //       z();
        //     }
        //   } catch (temp) {
        //     error = [temp]
        //   } finally {
        //     try {
        //       more && (temp = iter.return) && (await temp.call(iter))
        //     } finally {
        //       if (error) throw error[0]
        //     }
        //   }
        //
        // except that "yield" is used instead of "await" if await is unsupported.
        // This mostly follows TypeScript's implementation of the syntax transform.

        let iter_ref = self.generate_temp_ref(TempRefNoDeclare, b"iter");
        let more_ref = self.generate_temp_ref(TempRefNoDeclare, b"more");
        let temp_ref = self.generate_temp_ref(TempRefNoDeclare, b"temp");
        let error_ref = self.generate_temp_ref(TempRefNoDeclare, b"error");

        self.record_usage(iter_ref);
        self.record_usage(more_ref);
        self.record_usage(temp_ref);
        self.record_usage(error_ref);

        let alloc = self.alloc;
        let id = |r| identifier(alloc, loc, r);
        let dot = |target, name| Expr {
            loc,
            data: E::EDot(alloc.new_box(EDot { target, name_loc: loc, name, ..Default::default() })),
        };
        match &mut s.init.data {
            S::SLocal(init) => {
                if init.decls.len() == 1 {
                    init.decls[0].value_or_nil = Some(dot(id(temp_ref), "value"));
                }
            }
            S::SExpr(init) => {
                init.value = assign(alloc, init.value.take(), dot(id(temp_ref), "value"));
            }
            _ => {}
        }

        let mut body = alloc.vec_from_iter([s.init]);
        let mut close_brace_loc = Loc::default();
        if let S::SBlock(block) = s.body.data {
            let block = block.into_inner();
            body.extend(alloc, block.stmts);
            close_brace_loc = block.close_brace_loc;
        } else {
            body.push(alloc, Stmt { loc: s.body.loc, data: s.body.data });
        }

        let await_iter_next = Expr {
            loc,
            data: E::ECall(alloc.new_box(ECall {
                target: dot(id(iter_ref), "next"),
                kind: TargetWasOriginallyPropertyAccess,
                ..Default::default()
            })),
        };
        let await_temp_call_iter = Expr {
            loc,
            data: E::ECall(alloc.new_box(ECall {
                target: dot(id(temp_ref), "call"),
                args: alloc.vec_from_iter([id(iter_ref)]),
                kind: TargetWasOriginallyPropertyAccess,
                ..Default::default()
            })),
        };

        // "await" expressions turn into "yield" expressions when lowering
        let await_iter_next = self.maybe_lower_await(loc, alloc.new_box(EAwait { value: await_iter_next }));
        let await_temp_call_iter = self.maybe_lower_await(loc, alloc.new_box(EAwait { value: await_temp_call_iter }));

        let block = |stmt| SBlock { stmts: alloc.vec_from_iter([stmt]), ..Default::default() };
        let for_loop = Stmt {
            loc,
            data: S::SFor(alloc.new_box(SFor {
                is_lowered_for_await: true,
                init_or_nil: Some(Stmt {
                    loc,
                    data: S::SLocal(alloc.new_box(SLocal {
                        kind: LocalVar,
                        decls: alloc.vec_from_iter([
                            Decl {
                                binding: binding(loc, iter_ref),
                                value_or_nil: Some(self.call_runtime(
                                    loc,
                                    "__forAwait",
                                    alloc.vec_from_iter([s.value]),
                                )),
                            },
                            Decl { binding: binding(loc, more_ref), ..Default::default() },
                            Decl { binding: binding(loc, temp_ref), ..Default::default() },
                            Decl { binding: binding(loc, error_ref), ..Default::default() },
                        ]),
                        ..Default::default()
                    })),
                }),
                test_or_nil: Some(assign(
                    alloc,
                    id(more_ref),
                    Expr {
                        loc,
                        data: E::EUnary(alloc.new_box(EUnary {
                            op: UnOpNot,
                            value: dot(assign(alloc, id(temp_ref), await_iter_next), "done"),
                            ..Default::default()
                        })),
                    },
                )),
                update_or_nil: Some(assign(
                    alloc,
                    id(more_ref),
                    Expr { loc, data: E::EBoolean(EBoolean { value: false }) },
                )),
                body: Stmt { loc: s.body.loc, data: S::SBlock(alloc.new_box(SBlock { stmts: body, close_brace_loc })) },
                ..Default::default()
            })),
        };

        let catch = Catch {
            loc,
            binding_or_nil: Some(binding(loc, temp_ref)),
            block: block(assign_stmt(
                alloc,
                id(error_ref),
                Expr {
                    loc,
                    data: E::EArray(alloc.new_box(EArray {
                        items: alloc.vec_from_iter([id(temp_ref)]),
                        is_single_line: true,
                        ..Default::default()
                    })),
                },
            )),
            ..Default::default()
        };

        let close_iter = logical_and(
            alloc,
            logical_and(alloc, id(more_ref), assign(alloc, id(temp_ref), dot(id(iter_ref), "return"))),
            await_temp_call_iter,
        );
        let rethrow = Stmt {
            loc,
            data: S::SIf(alloc.new_box(SIf {
                test: id(error_ref),
                yes: Stmt {
                    loc,
                    data: S::SThrow(alloc.new_box(SThrow {
                        value: Expr {
                            loc,
                            data: E::EIndex(alloc.new_box(EIndex {
                                target: id(error_ref),
                                index: Expr { loc, data: E::ENumber(ENumber { value: 0.0 }) },
                                ..Default::default()
                            })),
                        },
                    })),
                },
                ..Default::default()
            })),
        };
        let finally = Finally {
            loc,
            block: block(Stmt {
                loc,
                data: S::STry(alloc.new_box(STry {
                    block_loc: loc,
                    block: block(expr_stmt(alloc, close_iter)),
                    finally: Some(alloc.new_box(Finally { loc, block: block(rethrow) })),
                    ..Default::default()
                })),
            }),
        };
        stmts.push(
            alloc,
            Stmt {
                loc,
                data: S::STry(alloc.new_box(STry {
                    block_loc: loc,
                    block: block(for_loop),
                    catch: Some(alloc.new_box(catch)),
                    finally: Some(alloc.new_box(finally)),
                })),
            },
        );
        stmts
    }
}

impl Parser<'_> {
    pub(super) fn should_lower_using_declarations(&self, stmts: &[Stmt<'_>]) -> bool {
        let unsupported = self.options.unsupported_js_features;
        for stmt in stmts {
            if let S::SLocal(local) = &stmt.data {
                if (local.kind == LocalUsing && unsupported.has(compat::USING))
                    || (local.kind == LocalAwaitUsing
                        && (unsupported.has(compat::USING)
                            || unsupported.has(compat::ASYNC_AWAIT)
                            || (unsupported.has(compat::ASYNC_GENERATOR) && self.fn_or_arrow_data_visit.is_generator)))
                {
                    return true;
                }
            }
        }
        false
    }
}

#[derive(Default)]
pub(super) struct LowerUsingDeclarationContext {
    first_using_loc: Loc,
    stack_ref: Ref,
    has_await_using: bool,
}

impl Parser<'_> {
    pub(super) fn lower_using_declaration_context(&mut self) -> LowerUsingDeclarationContext {
        LowerUsingDeclarationContext { stack_ref: self.new_symbol(ast::SymbolOther, b"_stack"), ..Default::default() }
    }
}

impl LowerUsingDeclarationContext {
    pub(super) fn scan_stmts<'a>(&mut self, p: &mut Parser<'a>, stmts: &mut [Stmt<'a>]) {
        let alloc = p.alloc;
        for stmt in stmts {
            let S::SLocal(local) = &mut stmt.data else { continue };
            if !local.kind.is_using() {
                continue;
            }
            // Wrap each "using" initializer in a call to the "__using" helper function
            if self.first_using_loc.start == 0 {
                self.first_using_loc = stmt.loc;
            }
            let is_await_using = local.kind == LocalAwaitUsing;
            if is_await_using {
                self.has_await_using = true;
            }
            for decl in &mut local.decls {
                if let Some(value) = decl.value_or_nil.take() {
                    let value_loc = value.loc;
                    p.record_usage(self.stack_ref);
                    let mut args = alloc.vec_from_iter([identifier(alloc, value_loc, self.stack_ref), value]);
                    if is_await_using {
                        args.push(alloc, Expr { loc: value_loc, data: E::EBoolean(EBoolean { value: true }) });
                    }
                    decl.value_or_nil = Some(p.call_runtime(value_loc, "__using", args));
                }
            }
            local.kind = if p.will_wrap_module_in_try_catch_for_using && p.scopes[p.current_scope].parent.is_none() {
                LocalVar
            } else {
                p.select_local_kind(LocalConst)
            };
        }
    }

    pub(super) fn finalize<'a>(
        &self,
        p: &mut Parser<'a>,
        mut stmts: Stmts<'a>,
        should_hoist_functions: bool,
    ) -> Stmts<'a> {
        let alloc = p.alloc;
        let mut result = alloc.new_vec();
        let mut exports = alloc.new_vec();
        let mut end = 0;

        // Filter out statements that can't go in a try/catch block
        for i in 0..stmts.len() {
            let stmt = &mut stmts[i];
            match &mut stmt.data {
                // Note: We don't need to handle class declarations here because they
                // should have been already converted into local "var" declarations
                // before this point. It's done in "lowerClass" instead of here because
                // "lowerClass" already does this sometimes for other reasons, and it's
                // more straightforward to do it in one place because it's complicated.
                S::SDirective(_) | S::SImport(_) | S::SExportFrom(_) | S::SExportStar(_) => {
                    // These can't go in a try/catch block
                    result.push(alloc, std::mem::take(stmt));
                    continue;
                }

                S::SExportClause(s) => {
                    // Merge export clauses together
                    exports.append(alloc, &mut s.items);
                    continue;
                }

                S::SFunction(_) if should_hoist_functions => {
                    // Hoist function declarations for cross-file ESM references
                    result.push(alloc, std::mem::take(stmt));
                    continue;
                }

                S::SExportDefault(s) if matches!(s.value.data, S::SFunction(_)) && should_hoist_functions => {
                    // Hoist function declarations for cross-file ESM references
                    result.push(alloc, std::mem::take(stmt));
                    continue;
                }

                S::SLocal(s) if s.is_export => {
                    // If any of these are exported, turn it into a "var" and add export clauses
                    let s = &mut **s;
                    for_each_identifier_binding_in_decls(&s.decls, &mut |loc, b| {
                        exports.push(
                            alloc,
                            ClauseItem {
                                // Note: Exported binding names are identifiers, so they are valid UTF-8.
                                alias: std::str::from_utf8(p.symbols[b.r#ref.inner_index as usize].original_name)
                                    .expect("exported identifier"),
                                alias_loc: loc,
                                name: ast::LocRef { loc, r#ref: b.r#ref },
                                ..Default::default()
                            },
                        );
                        s.kind = LocalVar;
                    });
                    s.is_export = false;
                }
                _ => {}
            }

            stmts.swap(end, i);
            end += 1;
        }
        stmts.truncate(end);

        // Generate the variables we'll need
        let caught_ref = p.new_symbol(ast::SymbolOther, b"_");
        let error_ref = p.new_symbol(ast::SymbolOther, b"_error");
        let has_error_ref = p.new_symbol(ast::SymbolOther, b"_hasError");

        // Generated variables are declared with "var", so hoist them up
        let mut scope = p.current_scope;
        while !p.scopes[scope].kind.stops_hoisting() {
            scope = p.scopes[scope].parent.unwrap();
        }
        let is_top_level = scope == p.module_scope;
        let refs = [self.stack_ref, caught_ref, error_ref, has_error_ref];
        p.scopes[scope].generated.extend(refs);
        p.current_part
            .as_mut()
            .unwrap()
            .declared_symbols
            .extend(refs.map(|r#ref| DeclaredSymbol { is_top_level, r#ref }));

        // Call the "__callDispose" helper function at the end of the scope
        let loc = self.first_using_loc;
        let id = |r| identifier(alloc, loc, r);
        p.record_usage(self.stack_ref);
        p.record_usage(error_ref);
        p.record_usage(has_error_ref);
        let call_dispose = p.call_runtime(
            loc,
            "__callDispose",
            alloc.vec_from_iter([id(self.stack_ref), id(error_ref), id(has_error_ref)]),
        );

        // If there was an "await using", optionally await the returned promise
        let finally_stmts = if self.has_await_using {
            let promise_ref = p.generate_temp_ref(TempRefNoDeclare, b"_promise");
            p.scopes[scope].generated.push(promise_ref);
            p.current_part.as_mut().unwrap().declared_symbols.push(DeclaredSymbol { is_top_level, r#ref: promise_ref });

            // "await" expressions turn into "yield" expressions when lowering
            p.record_usage(promise_ref);
            let await_expr = p.maybe_lower_await(loc, alloc.new_box(EAwait { value: id(promise_ref) }));

            p.record_usage(promise_ref);
            alloc.vec_from_iter([
                Stmt {
                    loc,
                    data: S::SLocal(alloc.new_box(SLocal {
                        decls: alloc.vec_from_iter([Decl {
                            binding: binding(loc, promise_ref),
                            value_or_nil: Some(call_dispose),
                        }]),
                        ..Default::default()
                    })),
                },
                // The "await" must not happen if an error was thrown before the
                // "await using", so we conditionally await here:
                //
                //   var promise = __callDispose(stack, error, hasError);
                //   promise && await promise;
                //
                expr_stmt(alloc, logical_and(alloc, id(promise_ref), await_expr)),
            ])
        } else {
            alloc.vec_from_iter([expr_stmt(alloc, call_dispose)])
        };

        // Wrap everything in a try/catch/finally block
        p.record_usage(caught_ref);
        result.push(
            alloc,
            Stmt {
                loc,
                data: S::SLocal(alloc.new_box(SLocal {
                    decls: alloc.vec_from_iter([Decl {
                        binding: binding(loc, self.stack_ref),
                        value_or_nil: Some(Expr { loc, data: E::EArray(alloc.new_box(EArray::default())) }),
                    }]),
                    ..Default::default()
                })),
            },
        );
        result.push(
            alloc,
            Stmt {
                loc,
                data: S::STry(alloc.new_box(STry {
                    block: SBlock { stmts, ..Default::default() },
                    block_loc: loc,
                    catch: Some(alloc.new_box(Catch {
                        loc,
                        binding_or_nil: Some(binding(loc, caught_ref)),
                        block: SBlock {
                            stmts: alloc.vec_from_iter([Stmt {
                                loc,
                                data: S::SLocal(alloc.new_box(SLocal {
                                    decls: alloc.vec_from_iter([
                                        Decl { binding: binding(loc, error_ref), value_or_nil: Some(id(caught_ref)) },
                                        Decl {
                                            binding: binding(loc, has_error_ref),
                                            value_or_nil: Some(Expr {
                                                loc,
                                                data: E::EBoolean(EBoolean { value: true }),
                                            }),
                                        },
                                    ]),
                                    ..Default::default()
                                })),
                            }]),
                            ..Default::default()
                        },
                        block_loc: loc,
                    })),
                    finally: Some(
                        alloc.new_box(Finally { loc, block: SBlock { stmts: finally_stmts, ..Default::default() } }),
                    ),
                })),
            },
        );
        if !exports.is_empty() {
            result.push(
                alloc,
                Stmt {
                    loc,
                    data: S::SExportClause(alloc.new_box(SExportClause { items: exports, ..Default::default() })),
                },
            );
        }
        result
    }
}

impl<'a> Parser<'a> {
    pub(super) fn lower_using_declaration_in_for_of(&mut self, loc: Loc, init: &mut SLocal<'a>, body: &mut Stmt<'a>) {
        let alloc = self.alloc;
        let original = &mut init.decls[0].binding;
        let B::BIdentifier(id) = &mut original.data else { panic!("Internal error") };
        let name = self.symbols[id.r#ref.inner_index as usize].original_name;
        let temp_ref = self.generate_temp_ref(
            TempRefNoDeclare,
            alloc.slice_from_iter((0..name.len() + 1).map(|i| if i == 0 { b'_' } else { name[i - 1] })),
        );
        if !matches!(body.data, S::SBlock(_)) {
            let mut block = SBlock::default();
            if !matches!(body.data, S::SEmpty(_)) {
                block
                    .stmts
                    .push(alloc, Stmt { loc: body.loc, data: std::mem::replace(&mut body.data, S::SEmpty(SEmpty)) });
            }
            body.data = S::SBlock(alloc.new_box(block));
        }
        let S::SBlock(block) = &mut body.data else { unreachable!() };
        let mut block_stmts = alloc.vec_with_capacity(1 + block.stmts.len());
        block_stmts.push(
            alloc,
            Stmt {
                loc,
                data: S::SLocal(alloc.new_box(SLocal {
                    kind: init.kind,
                    decls: alloc.vec_from_iter([Decl {
                        binding: binding(original.loc, id.r#ref),
                        value_or_nil: Some(identifier(alloc, original.loc, temp_ref)),
                    }]),
                    ..Default::default()
                })),
            },
        );
        block_stmts.append(alloc, &mut block.stmts);
        let mut ctx = self.lower_using_declaration_context();
        ctx.scan_stmts(self, &mut block_stmts);
        block.stmts = ctx.finalize(
            self,
            block_stmts,
            self.will_wrap_module_in_try_catch_for_using && self.scopes[self.current_scope].parent.is_none(),
        );
        init.kind = LocalVar;
        id.r#ref = temp_ref;
    }
}
