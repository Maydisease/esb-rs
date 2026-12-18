//! Statement mangling and single-use variable substitution in js_parser.go.

use super::js_parser_helpers::stmt_cares_about_scope;
use super::js_parser_visit_stmts::*;
use super::*;
use js_ast::*;
use std::vec::Vec as StdVec;

impl<'a> Parser<'a> {
    pub(super) fn mangle_stmts(
        &mut self,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
        kind: StmtsKind,
    ) -> arena::Vec<'a, Stmt<'a>> {
        let alloc = self.alloc;
        let unsupported = self.options.unsupported_js_features;
        let comma = |a, b| join_with_comma(alloc, Some(a), Some(b)).unwrap();
        let mut result: arena::Vec<'a, Stmt<'a>> = alloc.vec_with_capacity(stmts.len());
        // Note: Inverting an implicit jump recursively processes the rest of the list
        // in Go. Keep the pending branches here to avoid growing the native stack.
        let mut pending = StdVec::new();
        let mut start = 0;
        'body: loop {
            // Remove inlined constants now that we know whether any of these statements
            // contained a direct eval() or not. This can't be done earlier when we
            // encounter the constant because we haven't encountered the eval() yet.
            // Inlined constants are not removed if they are in a top-level scope or
            // if they are exported (which could be in a nested TypeScript namespace).
            if self.scopes[self.current_scope].parent.is_some() && !self.scopes[self.current_scope].contains_direct_eval
            {
                for stmt in &mut stmts[start..] {
                    match &mut stmt.data {
                        S::SEmpty(_) | S::SComment(_) | S::SDirective(_) | S::SDebugger(_) | S::STypeScript(_) => {
                            continue
                        }
                        S::SLocal(s) => {
                            if !s.is_export {
                                s.decls.retain(|d| {
                                    !matches!(&d.binding.data, B::BIdentifier(id)
                                    if self.const_values.contains_key(&id.r#ref)
                                    && self.symbols[id.r#ref.inner_index as usize].use_count_estimate == 0)
                                });
                                if s.decls.is_empty() {
                                    stmt.data = S::SEmpty(SEmpty);
                                }
                            }
                        }
                        _ => break,
                    }
                }
            }

            // Merge adjacent statements during mangling
            let mut is_control_flow_dead = false;
            let body = start..stmts.len();
            for i in body {
                let mut stmt = std::mem::take(&mut stmts[i]);
                if is_control_flow_dead && !should_keep_stmt_in_dead_control_flow(alloc, &mut stmt) {
                    // Strip unnecessary statements if the control flow is dead here
                    continue;
                }

                // Inline single-use variable declarations where possible:
                //
                //   // Before
                //   let x = fn();
                //   return x.y();
                //
                //   // After
                //   return fn().y();
                //
                // The declaration must not be exported. We can't just check for the
                // "export" keyword because something might do "export {id};" later on.
                // Instead we just ignore all top-level declarations for now. That means
                // this optimization currently only applies in nested scopes.
                //
                // Ignore declarations if the scope is shadowed by a direct "eval" call.
                // The eval'd code may indirectly reference this symbol and the actual
                // use count may be greater than 1.
                if self.current_scope != self.module_scope && !self.scopes[self.current_scope].contains_direct_eval {
                    // Keep inlining variables until a failure or until there are none left.
                    // That handles cases like this:
                    //
                    //   // Before
                    //   let x = fn();
                    //   let y = x.prop;
                    //   return y;
                    //
                    //   // After
                    //   return fn().prop;
                    //
                    while let Some(Stmt { data: S::SLocal(prev_s), .. }) = result.last_mut() {
                        // Ignore "var" declarations since those have function-level scope and
                        // we may not have visited all of their uses yet by this point. We
                        // should have visited all the uses of "let" and "const" declarations
                        // by now since they are scoped to this block which we just finished
                        // visiting.
                        if !matches!(prev_s.kind, LocalLet | LocalConst) {
                            break;
                        }
                        let last = prev_s.decls.last_mut().unwrap();

                        // The binding must be an identifier that is only used once.
                        // Ignore destructuring bindings since that's not the simple case.
                        // Destructuring bindings could potentially execute side-effecting
                        // code which would invalidate reordering.
                        let B::BIdentifier(id) = &last.binding.data else { break };
                        // Don't do this if "__name" was called on this symbol. In that
                        // case there is actually more than one use even though it says
                        // there is only one. The "__name" use isn't counted so that
                        // tree shaking still works when names are kept.
                        let symbol = &self.symbols[id.r#ref.inner_index as usize];
                        if symbol.use_count_estimate != 1 || symbol.flags.has(ast::DID_KEEP_NAME) {
                            break;
                        }

                        // The variable must be initialized, since we will be substituting
                        // the value into the usage.
                        // Note: Only move the initializer out of the declaration on success.
                        let mut undefined = Expr { loc: last.binding.loc, data: E::EUndefined(EUndefined) };
                        let replacement = last.value_or_nil.as_mut().unwrap_or(&mut undefined);

                        // Try to substitute the identifier with the initializer. This will
                        // fail if something with side effects is in between the declaration
                        // and the usage.
                        if self.substitute_single_use_symbol_in_stmt(&mut stmt, id.r#ref, replacement) {
                            // Remove the previous declaration, since the substitution was
                            // successful.
                            if prev_s.decls.len() == 1 {
                                result.pop();
                            } else {
                                prev_s.decls.pop();
                            }
                            // Loop back to try again
                            continue;
                        }
                        // Substitution failed so stop trying
                        break;
                    }
                }

                match &mut stmt.data {
                    S::SEmpty(_) => {
                        // Strip empty statements
                        continue;
                    }
                    S::SLocal(s) => {
                        // Merge adjacent local statements
                        if let Some(Stmt { data: S::SLocal(prev_s), .. }) = result.last_mut() {
                            if s.kind == prev_s.kind && s.is_export == prev_s.is_export {
                                prev_s.decls.append(alloc, &mut s.decls);
                                continue;
                            }
                        }
                    }
                    S::SExpr(s) => {
                        // Trim expressions without side effects
                        let Some(value) = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                            .simplify_unused_expr(alloc, s.value.take(), unsupported)
                        else {
                            continue;
                        };
                        s.value = value;

                        // Merge adjacent expression statements
                        if let Some(Stmt { data: S::SExpr(prev_s), .. }) = result.last_mut() {
                            if !s.is_from_class_or_fn_that_can_be_removed_if_unused {
                                prev_s.is_from_class_or_fn_that_can_be_removed_if_unused = false;
                            }
                            prev_s.value = comma(prev_s.value.take(), s.value.take());
                            continue;
                        }
                    }
                    S::SSwitch(s) => {
                        // Absorb a previous expression statement
                        if let Some(Stmt { data: S::SExpr(prev_s), .. }) = result.last_mut() {
                            s.test = comma(prev_s.value.take(), s.test.take());
                            result.pop();
                        }
                    }
                    S::SIf(s) => {
                        // Absorb a previous expression statement
                        if let Some(Stmt { data: S::SExpr(prev_s), .. }) = result.last_mut() {
                            s.test = comma(prev_s.value.take(), s.test.take());
                            result.pop();
                        }
                        if is_jump_statement(&s.yes.data) {
                            // Absorb a previous if statement
                            if let Some(Stmt { data: S::SIf(prev_s), .. }) = result.last_mut() {
                                if prev_s.no_or_nil.is_none() && jump_stmts_look_the_same(&prev_s.yes.data, &s.yes.data)
                                {
                                    // "if (a) break c; if (b) break c;" => "if (a || b) break c;"
                                    // "if (a) continue c; if (b) continue c;" => "if (a || b) continue c;"
                                    // "if (a) return c; if (b) return c;" => "if (a || b) return c;"
                                    // "if (a) throw c; if (b) throw c;" => "if (a || b) throw c;"
                                    s.test = join_with_left_associative_op(
                                        alloc,
                                        BinOpLogicalOr,
                                        prev_s.test.take(),
                                        s.test.take(),
                                    );
                                    result.pop();
                                }
                            }

                            // "while (x) { if (y) continue; z(); }" => "while (x) { if (!y) z(); }"
                            // "while (x) { if (y) continue; else z(); w(); }" => "while (x) { if (!y) { z(); w(); } }" => "for (; x;) !y && (z(), w());"
                            let optimize_implicit_jump = kind == StmtsKind::LoopBody
                                && matches!(&s.yes.data,S::SContinue(c) if c.label.is_none())
                                // "let x = () => { if (y) return; z(); };" => "let x = () => { if (!y) z(); };"
                                // "let x = () => { if (y) return; else z(); w(); };" => "let x = () => { if (!y) { z(); w(); } };" => "let x = () => { !y && (z(), w()); };"
                                || kind == StmtsKind::FnBody
                                && matches!(&s.yes.data,S::SReturn(r) if r.value_or_nil.is_none());

                            if optimize_implicit_jump {
                                // Don't do this transformation if the branch condition could
                                // potentially access symbols declared later on this scope below.
                                // If so, inverting the branch condition and nesting statements after
                                // this in a block would break that access which is a behavior change.
                                //
                                //   // This transformation is incorrect
                                //   if (a()) return; function a() {}
                                //   if (!a()) { function a() {} }
                                //
                                //   // This transformation is incorrect
                                //   if (a(() => b)) return; let b;
                                //   if (a(() => b)) { let b; }
                                //
                                if !s.no_or_nil.as_ref().is_some_and(stmt_cares_about_scope)
                                    && !stmts_care_about_scope(&stmts[i + 1..])
                                {
                                    start = if let Some(no) = s.no_or_nil.take() {
                                        stmts[i] = no;
                                        i
                                    } else {
                                        i + 1
                                    };
                                    pending.push((std::mem::take(&mut result), stmt.loc, s.test.take(), s.yes.loc));
                                    continue 'body;
                                }
                            }

                            if s.no_or_nil.is_some() {
                                // "if (a) return b; else if (c) return d; else return e;" => "if (a) return b; if (c) return d; return e;"
                                while let S::SIf(s) = &mut stmt.data {
                                    if !is_jump_statement(&s.yes.data) {
                                        break;
                                    }
                                    let Some(no) = s.no_or_nil.take() else { break };
                                    result.push(alloc, stmt);
                                    stmt = no;
                                }
                                if is_jump_statement(&stmt.data) {
                                    is_control_flow_dead = true;
                                }
                                result = append_if_or_label_body_preserving_scope(alloc, result, stmt);
                                continue;
                            }
                        }
                    }
                    S::SReturn(s) => {
                        // Merge return statements with the previous expression statement
                        if let (Some(prev_stmt), Some(value)) = (result.last_mut(), s.value_or_nil.as_mut()) {
                            if let S::SExpr(prev_s) = &mut prev_stmt.data {
                                prev_stmt.data =
                                    S::SReturn(alloc.new_box(SReturn {
                                        value_or_nil: Some(comma(prev_s.value.take(), value.take())),
                                    }));
                                continue;
                            }
                        }
                        is_control_flow_dead = true;
                    }
                    S::SThrow(s) => {
                        // Merge throw statements with the previous expression statement
                        if let Some(prev_stmt) = result.last_mut() {
                            if let S::SExpr(prev_s) = &mut prev_stmt.data {
                                prev_stmt.data = S::SThrow(
                                    alloc.new_box(SThrow { value: comma(prev_s.value.take(), s.value.take()) }),
                                );
                                continue;
                            }
                        }
                        is_control_flow_dead = true;
                    }
                    S::SBreak(_) | S::SContinue(_) => is_control_flow_dead = true,
                    S::SFor(s) => {
                        if let Some(prev_stmt) = result.last_mut() {
                            match &mut prev_stmt.data {
                                S::SExpr(prev_s) => {
                                    // Insert the previous expression into the for loop initializer
                                    let value = match &mut s.init_or_nil {
                                        None => Some(prev_s.value.take()),
                                        Some(Stmt { data: S::SExpr(s2), .. }) => {
                                            Some(comma(prev_s.value.take(), s2.value.take()))
                                        }
                                        _ => None,
                                    };
                                    if let Some(value) = value {
                                        s.init_or_nil = Some(Stmt {
                                            loc: prev_stmt.loc,
                                            data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })),
                                        });
                                        *prev_stmt = stmt;
                                        continue;
                                    }
                                }
                                S::SLocal(s2) if s2.kind == LocalVar && !s2.is_export => {
                                    // Insert the previous variable declaration into the for loop
                                    // initializer if it's a "var" declaration, since the scope
                                    // doesn't matter due to scope hoisting
                                    if s.init_or_nil.is_none() {
                                        s.init_or_nil = Some(std::mem::take(prev_stmt));
                                        *prev_stmt = stmt;
                                        continue;
                                    }
                                    if let Some(Stmt { data: S::SLocal(s3), .. }) = &mut s.init_or_nil {
                                        if s3.kind == LocalVar {
                                            s2.decls.append(alloc, &mut s3.decls);
                                            **s3 = SLocal {
                                                kind: LocalVar,
                                                decls: std::mem::take(&mut s2.decls),
                                                ..Default::default()
                                            };
                                            *prev_stmt = stmt;
                                            continue;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    S::STry(s) => {
                        // Drop an unused identifier binding if the optional catch binding feature is supported
                        if !unsupported.has(compat::OPTIONAL_CATCH_BINDING) {
                            if let Some(catch) = &mut s.catch {
                                if let Some(Binding { data: B::BIdentifier(id), .. }) = &catch.binding_or_nil {
                                    let symbol = &self.symbols[id.r#ref.inner_index as usize];
                                    if symbol.use_count_estimate == 0 {
                                        if symbol.link.load() != ast::INVALID_REF {
                                            // We cannot transform "try { x() } catch (y) { var y = 1 }" into
                                            // "try { x() } catch { var y = 1 }" even though "y" is never used
                                            // because the hoisted variable "y" would have different values
                                            // after the statement ends due to a strange JavaScript quirk:
                                            //
                                            //   try { x() } catch (y) { var y = 1 }
                                            //   console.log(y) // undefined
                                            //
                                            //   try { x() } catch { var y = 1 }
                                            //   console.log(y) // 1
                                            //
                                        } else if self.scopes[self.current_scope].contains_direct_eval {
                                            // We cannot transform "try { x() } catch (y) { eval('z = y') }"
                                            // into "try { x() } catch { eval('z = y') }" because the variable
                                            // "y" is actually still used.
                                        } else {
                                            // "try { x() } catch (y) {}" => "try { x() } catch {}"
                                            catch.binding_or_nil = None;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
                result.push(alloc, stmt);
            }
            break;
        }

        // Drop a trailing unconditional jump statement if applicable
        if let Some(last) = result.last_mut() {
            match (&mut last.data, kind) {
                // "while (x) { y(); continue; }" => "while (x) { y(); }"
                (S::SContinue(c), StmtsKind::LoopBody) if c.label.is_none() => {
                    result.pop();
                }
                (S::SReturn(r), StmtsKind::FnBody) => match &mut r.value_or_nil {
                    None => {
                        // "function f() { x(); return; }" => "function f() { x(); }"
                        result.pop();
                    }
                    Some(Expr { data: E::EUnary(unary), .. }) if unary.op == UnOpVoid => {
                        // "function f() { return void x(); }" => "function f() { x(); }"
                        last.data = S::SExpr(alloc.new_box(SExpr { value: unary.value.take(), ..Default::default() }));
                    }
                    _ => {}
                },
                _ => {}
            }
        }

        // Merge certain statements in reverse order
        if result.len() >= 2 {
            let mut last_stmt = result.pop().unwrap();
            match &mut last_stmt.data {
                S::SReturn(last_return) => {
                    // "if (a) return b; if (c) return d; return e;" => "return a ? b : c ? d : e;"
                    while let Some(prev_stmt) = result.last_mut() {
                        match &mut prev_stmt.data {
                            S::SExpr(prev_s) => {
                                // This return statement must have a value
                                let Some(value) = last_return.value_or_nil.take() else { break };
                                // "a(); return b;" => "return a(), b;"
                                last_return.value_or_nil = Some(comma(prev_s.value.take(), value));
                            }
                            S::SIf(prev_s) => {
                                // The previous statement must be an if statement with no else clause
                                if prev_s.no_or_nil.is_some() {
                                    break;
                                }
                                // The then clause must be a return
                                let S::SReturn(prev_return) = &mut prev_s.yes.data else { break };

                                // Handle some or all of the values being undefined
                                // "if (a) return; return b;" => "return a ? void 0 : b;"
                                let left = prev_return
                                    .value_or_nil
                                    .take()
                                    .unwrap_or(Expr { loc: prev_s.yes.loc, data: E::EUndefined(EUndefined) });
                                // "if (a) return a; return;" => "return a ? b : void 0;"
                                let right = last_return
                                    .value_or_nil
                                    .take()
                                    .unwrap_or(Expr { loc: last_stmt.loc, data: E::EUndefined(EUndefined) });
                                last_return.value_or_nil =
                                    Some(self.mangle_jump_values(prev_s.test.take(), left, right));
                            }
                            _ => break,
                        }
                        // Merge the last two statements
                        last_stmt.loc = prev_stmt.loc;
                        result.pop();
                    }
                }
                S::SThrow(last_throw) => {
                    // "if (a) throw b; if (c) throw d; throw e;" => "throw a ? b : c ? d : e;"
                    while let Some(prev_stmt) = result.last_mut() {
                        match &mut prev_stmt.data {
                            S::SExpr(prev_s) => {
                                // "a(); throw b;" => "throw a(), b;"
                                last_throw.value = comma(prev_s.value.take(), last_throw.value.take());
                            }
                            S::SIf(prev_s) => {
                                // The previous statement must be an if statement with no else clause
                                if prev_s.no_or_nil.is_some() {
                                    break;
                                }
                                // The then clause must be a throw
                                let S::SThrow(prev_throw) = &mut prev_s.yes.data else { break };
                                let left = prev_throw.value.take();
                                let right = last_throw.value.take();
                                last_throw.value = self.mangle_jump_values(prev_s.test.take(), left, right);
                            }
                            _ => break,
                        }
                        // Merge the last two statements
                        last_stmt.loc = prev_stmt.loc;
                        result.pop();
                    }
                }
                _ => {}
            }
            result.push(alloc, last_stmt);
        }

        while let Some((outer, loc, test, yes_loc)) = pending.pop() {
            let body_loc = result.first().map_or(yes_loc, |s| s.loc);
            let test = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                .simplify_boolean_expr(alloc, not(alloc, test));
            let yes = stmts_to_single_stmt(alloc, body_loc, result, Loc::default());
            result = self.mangle_if(outer, loc, alloc.new_box(SIf { test, yes, ..Default::default() }));
        }
        result
    }

    // Note: Both reverse merge loops in mangleStmts use the same expression rewrite.
    fn mangle_jump_values(&self, mut test: Expr<'a>, mut left: Expr<'a>, mut right: Expr<'a>) -> Expr<'a> {
        // "if (!a) return b; return c;" => "return a ? c : b;"
        // "if (!a) throw b; throw c;" => "throw a ? c : b;"
        if let E::EUnary(unary) = &mut test.data {
            if unary.op == UnOpNot {
                test = unary.value.take();
                std::mem::swap(&mut left, &mut right);
            }
        }
        let mangle = |test: Expr<'a>| {
            make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r)).mangle_if_expr(
                self.alloc,
                test.loc,
                EIf { test, yes: left, no: right },
                self.options.unsupported_js_features,
            )
        };
        if let E::EBinary(comma) = &mut test.data {
            if comma.op == BinOpComma {
                // "if (a, b) return c; return d;" => "return a, b ? c : d;"
                return join_with_comma(self.alloc, Some(comma.left.take()), Some(mangle(comma.right.take()))).unwrap();
            }
        }
        // "if (a) return b; return c;" => "return a ? b : c;"
        mangle(test)
    }

    pub(super) fn substitute_single_use_symbol_in_stmt(
        &mut self,
        stmt: &mut Stmt<'a>,
        r: Ref,
        replacement: &mut Expr<'a>,
    ) -> bool {
        let expr = match &mut stmt.data {
            S::SExpr(s) => Some(&mut s.value),
            S::SThrow(s) => Some(&mut s.value),
            S::SReturn(s) => s.value_or_nil.as_mut(),
            S::SIf(s) => Some(&mut s.test),
            S::SSwitch(s) => Some(&mut s.test),
            S::SLocal(s) => {
                // Only try substituting into the initializer for the first declaration
                let first = &mut s.decls[0];
                // Make sure there isn't destructuring, which could evaluate code
                if matches!(first.binding.data, B::BIdentifier(_)) {
                    first.value_or_nil.as_mut()
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(expr) = expr {
            // Only continue trying to insert this replacement into sub-expressions
            // after the first one if the replacement has no side effects:
            //
            //   // Substitution is ok
            //   let replacement = 123;
            //   return x + replacement;
            //
            //   // Substitution is not ok because "fn()" may change "x"
            //   let replacement = fn();
            //   return x + replacement;
            //
            //   // Substitution is not ok because "x == x" may change "x" due to "valueOf()" evaluation
            //   let replacement = [x];
            //   return (x == x) + replacement;
            //
            let replacement_can_be_removed = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                .expr_can_be_removed_if_unused(replacement);
            return self.substitute_single_use_symbol_in_expr(expr, r, replacement, replacement_can_be_removed)
                == SubstituteStatus::Success;
        }
        false
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SubstituteStatus {
    Continue,
    Success,
    Failure,
}

// Note: Instead of borrowing through recursive calls, move each child out of
// its parent and put it back in the same slot upon return. The parent and its
// slot index live on an explicit stack, including for long binary chains.
fn substitution_child<'b, 'a>(expr: &'b mut Expr<'a>, i: usize) -> &'b mut Expr<'a> {
    match &mut expr.data {
        E::ESpread(e) => &mut e.value,
        E::EAwait(e) => &mut e.value,
        E::EYield(e) => e.value_or_nil.as_mut().unwrap(),
        E::EImportCall(e) => &mut e.expr,
        E::EUnary(e) => &mut e.value,
        E::EDot(e) => &mut e.target,
        E::EBinary(e) => match i {
            0 => &mut e.left,
            1 => &mut e.right,
            _ => unreachable!(),
        },
        E::EIf(e) => match i {
            0 => &mut e.test,
            1 => &mut e.yes,
            2 => &mut e.no,
            _ => unreachable!(),
        },
        E::EIndex(e) => {
            if i == 0 {
                &mut e.target
            } else {
                &mut e.index
            }
        }
        E::ECall(e) => {
            if i == 0 {
                &mut e.target
            } else {
                &mut e.args[i - 1]
            }
        }
        E::EArray(e) => &mut e.items[i],
        E::EObject(e) => {
            let property = &mut e.properties[i];
            if property.flags.has(PROPERTY_IS_COMPUTED) {
                &mut property.key
            } else {
                property.value_or_nil.as_mut().unwrap()
            }
        }
        E::ETemplate(e) => {
            if i == 0 {
                e.tag_or_nil.as_mut().unwrap()
            } else {
                &mut e.parts[i - 1].value
            }
        }
        _ => unreachable!(),
    }
}

impl<'a> Parser<'a> {
    pub(super) fn substitute_single_use_symbol_in_expr(
        &mut self,
        expr: &mut Expr<'a>,
        r: Ref,
        replacement: &mut Expr<'a>,
        replacement_can_be_removed: bool,
    ) -> SubstituteStatus {
        use SubstituteStatus::*;
        let mut pending = StdVec::new();
        let mut node = expr.take();
        let mut i = 0;
        let mut yes_failed = false;
        'descend: loop {
            let can_remove = |value: &Expr<'a>| {
                make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r)).expr_can_be_removed_if_unused(value)
            };
            let mut status = 'visit: {
                let visit_child = match &node.data {
                    E::EIdentifier(e) if e.r#ref == r => {
                        self.ignore_usage(r);
                        node = replacement.take();
                        break 'visit Success;
                    }
                    E::ESpread(_) | E::EAwait(_) => i == 0,
                    E::EYield(e) => i == 0 && e.value_or_nil.is_some(),
                    E::EImportCall(e) => {
                        // The "import()" expression has side effects but the side effects are
                        // always asynchronous so there is no way for the side effects to modify
                        // the replacement value. So it's ok to reorder the replacement value
                        // past the "import()" expression assuming everything else checks out.
                        if i != 0 && replacement_can_be_removed && can_remove(&e.expr) {
                            break 'visit Continue;
                        }
                        i == 0
                    }
                    E::EUnary(e) => {
                        // Do not substitute into an assignment position
                        i == 0 && !matches!(e.op, UnOpPreInc | UnOpPostInc | UnOpPreDec | UnOpPostDec | UnOpDelete)
                    }
                    E::EDot(_) => i == 0,
                    E::EBinary(e) => {
                        // Do not substitute into an assignment position
                        if i == 0 && e.op.binary_assign_target() != AssignTargetNone {
                            if !can_remove(&e.left) {
                                // Do not reorder past a side effect in an assignment target, as that may
                                // change the replacement value. For example, "fn()" may change "a" here:
                                //
                                //   let a = 1;
                                //   foo[fn()] = a;
                                //
                                break 'visit Failure;
                            }
                            if e.op.binary_assign_target() == AssignTargetUpdate && !replacement_can_be_removed {
                                // If this is a read-modify-write assignment and the replacement has side
                                // effects, don't reorder it past the assignment target. The assignment
                                // target is being read so it may be changed by the side effect. For
                                // example, "fn()" may change "foo" here:
                                //
                                //   let a = fn();
                                //   foo += a;
                                //
                                break 'visit Failure;
                            }
                            // If we get here then it should be safe to attempt to substitute the
                            // replacement past the left operand into the right operand.
                            i = 1;
                        }
                        i < 2
                    }
                    E::EIf(_) => {
                        // Do not substitute our unconditionally-executed value into a branch
                        // unless the value itself has no side effects
                        // Unlike other branches in this function such as "a && b" or "a?.[b]",
                        // the "a ? b : c" form has potential code evaluation along both control
                        // flow paths. Handle this by allowing substitution into either branch.
                        // Side effects in one branch should not prevent the substitution into
                        // the other branch.
                        i == 0 || (replacement_can_be_removed && i < 3)
                    }
                    E::EIndex(e) => {
                        // Do not substitute our unconditionally-executed value into a branch
                        // unless the value itself has no side effects
                        i == 0 || (i == 1 && (replacement_can_be_removed || e.optional_chain == OptionalChainNone))
                    }
                    E::ECall(e) => {
                        // Don't substitute something into a call target that could change "this"
                        if is_property_access(replacement)
                            && matches!(&e.target.data,E::EIdentifier(id) if id.r#ref == r)
                        {
                            false
                        } else {
                            // Do not substitute our unconditionally-executed value into a branch
                            // unless the value itself has no side effects
                            i == 0
                                || (i <= e.args.len()
                                    && (replacement_can_be_removed || e.optional_chain == OptionalChainNone))
                        }
                    }
                    E::EArray(e) => i < e.items.len(),
                    E::EObject(e) => {
                        while let Some(property) = e.properties.get(i) {
                            // Check the key
                            if property.flags.has(PROPERTY_IS_COMPUTED) {
                                break;
                            }
                            // Check the value
                            if property.value_or_nil.is_some() {
                                break;
                            }
                            i += 1;
                        }
                        i < e.properties.len()
                    }
                    E::ETemplate(e) => {
                        if i == 0 && e.tag_or_nil.is_none() {
                            i = 1;
                        }
                        i <= e.parts.len()
                    }
                    _ => false,
                };
                if visit_child {
                    let child = substitution_child(&mut node, i).take();
                    pending.push((node, i, yes_failed));
                    node = child;
                    i = 0;
                    yes_failed = false;
                    continue 'descend;
                }

                // If both the replacement and this expression have no observable side
                // effects, then we can reorder the replacement past this expression
                if replacement_can_be_removed && can_remove(&node) {
                    break 'visit Continue;
                }
                // We can always reorder past primitive values
                if is_primitive_literal(&node.data) || is_primitive_literal(&replacement.data) {
                    break 'visit Continue;
                }
                // Otherwise we should stop trying to substitute past this point
                Failure
            };

            loop {
                let Some((mut parent, slot, failed)) = pending.pop() else {
                    *expr = node;
                    return status;
                };
                *substitution_child(&mut parent, slot) = node;
                node = parent;
                yes_failed = failed;
                match &mut node.data {
                    E::EIf(_) if slot == 1 && status == Failure => {
                        // Side effects in the "yes" branch do not prevent trying "no".
                        yes_failed = true;
                        status = Continue;
                    }
                    E::EIf(_) if slot == 2 && yes_failed && status == Continue => {
                        // Side effects in either branch should stop us from continuing to try to
                        // substitute the replacement after the control flow branches merge again.
                        status = Failure;
                    }
                    E::ECall(e) if slot == 0 && status == Success => {
                        // "const y = () => x; y()" => "(() => x)()" => "x"
                        if let Some(value) = self.maybe_inline_iife(node.loc, e) {
                            node = value;
                        }
                    }
                    E::EObject(e) if status == Continue && e.properties[slot].flags.has(PROPERTY_IS_COMPUTED) => {
                        // Stop now because both computed keys and property spread have side effects
                        status = Failure;
                    }
                    E::ETemplate(e)
                        if slot != 0 && status != Continue && is_primitive_literal(&e.parts[slot - 1].value.data) =>
                    {
                        // If we substituted a primitive, merge it into the template
                        let E::ETemplate(e) = node.data else { unreachable!() };
                        node = inline_primitives_into_template(self.alloc, node.loc, e);
                    }
                    _ => {}
                }
                if status == Continue {
                    i = slot + 1;
                    break;
                }
            }
        }
    }
}

pub(super) fn drop_first_statement<'a>(mut body: Stmt<'a>, replace_or_nil: Option<Stmt<'a>>) -> Stmt<'a> {
    if let S::SBlock(block) = &mut body.data {
        if !block.stmts.is_empty() {
            if let Some(replace) = replace_or_nil {
                block.stmts[0] = replace;
            } else if block.stmts.len() == 2 && !stmt_cares_about_scope(&block.stmts[1]) {
                return block.stmts.pop().unwrap();
            } else {
                block.stmts.remove(0);
            }
            return body;
        }
    }
    replace_or_nil.unwrap_or(Stmt { loc: body.loc, data: S::SEmpty(SEmpty) })
}

pub(super) fn mangle_for<'a>(alloc: Alloc<'a>, s: &mut SFor<'a>) {
    // Get the first statement in the loop
    let first = match &mut s.body.data {
        S::SBlock(block) if !block.stmts.is_empty() => &mut block.stmts[0].data,
        data => data,
    };
    if let S::SIf(if_s) = first {
        // "for (;;) if (x) break;" => "for (; !x;) ;"
        // "for (; a;) if (x) break;" => "for (; a && !x;) ;"
        // "for (;;) if (x) break; else y();" => "for (; !x;) y();"
        // "for (; a;) if (x) break; else y();" => "for (; a && !x;) y();"
        let (test, replacement) = if matches!(&if_s.yes.data,S::SBreak(b) if b.label.is_none()) {
            let test = match &mut if_s.test.data {
                E::EUnary(unary) if unary.op == UnOpNot => unary.value.take(),
                _ => not(alloc, if_s.test.take()),
            };
            (test, if_s.no_or_nil.take())
        // "for (;;) if (x) y(); else break;" => "for (; x;) y();"
        // "for (; a;) if (x) y(); else break;" => "for (; a && x;) y();"
        } else if matches!(&if_s.no_or_nil,Some(Stmt{data:S::SBreak(b),..}) if b.label.is_none()) {
            (if_s.test.take(), Some(std::mem::take(&mut if_s.yes)))
        } else {
            return;
        };
        s.test_or_nil = Some(if let Some(left) = s.test_or_nil.take() {
            Expr {
                loc: left.loc,
                data: E::EBinary(alloc.new_box(EBinary {
                    op: BinOpLogicalAnd,
                    left,
                    right: test,
                    ..Default::default()
                })),
            }
        } else {
            test
        });
        s.body = drop_first_statement(std::mem::take(&mut s.body), replacement);
    }
}

pub(super) fn append_if_or_label_body_preserving_scope<'a>(
    alloc: Alloc<'a>,
    mut stmts: arena::Vec<'a, Stmt<'a>>,
    mut body: Stmt<'a>,
) -> arena::Vec<'a, Stmt<'a>> {
    if let S::SBlock(block) = &mut body.data {
        if !stmts_care_about_scope(&block.stmts) {
            stmts.append(alloc, &mut block.stmts);
            return stmts;
        }
    }
    if stmt_cares_about_scope(&body) {
        body = Stmt {
            loc: body.loc,
            data: S::SBlock(alloc.new_box(SBlock { stmts: alloc.vec_from_iter([body]), ..Default::default() })),
        };
    }
    stmts.push(alloc, body);
    stmts
}

impl<'a> Parser<'a> {
    pub(super) fn mangle_if(
        &mut self,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
        loc: Loc,
        mut s: arena::Box<'a, SIf<'a>>,
    ) -> arena::Vec<'a, Stmt<'a>> {
        let alloc = self.alloc;
        let unsupported = self.options.unsupported_js_features;
        let is_unbound = |r| (self.ast_helpers)(&self.symbols, r);
        let helpers = make_helper_context(&is_unbound);
        let expr_stmt = |loc, value| Stmt { loc, data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })) };
        // Constant folding using the test expression
        if let Some((boolean, side_effects)) = to_boolean_with_side_effects(&s.test.data) {
            if boolean {
                // The test is truthy
                if !s.no_or_nil.as_mut().is_some_and(|no| should_keep_stmt_in_dead_control_flow(alloc, no)) {
                    // We can drop the "no" branch
                    if side_effects == CouldHaveSideEffects {
                        // Keep the condition if it could have side effects (but is still known to be truthy)
                        let test_loc = s.test.loc;
                        if let Some(test) = helpers.simplify_unused_expr(alloc, s.test.take(), unsupported) {
                            stmts.push(alloc, expr_stmt(test_loc, test));
                        }
                    }
                    return append_if_or_label_body_preserving_scope(alloc, stmts, std::mem::take(&mut s.yes));
                }
                // We have to keep the "no" branch
            } else {
                // The test is falsy
                if !should_keep_stmt_in_dead_control_flow(alloc, &mut s.yes) {
                    // We can drop the "yes" branch
                    if side_effects == CouldHaveSideEffects {
                        // Keep the condition if it could have side effects (but is still known to be falsy)
                        let test_loc = s.test.loc;
                        if let Some(test) = helpers.simplify_unused_expr(alloc, s.test.take(), unsupported) {
                            stmts.push(alloc, expr_stmt(test_loc, test));
                        }
                    }
                    let Some(no) = s.no_or_nil.take() else { return stmts };
                    return append_if_or_label_body_preserving_scope(alloc, stmts, no);
                }
                // We have to keep the "yes" branch
            }
            // Use "1" and "0" instead of "true" and "false" to be shorter
            if side_effects == NoSideEffects {
                s.test.data = E::ENumber(ENumber { value: if boolean { 1.0 } else { 0.0 } });
            }
        }

        let mut expr = None;
        let branch = &mut *s;
        if let S::SExpr(yes) = &mut branch.yes.data {
            // "yes" is an expression
            if branch.no_or_nil.is_none() {
                expr = Some(match &mut branch.test.data {
                    E::EUnary(unary) if unary.op == UnOpNot => {
                        // "if (!a) b();" => "a || b();"
                        join_with_left_associative_op(alloc, BinOpLogicalOr, unary.value.take(), yes.value.take())
                    }
                    _ => {
                        // "if (a) b();" => "a && b();"
                        join_with_left_associative_op(alloc, BinOpLogicalAnd, branch.test.take(), yes.value.take())
                    }
                });
            } else if let Some(Stmt { data: S::SExpr(no), .. }) = &mut branch.no_or_nil {
                // "if (a) b(); else c();" => "a ? b() : c();"
                expr = Some(helpers.mangle_if_expr(
                    alloc,
                    loc,
                    EIf { test: branch.test.take(), yes: yes.value.take(), no: no.value.take() },
                    unsupported,
                ));
            }
        } else if matches!(branch.yes.data, S::SEmpty(_)) {
            // "yes" is missing
            if branch.no_or_nil.is_none() {
                // "yes" and "no" are both missing
                if helpers.expr_can_be_removed_if_unused(&branch.test) {
                    // "if (1) {}" => ""
                    return stmts;
                }
                // "if (a) {}" => "a;"
                expr = Some(branch.test.take());
            } else if let Some(Stmt { data: S::SExpr(no), .. }) = &mut branch.no_or_nil {
                expr = Some(match &mut branch.test.data {
                    E::EUnary(unary) if unary.op == UnOpNot => {
                        // "if (!a) {} else b();" => "a && b();"
                        join_with_left_associative_op(alloc, BinOpLogicalAnd, unary.value.take(), no.value.take())
                    }
                    _ => {
                        // "if (a) {} else b();" => "a || b();"
                        join_with_left_associative_op(alloc, BinOpLogicalOr, branch.test.take(), no.value.take())
                    }
                });
            } else {
                // "yes" is missing and "no" is not missing (and is not an expression)
                branch.test = match &mut branch.test.data {
                    E::EUnary(unary) if unary.op == UnOpNot => {
                        // "if (!a) {} else throw b;" => "if (a) throw b;"
                        unary.value.take()
                    }
                    _ => {
                        // "if (a) {} else throw b;" => "if (!a) throw b;"
                        not(alloc, branch.test.take())
                    }
                };
                branch.yes = branch.no_or_nil.take().unwrap();
            }
        } else {
            // "yes" is not missing (and is not an expression)
            if let Some(no) = &mut branch.no_or_nil {
                // "yes" is not missing (and is not an expression) and "no" is not missing
                if let E::EUnary(unary) = &mut branch.test.data {
                    if unary.op == UnOpNot {
                        // "if (!a) return b; else return c;" => "if (a) return c; else return b;"
                        branch.test = unary.value.take();
                        std::mem::swap(&mut branch.yes, no);
                    }
                }
            } else {
                // "no" is missing
                if let S::SIf(s2) = &mut branch.yes.data {
                    if s2.no_or_nil.is_none() {
                        // "if (a) if (b) return c;" => "if (a && b) return c;"
                        branch.test =
                            join_with_left_associative_op(alloc, BinOpLogicalAnd, branch.test.take(), s2.test.take());
                        branch.yes = std::mem::take(&mut s2.yes);
                    }
                }
            }
        }

        // Return an expression if we replaced the if statement with an expression above
        if let Some(expr) = expr {
            // Note: Go may temporarily leave a nil expression in this statement.
            let value = helpers.simplify_unused_expr(alloc, expr, unsupported).unwrap_or_default();
            stmts.push(alloc, expr_stmt(loc, value));
        } else {
            stmts.push(alloc, Stmt { loc, data: S::SIf(s) });
        }
        stmts
    }

    pub(super) fn keep_expr_symbol_name(&mut self, value: Expr<'a>, name: &[u8]) -> Expr<'a> {
        let loc = value.loc;
        let name =
            Expr {
                loc,
                data: E::EString(self.alloc.new_box(EString {
                    value: self.alloc.slice(&helpers::string_to_utf16(name)),
                    ..Default::default()
                })),
            };
        let mut value = self.call_runtime(loc, "__name", self.alloc.vec_from_iter([value, name]));

        // Make sure tree shaking removes this if the function is never used
        let E::ECall(call) = &mut value.data else { unreachable!() };
        call.can_be_unwrapped_if_unused = true;
        value
    }

    pub(super) fn keep_class_or_fn_symbol_name(&mut self, loc: Loc, expr: Expr<'a>, name: &[u8]) -> Stmt<'a> {
        let name =
            Expr {
                loc,
                data: E::EString(self.alloc.new_box(EString {
                    value: self.alloc.slice(&helpers::string_to_utf16(name)),
                    ..Default::default()
                })),
            };
        let value = self.call_runtime(loc, "__name", self.alloc.vec_from_iter([expr, name]));
        Stmt {
            loc,
            data: S::SExpr(
                self.alloc.new_box(SExpr { value, is_from_class_or_fn_that_can_be_removed_if_unused: true }),
            ),
        }
    }
}

#[test]
fn substitute_deep_property_chain() {
    const DEPTH: usize = 50_000;
    let source = test_util::source_for_test("");
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let cfg = config::Options::default();
    let lexer = js_lexer::new_lexer(log.clone(), &source, cfg.ts).unwrap();
    let mut p = new_parser(alloc, log, &source, lexer, options_from_config(&cfg));
    let r = p.new_symbol(ast::SymbolOther, b"x");

    for use_x in [true, false] {
        let mut expr = if use_x {
            p.record_usage(r);
            Expr {
                data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref: r, ..Default::default() })),
                ..Default::default()
            }
        } else {
            Expr { data: E::ENull(ENull), ..Default::default() }
        };
        for _ in 0..DEPTH {
            expr = Expr {
                data: E::EDot(alloc.new_box(EDot { target: expr, name: "y", ..Default::default() })),
                ..Default::default()
            };
        }
        let mut replacement = Expr { data: E::ENumber(ENumber { value: 123.0 }), ..Default::default() };
        let status = p.substitute_single_use_symbol_in_expr(&mut expr, r, &mut replacement, true);
        // Note: Take apart the result iteratively too, so dropping the test input
        // on a heap build doesn't itself exhaust the native stack.
        for _ in 0..DEPTH {
            let E::EDot(mut e) = expr.data else { panic!("lost property access") };
            expr = e.target.take();
        }
        assert!(status == if use_x { SubstituteStatus::Success } else { SubstituteStatus::Continue });
        assert_eq!(p.symbols[r.inner_index as usize].use_count_estimate, 0);
        assert_eq!(use_x, matches!(expr.data, E::ENumber(ENumber { value: 123.0 })));
        assert_eq!(!use_x, matches!(expr.data, E::ENull(_)));
    }
}
