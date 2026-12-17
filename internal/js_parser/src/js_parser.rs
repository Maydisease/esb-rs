//! Port of esbuild's internal/js_parser/js_parser.go.
// TODO: Remove when the remaining visit entry points use these private helpers.
#![allow(dead_code)]

use arena::Alloc;
use ast::Ref;
use js_ast::{Expr, ScopeId, ScopeTree, E};
use js_lexer::{LexResult, Lexer};
use logger::{LineColumnTracker, Loc, Log, Range, Source};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
#[path = "js_parser_finish.rs"]
mod js_parser_finish;
pub use js_parser_finish::{glob_resolve_ast, lazy_export_ast, parse, HelperCall};
#[path = "js_parser_finish_fn.rs"]
mod js_parser_finish_fn;
#[path = "js_parser_finish_scan.rs"]
mod js_parser_finish_scan;
#[path = "js_parser_finish_symbols.rs"]
mod js_parser_finish_symbols;
use js_parser_finish_symbols::remap_expr_locs_in_json;
#[cfg(test)]
#[path = "expr_tests.rs"]
mod expr_tests;
#[path = "js_parser_decls.rs"]
mod js_parser_decls;
#[path = "js_parser_expr.rs"]
mod js_parser_expr;
#[path = "js_parser_lower_class.rs"]
mod js_parser_lower_class;
#[path = "js_parser_visit_expr.rs"]
mod js_parser_visit_expr;
#[cfg(test)]
#[path = "lower_class_tests.rs"]
mod lower_class_tests;
#[cfg(test)]
#[path = "parse_full_tests.rs"]
mod parse_full_tests;
#[path = "seam.rs"]
mod seam;
#[path = "seam_visit_expr.rs"]
mod seam_visit_expr;
#[path = "ts_parser_emit.rs"]
mod ts_parser_emit;
use js_parser_decls::*;
#[path = "js_parser_control.rs"]
mod js_parser_control;
#[path = "js_parser_exports.rs"]
mod js_parser_exports;
#[path = "js_parser_imports.rs"]
mod js_parser_imports;
#[path = "js_parser_lower.rs"]
mod js_parser_lower;
#[path = "js_parser_lower_loops.rs"]
mod js_parser_lower_loops;
#[path = "js_parser_lower_optional.rs"]
mod js_parser_lower_optional;
#[path = "js_parser_lower_rest.rs"]
mod js_parser_lower_rest;
#[path = "js_parser_stmts.rs"]
mod js_parser_stmts;
#[path = "js_parser_visit_class.rs"]
mod js_parser_visit_class;
#[path = "js_parser_visit_dispatch.rs"]
mod js_parser_visit_dispatch;
#[path = "js_parser_visit_mangle.rs"]
mod js_parser_visit_mangle;
#[path = "js_parser_visit_stmts.rs"]
mod js_parser_visit_stmts;
#[cfg(test)]
#[path = "lower_tests.rs"]
mod lower_tests;
#[path = "parse_pass_for_test.rs"]
mod parse_pass_for_test;
#[path = "seam_visit_stmts.rs"]
mod seam_visit_stmts;
#[cfg(test)]
#[path = "visit_stmts_tests.rs"]
mod visit_stmts_tests;
pub use parse_pass_for_test::parse_pass_for_test;
#[path = "ts_parser.rs"]
mod ts_parser;
#[path = "ts_types_for_test.rs"]
mod ts_types_for_test;
use js_parser_visit_expr::binary::BinaryExprVisitor;
#[cfg(test)]
use seam::stmt_cares_about_scope;
use seam::{stmts_care_about_scope, StrictModeFeature};
pub use ts_types_for_test::skip_ts_for_test;

// This parser does two passes:
//
// 1. Parse the source into an AST, create the scope tree, and declare symbols.
//
//  2. Visit each node in the AST, bind identifiers to declared symbols, do
//     constant folding, substitute compile-time variable definitions, and
//     lower certain syntactic constructs as appropriate given the language
//     target.
//
// So many things have been put in so few passes because we want to minimize
// the number of full-tree passes to improve performance. However, we need
// to have at least two separate passes to handle variable hoisting. See the
// comment about scopesInOrder below for more information.
struct Parser<'a> {
    alloc: Alloc<'a>,
    scopes: ScopeTree<'a>,
    options: Options<'a>,
    log: Log,
    source: &'a Source,
    tracker: LineColumnTracker,
    fn_or_arrow_data_parse: FnOrArrowDataParse,
    fn_only_data_visit: FnOnlyDataVisit,
    allocated_names: Vec<&'a [u8]>,
    current_scope: ScopeId,
    current_part: Option<js_ast::Part<'a>>,
    symbols: Vec<ast::Symbol<'a>>,
    // Note: Pass the symbol slice when making a HelperContext to avoid a self-reference.
    ast_helpers: fn(&[ast::Symbol<'a>], Ref) -> bool,
    ts_use_counts: Vec<u32>,
    injected_define_symbols: Vec<Ref>,
    injected_symbol_sources: HashMap<Ref, InjectedSymbolSource>,
    injected_dot_names: HashMap<&'a str, Vec<InjectedDotName<'a>>>,
    drop_labels_map: HashSet<&'a str>,
    expr_comments: Option<HashMap<Loc, Vec<&'a [u8]>>>,
    mangled_props: HashMap<&'a [u8], Ref>,
    reserved_props: HashMap<&'a [u8], bool>,
    glob_pattern_imports: Vec<GlobPatternImport<'a>>,
    runtime_imports: HashMap<&'a str, ast::LocRef>,
    duplicate_case_checker: DuplicateCaseChecker,
    unrepresentable_identifiers: HashSet<&'a [u8]>,
    // Note: Inline number nodes have no pointer identity. Use their token locations.
    legacy_octal_literals: HashMap<Loc, Range>,
    scopes_in_order_for_enum: HashMap<Loc, Vec<ScopeOrder>>,
    binary_expr_stack: Vec<BinaryExprVisitor<'a>>,

    // For strict mode handling
    hoisted_ref_for_sloppy_mode_block_fn: HashMap<Ref, Ref>,

    // For lowering private methods
    private_getters: HashMap<Ref, Ref>,
    private_setters: HashMap<Ref, Ref>,

    // These are for TypeScript
    //
    // We build up enough information about the TypeScript namespace hierarchy to
    // be able to resolve scope lookups and property accesses for TypeScript enum
    // and namespace features. Each JavaScript scope object inside a namespace
    // has a reference to a map of exported namespace members from sibling scopes.
    //
    // In addition, there is a map from each relevant symbol reference to the data
    // associated with that namespace or namespace member: "refToTSNamespaceMemberData".
    // This gives enough info to be able to resolve queries into the namespace.
    //
    // When visiting expressions, namespace metadata is associated with the most
    // recently visited node. If namespace metadata is present, "tsNamespaceTarget"
    // will be set to the most recently visited node (as a way to mark that this
    // node has metadata) and "tsNamespaceMemberData" will be set to the metadata.
    ref_to_ts_namespace_member_data: HashMap<Ref, js_ast::TSNamespaceMemberData<'a>>,
    ts_namespace_target: Option<E<'a>>,
    ts_namespace_member_data: Option<js_ast::TSNamespaceMemberData<'a>>,
    emitted_namespace_vars: HashMap<Ref, bool>,
    is_exported_inside_namespace: HashMap<Ref, Ref>,
    local_type_names: HashMap<&'a [u8], bool>,
    // Note: Reuse the explicit stack for TypeScript type skipping across annotations.
    ts_type_stack: Vec<ts_parser::TypeStep>,
    ts_enums: HashMap<Ref, HashMap<&'a [u8], js_ast::TSEnumValue<'a>>>,
    const_values: HashMap<Ref, js_ast::ConstValue<'a>>,
    prop_derived_ctor_value: Option<E<'a>>,
    prop_method_decorator_scope: Option<ScopeId>,

    // This is the reference to the generated function argument for the namespace,
    // which is different than the reference to the namespace itself:
    //
    //   namespace ns {
    //   }
    //
    // The code above is transformed into something like this:
    //
    //   var ns1;
    //   (function(ns2) {
    //   })(ns1 || (ns1 = {}));
    //
    // This variable is "ns2" not "ns1". It is only used during the second
    // "visit" pass.
    enclosing_namespace_arg_ref: Option<Ref>,

    // Imports (both ES6 and CommonJS) are tracked at the top level
    import_records: Vec<ast::ImportRecord>,
    export_star_import_records: Vec<u32>,

    // These are for handling ES6 imports and exports
    import_items_for_namespace: HashMap<Ref, NamespaceImportItems<'a>>,
    is_import_item: HashMap<Ref, bool>,
    named_imports: HashMap<Ref, js_ast::NamedImport<'a>>,
    named_exports: HashMap<&'a str, js_ast::NamedExport>,
    top_level_symbol_to_parts: HashMap<Ref, Vec<u32>>,
    import_namespace_cc_map: HashMap<ImportNamespaceCall, bool>,

    // The parser does two passes and we need to pass the scope tree information
    // from the first pass to the second pass. That's done by tracking the calls
    // to pushScopeForParsePass() and popScope() during the first pass in
    // scopesInOrder.
    //
    // Then, when the second pass calls pushScopeForVisitPass() and popScope(),
    // we consume entries from scopesInOrder and make sure they are in the same
    // order. This way the second pass can efficiently use the same scope tree
    // as the first pass without having to attach the scope tree to the AST.
    //
    // We need to split this into two passes because the pass that declares the
    // symbols must be separate from the pass that binds identifiers to declared
    // symbols to handle declaring a hoisted "var" symbol in a nested scope and
    // binding a name to it in a parent or sibling scope.
    scopes_in_order: Vec<ScopeOrder>,

    // These propagate the name from the parent context into an anonymous child
    // expression. For example:
    //
    //   let foo = function() {}
    //   assert.strictEqual(foo.name, 'foo')
    //
    name_to_keep: &'a str,
    name_to_keep_is_for: Option<E<'a>>,

    // These properties are for the visit pass, which runs after the parse pass.
    // The visit pass binds identifiers to declared symbols, does constant
    // folding, substitutes compile-time variable definitions, and lowers certain
    // syntactic constructs as appropriate.
    stmt_expr_value: Option<E<'a>>,
    call_target: Option<E<'a>>,
    dot_or_index_target: Option<E<'a>>,
    template_tag: Option<E<'a>>,
    delete_target: Option<E<'a>>,
    loop_body: Option<js_ast::S<'a>>,
    // Note: Replaces Go's pointer identity check against the single return's EBinary.
    suspicious_logical_operator_inside_arrow: bool,
    module_scope: ScopeId,

    // This is internal-only data used for the implementation of Yarn PnP
    manifest_for_yarn_pnp: Expr<'a>,
    string_locals_for_yarn_pnp: HashMap<Ref, StringLocalForYarnPnP<'a>>,

    // This helps recognize the "await import()" pattern. When this is present,
    // warnings about non-string import paths will be omitted inside try blocks.
    await_target: Option<E<'a>>,

    // This helps recognize the "import().catch()" pattern. We also try to avoid
    // warning about this just like the "try { await import() }" pattern.
    then_catch_chain: ThenCatchChain<'a>,

    // When bundling, hoisted top-level local variables declared with "var" in
    // nested scopes are moved up to be declared in the top-level scope instead.
    // The old "var" statements are turned into regular assignments instead. This
    // makes it easier to quickly scan the top-level statements for "var" locals
    // with the guarantee that all will be found.
    relocated_top_level_vars: Vec<ast::LocRef>,

    // We need to lower private names such as "#foo" if they are used in a brand
    // check such as "#foo in x" even if the private name syntax would otherwise
    // be supported. This is because private names are a newly-added feature.
    //
    // However, this parser operates in only two passes for speed. The first pass
    // parses things and declares variables, and the second pass lowers things and
    // resolves references to declared variables. So the existence of a "#foo in x"
    // expression for a specific "#foo" cannot be used to decide to lower "#foo"
    // because it's too late by that point. There may be another expression such
    // as "x.#foo" before that point and that must be lowered as well even though
    // it has already been visited.
    //
    // Instead what we do is track just the names of fields used in private brand
    // checks during the first pass. This tracks the names themselves, not symbol
    // references. Then, during the second pass when we are about to enter into
    // a class, we conservatively decide to lower all private names in that class
    // which are used in a brand check anywhere in the file.
    lower_all_of_these_private_names: HashMap<&'a [u8], bool>,

    // Temporary variables used for lowering
    temp_lets_to_declare: Vec<Ref>,
    temp_refs_to_declare: Vec<TempRef<'a>>,
    top_level_temp_refs_to_declare: Vec<TempRef<'a>>,

    lexer: Lexer<'a>,

    // Private field access in a decorator lowers all private fields in that class
    parse_experimental_decorator_nesting: usize,

    // Temporary variables used for lowering
    temp_ref_count: usize,
    top_level_temp_ref_count: usize,

    // We need to scan over the source contents to recover the line and column offsets
    jsx_source_loc: usize,
    jsx_source_line: usize,
    jsx_source_column: usize,

    exports_ref: Ref,
    require_ref: Ref,
    module_ref: Ref,
    import_meta_ref: Ref,
    promise_ref: Ref,
    reg_exp_ref: Ref,
    big_int_ref: Ref,
    super_ctor_ref: Ref,

    // Imports from "react/jsx-runtime" and "react", respectively.
    // (Or whatever was specified in the "importSource" option)
    jsx_runtime_imports: HashMap<&'a str, ast::LocRef>,
    jsx_legacy_imports: HashMap<&'a str, ast::LocRef>,

    // For lowering private methods
    weak_map_ref: Ref,
    weak_set_ref: Ref,

    esm_import_statement_keyword: Range,
    esm_import_meta: Range,
    esm_export_keyword: Range,
    enclosing_class_keyword: Range,
    top_level_await_keyword: Range,
    live_top_level_await_keyword: Range,

    latest_arrow_arg_loc: Loc,
    forbid_suffix_after_as_loc: Loc,
    first_jsx_element_loc: Loc,

    fn_or_arrow_data_visit: FnOrArrowDataVisit,
    single_stmt_depth: usize,

    // ArrowFunction is a special case in the grammar. Although it appears to be
    // a PrimaryExpression, it's actually an AssignmentExpression. This means if
    // a AssignmentExpression ends up producing an ArrowFunction then nothing can
    // come after it other than the comma operator, since the comma operator is
    // the only thing above AssignmentExpression under the Expression rule:
    //
    //   AssignmentExpression:
    //     ArrowFunction
    //     ConditionalExpression
    //     LeftHandSideExpression = AssignmentExpression
    //     LeftHandSideExpression AssignmentOperator AssignmentExpression
    //
    //   Expression:
    //     AssignmentExpression
    //     Expression , AssignmentExpression
    //
    after_arrow_body_loc: Loc,

    // Setting this to true disables warnings about code that is very likely to
    // be a bug. This is used to ignore issues inside "node_modules" directories.
    // This has caught real issues in the past. However, it's not esbuild's job
    // to find bugs in other libraries, and these warnings are problematic for
    // people using these libraries with esbuild. The only fix is to either
    // disable all esbuild warnings and not get warnings about your own code, or
    // to try to get the warning fixed in the affected library. This is
    // especially annoying if the warning is a false positive as was the case in
    // https://github.com/firebase/firebase-js-sdk/issues/3814. So these warnings
    // are now disabled for code inside "node_modules" directories.
    suppress_warnings_about_weird_code: bool,

    // A file is considered to be an ECMAScript module if it has any of the
    // features of one (e.g. the "export" keyword), otherwise it's considered
    // a CommonJS module.
    //
    // However, we have a single exception: a file where the only ESM feature
    // is the "import" keyword is allowed to have CommonJS exports. This feature
    // is necessary to be able to synchronously import ESM code into CommonJS,
    // which we need to enable in a few important cases. Some examples are:
    // our runtime code, injected files (the "inject" feature is ESM-only),
    // and certain automatically-generated virtual modules from plugins.
    is_file_considered_to_have_esm_exports: bool, // Use only for export-related stuff
    is_file_considered_esm: bool,                 // Use for all other stuff

    // Inside a TypeScript namespace, an "export declare" statement can be used
    // to cause a namespace to be emitted even though it has no other observable
    // effect. This flag is used to implement this feature.
    //
    // Specifically, namespaces should be generated for all of the following
    // namespaces below except for "f", which should not be generated:
    //
    //   namespace a { export declare const a }
    //   namespace b { export declare let [[b]] }
    //   namespace c { export declare function c() }
    //   namespace d { export declare class d {} }
    //   namespace e { export declare enum e {} }
    //   namespace f { export declare namespace f {} }
    //
    // The TypeScript compiler compiles this into the following code (notice "f"
    // is missing):
    //
    //   var a; (function (a_1) {})(a || (a = {}));
    //   var b; (function (b_1) {})(b || (b = {}));
    //   var c; (function (c_1) {})(c || (c = {}));
    //   var d; (function (d_1) {})(d || (d = {}));
    //   var e; (function (e_1) {})(e || (e = {}));
    //
    // Note that this should not be implemented by declaring symbols for "export
    // declare" statements because the TypeScript compiler doesn't generate any
    // code for these statements, so these statements are actually references to
    // global variables. There is one exception, which is that local variables
    // *should* be declared as symbols because they are replaced with. This seems
    // like very arbitrary behavior but it's what the TypeScript compiler does,
    // so we try to match it.
    //
    // Specifically, in the following code below "a" and "b" should be declared
    // and should be substituted with "ns.a" and "ns.b" but the other symbols
    // shouldn't. References to the other symbols actually refer to global
    // variables instead of to symbols that are exported from the namespace.
    // This is the case as of TypeScript 4.3. I assume this is a TypeScript bug:
    //
    //   namespace ns {
    //     export declare const a
    //     export declare let [[b]]
    //     export declare function c()
    //     export declare class d { }
    //     export declare enum e { }
    //     console.log(a, b, c, d, e)
    //   }
    //
    // The TypeScript compiler compiles this into the following code:
    //
    //   var ns;
    //   (function (ns) {
    //       console.log(ns.a, ns.b, c, d, e);
    //   })(ns || (ns = {}));
    //
    // Relevant issue: https://github.com/evanw/esbuild/issues/1158
    has_non_local_export_declare_inside_namespace: bool,

    // When this flag is enabled, we attempt to fold all expressions that
    // TypeScript would consider to be "constant expressions". This flag is
    // enabled inside each enum body block since TypeScript requires numeric
    // constant folding in enum definitions.
    //
    // We also enable this flag in certain cases in JavaScript files such as when
    // parsing "const" declarations at the top of a non-ESM file, but we still
    // reuse TypeScript's notion of "constant expressions" for our own convenience.
    //
    // As of TypeScript 5.0, a "constant expression" is defined as follows:
    //
    //   An expression is considered a constant expression if it is
    //
    //   * a number or string literal,
    //   * a unary +, -, or ~ applied to a numeric constant expression,
    //   * a binary +, -, *, /, %, **, <<, >>, >>>, |, &, ^ applied to two numeric constant expressions,
    //   * a binary + applied to two constant expressions whereof at least one is a string,
    //   * a template expression where each substitution expression is a constant expression,
    //   * a parenthesized constant expression,
    //   * a dotted name (e.g. x.y.z) that references a const variable with a constant expression initializer and no type annotation,
    //   * a dotted name that references an enum member with an enum literal type, or
    //   * a dotted name indexed by a string literal (e.g. x.y["z"]) that references an enum member with an enum literal type.
    //
    // More detail: https://github.com/microsoft/TypeScript/pull/50528. Note that
    // we don't implement certain items in this list. For example, we don't do all
    // number-to-string conversions since ours might differ from how JavaScript
    // would do it, which would be a correctness issue.
    should_fold_type_script_constant_expressions: bool,

    allow_in: bool,
    has_top_level_return: bool,
    latest_return_had_semicolon: bool,
    message_about_this_is_undefined: bool,
    is_control_flow_dead: bool,
    should_add_key_comment: bool,

    // If this is true, then all top-level statements are wrapped in a try/catch
    will_wrap_module_in_try_catch_for_using: bool,
}

#[derive(Default)]
struct GlobPatternImport<'a> {
    assert_or_with: Option<ast::ImportAssertOrWith>,
    parts: Vec<helpers::GlobPart>,
    name: &'a str,
    approximate_range: Range,
    r#ref: Ref,
    kind: ast::ImportKind,
    phase: ast::ImportPhase,
}

#[derive(Default)]
struct NamespaceImportItems<'a> {
    entries: HashMap<&'a str, ast::LocRef>,
    import_record_index: u32,
}

#[derive(Default)]
struct StringLocalForYarnPnP<'a> {
    value: &'a [u16],
    loc: Loc,
}

#[derive(Default)]
struct InjectedSymbolSource {
    source: Source,
    loc: Loc,
}

#[derive(Default)]
struct InjectedDotName<'a> {
    parts: Vec<&'a str>,
    injected_define_index: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
#[allow(clippy::enum_variant_names)] // Go names
enum ImportNamespaceCallKind {
    ExprKindCall,
    ExprKindNew,
    ExprKindJSXTag,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ImportNamespaceCall {
    r#ref: Ref,
    kind: ImportNamespaceCallKind,
}

#[derive(Default)]
struct ThenCatchChain<'a> {
    next_target: Option<E<'a>>,
    catch_loc: Loc,
    has_multiple_args: bool,
    has_catch: bool,
}

// This is used as part of an incremental build cache key. Some of these values
// can potentially change between builds if they are derived from nearby
// "package.json" or "tsconfig.json" files that were changed since the last
// build.
#[derive(Default)]
pub struct Options<'a> {
    injected_files: &'a [config::InjectedFile],
    jsx: config::JSXOptions<'a>,
    ts_always_strict: Option<Arc<config::TSAlwaysStrict>>,
    mangle_props: Option<config::Regexp>,
    reserve_props: Option<config::Regexp>,
    drop_labels: &'a [String],

    // This pointer will always be different for each build but the contents
    // shouldn't ever behave different semantically. We ignore this field for the
    // equality comparison.
    defines: Option<Arc<config::ProcessedDefines<'a>>>,

    // This is an embedded struct. Always access these directly instead of off
    // the name "optionsThatSupportStructuralEquality". This is only grouped like
    // this to make the equality comparison easier and safer (and hopefully faster).
    structural: OptionsThatSupportStructuralEquality,
}
#[derive(Clone, Default)]
pub struct OptionsThatSupportStructuralEquality {
    original_target_env: String,
    module_type_data: js_ast::ModuleTypeData,
    unsupported_js_features: compat::JSFeature,
    unsupported_js_feature_overrides: compat::JSFeature,
    unsupported_js_feature_overrides_mask: compat::JSFeature,

    // Byte-sized values go here (gathered together here to keep this object compact)
    ts: config::TSOptions,
    mode: config::Mode,
    platform: config::Platform,
    output_format: config::Format,
    log_path_style: logger::PathStyle,
    code_path_style: logger::PathStyle,
    ascii_only: bool,
    keep_names: bool,
    minify_syntax: bool,
    minify_identifiers: bool,
    minify_whitespace: bool,
    omit_runtime_for_tests: bool,
    omit_jsx_runtime_for_tests: bool,
    ignore_dce_annotations: bool,
    tree_shaking: bool,
    drop_debugger: bool,
    mangle_quoted: bool,

    // This is an internal-only option used for the implementation of Yarn PnP
    decode_hydrate_runtime_state_yarn_pnp: bool,
}
impl std::ops::Deref for Options<'_> {
    type Target = OptionsThatSupportStructuralEquality;
    fn deref(&self) -> &Self::Target {
        &self.structural
    }
}
impl std::ops::DerefMut for Options<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.structural
    }
}

pub fn options_for_yarn_pnp() -> Options<'static> {
    Options {
        structural: OptionsThatSupportStructuralEquality {
            decode_hydrate_runtime_state_yarn_pnp: true,
            ..Default::default()
        },
        ..Default::default()
    }
}
pub fn options_from_config<'a>(options: &'a config::Options<'a>) -> Options<'a> {
    Options {
        injected_files: &options.injected_files,
        jsx: copy_jsx_options(&options.jsx),
        defines: options.defines.clone(),
        ts_always_strict: options.ts_always_strict.clone(),
        mangle_props: options.mangle_props.clone(),
        reserve_props: options.reserve_props.clone(),
        drop_labels: &options.drop_labels,
        structural: OptionsThatSupportStructuralEquality {
            original_target_env: options.original_target_env.clone(),
            module_type_data: options.module_type_data.clone(),
            unsupported_js_features: options.unsupported_js_features,
            unsupported_js_feature_overrides: options.unsupported_js_feature_overrides,
            unsupported_js_feature_overrides_mask: options.unsupported_js_feature_overrides_mask,
            ts: options.ts,
            mode: options.mode,
            platform: options.platform,
            output_format: options.output_format,
            log_path_style: options.log_path_style,
            code_path_style: options.code_path_style,
            ascii_only: options.ascii_only,
            keep_names: options.keep_names,
            minify_syntax: options.minify_syntax,
            minify_identifiers: options.minify_identifiers,
            minify_whitespace: options.minify_whitespace,
            omit_runtime_for_tests: options.omit_runtime_for_tests,
            omit_jsx_runtime_for_tests: options.omit_jsx_runtime_for_tests,
            ignore_dce_annotations: options.ignore_dce_annotations,
            tree_shaking: options.tree_shaking,
            drop_debugger: options.drop_debugger,
            mangle_quoted: options.mangle_quoted,
            decode_hydrate_runtime_state_yarn_pnp: false,
        },
    }
}

// Note: JSX settings can be overridden by file pragmas. Copy only the
// configuration and primitive payloads, never a shared AST node.
fn copy_jsx_options<'a>(jsx: &config::JSXOptions<'a>) -> config::JSXOptions<'a> {
    fn copy_expr<'a>(e: &config::DefineExpr<'a>) -> config::DefineExpr<'a> {
        use config::DefineConstant::*;
        config::DefineExpr {
            constant: e.constant.as_ref().map(|c| match c {
                EUndefined(x) => EUndefined(*x),
                ENull(x) => ENull(*x),
                EBoolean(x) => EBoolean(*x),
                ENumber(x) => ENumber(*x),
                EBigInt(x) => EBigInt(js_ast::EBigInt { value: x.value }),
                EString(x) => EString(js_ast::EString { ..*x }),
            }),
            parts: e.parts.clone(),
            injected_define_index: e.injected_define_index,
        }
    }
    config::JSXOptions {
        factory: copy_expr(&jsx.factory),
        fragment: copy_expr(&jsx.fragment),
        import_source: jsx.import_source.clone(),
        ..*jsx
    }
}
impl PartialEq for OptionsThatSupportStructuralEquality {
    fn eq(&self, other: &Self) -> bool {
        let a = &self.module_type_data;
        let b = &other.module_type_data;
        a.r#type == b.r#type
            && a.range == b.range
            && match (&a.source, &b.source) {
                (None, None) => true,
                (Some(x), Some(y)) => Arc::ptr_eq(x, y),
                _ => false,
            }
            && self.original_target_env == other.original_target_env
            && self.unsupported_js_features == other.unsupported_js_features
            && self.unsupported_js_feature_overrides == other.unsupported_js_feature_overrides
            && self.unsupported_js_feature_overrides_mask == other.unsupported_js_feature_overrides_mask
            && self.ts == other.ts
            && self.mode == other.mode
            && self.platform == other.platform
            && self.output_format == other.output_format
            && self.log_path_style == other.log_path_style
            && self.code_path_style == other.code_path_style
            && self.ascii_only == other.ascii_only
            && self.keep_names == other.keep_names
            && self.minify_syntax == other.minify_syntax
            && self.minify_identifiers == other.minify_identifiers
            && self.minify_whitespace == other.minify_whitespace
            && self.omit_runtime_for_tests == other.omit_runtime_for_tests
            && self.omit_jsx_runtime_for_tests == other.omit_jsx_runtime_for_tests
            && self.ignore_dce_annotations == other.ignore_dce_annotations
            && self.tree_shaking == other.tree_shaking
            && self.drop_debugger == other.drop_debugger
            && self.mangle_quoted == other.mangle_quoted
            && self.decode_hydrate_runtime_state_yarn_pnp == other.decode_hydrate_runtime_state_yarn_pnp
    }
}

fn same_source(a: &Source, b: &Source) -> bool {
    a.index == b.index
        && a.key_path == b.key_path
        && a.pretty_paths == b.pretty_paths
        && a.identifier_name == b.identifier_name
        && a.contents == b.contents
}

/// Type marker for a frozen [`Options`] stored in [`cache::JSCache`].
pub struct CachedOptions;

// SAFETY: `Options<'a>` has uniform layout across lifetimes and contains no
// interior mutability.
unsafe impl arena::ArenaValue for CachedOptions {
    type Value<'a> = Options<'a>;
}

fn clone_define_expr_in<'a>(e: &config::DefineExpr<'_>, alloc: Alloc<'a>) -> config::DefineExpr<'a> {
    use config::DefineConstant::*;
    config::DefineExpr {
        constant: e.constant.as_ref().map(|c| match c {
            EUndefined(x) => EUndefined(*x),
            ENull(x) => ENull(*x),
            EBoolean(x) => EBoolean(*x),
            ENumber(x) => ENumber(*x),
            EBigInt(x) => EBigInt(js_ast::EBigInt { value: alloc.str(x.value) }),
            EString(x) => EString(js_ast::EString { value: alloc.slice(x.value), ..*x }),
        }),
        parts: e.parts.clone(),
        injected_define_index: e.injected_define_index,
    }
}

fn clone_define_data_in<'a>(d: &config::DefineData<'_>, alloc: Alloc<'a>) -> config::DefineData<'a> {
    config::DefineData {
        key_parts: d.key_parts.clone(),
        define_expr: d.define_expr.as_ref().map(|e| Arc::new(clone_define_expr_in(e, alloc))),
        flags: d.flags,
    }
}

fn clone_processed_defines_in<'a>(
    defines: &config::ProcessedDefines<'_>,
    alloc: Alloc<'a>,
) -> Arc<config::ProcessedDefines<'a>> {
    Arc::new(config::ProcessedDefines {
        identifier_defines: defines
            .identifier_defines
            .iter()
            .map(|(k, v)| (k.clone(), clone_define_data_in(v, alloc)))
            .collect(),
        dot_defines: defines
            .dot_defines
            .iter()
            .map(|(k, v)| (k.clone(), v.iter().map(|d| clone_define_data_in(d, alloc)).collect()))
            .collect(),
    })
}

impl Options<'_> {
    pub fn injected_files(&self) -> &[config::InjectedFile] {
        self.injected_files
    }

    pub fn drop_labels(&self) -> &[String] {
        self.drop_labels
    }

    /// Clones these options into `alloc` using caller-owned `injected_files`
    /// and `drop_labels` slices tied to `'a`.
    pub fn clone_in_with<'a>(
        &self,
        alloc: Alloc<'a>,
        injected_files: &'a [config::InjectedFile],
        drop_labels: &'a [String],
    ) -> Options<'a> {
        Options {
            injected_files,
            jsx: config::JSXOptions {
                factory: clone_define_expr_in(&self.jsx.factory, alloc),
                fragment: clone_define_expr_in(&self.jsx.fragment, alloc),
                import_source: self.jsx.import_source.clone(),
                parse: self.jsx.parse,
                preserve: self.jsx.preserve,
                automatic_runtime: self.jsx.automatic_runtime,
                development: self.jsx.development,
                side_effects: self.jsx.side_effects,
            },
            ts_always_strict: self.ts_always_strict.clone(),
            mangle_props: self.mangle_props.clone(),
            reserve_props: self.reserve_props.clone(),
            drop_labels,
            defines: self.defines.as_ref().map(|d| clone_processed_defines_in(d, alloc)),
            structural: self.structural.clone(),
        }
    }

    /// Freezes a self-contained copy of these options for use as a cache key.
    pub fn to_frozen(&self) -> arena::Frozen<CachedOptions> {
        arena::Frozen::<CachedOptions>::new_with(
            (self.injected_files.to_vec(), self.drop_labels.to_vec()),
            |alloc, (injected_files, drop_labels)| self.clone_in_with(alloc, injected_files, drop_labels),
        )
    }

    pub fn equal(&self, b: &Options<'_>) -> bool {
        // Compare "optionsThatSupportStructuralEquality"
        if self.structural != b.structural {
            return false;
        }

        // Compare "tsAlwaysStrict"
        match (&self.ts_always_strict, &b.ts_always_strict) {
            (None, None) => {}
            (Some(x), Some(y))
                if x.value == y.value
                    && x.name == y.name
                    && x.range == y.range
                    && same_source(&x.source, &y.source) => {}
            _ => return false,
        }

        // Compare "mangleProps" and "reserveProps"
        if !is_same_regexp(&self.mangle_props, &b.mangle_props)
            || !is_same_regexp(&self.reserve_props, &b.reserve_props)
        {
            return false;
        }

        // Compare "dropLabels"
        if self.drop_labels != b.drop_labels {
            return false;
        }

        // Compare "injectedFiles"
        if self.injected_files.len() != b.injected_files.len() {
            return false;
        }
        for (x, y) in self.injected_files.iter().zip(b.injected_files) {
            if !same_source(&x.source, &y.source)
                || x.define_name != y.define_name
                || x.exports.len() != y.exports.len()
            {
                return false;
            }
            for (a, b) in x.exports.iter().zip(&y.exports) {
                if a.alias != b.alias || a.loc != b.loc {
                    return false;
                }
            }
        }

        // Compare "jsx"
        if self.jsx.parse != b.jsx.parse
            || !jsx_exprs_equal(&self.jsx.factory, &b.jsx.factory)
            || !jsx_exprs_equal(&self.jsx.fragment, &b.jsx.fragment)
        {
            return false;
        }

        // Do a cheap assert that the defines object hasn't changed
        let counts = |d: &Arc<config::ProcessedDefines<'_>>| (d.identifier_defines.len(), d.dot_defines.len());
        assert_eq!(self.defines.as_ref().map(counts), b.defines.as_ref().map(counts), "Internal error");
        true
    }
}

fn is_same_regexp(a: &Option<config::Regexp>, b: &Option<config::Regexp>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.string() == b.string(),
        _ => false,
    }
}

fn jsx_exprs_equal(a: &config::DefineExpr<'_>, b: &config::DefineExpr<'_>) -> bool {
    if a.parts != b.parts {
        return false;
    }
    // Note: This is ValuesLookTheSame restricted to config's inline primitives.
    use config::DefineConstant::*;
    match (&a.constant, &b.constant) {
        (None, None) | (Some(ENull(_)), Some(ENull(_))) | (Some(EUndefined(_)), Some(EUndefined(_))) => true,
        (Some(EBoolean(x)), Some(EBoolean(y))) => x.value == y.value,
        (Some(ENumber(x)), Some(ENumber(y))) => {
            x.value == y.value && x.value.is_sign_negative() == y.value.is_sign_negative()
        }
        (Some(EString(x)), Some(EString(y))) => x.value == y.value,
        (Some(EBigInt(x)), Some(EBigInt(y))) => js_ast::check_equality_big_int(x.value, y.value) == Some(true),
        _ => false,
    }
}

#[derive(Default)]
struct TempRef<'a> {
    value_or_nil: Option<Expr<'a>>,
    r#ref: Ref,
}

const LOC_MODULE_SCOPE: i32 = -1;
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ScopeOrder {
    scope: ScopeId,
    loc: Loc,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AwaitOrYield {
    #[default]
    // The keyword is used as an identifier, not a special expression
    AllowIdent,

    // Declaring the identifier is forbidden, and the keyword is used as a special expression
    AllowExpr,

    // Declaring the identifier is forbidden, and using the identifier is also forbidden
    ForbidAll,
}
// This is function-specific information used during parsing. It is saved and
// restored on the call stack around code that parses nested functions and
// arrow expressions.
#[derive(Default)]
struct FnOrArrowDataParse {
    arrow_arg_errors: Option<DeferredArrowArgErrors>,
    decorator_scope: Option<ScopeId>,
    async_range: Range,
    needs_async_loc: Loc,
    r#await: AwaitOrYield,
    r#yield: AwaitOrYield,
    allow_super_call: bool,
    allow_super_property: bool,
    is_top_level: bool,
    is_constructor: bool,
    is_type_script_declare: bool,
    is_this_disallowed: bool,
    is_return_disallowed: bool,

    // In TypeScript, forward declarations of functions have no bodies
    allow_missing_body_for_type_script: bool,
}

// This is function-specific information used during visiting. It is saved and
// restored on the call stack around code that parses nested functions and
// arrow expressions.
#[derive(Default)]
struct FnOrArrowDataVisit {
    // This is used to silence unresolvable imports due to "require" calls inside
    // a try/catch statement. The assumption is that the try/catch statement is
    // there to handle the case where the reference to "require" crashes.
    try_body_count: i32,
    try_catch_loc: Loc,

    is_arrow: bool,
    is_async: bool,
    is_generator: bool,
    is_inside_loop: bool,
    is_inside_switch: bool,
    is_derived_class_ctor: bool,
    is_outside_fn_or_arrow: bool,
    should_lower_super_property_access: bool,
}

// This is function-specific information used during visiting. It is saved and
// restored on the call stack around code that parses nested functions (but not
// nested arrow functions).
#[derive(Default)]
struct FnOnlyDataVisit {
    // This is a reference to the magic "arguments" variable that exists inside
    // functions in JavaScript. It will be non-nil inside functions and nil
    // otherwise.
    arguments_ref: Option<Ref>,

    // Arrow functions don't capture the value of "this" and "arguments". Instead,
    // the values are inherited from the surrounding context. If arrow functions
    // are turned into regular functions due to lowering, we will need to generate
    // local variables to capture these values so they are preserved correctly.
    this_capture_ref: Option<Ref>,
    arguments_capture_ref: Option<Ref>,

    // If true, we're inside a static class context where "this" expressions
    // should be replaced with the class name.
    should_replace_this_with_inner_class_name_ref: bool,

    // This is true if "this" is equal to the class name. It's true if we're in a
    // static class field initializer, a static class method, or a static class
    // block.
    is_in_static_class_context: bool,

    // This is a reference to the enclosing class name if there is one. It's used
    // to implement "this" and "super" references. A name is automatically generated
    // if one is missing so this will always be present inside a class body.
    inner_class_name_ref: Option<Ref>,

    // If we're inside an async arrow function and async functions are not
    // supported, then we will have to convert that arrow function to a generator
    // function. That means references to "arguments" inside the arrow function
    // will have to reference a captured variable instead of the real variable.
    is_inside_async_arrow_fn: bool,

    // If false, disallow "new.target" expressions. We disallow all "new.target"
    // expressions at the top-level of the file (i.e. not inside a function or
    // a class field). Technically since CommonJS files are wrapped in a function
    // you can use "new.target" in node as an alias for "undefined" but we don't
    // support that.
    is_new_target_allowed: bool,

    // If false, the value for "this" is the top-level module scope "this" value.
    // That means it's "undefined" for ECMAScript modules and "exports" for
    // CommonJS modules. We track this information so that we can substitute the
    // correct value for these top-level "this" references at compile time instead
    // of passing the "this" expression through to the output and leaving the
    // interpretation up to the run-time behavior of the generated code.
    //
    // If true, the value for "this" is nested inside something (either a function
    // or a class declaration). That means the top-level module scope "this" value
    // has been shadowed and is now inaccessible.
    is_this_nested: bool,

    // If true, "this" is used in current function scope.
    has_this_usage: bool,

    // Do not warn about "this" being undefined for code that the TypeScript
    // compiler generates that looks like this:
    //
    //   var __rest = (this && this.__rest) || function (s, e) {
    //     ...
    //   };
    //
    silence_message_about_this_being_undefined: bool,
}

#[repr(i8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LivenessStatus {
    AlwaysDead = -1,
    LivenessUnknown = 0,
    AlwaysLive = 1,
}

struct SwitchCaseLiveness {
    status: LivenessStatus,
    can_fall_through: bool,
}

fn analyze_switch_cases_for_liveness(s: &js_ast::SSwitch<'_>) -> Vec<SwitchCaseLiveness> {
    use LivenessStatus::*;
    let mut cases = Vec::with_capacity(s.cases.len());
    let mut default_index = None;

    // Determine the status of the individual cases independently
    let mut max_status = AlwaysDead;
    for (i, c) in s.cases.iter().enumerate() {
        if c.value_or_nil.is_none() {
            default_index = Some(i);
        }

        // Check the value for strict equality
        let status = if max_status == AlwaysLive {
            AlwaysDead // Everything after an always-live case is always dead
        } else if let Some(value) = &c.value_or_nil {
            match js_ast::check_equality_if_no_side_effects(&s.test.data, &value.data, js_ast::StrictEquality) {
                Some(true) => AlwaysLive, // This branch will always be matched, and will be taken unless an earlier branch was taken
                Some(false) => AlwaysDead, // This branch will never be matched, and will not be taken unless there was fall-through
                None => LivenessUnknown,   // This branch depends on run-time values and may or may not be matched
            }
        } else {
            AlwaysDead // This is the default case, and will be filled in later
        };
        max_status = max_status.max(status);

        cases.push(SwitchCaseLiveness { status, can_fall_through: case_body_could_have_fall_through(&c.body) });
    }

    // Set the liveness for the default case last based on the other cases
    if let Some(default_index) = default_index {
        // The negation here transposes "always live" with "always dead"
        let status = match max_status {
            AlwaysLive => AlwaysDead,
            LivenessUnknown => LivenessUnknown,
            AlwaysDead => AlwaysLive,
        };
        max_status = max_status.max(status);
        cases[default_index].status = status;
    }

    // Then propagate fall-through information in linear fall-through order
    for i in 0..cases.len() {
        // Propagate state forward if this isn't dead. Note that the "can fall
        // through" flag does not imply "must fall through". The body may have
        // an embedded "break" inside an if statement, for example.
        if cases[i].status != AlwaysDead {
            let mut j = i + 1;
            while j < cases.len() && cases[j - 1].can_fall_through {
                cases[j].status = LivenessUnknown;
                j += 1;
            }
        } else if max_status > AlwaysDead && stmts_care_about_scope(&s.cases[i].body) {
            // Since adjacent cases share a scope, dead cases can potentially still
            // affect other cases that are live. Consider the following:
            //
            //   globalThis.foo = true
            //   switch (1) {
            //     case 0:
            //       let foo
            //     case 1:
            //       return foo
            //   }
            //
            // This code is supposed to throw a ReferenceError. But if we treat the
            // first case as dead code, then "let foo" will end up being removed and
            // the code will incorrectly return true instead.
            cases[i].status = LivenessUnknown;
        }
    }
    cases
}

// Check for potential fall-through by checking for a jump at the end of the body
fn case_body_could_have_fall_through(mut stmts: &[js_ast::Stmt<'_>]) -> bool {
    use js_ast::S;
    while let Some(stmt) = stmts.last() {
        match &stmt.data {
            S::SBlock(s) => stmts = &s.stmts, // If this ends with a block, check the block's body next
            S::SBreak(_) | S::SContinue(_) | S::SReturn(_) | S::SThrow(_) => return false,
            _ => break,
        }
    }
    true
}

const BLOOM_FILTER_SIZE: usize = 251;

struct DuplicateCaseValue {
    // Note: Keep an index into the switch instead of sharing its expression.
    index: usize,
    hash: u32,
}

#[derive(Default)]
struct DuplicateCaseChecker {
    cases: Vec<DuplicateCaseValue>,
    bloom_filter: [u8; BLOOM_FILTER_SIZE.div_ceil(8)],
}

impl DuplicateCaseChecker {
    fn reset(&mut self) {
        // Preserve capacity
        self.cases.clear();

        // This should be optimized by the compiler. See this for more information:
        // https://github.com/golang/go/issues/5373
        // Note: Go clears a *copy* of the array. Preserve the old bits here too.
        // They only cause extra collision checks, never false matches.
    }
}

impl Parser<'_> {
    // Note: Borrow the checker through the parser instead of passing two
    // mutable references to the same field. Reset it before each switch.
    fn check_duplicate_case(&mut self, cases: &[js_ast::Case<'_>], index: usize) {
        let dc = &mut self.duplicate_case_checker;
        let Some(expr) = &cases[index].value_or_nil else { return };
        if let Some(hash) = duplicate_case_hash(expr) {
            let bucket = hash as usize % BLOOM_FILTER_SIZE;
            let entry = &mut dc.bloom_filter[bucket / 8];
            let mask = 1u8 << (bucket % 8);

            // Check for collisions
            if (*entry & mask) != 0 {
                for c in &dc.cases {
                    if c.hash == hash {
                        let value = cases[c.index].value_or_nil.as_ref().unwrap();
                        let (equals, could_be_incorrect) = duplicate_case_equals(value, expr);
                        if equals {
                            let later_range = if matches!(expr.data, E::EString(_)) {
                                self.source.range_of_string(expr.loc)
                            } else {
                                self.source.range_of_operator_before(expr.loc, "case")
                            };
                            let earlier_range = if matches!(value.data, E::EString(_)) {
                                self.source.range_of_string(value.loc)
                            } else {
                                self.source.range_of_operator_before(value.loc, "case")
                            };
                            let text = if could_be_incorrect {
                                "This case clause may never be evaluated because it likely duplicates an earlier case clause"
                            } else {
                                "This case clause will never be evaluated because it duplicates an earlier case clause"
                            };
                            let kind =
                                if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                            let note = self.tracker.msg_data(earlier_range, "The earlier case clause is here:");
                            self.log.add_id_with_notes(
                                logger::MSG_ID_JS_DUPLICATE_CASE,
                                kind,
                                Some(&mut self.tracker),
                                later_range,
                                text,
                                vec![note],
                            );
                        }
                        return;
                    }
                }
            }

            *entry |= mask;
            dc.cases.push(DuplicateCaseValue { hash, index });
        }
    }
}

fn duplicate_case_hash(expr: &Expr<'_>) -> Option<u32> {
    use helpers::hash_combine;
    match &expr.data {
        E::EInlinedEnum(e) => duplicate_case_hash(&e.value),
        E::ENull(_) => Some(0),
        E::EUndefined(_) => Some(1),
        E::EBoolean(e) => Some(hash_combine(2, u32::from(e.value))),
        E::ENumber(e) => {
            let bits = e.value.to_bits();
            Some(hash_combine(hash_combine(3, bits as u32), (bits >> 32) as u32))
        }
        E::EString(e) => {
            let mut hash = 4;
            for &c in e.value {
                hash = hash_combine(hash, u32::from(c));
            }
            Some(hash)
        }
        E::EBigInt(e) => {
            let mut hash = 5;
            for (_, c) in go_std::utf8::runes(e.value.as_bytes()) {
                hash = hash_combine(hash, c as u32);
            }
            Some(hash)
        }
        E::EIdentifier(e) => Some(hash_combine(6, e.r#ref.inner_index)),
        E::EDot(e) => {
            let target = duplicate_case_hash(&e.target)?;
            Some(helpers::hash_combine_string(hash_combine(7, target), e.name))
        }
        E::EIndex(e) => {
            let target = duplicate_case_hash(&e.target)?;
            let index = duplicate_case_hash(&e.index)?;
            Some(hash_combine(hash_combine(8, target), index))
        }
        _ => None,
    }
}

fn duplicate_case_equals(left: &Expr<'_>, right: &Expr<'_>) -> (bool, bool) {
    if let E::EInlinedEnum(b) = &right.data {
        return duplicate_case_equals(left, &b.value);
    }

    match (&left.data, &right.data) {
        (E::EInlinedEnum(a), _) => duplicate_case_equals(&a.value, right),
        (E::ENull(_), E::ENull(_)) | (E::EUndefined(_), E::EUndefined(_)) => (true, false),
        (E::EBoolean(a), E::EBoolean(b)) => (a.value == b.value, false),
        (E::ENumber(a), E::ENumber(b)) => (a.value == b.value, false),
        (E::EString(a), E::EString(b)) => (helpers::utf16_equals_utf16(a.value, b.value), false),
        (E::EBigInt(a), E::EBigInt(b)) => (js_ast::check_equality_big_int(a.value, b.value) == Some(true), false),
        (E::EIdentifier(a), E::EIdentifier(b)) => (a.r#ref == b.r#ref, false),
        (E::EDot(a), E::EDot(b)) if a.optional_chain == b.optional_chain && a.name == b.name => {
            let (equals, _) = duplicate_case_equals(&a.target, &b.target);
            (equals, true)
        }
        (E::EIndex(a), E::EIndex(b))
            if a.optional_chain == b.optional_chain && duplicate_case_equals(&a.index, &b.index).0 =>
        {
            let (equals, _) = duplicate_case_equals(&a.target, &b.target);
            (equals, true)
        }
        _ => (false, false),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DuplicatePropertiesIn {
    Object,
    Class,
}

impl Parser<'_> {
    fn warn_about_duplicate_properties(&mut self, properties: &[js_ast::Property<'_>], in_: DuplicatePropertiesIn) {
        if properties.len() < 2 {
            return;
        }

        #[derive(Clone, Copy)]
        enum KeyKind {
            Normal,
            Get,
            Set,
            GetAndSet,
        }
        struct ExistingKey {
            loc: Loc,
            kind: KeyKind,
        }
        // Note: Borrow the original UTF-16 keys. This preserves the same
        // distinctions as Go's WTF-8 bytes, including lone surrogates.
        let mut instance_keys = HashMap::<&[u16], ExistingKey>::new();
        let mut static_keys = HashMap::<&[u16], ExistingKey>::new();

        for property in properties {
            if property.kind == js_ast::PropertySpread {
                continue;
            }
            if let E::EString(str) = &property.key.data {
                let keys =
                    if property.flags.has(js_ast::PROPERTY_IS_STATIC) { &mut static_keys } else { &mut instance_keys };
                let key = str.value;
                let mut next_key = ExistingKey { kind: KeyKind::Normal, loc: property.key.loc };

                if property.kind == js_ast::PropertyGetter {
                    next_key.kind = KeyKind::Get;
                } else if property.kind == js_ast::PropertySetter {
                    next_key.kind = KeyKind::Set;
                }

                if let Some(prev_key) = keys.get(key).filter(|_| {
                    (in_ != DuplicatePropertiesIn::Object || !helpers::utf16_equals_string(key, "__proto__"))
                        && (in_ != DuplicatePropertiesIn::Class || !helpers::utf16_equals_string(key, "constructor"))
                }) {
                    if matches!(
                        (prev_key.kind, next_key.kind),
                        (KeyKind::Get, KeyKind::Set) | (KeyKind::Set, KeyKind::Get)
                    ) {
                        next_key.kind = KeyKind::GetAndSet;
                    } else {
                        let (id, what, where_) = match in_ {
                            DuplicatePropertiesIn::Object => {
                                (logger::MSG_ID_JS_DUPLICATE_OBJECT_KEY, "key", "object literal")
                            }
                            DuplicatePropertiesIn::Class => {
                                (logger::MSG_ID_JS_DUPLICATE_CLASS_MEMBER, "member", "class body")
                            }
                        };
                        let r = js_lexer::range_of_identifier(self.source, property.key.loc);
                        let quoted = go_std::strconv::quote(&helpers::utf16_to_string(key));
                        let note = self.tracker.msg_data(
                            js_lexer::range_of_identifier(self.source, prev_key.loc),
                            format!("The original {what} {quoted} is here:"),
                        );
                        self.log.add_id_with_notes(
                            id,
                            logger::Warning,
                            Some(&mut self.tracker),
                            r,
                            format!("Duplicate {what} {quoted} in {where_}"),
                            vec![note],
                        );
                    }
                }

                keys.insert(key, next_key);
            }
        }
    }
}

fn is_jump_statement(data: &js_ast::S<'_>) -> bool {
    use js_ast::S;
    matches!(data, S::SBreak(_) | S::SContinue(_) | S::SReturn(_) | S::SThrow(_))
}

fn jump_stmts_look_the_same(left: &js_ast::S<'_>, right: &js_ast::S<'_>) -> bool {
    use js_ast::S;
    match (left, right) {
        (S::SBreak(a), S::SBreak(b)) => a.label.map(|l| l.r#ref) == b.label.map(|l| l.r#ref),
        (S::SContinue(a), S::SContinue(b)) => a.label.map(|l| l.r#ref) == b.label.map(|l| l.r#ref),
        (S::SReturn(a), S::SReturn(b)) => match (&a.value_or_nil, &b.value_or_nil) {
            (None, None) => true,
            (Some(a), Some(b)) => js_ast::values_look_the_same(&a.data, &b.data),
            _ => false,
        },
        (S::SThrow(a), S::SThrow(b)) => js_ast::values_look_the_same(&a.value.data, &b.value.data),
        _ => false,
    }
}

#[cfg(test)]
#[path = "cases_tests.rs"]
mod cases_tests;

// Note: The parser has no current scope before entering the module or after
// leaving it. All actual scope IDs are indices in the file's ScopeTree.
const NO_SCOPE: ScopeId = ScopeId(u32::MAX);

impl ScopeOrder {
    fn precedes(&self, loc: Loc) -> bool {
        self.loc.start < loc.start
    }
}

impl<'a> Parser<'a> {
    fn select_local_kind(&self, kind: js_ast::LocalKind) -> js_ast::LocalKind {
        // Use "var" instead of "let" and "const" if they aren't supported
        if matches!(kind, js_ast::LocalLet | js_ast::LocalConst)
            && self.options.unsupported_js_features.has(compat::CONST_AND_LET)
        {
            return js_ast::LocalVar;
        }

        // Use "var" instead of "let" and "const" if the variable declaration may
        // need to be separated from the initializer. This allows us to safely move
        // this declaration into a nested scope.
        if self.scopes[self.current_scope].parent.is_none()
            && matches!(kind, js_ast::LocalLet | js_ast::LocalConst)
            && (self.options.mode == config::ModeBundle || self.will_wrap_module_in_try_catch_for_using)
        {
            return js_ast::LocalVar;
        }

        // Optimization: use "let" instead of "const" because it's shorter. This is
        // only done when bundling because assigning to "const" is only an error when
        // bundling.
        if self.options.mode == config::ModeBundle && kind == js_ast::LocalConst && self.options.minify_syntax {
            return js_ast::LocalLet;
        }

        kind
    }

    fn push_scope_for_parse_pass(&mut self, kind: js_ast::ScopeKind, loc: Loc) -> usize {
        let parent = (self.current_scope != NO_SCOPE).then_some(self.current_scope);
        let scope = self.scopes.new_scope(js_ast::Scope {
            kind,
            parent,
            label: ast::LocRef { r#ref: ast::INVALID_REF, ..Default::default() },
            ..Default::default()
        });
        if let Some(parent) = parent {
            self.scopes[parent].children.push(scope);
            self.scopes[scope].strict_mode = self.scopes[parent].strict_mode;
            self.scopes[scope].use_strict_loc = self.scopes[parent].use_strict_loc;
        }
        self.current_scope = scope;

        // Enforce that scope locations are strictly increasing to help catch bugs
        // where the pushed scopes are mismatched between the first and second passes
        if let Some(prev) = self.scopes_in_order.last() {
            let prev_start = prev.loc.start;
            assert!(prev.precedes(loc), "Scope location {} must be greater than {prev_start}", loc.start);
        }

        // Copy down function arguments into the function body scope. That way we get
        // errors if a statement in the function body tries to re-declare any of the
        // arguments.
        if kind == js_ast::ScopeFunctionBody {
            let parent = parent.unwrap();
            assert_eq!(self.scopes[parent].kind, js_ast::ScopeFunctionArgs, "Internal error");
            let (parents, body) = self.scopes.scopes.split_at_mut(scope.0 as usize);
            for (&name, &member) in &parents[parent.0 as usize].members {
                // Don't copy down the optional function expression name. Re-declaring
                // the name of a function expression is allowed.
                let kind = self.symbols[member.r#ref.inner_index as usize].kind;
                if kind != ast::SymbolHoistedFunction {
                    body[0].members.insert(name, member);
                }
            }
        }

        // Remember the length in case we call popAndDiscardScope() later
        let scope_index = self.scopes_in_order.len();
        self.scopes_in_order.push(ScopeOrder { loc, scope });
        scope_index
    }

    fn pop_scope(&mut self) {
        // We cannot rename anything inside a scope containing a direct eval() call
        let scope = &self.scopes[self.current_scope];
        if scope.contains_direct_eval {
            for member in scope.members.values() {
                // Using direct eval when bundling is not a good idea in general because
                // esbuild must assume that it can potentially reach anything in any of
                // the containing scopes. We try to make it work but this isn't possible
                // in some cases.
                //
                // For example, symbols imported using an ESM import are a live binding
                // to the underlying symbol in another file. This is emulated during
                // scope hoisting by erasing the ESM import and just referencing the
                // underlying symbol in the flattened bundle directly. However, that
                // symbol may have a different name which could break uses of direct
                // eval:
                //
                //   // Before bundling
                //   import { foo as bar } from './foo.js'
                //   console.log(eval('bar'))
                //
                //   // After bundling
                //   let foo = 123 // The contents of "foo.js"
                //   console.log(eval('bar'))
                //
                // There really isn't any way to fix this. You can't just rename "foo" to
                // "bar" in the example above because there may be a third bundled file
                // that also contains direct eval and imports the same symbol with a
                // different conflicting import alias. And there is no way to store a
                // live binding to the underlying symbol in a variable with the import's
                // name so that direct eval can access it:
                //
                //   // After bundling
                //   let foo = 123 // The contents of "foo.js"
                //   const bar = /* cannot express a live binding to "foo" here */
                //   console.log(eval('bar'))
                //
                // Technically a "with" statement could potentially make this work (with
                // a big hit to performance), but they are deprecated and are unavailable
                // in strict mode. This is a non-starter since all ESM code is strict mode.
                //
                // So while we still try to obey the requirement that all symbol names are
                // pinned when direct eval is present, we make an exception for top-level
                // symbols in an ESM file when bundling is enabled. We make no guarantee
                // that "eval" will be able to reach these symbols and we allow them to be
                // renamed or removed by tree shaking.
                if self.options.mode == config::ModeBundle && scope.parent.is_none() && self.is_file_considered_esm {
                    continue;
                }

                self.symbols[member.r#ref.inner_index as usize].flags |= ast::MUST_NOT_BE_RENAMED;
            }
        }

        self.current_scope = scope.parent.unwrap_or(NO_SCOPE);
    }

    fn pop_and_discard_scope(&mut self, scope_index: usize) {
        // Unwind any newly-added scopes in reverse order
        for entry in self.scopes_in_order[scope_index..].iter().rev() {
            let scope = entry.scope;
            let parent = self.scopes[scope].parent.unwrap();
            assert_eq!(self.scopes[parent].children.pop(), Some(scope), "Internal error");
        }

        // Move up to the parent scope
        self.current_scope = self.scopes[self.current_scope].parent.unwrap();

        // Truncate the scope order where we started to pretend we never saw this scope
        self.scopes_in_order.truncate(scope_index);
    }

    fn pop_and_flatten_scope(&mut self, scope_index: usize) {
        // Move up to the parent scope
        let to_flatten = self.current_scope;
        let parent = self.scopes[to_flatten].parent.unwrap();
        self.current_scope = parent;

        // Erase this scope from the order. This will shift over the indices of all
        // the scopes that were created after us. However, we shouldn't have to
        // worry about other code with outstanding scope indices for these scopes.
        // These scopes were all created in between this scope's push and pop
        // operations, so they should all be child scopes and should all be popped
        // by the time we get here.
        self.scopes_in_order.remove(scope_index);

        // Remove the last child from the parent scope
        assert_eq!(self.scopes[parent].children.pop(), Some(to_flatten), "Internal error");

        // Reparent our child scopes into our parent
        for scope in std::mem::take(&mut self.scopes[to_flatten].children) {
            self.scopes[scope].parent = Some(parent);
            self.scopes[parent].children.push(scope);
        }

        // Note: Go collects the discarded scope. Reuse the last slot for the
        // common case of parentheses without any nested scopes. If there are
        // later scopes, moving them would invalidate their ScopeIds.
        if to_flatten.0 as usize + 1 == self.scopes.scopes.len() {
            self.scopes.scopes.pop();
        }
    }

    // Undo all scopes pushed and popped after this scope index. This assumes that
    // the scope stack is at the same level now as it was at the given scope index.
    fn discard_scopes_up_to(&mut self, scope_index: usize) {
        // Remove any direct children from their parent
        for child in &self.scopes_in_order[scope_index..] {
            if self.scopes[child.scope].parent == Some(self.current_scope) {
                let children = &mut self.scopes[self.current_scope].children;
                if let Some(i) = children.iter().rposition(|&id| id == child.scope) {
                    children.remove(i);
                }
            }
        }

        // Truncate the scope order where we started to pretend we never saw this scope
        self.scopes_in_order.truncate(scope_index);
    }

    // Note: Names are bytes (see the note on strings in "js_ast.rs"). Pass the name of an
    // identifier with "as_bytes()".
    fn new_symbol(&mut self, kind: ast::SymbolKind, name: &'a [u8]) -> Ref {
        let r = Ref { source_index: self.source.index, inner_index: self.symbols.len() as u32 };
        self.symbols.push(ast::Symbol {
            kind,
            original_name: name,
            link: ast::AtomicRef::new(ast::INVALID_REF),
            ..Default::default()
        });
        if self.options.ts.parse {
            self.ts_use_counts.push(0);
        }
        r
    }

    // This is similar to "ast.MergeSymbols" but it works with this parser's
    // one-level symbol map instead of the linker's two-level symbol map. It also
    // doesn't handle cycles since they shouldn't come up due to the way this
    // function is used.
    fn merge_symbols(&mut self, old: Ref, new: Ref) -> Ref {
        if old == new {
            return new;
        }

        let old_index = old.inner_index as usize;
        let old_link = self.symbols[old_index].link();
        if old_link != ast::INVALID_REF {
            let link = self.merge_symbols(old_link, new);
            self.symbols[old_index].set_link(link);
            return link;
        }

        let new_index = new.inner_index as usize;
        let new_link = self.symbols[new_index].link();
        if new_link != ast::INVALID_REF {
            let link = self.merge_symbols(old, new_link);
            self.symbols[new_index].set_link(link);
            return link;
        }

        self.symbols[old_index].set_link(new);
        // Note: Split the symbol list to borrow the two distinct entries.
        if old_index < new_index {
            let (older, newer) = self.symbols.split_at_mut(new_index);
            newer[0].merge_contents_with(&older[old_index]);
        } else {
            let (older, newer) = self.symbols.split_at_mut(old_index);
            older[new_index].merge_contents_with(&newer[0]);
        }
        new
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(clippy::enum_variant_names)] // These are the names used in the Go code
enum MergeResult {
    MergeForbidden,
    MergeReplaceWithNew,
    MergeOverwriteWithNew,
    MergeKeepExisting,
    MergeBecomePrivateGetSetPair,
    MergeBecomePrivateStaticGetSetPair,
}

impl<'a> Parser<'a> {
    fn can_merge_symbols(&self, scope: ScopeId, existing: ast::SymbolKind, new: ast::SymbolKind) -> MergeResult {
        use MergeResult::*;
        if existing == ast::SymbolUnbound {
            return MergeReplaceWithNew;
        }

        // In TypeScript, imports are allowed to silently collide with symbols within
        // the module. Presumably this is because the imports may be type-only:
        //
        //   import {Foo} from 'bar'
        //   class Foo {}
        //
        if self.options.ts.parse && existing == ast::SymbolImport {
            return MergeReplaceWithNew;
        }

        // "enum Foo {} enum Foo {}"
        if new == ast::SymbolTSEnum && existing == ast::SymbolTSEnum {
            return MergeKeepExisting;
        }

        // "namespace Foo { ... } enum Foo {}"
        if new == ast::SymbolTSEnum && existing == ast::SymbolTSNamespace {
            return MergeReplaceWithNew;
        }

        // "namespace Foo { ... } namespace Foo { ... }"
        // "function Foo() {} namespace Foo { ... }"
        // "enum Foo {} namespace Foo { ... }"
        if new == ast::SymbolTSNamespace
            && matches!(
                existing,
                ast::SymbolTSNamespace
                    | ast::SymbolHoistedFunction
                    | ast::SymbolGeneratorOrAsyncFunction
                    | ast::SymbolTSEnum
                    | ast::SymbolClass
            )
        {
            return MergeKeepExisting;
        }

        // "var foo; var foo;"
        // "var foo; function foo() {}"
        // "function foo() {} var foo;"
        // "function *foo() {} function *foo() {}" but not "{ function *foo() {} function *foo() {} }"
        if new.is_hoisted_or_function()
            && existing.is_hoisted_or_function()
            && (matches!(
                self.scopes[scope].kind,
                js_ast::ScopeEntry | js_ast::ScopeFunctionBody | js_ast::ScopeFunctionArgs
            ) || (new == existing && new.is_hoisted()))
        {
            return MergeReplaceWithNew;
        }

        // "get #foo() {} set #foo() {}"
        // "set #foo() {} get #foo() {}"
        if (existing == ast::SymbolPrivateGet && new == ast::SymbolPrivateSet)
            || (existing == ast::SymbolPrivateSet && new == ast::SymbolPrivateGet)
        {
            return MergeBecomePrivateGetSetPair;
        }
        if (existing == ast::SymbolPrivateStaticGet && new == ast::SymbolPrivateStaticSet)
            || (existing == ast::SymbolPrivateStaticSet && new == ast::SymbolPrivateStaticGet)
        {
            return MergeBecomePrivateStaticGetSetPair;
        }

        // "try {} catch (e) { var e }"
        if existing == ast::SymbolCatchIdentifier && new == ast::SymbolHoisted {
            return MergeReplaceWithNew;
        }

        // "function() { var arguments }"
        if existing == ast::SymbolArguments && new == ast::SymbolHoisted {
            return MergeKeepExisting;
        }

        // "function() { let arguments }"
        if existing == ast::SymbolArguments && new != ast::SymbolHoisted {
            return MergeOverwriteWithNew;
        }

        MergeForbidden
    }

    fn add_symbol_already_declared_error(&mut self, name: &[u8], new_loc: Loc, old_loc: Loc) {
        let name = go_std::strconv::quote(name);
        let note = self.tracker.msg_data(
            js_lexer::range_of_identifier(self.source, old_loc),
            format!("The symbol {name} was originally declared here:"),
        );
        self.log.add_error_with_notes(
            Some(&mut self.tracker),
            js_lexer::range_of_identifier(self.source, new_loc),
            format!("The symbol {name} has already been declared"),
            vec![note],
        );
    }

    fn declare_symbol(&mut self, kind: ast::SymbolKind, loc: Loc, name: &'a [u8]) -> Ref {
        use MergeResult::*;
        self.check_for_unrepresentable_identifier(loc, name);

        // Allocate a new symbol
        let mut r = self.new_symbol(kind, name);

        // Check for a collision in the declaring scope
        if let Some(&existing) = self.scopes[self.current_scope].members.get(name) {
            let index = existing.r#ref.inner_index as usize;
            match self.can_merge_symbols(self.current_scope, self.symbols[index].kind, kind) {
                MergeForbidden => {
                    self.add_symbol_already_declared_error(name, loc, existing.loc);
                    return existing.r#ref;
                }
                MergeKeepExisting => r = existing.r#ref,
                MergeReplaceWithNew => {
                    let symbol = &mut self.symbols[index];
                    symbol.set_link(r);
                    self.scopes[self.current_scope].replaced.push(existing);

                    // If these are both functions, remove the overwritten declaration
                    if self.options.minify_syntax && kind.is_function() && symbol.kind.is_function() {
                        symbol.flags |= ast::REMOVE_OVERWRITTEN_FUNCTION_DECLARATION;
                    }
                }
                MergeBecomePrivateGetSetPair => {
                    r = existing.r#ref;
                    self.symbols[index].kind = ast::SymbolPrivateGetSetPair;
                }
                MergeBecomePrivateStaticGetSetPair => {
                    r = existing.r#ref;
                    self.symbols[index].kind = ast::SymbolPrivateStaticGetSetPair;
                }
                MergeOverwriteWithNew => {}
            }
        }

        // Overwrite this name in the declaring scope
        self.scopes[self.current_scope].members.insert(name, js_ast::ScopeMember { r#ref: r, loc });
        r
    }
}

// This type is just so we can use Go's native sort function
// Note: Rust's sort_by_key takes the ordering key directly.
fn scope_member_order(member: &js_ast::ScopeMember) -> (u32, u32) {
    (member.r#ref.inner_index, member.r#ref.source_index)
}

impl<'a> Parser<'a> {
    fn hoist_symbols(&mut self, scope: ScopeId) {
        // Duplicate function declarations are forbidden in nested blocks in strict
        // mode. Separately, they are also forbidden at the top-level of modules.
        // This check needs to be delayed until now instead of being done when the
        // functions are declared because we potentially need to scan the whole file
        // to know if the file is considered to be in strict mode (or is considered
        // to be a module). We might only encounter an "export {}" clause at the end
        // of the file.
        if (self.scopes[scope].strict_mode != js_ast::SloppyMode && self.scopes[scope].kind == js_ast::ScopeBlock)
            || (self.scopes[scope].parent.is_none() && self.is_file_considered_esm)
        {
            for i in 0..self.scopes[scope].replaced.len() {
                let replaced = self.scopes[scope].replaced[i];
                let symbol = &self.symbols[replaced.r#ref.inner_index as usize];
                if symbol.kind.is_function() {
                    let name = symbol.original_name;
                    if let Some(&member) = self.scopes[scope].members.get(name) {
                        if !self.symbols[member.r#ref.inner_index as usize].kind.is_function() {
                            continue;
                        }
                        let mut notes;
                        if self.scopes[scope].parent.is_none() && self.is_file_considered_esm {
                            (_, notes) = self.why_es_module();
                            notes[0].text = format!(
                                "Duplicate top-level function declarations are not allowed in an ECMAScript module. {}",
                                notes[0].text
                            );
                        } else {
                            let where_;
                            (where_, notes) = self.why_strict_mode(scope);
                            notes[0].text = format!(
                                "Duplicate function declarations are not allowed in nested blocks {where_}. {}",
                                notes[0].text
                            );
                        }

                        let name = go_std::strconv::quote(name);
                        notes.insert(
                            0,
                            self.tracker.msg_data(
                                js_lexer::range_of_identifier(self.source, replaced.loc),
                                format!("The symbol {name} was originally declared here:"),
                            ),
                        );
                        self.log.add_error_with_notes(
                            Some(&mut self.tracker),
                            js_lexer::range_of_identifier(self.source, member.loc),
                            format!("The symbol {name} has already been declared"),
                            notes,
                        );
                    }
                }
            }
        }

        if !self.scopes[scope].kind.stops_hoisting() {
            // We create new symbols in the loop below, so the iteration order of the
            // loop must be deterministic to avoid generating different minified names
            let mut sorted_members: Vec<_> = self.scopes[scope].members.values().copied().collect();
            sorted_members.sort_by_key(scope_member_order);

            let parent = self.scopes[scope].parent.unwrap();
            'next_member: for mut member in sorted_members {
                let symbol = &self.symbols[member.r#ref.inner_index as usize];
                let name = symbol.original_name;

                // Handle non-hoisted collisions between catch bindings and the catch body.
                // This implements "B.3.4 VariableStatements in Catch Blocks" from Annex B
                // of the ECMAScript standard version 6+ (except for the hoisted case, which
                // is handled later on below):
                //
                // * It is a Syntax Error if any element of the BoundNames of CatchParameter
                //   also occurs in the LexicallyDeclaredNames of Block.
                //
                // * It is a Syntax Error if any element of the BoundNames of CatchParameter
                //   also occurs in the VarDeclaredNames of Block unless CatchParameter is
                //   CatchParameter : BindingIdentifier .
                //
                if self.scopes[parent].kind == js_ast::ScopeCatchBinding && symbol.kind != ast::SymbolHoisted {
                    if let Some(&existing_member) = self.scopes[parent].members.get(name) {
                        self.add_symbol_already_declared_error(name, member.loc, existing_member.loc);
                        continue;
                    }
                }

                if !symbol.kind.is_hoisted() {
                    continue;
                }

                // Implement "Block-Level Function Declarations Web Legacy Compatibility
                // Semantics" from Annex B of the ECMAScript standard version 6+
                let mut is_sloppy_mode_block_level_fn_stmt = false;
                let original_member_ref = member.r#ref;
                if symbol.kind == ast::SymbolHoistedFunction {
                    // Block-level function declarations behave like "let" in strict mode
                    if self.scopes[scope].strict_mode != js_ast::SloppyMode {
                        continue;
                    }

                    // In sloppy mode, block level functions behave like "let" except with
                    // an assignment to "var", sort of. This code:
                    //
                    //   if (x) {
                    //     f();
                    //     function f() {}
                    //   }
                    //   f();
                    //
                    // behaves like this code:
                    //
                    //   if (x) {
                    //     let f2 = function() {}
                    //     var f = f2;
                    //     f2();
                    //   }
                    //   f();
                    //
                    let hoisted_ref = self.new_symbol(ast::SymbolHoisted, name);
                    self.scopes[scope].generated.push(hoisted_ref);
                    self.hoisted_ref_for_sloppy_mode_block_fn.insert(member.r#ref, hoisted_ref);
                    member.r#ref = hoisted_ref;
                    is_sloppy_mode_block_level_fn_stmt = true;
                }

                // Check for collisions that would prevent to hoisting "var" symbols up to the enclosing function scope
                let mut s = parent;
                loop {
                    // Variable declarations hoisted past a "with" statement may actually end
                    // up overwriting a property on the target of the "with" statement instead
                    // of initializing the variable. We must not rename them or we risk
                    // causing a behavior change.
                    //
                    //   var obj = { foo: 1 }
                    //   with (obj) { var foo = 2 }
                    //   assert(foo === undefined)
                    //   assert(obj.foo === 2)
                    //
                    if self.scopes[s].kind == js_ast::ScopeWith {
                        self.symbols[member.r#ref.inner_index as usize].flags |= ast::MUST_NOT_BE_RENAMED;
                    }

                    if let Some(&existing_member) = self.scopes[s].members.get(name) {
                        let existing_symbol = &self.symbols[existing_member.r#ref.inner_index as usize];
                        let symbol = &self.symbols[member.r#ref.inner_index as usize];

                        // We can hoist the symbol from the child scope into the symbol in
                        // this scope if:
                        //
                        //   - The symbol is unbound (i.e. a global variable access)
                        //   - The symbol is also another hoisted variable
                        //   - The symbol is a function of any kind and we're in a function or module scope
                        //
                        // Is this unbound (i.e. a global access) or also hoisted?
                        if existing_symbol.kind == ast::SymbolUnbound
                            || existing_symbol.kind == ast::SymbolHoisted
                            || (existing_symbol.kind.is_function()
                                && matches!(self.scopes[s].kind, js_ast::ScopeEntry | js_ast::ScopeFunctionBody))
                        {
                            // Silently merge this symbol into the existing symbol
                            symbol.set_link(existing_member.r#ref);
                            self.scopes[s].members.insert(name, existing_member);
                            continue 'next_member;
                        }

                        // Otherwise if this isn't a catch identifier or "arguments", it's a collision
                        if existing_symbol.kind != ast::SymbolCatchIdentifier
                            && existing_symbol.kind != ast::SymbolArguments
                        {
                            // An identifier binding from a catch statement and a function
                            // declaration can both silently shadow another hoisted symbol
                            if symbol.kind != ast::SymbolCatchIdentifier && symbol.kind != ast::SymbolHoistedFunction {
                                if !is_sloppy_mode_block_level_fn_stmt {
                                    self.add_symbol_already_declared_error(name, member.loc, existing_member.loc);
                                } else if s == parent {
                                    // Never mind about this, turns out it's not needed after all
                                    self.hoisted_ref_for_sloppy_mode_block_fn.remove(&original_member_ref);
                                }
                            }
                            continue 'next_member;
                        }

                        // If this is a catch identifier, silently merge the existing symbol
                        // into this symbol but continue hoisting past this catch scope
                        existing_symbol.set_link(member.r#ref);
                        self.scopes[s].members.insert(name, member);
                    }

                    if self.scopes[s].kind.stops_hoisting() {
                        // Declare the member in the scope that stopped the hoisting
                        self.scopes[s].members.insert(name, member);
                        break;
                    }
                    s = self.scopes[s].parent.unwrap();
                }
            }
        }

        for i in 0..self.scopes[scope].children.len() {
            self.hoist_symbols(self.scopes[scope].children[i]);
        }
    }

    fn declare_binding(&mut self, kind: ast::SymbolKind, binding: &mut js_ast::Binding<'a>, opts: &ParseStmtOpts) {
        // Note: js_ast::for_each_identifier_binding takes an immutable borrow.
        // Walk in the same order here to write the declared references back.
        // Note: Use an explicit stack for deeply nested destructuring. The
        // common case of a single identifier doesn't allocate.
        let mut pending = Vec::new();
        let mut binding = binding;
        loop {
            match &mut binding.data {
                js_ast::B::BMissing(_) => {}
                js_ast::B::BIdentifier(b) => {
                    if !opts.is_type_script_declare || (opts.is_namespace_scope && opts.is_export) {
                        b.r#ref = self.declare_symbol(kind, binding.loc, self.load_name_from_ref(b.r#ref));
                    }
                }
                js_ast::B::BArray(b) => {
                    pending.extend(b.items.iter_mut().rev().map(|item| &mut item.binding));
                }
                js_ast::B::BObject(b) => {
                    pending.extend(b.properties.iter_mut().rev().map(|property| &mut property.value));
                }
            }
            let Some(next) = pending.pop() else { break };
            binding = next;
        }
    }
}

#[cfg(test)]
#[path = "scopes_tests.rs"]
mod scopes_tests;

impl<'a> Parser<'a> {
    fn record_usage(&mut self, r: Ref) {
        // The use count stored in the symbol is used for generating symbol names
        // during minification. These counts shouldn't include references inside dead
        // code regions since those will be culled.
        let i = r.inner_index as usize;
        if !self.is_control_flow_dead {
            let count = &mut self.symbols[i].use_count_estimate;
            *count = count.wrapping_add(1);
            if let Some(part) = &mut self.current_part {
                let usage = part.symbol_uses.entry(r).or_default();
                usage.count_estimate = usage.count_estimate.wrapping_add(1);
            }
        }

        // The correctness of TypeScript-to-JavaScript conversion relies on accurate
        // symbol use counts for the whole file, including dead code regions. This is
        // tracked separately in a parser-only data structure.
        if self.options.ts.parse {
            self.ts_use_counts[i] = self.ts_use_counts[i].wrapping_add(1);
        }
    }

    fn ignore_usage(&mut self, r: Ref) {
        // Roll back the use count increment in recordUsage()
        if !self.is_control_flow_dead {
            let count = &mut self.symbols[r.inner_index as usize].use_count_estimate;
            *count = count.wrapping_sub(1);
            // Only remove this usage if we're currently processing a part
            if let Some(part) = &mut self.current_part {
                let usage = part.symbol_uses.entry(r).or_default();
                usage.count_estimate = usage.count_estimate.wrapping_sub(1);
                if usage.count_estimate == 0 {
                    part.symbol_uses.remove(&r);
                }
            }
        }
        // Don't roll back the "tsUseCounts" increment. This must be counted even if
        // the value is ignored because that's what the TypeScript compiler does.
    }

    fn ignore_usage_of_identifier_in_dot_chain(&mut self, mut expr: &Expr<'_>) {
        loop {
            match &expr.data {
                E::EIdentifier(e) => self.ignore_usage(e.r#ref),
                E::EDot(e) => {
                    expr = &e.target;
                    continue;
                }
                E::EIndex(e) if matches!(e.index.data, E::EString(_)) => {
                    expr = &e.target;
                    continue;
                }
                _ => {}
            }
            return;
        }
    }

    fn import_from_runtime(&mut self, loc: Loc, name: &'a str) -> Expr<'a> {
        let it = if let Some(&it) = self.runtime_imports.get(name) {
            it
        } else {
            let it = ast::LocRef { loc, r#ref: self.new_symbol(ast::SymbolOther, name.as_bytes()) };
            self.scopes[self.module_scope].generated.push(it.r#ref);
            self.runtime_imports.insert(name, it);
            it
        };
        self.record_usage(it.r#ref);
        Expr {
            loc,
            data: E::EIdentifier(self.alloc.new_box(js_ast::EIdentifier { r#ref: it.r#ref, ..Default::default() })),
        }
    }

    fn call_runtime(&mut self, loc: Loc, name: &'a str, args: arena::Vec<'a, Expr<'a>>) -> Expr<'a> {
        let target = self.import_from_runtime(loc, name);
        Expr { loc, data: E::ECall(self.alloc.new_box(js_ast::ECall { target, args, ..Default::default() })) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // Go names
pub enum JSXImport {
    JSXImportJSX,
    JSXImportJSXS,
    JSXImportFragment,
    JSXImportCreateElement,
}
pub use JSXImport::*;

impl<'a> Parser<'a> {
    fn import_jsx_symbol(&mut self, loc: Loc, jsx: JSXImport) -> Expr<'a> {
        let name = match jsx {
            JSXImportJSX if self.options.jsx.development => "jsxDEV",
            JSXImportJSX => "jsx",
            JSXImportJSXS if self.options.jsx.development => "jsxDEV",
            JSXImportJSXS => "jsxs",
            JSXImportFragment => "Fragment",
            JSXImportCreateElement => "createElement",
        };
        let legacy = jsx == JSXImportCreateElement;
        let symbols = if legacy { &self.jsx_legacy_imports } else { &self.jsx_runtime_imports };
        let it = if let Some(&it) = symbols.get(name) {
            it
        } else {
            let it = ast::LocRef { loc, r#ref: self.new_symbol(ast::SymbolOther, name.as_bytes()) };
            self.scopes[self.module_scope].generated.push(it.r#ref);
            self.is_import_item.insert(it.r#ref, true);
            let symbols = if legacy { &mut self.jsx_legacy_imports } else { &mut self.jsx_runtime_imports };
            symbols.insert(name, it);
            it
        };
        self.record_usage(it.r#ref);
        self.handle_generated_jsx_import(loc, it.r#ref)
    }

    fn value_to_substitute_for_require(&mut self, loc: Loc) -> Expr<'a> {
        if self.source.index != runtime::SOURCE_INDEX
            && config::should_call_runtime_require(self.options.mode, self.options.output_format)
        {
            return self.import_from_runtime(loc, "__require");
        }
        self.record_usage(self.require_ref);
        Expr {
            loc,
            data: E::EIdentifier(
                self.alloc.new_box(js_ast::EIdentifier { r#ref: self.require_ref, ..Default::default() }),
            ),
        }
    }

    fn make_promise_ref(&mut self) -> Ref {
        if self.promise_ref == ast::INVALID_REF {
            self.promise_ref = self.new_symbol(ast::SymbolUnbound, b"Promise");
        }
        self.promise_ref
    }

    fn make_reg_exp_ref(&mut self) -> Ref {
        if self.reg_exp_ref == ast::INVALID_REF {
            self.reg_exp_ref = self.new_symbol(ast::SymbolUnbound, b"RegExp");
            self.scopes[self.module_scope].generated.push(self.reg_exp_ref);
        }
        self.reg_exp_ref
    }

    fn make_big_int_ref(&mut self) -> Ref {
        if self.big_int_ref == ast::INVALID_REF {
            self.big_int_ref = self.new_symbol(ast::SymbolUnbound, b"BigInt");
            self.scopes[self.module_scope].generated.push(self.big_int_ref);
        }
        self.big_int_ref
    }
}

impl<'a> Parser<'a> {
    // The name is temporarily stored in the ref until the scope traversal pass
    // happens, at which point a symbol will be generated and the ref will point
    // to the symbol instead.
    //
    // The scope traversal pass will reconstruct the name using one of two methods.
    // In the common case, the name is a slice of the file itself. In that case we
    // can just store the slice and not need to allocate any extra memory. In the
    // rare case, the name is an externally-allocated string. In that case we store
    // an index to the string and use that index during the scope traversal pass.
    fn store_name_in_ref(&mut self, name: &js_lexer::MaybeSubstring<'_>) -> Ref {
        // Is the data in "name" a subset of the data in "p.source.Contents"?
        if name.start.is_valid() {
            // The name is a slice of the file contents, so we can just reference it by
            // length and don't have to allocate anything. This is the common case.
            //
            // It's stored as a negative value so we'll crash if we try to use it. That
            // way we'll catch cases where we've forgotten to call loadNameFromRef().
            // The length is the negative part because we know it's non-zero.
            Ref { source_index: (name.string.len() as u32).wrapping_neg(), inner_index: name.start.get_index() }
        } else {
            // The name is some memory allocated elsewhere. This is either an inline
            // string constant in the parser or an identifier with escape sequences
            // in the source code, which is very unusual. Stash it away for later.
            // This uses allocations but it should hopefully be very uncommon.
            self.store_allocated_name_in_ref(self.alloc.slice(name.string.as_bytes()))
        }
    }

    fn store_allocated_name_in_ref(&mut self, name: &'a [u8]) -> Ref {
        let r = Ref { source_index: 0x80000000, inner_index: self.allocated_names.len() as u32 };
        self.allocated_names.push(name);
        r
    }

    // This is the inverse of storeNameInRef() above
    fn load_name_from_ref(&self, r: Ref) -> &'a [u8] {
        if r.source_index == 0x80000000 {
            self.allocated_names[r.inner_index as usize]
        } else {
            assert_ne!(r.source_index & 0x80000000, 0, "Internal error: invalid symbol reference");
            let start = r.inner_index as usize;
            &self.source.contents[start..start + r.source_index.wrapping_neg() as usize]
        }
    }
}

// Due to ES6 destructuring patterns, there are many cases where it's
// impossible to distinguish between an array or object literal and a
// destructuring assignment until we hit the "=" operator later on.
// This object defers errors about being in one state or the other
// until we discover which state we're in.
#[derive(Default)]
struct DeferredErrors {
    // These are errors for expressions
    invalid_expr_default_value: Range,
    invalid_expr_after_question: Range,
    array_spread_feature: Range,

    // These errors are for arrow functions
    invalid_parens: Vec<Range>,
}

impl DeferredErrors {
    fn merge_into(self, to: &mut Self) {
        if self.invalid_expr_default_value.len > 0 {
            to.invalid_expr_default_value = self.invalid_expr_default_value;
        }
        if self.invalid_expr_after_question.len > 0 {
            to.invalid_expr_after_question = self.invalid_expr_after_question;
        }
        if self.array_spread_feature.len > 0 {
            to.array_spread_feature = self.array_spread_feature;
        }
        if !self.invalid_parens.is_empty() {
            if !to.invalid_parens.is_empty() {
                to.invalid_parens.extend(self.invalid_parens);
            } else {
                to.invalid_parens = self.invalid_parens;
            }
        }
    }
}

impl Parser<'_> {
    fn log_expr_errors(&mut self, errors: &DeferredErrors) {
        if errors.invalid_expr_default_value.len > 0 {
            self.log.add_error(Some(&mut self.tracker), errors.invalid_expr_default_value, "Unexpected \"=\"");
        }

        if errors.invalid_expr_after_question.len > 0 {
            let r = errors.invalid_expr_after_question;
            let text = go_std::strconv::quote(self.source.text_for_range(r));
            self.log.add_error(Some(&mut self.tracker), r, format!("Unexpected {text}"));
        }

        if errors.array_spread_feature.len > 0 {
            self.mark_syntax_feature(compat::ARRAY_SPREAD, errors.array_spread_feature);
        }
    }

    fn log_deferred_arrow_arg_errors(&mut self, errors: &DeferredErrors) {
        for &paren in &errors.invalid_parens {
            self.log.add_error(Some(&mut self.tracker), paren, "Invalid binding pattern");
        }
    }

    fn log_nullish_coalescing_error_precedence_error(&mut self, op: &str) {
        let (op, prev_op) = if self.lexer.token == js_lexer::TQuestionQuestion { ("??", op) } else { (op, "??") };
        // p.log.AddError(&p.tracker, p.lexer.Range(), fmt.Sprintf("The %q operator requires parentheses"))
        self.log.add_error_with_notes(
            Some(&mut self.tracker), self.lexer.range(),
            format!("Cannot use {} with {} without parentheses", go_std::strconv::quote(op.as_bytes()), go_std::strconv::quote(prev_op.as_bytes())),
            vec![logger::MsgData {
                text: format!("Expressions of the form \"x {prev_op} y {op} z\" are not allowed in JavaScript. \
                    You must disambiguate between \"(x {prev_op} y) {op} z\" and \"x {prev_op} (y {op} z)\" by adding parentheses."),
                ..Default::default()
            }],
        );
    }
}

fn define_value_can_be_used_in_assign_target(data: &E<'_>) -> bool {
    if matches!(data, E::EIdentifier(_) | E::EDot(_)) {
        return true;
    }

    // Substituting a constant into an assignment target (e.g. "x = 1" becomes
    // "0 = 1") will cause a syntax error, so we avoid doing this. The caller
    // will log a warning instead.
    false
}

impl Parser<'_> {
    fn log_assign_to_define(&mut self, r: Range, name: &str, expr: Option<&Expr<'_>>) {
        use std::borrow::Cow;

        // If this is a compound expression, pretty-print it for the error message.
        // We don't use a literal slice of the source text in case it contains
        // problematic things (e.g. spans multiple lines, has embedded comments).
        let name = if let Some(mut expr) = expr {
            let mut parts: Vec<Cow<'_, [u8]>> = Vec::new();
            loop {
                match &expr.data {
                    E::EIdentifier(id) => {
                        parts.push(Cow::Borrowed(self.load_name_from_ref(id.r#ref)));
                        break;
                    }
                    E::EDot(dot) => {
                        parts.push(Cow::Borrowed(dot.name.as_bytes()));
                        parts.push(Cow::Borrowed(b"."));
                        expr = &dot.target;
                    }
                    E::EIndex(index) => {
                        if let E::EString(str) = &index.index.data {
                            parts.push(Cow::Borrowed(b"]"));
                            parts.push(Cow::Owned(helpers::quote_single(&helpers::utf16_to_string(str.value), false)));
                            parts.push(Cow::Borrowed(b"["));
                            expr = &index.target;
                        } else {
                            return;
                        }
                    }
                    _ => return,
                }
            }
            parts.reverse();
            go_std::strconv::quote(&parts.concat())
        } else {
            go_std::strconv::quote(name.as_bytes())
        };

        let kind = if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };

        self.log.add_id_with_notes(
            logger::MSG_ID_JS_ASSIGN_TO_DEFINE, kind, Some(&mut self.tracker), r,
            format!("Suspicious assignment to defined constant {name}"),
            vec![logger::MsgData {
                text: format!("The expression {name} has been configured to be replaced with a constant using the \"define\" feature. \
                    If this expression is supposed to be a compile-time constant, then it doesn't make sense to assign to it here. \
                    Or if this expression is supposed to change at run-time, this \"define\" substitution should be removed."),
                ..Default::default()
            }],
        );
    }
}

// The "await" and "yield" expressions are never allowed in argument lists but
// may or may not be allowed otherwise depending on the details of the enclosing
// function or module. This needs to be handled when parsing an arrow function
// argument list because we don't know if these expressions are not allowed until
// we reach the "=>" token (or discover the absence of one).
//
// Specifically, for await:
//
//     // This is ok
//     async function foo() { (x = await y) }
//
//     // This is an error
//     async function foo() { (x = await y) => {} }
//
// And for yield:
//
//     // This is ok
//     function* foo() { (x = yield y) }
//
//     // This is an error
//     function* foo() { (x = yield y) => {} }
#[derive(Default)]
struct DeferredArrowArgErrors {
    invalid_expr_await: Range,
    invalid_expr_yield: Range,
}

impl Parser<'_> {
    fn log_arrow_arg_errors(&mut self, errors: &DeferredArrowArgErrors) {
        if errors.invalid_expr_await.len > 0 {
            self.log.add_error(
                Some(&mut self.tracker),
                errors.invalid_expr_await,
                "Cannot use an \"await\" expression here:",
            );
        }

        if errors.invalid_expr_yield.len > 0 {
            self.log.add_error(
                Some(&mut self.tracker),
                errors.invalid_expr_yield,
                "Cannot use a \"yield\" expression here:",
            );
        }
    }

    fn key_name_for_error(&self, key: &Expr<'_>) -> String {
        match &key.data {
            E::EString(k) => go_std::strconv::quote(&helpers::utf16_to_string(k.value)),
            E::EPrivateIdentifier(k) => go_std::strconv::quote(self.load_name_from_ref(k.r#ref)),
            _ => "property".into(),
        }
    }

    fn check_for_legacy_octal_literal(&mut self, expr: &Expr<'_>) {
        if self.lexer.is_legacy_octal_literal {
            // Note: Numbers are inline, so use the source location to identify the literal.
            self.legacy_octal_literals.insert(expr.loc, self.lexer.range());
        }
    }

    fn notes_for_assert_type_json(&mut self, record: &ast::ImportRecord, alias: &str) -> Vec<logger::MsgData> {
        let entries = &record.assert_or_with.as_ref().unwrap().entries;
        let entry = ast::find_assert_or_with_entry(entries, "type").unwrap();
        vec![
            self.tracker.msg_data(
                js_lexer::range_of_import_assert_or_with(self.source, entry, js_lexer::KeyOrValue::KeyAndValueRange),
                "The JSON import assertion is here:",
            ),
            logger::MsgData {
                text: format!(
                    "You can either keep the import assertion and only use the \"default\" import, \
                    or you can remove the import assertion and use the {} import.",
                    go_std::strconv::quote(alias.as_bytes())
                ),
                ..Default::default()
            },
        ]
    }
}

#[cfg(test)]
#[path = "deferred_tests.rs"]
mod deferred_tests;

impl<'a> Parser<'a> {
    // This assumes the caller has already checked for TStringLiteral or TNoSubstitutionTemplateLiteral
    fn parse_string_literal(&mut self) -> LexResult<Expr<'a>> {
        let mut legacy_octal_loc = Loc::default();
        let loc = self.lexer.loc();

        // Enable using a "/* @__KEY__ */" comment to turn a string into a key
        let has_property_key_comment = self.lexer.has_comment_before.has(js_lexer::KEY_COMMENT_BEFORE);
        if has_property_key_comment && self.options.mangle_props.is_some() {
            let name = self.alloc.slice(&helpers::utf16_to_string(self.lexer.string_literal()?));
            if self.is_mangled_prop(name) {
                let value = Expr {
                    loc,
                    data: E::ENameOfSymbol(self.alloc.new_box(js_ast::ENameOfSymbol {
                        r#ref: self.store_allocated_name_in_ref(name),
                        has_property_key_comment: true,
                    })),
                };
                self.lexer.next()?;
                return Ok(value);
            }
        }

        let text = self.alloc.slice(self.lexer.string_literal()?);
        if self.lexer.legacy_octal_loc.start > loc.start {
            legacy_octal_loc = self.lexer.legacy_octal_loc;
        }
        let value = Expr {
            loc,
            data: E::EString(self.alloc.new_box(js_ast::EString {
                value: text,
                legacy_octal_loc,
                prefer_template: self.lexer.token == js_lexer::TNoSubstitutionTemplateLiteral,
                has_property_key_comment,
                ..Default::default()
            })),
        };
        self.lexer.next()?;
        Ok(value)
    }

    fn parse_big_int_or_string_if_unsupported(&self) -> Expr<'a> {
        let loc = self.lexer.loc();
        if self.options.unsupported_js_features.has(compat::BIGINT) {
            let value = big_int_to_decimal_utf16(self.alloc, &self.lexer.identifier.string);
            return Expr { loc, data: E::EString(self.alloc.new_box(js_ast::EString { value, ..Default::default() })) };
        }
        let value = match &self.lexer.identifier.string {
            std::borrow::Cow::Borrowed(text) => *text,
            std::borrow::Cow::Owned(text) => self.alloc.str(text),
        };
        Expr { loc, data: E::EBigInt(self.alloc.new_box(js_ast::EBigInt { value })) }
    }
}

// Note: This replaces fmt.Sscan into math/big.Int for a validated, unsigned
// BigInt token. The lexer has already removed separators and the "n" suffix.
fn big_int_to_decimal_utf16<'a>(alloc: Alloc<'a>, text: &str) -> &'a [u16] {
    let bits = match text.as_bytes() {
        [b'0', b'b' | b'B', ..] => 1,
        [b'0', b'o' | b'O', ..] => 3,
        [b'0', b'x' | b'X', ..] => 4,
        _ => return alloc.slice_from_iter(text.bytes().map(u16::from)),
    };

    // Accumulate groups of up to 29 bits in little-endian base 10^9.
    // Each carry is smaller than 2^29 so it fits in one more decimal limb.
    const BASE: u64 = 1_000_000_000;
    let chunks = text.as_bytes()[2..].chunks(BASE.ilog2() as usize / bits);
    let mut limbs = Vec::with_capacity(chunks.len());
    limbs.push(0u32);
    for chunk in chunks {
        let shift = chunk.len() * bits;
        let mut carry = u32::from_str_radix(std::str::from_utf8(chunk).unwrap(), 1 << bits).unwrap() as u64;
        for limb in &mut limbs {
            let x = ((*limb as u64) << shift) | carry;
            *limb = (x % BASE) as u32;
            carry = x / BASE;
        }
        if carry != 0 {
            limbs.push(carry as u32);
        }
    }
    let len = (limbs.len() - 1) * 9 + limbs.last().unwrap().checked_ilog10().unwrap_or(0) as usize + 1;
    alloc.slice_from_iter((0..len).rev().map(|i| {
        let digit = (limbs[i / 9] / 10u32.pow((i % 9) as u32)) % 10;
        u16::from(b'0') + digit as u16
    }))
}

#[cfg(test)]
#[path = "literals_tests.rs"]
mod literals_tests;

// These properties have special semantics in JavaScript. They must not be
// mangled or we could potentially fail to parse valid JavaScript syntax or
// generate invalid JavaScript syntax as output.
//
// This list is only intended to contain properties specific to the JavaScript
// language itself to avoid syntax errors in the generated output. It's not
// intended to contain properties for JavaScript APIs. Those must be provided
// by the user.
const PERMANENT_RESERVED_PROPS: [&[u8]; 3] = [b"__proto__", b"constructor", b"prototype"];

impl<'a> Parser<'a> {
    fn is_mangled_prop(&mut self, name: &'a [u8]) -> bool {
        let Some(mangle_props) = &self.options.mangle_props else {
            return false;
        };

        if mangle_props.match_bytes(name)
            && !PERMANENT_RESERVED_PROPS.contains(&name)
            && self.options.reserve_props.as_ref().is_none_or(|re| !re.match_bytes(name))
        {
            return true;
        }
        self.reserved_props.insert(name, true);
        false
    }

    fn symbol_for_mangled_prop(&mut self, name: &'a [u8]) -> Ref {
        let r = if let Some(&r) = self.mangled_props.get(name) {
            r
        } else {
            let r = self.new_symbol(ast::SymbolMangledProp, name);
            self.mangled_props.insert(name, r);
            r
        };
        if !self.is_control_flow_dead {
            let count = &mut self.symbols[r.inner_index as usize].use_count_estimate;
            *count = count.wrapping_add(1);
        }
        r
    }
}

// js_parser.go:7075
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LexicalDecl {
    #[default]
    Forbid,
    AllowAll,
    AllowFnInsideIf,
    AllowFnInsideLabel,
}
#[derive(Default)]
struct ParseStmtOpts<'a> {
    deferred_decorators: Option<arena::Vec<'a, js_ast::Decorator<'a>>>,
    lexical_decl: LexicalDecl,
    is_module_scope: bool,
    is_namespace_scope: bool,
    is_export: bool,
    is_export_default: bool,
    is_name_optional: bool, // For "export default" pseudo-statements
    is_type_script_declare: bool,
    is_for_loop_init: bool,
    is_for_await_loop_init: bool,
    allow_directive_prologue: bool,
    has_no_side_effects_comment: bool,
    is_using_stmt: bool,
    is_case_body: bool,
}
fn new_parser<'a>(
    alloc: Alloc<'a>,
    log: Log,
    source: &'a Source,
    lexer: Lexer<'a>,
    mut options: Options<'a>,
) -> Parser<'a> {
    options.defines.get_or_insert_with(|| config::process_defines(&[]));
    let mut p = Parser {
        alloc,
        scopes: ScopeTree::default(),
        // Add "/* @__KEY__ */" comments when mangling properties to support
        // running esbuild (or other tools like Terser) again on the output.
        // This checks both "--mangle-props" and "--reserve-props" so that
        // you can turn this on with just "--reserve-props=." if you want to.
        should_add_key_comment: options.mangle_props.is_some() || options.reserve_props.is_some(),
        suppress_warnings_about_weird_code: helpers::is_inside_node_modules(&source.key_path.text),
        drop_labels_map: options.drop_labels.iter().map(String::as_str).collect(),
        expr_comments: (!options.minify_whitespace).then(HashMap::new),
        options,
        log,
        source,
        tracker: logger::make_line_column_tracker(Some(source)),
        fn_or_arrow_data_parse: Default::default(),
        fn_only_data_visit: Default::default(),
        allocated_names: Default::default(),
        current_scope: NO_SCOPE,
        current_part: Default::default(),
        symbols: Default::default(),
        ast_helpers: |symbols, r| symbols[r.inner_index as usize].kind == ast::SymbolUnbound,
        ts_use_counts: Default::default(),
        injected_define_symbols: Default::default(),
        injected_symbol_sources: Default::default(),
        injected_dot_names: Default::default(),
        mangled_props: Default::default(),
        reserved_props: Default::default(),
        glob_pattern_imports: Default::default(),
        runtime_imports: Default::default(),
        duplicate_case_checker: Default::default(),
        unrepresentable_identifiers: Default::default(),
        legacy_octal_literals: Default::default(),
        scopes_in_order_for_enum: Default::default(),
        binary_expr_stack: Default::default(),
        hoisted_ref_for_sloppy_mode_block_fn: Default::default(),
        private_getters: Default::default(),
        private_setters: Default::default(),
        ref_to_ts_namespace_member_data: Default::default(),
        ts_namespace_target: Default::default(),
        ts_namespace_member_data: Default::default(),
        emitted_namespace_vars: Default::default(),
        is_exported_inside_namespace: Default::default(),
        local_type_names: Default::default(),
        ts_type_stack: Vec::new(),
        ts_enums: Default::default(),
        const_values: Default::default(),
        prop_derived_ctor_value: Default::default(),
        prop_method_decorator_scope: Default::default(),
        enclosing_namespace_arg_ref: Default::default(),
        import_records: Default::default(),
        export_star_import_records: Default::default(),
        import_items_for_namespace: Default::default(),
        is_import_item: Default::default(),
        named_imports: Default::default(),
        named_exports: Default::default(),
        top_level_symbol_to_parts: Default::default(),
        import_namespace_cc_map: Default::default(),
        scopes_in_order: Default::default(),
        name_to_keep: Default::default(),
        name_to_keep_is_for: Default::default(),
        stmt_expr_value: Default::default(),
        call_target: Default::default(),
        dot_or_index_target: Default::default(),
        template_tag: Default::default(),
        delete_target: Default::default(),
        loop_body: Default::default(),
        suspicious_logical_operator_inside_arrow: Default::default(),
        module_scope: NO_SCOPE,
        manifest_for_yarn_pnp: Default::default(),
        string_locals_for_yarn_pnp: Default::default(),
        await_target: Default::default(),
        then_catch_chain: Default::default(),
        relocated_top_level_vars: Default::default(),
        lower_all_of_these_private_names: Default::default(),
        temp_lets_to_declare: Default::default(),
        temp_refs_to_declare: Default::default(),
        top_level_temp_refs_to_declare: Default::default(),
        lexer,
        parse_experimental_decorator_nesting: Default::default(),
        temp_ref_count: Default::default(),
        top_level_temp_ref_count: Default::default(),
        jsx_source_loc: Default::default(),
        jsx_source_line: Default::default(),
        jsx_source_column: Default::default(),
        exports_ref: Default::default(),
        require_ref: Default::default(),
        module_ref: Default::default(),
        import_meta_ref: ast::INVALID_REF,
        promise_ref: ast::INVALID_REF,
        reg_exp_ref: ast::INVALID_REF,
        big_int_ref: ast::INVALID_REF,
        super_ctor_ref: ast::INVALID_REF,
        jsx_runtime_imports: Default::default(),
        jsx_legacy_imports: Default::default(),
        weak_map_ref: ast::INVALID_REF,
        weak_set_ref: ast::INVALID_REF,
        esm_import_statement_keyword: Default::default(),
        esm_import_meta: Default::default(),
        esm_export_keyword: Default::default(),
        enclosing_class_keyword: Default::default(),
        top_level_await_keyword: Default::default(),
        live_top_level_await_keyword: Default::default(),
        latest_arrow_arg_loc: Default::default(),
        forbid_suffix_after_as_loc: Default::default(),
        first_jsx_element_loc: Loc { start: -1 },
        fn_or_arrow_data_visit: Default::default(),
        single_stmt_depth: Default::default(),
        after_arrow_body_loc: Loc { start: -1 },
        is_file_considered_to_have_esm_exports: Default::default(),
        is_file_considered_esm: Default::default(),
        has_non_local_export_declare_inside_namespace: Default::default(),
        should_fold_type_script_constant_expressions: Default::default(),
        allow_in: true,
        has_top_level_return: Default::default(),
        latest_return_had_semicolon: Default::default(),
        message_about_this_is_undefined: Default::default(),
        is_control_flow_dead: Default::default(),
        will_wrap_module_in_try_catch_for_using: Default::default(),
    };
    p.push_scope_for_parse_pass(js_ast::ScopeEntry, Loc { start: LOC_MODULE_SCOPE });
    p
}
#[cfg(test)]
#[path = "parser_tests.rs"]
mod parser_tests;
#[cfg(test)]
use parser_tests::check_golden;

pub fn parse_define_expr<'a>(alloc: Alloc<'a>, text: &[u8]) -> (config::DefineExpr<'a>, Option<E<'a>>) {
    use config::{DefineConstant, DefineExpr};
    use js_lexer::{TImport, TNull, TThis};

    if text.is_empty() {
        return (DefineExpr::default(), None);
    }

    // Try a property chain
    let mut parts: Vec<_> = text.split(|&c| c == b'.').collect();
    for (i, part) in parts.iter().enumerate() {
        if !js_ast::is_identifier(part) {
            parts.clear();
            break;
        }

        // Don't allow most keywords as the identifier
        if i == 0
            && js_lexer::keywords(part).is_some_and(|token| {
                token != TNull && token != TThis && (token != TImport || parts.len() < 2 || parts[1] != b"meta")
            })
        {
            parts.clear();
            break;
        }
    }
    if !parts.is_empty() {
        // Note: DefineExpr owns its names. All parts are valid UTF-8 identifiers.
        let parts = parts.into_iter().map(|part| String::from_utf8_lossy(part).into_owned()).collect();
        return (DefineExpr { parts, ..Default::default() }, None);
    }

    // Try parsing a value
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let (expr, ok) = crate::parse_json(
        alloc,
        log,
        &Source { contents: text.into(), ..Default::default() },
        crate::JSONOptions { is_for_define: true, ..Default::default() },
    );
    if !ok {
        return (DefineExpr::default(), None);
    }

    // Only primitive literals are inlined directly
    let constant = match expr.data {
        E::ENull(e) => DefineConstant::ENull(e),
        E::EBoolean(e) => DefineConstant::EBoolean(e),
        E::EString(e) => DefineConstant::EString(e.into_inner()),
        E::ENumber(e) => DefineConstant::ENumber(e),
        E::EBigInt(e) => DefineConstant::EBigInt(e.into_inner()),

        // If it's not a primitive, return the whole compound JSON value to be injected out-of-line
        data => return (DefineExpr::default(), Some(data)),
    };
    (DefineExpr { constant: Some(constant), ..Default::default() }, None)
}

#[cfg(test)]
#[path = "define_tests.rs"]
mod define_tests;

#[derive(Clone, Copy, PartialEq, Eq)]
enum WhyESM {
    Unknown,
    ExportKeyword,
    ImportMeta,
    TopLevelAwait,
    FileMJS,
    FileMTS,
    TypeModulePackageJSON,
    ImportStatement,
}

impl Parser<'_> {
    // Say why the current file is being considered an ES module
    fn why_es_module(&mut self) -> (WhyESM, Vec<logger::MsgData>) {
        let because = "This file is considered to be an ECMAScript module because";
        if self.esm_export_keyword.len > 0 {
            return (
                WhyESM::ExportKeyword,
                vec![self
                    .tracker
                    .msg_data(self.esm_export_keyword, format!("{because} of the \"export\" keyword here:"))],
            );
        }
        if self.esm_import_meta.len > 0 {
            return (
                WhyESM::ImportMeta,
                vec![self
                    .tracker
                    .msg_data(self.esm_import_meta, format!("{because} of the use of \"import.meta\" here:"))],
            );
        }
        if self.top_level_await_keyword.len > 0 {
            return (
                WhyESM::TopLevelAwait,
                vec![self.tracker.msg_data(
                    self.top_level_await_keyword,
                    format!("{because} of the top-level \"await\" keyword here:"),
                )],
            );
        }
        match self.options.module_type_data.r#type {
            js_ast::ModuleESM_MJS => (
                WhyESM::FileMJS,
                vec![logger::MsgData {
                    text: format!("{because} the file name ends in \".mjs\"."),
                    ..Default::default()
                }],
            ),
            js_ast::ModuleESM_MTS => (
                WhyESM::FileMTS,
                vec![logger::MsgData {
                    text: format!("{because} the file name ends in \".mts\"."),
                    ..Default::default()
                }],
            ),
            js_ast::ModuleESM_PackageJSON => {
                let mut tracker = logger::make_line_column_tracker(self.options.module_type_data.source.as_deref());
                (
                    WhyESM::TypeModulePackageJSON,
                    vec![tracker.msg_data(
                        self.options.module_type_data.range,
                        format!(
                            "{because} the enclosing \"package.json\" file sets the type of this file to \"module\":"
                        ),
                    )],
                )
            }
            // This case must come last because some code cares about the "import"
            // statement keyword and some doesn't, and we don't want to give code
            // that doesn't care about the "import" statement the wrong error message.
            _ if self.esm_import_statement_keyword.len > 0 => (
                WhyESM::ImportStatement,
                vec![self
                    .tracker
                    .msg_data(self.esm_import_statement_keyword, format!("{because} of the \"import\" keyword here:"))],
            ),
            _ => (WhyESM::Unknown, vec![]),
        }
    }
}
#[cfg(test)]
#[path = "usage_tests.rs"]
mod usage_tests;
