//! Visit-pass dependencies outside js_parser.go:12549–16597.
//! Note: Keep temporary implementations here until the statement, symbol and
//! lowering passes land. Unsupported paths fail explicitly at their boundary.
use super::js_parser_visit_expr::{ExprIn, ExprOut, ThisArgFunc, ThisArgWrapFunc};
use super::*;
use js_ast::*;

pub(super) use super::js_parser_visit_class::{is_unsightly_primitive, CaptureValueMode};
pub(super) use super::js_parser_visit_stmts::{BindingOpts, PrependTempRefsOpts, StmtsKind};
pub(super) use super::seam_visit_stmts::VisitFnOpts;

#[derive(Default, Clone, Copy)]
pub(super) struct IdentifierOpts {
    pub(super) assign_target: AssignTarget,
    pub(super) is_call_target: bool,
    pub(super) is_dot_or_index_target: bool,
    pub(super) is_delete_target: bool,
    pub(super) prefer_quoted_key: bool,
    pub(super) was_originally_identifier: bool,
    pub(super) match_against_defines: bool,
}
pub(super) enum ObjRestMode {
    MustReturnInitExpr,
    ReturnValueIsUnused,
}

impl<'a> Parser<'a> {
    // TODO: handleIdentifier, js_parser.go:17058. Import assignments,
    // namespace aliases, capturing arguments and TS namespace rewrites are external.
    pub(super) fn handle_identifier(
        &mut self,
        loc: Loc,
        e: arena::Box<'a, EIdentifier>,
        opts: IdentifierOpts,
    ) -> Expr<'a> {
        let r = e.r#ref;
        if self.options.minify_syntax && !self.scopes[self.current_scope].contains_direct_eval {
            if let Some(&value) = self.const_values.get(&r) {
                self.ignore_usage(r);
                return const_value_to_expr(self.alloc, loc, value);
            }
        }
        let symbol = &self.symbols[r.inner_index as usize];
        assert!(
            symbol.namespace_alias.is_none() && !self.is_exported_inside_namespace.contains_key(&r),
            "handleIdentifier: namespace"
        );
        assert!(
            symbol.kind != ast::SymbolImport || !(opts.assign_target != AssignTargetNone || opts.is_delete_target),
            "handleIdentifier: import assignment"
        );
        if self.is_import_item.get(&r) == Some(&true) {
            return Expr {
                loc,
                data: E::EImportIdentifier(self.alloc.new_box(EImportIdentifier {
                    r#ref: r,
                    prefer_quoted_key: opts.prefer_quoted_key,
                    was_originally_identifier: opts.was_originally_identifier,
                })),
            };
        }
        if let Some(&data) = self.ref_to_ts_namespace_member_data.get(&r) {
            match data {
                TSNamespaceMemberData::TSNamespaceMemberNamespace(_) => self.ts_namespace_member_data = Some(data),
                TSNamespaceMemberData::TSNamespaceMemberEnumNumber(m) => {
                    return self.wrap_inlined_enum(
                        Expr { loc, data: E::ENumber(ENumber { value: m.value }) },
                        symbol.original_name,
                    )
                }
                TSNamespaceMemberData::TSNamespaceMemberEnumString(m) => {
                    return self.wrap_inlined_enum(
                        Expr {
                            loc,
                            data: E::EString(self.alloc.new_box(EString { value: m.value, ..Default::default() })),
                        },
                        symbol.original_name,
                    )
                }
                _ => {}
            }
        }
        // Swap references to the global "require" function with our "__require" stub
        if r == self.require_ref && !opts.is_call_target {
            if self.options.mode == config::ModeBundle
                && self.source.index != runtime::SOURCE_INDEX
                && !opts.is_dot_or_index_target
            {
                self.log.add_id(
                    logger::MSG_ID_JS_INDIRECT_REQUIRE,
                    logger::Debug,
                    Some(&mut self.tracker),
                    js_lexer::range_of_identifier(self.source, loc),
                    "Indirect calls to \"require\" will not be bundled",
                );
            }
            return self.value_to_substitute_for_require(loc);
        }
        if opts.assign_target != AssignTargetNone {
            self.symbols[r.inner_index as usize].flags |= ast::COULD_POTENTIALLY_BE_MUTATED;
        }
        Expr { loc, data: E::EIdentifier(e) }
    }
    // TODO: warnAboutImportNamespaceCall, js_parser.go:16859.
    pub(super) fn warn_about_import_namespace_call(&mut self, target: &Expr<'_>, _kind: ImportNamespaceCallKind) {
        assert!(
            self.options.output_format == config::FormatPreserve
                || !matches!(&target.data,E::EIdentifier(id) if self.import_items_for_namespace.contains_key(&id.r#ref)),
            "warnAboutImportNamespaceCall"
        );
    }
    // TODO: maybeRewritePropertyAccess, js_parser.go:12939. NamespaceImportItems
    // needs byte keys and NamedImport needs to support a non-UTF-8 alias.
    pub(super) fn non_utf8_namespace_import(&mut self, _loc: Loc, _ns: Ref, _name: &'a [u8]) -> ast::LocRef {
        panic!("namespace imports with non-UTF-8 aliases")
    }
    // TODO: wrapInlinedEnum, ts_parser.go:2075.
    pub(super) fn wrap_inlined_enum(&self, value: Expr<'a>, comment: &'a [u8]) -> Expr<'a> {
        if comment.windows(2).any(|s| s == b"*/") {
            return value;
        }
        Expr { loc: value.loc, data: E::EInlinedEnum(self.alloc.new_box(EInlinedEnum { value, comment })) }
    }
    // TODO: captureThis, js_parser_lower.go:254.
    pub(super) fn capture_this(&mut self) -> Ref {
        panic!("captureThis")
    }
    // TODO: privateSymbolNeedsToBeLowered, js_parser_lower_class.go:14.
    pub(super) fn private_symbol_needs_to_be_lowered(&self, private: &EPrivateIdentifier) -> bool {
        let s = &self.symbols[private.r#ref.inner_index as usize];
        self.options.unsupported_js_features.has(compat::symbol_feature(s.kind))
            || s.flags.has(ast::PRIVATE_SYMBOL_MUST_BE_LOWERED)
    }
    // TODO: extractPrivateIndex, js_parser_lower_class.go:149.
    pub(super) fn extract_private_index(
        &self,
        target: &mut Expr<'a>,
    ) -> Option<(Expr<'a>, Loc, arena::Box<'a, EPrivateIdentifier>)> {
        if let E::EIndex(e) = &mut target.data {
            if matches!(&e.index.data,E::EPrivateIdentifier(p) if self.private_symbol_needs_to_be_lowered(p)) {
                let index = e.index.take();
                let E::EPrivateIdentifier(p) = index.data else { unreachable!() };
                return Some((e.target.take(), index.loc, p));
            }
        }
        None
    }
    // TODO: shouldLowerSuperPropertyAccess, js_parser_lower_class.go:251.
    pub(super) fn should_lower_super_property_access(&self, e: &Expr<'_>) -> bool {
        self.fn_or_arrow_data_visit.should_lower_super_property_access && matches!(e.data, E::ESuper(_))
    }
    // TODO: extractSuperProperty, js_parser_lower_class.go:160.
    pub(super) fn extract_super_property(&self, target: &mut Expr<'a>) -> Option<Expr<'a>> {
        match &mut target.data {
            E::EDot(e) if self.should_lower_super_property_access(&e.target) => Some(Expr {
                loc: e.name_loc,
                data: E::EString(self.alloc.new_box(EString {
                    value: self.alloc.slice(&helpers::string_to_utf16(e.name.as_bytes())),
                    ..Default::default()
                })),
            }),
            E::EIndex(e) if self.should_lower_super_property_access(&e.target) => Some(e.index.take()),
            _ => None,
        }
    }
    // TODO: maybeLowerSetBinOp, js_parser_lower.go:1896.
    pub(super) fn maybe_lower_set_bin_op(
        &mut self,
        left: &mut Expr<'a>,
        _op: OpCode,
        _right: &mut Expr<'a>,
    ) -> Option<Expr<'a>> {
        assert!(
            self.extract_private_index(left).is_none() && self.extract_super_property(left).is_none(),
            "maybeLowerSetBinOp"
        );
        None
    }
    // TODO: lowerPrivateGet, lowerPrivateSet, lowerPrivateBrandCheck and
    // lowerPrivateSetUnOp, js_parser_lower_class.go.
    pub(super) fn lower_private_get(
        &mut self,
        _target: Expr<'a>,
        _loc: Loc,
        _private: &EPrivateIdentifier,
    ) -> Expr<'a> {
        panic!("lowerPrivateGet")
    }
    pub(super) fn lower_private_set(
        &mut self,
        _target: Expr<'a>,
        _loc: Loc,
        _private: &EPrivateIdentifier,
        _value: Expr<'a>,
    ) -> Expr<'a> {
        panic!("lowerPrivateSet")
    }
    pub(super) fn lower_private_brand_check(
        &mut self,
        _target: Expr<'a>,
        _loc: Loc,
        _private: &EPrivateIdentifier,
    ) -> Expr<'a> {
        panic!("lowerPrivateBrandCheck")
    }
    pub(super) fn lower_private_set_un_op(
        &mut self,
        _target: Expr<'a>,
        _loc: Loc,
        _private: &EPrivateIdentifier,
        _op: OpCode,
    ) -> Expr<'a> {
        panic!("lowerPrivateSetUnOp")
    }
    // TODO: lowerSuperPropertyGet, lowerSuperPropertySet and
    // callSuperPropertyWrapper, js_parser_lower_class.go.
    pub(super) fn lower_super_property_get(&mut self, _loc: Loc, _key: Expr<'a>) -> Expr<'a> {
        panic!("lowerSuperPropertyGet")
    }
    pub(super) fn lower_super_property_set(&mut self, _loc: Loc, _key: Expr<'a>, _value: Expr<'a>) -> Expr<'a> {
        panic!("lowerSuperPropertySet")
    }
    pub(super) fn call_super_property_wrapper(&mut self, _loc: Loc, _key: Expr<'a>) -> Expr<'a> {
        panic!("callSuperPropertyWrapper")
    }
    // TODO: lowerNullishCoalescing, lowerExponentiationAssignmentOperator,
    // lowerNullishCoalescingAssignmentOperator and lowerLogicalAssignmentOperator,
    // js_parser_lower.go.
    pub(super) fn lower_nullish_coalescing(&mut self, _loc: Loc, _left: Expr<'a>, _right: Expr<'a>) -> Expr<'a> {
        panic!("lowerNullishCoalescing")
    }
    pub(super) fn lower_exponentiation_assignment_operator(&mut self, _loc: Loc, _e: &mut EBinary<'a>) -> Expr<'a> {
        panic!("lowerExponentiationAssignmentOperator")
    }
    pub(super) fn lower_nullish_coalescing_assignment_operator(
        &mut self,
        _loc: Loc,
        _e: &mut EBinary<'a>,
    ) -> Option<Expr<'a>> {
        assert!(
            !self.options.unsupported_js_features.has(compat::LOGICAL_ASSIGNMENT)
                && self.extract_private_index(&mut _e.left).is_none()
                && self.extract_super_property(&mut _e.left).is_none(),
            "lowerNullishCoalescingAssignmentOperator"
        );
        None
    }
    pub(super) fn lower_logical_assignment_operator(
        &mut self,
        _loc: Loc,
        _e: &mut EBinary<'a>,
        _op: OpCode,
    ) -> Option<Expr<'a>> {
        assert!(
            !self.options.unsupported_js_features.has(compat::LOGICAL_ASSIGNMENT)
                && self.extract_private_index(&mut _e.left).is_none()
                && self.extract_super_property(&mut _e.left).is_none(),
            "lowerLogicalAssignmentOperator"
        );
        None
    }
    // TODO: lowerObjectSpread, js_parser_lower.go.
    pub(super) fn lower_object_spread(&mut self, _loc: Loc, _e: arena::Box<'a, EObject<'a>>) -> Expr<'a> {
        assert!(
            !self.options.unsupported_js_features.has(compat::OBJECT_REST_SPREAD)
                || !_e.properties.iter().any(|p| p.kind == PropertySpread),
            "lowerObjectSpread"
        );
        Expr { loc: _loc, data: E::EObject(_e) }
    }
    // TODO: maybeLowerAwait, js_parser_lower.go:1069.
    pub(super) fn maybe_lower_await(&mut self, loc: Loc, e: arena::Box<'a, EAwait<'a>>) -> Expr<'a> {
        assert!(!self.options.unsupported_js_features.has(compat::ASYNC_AWAIT), "maybeLowerAwait");
        Expr { loc, data: E::EAwait(e) }
    }
}
impl<'a> Parser<'a> {
    // TODO: lowerOptionalChain, js_parser_lower.go:495. Handle the native
    // optional-chain path and dead-code elimination before lowering.
    pub(super) fn lower_optional_chain(
        &mut self,
        mut expr: Expr<'a>,
        _input: ExprIn<'a>,
        _child: ExprOut<'a>,
    ) -> (Expr<'a>, ExprOut<'a>) {
        let loc = expr.loc;
        let mut data = E::EUndefined(EUndefined);
        let mut value = &mut expr;
        let mut private = false;
        loop {
            let (next, start) = match &mut value.data {
                E::EDot(e) => {
                    let e = &mut **e;
                    (&mut e.target, e.optional_chain == OptionalChainStart)
                }
                E::EIndex(e) => {
                    let e = &mut **e;
                    private |=
                        matches!(&e.index.data,E::EPrivateIdentifier(p) if self.private_symbol_needs_to_be_lowered(p));
                    (&mut e.target, e.optional_chain == OptionalChainStart)
                }
                E::ECall(e) => {
                    let e = &mut **e;
                    (&mut e.target, e.optional_chain == OptionalChainStart)
                }
                E::EUnary(e) => {
                    data = E::EBoolean(EBoolean { value: true });
                    (&mut e.value, false)
                }
                _ => unreachable!(),
            };
            value = next;
            if start {
                break;
            }
        }
        let effects = if self.options.minify_syntax {
            to_null_or_undefined_with_side_effects(&value.data)
        } else if matches!(value.data, E::ENull(_) | E::EUndefined(_)) {
            Some((true, NoSideEffects))
        } else {
            None
        };
        if let Some((true, effects)) = effects {
            let mut result = Expr { loc, data };
            if effects == CouldHaveSideEffects {
                let left = make_helper_context(&|r| (self.ast_helpers)(&self.symbols, r)).simplify_unused_expr(
                    self.alloc,
                    value.take(),
                    self.options.unsupported_js_features,
                );
                result = join_with_comma(self.alloc, left, Some(result)).unwrap();
            }
            super::js_parser_visit_expr::binary::discard_expr(expr);
            return (result, ExprOut::default());
        }
        assert!(!private && !self.options.unsupported_js_features.has(compat::OPTIONAL_CHAIN), "lowerOptionalChain");
        (expr, ExprOut::default())
    }
}

impl<'a> Parser<'a> {
    // TODO: handleGlobPattern (js_parser.go:16617), when the argument could be a glob.
    pub(super) fn handle_glob_pattern(
        &mut self,
        expr: &Expr<'a>,
        _kind: ast::ImportKind,
        _phase: ast::ImportPhase,
        _prefix: &str,
        _assert_or_with: Option<Arc<ast::ImportAssertOrWith>>,
    ) -> Option<Expr<'a>> {
        match &expr.data {
            E::ETemplate(t) if t.tag_or_nil.is_none() => panic!("handleGlobPattern: template"),
            E::EBinary(b) if b.op == BinOpAdd => panic!("handleGlobPattern: addition"),
            _ => None,
        }
    }

    // TODO: Share convertSymbolUseToCall (js_parser.go:16834) with the remaining visit pass.
    pub(super) fn convert_symbol_use_to_call(&mut self, r: Ref, is_single_non_spread_arg_call: bool) {
        // Remove the normal symbol use
        let Some(part) = &mut self.current_part else { return };
        let usage = part.symbol_uses.entry(r).or_default();
        usage.count_estimate = usage.count_estimate.wrapping_sub(1);
        if usage.count_estimate == 0 {
            part.symbol_uses.remove(&r);
        }

        // Add a special symbol use instead
        let usage = part.symbol_call_uses.entry(r).or_default();
        usage.call_count_estimate = usage.call_count_estimate.wrapping_add(1);
        if is_single_non_spread_arg_call {
            usage.single_arg_non_spread_call_count_estimate =
                usage.single_arg_non_spread_call_count_estimate.wrapping_add(1);
        }
    }

    // TODO: Share maybeMarkKnownGlobalConstructorAsPure (js_parser.go:16929) with the remaining visit pass.
    pub(super) fn maybe_mark_known_global_constructor_as_pure(&self, e: &mut ENew<'a>) {
        let E::EIdentifier(id) = &e.target.data else { return };
        let symbol = &self.symbols[id.r#ref.inner_index as usize];
        if symbol.kind != ast::SymbolUnbound {
            return;
        }
        e.can_be_unwrapped_if_unused |= match symbol.original_name {
            b"WeakSet" | b"WeakMap" => match &e.args[..] {
                // "new WeakSet()" is pure
                [] => true,
                // "new WeakSet(null)" is pure
                // "new WeakSet(void 0)" is pure
                [Expr { data: E::ENull(_) | E::EUndefined(_), .. }] => true,
                // "new WeakSet([])" is pure
                // "new WeakSet([x])" is impure because an exception is thrown if "x" is not an object
                [Expr { data: E::EArray(arg), .. }] => arg.items.is_empty(),
                // "new WeakSet(x)" is impure because the iterator for "x" could have side effects
                _ => false,
            },
            b"Date" => match &e.args[..] {
                // "new Date()" is pure
                [] => true,
                // "new Date('')" is pure
                // "new Date(0)" is pure
                // "new Date(null)" is pure
                // "new Date(true)" is pure
                // "new Date(false)" is pure
                // "new Date(undefined)" is pure
                // "new Date(x)" is impure because converting "x" to a string could have side effects
                [arg] => matches!(
                    known_primitive_type(&arg.data),
                    PrimitiveNull | PrimitiveUndefined | PrimitiveBoolean | PrimitiveNumber | PrimitiveString
                ),
                _ => false,
            },
            // "new Set()" is pure
            // "new Set([a, b, c])" is pure
            // "new Set(null)" is pure
            // "new Set(void 0)" is pure
            // "new Set(x)" is impure because the iterator for "x" could have side effects
            b"Set" => matches!(&e.args[..], [] | [Expr { data: E::EArray(_) | E::ENull(_) | E::EUndefined(_), .. }]),
            b"Map" => match &e.args[..] {
                // "new Map()" is pure
                [] => true,
                // "new Map(null)" is pure
                // "new Map(void 0)" is pure
                [Expr { data: E::ENull(_) | E::EUndefined(_), .. }] => true,
                // "new Map([x])" is impure because "x[0]" could have side effects
                // "new Map([[a, b], [c, d]])" is pure
                [Expr { data: E::EArray(arg), .. }] => arg.items.iter().all(|item| matches!(item.data, E::EArray(_))),
                // "new Map(x)" is impure because the iterator for "x" could have side effects
                _ => false,
            },
            _ => false,
        };
    }

    // TODO: lowerParenthesizedOptionalChain (js_parser_lower.go:803).
    pub(super) fn lower_parenthesized_optional_chain(
        &mut self,
        _loc: Loc,
        _e: arena::Box<'a, ECall<'a>>,
        _out: ExprOut<'a>,
    ) -> Expr<'a> {
        panic!("lowerParenthesizedOptionalChain")
    }

    // TODO: maybeLowerSuperPropertyGetInsideCall (js_parser_lower_class.go:349).
    pub(super) fn maybe_lower_super_property_get_inside_call(&mut self, call: &mut ECall<'a>) {
        let target = match &call.target.data {
            E::EDot(e) => &e.target,
            E::EIndex(e) => &e.target,
            _ => return,
        };
        if self.fn_or_arrow_data_visit.should_lower_super_property_access && matches!(target.data, E::ESuper(_)) {
            panic!("maybeLowerSuperPropertyGetInsideCall")
        }
    }
}

// TODO: Share remapExprLocsInJSON (js_parser.go:16598) with the remaining visit pass.
pub(super) fn remap_expr_locs_in_json(expr: &mut Expr<'_>, table: &[logger::StringInJSTableEntry]) {
    expr.loc = logger::remap_string_in_js_loc(table, expr.loc);
    match &mut expr.data {
        E::EArray(e) => {
            e.close_bracket_loc = logger::remap_string_in_js_loc(table, e.close_bracket_loc);
            for item in &mut e.items {
                remap_expr_locs_in_json(item, table);
            }
        }
        E::EObject(e) => {
            e.close_brace_loc = logger::remap_string_in_js_loc(table, e.close_brace_loc);
            for prop in &mut e.properties {
                remap_expr_locs_in_json(&mut prop.key, table);
                if let Some(value) = &mut prop.value_or_nil {
                    remap_expr_locs_in_json(value, table);
                }
            }
        }
        _ => {}
    }
}

impl<'a> Parser<'a> {
    // TODO: lowerTemplateLiteral (js_parser_lower.go:1765).
    pub(super) fn lower_template_literal(
        &mut self,
        _loc: Loc,
        _e: arena::Box<'a, ETemplate<'a>>,
        _tag_this_func: Option<ThisArgFunc<'a>>,
        _tag_wrap_func: Option<ThisArgWrapFunc<'a>>,
    ) -> Expr<'a> {
        panic!("lowerTemplateLiteral")
    }
    // TODO: lowerFunction, js_parser_lower.go.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lower_function(
        &mut self,
        _is_async: &mut bool,
        _is_generator: Option<&mut bool>,
        _args: &mut arena::Vec<'a, Arg<'a>>,
        _body_loc: Loc,
        _body: &mut SBlock<'a>,
        _prefer_expr: Option<&mut bool>,
        _has_rest_arg: &mut bool,
        _is_arrow: bool,
    ) {
        panic!("lowerFunction")
    }
}
