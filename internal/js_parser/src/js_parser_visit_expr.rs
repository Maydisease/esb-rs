//! Expression visiting, js_parser.go:12549–16597.
use super::js_parser_visit_class::{is_unsightly_primitive, CaptureValueMode};
use super::js_parser_visit_stmts::{BindingOpts, PrependTempRefsOpts, StmtsKind};
use super::*;
use arena::CloneIn;
use js_ast::*;
#[path = "js_parser_visit_binary.rs"]
pub(super) mod binary;
#[path = "js_parser_visit_call.rs"]
mod call;
#[path = "js_parser_visit_jsx.rs"]
mod jsx;
#[path = "js_parser_visit_property.rs"]
mod property;

#[derive(Default, Clone, Copy)]
pub(super) struct ExprIn<'a> {
    // Note: Pass the parent context down directly instead of keeping aliases
    // to owned expression nodes in the parser and comparing Go pointers.
    pub(super) is_call_target: bool,
    pub(super) is_derived_class_ctor: bool,
    pub(super) is_delete_target: bool,
    pub(super) is_template_tag: bool,
    pub(super) is_dot_or_index_target: bool,
    pub(super) is_await_target: bool,
    pub(super) is_then_catch_target: bool,
    pub(super) is_stmt_expr: bool,
    pub(super) suspicious_logical_operator_inside_arrow: bool,
    pub(super) name_to_keep: &'a [u8],
    pub(super) is_method: bool,
    pub(super) is_lowered_private_method: bool,

    // This tells us if there are optional chain expressions (EDot, EIndex, or
    // ECall) that are chained on to this expression. Because of the way the AST
    // works, chaining expressions on to this expression means they are our
    // parent expressions.
    //
    // Some examples:
    //
    //   a?.b.c  // EDot
    //   a?.b[c] // EIndex
    //   a?.b()  // ECall
    //
    // Note that this is false if our parent is a node with a OptionalChain
    // value of OptionalChainStart. That means it's the start of a new chain, so
    // it's not considered part of this one.
    //
    // Some examples:
    //
    //   a?.b?.c   // EDot
    //   a?.b?.[c] // EIndex
    //   a?.b?.()  // ECall
    //
    // Also note that this is false if our parent is a node with a OptionalChain
    // value of OptionalChainNone. That means it's outside parentheses, which
    // means it's no longer part of the chain.
    //
    // Some examples:
    //
    //   (a?.b).c  // EDot
    //   (a?.b)[c] // EIndex
    //   (a?.b)()  // ECall
    //
    pub(super) has_chain_parent: bool,

    // If our parent is an ECall node with an OptionalChain value of
    // OptionalChainStart, then we will need to store the value for the "this" of
    // that call somewhere if the current expression is an optional chain that
    // ends in a property access. That's because the value for "this" will be
    // used twice: once for the inner optional chain and once for the outer
    // optional chain.
    //
    // Example:
    //
    //   // Original
    //   a?.b?.();
    //
    //   // Lowered
    //   var _a;
    //   (_a = a == null ? void 0 : a.b) == null ? void 0 : _a.call(a);
    //
    // In the example above we need to store "a" as the value for "this" so we
    // can substitute it back in when we call "_a" if "_a" is indeed present.
    // See also "thisArgFunc" and "thisArgWrapFunc" in "exprOut".
    pub(super) store_this_arg_for_parent_optional_chain: bool,

    // If true, string literals that match the current property mangling pattern
    // should be turned into ENameOfSymbol expressions, which will cause us to
    // rename them in the linker.
    pub(super) should_mangle_strings_as_props: bool,

    // Certain substitutions of identifiers are disallowed for assignment targets.
    // For example, we shouldn't transform "undefined = 1" into "void 0 = 1". This
    // isn't something real-world code would do but it matters for conformance
    // tests.
    pub(super) assign_target: js_ast::AssignTarget,
}
pub(super) type ThisArgFunc<'a> = Box<dyn FnMut(&mut Parser<'a>) -> Expr<'a> + 'a>;
pub(super) type ThisArgWrapFunc<'a> = Box<dyn FnMut(Expr<'a>) -> Expr<'a> + 'a>;
#[derive(Default)]
pub(super) struct ExprOut<'a> {
    // Note: Carry the namespace data with its target instead of sharing the target node.
    pub(super) ts_namespace: Option<TSNamespaceMemberData<'a>>,
    // If our parent is an ECall node with an OptionalChain value of
    // OptionalChainContinue, then we may need to return the value for "this"
    // from this node or one of this node's children so that the parent that is
    // the end of the optional chain can use it.
    //
    // Example:
    //
    //   // Original
    //   a?.b?.().c();
    //
    //   // Lowered
    //   var _a;
    //   (_a = a == null ? void 0 : a.b) == null ? void 0 : _a.call(a).c();
    //
    // The value "_a" for "this" must be passed all the way up to the call to
    // ".c()" which is where the optional chain is lowered. From there it must
    // be substituted as the value for "this" in the call to ".b?.()". See also
    // "storeThisArgForParentOptionalChain" in "exprIn".
    pub(super) this_arg_func: Option<ThisArgFunc<'a>>,
    pub(super) this_arg_wrap_func: Option<ThisArgWrapFunc<'a>>,

    // True if the child node is an optional chain node (EDot, EIndex, or ECall
    // with an IsOptionalChain value of true)
    pub(super) child_contains_optional_chain: bool,

    // If true and this is used as a call target, the whole call expression
    // must be replaced with undefined.
    pub(super) call_must_be_replaced_with_undefined: bool,
    pub(super) method_call_must_be_replaced_with_undefined: bool,
}

pub(super) fn is_simple_parameter_list(args: &[Arg<'_>], has_rest_arg: bool) -> bool {
    if has_rest_arg {
        return false;
    }
    for arg in args {
        if !matches!(arg.binding.data, B::BIdentifier(_)) || arg.default_or_nil.is_some() {
            return false;
        }
    }
    true
}
pub(super) fn fn_body_contains_use_strict(body: &[Stmt<'_>]) -> Option<Loc> {
    for stmt in body {
        match &stmt.data {
            S::SComment(_) => continue,
            S::SDirective(s) => {
                if helpers::utf16_equals_string(s.value, "use strict") {
                    return Some(stmt.loc);
                }
            }
            _ => return None,
        }
    }
    None
}
#[derive(Default)]
pub(super) struct VisitArgsOpts<'b, 'a> {
    pub(super) body: &'b [Stmt<'a>],
    pub(super) decorator_scope: Option<ScopeId>,
    pub(super) has_rest_arg: bool,
    // This is true if the function is an arrow function or a method
    pub(super) is_unique_formal_parameters: bool,
}
impl<'a> Parser<'a> {
    pub(super) fn visit_args(&mut self, args: &mut [Arg<'a>], opts: VisitArgsOpts<'_, 'a>) {
        let use_strict_loc = fn_body_contains_use_strict(opts.body);
        let has_simple_args = is_simple_parameter_list(args, opts.has_rest_arg);
        // Section 15.2.1 Static Semantics: Early Errors: "It is a Syntax Error if
        // FunctionBodyContainsUseStrict of FunctionBody is true and
        // IsSimpleParameterList of FormalParameters is false."
        if let Some(loc) = use_strict_loc.filter(|_| !has_simple_args) {
            self.log.add_error(
                Some(&mut self.tracker),
                self.source.range_of_string(loc),
                "Cannot use a \"use strict\" directive in a function with a non-simple parameter list",
            );
        }
        // Section 15.1.1 Static Semantics: Early Errors: "Multiple occurrences of
        // the same BindingIdentifier in a FormalParameterList is only allowed for
        // functions which have simple parameter lists and which are not defined in
        // strict mode code."
        let mut duplicate_arg_check =
            (opts.is_unique_formal_parameters || use_strict_loc.is_some() || !has_simple_args || self.is_strict_mode())
                .then(HashMap::default);
        for arg in args {
            if let Some(scope) = opts.decorator_scope {
                self.visit_decorators(&mut arg.decorators, scope);
            }
            self.visit_binding(&mut arg.binding, BindingOpts { duplicate_arg_check: duplicate_arg_check.as_mut() });
            if let Some(e) = &mut arg.default_or_nil {
                *e = self.visit_expr(e.take());
            }
        }
    }

    fn is_dot_or_index_define_match<T: AsRef<str>>(&mut self, mut expr: &Expr<'a>, mut parts: &[T]) -> bool {
        // Note: Walk the chain iteratively to bound stack use for long paths.
        loop {
            match &expr.data {
                E::EDot(e) if parts.len() > 1 => {
                    // Intermediates must be dot expressions
                    let last = parts.len() - 1;
                    if parts[last].as_ref() != e.name {
                        return false;
                    }
                    parts = &parts[..last];
                    expr = &e.target;
                }
                E::EIndex(e) if parts.len() > 1 => {
                    let E::EString(s) = &e.index.data else { return false };
                    let last = parts.len() - 1;
                    if parts[last].as_ref().as_bytes() != helpers::utf16_to_string(s.value) {
                        return false;
                    }
                    parts = &parts[..last];
                    expr = &e.target;
                }
                // Allow matching on top-level "this"
                E::EThis(_) if !self.fn_only_data_visit.is_this_nested => {
                    return parts.len() == 1 && parts[0].as_ref() == "this"
                }
                // Allow matching on "import.meta"
                E::EImportMeta(_) => {
                    return parts.len() == 2 && parts[0].as_ref() == "import" && parts[1].as_ref() == "meta"
                }
                // The last expression must be an identifier
                E::EIdentifier(e) if parts.len() == 1 => {
                    // The name must match
                    let name = self.load_name_from_ref(e.r#ref);
                    if name != parts[0].as_ref().as_bytes() {
                        return false;
                    }
                    let result = self.find_symbol(expr.loc, name);
                    // The "findSymbol" function also marks this symbol as used. But that's
                    // never what we want here because we're just peeking to see what kind of
                    // symbol it is to see if it's a match. If it's not a match, it will be
                    // re-resolved again later and marked as used there. So we don't want to
                    // mark it as used twice.
                    self.ignore_usage(result.r#ref);
                    // We must not be in a "with" statement scope
                    if result.is_inside_with_scope {
                        return false;
                    }
                    // The last symbol must be unbound or injected
                    return self.symbols[result.r#ref.inner_index as usize].kind.is_unbound_or_injected();
                }
                _ => return false,
            }
        }
    }

    fn instantiate_define_expr(
        &mut self,
        loc: Loc,
        expr: &config::DefineExpr<'a>,
        mut opts: IdentifierOpts,
    ) -> Expr<'a> {
        if let Some(c) = &expr.constant {
            // Note: Go shares the configured constant across substitutions. Each
            // output node needs its own owner, but the literal contents are shared.
            use config::DefineConstant as C;
            return Expr {
                loc,
                data: match c {
                    C::EUndefined(e) => E::EUndefined(*e),
                    C::ENull(e) => E::ENull(*e),
                    C::ENumber(e) => E::ENumber(*e),
                    C::EBoolean(e) => E::EBoolean(*e),
                    C::EString(e) => E::EString(self.alloc.new_box(e.clone_in(self.alloc))),
                    C::EBigInt(e) => E::EBigInt(self.alloc.new_box(e.clone_in(self.alloc))),
                },
            };
        }
        if expr.injected_define_index.is_valid() {
            let r = self.injected_define_symbols[expr.injected_define_index.get_index() as usize];
            self.record_usage(r);
            return self.visit_identifier_ref(loc, r);
        }
        let parts = &expr.parts;
        let Some(last) = parts.last() else { return Expr::default() };
        // Check both user-specified defines and known globals
        if opts.match_against_defines {
            // Make sure define resolution is not recursive
            opts.match_against_defines = false;
            // Substitute user-specified defines
            let defines = self.options.defines.as_ref().unwrap().clone();
            if let Some(list) = defines.dot_defines.get(last) {
                for define in list {
                    if let Some(d) = &define.define_expr {
                        if define.key_parts == *parts {
                            return self.instantiate_define_expr(loc, d, opts);
                        }
                    }
                }
            }
        }
        // Check injected dot names
        if let Some(name) =
            self.injected_dot_names.get(last.as_str()).and_then(|names| names.iter().find(|n| n.parts == *parts))
        {
            let name = InjectedDotName { parts: name.parts.clone(), injected_define_index: name.injected_define_index };
            return self.instantiate_inject_dot_name(loc, &name, opts.assign_target);
        }
        // Generate an identifier for the first part
        let first_part = parts[0].as_str();
        let mut parts = &parts[1..];
        let mut value = match first_part {
            "NaN" => Expr { loc, data: E::ENumber(ENumber { value: f64::from_bits(0x7ff8000000000001) }) },
            "Infinity" => Expr { loc, data: E::ENumber(ENumber { value: f64::INFINITY }) },
            "null" => Expr { loc, data: E::ENull(ENull) },
            "undefined" => Expr { loc, data: E::EUndefined(EUndefined) },
            "this" => self
                .value_for_this(loc, false, AssignTargetNone, false, false)
                .unwrap_or(Expr { loc, data: E::EThis(EThis) }),
            "import" if parts.first().is_some_and(|x| x == "meta") => {
                parts = &parts[1..];
                self.value_for_import_meta(loc).unwrap_or(Expr { loc, data: E::EImportMeta(EImportMeta::default()) })
            }
            _ => {
                let result = self.find_symbol(loc, self.alloc.slice(first_part.as_bytes()));
                self.handle_identifier(
                    loc,
                    self.alloc.new_box(EIdentifier {
                        r#ref: result.r#ref,
                        must_keep_due_to_with_stmt: result.is_inside_with_scope,
                        // Enable tree shaking
                        can_be_removed_if_unused: true,
                        ..Default::default()
                    }),
                    opts,
                )
            }
        };
        // Build up a chain of property access expressions for subsequent parts
        let mut ns = self.ts_namespace_member_data.take();
        for part in parts {
            let part = self.alloc.str(part);
            if let Some(e) = self.maybe_rewrite_property_access(
                loc,
                AssignTargetNone,
                false,
                &mut value,
                part.as_bytes(),
                loc,
                false,
                false,
                false,
                &mut ns,
            ) {
                value = e;
            } else if self.is_mangled_prop(part.as_bytes()) {
                value = Expr {
                    loc,
                    data: E::EIndex(self.alloc.new_box(EIndex {
                        target: value,
                        index: Expr {
                            loc,
                            data: E::ENameOfSymbol(self.alloc.new_box(ENameOfSymbol {
                                r#ref: self.symbol_for_mangled_prop(part.as_bytes()),
                                ..Default::default()
                            })),
                        },
                        ..Default::default()
                    })),
                };
            } else {
                value = Expr {
                    loc,
                    data: E::EDot(self.alloc.new_box(EDot {
                        target: value,
                        name: part,
                        name_loc: loc,
                        // Enable tree shaking
                        can_be_removed_if_unused: true,
                        ..Default::default()
                    })),
                };
            }
        }
        self.ts_namespace_member_data = ns;
        value
    }

    fn instantiate_inject_dot_name(
        &mut self,
        loc: Loc,
        name: &InjectedDotName<'a>,
        assign_target: AssignTarget,
    ) -> Expr<'a> {
        // Note: We don't need to "ignoreRef" on the underlying identifier
        // because we have only parsed it but not visited it yet
        let r = self.injected_define_symbols[name.injected_define_index as usize];
        self.record_usage(r);
        if assign_target != AssignTargetNone {
            if let Some(where_) = self.injected_symbol_sources.get(&r) {
                let range = js_lexer::range_of_identifier(self.source, loc);
                let mut tracker = logger::make_line_column_tracker(Some(&where_.source));
                let joined = go_std::strconv::quote_str(&name.parts.join("."));
                let path = go_std::strconv::quote_str(where_.source.pretty_paths.select(self.options.log_path_style));
                self.log.add_error_with_notes(
                    Some(&mut self.tracker),
                    range,
                    format!("Cannot assign to {joined} because it's an import from an injected file"),
                    vec![tracker.msg_data(
                        js_lexer::range_of_identifier(&where_.source, where_.loc),
                        format!("The symbol {joined} was exported from {path} here:"),
                    )],
                );
            }
        }
        self.visit_identifier_ref(loc, r)
    }

    pub(super) fn visit_identifier_ref(&self, loc: Loc, r: Ref) -> Expr<'a> {
        Expr { loc, data: E::EIdentifier(self.alloc.new_box(EIdentifier { r#ref: r, ..Default::default() })) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeofStringOrder {
    OnlyCheckOriginalOrder,
    CheckBothOrders,
}
impl<'a> Parser<'a> {
    pub(super) fn warn_about_typeof_and_string(&mut self, a: &Expr<'a>, b: &Expr<'a>, order: TypeofStringOrder) {
        if cfg!(feature = "wasm-slim") {
            return;
        }
        let (a, b) = if order == TypeofStringOrder::CheckBothOrders && matches!(a.data, E::EString(_)) {
            (b, a)
        } else {
            (a, b)
        };
        if matches!(&a.data,E::EUnary(e) if e.op==UnOpTypeof) {
            if let E::EString(s) = &b.data {
                let value = helpers::utf16_to_string(s.value);
                match value.as_slice() {
                    b"undefined" | b"object" | b"boolean" | b"number" | b"bigint" | b"string" | b"symbol"
                    | b"function" | b"unknown" => {}
                    _ => {
                        // Warn about typeof comparisons with values that will never be
                        // returned. Here's an example of code with this problem:
                        // https://github.com/olifolkerd/tabulator/issues/2962
                        let r = self.source.range_of_string(b.loc);
                        let text = format!(
                            "The \"typeof\" operator will never evaluate to {}",
                            go_std::strconv::quote(&value)
                        );
                        let kind =
                            if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                        let mut notes = Vec::new();
                        if value == b"null" {
                            notes.push(logger::MsgData {
                                text: concat!(
                        "The expression \"typeof x\" actually evaluates to \"object\" in JavaScript, not \"null\". ",
                        "You need to use \"x === null\" to test for null.")
                                .into(),
                                ..Default::default()
                            });
                        }
                        self.log.add_id_with_notes(
                            logger::MSG_ID_JS_IMPOSSIBLE_TYPEOF,
                            kind,
                            Some(&mut self.tracker),
                            r,
                            text,
                            notes,
                        );
                    }
                }
            }
        }
    }
    pub(super) fn warn_about_equality_check(&mut self, op: &str, value: &Expr<'_>, after_op_loc: Loc) -> bool {
        if cfg!(feature = "wasm-slim") {
            return false;
        }
        let kind = if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
        let (id, r, text, note) = match &value.data {
            // "0 === -0" is true in JavaScript. Here's an example of code with this
            // problem: https://github.com/mrdoob/three.js/pull/11183
            E::ENumber(e) if e.value == 0.0 && e.value.is_sign_negative() => {
                let mut r = Range { loc: value.loc, len: 0 };
                if self.source.contents.get(r.loc.start as usize) == Some(&b'-') {
                    r.len = self.source.range_of_number(Loc { start: r.loc.start + 1 }).len + 1;
                }
                let text = if op == "case" {
                    "Comparison with -0 using a case clause will also match 0".into()
                } else {
                    format!(
                        "Comparison with -0 using the {} operator will also match 0",
                        go_std::strconv::quote_str(op)
                    )
                };
                (logger::MSG_ID_JS_EQUALS_NEGATIVE_ZERO,r,text,concat!("Floating-point equality is defined such that 0 and -0 are equal, so \"x === -0\" returns true for both 0 and -0. ",
                    "You need to use \"Object.is(x, -0)\" instead to test for -0."))
            }
            // "NaN === NaN" is false in JavaScript
            E::ENumber(e) if e.value.is_nan() => {
                let text = if op == "case" {
                    "This case clause will never be evaluated because equality with NaN is always false".into()
                } else {
                    format!(
                        "Comparison with NaN using the {} operator here is always {}",
                        go_std::strconv::quote_str(op),
                        op.starts_with('!')
                    )
                };
                (logger::MSG_ID_JS_EQUALS_NA_N,self.source.range_of_operator_before(after_op_loc,op),text,concat!("Floating-point equality is defined such that NaN is never equal to anything, so \"x === NaN\" always returns false. ",
                    "You need to use \"Number.isNaN(x)\" instead to test for NaN."))
            }
            // This warning only applies to strict equality because loose equality can
            // cause string conversions. For example, "x == []" is true if x is the
            // empty string. Here's an example of code with this problem:
            // https://github.com/aws/aws-sdk-js/issues/3325
            E::EArray(_) | E::EArrow(_) | E::EClass(_) | E::EFunction(_) | E::EObject(_) | E::ERegExp(_)
                if op.len() > 2 =>
            {
                let text = if op == "case" {
                    "This case clause will never be evaluated because the comparison is always false".into()
                } else {
                    format!(
                        "Comparison using the {} operator here is always {}",
                        go_std::strconv::quote_str(op),
                        op.starts_with('!')
                    )
                };
                (logger::MSG_ID_JS_EQUALS_NEW_OBJECT,self.source.range_of_operator_before(after_op_loc,op),text,concat!("Equality with a new object is always false in JavaScript because the equality operator tests object identity. ",
                    "You need to write code to compare the contents of the object instead. ",
                    "For example, use \"Array.isArray(x) && x.length === 0\" instead of \"x === []\" to test for an empty array."))
            }
            _ => return false,
        };
        self.log.add_id_with_notes(
            id,
            kind,
            Some(&mut self.tracker),
            r,
            text,
            vec![logger::MsgData { text: note.into(), ..Default::default() }],
        );
        true
    }

    pub(super) fn visit_expr(&mut self, expr: Expr<'a>) -> Expr<'a> {
        self.visit_expr_in_out(expr, ExprIn::default()).0
    }

    pub(super) fn value_for_this(
        &mut self,
        loc: Loc,
        should_log: bool,
        assign_target: AssignTarget,
        is_call_target: bool,
        is_delete_target: bool,
    ) -> Option<Expr<'a>> {
        // Substitute "this" if we're inside a static class context
        if self.fn_only_data_visit.should_replace_this_with_inner_class_name_ref {
            let r = self.fn_only_data_visit.inner_class_name_ref.unwrap();
            self.record_usage(r);
            return Some(self.visit_identifier_ref(loc, r));
        }
        // Is this a top-level use of "this"?
        if !self.fn_only_data_visit.is_this_nested {
            // Substitute user-specified defines
            if let Some(d) = self
                .options
                .defines
                .as_ref()
                .unwrap()
                .identifier_defines
                .get("this")
                .and_then(|d| d.define_expr.clone())
            {
                return Some(self.instantiate_define_expr(
                    loc,
                    &d,
                    IdentifierOpts { assign_target, is_call_target, is_delete_target, ..Default::default() },
                ));
            }
            // Otherwise, replace top-level "this" with either "undefined" or "exports"
            if self.is_file_considered_to_have_esm_exports {
                // Warn about "this" becoming undefined, but only once per file
                if !cfg!(feature = "wasm-slim")
                    && should_log
                    && !self.message_about_this_is_undefined
                    && !self.fn_only_data_visit.silence_message_about_this_being_undefined
                {
                    self.message_about_this_is_undefined = true;
                    let mut data = self.tracker.msg_data(
                        js_lexer::range_of_identifier(self.source, loc),
                        "Top-level \"this\" will be replaced with undefined since this file is an ECMAScript module",
                    );
                    data.location.as_mut().unwrap().suggestion = "undefined".into();
                    let (_, notes) = self.why_es_module();
                    self.log.add_msg_id(
                        logger::MSG_ID_JS_THIS_IS_UNDEFINED_IN_ESM,
                        logger::Msg { kind: logger::Debug, data, notes, ..Default::default() },
                    );
                }
                // In an ES6 module, "this" is supposed to be undefined. Instead of
                // doing this at runtime using "fn.call(undefined)", we do it at
                // compile time using expression substitution here.
                return Some(Expr { loc, data: E::EUndefined(EUndefined) });
            } else if !self.is_pass_through_mode() {
                // In a CommonJS module, "this" is supposed to be the same as "exports".
                // Instead of doing this at runtime using "fn.call(module.exports)", we
                // do it at compile time using expression substitution here.
                self.record_usage(self.exports_ref);
                return Some(self.visit_identifier_ref(loc, self.exports_ref));
            }
        }
        None
    }
    fn value_for_import_meta(&mut self, loc: Loc) -> Option<Expr<'a>> {
        if self.options.unsupported_js_features.has(compat::IMPORT_META)
            || (!self.is_pass_through_mode() && !self.options.output_format.keep_esm_import_export_syntax())
        {
            // Generate the variable if it doesn't exist yet
            if self.import_meta_ref == ast::INVALID_REF {
                self.import_meta_ref = self.new_symbol(ast::SymbolOther, b"import_meta");
                self.scopes[self.module_scope].generated.push(self.import_meta_ref);
            }
            // Replace "import.meta" with a reference to the symbol
            self.record_usage(self.import_meta_ref);
            return Some(self.visit_identifier_ref(loc, self.import_meta_ref));
        }
        None
    }
}
fn loc_after_op(e: &EBinary<'_>) -> Loc {
    if e.left.loc.start < e.right.loc.start {
        e.right.loc
    } else {
        // Handle the case when we have transposed the operands
        e.left.loc
    }
}
impl Parser<'_> {
    fn is_valid_assignment_target(&self, expr: &Expr<'_>) -> bool {
        match &expr.data {
            E::EIdentifier(e) => !self.is_strict_mode() || !is_eval_or_arguments(self.load_name_from_ref(e.r#ref)),
            E::EDot(e) => e.optional_chain == OptionalChainNone,
            E::EIndex(e) => e.optional_chain == OptionalChainNone,
            // Don't worry about recursive checking for objects and arrays. This will
            // already be handled naturally by passing down the assign target flag.
            E::EObject(e) => !e.is_parenthesized,
            E::EArray(e) => !e.is_parenthesized,
            _ => false,
        }
    }
}
fn contains_closing_script_tag(mut text: &[u8]) -> bool {
    while let Some(i) = text.windows(2).position(|w| w == b"</") {
        text = &text[i + 2..];
        if text.len() >= 6 && text[..6].eq_ignore_ascii_case(b"script") {
            return true;
        }
    }
    false
}

impl<'a> Parser<'a> {
    fn is_unsupported_regular_expression<'b>(&mut self, loc: Loc, value: &'b [u8]) -> (&'b [u8], &'b [u8], bool) {
        let end = value.iter().rposition(|&b| b == b'/').unwrap();
        let pattern = &value[1..end];
        let flags = &value[end + 1..];
        let is_unicode = flags.contains(&b'u');
        let mut paren_depth = 0;
        let mut i = 0;
        let features = self.options.unsupported_js_features;
        let mut unsupported = None;
        // Do a simple scan for unsupported features assuming the regular expression
        // is valid. This doesn't do a full validation of the regular expression
        // because regular expression grammar is complicated. If it contains a syntax
        // error that we don't catch, then we will just generate output code with a
        // syntax error. Garbage in, garbage out.
        while i < pattern.len() {
            let c = pattern[i];
            i += 1;
            match c {
                b'[' => {
                    while i < pattern.len() {
                        let c = pattern[i];
                        i += 1;
                        match c {
                            b']' => break,
                            b'\\' => i += 1, // Skip the escaped character
                            _ => {}
                        }
                    }
                }
                b'(' => {
                    let tail = &pattern[i..];
                    if tail.starts_with(b"?<=") || tail.starts_with(b"?<!") {
                        if features.has(compat::REGEXP_LOOKBEHIND_ASSERTIONS) {
                            unsupported = Some((
                                "Lookbehind assertions in regular expressions are not available".to_owned(),
                                Range { loc: Loc { start: loc.start + i as i32 + 1 }, len: 3 },
                            ));
                            break;
                        }
                    } else if tail.starts_with(b"?<") && features.has(compat::REGEXP_NAMED_CAPTURE_GROUPS) {
                        if let Some(j) = tail.iter().position(|&c| c == b'>') {
                            unsupported = Some((
                                "Named capture groups in regular expressions are not available".to_owned(),
                                Range { loc: Loc { start: loc.start + i as i32 + 1 }, len: j as i32 + 1 },
                            ));
                            break;
                        }
                    }
                    paren_depth += 1;
                }
                b')' => {
                    if paren_depth == 0 {
                        let r = Range { loc: Loc { start: loc.start + i as i32 }, len: 1 };
                        self.log.add_error(Some(&mut self.tracker), r, "Unexpected \")\" in regular expression");
                        return (pattern, flags, false);
                    }
                    paren_depth -= 1;
                }
                b'\\' => {
                    let tail = &pattern[i..];
                    if is_unicode
                        && (tail.starts_with(b"p{") || tail.starts_with(b"P{"))
                        && features.has(compat::REGEXP_UNICODE_PROPERTY_ESCAPES)
                    {
                        if let Some(j) = tail.iter().position(|&c| c == b'}') {
                            unsupported = Some((
                                "Unicode property escapes in regular expressions are not available".to_owned(),
                                Range { loc: Loc { start: loc.start + i as i32 }, len: j as i32 + 2 },
                            ));
                            break;
                        }
                    }
                    i += 1; // Skip the escaped character
                }
                _ => {}
            }
        }
        if unsupported.is_none() {
            for (i, c) in go_std::utf8::runes(flags) {
                match c {
                    'g' | 'i' | 'm' => continue, // These are part of ES5 and are always supported
                    's' if !features.has(compat::REGEXP_DOT_ALL_FLAG) => continue, // ES2018
                    'y' | 'u' if !features.has(compat::REGEXP_STICKY_AND_UNICODE_FLAGS) => continue, // ES2018
                    'd' if !features.has(compat::REGEXP_MATCH_INDICES) => continue, // ES2022
                    // This is from a proposal: https://github.com/tc39/proposal-regexp-v-flag
                    'v' if !features.has(compat::REGEXP_SET_NOTATION) => continue,
                    _ => {} // Unknown flags are never supported
                }
                let r = Range { loc: Loc { start: loc.start + (end + 1) as i32 + i as i32 }, len: 1 };
                unsupported = Some((format!("The regular expression flag \"{c}\" is not available"), r));
                break;
            }
        }
        if let Some((what, r)) = unsupported {
            if !cfg!(feature = "wasm-slim") {
                let where_ = config::pretty_print_target_environment(
                    &self.options.original_target_env,
                    self.options.unsupported_js_feature_overrides_mask,
                );
                self.log.add_id_with_notes(
                    logger::MSG_ID_JS_UNSUPPORTED_REG_EXP,
                    logger::Debug,
                    Some(&mut self.tracker),
                    r,
                    format!("{what} in {where_}"),
                    vec![logger::MsgData {
                        text: concat!(
                            "This regular expression literal has been converted to a \"new RegExp()\" constructor ",
                            "to avoid generating code with a syntax error. However, you will need to include a ",
                            "polyfill for \"RegExp\" for your code to have the correct behavior at run-time."
                        )
                        .into(),
                        ..Default::default()
                    }],
                );
            }
            return (pattern, flags, true);
        }
        (pattern, flags, false)
    }

    // This function takes "exprIn" as input from the caller and produces "exprOut"
    // for the caller to pass along extra data. This is mostly for optional chaining.
    pub(super) fn visit_expr_in_out(&mut self, mut expr: Expr<'a>, input: ExprIn<'a>) -> (Expr<'a>, ExprOut<'a>) {
        let loc = expr.loc;
        if input.assign_target != AssignTargetNone && !self.is_valid_assignment_target(&expr) {
            self.log.add_error(Some(&mut self.tracker), Range { loc, len: 0 }, "Invalid assignment target");
        }
        // Note: Anything added before or after this switch statement will be bypassed
        // when visiting nested "EBinary" nodes due to stack overflow mitigations for
        // deeply-nested ASTs. If anything like that is added, care must be taken that
        // it doesn't affect these mitigations by ensuring that the mitigations are not
        // applied in those cases (e.g. by adding an additional conditional check).
        match expr.data {
            E::ENull(_) | E::ESuper(_) | E::EBoolean(_) | E::EUndefined(_) | E::EJSXText(_) => {}
            E::EBigInt(_) => {
                if self.options.unsupported_js_features.has(compat::BIGINT) {
                    // For ease of implementation, the actual reference of the "BigInt"
                    // symbol is deferred to print time. That means we don't have to
                    // special-case the "BigInt" constructor in side-effect computations
                    // and future big integer constant folding (of which there isn't any
                    // at the moment).
                    self.mark_syntax_feature(compat::BIGINT, self.source.range_of_number(loc));
                    let r = self.make_big_int_ref();
                    self.record_usage(r);
                }
            }
            E::ENameOfSymbol(ref mut e) => e.r#ref = self.symbol_for_mangled_prop(self.load_name_from_ref(e.r#ref)),
            E::ERegExp(ref e) => {
                // "/pattern/flags" => "new RegExp('pattern', 'flags')"
                let (pattern, flags, unsupported) = self.is_unsupported_regular_expression(loc, e.value);
                if unsupported {
                    let string = |start, value: &[u8]| Expr {
                        loc: Loc { start },
                        data: E::EString(self.alloc.new_box(EString {
                            value: self.alloc.slice(&helpers::string_to_utf16(value)),
                            ..Default::default()
                        })),
                    };
                    let mut args = self.alloc.vec_from_iter([string(loc.start + 1, pattern)]);
                    if !flags.is_empty() {
                        args.push(self.alloc, string(loc.start + pattern.len() as i32 + 2, flags))
                    }
                    let r = self.make_reg_exp_ref();
                    self.record_usage(r);
                    expr.data = E::ENew(self.alloc.new_box(ENew {
                        target: self.visit_identifier_ref(loc, r),
                        args,
                        close_paren_loc: Loc { start: loc.start + e.value.len() as i32 },
                        ..Default::default()
                    }));
                }
            }
            E::ENewTarget(e) => {
                if !self.fn_only_data_visit.is_new_target_allowed {
                    self.log.add_error(Some(&mut self.tracker), e.range, "Cannot use \"new.target\" here:");
                }
            }
            E::EString(ref e) => {
                if e.legacy_octal_loc.start > 0 {
                    if e.prefer_template {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            self.source.range_of_legacy_octal_escape(e.legacy_octal_loc),
                            "Legacy octal escape sequences cannot be used in template literals",
                        );
                    } else if self.is_strict_mode() {
                        self.mark_strict_mode_feature(
                            StrictModeFeature::LegacyOctalEscape,
                            self.source.range_of_legacy_octal_escape(e.legacy_octal_loc),
                            b"",
                        );
                    }
                }
                if input.should_mangle_strings_as_props && self.options.mangle_quoted && !e.prefer_template {
                    let name = self.alloc.slice(&helpers::utf16_to_string(e.value));
                    if self.is_mangled_prop(name) {
                        expr.data = E::ENameOfSymbol(self.alloc.new_box(ENameOfSymbol {
                            r#ref: self.symbol_for_mangled_prop(name),
                            has_property_key_comment: e.has_property_key_comment,
                        }));
                    }
                }
            }
            E::ENumber(_) => {
                if self.is_strict_mode() {
                    if let Some(&r) = self.legacy_octal_literals.get(&loc) {
                        self.mark_strict_mode_feature(StrictModeFeature::LegacyOctalLiteral, r, b"");
                    }
                }
            }
            E::EThis(_) => {
                self.fn_only_data_visit.has_this_usage = true;
                // Note: Preserve the argument order at this call site in Go.
                if let Some(value) =
                    self.value_for_this(loc, true, input.assign_target, input.is_delete_target, input.is_call_target)
                {
                    return (value, ExprOut::default());
                }
                // Capture "this" inside arrow functions that will be lowered into normal
                // function expressions for older language environments
                if self.fn_or_arrow_data_visit.is_arrow
                    && self.options.unsupported_js_features.has(compat::ARROW)
                    && self.fn_only_data_visit.is_this_nested
                {
                    let r = self.capture_this();
                    expr = self.visit_identifier_ref(loc, r);
                }
            }
            E::EImportMeta(e) => {
                // Check both user-specified defines and known globals
                let defines = self.options.defines.as_ref().unwrap().clone();
                if let Some(list) = defines.dot_defines.get("meta") {
                    for define in list {
                        if self.is_dot_or_index_define_match(&expr, &define.key_parts) {
                            // Substitute user-specified defines
                            if let Some(d) = &define.define_expr {
                                return (
                                    self.instantiate_define_expr(
                                        loc,
                                        d,
                                        IdentifierOpts {
                                            assign_target: input.assign_target,
                                            is_call_target: input.is_call_target,
                                            is_delete_target: input.is_delete_target,
                                            ..Default::default()
                                        },
                                    ),
                                    ExprOut::default(),
                                );
                            }
                        }
                    }
                }
                // Check injected dot names
                if let Some(names) = self.injected_dot_names.get("meta") {
                    for i in 0..names.len() {
                        let name = &self.injected_dot_names["meta"][i];
                        let name = InjectedDotName {
                            parts: name.parts.clone(),
                            injected_define_index: name.injected_define_index,
                        };
                        if self.is_dot_or_index_define_match(&expr, &name.parts) {
                            // Note: We don't need to "ignoreRef" on the underlying identifier
                            // because we have only parsed it but not visited it yet
                            return (
                                self.instantiate_inject_dot_name(loc, &name, input.assign_target),
                                ExprOut::default(),
                            );
                        }
                    }
                }
                // Warn about "import.meta" if it's not replaced by a define
                let r = Range { loc, len: e.range_len };
                if self.options.unsupported_js_features.has(compat::IMPORT_META) {
                    self.mark_syntax_feature(compat::IMPORT_META, r);
                } else if !self.is_pass_through_mode() && !self.options.output_format.keep_esm_import_export_syntax() {
                    let kind =
                        if self.suppress_warnings_about_weird_code || self.fn_or_arrow_data_visit.try_body_count > 0 {
                            logger::Debug
                        } else {
                            logger::Warning
                        };
                    self.log.add_id_with_notes(
                        logger::MSG_ID_JS_EMPTY_IMPORT_META,
                        kind,
                        Some(&mut self.tracker),
                        r,
                        format!(
                            "\"import.meta\" is not available with the {} output format and will be empty",
                            go_std::strconv::quote_str(self.options.output_format.string())
                        ),
                        vec![logger::MsgData {
                            text: "You need to set the output format to \"esm\" for \"import.meta\" to work correctly."
                                .into(),
                            ..Default::default()
                        }],
                    );
                }
                // Convert "import.meta" to a variable if it's not supported in the output format
                if let Some(value) = self.value_for_import_meta(loc) {
                    expr = value
                }
            }
            E::ESpread(ref mut e) => e.value = self.visit_expr(e.value.take()),
            E::EIdentifier(e) => return self.visit_identifier(loc, e, input),
            E::EJSXElement(e) => return self.visit_jsx(loc, e),
            E::ETemplate(e) => return self.visit_template(loc, e),
            E::EBinary(e) => return self.visit_binary(loc, e, input),
            E::EDot(_) | E::EIndex(_) | E::EImportCall(_) | E::ECall(_) | E::ENew(_) => {
                return self.visit_call_expr(expr, input)
            }
            E::EUnary(_) | E::EIf(_) | E::EAwait(_) | E::EYield(_) | E::EArray(_) | E::EObject(_) => {
                return self.visit_property_expr(expr, input)
            }
            E::EArrow(_) | E::EFunction(_) | E::EClass(_) => {
                return (self.visit_function_or_class_expr(expr, input), ExprOut::default())
            }
            // Note: EPrivateIdentifier should have already been handled
            _ => panic!("Unexpected expression of type {:?}", std::mem::discriminant(&expr.data)),
        }
        (expr, ExprOut::default())
    }

    fn visit_identifier(
        &mut self,
        loc: Loc,
        mut e: arena::Box<'a, EIdentifier>,
        input: ExprIn<'a>,
    ) -> (Expr<'a>, ExprOut<'a>) {
        let name = self.load_name_from_ref(e.r#ref);
        if self.is_strict_mode() && js_lexer::strict_mode_reserved_words_bytes(name) {
            self.mark_strict_mode_feature(
                StrictModeFeature::ReservedWord,
                js_lexer::range_of_identifier(self.source, loc),
                name,
            );
        }
        let result = self.find_symbol(loc, name);
        e.must_keep_due_to_with_stmt = result.is_inside_with_scope;
        e.r#ref = result.r#ref;
        let kind = self.symbols[result.r#ref.inner_index as usize].kind;
        // Handle referencing a class name within that class's computed property
        // key. This is not allowed, and must fail at run-time:
        //
        //   class Foo {
        //     static foo = 'bar'
        //     static [Foo.foo] = 'foo'
        //   }
        if kind == ast::SymbolClassInComputedPropertyKey {
            if !cfg!(feature = "wasm-slim") {
                self.log.add_id(
                    logger::MSG_ID_JS_CLASS_NAME_WILL_THROW,
                    logger::Warning,
                    Some(&mut self.tracker),
                    js_lexer::range_of_identifier(self.source, loc),
                    format!("Accessing class {} before initialization will throw", go_std::strconv::quote(name)),
                );
            }
            let arg = Expr {
                loc,
                data: E::EString(self.alloc.new_box(EString {
                    value: self.alloc.slice(&helpers::string_to_utf16(name)),
                    ..Default::default()
                })),
            };
            return (self.call_runtime(loc, "__earlyAccess", self.alloc.vec_from_iter([arg])), ExprOut::default());
        }
        // Handle assigning to a constant
        if input.assign_target != AssignTargetNone {
            match kind {
                ast::SymbolConst => {
                    let r = js_lexer::range_of_identifier(self.source, loc);
                    let q = go_std::strconv::quote(name);
                    let notes = vec![self.tracker.msg_data(
                        js_lexer::range_of_identifier(self.source, result.declare_loc),
                        format!("The symbol {q} was declared a constant here:"),
                    )];
                    // Make this an error when bundling because we may need to convert this
                    // "const" into a "var" during bundling. Also make this an error when
                    // the constant is inlined because we will otherwise generate code with
                    // a syntax error.
                    if self.const_values.contains_key(&result.r#ref)
                        || self.is_bundle_mode()
                        || (self.scopes[self.current_scope].parent.is_none()
                            && self.will_wrap_module_in_try_catch_for_using)
                    {
                        self.log.add_error_with_notes(
                            Some(&mut self.tracker),
                            r,
                            format!("Cannot assign to {q} because it is a constant"),
                            notes,
                        );
                    } else if !cfg!(feature = "wasm-slim") {
                        self.log.add_id_with_notes(
                            logger::MSG_ID_JS_ASSIGN_TO_CONSTANT,
                            logger::Warning,
                            Some(&mut self.tracker),
                            r,
                            format!("This assignment will throw because {q} is a constant"),
                            notes,
                        );
                    }
                }
                ast::SymbolInjected => {
                    if let Some(where_) = self.injected_symbol_sources.get(&result.r#ref) {
                        let r = js_lexer::range_of_identifier(self.source, loc);
                        let mut tracker = logger::make_line_column_tracker(Some(&where_.source));
                        let q = go_std::strconv::quote(name);
                        let path =
                            go_std::strconv::quote_str(where_.source.pretty_paths.select(self.options.log_path_style));
                        self.log.add_error_with_notes(
                            Some(&mut self.tracker),
                            r,
                            format!("Cannot assign to {q} because it's an import from an injected file"),
                            vec![tracker.msg_data(
                                js_lexer::range_of_identifier(&where_.source, where_.loc),
                                format!("The symbol {q} was exported from {path} here:"),
                            )],
                        );
                    }
                }
                _ => {}
            }
        }
        // Substitute user-specified defines for unbound or injected symbols
        let mut out = ExprOut::default();
        let opts = IdentifierOpts {
            assign_target: input.assign_target,
            is_call_target: input.is_call_target,
            is_dot_or_index_target: input.is_dot_or_index_target,
            is_delete_target: input.is_delete_target,
            ..Default::default()
        };
        if kind.is_unbound_or_injected() && !result.is_inside_with_scope && !input.is_delete_target {
            let defines = self.options.defines.as_ref().unwrap().clone();
            if !defines.identifier_defines.is_empty() {
                // The lexer only emits valid UTF-8 for an identifier.
                let text = std::str::from_utf8(name).expect("identifier");
                if let Some(data) = defines.identifier_defines.get(text) {
                    if let Some(d) = &data.define_expr {
                        let new = self.instantiate_define_expr(loc, d, opts);
                        if input.assign_target == AssignTargetNone
                            || define_value_can_be_used_in_assign_target(&new.data)
                        {
                            self.ignore_usage(e.r#ref);
                            return (new, ExprOut::default());
                        } else {
                            self.log_assign_to_define(js_lexer::range_of_identifier(self.source, loc), text, None);
                        }
                    }
                    // Copy the side effect flags over in case this expression is unused
                    if data.flags.has(config::CAN_BE_REMOVED_IF_UNUSED) {
                        e.can_be_removed_if_unused = true
                    }
                    if data.flags.has(config::CALL_CAN_BE_UNWRAPPED_IF_UNUSED) && !self.options.ignore_dce_annotations {
                        e.call_can_be_unwrapped_if_unused = true
                    }
                    if data.flags.has(config::METHOD_CALLS_MUST_BE_REPLACED_WITH_UNDEFINED) {
                        out.method_call_must_be_replaced_with_undefined = true
                    }
                }
            }
        }
        let result = self.handle_identifier(loc, e, IdentifierOpts { was_originally_identifier: true, ..opts });
        out.ts_namespace = self.ts_namespace_member_data.take();
        (result, out)
    }

    fn visit_function_or_class_expr(&mut self, mut expr: Expr<'a>, input: ExprIn<'a>) -> Expr<'a> {
        // Check for a propagated name to keep from the parent context
        let name_to_keep = input.name_to_keep;
        match expr.data {
            E::EArrow(ref mut arrow) => {
                let e = &mut **arrow;
                // Prepare for suspicious logical operator checking
                let suspicious = e.prefer_expr
                    && e.args.len() == 1
                    && e.args[0].default_or_nil.is_none()
                    && e.body.block.stmts.len() == 1
                    && matches!(e.args[0].binding.data, B::BIdentifier(_))
                    && matches!(&e.body.block.stmts[0].data,S::SReturn(s) if matches!(s.value_or_nil.as_ref().map(|v|&v.data),Some(E::EBinary(b)) if matches!(b.op,BinOpLogicalAnd|BinOpLogicalOr)));
                let async_arrow_needs_to_be_lowered =
                    e.is_async && self.options.unsupported_js_features.has(compat::ASYNC_AWAIT);
                let old = std::mem::take(&mut self.fn_or_arrow_data_visit);
                self.fn_or_arrow_data_visit = FnOrArrowDataVisit {
                    is_arrow: true,
                    is_async: e.is_async,
                    should_lower_super_property_access: old.should_lower_super_property_access
                        || async_arrow_needs_to_be_lowered,
                    ..Default::default()
                };
                // Mark if we're inside an async arrow function. This value should be true
                // even if we're inside multiple arrow functions and the closest inclosing
                // arrow function isn't async, as long as at least one enclosing arrow
                // function within the current enclosing function is async.
                let old_inside = self.fn_only_data_visit.is_inside_async_arrow_fn;
                if e.is_async {
                    self.fn_only_data_visit.is_inside_async_arrow_fn = true
                }
                self.push_scope_for_visit_pass(ScopeFunctionArgs, expr.loc);
                self.visit_args(
                    &mut e.args,
                    VisitArgsOpts {
                        has_rest_arg: e.has_rest_arg,
                        body: &e.body.block.stmts,
                        is_unique_formal_parameters: true,
                        ..Default::default()
                    },
                );
                self.push_scope_for_visit_pass(ScopeFunctionBody, e.body.loc);
                e.body.block.stmts = self.visit_stmts_and_prepend_temp_refs(
                    std::mem::take(&mut e.body.block.stmts),
                    PrependTempRefsOpts {
                        kind: StmtsKind::FnBody,
                        fn_body_loc: None,
                        suspicious_logical_operator_inside_arrow: suspicious,
                    },
                );
                self.pop_scope();
                self.lower_function(
                    &mut e.is_async,
                    None,
                    &mut e.args,
                    e.body.loc,
                    &mut e.body.block,
                    Some(&mut e.prefer_expr),
                    &mut e.has_rest_arg,
                    true,
                );
                self.pop_scope();
                if self.options.minify_syntax
                    && e.body.block.stmts.len() == 1
                    && matches!(&e.body.block.stmts[0].data,S::SReturn(s) if s.value_or_nil.is_some())
                {
                    // "() => { return x }" => "() => x"
                    e.prefer_expr = true;
                }
                self.fn_only_data_visit.is_inside_async_arrow_fn = old_inside;
                self.fn_or_arrow_data_visit = old;
                // Convert arrow functions to function expressions when lowering
                if self.options.unsupported_js_features.has(compat::ARROW) {
                    expr.data = E::EFunction(self.alloc.new_box(EFunction {
                        r#fn: Fn {
                            args: std::mem::take(&mut e.args),
                            body: std::mem::take(&mut e.body),
                            arguments_ref: ast::INVALID_REF,
                            is_async: e.is_async,
                            has_rest_arg: e.has_rest_arg,
                            ..Default::default()
                        },
                        ..Default::default()
                    }));
                }
                // Optionally preserve the name
                if self.options.keep_names && !name_to_keep.is_empty() {
                    expr = self.keep_expr_symbol_name(expr, name_to_keep)
                }
            }
            E::EFunction(ref mut e) => {
                self.visit_fn(
                    &mut e.r#fn,
                    expr.loc,
                    VisitFnOpts {
                        is_method: input.is_method,
                        is_derived_class_ctor: input.is_derived_class_ctor,
                        is_lowered_private_method: input.is_lowered_private_method,
                    },
                );
                let name = e.r#fn.name;
                // Remove unused function names when minifying
                if self.options.minify_syntax
                    && !self.scopes[self.current_scope].contains_direct_eval
                    && name.is_some_and(|n| self.symbols[n.r#ref.inner_index as usize].use_count_estimate == 0)
                {
                    e.r#fn.name = None;
                }
                // Optionally preserve the name for functions, but not for methods
                if self.options.keep_names && (!input.is_method || input.is_lowered_private_method) {
                    if let Some(n) = name {
                        expr =
                            self.keep_expr_symbol_name(expr, self.symbols[n.r#ref.inner_index as usize].original_name)
                    } else if !name_to_keep.is_empty() {
                        expr = self.keep_expr_symbol_name(expr, name_to_keep)
                    }
                }
            }
            E::EClass(ref mut e) => {
                let result = self.visit_class(expr.loc, &mut e.class, ast::INVALID_REF, name_to_keep);
                // Lower class field syntax for browsers that don't support it
                (_, expr, _) = self.lower_class(Stmt::default(), expr, result, name_to_keep);
                // We may be able to determine that a class is side-effect before lowering
                // but not after lowering (e.g. due to "--keep-names" mutating the object).
                // If that's the case, add a special annotation so this doesn't prevent
                // tree-shaking from happening.
                if result.can_be_removed_if_unused {
                    expr = Expr {
                        loc: expr.loc,
                        data: E::EAnnotation(
                            self.alloc.new_box(EAnnotation { value: expr, flags: CAN_BE_REMOVED_IF_UNUSED_FLAG }),
                        ),
                    };
                }
            }
            _ => unreachable!(),
        }
        expr
    }
}

#[cfg(test)]
#[path = "visit_expr_tests.rs"]
mod visit_expr_tests;
