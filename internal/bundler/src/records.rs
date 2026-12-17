//! Install the final import records without modifying the parser caches.
//!
//! Note: Go copies slices of import records on the parser thread. Here the
//! graph stores a frozen tree, so an edited record list needs a new owner.
//! Pin the original tree to share all its immutable byte and UTF-16 slices.
//! Files without changes can retain the cached tree itself.

use arena::{Alloc, CloneIn, Frozen};
use graph::InputFileRepr;
use std::sync::Arc;

pub(super) fn install_records(repr: &mut InputFileRepr, records: Vec<ast::ImportRecord>) {
    let Some(old) = repr.import_records() else { return };
    if old.len() == records.len()
        && old.iter().zip(&records).all(|(a, b)| {
            a.path == b.path
                && a.flags == b.flags
                && a.source_index == b.source_index
                && a.copy_source_index == b.copy_source_index
        })
    {
        return;
    }
    match repr {
        InputFileRepr::JS(js) => {
            js.ast = Arc::new(Frozen::<cache::CachedJS>::new_with(js.ast.clone(), |alloc, owner| {
                let tree = owner.get();
                js_ast::AST {
                    parts: tree
                        .parts
                        .iter()
                        .map(|part| js_ast::Part {
                            stmts: part.stmts.clone_in(alloc),
                            scopes: part.scopes.clone(),
                            import_record_indices: part.import_record_indices.clone(),
                            declared_symbols: part.declared_symbols.clone(),
                            symbol_uses: part.symbol_uses.clone(),
                            symbol_call_uses: part.symbol_call_uses.clone(),
                            import_symbol_property_uses: part.import_symbol_property_uses.clone(),
                            dependencies: part.dependencies.clone(),
                            ..*part
                        })
                        .collect(),
                    scopes: js_ast::ScopeTree {
                        scopes: tree
                            .scopes
                            .scopes
                            .iter()
                            .map(|s| js_ast::Scope {
                                ts_namespace: s.ts_namespace.as_ref().map(|ts| {
                                    Box::new(js_ast::TSNamespaceScope {
                                        lazily_generated_propery_accesses: ts.lazily_generated_propery_accesses.clone(),
                                        ..**ts
                                    })
                                }),
                                children: s.children.clone(),
                                members: s.members.clone(),
                                replaced: s.replaced.clone(),
                                generated: s.generated.clone(),
                                ..*s
                            })
                            .collect(),
                        ts_namespace_members: tree.scopes.ts_namespace_members.clone(),
                    },
                    module_type_data: tree.module_type_data.clone(),
                    symbols: tree.symbols.clone(),
                    expr_comments: tree.expr_comments.clone(),
                    char_freq: tree.char_freq.clone(),
                    manifest_for_yarn_pnp: tree.manifest_for_yarn_pnp.clone_in(alloc),
                    directives: tree.directives.clone(),
                    url_for_css: tree.url_for_css.clone(),
                    top_level_symbol_to_parts_from_parser: tree.top_level_symbol_to_parts_from_parser.clone(),
                    ts_enums: tree.ts_enums.clone(),
                    const_values: tree.const_values.clone(),
                    mangled_props: tree.mangled_props.clone(),
                    reserved_props: tree.reserved_props.clone(),
                    import_records: records,
                    named_imports: tree.named_imports.clone(),
                    named_exports: tree.named_exports.clone(),
                    export_star_import_records: tree.export_star_import_records.clone(),
                    source_map_comment: tree.source_map_comment.clone(),
                    ..*tree
                }
            }));
        }
        InputFileRepr::CSS(css) => {
            css.ast = Arc::new(Frozen::<cache::CachedCSS>::new_with(css.ast.clone(), |alloc, owner| {
                let tree = owner.get();
                css_ast::AST {
                    import_records: records,
                    rules: copy_rules(alloc, &tree.rules),
                    symbols: tree.symbols.clone(),
                    char_freq: tree.char_freq.clone(),
                    source_map_comment: tree.source_map_comment.clone(),
                    approximate_line_count: tree.approximate_line_count,
                    local_symbols: tree.local_symbols.clone(),
                    local_scope: tree.local_scope.clone(),
                    global_scope: tree.global_scope.clone(),
                    composes: tree
                        .composes
                        .iter()
                        .map(|(&key, c)| {
                            (
                                key,
                                css_ast::Composes {
                                    names: c.names.clone(),
                                    properties: c.properties.clone(),
                                    imported_names: c
                                        .imported_names
                                        .iter()
                                        .map(|n| css_ast::ImportedComposesName { ..*n })
                                        .collect(),
                                },
                            )
                        })
                        .collect(),
                    layers_pre_import: tree.layers_pre_import.clone(),
                    layers_post_import: tree.layers_post_import.clone(),
                }
            }));
        }
        _ => unreachable!(),
    }
}

// Note: Rules and media queries are not CloneIn. Copy their owned nodes
// recursively, using CloneIn for selectors and tokens.
fn copy_rules<'a>(a: Alloc<'a>, rules: &[css_ast::Rule<'a>]) -> arena::Vec<'a, css_ast::Rule<'a>> {
    use css_ast::*;
    a.vec_from_iter(rules.iter().map(|rule| Rule {
        loc: rule.loc,
        data: match &rule.data {
            R::None => R::None,
            R::RAtCharset(x) => R::RAtCharset(a.new_box(RAtCharset { ..**x })),
            R::RSelector(x) => R::RSelector(a.new_box(RSelector {
                selectors: x.selectors.clone_in(a),
                rules: copy_rules(a, &x.rules),
                ..**x
            })),
            R::RAtScope(x) => R::RAtScope(a.new_box(RAtScope {
                start: x.start.clone_in(a),
                end: x.end.clone_in(a),
                rules: copy_rules(a, &x.rules),
                ..**x
            })),
            R::RAtImport(x) => R::RAtImport(a.new_box(RAtImport {
                import_conditions: x.import_conditions.as_ref().map(|c| {
                    a.new_box(ImportConditions {
                        queries: a.vec_from_iter(c.queries.iter().map(|q| copy_query(a, q))),
                        layers: c.layers.clone_in(a),
                        supports: c.supports.clone_in(a),
                    })
                }),
                ..**x
            })),
            R::RAtMedia(x) => R::RAtMedia(a.new_box(RAtMedia {
                queries: a.vec_from_iter(x.queries.iter().map(|q| copy_query(a, q))),
                rules: copy_rules(a, &x.rules),
                ..**x
            })),
            R::RAtKeyframes(x) => R::RAtKeyframes(a.new_box(RAtKeyframes {
                blocks: a.vec_from_iter(x.blocks.iter().map(|b| KeyframeBlock {
                    selectors: b.selectors.clone_in(a),
                    rules: copy_rules(a, &b.rules),
                    ..*b
                })),
                ..**x
            })),
            R::RKnownAt(x) => R::RKnownAt(a.new_box(RKnownAt {
                prelude: x.prelude.clone_in(a),
                rules: x.rules.as_ref().map(|r| copy_rules(a, r)),
                ..**x
            })),
            R::RUnknownAt(x) => R::RUnknownAt(a.new_box(RUnknownAt {
                prelude: x.prelude.clone_in(a),
                block: x.block.clone_in(a),
                ..**x
            })),
            R::RQualified(x) => R::RQualified(a.new_box(RQualified {
                prelude: x.prelude.clone_in(a),
                rules: copy_rules(a, &x.rules),
                ..**x
            })),
            R::RDeclaration(x) => R::RDeclaration(a.new_box(RDeclaration { value: x.value.clone_in(a), ..**x })),
            R::RBadDeclaration(x) => R::RBadDeclaration(a.new_box(RBadDeclaration { tokens: x.tokens.clone_in(a) })),
            R::RComment(x) => R::RComment(a.new_box(RComment { ..**x })),
            R::RAtLayer(x) => R::RAtLayer(a.new_box(RAtLayer {
                names: x.names.clone_in(a),
                rules: x.rules.as_ref().map(|r| copy_rules(a, r)),
                ..**x
            })),
        },
    }))
}

fn copy_query<'a>(a: Alloc<'a>, q: &css_ast::MediaQuery<'a>) -> css_ast::MediaQuery<'a> {
    use css_ast::*;
    MediaQuery {
        loc: q.loc,
        data: match &q.data {
            MQ::None => MQ::None,
            MQ::MQType(x) => MQ::MQType(a.new_box(MQType { and_or_null: copy_query(a, &x.and_or_null), ..**x })),
            MQ::MQNot(x) => MQ::MQNot(a.new_box(MQNot { inner: copy_query(a, &x.inner) })),
            MQ::MQBinary(x) => MQ::MQBinary(
                a.new_box(MQBinary { terms: a.vec_from_iter(x.terms.iter().map(|t| copy_query(a, t))), ..**x }),
            ),
            MQ::MQArbitraryTokens(x) => {
                MQ::MQArbitraryTokens(a.new_box(MQArbitraryTokens { tokens: x.tokens.clone_in(a) }))
            }
            MQ::MQPlainOrBoolean(x) => {
                MQ::MQPlainOrBoolean(a.new_box(MQPlainOrBoolean { value_or_nil: x.value_or_nil.clone_in(a), ..**x }))
            }
            MQ::MQRange(x) => {
                MQ::MQRange(a.new_box(MQRange { before: x.before.clone_in(a), after: x.after.clone_in(a), ..**x }))
            }
        },
    }
}
