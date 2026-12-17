//! Types and helpers shared with the visit and lowering passes.
use super::*;
// TODO: visitExprInOut, js_parser.go.

#[derive(Default)]
struct ExprIn {
    is_method: bool,
    is_lowered_private_method: bool,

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
    has_chain_parent: bool,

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
    store_this_arg_for_parent_optional_chain: bool,

    // If true, string literals that match the current property mangling pattern
    // should be turned into ENameOfSymbol expressions, which will cause us to
    // rename them in the linker.
    should_mangle_strings_as_props: bool,

    // Certain substitutions of identifiers are disallowed for assignment targets.
    // For example, we shouldn't transform "undefined = 1" into "void 0 = 1". This
    // isn't something real-world code would do but it matters for conformance
    // tests.
    assign_target: js_ast::AssignTarget,
}
pub(super) struct BinaryExprVisitor<'a> {
    // Inputs
    e: arena::Box<'a, js_ast::EBinary<'a>>,
    loc: Loc,
    r#in: ExprIn,

    // Input for visiting the left child
    left_in: ExprIn,

    // "Local variables" passed from "checkAndPrepare" to "visitRightAndFinish"
    is_stmt_expr: bool,
    old_silence_warning_about_this_being_undefined: bool,
}

impl<'a> Parser<'a> {
    // js_parser.go:12809, also needed when declaring symbols.
    pub(super) fn check_for_unrepresentable_identifier(&mut self, loc: Loc, name: &'a [u8]) {
        if self.options.ascii_only
            && self.options.unsupported_js_features.has(compat::UNICODE_ESCAPES)
            && helpers::contains_non_bmp_code_point(name)
            && self.unrepresentable_identifiers.insert(name)
        {
            let where_ = config::pretty_print_target_environment(
                &self.options.original_target_env,
                self.options.unsupported_js_feature_overrides_mask,
            );
            let r = js_lexer::range_of_identifier(self.source, loc);
            self.log.add_error(Some(&mut self.tracker), r, format!("{} cannot be escaped in {where_} but you can set the charset to \"utf8\" to allow unescaped Unicode characters", go_std::strconv::quote(name)));
        }
    }
}

// js_parser_lower.go:205. Called while diagnosing duplicate declarations.
impl Parser<'_> {
    pub(super) fn why_strict_mode(&mut self, scope: ScopeId) -> (String, Vec<logger::MsgData>) {
        let scope = &self.scopes[scope];
        let notes = match scope.strict_mode {
            js_ast::ImplicitStrictModeClass => vec![self.tracker.msg_data(self.enclosing_class_keyword,
                "All code inside a class is implicitly in strict mode")],
            js_ast::ImplicitStrictModeTSAlwaysStrict => {
                let strict = self.options.ts_always_strict.as_ref().unwrap();
                let mut t = logger::make_line_column_tracker(Some(&strict.source));
                vec![t.msg_data(strict.range, format!("TypeScript's {} setting was enabled here:", go_std::strconv::quote(strict.name.as_bytes())))]
            },
            js_ast::ImplicitStrictModeJSXAutomaticRuntime => vec![
                self.tracker.msg_data(Range {loc:self.first_jsx_element_loc, len:1},
                    "This file is implicitly in strict mode due to the JSX element here:"),
                logger::MsgData {text: concat!("When React's \"automatic\" JSX transform is enabled, using a JSX element automatically inserts ",
                    "an \"import\" statement at the top of the file for the corresponding the JSX helper function. ",
                    "This means the file is considered an ECMAScript module, and all ECMAScript modules use strict mode.").into(), ..Default::default()}],
            js_ast::ExplicitStrictMode => vec![self.tracker.msg_data(self.source.range_of_string(scope.use_strict_loc),
                "Strict mode is triggered by the \"use strict\" directive here:")],
            js_ast::ImplicitStrictModeESM => return ("in an ECMAScript module".into(),self.why_es_module().1),
            js_ast::SloppyMode => Vec::new(),
        };
        ("in strict mode".into(), notes)
    }
}

// js_parser_lower.go:18. Parse-time feature diagnostics must be emitted even
// though the corresponding lowering pass hasn't run yet.
impl Parser<'_> {
    pub(super) fn mark_syntax_feature(&mut self, feature: compat::JSFeature, r: Range) -> bool {
        if !self.options.unsupported_js_features.has(feature) {
            if feature == compat::TOP_LEVEL_AWAIT && !self.options.output_format.keep_esm_import_export_syntax() {
                self.log.add_error(
                    Some(&mut self.tracker),
                    r,
                    format!(
                        "Top-level await is currently not supported with the {} output format",
                        go_std::strconv::quote_str(self.options.output_format.string())
                    ),
                );
                return true;
            }
            return false;
        }

        let where_ = config::pretty_print_target_environment(
            &self.options.original_target_env,
            self.options.unsupported_js_feature_overrides_mask,
        );
        let text;
        let name = match feature {
            compat::DEFAULT_ARGUMENT => "default arguments",
            compat::REST_ARGUMENT => "rest arguments",
            compat::ARRAY_SPREAD => "array spread",
            compat::FOR_OF => "for-of loops",
            compat::OBJECT_ACCESSORS => "object accessors",
            compat::OBJECT_EXTENSIONS => "object literal extensions",
            compat::DESTRUCTURING => "destructuring",
            compat::NEW_TARGET => "new.target",
            compat::CONST_AND_LET => {
                text = String::from_utf8_lossy(self.source.text_for_range(r));
                &text
            }
            compat::CLASS => "class syntax",
            compat::GENERATOR => "generator functions",
            compat::ASYNC_AWAIT => "async functions",
            compat::ASYNC_GENERATOR => "async generator functions",
            compat::FOR_AWAIT => "for-await loops",
            compat::NESTED_REST_BINDING => "non-identifier array rest patterns",
            compat::IMPORT_ATTRIBUTES => {
                self.log.add_error(
                    Some(&mut self.tracker),
                    r,
                    format!(
                        "Using an arbitrary value as the second argument to \"import()\" is not possible in {where_}"
                    ),
                );
                return true;
            }
            compat::TOP_LEVEL_AWAIT => {
                self.log.add_error(Some(&mut self.tracker), r, format!("Top-level await is not available in {where_}"));
                return true;
            }
            compat::IMPORT_DEFER => {
                self.log.add_error(
                    Some(&mut self.tracker),
                    r,
                    format!("Deferred imports are not available in {where_}"),
                );
                return true;
            }
            compat::IMPORT_SOURCE => {
                self.log.add_error(
                    Some(&mut self.tracker),
                    r,
                    format!("Source phase imports are not available in {where_}"),
                );
                return true;
            }
            compat::BIGINT | compat::IMPORT_META => {
                // This can't be polyfilled
                let kind = if self.suppress_warnings_about_weird_code || self.fn_or_arrow_data_visit.try_body_count > 0
                {
                    logger::Debug
                } else {
                    logger::Warning
                };
                if feature == compat::BIGINT {
                    self.log.add_id(
                        logger::MSG_ID_JS_BIG_INT,
                        kind,
                        Some(&mut self.tracker),
                        r,
                        format!("Big integer literals are not available in {where_} and may crash at run-time"),
                    );
                } else {
                    self.log.add_id(
                        logger::MSG_ID_JS_EMPTY_IMPORT_META,
                        kind,
                        Some(&mut self.tracker),
                        r,
                        format!("\"import.meta\" is not available in {where_} and will be empty"),
                    );
                }
                return true;
            }
            _ => {
                self.log.add_error(Some(&mut self.tracker), r, format!("This feature is not available in {where_}"));
                return true;
            }
        };
        self.log.add_error(Some(&mut self.tracker), r, format!("Transforming {name} to {where_} is not supported yet"));
        true
    }
}

// TODO: Replace with the full handleIdentifier (js_parser.go:17058) when
// porting the visit pass. A freshly generated JSX import is always an import
// item with no namespace alias, constant substitution or assignment target.
impl<'a> Parser<'a> {
    pub(super) fn handle_generated_jsx_import(&self, loc: Loc, r: Ref) -> Expr<'a> {
        debug_assert_eq!(self.is_import_item.get(&r), Some(&true));
        // Substitute an EImportIdentifier now if this is an import item
        Expr {
            loc,
            data: E::EImportIdentifier(self.alloc.new_box(js_ast::EImportIdentifier {
                r#ref: r,
                prefer_quoted_key: false,
                was_originally_identifier: true,
            })),
        }
    }
}

// js_parser.go:10142–10165, also used to determine switch case liveness.
pub(super) fn stmt_cares_about_scope(stmt: &js_ast::Stmt<'_>) -> bool {
    use js_ast::S;
    match &stmt.data {
        S::SBlock(_)
        | S::SEmpty(_)
        | S::SDebugger(_)
        | S::SExpr(_)
        | S::SIf(_)
        | S::SFor(_)
        | S::SForIn(_)
        | S::SForOf(_)
        | S::SDoWhile(_)
        | S::SWhile(_)
        | S::SWith(_)
        | S::STry(_)
        | S::SSwitch(_)
        | S::SReturn(_)
        | S::SThrow(_)
        | S::SBreak(_)
        | S::SContinue(_)
        | S::SDirective(_)
        | S::SLabel(_) => false,
        S::SLocal(s) => s.kind != js_ast::LocalVar,
        _ => true,
    }
}

pub(super) fn stmts_care_about_scope(stmts: &[js_ast::Stmt<'_>]) -> bool {
    stmts.iter().any(stmt_cares_about_scope)
}

// TODO: skipTypeScriptTypeArgumentsOpts, ts_parser.go:795.
#[derive(Default)]
pub(super) struct SkipTypeScriptTypeArgumentsOpts {
    pub(super) is_inside_jsx_element: bool,
    pub(super) is_parse_type_arguments_in_expression: bool,
}

impl<'a> Parser<'a> {
    // TODO: skipTypeScriptType, ts_parser.go:164.
    pub(super) fn skip_type_script_type(&mut self, _level: js_ast::L) -> LexResult<()> {
        Err(self.lexer.syntax_error())
    }

    // TODO: skipTypeScriptTypeArguments, ts_parser.go:800.
    pub(super) fn skip_type_script_type_arguments(
        &mut self,
        _opts: SkipTypeScriptTypeArgumentsOpts,
    ) -> LexResult<bool> {
        Err(self.lexer.syntax_error())
    }

    // TODO: trySkipTypeArgumentsInExpressionWithBacktracking, ts_parser.go:843.
    pub(super) fn try_skip_type_arguments_in_expression_with_backtracking(&mut self) -> LexResult<bool> {
        Err(self.lexer.syntax_error())
    }

    // TODO: parseAndDeclareDecls, js_parser.go:5601.
    pub(super) fn parse_and_declare_decls(
        &mut self,
        _kind: ast::SymbolKind,
        _opts: ParseStmtOpts<'a>,
    ) -> LexResult<arena::Vec<'a, js_ast::Decl<'a>>> {
        Err(self.lexer.syntax_error())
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

    // js_parser.go:8492
    pub(super) fn forbid_lexical_decl(&mut self, loc: Loc) {
        let r = js_lexer::range_of_identifier(self.source, loc);
        self.log.add_error_with_notes(
            Some(&mut self.tracker),
            r,
            "Cannot use a declaration in a single-statement context",
            vec![logger::MsgData {
                text: "Wrap this declaration in a block statement to use it here.".into(),
                ..Default::default()
            }],
        );
    }

    // js_parser.go:8498
    pub(super) fn forbid_using_in_switch(&mut self, loc: Loc) {
        let r = js_lexer::range_of_identifier(self.source, loc);
        self.log.add_error_with_notes(
            Some(&mut self.tracker),
            r,
            "Cannot use a \"using\" declaration directly inside a switch case",
            vec![logger::MsgData {
                text: "Wrap this declaration in a block statement to use it here.".into(),
                ..Default::default()
            }],
        );
    }

    // js_parser.go:13368
    pub(super) fn report_private_name_usage(&mut self, name: &[u8]) {
        if self.parse_experimental_decorator_nesting > 0 {
            self.lower_all_of_these_private_names.insert(self.alloc.slice(name), true);
        }
    }
}

// js_parser.go:7067
pub(super) fn text_for_parentheses_suggestion(text: &[u8]) -> String {
    let count = go_std::utf8::rune_count(text).saturating_sub(2).max(1);
    format!("({})", " ".repeat(count))
}

// TODO: parseBindingOpts, js_parser.go:5995.
#[derive(Default)]
pub(super) struct ParseBindingOpts {
    pub(super) is_using_stmt: bool,
}

// js_parser.go:6367
#[derive(PartialEq, Eq)]
pub(super) enum FnKind {
    FnStmt,
    FnExpr,
}

// TODO: decoratorContextFlags, js_parser.go:6882.
go_std::go_flags! {
    pub(super) struct DecoratorContextFlags(u8);
    const DECORATOR_BEFORE_CLASS_EXPR = 1 << 0;
    const DECORATOR_IN_CLASS_EXPR = 1 << 1;
    const DECORATOR_IN_FN_ARGS = 1 << 2;
}

impl<'a> Parser<'a> {
    // TODO: parseBinding, js_parser.go:5999.
    pub(super) fn parse_binding(&mut self, _opts: ParseBindingOpts) -> LexResult<js_ast::Binding<'a>> {
        Err(self.lexer.syntax_error())
    }

    // TODO: parseFn, js_parser.go:6152.
    pub(super) fn parse_fn(
        &mut self,
        _name: Option<ast::LocRef>,
        _class_keyword: Range,
        _decorator_context: DecoratorContextFlags,
        _data: FnOrArrowDataParse,
    ) -> LexResult<(js_ast::Fn<'a>, bool)> {
        Err(self.lexer.syntax_error())
    }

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

    // TODO: parseClassExpr, js_parser.go:6447.
    pub(super) fn parse_class_expr(
        &mut self,
        _decorators: arena::Vec<'a, js_ast::Decorator<'a>>,
    ) -> LexResult<Expr<'a>> {
        Err(self.lexer.syntax_error())
    }

    // TODO: parseDecorators, js_parser.go:6890.
    pub(super) fn parse_decorators(
        &mut self,
        _decorator_scope: ScopeId,
        _class_keyword: Range,
        _context: DecoratorContextFlags,
    ) -> LexResult<arena::Vec<'a, js_ast::Decorator<'a>>> {
        Err(self.lexer.syntax_error())
    }

    // TODO: parseFnBody, js_parser.go:8470.
    pub(super) fn parse_fn_body(&mut self, _data: FnOrArrowDataParse) -> LexResult<js_ast::FnBody<'a>> {
        Err(self.lexer.syntax_error())
    }

    // TODO: parseStmtsUpTo, js_parser.go:8504.
    pub(super) fn parse_stmts_up_to(
        &mut self,
        _end: js_lexer::T,
        _opts: ParseStmtOpts<'a>,
    ) -> LexResult<arena::Vec<'a, js_ast::Stmt<'a>>> {
        Err(self.lexer.syntax_error())
    }

    // js_parser.go:11891
    pub(super) fn mark_expr_as_parenthesized(&mut self, value: &mut Expr<'a>, open_paren_loc: Loc, is_async: bool) {
        // Don't lose comments due to parentheses. For example, we don't want to lose
        // the comment here:
        //
        //   ( /* comment */ (foo) );
        //
        if !is_async {
            if let Some(map) = &mut self.expr_comments {
                if let Some(mut comments) = map.remove(&open_paren_loc) {
                    let inner = map.entry(value.loc).or_default();
                    comments.append(inner);
                    *inner = comments;
                }
            }
        }

        match &mut value.data {
            E::EArray(e) => e.is_parenthesized = true,
            E::EObject(e) => e.is_parenthesized = true,
            E::EFunction(e) => e.is_parenthesized = true,
            E::EArrow(e) => e.is_parenthesized = true,
            E::EBinary(e) => e.is_parenthesized = true,
            _ => {}
        }
    }

    // js_parser_lower.go:238
    pub(super) fn mark_async_fn(&mut self, async_range: Range, is_generator: bool) -> bool {
        // Lowered async functions are implemented in terms of generators. So if
        // generators aren't supported, async functions aren't supported either.
        // But if generators are supported, then async functions are unconditionally
        // supported because we can use generators to implement them.
        if !self.options.unsupported_js_features.has(compat::GENERATOR) {
            return false;
        }

        let feature = if is_generator { compat::ASYNC_GENERATOR } else { compat::ASYNC_AWAIT };
        self.mark_syntax_feature(feature, async_range)
    }
}

// TODO: typeParameterFlags, ts_parser.go:655.
go_std::go_flags! {
    pub(super) struct TypeParameterFlags(u8);
    // TypeScript 4.7
    const ALLOW_IN_OUT_VARIANCE_ANNOTATIONS = 1 << 0;
    // TypeScript 5.0
    const ALLOW_CONST_MODIFIER = 1 << 1;
    // Allow "<>" without any type parameters
    const ALLOW_EMPTY_TYPE_PARAMETERS = 1 << 2;
}

// TODO: skipTypeScriptTypeParametersResult, ts_parser.go:668.
#[derive(PartialEq, Eq)]
pub(super) enum SkipTypeScriptTypeParametersResult {
    DidNotSkipAnything,
    CouldBeTypeCast,
    DefinitelyTypeParameters,
}
pub(super) use SkipTypeScriptTypeParametersResult::*;

impl Parser<'_> {
    // TODO: skipTypeScriptReturnType, ts_parser.go:160.
    pub(super) fn skip_type_script_return_type(&mut self) -> LexResult<()> {
        Err(self.lexer.syntax_error())
    }

    // TODO: skipTypeScriptTypeParameters, ts_parser.go:678.
    pub(super) fn skip_type_script_type_parameters(
        &mut self,
        _flags: TypeParameterFlags,
    ) -> LexResult<SkipTypeScriptTypeParametersResult> {
        Err(self.lexer.syntax_error())
    }

    // TODO: trySkipTypeScriptTypeParametersThenOpenParenWithBacktracking, ts_parser.go:870.
    pub(super) fn try_skip_type_script_type_parameters_then_open_paren_with_backtracking(
        &mut self,
    ) -> LexResult<SkipTypeScriptTypeParametersResult> {
        Err(self.lexer.syntax_error())
    }

    // TODO: trySkipTypeScriptArrowReturnTypeWithBacktracking, ts_parser.go:895.
    pub(super) fn try_skip_type_script_arrow_return_type_with_backtracking(&mut self) -> LexResult<bool> {
        Err(self.lexer.syntax_error())
    }

    // TODO: isTypeScriptArrowReturnTypeAfterQuestionAndBeforeColon, ts_parser.go:929.
    pub(super) fn is_type_script_arrow_return_type_after_question_and_before_colon(
        &mut self,
        _await: AwaitOrYield,
    ) -> LexResult<bool> {
        Err(self.lexer.syntax_error())
    }

    // TODO: isTSArrowFnJSX, ts_parser.go:1052.
    pub(super) fn is_ts_arrow_fn_jsx(&mut self) -> LexResult<bool> {
        Err(self.lexer.syntax_error())
    }
}
