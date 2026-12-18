//! Per-file JS output from "internal/linker/linker.go".
#![allow(dead_code)]
use crate::types::{LinkerContext, PartRange};
use arena::Alloc;
use ast::Ref;
use go_std::FxHashMap as HashMap;
use js_ast::*;
use js_printer::PrintStmt;
use logger::Loc;

// Note: Share just the read-only inputs with workers. Each print gets its own
// scratch arena, so no worker can mutate the linker arena or any cached AST.
pub(crate) struct PrintContext<'a, 'g, 'o> {
    pub(crate) graph: &'a graph::LinkerGraph<'g>,
    pub(crate) options: &'g config::Options<'o>,
    pub(crate) log: &'a logger::Log,
    pub(crate) mangled_props: &'a HashMap<Ref, &'g [u8]>,
    pub(crate) timer: &'a helpers::Timer,
    pub(crate) fs: &'a std::sync::Arc<dyn fs::FS>,
    pub(crate) data_for_source_maps:
        &'g (dyn std::ops::Fn() -> std::sync::Arc<[bundler::DataForSourceMap]> + Send + Sync),
    pub(crate) chunk_keys: Vec<Vec<u8>>,
    pub(crate) unique_key_prefix: &'a str,
    pub(crate) unique_key_prefix_bytes: &'a [u8],
    unbound_module_ref: Ref,
    cjs_runtime_ref: Ref,
    esm_runtime_ref: Ref,
}

impl<'a, 'g, 'o> From<&'a LinkerContext<'g, 'o>> for PrintContext<'a, 'g, 'o> {
    fn from(c: &'a LinkerContext<'g, 'o>) -> Self {
        Self {
            graph: &c.graph,
            timer: c.timer,
            fs: &c.fs,
            data_for_source_maps: c.data_for_source_maps,
            chunk_keys: c.chunks.iter().map(|chunk| chunk.unique_key.clone()).collect(),
            unique_key_prefix: &c.unique_key_prefix,
            unique_key_prefix_bytes: &c.unique_key_prefix_bytes,
            options: c.options,
            log: &c.log,
            mangled_props: &c.mangled_props,
            unbound_module_ref: c.unbound_module_ref,
            cjs_runtime_ref: c.cjs_runtime_ref,
            esm_runtime_ref: c.esm_runtime_ref,
        }
    }
}

// Note: Go can shallow-copy the tree and overwrite Parts. Only provide
// the fields that the printer reads and leave the rest of the cached AST alone.
pub(crate) fn print_tree<'a>(stmts: arena::Vec<'a, Stmt<'a>>, import_records: Vec<ast::ImportRecord>) -> AST<'a> {
    AST {
        module_type_data: Default::default(),
        parts: vec![Part { stmts, ..Default::default() }],
        symbols: Default::default(),
        expr_comments: Default::default(),
        scopes: Default::default(),
        module_scope: ScopeId(0),
        char_freq: Default::default(),
        manifest_for_yarn_pnp: Default::default(),
        hashbang: Default::default(),
        directives: Default::default(),
        url_for_css: Default::default(),
        top_level_symbol_to_parts_from_parser: Default::default(),
        ts_enums: Default::default(),
        const_values: Default::default(),
        mangled_props: Default::default(),
        reserved_props: Default::default(),
        import_records,
        named_imports: Default::default(),
        named_exports: Default::default(),
        export_star_import_records: Default::default(),
        source_map_comment: Default::default(),
        export_keyword: Default::default(),
        top_level_await_keyword: Default::default(),
        live_top_level_await_keyword: Default::default(),
        exports_ref: Default::default(),
        module_ref: Default::default(),
        wrapper_ref: Default::default(),
        approximate_line_count: Default::default(),
        nested_scope_slot_counts: Default::default(),
        has_lazy_export: Default::default(),
        uses_exports_ref: Default::default(),
        uses_module_ref: Default::default(),
        exports_kind: Default::default(),
    }
}

fn identifier(alloc: Alloc<'_>, loc: Loc, r#ref: Ref) -> Expr<'_> {
    Expr { loc, data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref, ..Default::default() })) }
}
fn binding<'a>(loc: Loc, r#ref: Ref) -> Binding<'a> {
    Binding { loc, data: B::BIdentifier(BIdentifier { r#ref }) }
}
fn local<'a>(alloc: Alloc<'a>, loc: Loc, binding: Binding<'a>, value: Expr<'a>) -> Stmt<'a> {
    Stmt {
        loc,
        data: S::SLocal(alloc.new_box(SLocal {
            decls: alloc.vec_from_iter([Decl { binding, value_or_nil: Some(value) }]),
            ..Default::default()
        })),
    }
}
fn expr_stmt<'a>(alloc: Alloc<'a>, loc: Loc, value: Expr<'a>) -> Stmt<'a> {
    Stmt { loc, data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })) }
}
fn call<'a>(alloc: Alloc<'a>, loc: Loc, target: Ref, args: arena::Vec<'a, Expr<'a>>) -> Expr<'a> {
    Expr {
        loc,
        data: E::ECall(alloc.new_box(ECall { target: identifier(alloc, loc, target), args, ..Default::default() })),
    }
}
fn require_string(alloc: Alloc<'_>, loc: Loc, import_record_index: u32) -> Expr<'_> {
    Expr { loc, data: E::ERequireString(alloc.new_box(ERequireString { import_record_index, ..Default::default() })) }
}
fn module_exports(alloc: Alloc<'_>, module_ref: Ref) -> Expr<'_> {
    Expr {
        data: E::EDot(alloc.new_box(EDot {
            target: identifier(alloc, Loc::default(), module_ref),
            name: "exports",
            ..Default::default()
        })),
        ..Default::default()
    }
}

impl<'g> PrintContext<'_, 'g, '_> {
    fn repr(&self, index: u32) -> &graph::LinkerJSRepr<'g> {
        let graph::LinkerRepr::JS(repr) = &self.graph.files[index as usize].repr else { unreachable!() };
        repr
    }
    // Note: This is linker.go's maybeForbidArbitraryModuleNamespaceIdentifier,
    // using a local tracker since the file's lazy tracker is not shared between workers.
    fn maybe_forbid_arbitrary_module_namespace_identifier(&self, kind: &str, source_index: u32, loc: Loc, alias: &str) {
        if !is_identifier(alias) {
            let source = &self.graph.files[source_index as usize].input_file.source;
            let where_ = config::pretty_print_target_environment(
                &self.options.original_target_env,
                self.options.unsupported_js_feature_overrides_mask,
            );
            self.log.add_error(
                Some(&mut logger::make_line_column_tracker(Some(source))),
                source.range_of_string(loc),
                format!(
                    "Using the string {} as an {kind} name is not supported in {where_}",
                    go_std::strconv::quote_str(alias)
                ),
            );
        }
    }

    fn should_remove_import_export_stmt<'a>(
        &self,
        alloc: Alloc<'a>,
        source_index: u32,
        stmt_list: &mut StmtList<'a, 'g>,
        loc: Loc,
        namespace_ref: Ref,
        import_record_index: u32,
    ) -> bool {
        let repr = self.repr(source_index);
        let record = &repr.import_records[import_record_index as usize];
        let require = || {
            PrintStmt::Owned(local(
                alloc,
                loc,
                binding(loc, namespace_ref),
                require_string(alloc, record.range.loc, import_record_index),
            ))
        };

        // Is this an external import?
        if !record.source_index.is_valid() {
            // Keep the "import" statement if "import" statements are supported
            if self.options.output_format.keep_esm_import_export_syntax() {
                return false;
            }
            // Otherwise, replace this statement with a call to "require()"
            stmt_list.inside_wrapper_prefix.push(require());
            return true;
        }

        // We don't need a call to "require()" if this is a self-import inside a
        // CommonJS-style module, since we can just reference the exports directly.
        if repr.exports_kind == ExportsCommonJS
            && ast::follow_symbols(&self.graph.symbols, namespace_ref) == repr.ast.exports_ref
        {
            return true;
        }

        let other_file = &self.graph.files[record.source_index.get_index() as usize];
        let other_repr = self.repr(record.source_index.get_index());
        match other_repr.meta.wrap {
            // Remove the statement entirely if this module is not wrapped
            graph::WrapNone => {}
            graph::WrapCJS => {
                // Replace the statement with a call to "require()"
                stmt_list.inside_wrapper_prefix.push(require());
            }
            graph::WrapESM => {
                // Ignore this file if it's not included in the bundle. This can happen for
                // wrapped ESM files but not for wrapped CommonJS files because we allow
                // tree shaking inside wrapped ESM files.
                if other_file.is_live {
                    // Replace the statement with a call to "init()"
                    let mut value = call(alloc, loc, other_repr.ast.wrapper_ref, alloc.new_vec());
                    if other_repr.meta.is_async_or_has_async_dependency {
                        // This currently evaluates sibling dependencies in serial instead of in
                        // parallel, which is incorrect. This should be changed to store a promise
                        // and await all stored promises after all imports but before any code.
                        value = Expr { loc, data: E::EAwait(alloc.new_box(EAwait { value })) };
                    }
                    stmt_list.inside_wrapper_prefix.push(PrintStmt::Owned(expr_stmt(alloc, loc, value)));
                }
            }
        }
        true
    }

    fn convert_stmts_for_chunk<'a>(
        &self,
        alloc: Alloc<'a>,
        source_index: u32,
        stmt_list: &mut StmtList<'a, 'g>,
        part_stmts: &'g [Stmt<'g>],
    ) where
        'g: 'a,
    {
        let file = &self.graph.files[source_index as usize];
        let should_strip_exports = self.options.mode != config::ModePassThrough || !file.is_entry_point();
        let repr = self.repr(source_index);
        let should_extract_esm_stmts_for_wrap = repr.meta.wrap != graph::WrapNone;
        let forbid = self.options.unsupported_js_features.has(compat::ARBITRARY_MODULE_NAMESPACE_NAMES);

        // If this file is a CommonJS entry point, double-write re-exports to the
        // external CommonJS "module.exports" object in addition to our internal ESM
        // export namespace object. The difference between these two objects is that
        // our internal one must not have the "__esModule" marker while the external
        // one must have the "__esModule" marker. This is done because an ES module
        // importing itself should not see the "__esModule" marker but a CommonJS module
        // importing us should see the "__esModule" marker.
        // Note: Construct a fresh node for each use. Go shares this expression.
        let module_exports_for_re_export_or_nil = || {
            (self.options.output_format == config::FormatCommonJS && file.is_entry_point())
                .then(|| module_exports(alloc, self.unbound_module_ref))
        };
        let re_export = |loc, target| {
            let runtime = self.repr(runtime::SOURCE_INDEX).ast;
            let export_star_ref = runtime.scopes[runtime.module_scope].members[b"__reExport".as_slice()].r#ref;
            let mut args = alloc.vec_from_iter([identifier(alloc, loc, repr.ast.exports_ref), target]);
            if let Some(expr) = module_exports_for_re_export_or_nil() {
                args.push(alloc, expr);
            }
            PrintStmt::Owned(expr_stmt(alloc, loc, call(alloc, loc, export_star_ref, args)))
        };

        for stmt in part_stmts {
            let loc = stmt.loc;
            let out = match &stmt.data {
                S::SImport(s) => {
                    // "import * as ns from 'path'"
                    // "import {foo} from 'path'"
                    if self.should_remove_import_export_stmt(
                        alloc,
                        source_index,
                        stmt_list,
                        loc,
                        s.namespace_ref,
                        s.import_record_index,
                    ) {
                        continue;
                    }
                    if forbid {
                        if let Some(items) = &s.items {
                            for item in items.iter() {
                                self.maybe_forbid_arbitrary_module_namespace_identifier(
                                    "import",
                                    source_index,
                                    item.alias_loc,
                                    item.alias,
                                );
                            }
                        }
                    }
                    // Make sure these don't end up in the wrapper closure
                    if should_extract_esm_stmts_for_wrap {
                        stmt_list.outside_wrapper_prefix.push(PrintStmt::Borrowed(stmt));
                        continue;
                    }
                    PrintStmt::Borrowed(stmt)
                }
                S::SExportStar(s) => {
                    let namespace_ref = s.namespace_ref;
                    let import_record_index = s.import_record_index;
                    let star_import = |star_name_loc| {
                        PrintStmt::Owned(Stmt {
                            loc,
                            data: S::SImport(alloc.new_box(SImport {
                                namespace_ref,
                                import_record_index,
                                star_name_loc: Some(star_name_loc),
                                ..Default::default()
                            })),
                        })
                    };
                    // "export * as ns from 'path'"
                    if let Some(alias) = &s.alias {
                        if self.should_remove_import_export_stmt(
                            alloc,
                            source_index,
                            stmt_list,
                            loc,
                            namespace_ref,
                            import_record_index,
                        ) {
                            continue;
                        }
                        if forbid {
                            self.maybe_forbid_arbitrary_module_namespace_identifier(
                                "export",
                                source_index,
                                alias.loc,
                                alias.original_name,
                            );
                        }
                        let out = if should_strip_exports {
                            // Turn this statement into "import * as ns from 'path'"
                            star_import(alias.loc)
                        } else {
                            PrintStmt::Borrowed(stmt)
                        };
                        // Make sure these don't end up in the wrapper closure
                        if should_extract_esm_stmts_for_wrap {
                            stmt_list.outside_wrapper_prefix.push(out);
                            continue;
                        }
                        out
                    } else if should_strip_exports {
                        // "export * from 'path'"
                        let record = &repr.import_records[import_record_index as usize];
                        // Is this export star evaluated at run time?
                        if !record.source_index.is_valid() && self.options.output_format.keep_esm_import_export_syntax()
                        {
                            if record.flags.has(ast::CALLS_RUN_TIME_RE_EXPORT_FN) {
                                // Turn this statement into "import * as ns from 'path'"
                                let out = star_import(loc);
                                // Prefix this module with "__reExport(exports, ns, module.exports)"
                                stmt_list
                                    .inside_wrapper_prefix
                                    .push(re_export(loc, identifier(alloc, loc, namespace_ref)));
                                // Make sure these don't end up in the wrapper closure
                                if should_extract_esm_stmts_for_wrap {
                                    stmt_list.outside_wrapper_prefix.push(out);
                                    continue;
                                }
                                out
                            } else {
                                PrintStmt::Borrowed(stmt)
                            }
                        } else {
                            let other =
                                record.source_index.is_valid().then(|| self.repr(record.source_index.get_index()));
                            if let Some(other) = other.filter(|other| other.meta.wrap == graph::WrapESM) {
                                stmt_list.inside_wrapper_prefix.push(PrintStmt::Owned(expr_stmt(
                                    alloc,
                                    loc,
                                    call(alloc, loc, other.ast.wrapper_ref, alloc.new_vec()),
                                )));
                            }
                            if record.flags.has(ast::CALLS_RUN_TIME_RE_EXPORT_FN) {
                                let target = if let Some(other) =
                                    other.filter(|other| other.exports_kind == ExportsESMWithDynamicFallback)
                                {
                                    // Prefix this module with "__reExport(exports, otherExports, module.exports)"
                                    identifier(alloc, record.range.loc, other.ast.exports_ref)
                                } else {
                                    // Prefix this module with "__reExport(exports, require(path), module.exports)"
                                    require_string(alloc, record.range.loc, import_record_index)
                                };
                                stmt_list.inside_wrapper_prefix.push(re_export(loc, target));
                            }
                            // Remove the export star statement
                            continue;
                        }
                    } else {
                        PrintStmt::Borrowed(stmt)
                    }
                }
                S::SExportFrom(s) => {
                    // "export {foo} from 'path'"
                    if self.should_remove_import_export_stmt(
                        alloc,
                        source_index,
                        stmt_list,
                        loc,
                        s.namespace_ref,
                        s.import_record_index,
                    ) {
                        continue;
                    }
                    if forbid {
                        for item in s.items.iter() {
                            self.maybe_forbid_arbitrary_module_namespace_identifier(
                                "import",
                                source_index,
                                item.name.loc,
                                item.original_name,
                            );
                        }
                    }
                    let out = if should_strip_exports {
                        // Turn this statement into "import {foo} from 'path'"
                        let items = alloc.vec_from_iter(
                            s.items.iter().map(|item| ClauseItem { alias: item.original_name, ..*item }),
                        );
                        PrintStmt::Owned(Stmt {
                            loc,
                            data: S::SImport(alloc.new_box(SImport {
                                namespace_ref: s.namespace_ref,
                                items: Some(items),
                                import_record_index: s.import_record_index,
                                is_single_line: s.is_single_line,
                                ..Default::default()
                            })),
                        })
                    } else {
                        if forbid {
                            for item in s.items.iter() {
                                if item.alias_loc != item.name.loc {
                                    self.maybe_forbid_arbitrary_module_namespace_identifier(
                                        "export",
                                        source_index,
                                        item.alias_loc,
                                        item.alias,
                                    );
                                }
                            }
                        }
                        PrintStmt::Borrowed(stmt)
                    };
                    // Make sure these don't end up in the wrapper closure
                    if should_extract_esm_stmts_for_wrap {
                        stmt_list.outside_wrapper_prefix.push(out);
                        continue;
                    }
                    out
                }
                S::SExportClause(s) => {
                    if should_strip_exports {
                        // Remove export statements entirely
                        continue;
                    }
                    if forbid {
                        for item in s.items.iter() {
                            self.maybe_forbid_arbitrary_module_namespace_identifier(
                                "export",
                                source_index,
                                item.alias_loc,
                                item.alias,
                            );
                        }
                    }
                    // Make sure these don't end up in the wrapper closure
                    if should_extract_esm_stmts_for_wrap {
                        stmt_list.outside_wrapper_prefix.push(PrintStmt::Borrowed(stmt));
                        continue;
                    }
                    PrintStmt::Borrowed(stmt)
                }
                // Strip the "export" keyword while bundling without cloning the subtree
                S::SFunction(s) if should_strip_exports && s.is_export => PrintStmt::BorrowedStripExport(stmt),
                S::SClass(s) if should_strip_exports && s.is_export => PrintStmt::BorrowedStripExport(stmt),
                S::SLocal(s) if should_strip_exports && s.is_export => PrintStmt::BorrowedStripExport(stmt),
                // If we're bundling, convert "export default" into a normal declaration
                S::SExportDefault(s) if should_strip_exports => {
                    let name = s.default_name;
                    let inner = s.value.clone_into_arena(alloc);
                    let replaced = match inner.data {
                        // "export default foo;" => "var default = foo;"
                        S::SExpr(s2) => local(alloc, loc, binding(name.loc, name.r#ref), s2.into_inner().value),
                        // "export default function() {}" => "function default() {}"
                        // "export default function foo() {}" => "function foo() {}"
                        // Be careful to not modify the original statement
                        S::SFunction(mut s2) => {
                            s2.r#fn.name = Some(name);
                            s2.is_export = false;
                            Stmt { loc: inner.loc, data: S::SFunction(s2) }
                        }
                        // "export default class {}" => "class default {}"
                        // "export default class Foo {}" => "class Foo {}"
                        // Be careful to not modify the original statement
                        S::SClass(mut s2) => {
                            s2.class.name = Some(name);
                            s2.is_export = false;
                            Stmt { loc: inner.loc, data: S::SClass(s2) }
                        }
                        _ => unreachable!(),
                    };
                    PrintStmt::Owned(replaced)
                }
                _ => PrintStmt::Borrowed(stmt),
            };
            stmt_list.inside_wrapper_suffix.push(out);
        }
    }
}

fn local_stmt_meta(stmt: &PrintStmt<'_, '_>) -> Option<(LocalKind, bool)> {
    match stmt {
        PrintStmt::Borrowed(s) => match &s.data {
            S::SLocal(l) => Some((l.kind, l.is_export)),
            _ => None,
        },
        PrintStmt::BorrowedStripExport(s) => match &s.data {
            S::SLocal(l) => Some((l.kind, false)),
            _ => None,
        },
        PrintStmt::Owned(s) => match &s.data {
            S::SLocal(l) => Some((l.kind, l.is_export)),
            _ => None,
        },
        PrintStmt::Wrapper { .. } => None,
    }
}

fn ensure_owned<'s, 'a, 'g: 'a>(alloc: Alloc<'a>, stmt: &'s mut PrintStmt<'a, 'g>) -> &'s mut Stmt<'a> {
    match stmt {
        PrintStmt::Owned(_) => {}
        PrintStmt::Borrowed(s) => {
            *stmt = PrintStmt::Owned(s.clone_into_arena(alloc));
        }
        PrintStmt::BorrowedStripExport(s) => {
            let mut cloned = s.clone_into_arena(alloc);
            match &mut cloned.data {
                S::SFunction(f) => f.is_export = false,
                S::SClass(c) => c.is_export = false,
                S::SLocal(l) => l.is_export = false,
                _ => {}
            }
            *stmt = PrintStmt::Owned(cloned);
        }
        PrintStmt::Wrapper { .. } => unreachable!(),
    }
    let PrintStmt::Owned(owned) = stmt else { unreachable!() };
    owned
}

// "var a = 1; var b = 2;" => "var a = 1, b = 2;"
fn merge_adjacent_local_stmts<'a, 'g: 'a>(
    alloc: Alloc<'a>,
    mut stmts: Vec<PrintStmt<'a, 'g>>,
) -> Vec<PrintStmt<'a, 'g>> {
    if stmts.is_empty() {
        return stmts;
    }
    let mut end = 1;
    for i in 1..stmts.len() {
        let (before, after) = stmts.split_at_mut(i);
        // Try to merge with the previous variable statement
        if let (Some((k1, e1)), Some((k2, e2))) = (local_stmt_meta(&before[end - 1]), local_stmt_meta(&after[0])) {
            // It must be the same kind of variable statement (i.e. let/var/const)
            if k1 == k2 && e1 == e2 {
                // Avoid O(n^2) behavior for repeated variable declarations
                // Be careful to not modify the original statement
                // Note: Only materialize borrowed SLocal statements when a merge actually happens.
                let S::SLocal(before_local) = &mut ensure_owned(alloc, &mut before[end - 1]).data else {
                    unreachable!()
                };
                match &mut after[0] {
                    PrintStmt::Owned(s) => {
                        let S::SLocal(after_local) = &mut s.data else { unreachable!() };
                        before_local.decls.append(alloc, &mut after_local.decls);
                    }
                    PrintStmt::Borrowed(s) | PrintStmt::BorrowedStripExport(s) => {
                        let S::SLocal(after_local) = &s.data else { unreachable!() };
                        for decl in &after_local.decls {
                            before_local.decls.push(alloc, decl.clone_into_arena(alloc));
                        }
                    }
                    PrintStmt::Wrapper { .. } => unreachable!(),
                }
                continue;
            }
        }
        // Otherwise, append a normal statement
        stmts.swap(end, i);
        end += 1;
    }
    stmts.truncate(end);
    stmts
}

#[derive(Default)]
struct StmtList<'a, 'g> {
    // These statements come first, and can be inside the wrapper
    inside_wrapper_prefix: Vec<PrintStmt<'a, 'g>>,
    // These statements come last, and can be inside the wrapper
    inside_wrapper_suffix: Vec<PrintStmt<'a, 'g>>,
    outside_wrapper_prefix: Vec<PrintStmt<'a, 'g>>,
}

#[derive(Default)]
pub(crate) struct CompileResultJS {
    pub(crate) print_result: js_printer::PrintResult,
    pub(crate) source_index: u32,
    // This is the line and column offset since the previous JavaScript string
    // or the start of the file if this is the first JavaScript string.
    pub(crate) generated_offset: sourcemap::LineColumnOffset,
}

impl PrintContext<'_, '_, '_> {
    pub(crate) fn require_or_import_meta_for_source(&self, source_index: u32) -> js_printer::RequireOrImportMeta {
        let repr = self.repr(source_index);
        js_printer::RequireOrImportMeta {
            wrapper_ref: repr.ast.wrapper_ref,
            is_wrapper_async: repr.meta.is_async_or_has_async_dependency,
            exports_ref: if repr.meta.wrap == graph::WrapESM { repr.ast.exports_ref } else { ast::INVALID_REF },
        }
    }
}

// Note: js_printer::Options.mangled_props takes UTF-8 strings, but a
// user-supplied mangle cache can contain arbitrary bytes. The printer already
// resolves property symbols before consulting the renamer for missing entries.
// Supply the byte map through that fallback, without copying it for each file.
struct PropertyRenamer<'a> {
    props: &'a HashMap<Ref, &'a [u8]>,
    fallback: &'a dyn renamer::Renamer,
}
impl renamer::Renamer for PropertyRenamer<'_> {
    fn name_for_symbol(&self, r: Ref) -> &[u8] {
        self.props.get(&r).copied().unwrap_or_else(|| self.fallback.name_for_symbol(r))
    }
}

impl<'g> PrintContext<'_, 'g, '_> {
    fn print_stmts(
        &self,
        repr: &graph::LinkerJSRepr<'g>,
        stmts: &[PrintStmt<'_, 'g>],
        r: &dyn renamer::Renamer,
        options: js_printer::Options<'_>,
    ) -> js_printer::PrintResult {
        let property_renamer = PropertyRenamer { props: self.mangled_props, fallback: r };
        let renamer = if self.mangled_props.is_empty() { r } else { &property_renamer };
        js_printer::print_stmts(
            stmts,
            &repr.import_records,
            repr.ast.module_type_data.r#type,
            &repr.ast.expr_comments,
            repr.ast.has_lazy_export,
            &self.graph.symbols,
            renamer,
            options,
        )
    }

    fn print_options<'a>(
        &self,
        to_common_js_ref: Ref,
        to_esm_ref: Ref,
        meta: &'a dyn std::ops::Fn(u32) -> js_printer::RequireOrImportMeta,
    ) -> js_printer::Options<'a> {
        let options = self.options;
        // Indent the file if everything is wrapped in an IIFE
        js_printer::Options {
            indent: isize::from(options.output_format == config::FormatIIFE),
            output_format: options.output_format,
            minify_identifiers: options.minify_identifiers,
            minify_whitespace: options.minify_whitespace,
            minify_syntax: options.minify_syntax,
            line_limit: options.line_limit,
            ascii_only: options.ascii_only,
            to_common_js_ref,
            to_esm_ref,
            legal_comments: options.legal_comments,
            unsupported_features: options.unsupported_js_features,
            require_or_import_meta_for_source: Some(meta),
            ..Default::default()
        }
    }

    pub(crate) fn generate_code_for_file_in_chunk_js(
        &self,
        r: &dyn renamer::Renamer,
        part_range: PartRange,
        to_common_js_ref: Ref,
        to_esm_ref: Ref,
        runtime_require_ref: Ref,
        data_for_source_maps: &[bundler::DataForSourceMap],
    ) -> CompileResultJS {
        let arena = arena::Arena::new();
        let alloc = arena.alloc();
        let source_index = part_range.source_index;
        let file = &self.graph.files[source_index as usize];
        let repr = self.repr(source_index);
        let ns_export_part_index = NS_EXPORT_PART_INDEX;
        let mut needs_wrapper = false;
        let mut stmt_list = StmtList::default();
        let loc = Loc::default();

        // The top-level directive must come first (the non-wrapped case is handled
        // by the chunk generation code, although only for the entry point)
        if repr.meta.wrap != graph::WrapNone && !file.is_entry_point() {
            for directive in &repr.ast.directives {
                stmt_list.inside_wrapper_prefix.push(PrintStmt::Owned(Stmt {
                    loc,
                    data: S::SDirective(alloc.new_box(SDirective {
                        value: alloc.slice(&helpers::string_to_utf16(directive)),
                        ..Default::default()
                    })),
                }));
            }
        }

        // Make sure the generated call to "__export(exports, ...)" comes first
        // before anything else.
        if ns_export_part_index >= part_range.part_index_begin
            && ns_export_part_index < part_range.part_index_end
            && repr.parts[ns_export_part_index as usize].is_live
        {
            self.convert_stmts_for_chunk(
                alloc,
                source_index,
                &mut stmt_list,
                repr.parts[ns_export_part_index as usize].stmts,
            );
            // Move everything to the prefix list
            if repr.meta.wrap == graph::WrapESM {
                stmt_list.outside_wrapper_prefix.append(&mut stmt_list.inside_wrapper_suffix);
            } else {
                stmt_list.inside_wrapper_prefix.append(&mut stmt_list.inside_wrapper_suffix);
            }
        }

        let mut part_index_for_lazy_default_export = ast::Index32::default();
        if repr.ast.has_lazy_export {
            if let Some(default_export) = repr.meta.resolved_exports.get("default") {
                part_index_for_lazy_default_export =
                    ast::make_index32(repr.top_level_symbol_to_parts(default_export.r#ref)[0]);
            }
        }

        // Add all other parts in this chunk
        for part_index in part_range.part_index_begin..part_range.part_index_end {
            let part = &repr.parts[part_index as usize];
            if !part.is_live {
                // Skip the part if it's not in this chunk
                continue;
            }
            if part_index == ns_export_part_index {
                // Skip the generated call to "__export()" that was extracted above
                continue;
            }
            // Mark if we hit the dummy part representing the wrapper
            if part_index == repr.meta.wrapper_part_index.get_index() {
                needs_wrapper = true;
                continue;
            }

            // If this could be a JSON file that exports a top-level object literal, go
            // over the non-default top-level properties that ended up being imported
            // and substitute references to them into the main top-level object literal.
            // So this JSON file:
            //
            //   {
            //     "foo": [1, 2, 3],
            //     "bar": [4, 5, 6],
            //   }
            //
            // is initially compiled into this:
            //
            //   export var foo = [1, 2, 3];
            //   export var bar = [4, 5, 6];
            //   export default {
            //     foo: [1, 2, 3],
            //     bar: [4, 5, 6],
            //   };
            //
            // But we turn it into this if both "foo" and "default" are imported:
            //
            //   export var foo = [1, 2, 3];
            //   export default {
            //     foo,
            //     bar: [4, 5, 6],
            //   };
            //
            if part_index_for_lazy_default_export.is_valid()
                && part_index == part_index_for_lazy_default_export.get_index()
            {
                // Avoid mutating the original AST
                // Note: Clone once before replacing properties on this statement.
                let mut stmt = part.stmts[0].clone_into_arena(alloc);
                let S::SExportDefault(default_export) = &mut stmt.data else { unreachable!() };
                let S::SExpr(default_expr) = &mut default_export.value.data else { unreachable!() };
                // Be careful: the top-level value in a JSON file is not necessarily an object
                if let E::EObject(object) = &mut default_expr.value.data {
                    // If any top-level properties ended up being imported directly, change
                    // the property to just reference the corresponding variable instead
                    for property in object.properties.iter_mut() {
                        let E::EString(key) = &property.key.data else { continue };
                        let name = helpers::utf16_to_string(key.value);
                        let Ok(name) = std::str::from_utf8(&name) else { continue };
                        if name == "default" {
                            continue;
                        }
                        let Some(export) = repr.meta.resolved_exports.get(name) else { continue };
                        let part = &repr.parts[repr.top_level_symbol_to_parts(export.r#ref)[0] as usize];
                        if part.is_live {
                            let S::SLocal(local) = &part.stmts[0].data else { unreachable!() };
                            let B::BIdentifier(id) = &local.decls[0].binding.data else { unreachable!() };
                            property.value_or_nil = Some(identifier(alloc, property.key.loc, id.r#ref));
                        }
                    }
                    let should_strip_exports = self.options.mode != config::ModePassThrough || !file.is_entry_point();
                    if should_strip_exports {
                        let stmt_loc = stmt.loc;
                        let S::SExportDefault(s) = stmt.data else { unreachable!() };
                        let s = s.into_inner();
                        let name = s.default_name;
                        let S::SExpr(s2) = s.value.data else { unreachable!() };
                        stmt = local(alloc, stmt_loc, binding(name.loc, name.r#ref), s2.into_inner().value);
                    }
                    stmt_list.inside_wrapper_suffix.push(PrintStmt::Owned(stmt));
                    continue;
                }
            }
            // Note: Borrow statements directly from the cached AST without cloning.
            self.convert_stmts_for_chunk(alloc, source_index, &mut stmt_list, part.stmts);
        }

        // Hoist all import statements before any normal statements. ES6 imports
        // are different than CommonJS imports. All modules imported via ES6 import
        // statements are evaluated before the module doing the importing is
        // evaluated (well, except for cyclic import scenarios). We need to preserve
        // these semantics even when modules imported via ES6 import statements end
        // up being CommonJS modules.
        let mut stmts = stmt_list.inside_wrapper_suffix;
        if !stmt_list.inside_wrapper_prefix.is_empty() {
            stmt_list.inside_wrapper_prefix.append(&mut stmts);
            stmts = stmt_list.inside_wrapper_prefix;
        }
        if self.options.minify_syntax {
            stmts = merge_adjacent_local_stmts(alloc, stmts);
        }

        // Optionally wrap all statements in a closure
        if needs_wrapper {
            // Note: The CommonJS and ESM closures have identical AST construction.
            // The SBlock stays empty and `PrintStmt::Wrapper` supplies the borrowed body
            // directly to `js_printer` without cloning untouched statements.
            let wrap = |args, is_async, target| {
                let body =
                    FnBody { block: SBlock { stmts: alloc.new_vec(), ..Default::default() }, ..Default::default() };
                let arg = if self.options.profiler_names {
                    // "__commonJS({ 'file.js'(exports, module) { ... } })"
                    // "__esm({ 'file.js'() { ... } })"
                    let kind = if self.options.unsupported_js_features.has(compat::OBJECT_EXTENSIONS) {
                        PropertyField
                    } else {
                        PropertyMethod
                    };
                    let name = file.input_file.source.pretty_paths.select(self.options.code_path_style);
                    let key = Expr {
                        loc,
                        data: E::EString(alloc.new_box(EString {
                            value: alloc.slice(&helpers::string_to_utf16(name.as_bytes())),
                            ..Default::default()
                        })),
                    };
                    let value = Expr {
                        loc,
                        data: E::EFunction(alloc.new_box(EFunction {
                            r#fn: Fn { args, body, is_async, ..Default::default() },
                            ..Default::default()
                        })),
                    };
                    Expr {
                        loc,
                        data: E::EObject(alloc.new_box(EObject {
                            properties: alloc.vec_from_iter([Property {
                                kind,
                                key,
                                value_or_nil: Some(value),
                                ..Default::default()
                            }]),
                            ..Default::default()
                        })),
                    }
                } else if self.options.unsupported_js_features.has(compat::ARROW) {
                    // "__commonJS(function (exports, module) { ... })"
                    // "__esm(function () { ... })"
                    Expr {
                        loc,
                        data: E::EFunction(alloc.new_box(EFunction {
                            r#fn: Fn { args, body, is_async, ..Default::default() },
                            ..Default::default()
                        })),
                    }
                } else {
                    // "__commonJS((exports, module) => { ... })"
                    // "__esm(() => { ... })"
                    Expr { loc, data: E::EArrow(alloc.new_box(EArrow { args, body, is_async, ..Default::default() })) }
                };
                call(alloc, loc, target, alloc.vec_from_iter([arg]))
            };
            match repr.meta.wrap {
                graph::WrapCJS => {
                    // Only include the arguments that are actually used
                    let mut args = alloc.new_vec();
                    if repr.uses_exports_ref || repr.uses_module_ref {
                        args.push(alloc, Arg { binding: binding(loc, repr.ast.exports_ref), ..Default::default() });
                        if repr.uses_module_ref {
                            args.push(alloc, Arg { binding: binding(loc, repr.ast.module_ref), ..Default::default() });
                        }
                    }
                    let value = wrap(args, false, self.cjs_runtime_ref);
                    // "var require_foo = __commonJS(...);"
                    let body = stmts;
                    stmts = stmt_list.outside_wrapper_prefix;
                    stmts.push(PrintStmt::Wrapper {
                        stmt: local(alloc, loc, binding(loc, repr.ast.wrapper_ref), value),
                        body,
                    });
                }
                graph::WrapESM => {
                    // The wrapper only needs to be "async" if there is a transitive async
                    // dependency. For correctness, we must not use "async" if the module
                    // isn't async because then calling "require()" on that module would
                    // swallow any exceptions thrown during module initialization.
                    let is_async = repr.meta.is_async_or_has_async_dependency;
                    // Hoist all top-level "var" and "function" declarations out of the closure
                    let mut decls = alloc.new_vec();
                    let mut body_stmts = Vec::with_capacity(stmts.len());
                    for stmt in stmts {
                        match stmt {
                            PrintStmt::Owned(Stmt { loc: stmt_loc, data: S::SLocal(s) }) => {
                                // Convert the declarations to assignments
                                let mut wrap_identifier = |loc, r| {
                                    decls.push(alloc, Decl { binding: binding(loc, r), ..Default::default() });
                                    identifier(alloc, loc, r)
                                };
                                let mut value = None;
                                for decl in s.into_inner().decls {
                                    let binding =
                                        convert_binding_to_expr(alloc, decl.binding, &mut Some(&mut wrap_identifier));
                                    if let Some(initializer) = decl.value_or_nil {
                                        value =
                                            join_with_comma(alloc, value, Some(assign(alloc, binding, initializer)));
                                    }
                                }
                                let Some(value) = value else { continue };
                                body_stmts.push(PrintStmt::Owned(expr_stmt(alloc, stmt_loc, value)));
                            }
                            PrintStmt::Borrowed(s) | PrintStmt::BorrowedStripExport(s)
                                if matches!(s.data, S::SLocal(_)) =>
                            {
                                let S::SLocal(local_stmt) = &s.data else { unreachable!() };
                                // Convert the declarations to assignments
                                let mut wrap_identifier = |loc, r| {
                                    decls.push(alloc, Decl { binding: binding(loc, r), ..Default::default() });
                                    identifier(alloc, loc, r)
                                };
                                let mut value = None;
                                for decl in &local_stmt.decls {
                                    let cloned = decl.clone_into_arena(alloc);
                                    let binding =
                                        convert_binding_to_expr(alloc, cloned.binding, &mut Some(&mut wrap_identifier));
                                    if let Some(initializer) = cloned.value_or_nil {
                                        value =
                                            join_with_comma(alloc, value, Some(assign(alloc, binding, initializer)));
                                    }
                                }
                                let Some(value) = value else { continue };
                                body_stmts.push(PrintStmt::Owned(expr_stmt(alloc, s.loc, value)));
                            }
                            PrintStmt::Owned(Stmt { data: S::SFunction(_), .. }) => {
                                stmt_list.outside_wrapper_prefix.push(stmt);
                            }
                            PrintStmt::Borrowed(s) | PrintStmt::BorrowedStripExport(s)
                                if matches!(s.data, S::SFunction(_)) =>
                            {
                                stmt_list.outside_wrapper_prefix.push(stmt);
                            }
                            other => {
                                body_stmts.push(other);
                            }
                        }
                    }
                    let value = wrap(alloc.new_vec(), is_async, self.esm_runtime_ref);
                    stmts = stmt_list.outside_wrapper_prefix;
                    // "var foo, bar;"
                    if !self.options.minify_syntax && !decls.is_empty() {
                        stmts.push(PrintStmt::Owned(Stmt {
                            loc,
                            data: S::SLocal(alloc.new_box(SLocal { decls, ..Default::default() })),
                        }));
                        decls = alloc.new_vec();
                    }
                    // "var init_foo = __esm(...);"
                    decls.push(alloc, Decl { binding: binding(loc, repr.ast.wrapper_ref), value_or_nil: Some(value) });
                    stmts.push(PrintStmt::Wrapper {
                        stmt: Stmt { loc, data: S::SLocal(alloc.new_box(SLocal { decls, ..Default::default() })) },
                        body: body_stmts,
                    });
                }
                graph::WrapNone => {}
            }
        }

        // Only generate a source map if needed
        let add_source_mappings =
            file.input_file.loader.can_have_source_map() && self.options.source_map != config::SourceMapNone;
        // Convert the AST to JavaScript code
        let meta = |i| self.require_or_import_meta_for_source(i);
        let mut print_options = js_printer::Options {
            runtime_require_ref,
            ts_enums: self.graph.ts_enums.iter().map(|(&r, &values)| (r, values.clone())).collect(),
            const_values: self.graph.const_values.clone(),
            source_map: self.options.source_map,
            add_source_mappings,
            needs_metafile: self.options.needs_metafile,
            metafile_format: self.options.metafile_format,
            ..self.print_options(to_common_js_ref, to_esm_ref, &meta)
        };
        if add_source_mappings {
            print_options.input_source_map = file.input_file.input_source_map.as_deref();
            print_options.line_offset_tables = &data_for_source_maps[source_index as usize].line_offset_tables;
        }
        let mut print_result = self.print_stmts(repr, &stmts, r, print_options);
        if file.input_file.loader == config::LoaderFile {
            let format = self.options.metafile_format.maybe_remove_whitespace(
                b"\n        {\n          \"path\": %s,\n          \"kind\": \"file-loader\"\n        }",
            );
            let path = helpers::quote_for_json(
                file.input_file.unique_key_for_additional_file.as_bytes(),
                self.options.ascii_only,
            );
            print_result
                .json_metadata_imports
                .push(std::str::from_utf8(&format).unwrap().replace("%s", std::str::from_utf8(&path).unwrap()));
        }
        CompileResultJS { print_result, source_index, ..Default::default() }
    }
}

impl<'g> PrintContext<'_, 'g, '_> {
    pub(crate) fn generate_entry_point_tail_js(
        &self,
        r: &dyn renamer::Renamer,
        to_common_js_ref: Ref,
        to_esm_ref: Ref,
        source_index: u32,
    ) -> CompileResultJS {
        let arena = arena::Arena::new();
        let alloc = arena.alloc();
        let repr = self.repr(source_index);
        let mut stmts = Vec::new();
        let loc = Loc::default();
        let init = || call(alloc, loc, repr.ast.wrapper_ref, alloc.new_vec());
        let return_stmt = |value| Stmt { loc, data: S::SReturn(alloc.new_box(SReturn { value_or_nil: Some(value) })) };

        match self.options.output_format {
            config::FormatPreserve => {
                if repr.meta.wrap != graph::WrapNone {
                    // "require_foo();"
                    // "init_foo();"
                    stmts.push(expr_stmt(alloc, loc, init()));
                }
            }
            config::FormatIIFE => {
                if repr.meta.wrap == graph::WrapCJS {
                    if !self.options.global_name.is_empty() {
                        // "return require_foo();"
                        stmts.push(return_stmt(init()));
                    } else {
                        // "require_foo();"
                        stmts.push(expr_stmt(alloc, loc, init()));
                    }
                } else {
                    if repr.meta.wrap == graph::WrapESM {
                        // "init_foo();"
                        stmts.push(expr_stmt(alloc, loc, init()));
                    }
                    if repr.meta.force_include_exports_for_entry_point {
                        // "return __toCommonJS(exports);"
                        stmts.push(return_stmt(call(
                            alloc,
                            loc,
                            to_common_js_ref,
                            alloc.vec_from_iter([identifier(alloc, loc, repr.ast.exports_ref)]),
                        )));
                    }
                }
            }
            config::FormatCommonJS => {
                if repr.meta.wrap == graph::WrapCJS {
                    // "module.exports = require_foo();"
                    stmts.push(assign_stmt(alloc, module_exports(alloc, self.unbound_module_ref), init()));
                } else if repr.meta.wrap == graph::WrapESM {
                    // "init_foo();"
                    stmts.push(expr_stmt(alloc, loc, init()));
                }

                // If we are generating CommonJS for node, encode the known export names in
                // a form that node can understand them. This relies on the specific behavior
                // of this parser, which the node project uses to detect named exports in
                // CommonJS files: https://github.com/guybedford/cjs-module-lexer. Think of
                // this code as an annotation for that parser.
                if self.options.platform == config::PlatformNode {
                    // Add a comment since otherwise people will surely wonder what this is.
                    // This annotation means you can do this and have it work:
                    //
                    //   import { name } from './file-from-esbuild.cjs'
                    //
                    // when "file-from-esbuild.cjs" looks like this:
                    //
                    //   __export(exports, { name: () => name });
                    //   0 && (module.exports = {name});
                    //
                    // The maintainer of "cjs-module-lexer" is receptive to adding esbuild-
                    // friendly patterns to this library. However, this library has already
                    // shipped in node and using existing patterns instead of defining new
                    // patterns is maximally compatible.
                    //
                    // An alternative to doing this could be to use "Object.defineProperties"
                    // instead of "__export" but support for that would need to be added to
                    // "cjs-module-lexer" and then we would need to be ok with not supporting
                    // older versions of node that don't have that newly-added support.

                    // "{a, b, if: null}"
                    let mut exports = alloc.new_vec();
                    for &export in &repr.meta.sorted_and_filtered_export_aliases {
                        if export == "default" {
                            // In node the default export is always "module.exports" regardless of
                            // what the annotation says. So don't bother generating "default".
                            continue;
                        }

                        // "{if: null}"
                        let mut value_or_nil = None;
                        if js_lexer::keywords(export.as_bytes()).is_some() || !is_identifier(export) {
                            // Make sure keywords don't cause a syntax error. This has to map to
                            // "null" instead of something shorter like "0" because the library
                            // "cjs-module-lexer" only supports identifiers in this position, and
                            // it thinks "null" is an identifier.
                            value_or_nil = Some(Expr { loc, data: E::ENull(ENull) });
                        }
                        let key = Expr {
                            loc,
                            data: E::EString(alloc.new_box(EString {
                                value: alloc.slice(&helpers::string_to_utf16(export.as_bytes())),
                                ..Default::default()
                            })),
                        };
                        exports.push(alloc, Property { key, value_or_nil, ..Default::default() });
                    }

                    // Add annotations for re-exports: "{...require('./foo')}"
                    for &i in &repr.ast.export_star_import_records {
                        if !repr.import_records[i as usize].source_index.is_valid() {
                            exports.push(
                                alloc,
                                Property {
                                    kind: PropertySpread,
                                    value_or_nil: Some(require_string(alloc, loc, i)),
                                    ..Default::default()
                                },
                            );
                        }
                    }

                    if !exports.is_empty() {
                        // "0 && (module.exports = {a, b, if: null});"
                        let expr = Expr {
                            loc,
                            data: E::EBinary(alloc.new_box(EBinary {
                                op: BinOpLogicalAnd,
                                left: Expr { loc, data: E::ENumber(ENumber { value: 0.0 }) },
                                right: assign(
                                    alloc,
                                    module_exports(alloc, self.unbound_module_ref),
                                    Expr {
                                        loc,
                                        data: E::EObject(
                                            alloc.new_box(EObject { properties: exports, ..Default::default() }),
                                        ),
                                    },
                                ),
                                ..Default::default()
                            })),
                        };
                        if !self.options.minify_whitespace {
                            stmts.push(Stmt {
                                loc,
                                data: S::SComment(alloc.new_box(SComment {
                                    text: b"// Annotate the CommonJS export names for ESM import in node:",
                                    ..Default::default()
                                })),
                            });
                        }
                        stmts.push(expr_stmt(alloc, loc, expr));
                    }
                }
            }
            config::FormatESModule => {
                if repr.meta.wrap == graph::WrapCJS {
                    // "export default require_foo();"
                    stmts.push(Stmt {
                        loc,
                        data: S::SExportDefault(
                            alloc
                                .new_box(SExportDefault { value: expr_stmt(alloc, loc, init()), ..Default::default() }),
                        ),
                    });
                } else {
                    if repr.meta.wrap == graph::WrapESM {
                        if repr.meta.is_async_or_has_async_dependency {
                            // "await init_foo();"
                            stmts.push(expr_stmt(
                                alloc,
                                loc,
                                Expr { loc, data: E::EAwait(alloc.new_box(EAwait { value: init() })) },
                            ));
                        } else {
                            // "init_foo();"
                            stmts.push(expr_stmt(alloc, loc, init()));
                        }
                    }

                    if !repr.meta.sorted_and_filtered_export_aliases.is_empty() {
                        // If the output format is ES6 modules and we're an entry point, generate an
                        // ES6 export statement containing all exports. Except don't do that if this
                        // entry point is a CommonJS-style module, since that would generate an ES6
                        // export statement that's not top-level. Instead, we will export the CommonJS
                        // exports as a default export later on.
                        let mut items = alloc.new_vec();
                        for (i, &alias) in repr.meta.sorted_and_filtered_export_aliases.iter().enumerate() {
                            let export = &repr.meta.resolved_exports[alias];
                            // If this is an export of an import, reference the symbol that the import
                            // was eventually resolved to. We need to do this because imports have
                            // already been resolved by this point, so we can't generate a new import
                            // and have that be resolved later.
                            let mut r#ref = export.r#ref;
                            if let Some(import_data) = self.repr(export.source_index).meta.imports_to_bind.get(&r#ref) {
                                r#ref = import_data.r#ref;
                            }
                            // Exports of imports need EImportIdentifier in case they need to be re-
                            // written to a property access later on
                            let name = if self.graph.symbols.get(r#ref).namespace_alias.is_some() {
                                // Create both a local variable and an export clause for that variable.
                                // The local variable is initialized with the initial value of the
                                // export. This isn't fully correct because it's a "dead" binding and
                                // doesn't update with the "live" value as it changes. But ES6 modules
                                // don't have any syntax for bare named getter functions so this is the
                                // best we can do.
                                //
                                // These input files:
                                //
                                //   // entry_point.js
                                //   export {foo} from './cjs-format.js'
                                //
                                //   // cjs-format.js
                                //   Object.defineProperty(exports, 'foo', {
                                //     enumerable: true,
                                //     get: () => Math.random(),
                                //   })
                                //
                                // Become this output file:
                                //
                                //   // cjs-format.js
                                //   var require_cjs_format = __commonJS((exports) => {
                                //     Object.defineProperty(exports, "foo", {
                                //       enumerable: true,
                                //       get: () => Math.random()
                                //     });
                                //   });
                                //
                                //   // entry_point.js
                                //   var cjs_format = __toESM(require_cjs_format());
                                //   var export_foo = cjs_format.foo;
                                //   export {
                                //     export_foo as foo
                                //   };
                                //
                                let temp_ref = repr.meta.cjs_export_copies[i];
                                let value = Expr {
                                    loc,
                                    data: E::EImportIdentifier(
                                        alloc.new_box(EImportIdentifier { r#ref, ..Default::default() }),
                                    ),
                                };
                                stmts.push(local(alloc, loc, binding(loc, temp_ref), value));
                                ast::LocRef { loc, r#ref: temp_ref }
                            } else {
                                // Local identifiers can be exported using an export clause. This is done
                                // this way instead of leaving the "export" keyword on the local declaration
                                // itself both because it lets the local identifier be minified and because
                                // it works transparently for re-exports across files.
                                //
                                // These input files:
                                //
                                //   // entry_point.js
                                //   export * from './esm-format.js'
                                //
                                //   // esm-format.js
                                //   export let foo = 123
                                //
                                // Become this output file:
                                //
                                //   // esm-format.js
                                //   let foo = 123;
                                //
                                //   // entry_point.js
                                //   export {
                                //     foo
                                //   };
                                //
                                ast::LocRef { loc, r#ref }
                            };
                            items.push(alloc, ClauseItem { name, alias, ..Default::default() });
                        }

                        stmts.push(Stmt {
                            loc,
                            data: S::SExportClause(alloc.new_box(SExportClause { items, ..Default::default() })),
                        });
                    }
                }
            }
        }
        if stmts.is_empty() {
            return CompileResultJS::default();
        }
        let print_stmts: Vec<PrintStmt<'_, 'g>> = stmts.into_iter().map(PrintStmt::Owned).collect();
        // Indent the file if everything is wrapped in an IIFE
        // Convert the AST to JavaScript code
        let meta = |i| self.require_or_import_meta_for_source(i);
        let options = self.print_options(to_common_js_ref, to_esm_ref, &meta);
        CompileResultJS { print_result: self.print_stmts(repr, &print_stmts, r, options), ..Default::default() }
    }
}

#[cfg(test)]
#[path = "linker_codegen_js_tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::check_case;
