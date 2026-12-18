//! Switch minification, expression helpers and class visiting (js_parser.go:11612–12548).
use super::js_parser_stmts::GenerateTempRefArg::*;
use super::js_parser_visit_expr::ExprIn;
use super::js_parser_visit_stmts::*;
use super::*;
use js_ast::*;

impl<'a> Parser<'a> {
    pub(super) fn minify_switch_stmt(
        &mut self,
        loc: Loc,
        mut s: arena::Box<'a, SSwitch<'a>>,
        mut stmts: arena::Vec<'a, Stmt<'a>>,
    ) -> arena::Vec<'a, Stmt<'a>> {
        let alloc = self.alloc;
        // Trim empty cases before a trailing default clause
        if s.cases.last().is_some_and(|c| c.value_or_nil.is_none()) {
            let mut i = s.cases.len() - 1;
            // "switch (x) { case 0: default: y() }" => "switch (x) { default: y() }"
            while i > 0
                && s.cases[i - 1].body.is_empty()
                && s.cases[i - 1].value_or_nil.as_ref().is_some_and(|v| is_primitive_literal(&v.data))
            {
                i -= 1;
            }
            let default_case = s.cases.pop().unwrap();
            s.cases.truncate(i);
            s.cases.push(alloc, default_case);
        }

        // Attempt to partially-evaluate statically-determined switch statements
        if is_primitive_literal(&s.test.data) {
            let mut all_cases_are_primitives = true;
            let mut default_index = None;

            // Pass 1: Check for primitives and find the "default" case
            for (i, c) in s.cases.iter().enumerate() {
                if let Some(v) = &c.value_or_nil {
                    if !is_primitive_literal(&v.data) {
                        all_cases_are_primitives = false;
                    }
                } else {
                    default_index = Some(i);
                }
            }

            // To simplify analysis, only continue when all cases are primitives
            if all_cases_are_primitives {
                // Find the case that compares equal and will be taken
                let taken_index = s
                    .cases
                    .iter()
                    .position(|c| {
                        c.value_or_nil.as_ref().is_some_and(|v| {
                            check_equality_if_no_side_effects(&s.test.data, &v.data, StrictEquality) == Some(true)
                        })
                    })
                    .or(default_index);

                // Partially evaluate the cases
                if let Some(taken_index) = taken_index {
                    let mut is_fall_through = false;
                    let mut live_index = 0;
                    let mut end = 0;
                    for i in 0..s.cases.len() {
                        let c = std::mem::take(&mut s.cases[i]);
                        let is_taken = i == taken_index;
                        if is_taken {
                            live_index = end;
                        }
                        // Note: Check before moving the body to its new owner.
                        let fall_through = (is_taken || is_fall_through) && case_body_could_have_fall_through(&c.body);
                        if is_fall_through {
                            s.cases[live_index].body.extend(alloc, c.body);
                        } else if is_taken || !c.body.is_empty() {
                            s.cases[end] = c;
                            end += 1;
                        }
                        is_fall_through = fall_through;
                    }
                    s.cases.truncate(end);
                }
            }
        }

        let is_unbound = |r| (self.ast_helpers)(&self.symbols, r);
        let ast_helpers = make_helper_context(&is_unbound);

        // Handle empty switch statements
        if s.cases.is_empty() {
            if ast_helpers.expr_can_be_removed_if_unused(&s.test) {
                // Remove everything
                return stmts;
            }
            // Just keep the test expression
            stmts.push(
                alloc,
                Stmt {
                    loc: s.test.loc,
                    data: S::SExpr(alloc.new_box(SExpr { value: s.test.take(), ..Default::default() })),
                },
            );
            return stmts;
        }

        // Handle a switch statement containing only a "default" clause
        if let [c] = &s.cases[..] {
            if c.value_or_nil.is_none() && ast_helpers.expr_can_be_removed_if_unused(&s.test) {
                if let Some(body) = try_to_inline_case_body(s.body_loc, &c.body, s.close_brace_loc) {
                    stmts.extend(alloc, body.into_stmts(alloc, s.cases.pop().unwrap().body));
                    return stmts;
                }
            }
        }

        // Try to turn this into an if-else statement
        let yes_index = match &s.cases[..] {
            [yes] if yes.value_or_nil.is_some() => Some(0),
            // "switch (x) { case y: a(); break; default: b() }"
            [yes, no]
                if yes.value_or_nil.is_some()
                    && !case_body_could_have_fall_through(&yes.body)
                    && no.value_or_nil.is_none() =>
            {
                Some(0)
            }
            // "switch (x) { default: a(); break; case y: b() }"
            [no, yes]
                if no.value_or_nil.is_none()
                    && !case_body_could_have_fall_through(&no.body)
                    && yes.value_or_nil.is_some() =>
            {
                Some(1)
            }
            _ => None,
        };
        if let Some(i) = yes_index {
            if let Some(yes_body) = try_to_inline_case_body(s.body_loc, &s.cases[i].body, s.close_brace_loc) {
                let no_stmts = s.cases.get(1 - i).map_or(&[][..], |c| &c.body[..]);
                if let Some(no_body) = try_to_inline_case_body(s.body_loc, no_stmts, s.close_brace_loc) {
                    let yes_case = s.cases.remove(i);
                    let no_case = s.cases.pop().unwrap_or_default();
                    let yes_body = yes_body.into_stmts(alloc, yes_case.body);
                    let no_body = no_body.into_stmts(alloc, no_case.body);
                    let mut if_else = SIf {
                        yes: stmts_to_single_stmt(alloc, yes_case.loc, yes_body, Loc::default()),
                        ..Default::default()
                    };
                    let value = yes_case.value_or_nil.unwrap();
                    if_else.test.loc = s.test.loc;
                    if_else.test.data = if let Some(value) =
                        check_equality_if_no_side_effects(&s.test.data, &value.data, StrictEquality)
                    {
                        E::EBoolean(EBoolean { value })
                    } else {
                        E::EBinary(alloc.new_box(EBinary {
                            op: BinOpStrictEq,
                            left: s.test.take(),
                            right: value,
                            ..Default::default()
                        }))
                    };
                    if !no_body.is_empty() {
                        if_else.no_or_nil = Some(stmts_to_single_stmt(alloc, no_case.loc, no_body, Loc::default()));
                    }
                    return self.mangle_if(stmts, loc, alloc.new_box(if_else));
                }
            }
        }

        stmts.push(alloc, Stmt { loc, data: S::SSwitch(s) });
        stmts
    }
}

// Note: Go can keep slices into the original switch while checking both cases.
// Defer taking the bodies out until we know both cases can be inlined.
struct InlineCaseBody {
    depth: usize,
    keep: usize,
    scope: Option<(Loc, Loc)>,
}

fn try_to_inline_case_body(
    mut open_brace_loc: Loc,
    mut stmts: &[Stmt<'_>],
    mut close_brace_loc: Loc,
) -> Option<InlineCaseBody> {
    let mut depth = 0;
    while let [Stmt { loc, data: S::SBlock(block) }] = stmts {
        depth += 1;
        open_brace_loc = *loc;
        stmts = &block.stmts;
        close_brace_loc = block.close_brace_loc;
    }

    let mut cares_about_scope = false;
    let mut keep = stmts.len();
    for (i, stmt) in stmts.iter().enumerate() {
        match &stmt.data {
            S::SEmpty(_)
            | S::SDirective(_)
            | S::SComment(_)
            | S::SExpr(_)
            | S::SDebugger(_)
            | S::SContinue(_)
            | S::SReturn(_)
            | S::SThrow(_) => {
                // These can all be inlined outside of the switch without problems
                continue;
            }
            S::SLocal(s) => {
                if s.kind != LocalVar {
                    cares_about_scope = true;
                }
            }
            S::SBreak(s) => {
                if s.label.is_some() {
                    // The break label could target this switch, but we don't know whether that's the case or not here
                    return None;
                }

                // An unlabeled "break" inside a switch breaks out of the case
                keep = i;
                break;
            }
            // Assume anything else can't be inlined
            _ => return None,
        }
    }
    Some(InlineCaseBody { depth, keep, scope: cares_about_scope.then_some((open_brace_loc, close_brace_loc)) })
}

impl InlineCaseBody {
    fn into_stmts<'a>(self, alloc: Alloc<'a>, mut stmts: arena::Vec<'a, Stmt<'a>>) -> arena::Vec<'a, Stmt<'a>> {
        for _ in 0..self.depth {
            let S::SBlock(block) = stmts.pop().unwrap().data else { unreachable!() };
            stmts = block.into_inner().stmts;
        }
        stmts.truncate(self.keep);
        // If we still need a scope, wrap the result in a block
        if let Some((loc, close_brace_loc)) = self.scope {
            return alloc
                .vec_from_iter([Stmt { loc, data: S::SBlock(alloc.new_box(SBlock { stmts, close_brace_loc })) }]);
        }
        stmts
    }
}

pub(super) fn is_unsightly_primitive(data: &E<'_>) -> bool {
    matches!(data, E::EBoolean(_) | E::ENull(_) | E::EUndefined(_) | E::ENumber(_) | E::EBigInt(_) | E::EString(_))
}

// If we encounter a variable initializer that could possibly trigger access to
// a constant declared later on, then we need to end the const local prefix.
// We want to avoid situations like this:
//
//   const x = y; // This is supposed to throw due to TDZ
//   const y = 1;
//
// or this:
//
//   const x = 1;
//   const y = foo(); // This is supposed to throw due to TDZ
//   const z = 2;
//   const foo = () => z;
//
// But a situation like this is ok:
//
//   const x = 1;
//   const y = [() => x + z];
//   const z = 2;
pub(super) fn is_safe_for_const_local_prefix(expr: &Expr<'_>) -> bool {
    // Note: Walk nested arrays without recursing on the Rust stack.
    let mut pending = Vec::new();
    let mut items = std::slice::from_ref(expr);
    loop {
        while let Some((expr, rest)) = items.split_first() {
            items = rest;
            match &expr.data {
                E::EMissing(_) | E::EString(_) | E::ERegExp(_) | E::EBigInt(_) | E::EFunction(_) | E::EArrow(_) => {}
                E::EArray(e) => {
                    if !items.is_empty() {
                        pending.push(items);
                    }
                    items = &e.items;
                }
                // For now just allow "{}" and forbid everything else
                E::EObject(e) if e.properties.is_empty() => {}
                _ => return false,
            }
        }
        let Some(rest) = pending.pop() else { return true };
        items = rest;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RelocateVarsMode {
    Normal,
    ForInOrForOf,
}

impl<'a> Parser<'a> {
    // If we are currently in a hoisted child of the module scope, relocate these
    // declarations to the top level and return an equivalent assignment statement.
    // Make sure to check that the declaration kind is "var" before calling this.
    // And make sure to check that the returned statement is not the zero value.
    //
    // This is done to make it easier to traverse top-level declarations in the linker
    // during bundling. Now it is sufficient to just scan the top-level statements
    // instead of having to traverse recursively into the statement tree.
    pub(super) fn maybe_relocate_vars_to_top_level(
        &mut self,
        decls: &mut arena::Vec<'a, Decl<'a>>,
        mode: RelocateVarsMode,
    ) -> Option<Option<Stmt<'a>>> {
        // Only do this when bundling, and not when the scope is already top-level
        if self.options.mode != config::ModeBundle
            || (self.current_scope == self.module_scope && self.single_stmt_depth == 0)
        {
            return None;
        }

        // Only do this if we're not inside a function
        let mut scope = self.current_scope;
        while !self.scopes[scope].kind.stops_hoisting() {
            scope = self.scopes[scope].parent.unwrap();
        }
        if scope != self.module_scope {
            return None;
        }

        // Convert the declarations to assignments
        let alloc = self.alloc;
        let mut wrap_identifier = |loc, r#ref| {
            self.relocated_top_level_vars.push(ast::LocRef { loc, r#ref });
            self.record_usage(r#ref);
            Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref, ..Default::default() })) }
        };
        let mut value = None;
        for decl in std::mem::take(decls) {
            let binding = convert_binding_to_expr(alloc, decl.binding, &mut Some(&mut wrap_identifier));
            if let Some(initializer) = decl.value_or_nil {
                value = join_with_comma(alloc, value, Some(assign(alloc, binding, initializer)));
            } else if mode == RelocateVarsMode::ForInOrForOf {
                value = join_with_comma(alloc, value, Some(binding));
            }
        }
        // If none of the variables had any initializers, just remove the declarations
        Some(
            value.map(|value| Stmt {
                loc: value.loc,
                data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })),
            }),
        )
    }
}

// Note: markExprAsParenthesized is already ported in js_parser_helpers.rs.
impl<'a> Parser<'a> {
    pub(super) fn maybe_transpose_if_expr_chain(
        &mut self,
        mut expr: Expr<'a>,
        mut visit: impl FnMut(&mut Self, Expr<'a>) -> Expr<'a>,
    ) -> Expr<'a> {
        // Note: Use an explicit stack for both arms of a deeply nested conditional.
        let mut pending = Vec::new();
        let mut current = &mut expr;
        loop {
            if let E::EIf(ref mut e) = current.data {
                let e = &mut **e;
                pending.push(&mut e.no);
                current = &mut e.yes;
            } else {
                *current = visit(self, current.take());
                let Some(next) = pending.pop() else { break };
                current = next;
            }
        }
        expr
    }

    pub(super) fn maybe_inline_iife(&self, loc: Loc, e: &mut ECall<'a>) -> Option<Expr<'a>> {
        if !e.args.is_empty() {
            return None;
        }

        // Note: Do not inline async arrow functions as they are not IIFEs. In
        // particular, they are not necessarily invoked immediately, and any
        // exceptions involved in their evaluation will be swallowed without
        // bubbling up to the surrounding context.
        if let E::EArrow(arrow) = &mut e.target.data {
            if arrow.args.is_empty() && !arrow.is_async {
                let stmts = &mut arrow.body.block.stmts;

                // "(() => {})()" => "void 0"
                if stmts.is_empty() {
                    return Some(Expr { loc, data: E::EUndefined(EUndefined) });
                }

                if let [stmt] = &mut stmts[..] {
                    // Be careful about "/* @__PURE__ */" comments:
                    //
                    //   OK:  "(() => x)()"                 => "x"
                    //   BAD: "/* @__PURE__ */ (() => x)()" => "x"
                    //
                    // The comment indicates that the function body is eligible for
                    // dead code elimination. Since we don't have a direct AST node
                    // for that, we can't currently unwrap that and preserve the
                    // intent. So if it does have a pure comment, only remove it if
                    // the value itself is already pure.
                    // Note: Check before taking the value so failure leaves the call
                    // untouched. "void x" is removable exactly when "x" is.
                    let can_inline = |value: &Expr| {
                        !e.can_be_unwrapped_if_unused
                            || make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r))
                                .expr_can_be_removed_if_unused(value)
                    };
                    match &mut stmt.data {
                        // "(() => { return })()" => "void 0"
                        // "(() => { return 123 })()" => "123"
                        S::SReturn(s) if s.value_or_nil.as_ref().is_none_or(can_inline) => {
                            return Some(
                                s.value_or_nil
                                    .take()
                                    .unwrap_or(Expr { loc: Loc::default(), data: E::EUndefined(EUndefined) }),
                            );
                        }
                        // "(() => { x })()" => "void x"
                        S::SExpr(s) if can_inline(&s.value) => {
                            return Some(Expr {
                                loc: s.value.loc,
                                data: E::EUnary(self.alloc.new_box(EUnary {
                                    op: UnOpVoid,
                                    value: s.value.take(),
                                    ..Default::default()
                                })),
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
        None
    }

    pub(super) fn iife_can_be_removed_if_unused(&self, args: &[Arg<'a>], body: &FnBody<'a>) -> bool {
        let is_unbound = |r| (self.ast_helpers)(&self.symbols, r);
        let ast_helpers = make_helper_context(&is_unbound);
        for arg in args {
            if arg.default_or_nil.as_ref().is_some_and(|value| !ast_helpers.expr_can_be_removed_if_unused(value)) {
                // The default value has a side effect
                return false;
            }

            if !matches!(arg.binding.data, B::BIdentifier(_)) {
                // Destructuring is a side effect (due to property access)
                return false;
            }
        }

        // Check whether any statements have side effects or not. Consider return
        // statements as not having side effects because if the IIFE can be removed
        // then we know the return value is unused, so we know that returning the
        // value has no side effects.
        ast_helpers.stmts_can_be_removed_if_unused(&body.block.stmts, RETURN_CAN_BE_REMOVED_IF_UNUSED)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureValueMode {
    ValueDefinitelyNotMutated,
    ValueCouldBeMutated,
}

// Note: The two Go closures share a value and temporary reference. Keep their
// state together and pass the parser on each use, so callers can keep visiting
// other nodes between calls to value() and wrap().
pub(super) struct CapturedValue<'a> {
    loc: Loc,
    value: Expr<'a>,
    mode: CaptureValueMode,
    count: usize,
    temp_ref: Ref,
    in_args: bool,
}

impl<'a> Parser<'a> {
    // This is a helper function to use when you need to capture a value that may
    // have side effects so you can use it multiple times. It guarantees that the
    // side effects take place exactly once.
    //
    // Example usage:
    //
    //   // "value" => "value + value"
    //   // "value()" => "(_a = value(), _a + _a)"
    //   let mut captured = p.capture_value_with_possible_side_effects(loc, 2, value, mode);
    //   let left = captured.value(p);
    //   let right = captured.value(p);
    //   captured.wrap(p.alloc, Some(Expr { loc, data: E::EBinary(p.alloc.new_box(EBinary {
    //       op: BinOpAdd, left, right, ..Default::default()
    //   })) }))
    //
    // This returns a function for generating references instead of a raw reference
    // because AST nodes are supposed to be unique in memory, not aliases of other
    // AST nodes. That way you can mutate one during lowering without having to
    // worry about messing up other nodes.
    pub(super) fn capture_value_with_possible_side_effects(
        &self,
        loc: Loc,               // The location to use for the generated references
        count: usize,           // The expected number of references to generate
        value: Expr<'a>,        // The value that might have side effects
        mode: CaptureValueMode, // Say if "value" might be mutated and must be captured
    ) -> CapturedValue<'a> {
        // Note: Choose the wrapper at capture time, even if the caller never
        // requests a reference before calling wrap().
        let in_args = match &value.data {
            E::ENull(_)
            | E::EUndefined(_)
            | E::EThis(_)
            | E::EBoolean(_)
            | E::ENumber(_)
            | E::EBigInt(_)
            | E::EString(_)
            | E::EPrivateIdentifier(_) => false,
            E::EIdentifier(_) if mode == CaptureValueMode::ValueDefinitelyNotMutated => false,
            _ => count >= 2 && self.scopes[self.current_scope].kind == ScopeFunctionArgs,
        };
        CapturedValue { loc, value, mode, count, temp_ref: ast::INVALID_REF, in_args }
    }
}

impl<'a> CapturedValue<'a> {
    // Generates reference expressions "_a"
    pub(super) fn value(&mut self, p: &mut Parser<'a>) -> Expr<'a> {
        self.value_impl(p, true)
    }

    // Note: Lowering always calls wrap(Some(...)). Move the first use into
    // its assignment to avoid recursively cloning a growing chain of nodes.
    pub(super) fn value_for_wrap(&mut self, p: &mut Parser<'a>) -> Expr<'a> {
        self.value_impl(p, false)
    }

    fn value_impl(&mut self, p: &mut Parser<'a>, keep_original: bool) -> Expr<'a> {
        use arena::CloneIn;
        let alloc = p.alloc;
        let loc = self.loc;

        // Referencing certain expressions more than once has no side effects, so we
        // can just create them inline without capturing them in a temporary variable
        let data = match &self.value.data {
            E::ENull(_) => E::ENull(ENull),
            E::EUndefined(_) => E::EUndefined(EUndefined),
            E::EThis(_) => E::EThis(EThis),
            E::EBoolean(e) => E::EBoolean(*e),
            E::ENumber(e) => E::ENumber(*e),
            E::EBigInt(e) => E::EBigInt(alloc.new_box(EBigInt { value: e.value })),
            E::EString(e) => E::EString(alloc.new_box(EString { value: e.value, ..Default::default() })),
            E::EPrivateIdentifier(e) => E::EPrivateIdentifier(alloc.new_box(EPrivateIdentifier { r#ref: e.r#ref })),
            E::EIdentifier(e) if self.mode == CaptureValueMode::ValueDefinitelyNotMutated => {
                // Make sure we record this usage in the usage count so that duplicating
                // a single-use reference means it's no longer considered a single-use
                // reference. Otherwise the single-use reference inlining code may
                // incorrectly inline the initializer into the first reference, leaving
                // the second reference without a definition.
                p.record_usage(e.r#ref);
                E::EIdentifier(alloc.new_box(EIdentifier { r#ref: e.r#ref, ..Default::default() }))
            }
            _ => {
                // We don't need to worry about side effects if the value won't be used
                // multiple times. This special case lets us avoid generating a temporary
                // reference.
                if self.count < 2 {
                    // Note: The original is also available to wrap(None).
                    return if keep_original { self.value.clone_in(alloc) } else { self.value.take() };
                }

                // Otherwise, fall back to generating a temporary reference
                let first = self.temp_ref == ast::INVALID_REF;
                if first {
                    // If we're in a function argument scope, then we won't be able to generate
                    // symbols in this scope to store stuff, since there's nowhere to put the
                    // variable declaration. We don't want to put the variable declaration
                    // outside the function since some code in the argument list may cause the
                    // function to be reentrant, and we can't put the variable declaration in
                    // the function body since that's not accessible by the argument list.
                    //
                    // Instead, we use an immediately-invoked arrow function to create a new
                    // symbol inline by introducing a new scope. Make sure to only use it for
                    // symbol declaration and still initialize the variable inline to preserve
                    // side effect order.
                    self.temp_ref =
                        p.generate_temp_ref(if self.in_args { TempRefNoDeclare } else { TempRefNeedsDeclare }, b"");
                }
                p.record_usage(self.temp_ref);
                let id = Expr {
                    loc,
                    data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref: self.temp_ref, ..Default::default() })),
                };
                if first {
                    // Assign inline so the order of side effects remains the same
                    // Note: Go also retains the original for wrap(None).
                    return assign(
                        alloc,
                        id,
                        if keep_original { self.value.clone_in(alloc) } else { self.value.take() },
                    );
                }
                return id;
            }
        };
        Expr { loc, data }
    }

    // Call this on the final expression
    pub(super) fn wrap(self, alloc: Alloc<'a>, expr: Option<Expr<'a>>) -> Expr<'a> {
        // Make sure side effects still happen if no expression was generated
        let Some(expr) = expr else { return self.value };
        if !self.in_args {
            return expr;
        }
        // Generate a new variable using an arrow function to avoid messing with "this"
        let loc = self.loc;
        let args = alloc.vec_from_iter([Arg {
            binding: Binding { loc, data: B::BIdentifier(BIdentifier { r#ref: self.temp_ref }) },
            ..Default::default()
        }]);
        let stmts =
            alloc.vec_from_iter([Stmt { loc, data: S::SReturn(alloc.new_box(SReturn { value_or_nil: Some(expr) })) }]);
        let target = Expr {
            loc,
            data: E::EArrow(alloc.new_box(EArrow {
                args,
                prefer_expr: true,
                body: FnBody { loc, block: SBlock { stmts, ..Default::default() } },
                ..Default::default()
            })),
        };
        Expr { loc, data: E::ECall(alloc.new_box(ECall { target, ..Default::default() })) }
    }
}

impl<'a> Parser<'a> {
    pub(super) fn visit_decorators(&mut self, decorators: &mut [Decorator<'a>], decorator_scope: ScopeId) {
        if !decorators.is_empty() {
            // Decorators cause us to temporarily revert to the scope that encloses the
            // class declaration, since that's where the generated code for decorators
            // will be inserted. I believe this currently only matters for parameter
            // decorators, where the scope should not be within the argument list.
            let old_scope = self.current_scope;
            self.current_scope = decorator_scope;

            for decorator in decorators {
                decorator.value = self.visit_expr(decorator.value.take());
            }

            // Avoid "popScope" because this decorator scope is not hierarchical
            self.current_scope = old_scope;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct VisitClassResult {
    pub(super) body_scope: ScopeId,
    pub(super) inner_class_name_ref: Ref,
    pub(super) super_ctor_ref: Ref,

    // If true, the class was determined to be safe to remove if the class is
    // never used (i.e. the class definition is side-effect free). This is
    // determined after visiting but before lowering since lowering may generate
    // class mutations that cannot be automatically analyzed as side-effect free.
    pub(super) can_be_removed_if_unused: bool,
}

impl<'a> Parser<'a> {
    pub(super) fn visit_class(
        &mut self,
        name_scope_loc: Loc,
        class: &mut Class<'a>,
        default_name_ref: Ref,
        mut name_to_keep: &'a [u8],
    ) -> VisitClassResult {
        let alloc = self.alloc;
        let mut result = VisitClassResult {
            body_scope: NO_SCOPE,
            inner_class_name_ref: ast::INVALID_REF,
            super_ctor_ref: ast::INVALID_REF,
            can_be_removed_if_unused: false,
        };
        self.visit_decorators(&mut class.decorators, self.current_scope);

        if let Some(name) = class.name {
            self.record_declared_symbol(name.r#ref);
            if self.options.keep_names {
                name_to_keep = self.symbols[name.r#ref.inner_index as usize].original_name;
            }
        }

        // Replace "this" with a reference to the class inside static field
        // initializers if static fields are being lowered, since that relocates the
        // field initializers outside of the class body and "this" will no longer
        // reference the same thing.
        let mut class_lowering_info = self.compute_class_lowering_info(class);
        let mut recompute_class_lowering_info = false;

        // Sometimes we need to lower private members even though they are supported.
        // This flags them for lowering so that we lower references to them as we
        // traverse the class body.
        //
        // We don't need to worry about possible references to the class shadowing
        // symbol inside the class body changing our decision to lower private members
        // later on because that shouldn't be possible.
        if class_lowering_info.lower_all_static_fields {
            for prop in &class.properties {
                // We need to lower all private members if fields of that type are lowered,
                // not just private fields (methods and accessors too):
                //
                //   class Foo {
                //     get #foo() {}
                //     static bar = new Foo().#foo
                //   }
                //
                // We can't transform that to this:
                //
                //   class Foo {
                //     get #foo() {}
                //   }
                //   Foo.bar = new Foo().#foo;
                //
                // The private getter must be lowered too.
                if let E::EPrivateIdentifier(private) = &prop.key.data {
                    self.symbols[private.r#ref.inner_index as usize].flags |= ast::PRIVATE_SYMBOL_MUST_BE_LOWERED;
                    recompute_class_lowering_info = true;
                }
            }
        }

        // Conservatively lower all private names that have been used in a private
        // brand check anywhere in the file. See the comment on this map for details.
        if !self.lower_all_of_these_private_names.is_empty() {
            for prop in &class.properties {
                if let E::EPrivateIdentifier(private) = &prop.key.data {
                    let symbol = &mut self.symbols[private.r#ref.inner_index as usize];
                    if self.lower_all_of_these_private_names.get(symbol.original_name) == Some(&true) {
                        symbol.flags |= ast::PRIVATE_SYMBOL_MUST_BE_LOWERED;
                        recompute_class_lowering_info = true;
                    }
                }
            }
        }

        // If we changed private symbol lowering decisions, then recompute class
        // lowering info because that may have changed other decisions too
        if recompute_class_lowering_info {
            class_lowering_info = self.compute_class_lowering_info(class);
        }

        self.push_scope_for_visit_pass(ScopeClassName, name_scope_loc);
        let old_enclosing_class_keyword = self.enclosing_class_keyword;
        self.enclosing_class_keyword = class.class_keyword;
        self.scopes.recursive_set_strict_mode(self.current_scope, ImplicitStrictModeClass);
        if let Some(name) = class.name {
            self.validate_declared_symbol_name(name.loc, self.symbols[name.r#ref.inner_index as usize].original_name);
        }

        // Create the "__super" symbol if necessary. This will cause us to replace
        // all "super()" call expressions with a call to this symbol, which will
        // then be inserted into the "constructor" method.
        if class_lowering_info.shim_super_ctor_calls {
            result.super_ctor_ref = self.new_symbol(ast::SymbolOther, b"__super");
            self.scopes[self.current_scope].generated.push(result.super_ctor_ref);
            self.record_declared_symbol(result.super_ctor_ref);
        }
        let old_super_ctor_ref = self.super_ctor_ref;
        self.super_ctor_ref = result.super_ctor_ref;

        // Insert an immutable inner name that spans the whole class to match
        // JavaScript's semantics specifically the "CreateImmutableBinding" here:
        // https://262.ecma-international.org/6.0/#sec-runtime-semantics-classdefinitionevaluation
        // The class body (and extends clause) "captures" the original value of the
        // class name. This matters for class statements because the symbol can be
        // re-assigned to something else later. The captured values must be the
        // original value of the name, not the re-assigned value. Use "const" for
        // this symbol to match JavaScript run-time semantics. You are not allowed
        // to assign to this symbol (it throws a TypeError).
        if let Some(class_name) = class.name {
            let name = self.symbols[class_name.r#ref.inner_index as usize].original_name;
            result.inner_class_name_ref = self.new_symbol(ast::SymbolConst, alloc.slice(&[b"_", name].concat()));
            self.scopes[self.current_scope]
                .members
                .insert(name, ScopeMember { loc: class_name.loc, r#ref: result.inner_class_name_ref });
        } else {
            let mut name: &[u8] = b"_this";
            if default_name_ref != ast::INVALID_REF {
                name = alloc.slice(format!("_{}_default", self.source.identifier_name).as_bytes());
            }
            result.inner_class_name_ref = self.new_symbol(ast::SymbolConst, name);
        }
        self.record_declared_symbol(result.inner_class_name_ref);

        if let Some(extends) = &mut class.extends_or_nil {
            *extends = self.visit_expr(extends.take());
        }

        // A scope is needed for private identifiers
        self.push_scope_for_visit_pass(ScopeClassBody, class.body_loc);
        result.body_scope = self.current_scope;

        for property in &mut class.properties {
            if property.kind == PropertyClassStaticBlock {
                let old_fn_or_arrow_data = std::mem::take(&mut self.fn_or_arrow_data_visit);
                let old_fn_only_data_visit = std::mem::take(&mut self.fn_only_data_visit);

                self.fn_only_data_visit = FnOnlyDataVisit {
                    is_this_nested: true,
                    is_new_target_allowed: true,
                    is_in_static_class_context: true,
                    inner_class_name_ref: Some(result.inner_class_name_ref),
                    ..Default::default()
                };

                if class_lowering_info.lower_all_static_fields {
                    // Need to lower "this" and "super" since they won't be valid outside the class body
                    self.fn_only_data_visit.should_replace_this_with_inner_class_name_ref = true;
                    self.fn_or_arrow_data_visit.should_lower_super_property_access = true;
                }

                let block = property.class_static_block.as_mut().unwrap();
                self.push_scope_for_visit_pass(ScopeClassStaticInit, block.loc);

                // Make it an error to use "arguments" in a static class block
                self.scopes[self.current_scope].forbid_arguments = true;

                block.block.stmts = self.visit_stmts(std::mem::take(&mut block.block.stmts), StmtsKind::FnBody);
                self.pop_scope();

                self.fn_or_arrow_data_visit = old_fn_or_arrow_data;
                self.fn_only_data_visit = old_fn_only_data_visit;
                continue;
            }

            self.visit_decorators(&mut property.decorators, result.body_scope);

            // Visit the property key
            if let E::EPrivateIdentifier(private) = &property.key.data {
                // Special-case private identifiers here
                self.record_declared_symbol(private.r#ref);
            } else {
                // It's forbidden to reference the class name in a computed key
                if property.flags.has(PROPERTY_IS_COMPUTED) && class.name.is_some() {
                    self.symbols[result.inner_class_name_ref.inner_index as usize].kind =
                        ast::SymbolClassInComputedPropertyKey;
                }

                (property.key, _) = self.visit_expr_in_out(
                    property.key.take(),
                    ExprIn { should_mangle_strings_as_props: true, ..Default::default() },
                );

                // Re-allow using the class name after visiting a computed key
                if property.flags.has(PROPERTY_IS_COMPUTED) && class.name.is_some() {
                    self.symbols[result.inner_class_name_ref.inner_index as usize].kind = ast::SymbolConst;
                }

                if self.options.minify_syntax {
                    if let E::EInlinedEnum(inlined) = &mut property.key.data {
                        if matches!(inlined.value.data, E::EString(_) | E::ENumber(_)) {
                            property.key.data = inlined.value.take().data;
                        }
                    }
                    match &property.key.data {
                        E::ENumber(_) | E::ENameOfSymbol(_) => {
                            // "class { [123] }" => "class { 123 }"
                            property.flags &= !PROPERTY_IS_COMPUTED;
                        }
                        E::EString(k) => {
                            if let Some(number_value) = string_to_equivalent_number_value(k.value).filter(|&n| n >= 0.0)
                            {
                                // "class { '123' }" => "class { 123 }"
                                property.key.data = E::ENumber(ENumber { value: number_value });
                                property.flags &= !PROPERTY_IS_COMPUTED;
                            } else if property.flags.has(PROPERTY_IS_COMPUTED) {
                                // "class {['x'] = y}" => "class {'x' = y}"
                                // "constructor" is an invalid name for both instance and static fields.
                                // Calling an instance method "constructor" is problematic so avoid that too.
                                let is_invalid_constructor = helpers::utf16_equals_string(k.value, "constructor")
                                    && (!property.kind.is_method_definition()
                                        || !property.flags.has(PROPERTY_IS_STATIC));

                                // A static property must not be called "prototype"
                                let is_invalid_prototype = property.flags.has(PROPERTY_IS_STATIC)
                                    && helpers::utf16_equals_string(k.value, "prototype");

                                if !is_invalid_constructor && !is_invalid_prototype {
                                    property.flags &= !PROPERTY_IS_COMPUTED;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }

            // Make it an error to use "arguments" in a class body
            self.scopes[self.current_scope].forbid_arguments = true;

            // The value of "this" and "super" is shadowed inside property values
            let old_fn_only_data_visit = std::mem::take(&mut self.fn_only_data_visit);
            let old_should_lower_super_property_access = self.fn_or_arrow_data_visit.should_lower_super_property_access;
            self.fn_or_arrow_data_visit.should_lower_super_property_access = false;
            self.fn_only_data_visit = FnOnlyDataVisit {
                should_replace_this_with_inner_class_name_ref: false,
                is_this_nested: true,
                is_new_target_allowed: true,
                is_in_static_class_context: property.flags.has(PROPERTY_IS_STATIC),
                inner_class_name_ref: Some(result.inner_class_name_ref),
                ..old_fn_only_data_visit
            };

            // We need to explicitly assign the name to the property initializer if it
            // will be transformed such that it is no longer an inline initializer.
            let mut name_to_keep: &[u8] = b"";
            let mut is_lowered_private_method = false;
            if let E::EPrivateIdentifier(private) = &property.key.data {
                if !property.kind.is_method_definition() || self.private_symbol_needs_to_be_lowered(private) {
                    name_to_keep = self.symbols[private.r#ref.inner_index as usize].original_name;
                }

                // Lowered private methods (both instance and static) are initialized
                // outside of the class body, so we must rewrite "super" property
                // accesses inside them. Lowered private instance fields are initialized
                // inside the constructor where "super" is valid, so those don't need to
                // be rewritten.
                if property.kind.is_method_definition() && self.private_symbol_needs_to_be_lowered(private) {
                    is_lowered_private_method = true;
                }
            } else if !property.kind.is_method_definition() && !property.flags.has(PROPERTY_IS_COMPUTED) {
                if let E::EString(key) = &property.key.data {
                    name_to_keep = alloc.slice(&helpers::utf16_to_string(key.value));
                }
            }

            // Handle methods
            if let Some(value) = &mut property.value_or_nil {
                self.prop_method_decorator_scope = Some(result.body_scope);

                // Propagate the name to keep from the method into the initializer
                // and whether we're in a derived class constructor
                let is_derived_class_ctor = class.extends_or_nil.is_some()
                    && !property.flags.has(PROPERTY_IS_COMPUTED)
                    && matches!(&property.key.data,E::EString(key) if helpers::utf16_equals_string(key.value,"constructor"));
                (*value, _) = self.visit_expr_in_out(
                    value.take(),
                    ExprIn {
                        name_to_keep,
                        is_derived_class_ctor,
                        is_method: true,
                        is_lowered_private_method,
                        ..Default::default()
                    },
                );
            }

            // Handle initialized fields
            if let Some(initializer) = &mut property.initializer_or_nil {
                if property.flags.has(PROPERTY_IS_STATIC) && class_lowering_info.lower_all_static_fields {
                    // Need to lower "this" and "super" since they won't be valid outside the class body
                    self.fn_only_data_visit.should_replace_this_with_inner_class_name_ref = true;
                    self.fn_or_arrow_data_visit.should_lower_super_property_access = true;
                }

                // Propagate the name to keep from the field into the initializer
                *initializer =
                    self.visit_expr_in_out(initializer.take(), ExprIn { name_to_keep, ..Default::default() }).0;
            }

            // Restore "this" so it will take the inherited value in property keys
            self.fn_only_data_visit = old_fn_only_data_visit;
            self.fn_or_arrow_data_visit.should_lower_super_property_access = old_should_lower_super_property_access;

            // Restore the ability to use "arguments" in decorators and computed properties
            self.scopes[self.current_scope].forbid_arguments = false;
        }

        // Check for and warn about duplicate keys in class bodies
        if !self.suppress_warnings_about_weird_code {
            self.warn_about_duplicate_properties(&class.properties, DuplicatePropertiesIn::Class);
        }

        // Analyze side effects before adding the name keeping call
        result.can_be_removed_if_unused =
            make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r)).class_can_be_removed_if_unused(class);

        // Implement name keeping using a static block at the start of the class body
        if self.options.keep_names && !name_to_keep.is_empty() {
            let mut property_prevents_keep_names = false;
            for prop in &class.properties {
                // A static property called "name" shadows the automatically-generated name
                if prop.flags.has(PROPERTY_IS_STATIC) {
                    if let E::EString(key) = &prop.key.data {
                        if helpers::utf16_equals_string(key.value, "name") {
                            property_prevents_keep_names = true;
                            break;
                        }
                    }
                }
            }
            if !property_prevents_keep_names {
                let this = if class_lowering_info.lower_all_static_fields {
                    self.record_usage(result.inner_class_name_ref);
                    Expr {
                        loc: class.body_loc,
                        data: E::EIdentifier(
                            alloc.new_box(EIdentifier { r#ref: result.inner_class_name_ref, ..Default::default() }),
                        ),
                    }
                } else {
                    Expr { loc: class.body_loc, data: E::EThis(EThis) }
                };
                let stmts =
                    alloc.vec_from_iter([self.keep_class_or_fn_symbol_name(class.body_loc, this, name_to_keep)]);
                class.properties.insert(
                    alloc,
                    0,
                    Property {
                        kind: PropertyClassStaticBlock,
                        class_static_block: Some(alloc.new_box(ClassStaticBlock {
                            loc: class.body_loc,
                            block: SBlock { stmts, ..Default::default() },
                        })),
                        ..Default::default()
                    },
                );
            }
        }

        self.enclosing_class_keyword = old_enclosing_class_keyword;
        self.super_ctor_ref = old_super_ctor_ref;
        self.pop_scope();

        if self.symbols[result.inner_class_name_ref.inner_index as usize].use_count_estimate == 0 {
            // Don't generate a shadowing name if one isn't needed
            result.inner_class_name_ref = ast::INVALID_REF;
        } else if class.name.is_none() {
            // If there was originally no class name but something inside needed one
            // (e.g. there was a static property initializer that referenced "this"),
            // populate the class name. If this is an "export default class" statement,
            // use the existing default name so that things will work as expected if
            // this is turned into a regular class statement later on.
            let mut class_name_ref = default_name_ref;
            if class_name_ref == ast::INVALID_REF {
                class_name_ref = self.new_symbol(ast::SymbolOther, b"_this");
                self.scopes[self.current_scope].generated.push(class_name_ref);
                self.record_declared_symbol(class_name_ref);
            }
            class.name = Some(ast::LocRef { loc: name_scope_loc, r#ref: class_name_ref });
        }

        self.pop_scope();

        // Sanity check that the class lowering info hasn't changed before and after
        // visiting. The class transform relies on this because lowering assumes that
        // must be able to expect that visiting has done certain things.
        if class_lowering_info != self.compute_class_lowering_info(class) {
            panic!("Internal error");
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use CaptureValueMode::*;

    fn with_parser(run: impl FnOnce(&mut Parser<'_>)) {
        let arena = arena::Arena::new();
        let source = test_util::source_for_test("");
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let cfg = config::Options::default();
        let opts = options_from_config(&cfg);
        let lexer = js_lexer::new_lexer(log.clone(), &source, opts.ts).unwrap();
        let mut p = new_parser(arena.alloc(), log, &source, lexer, opts);
        run(&mut p);
    }

    #[test]
    fn capture_side_effects_and_argument_scope() {
        with_parser(|p| {
            let alloc = p.alloc;
            let loc = Loc { start: 10 };
            let call = || Expr { loc: Loc { start: 5 }, data: E::ECall(alloc.new_box(ECall::default())) };
            for in_args in [false, true] {
                if in_args {
                    p.push_scope_for_parse_pass(ScopeFunctionArgs, loc);
                }
                for count in 0..=3 {
                    let before = p.temp_refs_to_declare.len();
                    let mut captured =
                        p.capture_value_with_possible_side_effects(loc, count, call(), ValueCouldBeMutated);
                    let first = captured.value(p);
                    if count < 2 {
                        assert!(matches!(first.data, E::ECall(_)));
                        assert_eq!(first.loc.start, 5);
                        assert_eq!(p.temp_refs_to_declare.len(), before);
                        assert!(matches!(captured.wrap(alloc, Some(first)).data, E::ECall(_)));
                        continue;
                    }
                    let E::EBinary(assign) = first.data else { panic!() };
                    assert_eq!(assign.op, BinOpAssign);
                    assert!(matches!(assign.right.data, E::ECall(_)));
                    let E::EIdentifier(id) = &assign.left.data else { panic!() };
                    assert_eq!(assign.left.loc, loc);
                    let second = captured.value(p);
                    assert!(matches!(&second.data, E::EIdentifier(e) if e.r#ref == id.r#ref));
                    assert_eq!(p.symbols[id.r#ref.inner_index as usize].use_count_estimate, 2);
                    assert_eq!(p.temp_refs_to_declare.len(), before + usize::from(!in_args));
                    let wrapped = captured.wrap(alloc, Some(second));
                    if in_args {
                        let E::ECall(call) = &wrapped.data else { panic!() };
                        let E::EArrow(arrow) = &call.target.data else { panic!() };
                        assert!(arrow.prefer_expr);
                        assert!(matches!(arrow.args[0].binding.data, B::BIdentifier(b) if b.r#ref == id.r#ref));
                        assert!(matches!(&arrow.body.block.stmts[0].data, S::SReturn(s) if s.value_or_nil.is_some()));
                    } else {
                        assert!(matches!(wrapped.data, E::EIdentifier(_)));
                    }
                }
                let captured = p.capture_value_with_possible_side_effects(loc, 2, call(), ValueDefinitelyNotMutated);
                assert_eq!(captured.wrap(alloc, None).loc.start, 5);
                let captured = p.capture_value_with_possible_side_effects(loc, 2, call(), ValueCouldBeMutated);
                assert_eq!(matches!(captured.wrap(alloc, Some(Expr::default())).data, E::ECall(_)), in_args);
            }
        });
    }

    #[test]
    fn inline_identifier_and_side_effectful_iife() {
        with_parser(|p| {
            let alloc = p.alloc;
            let loc = Loc { start: 12 };
            let r#ref = p.new_symbol(ast::SymbolUnbound, b"x");
            let identifier =
                || Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref, ..Default::default() })) };
            let mut captured =
                p.capture_value_with_possible_side_effects(loc, 2, identifier(), ValueDefinitelyNotMutated);
            assert!(matches!(captured.value(p).data, E::EIdentifier(_)));
            assert!(matches!(captured.value(p).data, E::EIdentifier(_)));
            assert_eq!(p.symbols[r#ref.inner_index as usize].use_count_estimate, 2);
            let mut captured = p.capture_value_with_possible_side_effects(loc, 2, identifier(), ValueCouldBeMutated);
            assert!(matches!(captured.value(p).data, E::EBinary(_)));
            assert_eq!(p.symbols[r#ref.inner_index as usize].use_count_estimate, 2);

            // A rejected inline must leave the original statement and its value untouched.
            let mut arrow = EArrow::default();
            let stmt = Stmt { loc, data: S::SExpr(alloc.new_box(SExpr { value: identifier(), ..Default::default() })) };
            arrow.body.block.stmts.push(alloc, stmt);
            let mut call = ECall {
                target: Expr { loc, data: E::EArrow(alloc.new_box(arrow)) },
                can_be_unwrapped_if_unused: true,
                ..Default::default()
            };
            assert!(p.maybe_inline_iife(loc, &mut call).is_none());
            call.can_be_unwrapped_if_unused = false;
            let value = p.maybe_inline_iife(loc, &mut call).unwrap();
            assert!(
                matches!(value.data, E::EUnary(e) if e.op == UnOpVoid && matches!(e.value.data, E::EIdentifier(_)))
            );

            let mut arg =
                Arg { binding: Binding { loc, data: B::BIdentifier(BIdentifier { r#ref }) }, ..Default::default() };
            let body = FnBody::default();
            assert!(p.iife_can_be_removed_if_unused(std::slice::from_ref(&arg), &body));
            arg.default_or_nil = Some(identifier());
            assert!(!p.iife_can_be_removed_if_unused(std::slice::from_ref(&arg), &body));
            arg.default_or_nil = None;
            arg.binding.data = B::BArray(alloc.new_box(BArray::default()));
            assert!(!p.iife_can_be_removed_if_unused(&[arg], &body));
        });
    }

    #[test]
    fn deep_if_chain_array_and_case_body() {
        with_parser(|p| {
            let alloc = p.alloc;
            let mut expr = Expr::default();
            let mut array = Expr::default();
            let mut body = alloc.vec_from_iter([Stmt::default()]);
            const DEPTH: i32 = 20_000;
            for start in 1..=DEPTH {
                let loc = Loc { start };
                let no = Expr { loc, ..Default::default() };
                expr = Expr { loc, data: E::EIf(alloc.new_box(EIf { yes: expr, no, ..Default::default() })) };
                array = Expr {
                    loc,
                    data: E::EArray(
                        alloc.new_box(EArray { items: alloc.vec_from_iter([array]), ..Default::default() }),
                    ),
                };
                body = alloc.vec_from_iter([Stmt {
                    loc,
                    data: S::SBlock(alloc.new_box(SBlock { stmts: body, close_brace_loc: loc })),
                }]);
            }
            let mut expected = 0;
            let mut expr = p.maybe_transpose_if_expr_chain(expr, |_, mut leaf| {
                assert_eq!(leaf.loc.start, expected);
                expected += 1;
                leaf.data = E::ENull(ENull);
                leaf
            });
            assert_eq!(expected, DEPTH + 1);
            assert!(is_safe_for_const_local_prefix(&array));
            let plan = try_to_inline_case_body(Loc::default(), &body, Loc::default()).unwrap();
            assert!(matches!(plan.into_stmts(alloc, body)[0].data, S::SEmpty(_)));
            // Note: Consume iteratively to avoid a recursive destructor in heap mode.
            for _ in 0..DEPTH {
                let E::EIf(e) = expr.data else { panic!() };
                assert!(matches!(e.no.data, E::ENull(_)));
                expr = e.into_inner().yes;
                let E::EArray(mut e) = array.data else { panic!() };
                array = e.items.pop().unwrap();
            }
            assert!(matches!(expr.data, E::ENull(_)));
        });
    }
}
