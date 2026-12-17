//! CSS chunk assembly, from internal/linker/linker.go.
#![allow(dead_code)]
use crate::linker_codegen::{parallel_for, ChunkMetadata, LegalCommentEntry};
use crate::linker_codegen_sourcemap::CompileResultForSourceMap;
use sourcemap::LineColumnOffset;

use crate::linker_codegen_js::PrintContext;
use crate::types::{CSSImportKind::*, ChunkInfo, ChunkRepr, LinkerContext};
use arena::{Alloc, CloneIn};
use css_ast::{ImportConditions, MediaQuery, Rule, MQ, R};

#[derive(Default)]
struct CompileResultCSS {
    print_result: css_printer::PrintResult,

    // This is the line and column offset since the previous CSS string
    // or the start of the file if this is the first CSS string.
    generated_offset: LineColumnOffset,

    // The source index can be invalid for short snippets that aren't necessarily
    // tied to any one file and/or that don't really need source mappings. The
    // source index is really only valid for the compile result that contains the
    // main contents of a file, which we try to only ever write out once.
    source_index: ast::Index32,
    has_charset: bool,
}

pub(crate) struct PreparedCSS<'g> {
    asts: Vec<css_ast::AST<'g>>,
    results: Vec<CompileResultCSS>,
}

impl<'g> LinkerContext<'g, '_> {
    // Note: Prepare the CSS ASTs on the owner thread before sending them to
    // independent chunk workers. Allocating in the shared arena requires this.
    pub(crate) fn prepare_css(&self, chunk: &ChunkInfo<'g>) -> PreparedCSS<'g> {
        let ChunkRepr::CSS(chunk_repr) = &chunk.chunk_repr else { unreachable!() };
        let entries = &chunk_repr.imports_in_chunk_in_order;
        let mut compile_results: Vec<_> = entries.iter().map(|_| CompileResultCSS::default()).collect();
        let options = self.options;
        let alloc = self.alloc;
        let symbols = &self.graph.symbols;
        let files = &self.graph.files;
        let timer = &self.timer;
        // Remove duplicate rules across files. This must be done in serial, not
        // in parallel, and must be done from the last rule to the first rule.
        timer.begin("Prepare CSS ASTs");
        let mut asts: Vec<_> = entries.iter().map(|_| css_ast::AST::default()).collect();
        for (i, entry) in entries.iter().enumerate().rev() {
            match entry.kind {
                CSSImportLayers => {
                    let mut rules = alloc.new_vec();
                    if !entry.layers.is_empty() {
                        let names = alloc
                            .vec_from_iter(entry.layers.iter().map(|layer| alloc.vec_from_iter(layer.iter().copied())));
                        rules.push(
                            alloc,
                            Rule {
                                data: R::RAtLayer(alloc.new_box(css_ast::RAtLayer { names, ..Default::default() })),
                                ..Default::default()
                            },
                        );
                    }
                    let (rules, import_records) = wrap_rules_with_conditions(
                        alloc,
                        rules,
                        vec![],
                        &entry.conditions,
                        &entry.condition_import_records,
                    );
                    asts[i] = css_ast::AST { rules, import_records, ..Default::default() };
                }
                CSSImportExternalPath => {
                    let mut external_path = entry.external_path.clone();
                    let import = |path: logger::Path, conditions: Option<&ImportConditions<'g>>| {
                        let mut import_records = entry.condition_import_records.clone();
                        let import_record_index = import_records.len() as u32;
                        import_records.push(ast::ImportRecord { kind: ast::ImportAt, path, ..Default::default() });
                        css_ast::AST {
                            rules: alloc.vec_from_iter([Rule {
                                data: R::RAtImport(alloc.new_box(css_ast::RAtImport {
                                    import_record_index,
                                    import_conditions: conditions.map(|item| copy_conditions(alloc, item)),
                                })),
                                ..Default::default()
                            }]),
                            import_records,
                            ..Default::default()
                        }
                    };
                    // Handling a chain of nested conditions is complicated. We can't
                    // necessarily join them together because a) there may be multiple
                    // layer names and b) layer names are only supposed to be inserted
                    // into the layer order if the parent conditions are applied.
                    //
                    // Instead we handle them by preserving the "@import" nesting using
                    // imports of data URL stylesheets. This may seem strange but I think
                    // this is the only way to do this in CSS.
                    for condition in entry.conditions.iter().skip(1).rev() {
                        let ast_import = import(external_path, Some(condition));
                        let result = css_printer::print(
                            &ast_import,
                            symbols,
                            css_printer::Options {
                                minify_whitespace: options.minify_whitespace,
                                ascii_only: options.ascii_only,
                                ..Default::default()
                            },
                        );
                        // Note: The printer emits only ASCII whitespace around @import.
                        external_path = logger::Path {
                            text: helpers::encode_string_as_shortest_data_url("text/css", result.css.trim_ascii())
                                .into_bytes(),
                            ..Default::default()
                        };
                    }
                    asts[i] = import(external_path, entry.conditions.first());
                }
                CSSImportSourceIndex => {
                    let file = &files[entry.source_index as usize];
                    let graph::LinkerRepr::CSS(repr) = &file.repr else { panic!("Internal error") };
                    // Filter out "@charset", "@import", and leading "@layer" rules
                    let mut rules = alloc.vec_with_capacity(repr.ast.rules.len());
                    let mut did_find_at_import = false;
                    let mut did_find_at_layer = false;
                    for rule in &repr.ast.rules {
                        match &rule.data {
                            R::RAtCharset(_) => {
                                compile_results[i].has_charset = true;
                                continue;
                            }
                            R::RAtLayer(_) => did_find_at_layer = true,
                            R::RAtImport(_) => {
                                if !did_find_at_import {
                                    did_find_at_import = true;
                                    if did_find_at_layer {
                                        // Filter out the pre-import layers once we see the first
                                        // "@import". These layers are special-cased by the linker
                                        // and already appear as a separate entry in import order.
                                        rules.retain(|rule: &Rule<'_>| !matches!(rule.data, R::RAtLayer(_)));
                                    }
                                }
                                continue;
                            }
                            _ => {}
                        }
                        rules.push(alloc, copy_rule(alloc, rule));
                    }
                    let (rules, import_records) = wrap_rules_with_conditions(
                        alloc,
                        rules,
                        repr.import_records.clone(),
                        &entry.conditions,
                        &entry.condition_import_records,
                    );
                    asts[i] = css_ast::AST { rules, import_records, ..Default::default() };
                }
                CSSImportNone => {}
            }
        }

        // Remove top-level duplicate rules across files
        // Note: The remover borrows immutable rules until the last lookup.
        // Apply the masks after all lookups so no references are invalidated.
        if options.minify_syntax {
            let mut remover = css_parser::make_dead_rule_mangler(Some(symbols));
            let mut masks = Vec::new();
            for (i, entry) in entries.iter().enumerate().rev() {
                if entry.kind == CSSImportSourceIndex {
                    let tree = &asts[i];
                    masks.push((i, remover.find_live_rules(entry.source_index, &tree.rules, &tree.import_records)));
                }
            }
            for (i, mask) in masks {
                let mut keep = mask.into_iter();
                asts[i].rules.retain(|_| keep.next().unwrap());
            }
        }
        timer.end("Prepare CSS ASTs");

        PreparedCSS { asts, results: compile_results }
    }
}

impl<'g> PrintContext<'_, 'g, '_> {
    pub(crate) fn generate_chunk_css(
        &self,
        chunk: &mut ChunkInfo<'g>,
        prepared: PreparedCSS<'g>,
    ) -> Option<ChunkMetadata<'g>> {
        let PreparedCSS { asts, results: mut compile_results } = prepared;
        let timer = self.timer.fork();
        let template =
            crate::linker_codegen_chunks::template_path(self.fs.as_ref(), self.options, self.graph, chunk, None);
        let time_name = timer
            .is_enabled()
            .then(|| format!("Generate chunk {}", go_std::strconv::quote(go_std::path::clean(&template).as_ref())));
        if let Some(name) = &time_name {
            timer.begin(name);
        }

        let ChunkRepr::CSS(chunk_repr) = &chunk.chunk_repr else { panic!("Internal error") };
        let entries = &chunk_repr.imports_in_chunk_in_order;
        let data_for_source_maps = (self.data_for_source_maps)();
        let options = self.options;
        let arena = arena::Arena::new();
        let alloc = arena.alloc();
        let symbols = &self.graph.symbols;
        let files = &self.graph.files;

        // Note: This contains placeholders instead of what the placeholders are
        // substituted with. That should be fine though because this should only
        // ever be used for figuring out how many "../" to add to a relative path
        // from a chunk whose final path hasn't been calculated yet to a chunk
        // whose final path has already been calculated. That and placeholders are
        // never substituted with something containing a "/" so substitution should
        // never change the "../" count.
        let chunk_abs_dir = self.fs.dir(&self.fs.join(&[options.abs_output_dir.as_bytes(), &template]));

        // Generate CSS for each file in parallel
        timer.begin("Print CSS files");
        // Note: The CSS printer expects owned local names. Share a single
        // conversion of the linker's borrowed name table across all files.
        let local_names = self.mangled_props.iter().map(|(&key, &value)| (key, value.to_vec())).collect();
        let base = css_printer::Options {
            minify_whitespace: options.minify_whitespace,
            line_limit: options.line_limit,
            ascii_only: options.ascii_only,
            legal_comments: options.legal_comments,
            source_map: options.source_map,
            unsupported_features: options.unsupported_css_features,
            needs_metafile: options.needs_metafile,
            metafile_format: options.metafile_format,
            local_names: Some(&local_names),
            ..Default::default()
        };
        parallel_for(&mut compile_results, |i, result| {
            let entry = &entries[i];
            let _ = self.recover_internal_error(entry.source_index, || {
                let mut css_options = base;
                if entry.kind == CSSImportSourceIndex {
                    let index = entry.source_index as usize;
                    let file = files[index].input_file;
                    // Only generate a source map if needed
                    if file.loader.can_have_source_map() && css_options.source_map != config::SourceMapNone {
                        css_options.add_source_mappings = true;
                        css_options.input_source_map = file.input_source_map.as_deref();
                        css_options.line_offset_tables = &data_for_source_maps[index].line_offset_tables;
                    }
                    css_options.input_source_index = entry.source_index;
                    result.source_index = ast::make_index32(entry.source_index);
                }
                result.print_result = css_printer::print(&asts[i], symbols, css_options);
            });
        });
        timer.end("Print CSS files");
        timer.begin("Join CSS files");
        let mut j = helpers::Joiner::default();
        let mut prev_offset = LineColumnOffset::default();
        let mut newline_before_comment = false;
        if !options.css_banner.is_empty() {
            prev_offset.advance_bytes(&options.css_banner);
            j.add_bytes(options.css_banner.as_bytes());
            prev_offset.advance_string("\n");
            j.add_string("\n");
        }

        // Generate any prefix rules now
        let mut json_metadata_imports = Vec::new();
        {
            let mut tree = css_ast::AST::default();
            // "@charset" is the only thing that comes before "@import"
            if compile_results.iter().any(|r| r.has_charset) {
                tree.rules.push(
                    alloc,
                    Rule {
                        data: R::RAtCharset(alloc.new_box(css_ast::RAtCharset { encoding: b"UTF-8" })),
                        ..Default::default()
                    },
                );
            }
            if !tree.rules.is_empty() {
                let result = css_printer::print(
                    &tree,
                    symbols,
                    css_printer::Options {
                        minify_whitespace: options.minify_whitespace,
                        line_limit: options.line_limit,
                        ascii_only: options.ascii_only,
                        needs_metafile: options.needs_metafile,
                        metafile_format: options.metafile_format,
                        ..Default::default()
                    },
                );
                json_metadata_imports = result.json_metadata_imports;
                if !result.css.is_empty() {
                    prev_offset.advance_bytes(&result.css);
                    j.add_bytes(result.css);
                    newline_before_comment = true;
                }
            }
        }

        // Start the metadata
        let mut j_meta = helpers::Joiner::default();
        if options.needs_metafile {
            let fmt = options.metafile_format;
            let mut is_first_meta = true;
            j_meta.add_bytes(fmt.maybe_remove_whitespace(b"{\n      \"imports\": ["));
            for json in json_metadata_imports.into_iter().chain(
                compile_results.iter_mut().flat_map(|r| std::mem::take(&mut r.print_result.json_metadata_imports)),
            ) {
                if is_first_meta {
                    is_first_meta = false;
                } else {
                    j_meta.add_string(",");
                }
                j_meta.add_string(json);
            }
            if !is_first_meta {
                j_meta.add_bytes(fmt.maybe_remove_whitespace(b"\n      "));
            }
            j_meta.add_string("],");
            // Do not generate "entryPoint" for CSS files that are the result of
            // importing CSS into JavaScript. We want this to be a 1:1 relationship
            // and there is already an output file for the JavaScript entry point.
            if chunk.is_entry_point && matches!(files[chunk.source_index as usize].repr, graph::LinkerRepr::CSS(_)) {
                let file = files[chunk.source_index as usize].input_file;
                j_meta.add_bytes(fmt.maybe_remove_whitespace(b"\n      \"entryPoint\": "));
                j_meta.add_bytes(helpers::quote_for_json(
                    file.source.pretty_paths.select(options.metafile_path_style).as_bytes(),
                    options.ascii_only,
                ));
                j_meta.add_string(",");
            }
            j_meta.add_bytes(fmt.maybe_remove_whitespace(b"\n      \"inputs\": {"));
        }

        // Concatenate the generated CSS chunks together
        let mut compile_results_for_source_map: Vec<CompileResultForSourceMap> = Vec::new();
        let mut legal_comment_list = Vec::new();
        let mut inputs = Vec::new();
        for result in &mut compile_results {
            let print = &mut result.print_result;
            let source_index = result.source_index;
            if !print.extracted_legal_comments.is_empty() && source_index.is_valid() {
                legal_comment_list.push(LegalCommentEntry {
                    source_index: source_index.get_index(),
                    comments: std::mem::take(&mut print.extracted_legal_comments),
                });
            }
            if options.mode == config::ModeBundle && !options.minify_whitespace && source_index.is_valid() {
                let newline = if newline_before_comment { "\n" } else { "" };
                let path = files[source_index.get_index() as usize]
                    .input_file
                    .source
                    .pretty_paths
                    .select(options.code_path_style);
                let comment = format!("{newline}/* {path} */\n");
                prev_offset.advance_string(&comment);
                j.add_string(comment);
            }
            if !print.css.is_empty() {
                newline_before_comment = true;
            }

            // Save the offset to the start of the stored JavaScript
            result.generated_offset = prev_offset;

            // Ignore empty source map chunks
            if print.source_map_chunk.should_ignore {
                prev_offset.advance_bytes(&print.css);
                // Include a null entry in the source map
                if !print.css.is_empty()
                    && options.source_map != config::SourceMapNone
                    && source_index.is_valid()
                    && compile_results_for_source_map.last().is_some_and(|r| !r.is_null_entry)
                {
                    compile_results_for_source_map.push(CompileResultForSourceMap {
                        source_index: source_index.get_index(),
                        is_null_entry: true,
                        ..Default::default()
                    });
                }
            } else {
                prev_offset = LineColumnOffset::default();
                // Include this file in the source map
                if options.source_map != config::SourceMapNone && source_index.is_valid() {
                    compile_results_for_source_map.push(CompileResultForSourceMap {
                        source_map_chunk: std::mem::take(&mut print.source_map_chunk),
                        generated_offset: result.generated_offset,
                        source_index: source_index.get_index(),
                        is_null_entry: false,
                    });
                }
            }
            // Note: Collect the metadata pieces before moving the printed CSS into the joiner.
            if options.needs_metafile && source_index.is_valid() {
                inputs.push((source_index.get_index(), vec![self.break_output_into_pieces(&print.css)]));
            }
            j.add_bytes(std::mem::take(&mut print.css));
        }
        // Make sure the file ends with a newline
        j.ensure_newline_at_end();
        let slash_tag: &[u8] = if options.unsupported_css_features.has(compat::INLINE_STYLE) { b"" } else { b"/style" };
        let external = self.maybe_append_legal_comments(options.legal_comments, legal_comment_list, &mut j, slash_tag);
        if !options.css_footer.is_empty() {
            j.add_bytes(options.css_footer.as_bytes());
            j.add_string("\n");
        }

        // The CSS contents are done now that the source map comment is in
        let output = self.break_joiner_into_pieces(j);
        timer.end("Join CSS files");
        if options.source_map != config::SourceMapNone {
            timer.begin("Generate source map");
            let can_have_shifts = !output.pieces.is_empty();
            chunk.output_source_map = self.generate_source_map_for_chunk(
                &compile_results_for_source_map,
                &chunk_abs_dir,
                &data_for_source_maps,
                can_have_shifts,
            );
            timer.end("Generate source map");
        }
        chunk.external_legal_comments = external;
        chunk.intermediate_output = output;

        // End the metadata lazily. The final output size is not known until the
        // final import paths are substituted into the output pieces generated below.
        // Note: The caller owns the deferred metadata and schedules the isolated
        // hash once the chunk is complete.
        let metadata = options.needs_metafile.then_some(ChunkMetadata {
            prefix: j_meta,
            inputs,
            has_results: !compile_results.is_empty(),
        });
        if let Some(name) = &time_name {
            timer.end(name);
            self.timer.join(&timer);
        }
        metadata
    }
}

fn wrap_rules_with_conditions<'a>(
    alloc: Alloc<'a>,
    mut rules: arena::Vec<'a, Rule<'a>>,
    mut import_records: Vec<ast::ImportRecord>,
    conditions: &[ImportConditions<'a>],
    condition_import_records: &[ast::ImportRecord],
) -> (arena::Vec<'a, Rule<'a>>, Vec<ast::ImportRecord>) {
    for item in conditions.iter().rev() {
        // Generate "@layer" wrappers. Note that empty "@layer" rules still have
        // a side effect (they set the layer order) so they cannot be removed.
        for t in &item.layers {
            let body = if rules.is_empty() {
                if t.children.is_none() {
                    // Omit an empty "@layer {}" entirely
                    continue;
                }
                // Generate "@layer foo;" instead of "@layer foo {}"
                None
            } else {
                Some(rules)
            };
            let mut prelude = alloc.new_vec();
            if let Some(children) = &t.children {
                css_ast::clone_tokens_with_import_records(
                    alloc,
                    children,
                    condition_import_records,
                    &mut prelude,
                    &mut import_records,
                );
            }
            rules = alloc.vec_from_iter([Rule {
                data: R::RKnownAt(alloc.new_box(css_ast::RKnownAt {
                    at_token: b"layer",
                    prelude,
                    rules: body,
                    ..Default::default()
                })),
                ..Default::default()
            }]);
        }

        // Generate "@supports" wrappers. This is not done if the rule block is
        // empty because empty "@supports" rules have no effect.
        if !rules.is_empty() {
            for t in &item.supports {
                let mut prelude = alloc.new_vec();
                // Note: Change the cloned token, leaving the shared input intact.
                css_ast::clone_tokens_with_import_records(
                    alloc,
                    std::slice::from_ref(t),
                    condition_import_records,
                    &mut prelude,
                    &mut import_records,
                );
                prelude[0].kind = css_lexer::TOpenParen;
                prelude[0].text = b"(";
                rules = alloc.vec_from_iter([Rule {
                    data: R::RKnownAt(alloc.new_box(css_ast::RKnownAt {
                        at_token: b"supports",
                        prelude,
                        rules: Some(rules),
                        ..Default::default()
                    })),
                    ..Default::default()
                }]);
            }
        }

        // Generate "@media" wrappers. This is not done if the rule block is
        // empty because empty "@media" rules have no effect.
        if !rules.is_empty() && !item.queries.is_empty() {
            let mut queries = alloc.new_vec();
            css_ast::clone_media_queries_with_import_records(
                alloc,
                &item.queries,
                condition_import_records,
                &mut queries,
                &mut import_records,
            );
            rules = alloc.vec_from_iter([Rule {
                data: R::RAtMedia(alloc.new_box(css_ast::RAtMedia { queries, rules, ..Default::default() })),
                ..Default::default()
            }]);
        }
    }
    (rules, import_records)
}

// Note: Go shallow-copies the cached tree and shares its rules. The Rust
// printer borrows an AST that owns its rules, so clone the filtered rules and their subtrees
// in the linker's arena. Keep all locations and URL indices here, unlike when
// copying conditions between files with clone_*_with_import_records.
fn copy_query<'a>(a: Alloc<'a>, q: &MediaQuery<'a>) -> MediaQuery<'a> {
    let data = match &q.data {
        MQ::None => MQ::None,
        MQ::MQType(x) => MQ::MQType(a.new_box(css_ast::MQType { and_or_null: copy_query(a, &x.and_or_null), ..**x })),
        MQ::MQNot(x) => MQ::MQNot(a.new_box(css_ast::MQNot { inner: copy_query(a, &x.inner) })),
        MQ::MQBinary(x) => MQ::MQBinary(a.new_box(css_ast::MQBinary {
            terms: a.vec_from_iter(x.terms.iter().map(|item| copy_query(a, item))),
            ..**x
        })),
        MQ::MQArbitraryTokens(x) => {
            MQ::MQArbitraryTokens(a.new_box(css_ast::MQArbitraryTokens { tokens: x.tokens.clone_in(a) }))
        }
        MQ::MQPlainOrBoolean(x) => MQ::MQPlainOrBoolean(
            a.new_box(css_ast::MQPlainOrBoolean { value_or_nil: x.value_or_nil.clone_in(a), ..**x }),
        ),
        MQ::MQRange(x) => {
            MQ::MQRange(a.new_box(css_ast::MQRange { before: x.before.clone_in(a), after: x.after.clone_in(a), ..**x }))
        }
    };
    MediaQuery { data, loc: q.loc }
}

fn copy_conditions<'a>(a: Alloc<'a>, item: &ImportConditions<'a>) -> arena::Box<'a, ImportConditions<'a>> {
    a.new_box(ImportConditions {
        layers: item.layers.clone_in(a),
        supports: item.supports.clone_in(a),
        queries: a.vec_from_iter(item.queries.iter().map(|q| copy_query(a, q))),
    })
}

fn copy_rule<'a>(a: Alloc<'a>, rule: &Rule<'a>) -> Rule<'a> {
    let copy_rules = |rules: &[Rule<'a>]| a.vec_from_iter(rules.iter().map(|item| copy_rule(a, item)));
    let data = match &rule.data {
        R::None => R::None,
        R::RAtCharset(x) => R::RAtCharset(a.new_box(css_ast::RAtCharset { ..**x })),
        R::RSelector(x) => R::RSelector(a.new_box(css_ast::RSelector {
            selectors: x.selectors.clone_in(a),
            rules: copy_rules(&x.rules),
            ..**x
        })),
        R::RAtScope(x) => R::RAtScope(a.new_box(css_ast::RAtScope {
            start: x.start.clone_in(a),
            end: x.end.clone_in(a),
            rules: copy_rules(&x.rules),
            ..**x
        })),
        R::RAtImport(x) => R::RAtImport(a.new_box(css_ast::RAtImport {
            import_conditions: x.import_conditions.as_ref().map(|item| copy_conditions(a, item)),
            ..**x
        })),
        R::RAtMedia(x) => R::RAtMedia(a.new_box(css_ast::RAtMedia {
            queries: a.vec_from_iter(x.queries.iter().map(|q| copy_query(a, q))),
            rules: copy_rules(&x.rules),
            ..**x
        })),
        R::RAtKeyframes(x) => R::RAtKeyframes(a.new_box(css_ast::RAtKeyframes {
            blocks: a.vec_from_iter(x.blocks.iter().map(|block| css_ast::KeyframeBlock {
                selectors: a.vec_from_iter(block.selectors.iter().copied()),
                rules: copy_rules(&block.rules),
                ..*block
            })),
            ..**x
        })),
        R::RKnownAt(x) => R::RKnownAt(a.new_box(css_ast::RKnownAt {
            prelude: x.prelude.clone_in(a),
            rules: x.rules.as_deref().map(copy_rules),
            ..**x
        })),
        R::RUnknownAt(x) => R::RUnknownAt(a.new_box(css_ast::RUnknownAt {
            prelude: x.prelude.clone_in(a),
            block: x.block.clone_in(a),
            ..**x
        })),
        R::RQualified(x) => R::RQualified(a.new_box(css_ast::RQualified {
            prelude: x.prelude.clone_in(a),
            rules: copy_rules(&x.rules),
            ..**x
        })),
        R::RDeclaration(x) => R::RDeclaration(a.new_box(css_ast::RDeclaration { value: x.value.clone_in(a), ..**x })),
        R::RBadDeclaration(x) => {
            R::RBadDeclaration(a.new_box(css_ast::RBadDeclaration { tokens: x.tokens.clone_in(a) }))
        }
        R::RComment(x) => R::RComment(a.new_box(css_ast::RComment { ..**x })),
        R::RAtLayer(x) => R::RAtLayer(a.new_box(css_ast::RAtLayer {
            names: a.vec_from_iter(x.names.iter().map(|name| a.vec_from_iter(name.iter().copied()))),
            rules: x.rules.as_deref().map(copy_rules),
            ..**x
        })),
    };
    Rule { data, loc: rule.loc }
}

#[cfg(test)]
#[path = "linker_codegen_css_tests.rs"]
mod tests;
#[cfg(test)]
pub(crate) use tests::check_case;
