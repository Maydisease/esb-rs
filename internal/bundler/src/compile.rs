//! Option defaults and the compile phase of "internal/bundler/bundler.go".

use crate::*;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

pub fn default_extension_to_loader_map() -> HashMap<String, config::Loader> {
    HashMap::from([
        (String::new(), config::LoaderJS), // This represents files without an extension
        (".js".into(), config::LoaderJS),
        (".mjs".into(), config::LoaderJS),
        (".cjs".into(), config::LoaderJS),
        (".jsx".into(), config::LoaderJSX),
        (".ts".into(), config::LoaderTS),
        (".cts".into(), config::LoaderTSNoAmbiguousLessThan),
        (".mts".into(), config::LoaderTSNoAmbiguousLessThan),
        (".tsx".into(), config::LoaderTSX),
        (".css".into(), config::LoaderCSS),
        (".module.css".into(), config::LoaderLocalCSS),
        (".json".into(), config::LoaderJSON),
        (".txt".into(), config::LoaderText),
    ])
}

pub fn apply_option_defaults(options: &mut config::Options<'_>) {
    // Note: config::Options represents a nil Go map with an empty HashMap.
    if options.extension_to_loader.is_empty() {
        options.extension_to_loader = default_extension_to_loader_map();
    }
    if options.output_extension_js.is_empty() {
        options.output_extension_js = ".js".into();
    }
    if options.output_extension_css.is_empty() {
        options.output_extension_css = ".css".into();
    }

    // Configure default path templates
    if options.entry_path_template.is_empty() {
        options.entry_path_template = vec![
            config::PathTemplate { data: "./".into(), placeholder: config::DirPlaceholder },
            config::PathTemplate { data: "/".into(), placeholder: config::NamePlaceholder },
        ];
    }
    if options.chunk_path_template.is_empty() {
        options.chunk_path_template = vec![
            config::PathTemplate { data: "./".into(), placeholder: config::NamePlaceholder },
            config::PathTemplate { data: "-".into(), placeholder: config::HashPlaceholder },
        ];
    }
    if options.asset_path_template.is_empty() {
        options.asset_path_template = vec![
            config::PathTemplate { data: "./".into(), placeholder: config::NamePlaceholder },
            config::PathTemplate { data: "-".into(), placeholder: config::HashPlaceholder },
        ];
    }

    options.profiler_names = !options.minify_identifiers;

    // Automatically fix invalid configurations of unsupported features
    fix_invalid_unsupported_js_feature_overrides(
        options,
        compat::ASYNC_AWAIT,
        compat::ASYNC_GENERATOR | compat::FOR_AWAIT | compat::TOP_LEVEL_AWAIT,
    );
    fix_invalid_unsupported_js_feature_overrides(options, compat::GENERATOR, compat::ASYNC_GENERATOR);
    fix_invalid_unsupported_js_feature_overrides(
        options,
        compat::OBJECT_ACCESSORS,
        compat::CLASS_PRIVATE_ACCESSOR | compat::CLASS_PRIVATE_STATIC_ACCESSOR,
    );
    fix_invalid_unsupported_js_feature_overrides(options, compat::CLASS_FIELD, compat::CLASS_PRIVATE_FIELD);
    fix_invalid_unsupported_js_feature_overrides(
        options,
        compat::CLASS_STATIC_FIELD,
        compat::CLASS_PRIVATE_STATIC_FIELD,
    );
    fix_invalid_unsupported_js_feature_overrides(
        options,
        compat::CLASS,
        compat::CLASS_FIELD
            | compat::CLASS_PRIVATE_ACCESSOR
            | compat::CLASS_PRIVATE_BRAND_CHECK
            | compat::CLASS_PRIVATE_FIELD
            | compat::CLASS_PRIVATE_METHOD
            | compat::CLASS_PRIVATE_STATIC_ACCESSOR
            | compat::CLASS_PRIVATE_STATIC_FIELD
            | compat::CLASS_PRIVATE_STATIC_METHOD
            | compat::CLASS_STATIC_BLOCKS
            | compat::CLASS_STATIC_FIELD,
    );

    // If we're not building for the browser, automatically disable support for
    // inline </script> and </style> tags if there aren't currently any overrides
    if options.platform != config::PlatformBrowser {
        if !options.unsupported_js_feature_overrides_mask.has(compat::INLINE_SCRIPT) {
            options.unsupported_js_features |= compat::INLINE_SCRIPT;
        }
        if !options.unsupported_css_feature_overrides_mask.has(compat::INLINE_STYLE) {
            options.unsupported_css_features |= compat::INLINE_STYLE;
        }
    }
}

pub fn fix_invalid_unsupported_js_feature_overrides(
    options: &mut config::Options<'_>,
    implies: compat::JSFeature,
    implied: compat::JSFeature,
) {
    // If this feature is unsupported, that implies that the other features must also be unsupported
    if options.unsupported_js_feature_overrides.has(implies) {
        options.unsupported_js_features |= implied;
        options.unsupported_js_feature_overrides |= implied;
        options.unsupported_js_feature_overrides_mask |= implied;
    }
}

/// Note: Go's graph.JSRepr stores TLA flags directly. The Rust graph
/// splits immutable inputs from per-link metadata, so keep the flags next
/// to the input slice until the linker creates its mutable graph.
pub struct LinkerInputFiles {
    files: Vec<graph::InputFile>,
    pub is_async_or_has_async_dependency: Vec<bool>,
}

impl std::ops::Deref for LinkerInputFiles {
    type Target = [graph::InputFile];

    fn deref(&self) -> &Self::Target {
        &self.files
    }
}

impl LinkerInputFiles {
    /// Use this in the linker in place of calling graph::clone_linker_graph
    /// directly. Each link gets its own copy of the scanner's async flags.
    pub fn clone_linker_graph(
        &self,
        reachable_files: Vec<u32>,
        entry_points: &[graph::EntryPoint],
        code_splitting: bool,
    ) -> graph::LinkerGraph<'_> {
        let mut graph = graph::clone_linker_graph(self, reachable_files, entry_points, code_splitting);
        for (file, &flag) in graph.files.iter_mut().zip(&self.is_async_or_has_async_dependency) {
            if let graph::LinkerRepr::JS(js) = &mut file.repr {
                js.meta.is_async_or_has_async_dependency = flag;
            }
        }
        graph
    }
}

pub type Linker<'cb> = dyn FnMut(
        &mut config::Options<'_>,
        &mut helpers::Timer,
        logger::Log,
        Arc<dyn fs::FS>,
        &resolver::Resolver,
        &LinkerInputFiles,
        &[graph::EntryPoint],
        &str,
        &[u32],
        &(dyn Fn() -> Arc<[DataForSourceMap]> + Send + Sync),
    ) -> Vec<graph::OutputFile>
    + 'cb;

impl Bundle<'_> {
    pub fn compile(
        &self,
        log: logger::Log,
        timer: &mut helpers::Timer,
        mut mangle_cache: Option<&mut config::MangleCache>,
        link: &mut Linker<'_>,
    ) -> (Vec<graph::OutputFile>, String) {
        timer.begin("Compile phase");

        if config::CancelFlag::did_cancel(self.options.cancel_flag.as_deref()) {
            timer.end("Compile phase");
            return (Vec::new(), String::new());
        }

        let mut options = clone_options(&self.options);

        // In most cases we don't need synchronized access to the mangle cache
        // Note: The callback lives in an Arc and can outlive this stack frame.
        // Transfer the caller's map into the callback and take it back after linking.
        let caches = Arc::new(Mutex::new((mangle_cache.as_deref_mut().map(std::mem::take), HashMap::new())));
        let shared = caches.clone();
        options.exclusive_mangle_cache_update = Some(Arc::new(move |cb| {
            let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
            let (cache, css_used_local_names) = &mut *state;
            cb(cache.as_mut(), css_used_local_names);
        }));

        let files = LinkerInputFiles {
            files: self.files.iter().map(|file| file.input_file.clone()).collect(),
            is_async_or_has_async_dependency: self
                .files
                .iter()
                .map(|file| file.is_async_or_has_async_dependency)
                .collect(),
        };

        // Get the base path from the options or choose the lowest common ancestor of all entry points
        let all_reachable_files = find_reachable_files(&files, &self.entry_points);

        // Compute source map data in parallel with linking
        timer.begin("Spawn source map tasks");
        let data_for_source_maps = self.compute_data_for_source_maps_in_parallel(&options, &all_reachable_files);
        timer.end("Spawn source map tasks");

        let mut result_groups = Vec::new();
        if options.code_splitting || self.entry_points.len() == 1 {
            // If code splitting is enabled or if there's only one entry point, link all entry points together
            result_groups.push(link(
                &mut options,
                timer,
                log.clone(),
                self.fs.clone(),
                &self.res,
                &files,
                &self.entry_points,
                &self.unique_key_prefix,
                &all_reachable_files,
                &*data_for_source_maps,
            ));
        } else {
            // Otherwise, link each entry point with the runtime file separately
            // Note: The linker may be a stateful FnMut. Call it synchronously to
            // serialize all accesses to the mangle cache in entry point order for determinism.
            for entry_point in &self.entry_points {
                let entry_points = std::slice::from_ref(entry_point);
                let mut forked = timer.fork();

                // Each goroutine needs a separate options object
                let mut options_clone = clone_options(&options);
                result_groups.push(link(
                    &mut options_clone,
                    &mut forked,
                    log.clone(),
                    self.fs.clone(),
                    &self.res,
                    &files,
                    entry_points,
                    &self.unique_key_prefix,
                    &find_reachable_files(&files, entry_points),
                    &*data_for_source_maps,
                ));
                timer.join(&forked);
            }
        }
        if let Some(cache) = mangle_cache {
            *cache = caches.lock().unwrap_or_else(|p| p.into_inner()).0.take().unwrap();
        }

        // Join the results in entry point order for determinism
        let mut output_files: Vec<_> = result_groups.into_iter().flatten().collect();

        // Also generate the metadata file if necessary
        let mut metafile_json = String::new();
        if options.needs_metafile {
            timer.begin("Generate metadata JSON");
            metafile_json = self.generate_metadata_json(&output_files, &all_reachable_files, &options);
            timer.end("Generate metadata JSON");
        }

        if !options.write_to_stdout {
            // Make sure an output file never overwrites an input file
            if !options.allow_overwrite {
                let mut source_abs_paths = HashMap::new();
                for &source_index in &all_reachable_files {
                    let key_path = &self.files[source_index as usize].input_file.source.key_path;
                    if key_path.namespace == "file" {
                        let abs_path_key = canonical_file_system_path_for_windows(&key_path.text);
                        source_abs_paths.insert(abs_path_key, source_index);
                    }
                }
                for output_file in &output_files {
                    let abs_path_key = canonical_file_system_path_for_windows(&output_file.abs_path);
                    if let Some(&source_index) = source_abs_paths.get(&abs_path_key) {
                        let hint = match logger::api() {
                            logger::APIKind::CLIAPI => " (use \"--allow-overwrite\" to allow this)",
                            logger::APIKind::JSAPI => " (use \"allowOverwrite: true\" to allow this)",
                            logger::APIKind::GoAPI => " (use \"AllowOverwrite: true\" to allow this)",
                        };
                        let path = self.files[source_index as usize]
                            .input_file
                            .source
                            .pretty_paths
                            .select(options.log_path_style);
                        log.add_error(
                            None,
                            logger::Range::default(),
                            format!(
                                "Refusing to overwrite input file {}{hint}",
                                go_std::strconv::quote(path.as_bytes())
                            ),
                        );
                    }
                }
            }

            // Make sure an output file never overwrites another output file. This
            // is almost certainly unintentional and would otherwise happen silently.
            //
            // Make an exception for files that have identical contents. In that case
            // the duplicate is just silently filtered out. This can happen with the
            // "file" loader, for example.
            let mut output_file_map = HashMap::<_, usize>::new();
            let mut end = 0;
            for i in 0..output_files.len() {
                let output_file = &output_files[i];
                let abs_path_key = canonical_file_system_path_for_windows(&output_file.abs_path);

                // If this isn't a duplicate, keep the output file
                let Some(&existing_index) = output_file_map.get(&abs_path_key) else {
                    output_file_map.insert(abs_path_key, end);
                    output_files.swap(end, i);
                    end += 1;
                    continue;
                };

                // If the names and contents are both the same, only keep the first one.
                // We only do this for assets, not for code, as two identical code files
                // need unique identity as they might need to have their own separate
                // copies of internal state. See https://github.com/evanw/esbuild/issues/4411
                let existing_file = &output_files[existing_index];
                if existing_file.can_be_merged
                    && output_file.can_be_merged
                    && existing_file.contents == output_file.contents
                {
                    continue;
                }

                // Otherwise, generate an error
                let rel_path = self.fs.rel(self.fs.cwd(), &output_file.abs_path);
                let output_path = rel_path.as_deref().unwrap_or(&output_file.abs_path);
                let output_path = go_std::utf8::to_string_like_go(output_path).replace('\\', "/");
                log.add_error(
                    None,
                    logger::Range::default(),
                    format!("Two output files share the same path but have different contents: {output_path}"),
                );
            }
            output_files.truncate(end);
        }

        timer.end("Compile phase");
        (output_files, metafile_json)
    }
}

// Find all files reachable from all entry points. This order should be
// deterministic given that the entry point order is deterministic, since the
// returned order is the postorder of the graph traversal and import record
// order within a given file is deterministic.
pub fn find_reachable_files(files: &[graph::InputFile], entry_points: &[graph::EntryPoint]) -> Vec<u32> {
    let mut visited = HashSet::new();
    let mut order = Vec::new();

    // Include this file and all files it imports
    // Note: Rust has a fixed stack. Push children in reverse order and record
    // a return to the parent to preserve Go's recursive DFS even for deep graphs.
    let mut stack = Vec::new();
    let mut visit = |source_index| {
        stack.push((source_index, false));
        while let Some((source_index, returning)) = stack.pop() {
            if returning {
                // Each file must come after its dependencies
                order.push(source_index);
            } else if visited.insert(source_index) {
                stack.push((source_index, true));
                let file = &files[source_index as usize];
                if let Some(records) = file.repr.import_records() {
                    for record in records.iter().rev() {
                        if record.source_index.is_valid() {
                            stack.push((record.source_index.get_index(), false));
                        } else if record.copy_source_index.is_valid() {
                            stack.push((record.copy_source_index.get_index(), false));
                        }
                    }
                }
                if let graph::InputFileRepr::JS(repr) = &file.repr {
                    if repr.css_source_index.is_valid() {
                        stack.push((repr.css_source_index.get_index(), false));
                    }
                }
            }
        }
    };

    // The runtime is always included in case it's needed
    visit(runtime::SOURCE_INDEX);

    // Include all files reachable from any entry point
    for entry_point in entry_points {
        visit(entry_point.source_index);
    }

    order
}

impl Bundle<'_> {
    // This is done in parallel with linking because linking is a mostly serial
    // phase and there are extra resources for parallelism. This could also be done
    // during parsing but that would slow down parsing and delay the start of the
    // linking phase, which then delays the whole bundling process.
    //
    // However, doing this during parsing would allow it to be cached along with
    // the parsed ASTs which would then speed up incremental builds. In the future
    // it could be good to optionally have this be computed during the parsing
    // phase when incremental builds are active but otherwise still have it be
    // computed during linking for optimal speed during non-incremental builds.
    fn compute_data_for_source_maps_in_parallel(
        &self,
        options: &config::Options<'_>,
        reachable_files: &[u32],
    ) -> Box<dyn Fn() -> Arc<[DataForSourceMap]> + Send + Sync> {
        if options.source_map == config::SourceMapNone {
            return Box::new(|| Arc::from([]));
        }

        let mut tasks = Vec::new();
        for &source_index in reachable_files {
            let f = &self.files[source_index as usize].input_file;
            if f.loader.can_have_source_map() {
                let approximate_line_count = match &f.repr {
                    graph::InputFileRepr::JS(repr) => repr.ast.get().approximate_line_count,
                    graph::InputFileRepr::CSS(repr) => repr.ast.get().approximate_line_count,
                    _ => 0,
                };
                tasks.push((source_index, f.source.clone(), f.input_source_map.clone(), approximate_line_count));
            }
        }

        let file_count = self.files.len();
        let ascii_only = options.ascii_only;
        let exclude_sources_content = options.exclude_sources_content;
        let compute_one = move |source: &logger::Source,
                                sm: Option<&sourcemap::SourceMap>,
                                approximate_line_count: i32|
              -> DataForSourceMap {
            let mut result = DataForSourceMap {
                line_offset_tables: sourcemap::generate_line_offset_tables(&source.contents, approximate_line_count),
                quoted_contents: Vec::new(),
            };
            if !exclude_sources_content {
                if let Some(sm) = sm {
                    // Complex case: nested source map
                    result.quoted_contents = Vec::with_capacity(sm.sources.len());
                    for i in 0..sm.sources.len() {
                        // Missing contents become a "null" literal
                        let mut quoted_contents = None;
                        if let Some(value) = sm.sources_content.get(i) {
                            if !value.quoted.is_empty() && (!ascii_only || !is_ascii_only(&value.quoted)) {
                                // Just use the value directly from the input file
                                quoted_contents = Some(value.quoted.clone());
                            } else if let Some(value) = &value.value {
                                // Re-quote non-ASCII values if output is ASCII-only.
                                // Also quote values that haven't been quoted yet
                                // (happens when the entire "sourcesContent" array is
                                // absent and the source has been found on the file
                                // system using the "sources" array).
                                quoted_contents =
                                    Some(helpers::quote_for_json(&helpers::utf16_to_string(value), ascii_only));
                            }
                        }
                        result.quoted_contents.push(quoted_contents.unwrap_or_else(|| b"null".to_vec()));
                    }
                } else {
                    // Simple case: no nested source map
                    result.quoted_contents = vec![helpers::quote_for_json(&source.contents, ascii_only)];
                }
            }
            result
        };

        let compute = move || -> Arc<[DataForSourceMap]> {
            let mut results = Vec::with_capacity(file_count);
            results.resize_with(file_count, DataForSourceMap::default);
            #[cfg(not(target_arch = "wasm32"))]
            if tasks.len() > 1 {
                let workers = std::thread::available_parallelism().map_or(1, usize::from).min(tasks.len());
                if workers > 1 {
                    let step = tasks.len().div_ceil(workers);
                    let computed: Vec<Vec<(u32, DataForSourceMap)>> = std::thread::scope(|scope| {
                        let handles: Vec<_> = tasks
                            .chunks(step)
                            .map(|chunk| {
                                scope.spawn(|| {
                                    chunk
                                        .iter()
                                        .map(|(source_index, source, sm, approximate_line_count)| {
                                            (*source_index, compute_one(source, sm.as_deref(), *approximate_line_count))
                                        })
                                        .collect::<Vec<_>>()
                                })
                            })
                            .collect();
                        handles.into_iter().map(|h| h.join().unwrap()).collect()
                    });
                    for group in computed {
                        for (source_index, data) in group {
                            results[source_index as usize] = data;
                        }
                    }
                    return results.into();
                }
            }
            for (source_index, source, sm, approximate_line_count) in tasks {
                results[source_index as usize] = compute_one(&source, sm.as_deref(), approximate_line_count);
            }
            results.into()
        };

        // Note: Use one background worker in parallel with linking instead of a
        // native OS thread per input file. Wasm computes the same data synchronously.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let worker = std::thread::spawn(compute);
            let results = LazyLock::new(move || worker.join().unwrap());
            Box::new(move || Arc::clone(&results))
        }
        #[cfg(target_arch = "wasm32")]
        {
            let results = compute();
            Box::new(move || Arc::clone(&results))
        }
    }

    fn generate_metadata_json(
        &self,
        results: &[graph::OutputFile],
        all_reachable_files: &[u32],
        options: &config::Options<'_>,
    ) -> String {
        let mut sb = Vec::new();
        let format = options.metafile_format;
        sb.extend_from_slice(&format.maybe_remove_whitespace(b"{\n  \"inputs\": {"));

        // Write inputs
        let mut is_first = true;
        for &source_index in all_reachable_files {
            let file = &self.files[source_index as usize];
            if file.input_file.omit_from_source_maps_and_metafile {
                continue;
            }
            if !file.json_metadata_chunk.is_empty() {
                if is_first {
                    is_first = false;
                    sb.extend_from_slice(&format.maybe_remove_whitespace(b"\n    "));
                } else {
                    sb.extend_from_slice(&format.maybe_remove_whitespace(b",\n    "));
                }
                sb.extend_from_slice(file.json_metadata_chunk.as_bytes());
            }
        }

        sb.extend_from_slice(&format.maybe_remove_whitespace(b"\n  },\n  \"outputs\": {"));

        // Write outputs
        is_first = true;
        let mut path_map = HashSet::new();
        for result in results {
            if !result.json_metadata_chunk.is_empty() {
                let pretty_paths = resolver::make_pretty_paths(
                    self.fs.as_ref(),
                    &logger::Path { text: result.abs_path.clone(), namespace: "file".into(), ..Default::default() },
                );
                let path = pretty_paths.select(self.options.metafile_path_style);
                if !path_map.insert(path.to_owned()) {
                    // Don't write out the same path twice (can happen with the "file" loader)
                    continue;
                }
                if is_first {
                    is_first = false;
                    sb.extend_from_slice(&format.maybe_remove_whitespace(b"\n    "));
                } else {
                    sb.extend_from_slice(&format.maybe_remove_whitespace(b",\n    "));
                }
                sb.extend_from_slice(&helpers::quote_for_json(path.as_bytes(), options.ascii_only));
                sb.extend_from_slice(&format.maybe_remove_whitespace(b": "));
                sb.extend_from_slice(result.json_metadata_chunk.as_bytes());
            }
        }

        sb.extend_from_slice(&format.maybe_remove_whitespace(b"\n  }\n}"));
        sb.push(b'\n');
        String::from_utf8(sb).unwrap()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct RuntimeCacheKey {
    unsupported_js_features: compat::JSFeature,
    minify_syntax: bool,
    minify_identifiers: bool,
}

#[derive(Default)]
struct RuntimeCache {
    ast_map: Mutex<HashMap<RuntimeCacheKey, Arc<arena::Frozen<cache::CachedJS>>>>,
}

static GLOBAL_RUNTIME_CACHE: LazyLock<RuntimeCache> = LazyLock::new(RuntimeCache::default);

pub(super) fn parse_runtime(
    options: &config::Options<'_>,
) -> (Arc<logger::Source>, Arc<arena::Frozen<cache::CachedJS>>, bool) {
    GLOBAL_RUNTIME_CACHE.parse_runtime(options)
}

impl RuntimeCache {
    fn parse_runtime(
        &self,
        options: &config::Options<'_>,
    ) -> (Arc<logger::Source>, Arc<arena::Frozen<cache::CachedJS>>, bool) {
        let key = RuntimeCacheKey {
            // All configuration options that the runtime code depends on must go here
            unsupported_js_features: options.unsupported_js_features,
            minify_syntax: options.minify_syntax,
            minify_identifiers: options.minify_identifiers,
        };

        // Determine which source to use
        let source = Arc::new(runtime::source(key.unsupported_js_features));

        // Cache hit?
        let cached = self.ast_map.lock().unwrap_or_else(|p| p.into_inner()).get(&key).cloned();
        if let Some(ast) = cached {
            return (source, ast, true);
        }

        // Cache miss
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let runtime_options = config::Options {
            // These configuration options must only depend on the key
            unsupported_js_features: key.unsupported_js_features,
            minify_syntax: key.minify_syntax,
            minify_identifiers: key.minify_identifiers,

            // Always do tree shaking for the runtime because we never want to
            // include unnecessary runtime code
            tree_shaking: true,
            ..Default::default()
        };
        let mut ok = false;
        let runtime_ast = Arc::new(arena::Frozen::<cache::CachedJS>::new_with(source.clone(), |alloc, source| {
            let opts = js_parser::options_from_config(&runtime_options).clone_in_with(alloc, &[], &[]);
            let (tree, parsed_ok) = js_parser::parse(alloc, log.clone(), source, opts);
            ok = parsed_ok;
            tree
        }));
        if log.has_errors() {
            let mut msgs = String::from("Internal error: failed to parse runtime:\n");
            let output_options = logger::OutputOptions { include_source: true, ..Default::default() };
            for msg in log.done() {
                msgs.push_str(&msg.string(&output_options, logger::TerminalInfo::default()));
            }
            msgs.pop();
            panic!("{msgs}");
        }

        // Cache for next time
        if ok {
            self.ast_map.lock().unwrap_or_else(|p| p.into_inner()).insert(key, runtime_ast.clone());
        }
        (source, runtime_ast, ok)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(entry_count: u32) -> (Bundle<'static>, logger::Log) {
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/src");
        let mut options = config::Options::default();
        apply_option_defaults(&mut options);
        let res = resolver::new_resolver(
            config::BuildCall,
            fs.clone(),
            log.clone(),
            Arc::new(cache::make_cache_set()),
            &mut options,
        );
        let mut files = vec![ScannerFile::default()];
        let mut entry_points = Vec::new();
        for index in 1..=entry_count {
            let key_path = logger::Path {
                text: format!("/src/{index}.js").into_bytes(),
                namespace: "file".into(),
                ..Default::default()
            };
            let source = Arc::new(logger::Source {
                index,
                pretty_paths: resolver::make_pretty_paths(fs.as_ref(), &key_path),
                key_path,
                contents: "a\né".into(),
                ..Default::default()
            });
            files.push(ScannerFile {
                input_file: graph::InputFile { source, loader: config::LoaderJS, ..Default::default() },
                ..Default::default()
            });
            entry_points.push(graph::EntryPoint { source_index: index, ..Default::default() });
        }
        (Bundle { unique_key_prefix: String::new(), fs, res: Arc::new(res), files, entry_points, options }, log)
    }

    fn output(path: &[u8], contents: &[u8], can_be_merged: bool) -> graph::OutputFile {
        graph::OutputFile {
            abs_path: path.into(),
            contents: contents.into(),
            can_be_merged,
            json_metadata_chunk: "{}".into(),
            ..Default::default()
        }
    }

    #[test]
    fn merge_and_overwrite() {
        for (first, second, same) in
            [(false, false, true), (true, false, true), (false, true, true), (true, true, true), (true, true, false)]
        {
            let (mut b, log) = bundle(1);
            b.options.needs_metafile = true;
            b.options.metafile_format = config::MinifiedMetafile;
            let (files, meta) =
                b.compile(log.clone(), &mut helpers::Timer::default(), None, &mut |_, _, _, _, _, _, _, _, _, _| {
                    vec![
                        output(b"/src/a", b"1", first),
                        output(b"/src/a", if same { b"1" } else { b"2" }, second),
                        output(b"/src/1.JS", b"3", false),
                    ]
                });
            assert_eq!(files.len(), 2);
            assert_eq!(files[0].contents, b"1");
            assert_eq!(files[1].contents, b"3");
            assert_eq!(meta, "{\"inputs\":{},\"outputs\":{\"a\":{},\"1.JS\":{}}}\n");
            let msgs = log.done();
            assert_eq!(msgs.len(), if first && second && same { 1 } else { 2 });
            assert!(msgs.iter().any(|m| m.data.text
                == "Refusing to overwrite input file \"1.js\" (use \"AllowOverwrite: true\" to allow this)"));
            if msgs.len() == 2 {
                assert!(msgs
                    .iter()
                    .any(|m| m.data.text == "Two output files share the same path but have different contents: a"));
            }
        }

        for stdout in [false, true] {
            let (mut b, log) = bundle(1);
            b.options.write_to_stdout = stdout;
            b.options.allow_overwrite = !stdout;
            let (files, _) =
                b.compile(log.clone(), &mut helpers::Timer::default(), None, &mut |_, _, _, _, _, _, _, _, _, _| {
                    vec![output(b"/src/1.js", b"1", true), output(b"/src/1.js", b"1", true)]
                });
            assert_eq!(files.len(), if stdout { 2 } else { 1 });
            assert!(log.done().is_empty());
        }
    }

    #[test]
    fn mangle_cache_and_entry_order() {
        for entry_count in 0..=2 {
            for code_splitting in [false, true] {
                let (mut b, log) = bundle(entry_count);
                b.options.code_splitting = code_splitting;
                let mut cache = HashMap::from([(b"reserved".to_vec(), None)]);
                let mut calls = 0;
                let (files, _) = b.compile(
                    log.clone(),
                    &mut helpers::Timer::new(),
                    Some(&mut cache),
                    &mut |options, _, _, _, _, _, entries, _, reachable, maps| {
                        assert!(maps().is_empty());
                        assert_eq!(reachable[0], runtime::SOURCE_INDEX);
                        assert_eq!(entries.len(), if code_splitting { entry_count as usize } else { 1 });
                        assert_eq!(reachable.len(), entries.len() + 1);
                        assert_eq!(options.output_extension_js, ".js");
                        options.output_extension_js = ".changed".into();
                        let mut out = Vec::new();
                        for entry in entries {
                            assert_eq!(entry.source_index, calls + 1);
                            options.exclusive_mangle_cache_update.as_ref().unwrap()(&mut |mangle, css| {
                                let mangle = mangle.unwrap();
                                assert_eq!(mangle.len(), calls as usize + 1);
                                assert_eq!(css.len(), calls as usize);
                                let key = vec![entry.source_index as u8];
                                mangle.insert(key.clone(), Some(key.clone()));
                                css.insert(key, true);
                            });
                            calls += 1;
                            out.push(output(&[b'0' + calls as u8], &[calls as u8], false));
                        }
                        out
                    },
                );
                assert_eq!(calls, entry_count);
                assert_eq!(cache.len(), entry_count as usize + 1);
                assert_eq!(files.len(), entry_count as usize);
                for (i, file) in files.iter().enumerate() {
                    assert_eq!(file.contents, [i as u8 + 1]);
                }
                assert!(log.done().is_empty());
            }
        }
    }

    #[test]
    fn cancelled_compile_does_not_link() {
        let (mut b, log) = bundle(1);
        let cancel = Arc::new(config::CancelFlag::default());
        cancel.cancel();
        b.options.cancel_flag = Some(cancel);
        let (files, meta) =
            b.compile(log, &mut helpers::Timer::new(), None, &mut |_, _, _, _, _, _, _, _, _, _| panic!("cancelled"));
        assert!(files.is_empty() && meta.is_empty());
    }

    #[test]
    fn runtime_against_go() {
        let cache = RuntimeCache::default();
        let mut count = 0;
        for line in include_str!("../tests/golden/bundler.tsv").lines().filter(|s| s.starts_with("options-runtime\t")) {
            let p: Vec<_> = line.split('\t').collect();
            let flags: u8 = p[1].parse().unwrap();
            let options = config::Options {
                minify_syntax: flags & 1 != 0,
                minify_identifiers: flags & 2 != 0,
                unsupported_js_features: compat::JSFeature(p[2].parse().unwrap()),
                ..Default::default()
            };
            let (source, ast, ok) = cache.parse_runtime(&options);
            assert_eq!(ok.to_string(), p[3], "{line}");
            assert_eq!(format!("{:x}", xxhash::sum64(&source.contents)), p[4], "{line}");
            let tree = js_ast_text::dump(ast.get());
            assert_eq!(format!("{:x}", xxhash::sum64(tree.as_bytes())), p[5], "{line}");
            count += 1;
        }
        assert_eq!(count, 64);
    }

    #[test]
    fn runtime_cache_keys() {
        let cache = RuntimeCache::default();
        let mut seen = Vec::new();
        for flags in 0..8 {
            let mut options = config::Options {
                minify_syntax: flags & 1 != 0,
                minify_identifiers: flags & 2 != 0,
                unsupported_js_features: if flags & 4 != 0 { compat::FOR_OF } else { compat::JSFeature::default() },
                ..Default::default()
            };
            let (source, ast, ok) = cache.parse_runtime(&options);
            assert!(ok);
            assert_eq!(source.index, runtime::SOURCE_INDEX);
            assert!(!seen.iter().any(|previous| Arc::ptr_eq(previous, &ast)));
            options.ascii_only = true;
            options.minify_whitespace = true;
            let (source_again, cached, ok) = cache.parse_runtime(&options);
            assert!(ok);
            assert_eq!(source_again, source);
            assert!(Arc::ptr_eq(&cached, &ast));
            seen.push(ast);
        }
    }

    #[test]
    fn source_map_quoting() {
        let (mut b, _) = bundle(2);
        b.options.source_map = config::SourceMapInline;
        b.files[1].input_file.input_source_map = Some(Arc::new(sourcemap::SourceMap {
            sources: vec![String::new(); 5],
            sources_content: vec![
                sourcemap::SourceContent { quoted: "\"é\"".into(), value: Some(vec![0xe9]) },
                sourcemap::SourceContent { quoted: br#""\u0061""#.to_vec(), value: Some(vec![0x61]) },
                sourcemap::SourceContent { quoted: vec![], value: Some(vec![]) },
                sourcemap::SourceContent::default(),
            ],
            ..Default::default()
        }));
        for ascii_only in [false, true] {
            b.options.ascii_only = ascii_only;
            let maps = b.compute_data_for_source_maps_in_parallel(&b.options, &[0, 1, 2]);
            let results = maps();
            assert!(Arc::ptr_eq(&results, &maps()));
            assert!(results[0].line_offset_tables.is_empty());
            assert_eq!(results[1].line_offset_tables.len(), 2);
            let ascii = if ascii_only { "\"a\"" } else { r#""\u0061""# };
            // The input is kept verbatim for non-ASCII quoted text, even in ASCII mode.
            assert_eq!(results[1].quoted_contents, ["\"é\"", ascii, "\"\"", "null", "null"].map(str::as_bytes));
            assert_eq!(
                results[2].quoted_contents,
                [if ascii_only { r#""a\n\u00E9""# } else { "\"a\\né\"" }.as_bytes()]
            );
        }
        b.options.exclude_sources_content = true;
        let results = b.compute_data_for_source_maps_in_parallel(&b.options, &[1])();
        assert!(results[1].quoted_contents.is_empty());
        assert!(!results[1].line_offset_tables.is_empty());
        assert!(results[2].line_offset_tables.is_empty());
    }
}
