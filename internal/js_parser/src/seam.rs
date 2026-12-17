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

impl<'a> Parser<'a> {
    // js_parser.go:13368
    pub(super) fn report_private_name_usage(&mut self, name: &[u8]) {
        if self.parse_experimental_decorator_nesting > 0 {
            self.lower_all_of_these_private_names.insert(self.alloc.slice(name), true);
        }
    }
}

impl<'a> Parser<'a> {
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

// js_parser_lower.go:132–203. Also needed to validate declarations while parsing.
#[derive(PartialEq, Eq)]
pub(super) enum StrictModeFeature {
    WithStatement,
    DeleteBareName,
    ForInVarInit,
    EvalOrArguments,
    ReservedWord,
    LegacyOctalLiteral,
    LegacyOctalEscape,
    IfElseFunctionStmt,
    LabelFunctionStmt,
    DuplicateLexicallyDeclaredNames,
}

impl Parser<'_> {
    pub(super) fn is_strict_mode(&self) -> bool {
        self.scopes[self.current_scope].strict_mode != js_ast::SloppyMode
    }

    pub(super) fn is_strict_mode_output_format(&self) -> bool {
        self.options.output_format == config::FormatESModule
    }

    pub(super) fn mark_strict_mode_feature(&mut self, feature: StrictModeFeature, r: Range, detail: &[u8]) {
        use StrictModeFeature::*;
        let mut can_be_transformed = false;
        let message;
        let text = match feature {
            WithStatement => "With statements",
            DeleteBareName => "Delete of a bare identifier",
            ForInVarInit => {
                can_be_transformed = true;
                "Variable initializers inside for-in loops"
            }
            EvalOrArguments => {
                message = format!("Declarations with the name {}", go_std::strconv::quote(detail));
                &message
            }
            ReservedWord => {
                message = format!("{} is a reserved word and", go_std::strconv::quote(detail));
                &message
            }
            LegacyOctalLiteral => "Legacy octal literals",
            LegacyOctalEscape => "Legacy octal escape sequences",
            IfElseFunctionStmt => "Function declarations inside if statements",
            LabelFunctionStmt => "Function declarations inside labels",
            DuplicateLexicallyDeclaredNames => "Duplicate lexically-declared names",
        };
        if self.is_strict_mode() {
            let (where_, notes) = self.why_strict_mode(self.current_scope);
            self.log.add_error_with_notes(Some(&mut self.tracker), r, format!("{text} cannot be used {where_}"), notes);
        } else if !can_be_transformed && self.is_strict_mode_output_format() {
            self.log.add_error(
                Some(&mut self.tracker),
                r,
                format!("{text} cannot be used with the \"esm\" output format due to strict mode"),
            );
        }
    }
}
