//! Port of the binary expression branch of visitExprInOut and binaryExprVisitor in js_parser.go.

use super::*;

impl<'a> Parser<'a> {
    pub(super) fn visit_binary(
        &mut self,
        loc: Loc,
        e: arena::Box<'a, EBinary<'a>>,
        input: ExprIn<'a>,
    ) -> (Expr<'a>, ExprOut<'a>) {
        // The handling of binary expressions is convoluted because we're using
        // iteration on the heap instead of recursion on the call stack to avoid
        // stack overflow for deeply-nested ASTs. See the comment before the
        // definition of "binaryExprVisitor" for details.
        let mut step = BinaryStep::Visit(BinaryExprVisitor::new(loc, e, input));

        // Everything uses a single stack to reduce allocation overhead. This stack
        // should almost always be very small, and almost all visits should reuse
        // existing memory without allocating anything.
        let stack_bottom = self.binary_expr_stack.len();

        loop {
            let v = match step {
                // Iterate down into the AST along the left node of the binary operation.
                // Continue iterating until we encounter something that's not a binary node.
                BinaryStep::Visit(v) => {
                    // Check whether this node is a special case. If it is, a result will be
                    // provided which ends our iteration. Otherwise, the visitor object will
                    // be prepared for visiting.
                    let mut v = match v.check_and_prepare(self) {
                        Ok(v) => v,
                        Err(expr) => {
                            step = BinaryStep::Done(expr);
                            continue;
                        }
                    };

                    // Grab the arguments to our nested "visitExprInOut" call for the left
                    // node. Most binary operators in JavaScript are left-associative and
                    // the problematic edge cases we're trying to avoid crashing on have
                    // lots of left-associative binary operators chained together without
                    // parentheses (e.g. "1+2+...").
                    let left = v.e.left.take();
                    let left_in = v.left_in;

                    // Stop iterating if iteration doesn't apply to the left node. This checks
                    // the assignment target because "visitExprInOut" has additional behavior
                    // in that case that we don't want to miss (before the top-level "switch"
                    // statement).
                    if left_in.assign_target == AssignTargetNone {
                        if let E::EBinary(left_binary) = left.data {
                            // Note that we only append to the stack (and therefore allocate memory
                            // on the heap) when there are nested binary expressions. A single binary
                            // expression doesn't add anything to the stack.
                            self.binary_expr_stack.push(v);
                            step = BinaryStep::Visit(BinaryExprVisitor::new(left.loc, left_binary, left_in));
                            continue;
                        }
                    }

                    v.e.left = self.visit_expr_in_out(left, left_in).0;
                    v
                }

                // Process all binary operations from the deepest-visited node back toward
                // our original top-level binary operation.
                BinaryStep::Done(expr) => {
                    if self.binary_expr_stack.len() == stack_bottom {
                        return (expr, ExprOut::default());
                    }
                    let mut v = self.binary_expr_stack.pop().unwrap();
                    if v.old_is_control_flow_dead.is_some() {
                        v.e.right = expr;
                    } else {
                        v.e.left = expr;
                    }
                    v
                }
            };
            step = v.visit_right_and_finish(self);
        }
    }
}

// Note: Rust's stack doesn't grow. Also suspend the visitor when visiting
// a binary right operand, so "a = b = ..." and "a ** b ** ..." use the same
// explicit stack as left-associative chains.
pub(super) enum BinaryStep<'a> {
    Visit(BinaryExprVisitor<'a>),
    Done(Expr<'a>),
}

// This exists to handle very deeply-nested ASTs. For example, the "grapheme-splitter"
// package contains this monstrosity:
//
//	if (
//	  (0x0300 <= code && code <= 0x036F) ||
//	  (0x0483 <= code && code <= 0x0487) ||
//	  (0x0488 <= code && code <= 0x0489) ||
//	  (0x0591 <= code && code <= 0x05BD) ||
//	  ... many hundreds of lines later ...
//	) {
//	  return;
//	}
//
// If "checkAndPrepare" returns non-nil, then the return value is the final
// expression. Otherwise, the final expression can be obtained by manually
// visiting the left child and then calling "visitRightAndFinish":
//
//	if result := v.checkAndPrepare(p); result.Data != nil {
//	  return result
//	}
//	v.e.Left, _ = p.visitExprInOut(v.e.Left, v.leftIn)
//	return v.visitRightAndFinish(p)
//
// This code is convoluted this way so that we can use our own stack on the
// heap instead of the call stack when there are additional levels of nesting.
// Before this transformation, the code previously looked something like this:
//
//	... The code in "checkAndPrepare" ...
//	e.Left, _ = p.visitExprInOut(e.Left, in)
//	... The code in "visitRightAndFinish" ...
//
// If this code is still confusing, it may be helpful to look back in git
// history at the commit that introduced this transformation.
//
// Go normally has growable call stacks so this code transformation normally
// doesn't do anything, but WebAssembly doesn't allow stack pointer manipulation
// so Go's WebAssembly implementation doesn't support growable call stacks and
// is therefore vulnerable to stack overflow. So this code transformation is
// only really relevant for esbuild's WebAssembly-based API.
pub(in super::super) struct BinaryExprVisitor<'a> {
    // Inputs
    e: arena::Box<'a, EBinary<'a>>,
    loc: Loc,
    input: ExprIn<'a>,

    // Input for visiting the left child
    left_in: ExprIn<'a>,

    // "Local variables" passed from "checkAndPrepare" to "visitRightAndFinish"
    is_stmt_expr: bool,
    old_silence_warning_about_this_being_undefined: bool,

    // Note: Some while visiting the right child, None while visiting the left.
    old_is_control_flow_dead: Option<bool>,
}

impl<'a> BinaryExprVisitor<'a> {
    pub(super) fn new(loc: Loc, e: arena::Box<'a, EBinary<'a>>, input: ExprIn<'a>) -> Self {
        Self {
            loc,
            e,
            input,
            left_in: ExprIn::default(),
            is_stmt_expr: false,
            old_silence_warning_about_this_being_undefined: false,
            old_is_control_flow_dead: None,
        }
    }

    // Note: Return the visitor on the ordinary path and the final expression
    // for the special case, which takes ownership of the binary node.
    pub(super) fn check_and_prepare(mut self, p: &mut Parser<'a>) -> Result<Self, Expr<'a>> {
        let e = &mut *self.e;

        // Special-case EPrivateIdentifier to allow it here
        if let (E::EPrivateIdentifier(private), BinOpIn) = (&mut e.left.data, e.op) {
            let name = p.load_name_from_ref(private.r#ref);
            let result = p.find_symbol(e.left.loc, name);
            private.r#ref = result.r#ref;

            // Unlike regular identifiers, there are no unbound private identifiers
            let symbol = &p.symbols[result.r#ref.inner_index as usize];
            if !symbol.kind.is_private() {
                let r = Range { loc: e.left.loc, len: name.len() as i32 };
                p.log.add_error(
                    Some(&mut p.tracker),
                    r,
                    format!("Private name {} must be declared in an enclosing class", go_std::strconv::quote(name)),
                );
            }

            e.right = p.visit_expr(e.right.take());
            if p.private_symbol_needs_to_be_lowered(private) {
                return Err(p.lower_private_brand_check(e.right.take(), self.loc, private));
            }
            return Err(Expr { loc: self.loc, data: E::EBinary(self.e) });
        }

        self.is_stmt_expr = self.input.is_stmt_expr;
        self.old_silence_warning_about_this_being_undefined =
            p.fn_only_data_visit.silence_message_about_this_being_undefined;

        if matches!(e.left.data, E::EThis(_)) && e.op == BinOpLogicalAnd {
            p.fn_only_data_visit.silence_message_about_this_being_undefined = true;
        }
        self.left_in = ExprIn {
            assign_target: e.op.binary_assign_target(),
            should_mangle_strings_as_props: e.op == BinOpIn,
            ..Default::default()
        };
        Ok(self)
    }

    pub(super) fn visit_right_and_finish(mut self, p: &mut Parser<'a>) -> BinaryStep<'a> {
        if let Some(old) = self.old_is_control_flow_dead {
            p.is_control_flow_dead = old;
        } else {
            let e = &mut *self.e;
            let old = p.is_control_flow_dead;
            let mut right_in = ExprIn::default();

            // Mark the control flow as dead if the branch is never taken
            match e.op {
                // "true || dead"
                BinOpLogicalOr => {
                    if let Some((true, _)) = to_boolean_with_side_effects(&e.left.data) {
                        p.is_control_flow_dead = true;
                    }
                }

                // "false && dead"
                BinOpLogicalAnd => {
                    if let Some((false, _)) = to_boolean_with_side_effects(&e.left.data) {
                        p.is_control_flow_dead = true;
                    }
                }

                // "notNullOrUndefined ?? dead"
                BinOpNullishCoalescing => {
                    if let Some((false, _)) = to_null_or_undefined_with_side_effects(&e.left.data) {
                        p.is_control_flow_dead = true;
                    }
                }

                BinOpComma => {
                    right_in.should_mangle_strings_as_props = self.input.should_mangle_strings_as_props;
                }

                BinOpAssign | BinOpLogicalOrAssign | BinOpLogicalAndAssign | BinOpNullishCoalescingAssign => {
                    // Check for a propagated name to keep from the parent context
                    if let E::EIdentifier(id) = &e.left.data {
                        right_in.name_to_keep = p.symbols[id.r#ref.inner_index as usize].original_name;
                    }
                }

                _ => {}
            }

            let right = e.right.take();
            if let E::EBinary(right_binary) = right.data {
                self.old_is_control_flow_dead = Some(old);
                p.binary_expr_stack.push(self);
                return BinaryStep::Visit(Self::new(right.loc, right_binary, right_in));
            }
            e.right = p.visit_expr_in_out(right, right_in).0;
            p.is_control_flow_dead = old;
        }
        p.fn_only_data_visit.silence_message_about_this_being_undefined =
            self.old_silence_warning_about_this_being_undefined;

        BinaryStep::Done(self.finish(p))
    }

    fn finish(mut self, p: &mut Parser<'a>) -> Expr<'a> {
        let e = &mut *self.e;

        // Always put constants consistently on the same side for equality
        // comparisons to help improve compression. In theory, dictionary-based
        // compression methods may already have a dictionary entry for code that
        // is similar to previous code. Note that we can only reorder expressions
        // that do not have any side effects.
        //
        // Constants are currently ordered on the right instead of the left because
        // it results in slightly smalller gzip size on our primary benchmark
        // (although slightly larger uncompressed size). The size difference is
        // less than 0.1% so it really isn't that important an optimization.
        if p.options.minify_syntax && matches!(e.op, BinOpLooseEq | BinOpLooseNe | BinOpStrictEq | BinOpStrictNe) {
            // "1 === x" => "x === 1"
            if is_primitive_literal(&e.left.data) && !is_primitive_literal(&e.right.data) {
                std::mem::swap(&mut e.left, &mut e.right);
            }
        }

        if p.should_fold_type_script_constant_expressions
            || (p.options.minify_syntax && should_fold_binary_operator_when_minifying(e))
        {
            if let Some(result) = fold_binary_operator(p.alloc, self.loc, e) {
                if matches!(e.op, BinOpLogicalOr | BinOpLogicalAnd | BinOpNullishCoalescing) {
                    discard_expr(e.left.take());
                    discard_expr(e.right.take());
                }
                return result;
            }
        }

        // Post-process the binary expression
        match e.op {
            BinOpComma => {
                // "(1, 2)" => "2"
                // "(sideEffects(), 2)" => "(sideEffects(), 2)"
                if p.options.minify_syntax {
                    let is_unbound = |r| (p.ast_helpers)(&p.symbols, r);
                    let Some(left) = make_helper_context(&is_unbound).simplify_unused_expr(
                        p.alloc,
                        e.left.take(),
                        p.options.unsupported_js_features,
                    ) else {
                        return e.right.take();
                    };
                    e.left = left;
                }
            }

            BinOpLooseEq | BinOpStrictEq | BinOpLooseNe | BinOpStrictNe => {
                let kind = if matches!(e.op, BinOpLooseEq | BinOpLooseNe) { LooseEquality } else { StrictEquality };
                let negate = matches!(e.op, BinOpLooseNe | BinOpStrictNe);
                if let Some(result) = check_equality_if_no_side_effects(&e.left.data, &e.right.data, kind) {
                    return Expr { loc: self.loc, data: E::EBoolean(EBoolean { value: result != negate }) };
                }
                let after_op_loc = loc_after_op(e);
                let op = OP_TABLE[e.op as usize].text;
                if !p.warn_about_equality_check(op, &e.left, after_op_loc) {
                    p.warn_about_equality_check(op, &e.right, after_op_loc);
                }
                p.warn_about_typeof_and_string(&e.left, &e.right, TypeofStringOrder::CheckBothOrders);

                if p.options.minify_syntax {
                    if kind == LooseEquality {
                        // "x == void 0" => "x == null"
                        // "x != void 0" => "x != null"
                        if matches!(e.left.data, E::EUndefined(_)) {
                            e.left.data = E::ENull(ENull);
                        } else if matches!(e.right.data, E::EUndefined(_)) {
                            e.right.data = E::ENull(ENull);
                        }
                    } else if can_change_strict_to_loose(&e.left, &e.right) {
                        // "typeof x === 'undefined'" => "typeof x == 'undefined'"
                        // "typeof x !== 'undefined'" => "typeof x != 'undefined'"
                        e.op = if negate { BinOpLooseNe } else { BinOpLooseEq };
                    }

                    if let Some(result) =
                        maybe_simplify_equality_comparison(p.alloc, self.loc, e, p.options.unsupported_js_features)
                    {
                        return result;
                    }
                }
            }

            BinOpNullishCoalescing => {
                if let Some((is_null_or_undefined, side_effects)) = to_null_or_undefined_with_side_effects(&e.left.data)
                {
                    // Warn about potential bugs
                    if !cfg!(feature = "wasm-slim") && !is_primitive_literal(&e.left.data) {
                        // "return props.flag === flag ?? true" is "return (props.flag === flag) ?? true" not "return props.flag === (flag ?? true)"
                        let (which, left_is_null_or_undefined, left_is_returned) = if !is_null_or_undefined {
                            ("left", "never", "always")
                        } else {
                            ("right", "always", "never")
                        };
                        let kind = if p.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                        let r_op = p.source.range_of_operator_before(e.right.loc, "??");
                        let r_left = Range {
                            loc: e.left.loc,
                            len: p.source.loc_before_whitespace(r_op.loc).start - e.left.loc.start,
                        };
                        let note = p.tracker.msg_data(r_left, format!(
                            "The left operand of the \"??\" operator here will {left_is_null_or_undefined} be null or undefined, so it will {left_is_returned} be returned. This usually indicates a bug in your code:"
                        ));
                        p.log.add_id_with_notes(
                            logger::MSG_ID_JS_SUSPICIOUS_NULLISH_COALESCING,
                            kind,
                            Some(&mut p.tracker),
                            r_op,
                            format!("The \"??\" operator here will always return the {which} operand"),
                            vec![note],
                        );
                    }

                    if !is_null_or_undefined {
                        discard_expr(e.right.take());
                        return e.left.take();
                    } else if side_effects == NoSideEffects {
                        discard_expr(e.left.take());
                        return e.right.take();
                    }
                }

                if p.options.minify_syntax {
                    // "a ?? (b ?? c)" => "a ?? b ?? c"
                    if let E::EBinary(right) = &mut e.right.data {
                        if right.op == BinOpNullishCoalescing {
                            e.left = join_with_left_associative_op(
                                p.alloc,
                                BinOpNullishCoalescing,
                                e.left.take(),
                                right.left.take(),
                            );
                            e.right = right.right.take();
                        }
                    }
                }

                if p.options.unsupported_js_features.has(compat::NULLISH_COALESCING) {
                    return p.lower_nullish_coalescing(self.loc, e.left.take(), e.right.take());
                }
            }

            BinOpLogicalOr | BinOpLogicalAnd => {
                let is_or = e.op == BinOpLogicalOr;
                if let Some((boolean, side_effects)) = to_boolean_with_side_effects(&e.left.data) {
                    // Warn about potential bugs
                    if !cfg!(feature = "wasm-slim") && self.input.suspicious_logical_operator_inside_arrow {
                        let arrow_loc = p.source.range_of_operator_before(self.loc, "=>");
                        if arrow_loc.loc.start + 2 == p.source.loc_before_whitespace(self.loc).start {
                            // "return foo => 1 || foo <= 0"
                            // "return foo => 0 && foo <= 1"
                            let which = if boolean == is_or { "left" } else { "right" };
                            let kind =
                                if p.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                            let mut note = p.tracker.msg_data(arrow_loc,
                                "The \"=>\" symbol creates an arrow function expression in JavaScript. Did you mean to use the greater-than-or-equal-to operator \">=\" here instead?");
                            if let Some(location) = &mut note.location {
                                location.suggestion = ">=".into();
                            }
                            let op = OP_TABLE[e.op as usize].text;
                            let r_op = p.source.range_of_operator_before(e.right.loc, op);
                            p.log.add_id_with_notes(
                                logger::MSG_ID_JS_SUSPICIOUS_LOGICAL_OPERATOR,
                                kind,
                                Some(&mut p.tracker),
                                r_op,
                                format!("The \"{op}\" operator here will always return the {which} operand"),
                                vec![note],
                            );
                        }
                    }

                    if boolean == is_or {
                        discard_expr(e.right.take());
                        return e.left.take();
                    } else if side_effects == NoSideEffects {
                        discard_expr(e.left.take());
                        return e.right.take();
                    }
                }

                if p.options.minify_syntax {
                    // "a || (b || c)" => "a || b || c"
                    // "a && (b && c)" => "a && b && c"
                    if let E::EBinary(right) = &mut e.right.data {
                        if right.op == e.op {
                            e.left = join_with_left_associative_op(p.alloc, e.op, e.left.take(), right.left.take());
                            e.right = right.right.take();
                        }
                    }

                    // "a === null || a === undefined" => "a == null"
                    // "a !== null && a !== undefined" => "a != null"
                    let op = if is_or { BinOpStrictEq } else { BinOpStrictNe };
                    if let Some((left, _)) = is_binary_null_and_undefined(&e.left, &e.right, op) {
                        // Note: Move both operands out of the comparison selected by the helper.
                        let from_left = matches!(&e.left.data, E::EBinary(a) if std::ptr::eq(&a.left, left));
                        let chosen = if from_left { e.left.take() } else { e.right.take() };
                        let E::EBinary(chosen) = chosen.data else { unreachable!() };
                        let chosen = chosen.into_inner();
                        e.op = if is_or { BinOpLooseEq } else { BinOpLooseNe };
                        e.left = chosen.left;
                        e.right = chosen.right;
                    }
                }
            }

            BinOpAdd => {
                // "'abc' + 'xyz'" => "'abcxyz'"
                if let Some(result) = fold_string_addition(p.alloc, &mut e.left, &mut e.right, StringAdditionNormal) {
                    return result;
                }

                if let E::EBinary(left) = &mut e.left.data {
                    if left.op == BinOpAdd {
                        // "x + 'abc' + 'xyz'" => "x + 'abcxyz'"
                        if let Some(result) =
                            fold_string_addition(p.alloc, &mut left.right, &mut e.right, StringAdditionWithNestedLeft)
                        {
                            return Expr {
                                loc: self.loc,
                                data: E::EBinary(p.alloc.new_box(EBinary {
                                    op: left.op,
                                    left: left.left.take(),
                                    right: result,
                                    ..Default::default()
                                })),
                            };
                        }
                    }
                }
            }

            BinOpPow => {
                // Lower the exponentiation operator for browsers that don't support it
                if p.options.unsupported_js_features.has(compat::EXPONENT_OPERATOR) {
                    return p.call_runtime(self.loc, "__pow", p.alloc.vec_from_iter([e.left.take(), e.right.take()]));
                }
            }

            ////////////////////////////////////////////////////////////////////////////////
            // All assignment operators below here
            BinOpAssign => {
                if let Some((target, loc, private)) = p.extract_private_index(&mut e.left) {
                    return p.lower_private_set(target, loc, &private, e.right.take());
                }

                if let Some(property) = p.extract_super_property(&mut e.left) {
                    return p.lower_super_property_set(e.left.loc, property, e.right.take());
                }

                // Lower assignment destructuring patterns for browsers that don't
                // support them. Note that assignment expressions are used to represent
                // initializers in binding patterns, so only do this if we're not
                // ourselves the target of an assignment. Example: "[a = b] = c"
                if self.input.assign_target == AssignTargetNone {
                    let mode = if self.is_stmt_expr {
                        ObjRestMode::ReturnValueIsUnused
                    } else {
                        ObjRestMode::MustReturnInitExpr
                    };
                    match p.lower_assign(e.left.take(), e.right.take(), mode) {
                        Ok(result) => return result,
                        Err((left, right)) => {
                            e.left = left;
                            e.right = right;
                        }
                    }

                    // If CommonJS-style exports are disabled, then references to them are
                    // treated as global variable references. This is consistent with how
                    // they work in node and the browser, so it's the correct interpretation.
                    //
                    // However, people sometimes try to use both types of exports within the
                    // same module and expect it to work. We warn about this when module
                    // format conversion is enabled.
                    //
                    // Only warn about this for uses in assignment position since there are
                    // some legitimate other uses. For example, some people do "typeof module"
                    // to check for a CommonJS environment, and we shouldn't warn on that.
                    if !cfg!(feature = "wasm-slim")
                        && p.options.mode != config::ModePassThrough
                        && p.is_file_considered_to_have_esm_exports
                        && !p.is_control_flow_dead
                    {
                        if let E::EDot(dot) = &e.left.data {
                            let mut name = &b""[..];
                            let mut loc = Loc::default();
                            match &dot.target.data {
                                E::EIdentifier(target) => {
                                    let symbol = &mut p.symbols[target.r#ref.inner_index as usize];
                                    if symbol.kind == ast::SymbolUnbound
                                        && ((symbol.original_name == b"module" && dot.name == "exports")
                                            || symbol.original_name == b"exports")
                                        && !symbol.flags.has(ast::DID_WARN_ABOUT_COMMON_JS_IN_ESM)
                                    {
                                        // "module.exports = ..."
                                        // "exports.something = ..."
                                        name = symbol.original_name;
                                        loc = dot.target.loc;
                                        symbol.flags |= ast::DID_WARN_ABOUT_COMMON_JS_IN_ESM;
                                    }
                                }

                                E::EDot(target) if target.name == "exports" => {
                                    if let E::EIdentifier(id) = &target.target.data {
                                        let symbol = &mut p.symbols[id.r#ref.inner_index as usize];
                                        if symbol.kind == ast::SymbolUnbound
                                            && symbol.original_name == b"module"
                                            && !symbol.flags.has(ast::DID_WARN_ABOUT_COMMON_JS_IN_ESM)
                                        {
                                            // "module.exports.foo = ..."
                                            name = symbol.original_name;
                                            loc = target.target.loc;
                                            symbol.flags |= ast::DID_WARN_ABOUT_COMMON_JS_IN_ESM;
                                        }
                                    }
                                }

                                _ => {}
                            }

                            if !name.is_empty() {
                                let kind =
                                    if p.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                                let (why, mut notes) = p.why_es_module();
                                if why == WhyESM::TypeModulePackageJSON {
                                    let mut text = String::from("Node's package format requires that CommonJS files in a \"type\": \"module\" package use the \".cjs\" file extension.");
                                    if p.options.ts.parse {
                                        text.push_str(" If you are using TypeScript, you can use the \".cts\" file extension with esbuild instead.");
                                    }
                                    notes.push(logger::MsgData { text, ..Default::default() });
                                }
                                p.log.add_id_with_notes(
                                    logger::MSG_ID_JS_COMMON_JS_VARIABLE_IN_ESM,
                                    kind,
                                    Some(&mut p.tracker),
                                    js_lexer::range_of_identifier(p.source, loc),
                                    format!("The CommonJS {} variable is treated as a global variable in an ECMAScript module and may not work as expected", go_std::strconv::quote(name)),
                                    notes,
                                );
                            }
                        }
                    }
                }
            }

            BinOpAddAssign
            | BinOpSubAssign
            | BinOpMulAssign
            | BinOpDivAssign
            | BinOpRemAssign
            | BinOpPowAssign
            | BinOpShlAssign
            | BinOpShrAssign
            | BinOpUShrAssign
            | BinOpBitwiseOrAssign
            | BinOpBitwiseAndAssign
            | BinOpBitwiseXorAssign => {
                let op = match e.op {
                    BinOpAddAssign => BinOpAdd,
                    BinOpSubAssign => BinOpSub,
                    BinOpMulAssign => BinOpMul,
                    BinOpDivAssign => BinOpDiv,
                    BinOpRemAssign => BinOpRem,
                    BinOpPowAssign => {
                        // Lower the exponentiation operator for browsers that don't support it
                        if p.options.unsupported_js_features.has(compat::EXPONENT_OPERATOR) {
                            return p.lower_exponentiation_assignment_operator(self.loc, e);
                        }
                        BinOpPow
                    }
                    BinOpShlAssign => BinOpShl,
                    BinOpShrAssign => BinOpShr,
                    BinOpUShrAssign => BinOpUShr,
                    BinOpBitwiseOrAssign => BinOpBitwiseOr,
                    BinOpBitwiseAndAssign => BinOpBitwiseAnd,
                    BinOpBitwiseXorAssign => BinOpBitwiseXor,
                    _ => unreachable!(),
                };
                if let Some(result) = p.maybe_lower_set_bin_op(&mut e.left, op, &mut e.right) {
                    return result;
                }
            }

            BinOpNullishCoalescingAssign => {
                if let Some(value) = p.lower_nullish_coalescing_assignment_operator(self.loc, e) {
                    return value;
                }
            }

            BinOpLogicalAndAssign => {
                if let Some(value) = p.lower_logical_assignment_operator(self.loc, e, BinOpLogicalAnd) {
                    return value;
                }
            }

            BinOpLogicalOrAssign => {
                if let Some(value) = p.lower_logical_assignment_operator(self.loc, e, BinOpLogicalOr) {
                    return value;
                }
            }

            _ => {}
        }

        // "(a, b) + c" => "a, b + c"
        if p.options.minify_syntax && e.op != BinOpComma {
            if let E::EBinary(comma) = &mut e.left.data {
                if comma.op == BinOpComma {
                    let right = Expr {
                        loc: comma.right.loc,
                        data: E::EBinary(p.alloc.new_box(EBinary {
                            op: e.op,
                            left: comma.right.take(),
                            right: e.right.take(),
                            ..Default::default()
                        })),
                    };
                    return join_with_comma(p.alloc, Some(comma.left.take()), Some(right)).unwrap();
                }
            }
        }

        Expr { loc: self.loc, data: E::EBinary(self.e) }
    }
}

// Note: A branch discarded after folding can still contain a very deep tree.
// The default recursive drop of heap-allocated nodes would undo the stack
// protection in the visitor. Bump-allocated nodes don't need to be dropped.
pub(in super::super) fn discard_expr(mut expr: Expr<'_>) {
    if !std::mem::needs_drop::<Expr<'_>>() {
        return;
    }
    let mut stack = Vec::new();
    loop {
        match expr.data {
            E::EBinary(e) => {
                let e = e.into_inner();
                stack.push(e.left);
                expr = e.right;
                continue;
            }
            E::EUnary(e) => {
                expr = e.into_inner().value;
                continue;
            }
            E::EDot(e) => {
                expr = e.into_inner().target;
                continue;
            }
            E::EIndex(e) => {
                let e = e.into_inner();
                stack.push(e.index);
                expr = e.target;
                continue;
            }
            E::ECall(e) => {
                let e = e.into_inner();
                stack.extend(e.args);
                expr = e.target;
                continue;
            }
            E::ENew(e) => {
                let e = e.into_inner();
                stack.extend(e.args);
                expr = e.target;
                continue;
            }
            E::EIf(e) => {
                let e = e.into_inner();
                stack.extend([e.test, e.yes, e.no]);
            }
            E::EAnnotation(e) => stack.push(e.into_inner().value),
            E::EAwait(e) => stack.push(e.into_inner().value),
            E::EYield(e) => stack.extend(e.into_inner().value_or_nil),
            E::EInlinedEnum(e) => stack.push(e.into_inner().value),
            E::ESpread(e) => stack.push(e.into_inner().value),
            E::EArray(e) => stack.extend(e.into_inner().items),
            E::EObject(e) => {
                for property in e.into_inner().properties {
                    stack.push(property.key);
                    stack.extend(property.value_or_nil);
                    stack.extend(property.initializer_or_nil);
                }
            }
            E::ETemplate(e) => {
                let e = e.into_inner();
                stack.extend(e.tag_or_nil);
                stack.extend(e.parts.into_iter().map(|part| part.value));
            }
            E::EImportCall(e) => {
                let e = e.into_inner();
                stack.push(e.expr);
                stack.extend(e.options_or_nil);
            }
            _ => {}
        }
        let Some(next) = stack.pop() else { break };
        expr = next;
    }
}
