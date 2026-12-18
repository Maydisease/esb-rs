//! Scan phase of "internal/bundler/bundler.go".

use crate::*;
use go_std::strconv::quote;
use go_std::utf8::{decode_rune, to_string_like_go};
use logger::{Path, PrettyPaths, Range, Source};

fn generate_unique_key_prefix() -> String {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::atomic::{AtomicUsize, Ordering};
    // Note: Go's math/rand.Read is infallible. Use the standard library's
    // randomly seeded hashes and include a counter for targets without entropy.
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let state = RandomState::new();
    let mut data = [0u8; 12];
    data[..8].copy_from_slice(&state.hash_one((n, 0u8)).to_le_bytes());
    data[8..].copy_from_slice(&state.hash_one((n, 1u8)).to_le_bytes()[..4]);

    // This is 16 bytes and shouldn't generate escape characters when put into strings
    go_std::base64::std_encode_to_string(&data).replace('+', "-").replace('/', "_")
}

// This creates a bundle by scanning over the whole module graph starting from
// the entry points until all modules are reached. Each module has some number
// of import paths which are resolved to module identifiers (i.e. "onResolve"
// in the plugin API). Each unique module identifier is loaded once (i.e.
// "onLoad" in the plugin API).
pub fn scan_bundle<'a>(
    call: config::APICall,
    log: logger::Log,
    fs: Arc<dyn fs::FS>,
    caches: Arc<cache::CacheSet>,
    entry_points: &[EntryPoint],
    options: config::Options<'a>,
    timer: &mut helpers::Timer,
) -> Bundle<'a> {
    // Note: Native plugins may wait for another file's onLoad or onResolve.
    // Dispatch such parses with unbounded scoped threads so mutually dependent
    // hooks cannot deadlock, while joining workers on cancellation.
    // Without hooks, parse files in parallel using a lazy bounded worker pool
    // (capped at available_parallelism) so multi-file builds scale across cores
    // without spawning one OS thread per file.
    #[cfg(not(target_arch = "wasm32"))]
    if options.plugins.iter().any(|p| !p.on_load.is_empty() || !p.on_resolve.is_empty()) {
        return std::thread::scope(|scope| {
            scan_with_dispatch(
                call,
                log,
                fs,
                caches,
                entry_points,
                options,
                timer,
                Some(&|job| {
                    scope.spawn(job);
                }),
            )
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    if options.mode == config::ModeBundle || entry_points.len() > 1 || !options.inject_paths.is_empty() {
        let max_workers = std::thread::available_parallelism().map_or(1, usize::from);
        if max_workers > 1 {
            struct PoolState<'a> {
                jobs: VecDeque<ParseJob<'a>>,
                idle_workers: usize,
                spawned_workers: usize,
                closed: bool,
            }
            struct PoolClose<'p, 'a> {
                state: &'p std::sync::Mutex<PoolState<'a>>,
                condvar: &'p std::sync::Condvar,
            }
            impl Drop for PoolClose<'_, '_> {
                fn drop(&mut self) {
                    let mut guard = self.state.lock().unwrap();
                    guard.closed = true;
                    self.condvar.notify_all();
                }
            }

            let state = std::sync::Mutex::new(PoolState {
                jobs: VecDeque::new(),
                idle_workers: 0,
                spawned_workers: 0,
                closed: false,
            });
            let condvar = std::sync::Condvar::new();
            return std::thread::scope(|scope| {
                let _close = PoolClose { state: &state, condvar: &condvar };
                let state_ref = &state;
                let condvar_ref = &condvar;
                let dispatch = |job: ParseJob<'a>| {
                    let spawn_worker = {
                        let mut guard = state_ref.lock().unwrap();
                        guard.jobs.push_back(job);
                        if guard.idle_workers >= guard.jobs.len() {
                            condvar_ref.notify_one();
                            false
                        } else if guard.spawned_workers < max_workers {
                            guard.spawned_workers += 1;
                            true
                        } else {
                            if guard.idle_workers > 0 {
                                condvar_ref.notify_one();
                            }
                            false
                        }
                    };
                    if spawn_worker {
                        scope.spawn(move || loop {
                            let job = {
                                let mut guard = state_ref.lock().unwrap();
                                loop {
                                    if let Some(job) = guard.jobs.pop_front() {
                                        break Some(job);
                                    }
                                    if guard.closed {
                                        break None;
                                    }
                                    guard.idle_workers += 1;
                                    guard = condvar_ref.wait(guard).unwrap();
                                    guard.idle_workers -= 1;
                                }
                            };
                            match job {
                                Some(job) => job(),
                                None => return,
                            }
                        });
                    }
                };
                scan_with_dispatch(call, log, fs, caches, entry_points, options, timer, Some(&dispatch))
            });
        }
    }
    scan_with_dispatch(call, log, fs, caches, entry_points, options, timer, None)
}

#[allow(clippy::too_many_arguments)]
fn scan_with_dispatch<'a>(
    call: config::APICall,
    log: logger::Log,
    fs: Arc<dyn fs::FS>,
    caches: Arc<cache::CacheSet>,
    entry_points: &[EntryPoint],
    mut options: config::Options<'a>,
    timer: &mut helpers::Timer,
    dispatch: Option<&(dyn Fn(ParseJob<'a>) + Sync)>,
) -> Bundle<'a> {
    timer.begin("Scan phase");
    apply_option_defaults(&mut options);

    // Run "onStart" plugins in parallel. IMPORTANT: We always need to run all
    // "onStart" callbacks even when the build is cancelled, because plugins may
    // rely on invariants that are started in "onStart" and ended in "onEnd".
    // This works because "onEnd" callbacks are always run as well.
    timer.begin("On-start callbacks");
    let on_start = options
        .plugins
        .iter()
        .flat_map(|plugin| plugin.on_start.iter().map(move |start| (&plugin.name, start)))
        .collect::<Vec<_>>();
    run_callbacks(&on_start, true, |(name, start)| {
        let result = (start.callback)();
        log_plugin_messages(fs.as_ref(), &log, name, result.msgs, result.thrown_error, None, Range::default());
    });

    // Each bundling operation gets a separate unique key
    let unique_key_prefix = generate_unique_key_prefix();

    // This may mutate "options" by the "tsconfig.json" override settings
    let res = resolver::new_resolver(call, fs.clone(), log.clone(), caches.clone(), &mut options);
    // Note: Go returns the original options on cancellation, discarding
    // the changes that were made on the scanner's copy.
    let original = options
        .cancel_flag
        .as_ref()
        .map(|_| (options.injected_files.clone(), options.abs_output_base.clone(), options.metafile_format));
    let (result_channel, results) = std::sync::mpsc::channel();
    let mut s = Scanner {
        log,
        fs,
        res: Arc::new(res),
        dispatch,
        result_channel,
        remaining: 0,
        results: Vec::with_capacity(caches.source_index_cache.len_hint() as usize),
        caches,
        options,
        timer,
        visited: HashMap::new(),
        pending: VecDeque::new(),
        unique_key_prefix,
    };

    // Always start by parsing the runtime file
    s.results.push(ParseResult::default());
    let (source, ast, ok) = parse_runtime(&s.options);
    s.pending.push_back(ParseResult {
        file: ScannerFile {
            input_file: graph::InputFile {
                source,
                repr: graph::InputFileRepr::JS(graph::InputJSRepr {
                    ast,
                    import_records: None,
                    css_source_index: Default::default(),
                }),
                omit_from_source_maps_and_metafile: true,
                ..Default::default()
            },
            ..Default::default()
        },
        ok,
        ..Default::default()
    });

    // Always consume all unused results. Failing to do so could cause a memory
    // leak if a build is cancelled. We can't cancel the producers by closing the
    // channel because doing so in Go causes a panic (which is arguably a design
    // bug with Go).
    // Note: The unbounded result channel never blocks producers. Dropping
    // the receiver releases queued results, and the scope joins all workers.

    // Wait for all "onStart" plugins here before continuing. People sometimes run
    // setup code in "onStart" that "onLoad" expects to be able to use without
    // "onLoad" needing to block on the completion of their "onStart" callback.
    //
    // We want to enable this:
    //
    //   let plugin = {
    //     name: 'example',
    //     setup(build) {
    //       let started = false
    //       build.onStart(() => started = true)
    //       build.onLoad({ filter: /.*/ }, () => {
    //         assert(started === true)
    //       })
    //     },
    //   }
    //
    // without people having to write something like this:
    //
    //   let plugin = {
    //     name: 'example',
    //     setup(build) {
    //       let started = {}
    //       started.promise = new Promise(resolve => {
    //         started.resolve = resolve
    //       })
    //       build.onStart(() => {
    //         started.resolve(true)
    //       })
    //       build.onLoad({ filter: /.*/ }, async () => {
    //         assert(await started.promise === true)
    //       })
    //     },
    //   }
    //
    // Note: Native onStart workers were joined in run_callbacks above.
    s.timer.end("On-start callbacks");

    // We can check the cancel flag now that all "onStart" callbacks are done
    if !s.did_cancel() {
        s.preprocess_injected_files();
    }
    let mut entry_point_meta = Vec::new();
    if !s.did_cancel() {
        entry_point_meta = s.add_entry_points(entry_points);
    }
    if !s.did_cancel() {
        s.scan_all_dependencies(results);
    }
    let mut files = Vec::new();
    if !s.did_cancel() {
        files = s.process_scanned_files(&entry_point_meta);
    }
    if s.did_cancel() {
        // Note: fs and res are non-nullable. Only options is used on cancellation.
        entry_point_meta.clear();
        files.clear();
        s.unique_key_prefix.clear();
        if let Some((injected, base, format)) = original {
            s.options.injected_files = injected;
            s.options.abs_output_base = base;
            s.options.metafile_format = format;
        }
    }
    s.timer.end("Scan phase");
    Bundle {
        fs: s.fs,
        res: s.res,
        files,
        entry_points: entry_point_meta,
        unique_key_prefix: s.unique_key_prefix,
        options: s.options,
    }
}

// Note: Plugin callbacks may depend on each other. Preserve their parallelism
// on native targets and collect results in input order. The resolver itself
// serializes file-system queries, so there is no need to spawn threads unless
// a callback may run.
fn run_callbacks<T: Sync, R: Send>(items: &[T], parallel: bool, callback: impl Fn(&T) -> R + Sync) -> Vec<R> {
    #[cfg(not(target_arch = "wasm32"))]
    if parallel && items.len() > 1 {
        return std::thread::scope(|scope| {
            let jobs: Vec<_> = items.iter().map(|item| scope.spawn(|| callback(item))).collect();
            jobs.into_iter().map(|job| job.join().unwrap()).collect()
        });
    }
    #[cfg(target_arch = "wasm32")]
    let _ = parallel;
    items.iter().map(callback).collect()
}

#[derive(PartialEq, Eq)]
enum InputKind {
    Normal,
    EntryPoint,
    Stdin,
}

impl Scanner<'_, '_> {
    fn did_cancel(&self) -> bool {
        config::CancelFlag::did_cancel(self.options.cancel_flag.as_deref())
    }

    // This returns the source index of the resulting file
    #[allow(clippy::too_many_arguments)]
    fn maybe_parse_file(
        &mut self,
        resolve_result: &resolver::ResolveResult,
        mut pretty_paths: PrettyPaths,
        import_source: Option<&Source>,
        import_path_range: Range,
        import_with: Option<&ast::ImportAssertOrWith>,
        kind: InputKind,
        inject: Option<std::sync::mpsc::Sender<config::InjectedFile>>,
    ) -> u32 {
        let path = &resolve_result.path_pair.primary;
        let mut visited_key = path.clone();
        if visited_key.namespace == "file" {
            visited_key.text = canonical_file_system_path_for_windows(&visited_key.text);
        }

        // Only parse a given file path once
        if let Some(&source_index) = self.visited.get(&visited_key) {
            if let Some(inject) = inject {
                let _ = inject.send(config::InjectedFile::default());
            }
            return source_index;
        }

        let source_index = self.allocate_source_index(visited_key.clone(), cache::SourceIndexNormal);
        self.visited.insert(visited_key, source_index);
        let mut options_clone = clone_options(&self.options);
        if kind != InputKind::Stdin {
            options_clone.stdin = None;
        }

        // Allow certain properties to be overridden by "tsconfig.json"
        resolve_result.ts_config_jsx.apply_to(&mut options_clone.jsx);
        if let Some(ts_config) = resolve_result.ts_config {
            options_clone.ts.config = ts_config;
        }
        if resolve_result.ts_always_strict.is_some() {
            options_clone.ts_always_strict.clone_from(&resolve_result.ts_always_strict);
        }

        // Set the module type preference using node's module type rules
        if path.text.ends_with(b".mjs") {
            options_clone.module_type_data.r#type = js_ast::ModuleESM_MJS;
        } else if path.text.ends_with(b".mts") {
            options_clone.module_type_data.r#type = js_ast::ModuleESM_MTS;
        } else if path.text.ends_with(b".cjs") {
            options_clone.module_type_data.r#type = js_ast::ModuleCommonJS_CJS;
        } else if path.text.ends_with(b".cts") {
            options_clone.module_type_data.r#type = js_ast::ModuleCommonJS_CTS;
        } else if path.text.ends_with(b".js")
            || path.text.ends_with(b".jsx")
            || path.text.ends_with(b".ts")
            || path.text.ends_with(b".tsx")
        {
            options_clone.module_type_data.clone_from(&resolve_result.module_type_data);
        } else {
            // The "type" setting in "package.json" only applies to ".js" files
            options_clone.module_type_data.r#type = js_ast::ModuleUnknown;
        }

        // Enable bundling for injected files so we always do tree shaking. We
        // never want to include unnecessary code from injected files since they
        // are essentially bundled. However, if we do this we should skip the
        // resolving step when we're not bundling. It'd be strange to get
        // resolution errors when the top-level bundling controls are disabled.
        let skip_resolve = inject.is_some() && options_clone.mode != config::ModeBundle;
        if skip_resolve {
            options_clone.mode = config::ModeBundle;
        }

        // Special-case pretty-printed paths for data URLs
        if path.namespace == "dataurl" && resolver::parse_data_url(&path.text).is_some() {
            let mut text = path.text.as_slice();
            if text.len() > 65 {
                text = &text[..65];
            }
            let mut pretty_path = Vec::with_capacity(65);
            for &byte in text {
                if byte == b'\n' {
                    pretty_path.extend_from_slice(b"\\n");
                } else {
                    pretty_path.push(byte);
                }
            }
            if pretty_path.len() > 64 {
                pretty_path.truncate(64);
                pretty_path.extend_from_slice(b"...");
            }
            // Note: PrettyPaths stores UTF-8 but truncation is at a byte offset.
            pretty_paths.abs = format!("<{}>", to_string_like_go(&pretty_path));
            pretty_paths.rel.clone_from(&pretty_paths.abs);
        }

        let mut side_effects = graph::SideEffects::default();
        if let Some(data) = &resolve_result.primary_side_effects_data {
            side_effects.kind = graph::NoSideEffects_PackageJSON;
            side_effects.data = Some(Arc::new(data.clone()));
        }

        if let Some(dispatch) = self.dispatch {
            let fs = self.fs.clone();
            let log = self.log.clone();
            let res = self.res.clone();
            let caches = self.caches.clone();
            let key_path = path.clone();
            let import_source = import_source.cloned();
            let import_with = import_with.cloned();
            let plugin_data = resolve_result.plugin_data.clone();
            let prefix = self.unique_key_prefix.clone();
            let results = self.result_channel.clone();
            self.remaining += 1;
            dispatch(Box::new(move || {
                // Note: A panicking user hook must not strand the receiver.
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let (result, injected_file) = parse_file(ParseArgs {
                        fs: fs.as_ref(),
                        log: &log,
                        res: &res,
                        caches: &caches,
                        key_path,
                        pretty_paths,
                        source_index,
                        import_source: import_source.as_ref(),
                        side_effects,
                        import_path_range,
                        import_with: import_with.as_ref(),
                        plugin_data,
                        options: options_clone,
                        inject: inject.is_some(),
                        skip_resolve,
                        unique_key_prefix: &prefix,
                    });
                    if let Some(inject) = inject {
                        let _ = inject.send(injected_file);
                    }
                    result
                }));
                let _ = results.send(result);
            }));
        } else {
            let (result, injected_file) = parse_file(ParseArgs {
                fs: self.fs.as_ref(),
                log: &self.log,
                res: &self.res,
                caches: &self.caches,
                key_path: path.clone(),
                pretty_paths,
                source_index,
                import_source,
                side_effects,
                import_path_range,
                import_with,
                plugin_data: resolve_result.plugin_data.clone(),
                options: options_clone,
                inject: inject.is_some(),
                skip_resolve,
                unique_key_prefix: &self.unique_key_prefix,
            });
            if let Some(inject) = inject {
                let _ = inject.send(injected_file);
            }
            self.pending.push_back(result);
        }
        source_index
    }

    pub(super) fn allocate_source_index(&mut self, path: Path, kind: cache::SourceIndexKind) -> u32 {
        // Allocate a source index using the shared source index cache so that
        // subsequent builds reuse the same source index and therefore use the
        // cached parse results for increased speed.
        let source_index = self.caches.source_index_cache.get(path, kind);
        self.grow_results(source_index);
        source_index
    }

    fn allocate_glob_source_index(&mut self, parent_source_index: u32, glob_index: u32) -> u32 {
        // Allocate a source index using the shared source index cache so that
        // subsequent builds reuse the same source index and therefore use the
        // cached parse results for increased speed.
        let source_index = self.caches.source_index_cache.get_glob(parent_source_index, glob_index);
        self.grow_results(source_index);
        source_index
    }

    fn grow_results(&mut self, source_index: u32) {
        // Grow the results array to fit this source index
        let new_len = source_index as usize + 1;
        if self.results.len() < new_len {
            // Reallocate to a bigger array
            if self.results.capacity() < new_len {
                self.results.reserve_exact(2 * new_len - self.results.len());
            }
            // Grow in place
            self.results.resize_with(new_len, ParseResult::default);
        }
    }
}

// Note: An injected define is compound JSON from ParseDefineExpr. Deep-copy
// its strings too: unlike clone_into_arena, this copy lives independently of
// the arena that belongs to the caller of scan_bundle.
fn copy_injected_define<'a>(alloc: arena::Alloc<'a>, data: &js_ast::E<'_>) -> js_ast::E<'a> {
    use js_ast::{Expr, Property, E};
    let copy = |e: &Expr<'_>| Expr { loc: e.loc, data: copy_injected_define(alloc, &e.data) };
    match data {
        E::ENull(e) => E::ENull(*e),
        E::EBoolean(e) => E::EBoolean(*e),
        E::ENumber(e) => E::ENumber(*e),
        E::EBigInt(e) => E::EBigInt(alloc.new_box(js_ast::EBigInt { value: alloc.str(e.value) })),
        E::EString(e) => E::EString(alloc.new_box(js_ast::EString { value: alloc.slice(e.value), ..**e })),
        E::EArray(e) => E::EArray(
            alloc.new_box(js_ast::EArray { items: alloc.vec_from_std(e.items.iter().map(copy).collect()), ..**e }),
        ),
        E::EObject(e) => E::EObject(
            alloc.new_box(js_ast::EObject {
                properties: alloc.vec_from_std(
                    e.properties
                        .iter()
                        .map(|p| Property {
                            key: copy(&p.key),
                            value_or_nil: p.value_or_nil.as_ref().map(copy),
                            loc: p.loc,
                            close_bracket_loc: p.close_bracket_loc,
                            kind: p.kind,
                            flags: p.flags,
                            ..Default::default()
                        })
                        .collect(),
                ),
                ..**e
            }),
        ),
        _ => panic!("Internal error"),
    }
}

impl Scanner<'_, '_> {
    fn preprocess_injected_files(&mut self) {
        self.timer.begin("Preprocess injected files");

        let mut injected_files =
            Vec::with_capacity(self.options.injected_defines.len() + self.options.inject_paths.len());

        // These are virtual paths that are generated for compound "--define" values.
        // They are special-cased and are not available for plugins to intercept.
        for i in 0..self.options.injected_defines.len() {
            // These should be unique by construction so no need to check for collisions
            let name = format!("<define:{}>", self.options.injected_defines[i].name);
            let visited_key = Path { text: name.as_bytes().to_vec(), ..Default::default() };
            let source_index = self.allocate_source_index(visited_key.clone(), cache::SourceIndexNormal);
            self.visited.insert(visited_key.clone(), source_index);
            let define = &self.options.injected_defines[i];
            let source = Arc::new(Source {
                index: source_index,
                pretty_paths: resolver::make_pretty_paths(self.fs.as_ref(), &visited_key),
                key_path: visited_key,
                identifier_name: js_ast::ensure_valid_identifier(&name),
                contents: define.source.contents.clone(),
            });

            // The first "len(InjectedDefine)" injected files intentionally line up
            // with the injected defines by index. The index will be used to import
            // references to them in the parser.
            injected_files.push(config::InjectedFile {
                source: (*source).clone(),
                define_name: define.name.clone(),
                ..Default::default()
            });

            // Generate the file inline here since it has already been parsed
            let config = clone_options(&self.options);
            let options = js_parser::options_from_config(&config);
            let ast = Arc::new(arena::Frozen::<cache::CachedJS>::new_with(
                (source.clone(), options.injected_files().to_vec(), options.drop_labels().to_vec()),
                |alloc, (source, injected, labels)| {
                    let expr = js_ast::Expr { data: copy_injected_define(alloc, &define.data), ..Default::default() };
                    js_parser::lazy_export_ast(
                        alloc,
                        self.log.clone(),
                        source,
                        options.clone_in_with(alloc, injected, labels),
                        expr,
                        None,
                    )
                },
            ));
            let result = ParseResult {
                ok: true,
                import_records: ast.get().import_records.clone(),
                file: ScannerFile {
                    input_file: graph::InputFile {
                        source,
                        repr: graph::InputFileRepr::JS(graph::InputJSRepr {
                            ast,
                            import_records: None,
                            css_source_index: Default::default(),
                        }),
                        loader: config::LoaderJSON,
                        side_effects: graph::SideEffects { kind: graph::NoSideEffects_PureData, ..Default::default() },
                        ..Default::default()
                    },
                    ..Default::default()
                },
                ..Default::default()
            };

            // Append to the channel on a goroutine in case it blocks due to capacity
            // Note: The pending queue has no capacity limit.
            self.pending.push_back(result);
        }

        // Add user-specified injected files. Run resolver plugins on these files
        // so plugins can alter where they resolve to. These are run in parallel in
        // case any of these plugins block.
        let inject_resolve_results =
            run_callbacks(&self.options.inject_paths, self.has_resolve_plugins(), |import_path| {
                // Add a leading "./" if it's missing, similar to entry points
                let mut entry = EntryPoint { input_path: import_path.as_bytes().to_vec(), ..Default::default() };
                self.check_entry_point(&mut entry);

                // Run the resolver and log an error if the path couldn't be resolved
                self.resolve_entry(&entry, true)
            });

        if self.did_cancel() {
            self.timer.end("Preprocess injected files");
            return;
        }

        // Parse all entry points that were resolved successfully
        let mut injections = Vec::new();
        for result in inject_resolve_results.into_iter().flatten() {
            let pretty_paths = resolver::make_pretty_paths(self.fs.as_ref(), &result.path_pair.primary);
            let (send, receive) = std::sync::mpsc::channel();
            self.maybe_parse_file(&result, pretty_paths, None, Range::default(), None, InputKind::Normal, Some(send));

            injections.push(receive);
        }
        // Wait for the results in parallel, keeping injection order stable.
        for receive in injections {
            injected_files.push(receive.recv().expect("injected file worker exited"));
        }

        // It's safe to mutate the options object to add the injected files here
        // because there aren't any concurrent "parseFile" goroutines at this point.
        // The only ones that were created by this point are the ones we created
        // above, and we've already waited for all of them to finish using the
        // "options" object.
        self.options.injected_files = injected_files;
        self.timer.end("Preprocess injected files");
    }

    fn has_resolve_plugins(&self) -> bool {
        self.options.plugins.iter().any(|plugin| !plugin.on_resolve.is_empty())
    }

    // Note: This same path check is done for both injected files and regular
    // entry points. Glob patterns are skipped by the entry-point caller.
    fn check_entry_point(&self, entry: &mut EntryPoint) {
        let mut abs_path = entry.input_path.clone();
        if !self.fs.is_abs(&abs_path) {
            abs_path = self.fs.join(&[self.fs.cwd(), &abs_path]);
        }
        let dir = self.fs.dir(&abs_path);
        let base = self.fs.base(&abs_path);
        match self.fs.read_directory(&dir) {
            Ok(entries) => {
                if entries.get(&base).0.is_some_and(|e| e.kind(self.fs.as_ref()) == fs::FileEntry) {
                    entry.input_path_in_file_namespace = true;

                    // Entry point paths without a leading "./" are interpreted as package
                    // paths. This happens because they go through general path resolution
                    // like all other import paths so that plugins can run on them. Requiring
                    // a leading "./" for a relative path simplifies writing plugins because
                    // entry points aren't a special case.
                    //
                    // However, requiring a leading "./" also breaks backward compatibility
                    // and makes working with the CLI more difficult. So attempt to insert
                    // "./" automatically when needed. We don't want to unconditionally insert
                    // a leading "./" because the path may not be a file system path. For
                    // example, it may be a URL. So only insert a leading "./" when the path
                    // is an exact match for an existing file.
                    if !self.fs.is_abs(&entry.input_path) && resolver::is_package_path(&entry.input_path) {
                        entry.input_path = [b"./".as_slice(), &entry.input_path].concat();
                    }
                }
            }
            Err(err) if self.log.level <= logger::LevelDebug => {
                self.log.add_id(
                    logger::MSG_ID_NONE,
                    logger::Debug,
                    None,
                    Range::default(),
                    format!("Failed to read directory {}: {}", quote(&abs_path), err.original_error),
                );
            }
            Err(_) => {}
        }
    }

    fn resolve_entry(&self, entry: &EntryPoint, injected: bool) -> Option<resolver::ResolveResult> {
        let mut importer = Path::default();
        if entry.input_path_in_file_namespace {
            importer.namespace = "file".into();
        }
        let path = &entry.input_path;
        let cwd = self.fs.cwd();

        // Run the resolver and log an error if the path couldn't be resolved
        let (result, did_log_error, debug) = run_on_resolve_plugins(
            &self.options.plugins,
            &self.res,
            &self.log,
            self.fs.as_ref(),
            &self.caches.fs_cache,
            None,
            Range::default(),
            &importer,
            path,
            &logger::ImportAttributes::default(),
            ast::ImportEntryPoint,
            cwd,
            None,
            self.options.log_path_style,
        );
        if let Some(result) = result {
            if result.path_pair.is_external {
                let what = if injected { "injected path" } else { "entry point" };
                self.log.add_error(
                    None,
                    Range::default(),
                    format!("The {what} {} cannot be marked as external", quote(path)),
                );
            } else {
                return Some(result);
            }
        } else if !did_log_error {
            let mut notes = Vec::new();
            if !injected && !self.fs.is_abs(path) {
                if let (Some(query), _) = self.res.probe_resolve_package_as_relative(cwd, path, ast::ImportEntryPoint) {
                    let pretty = resolver::make_pretty_paths(self.fs.as_ref(), &query.path_pair.primary);
                    notes.push(logger::MsgData {
                        text: format!("Use the relative path {} to reference the file {}. Without the leading \"./\", the path {} is being interpreted as a package path instead.",
                            quote(&[b"./".as_slice(), path].concat()), quote(pretty.select(self.options.log_path_style).as_bytes()), quote(path)),
                        ..Default::default()
                    });
                }
            }
            debug.log_error_msg(
                &self.log,
                None,
                Range::default(),
                &format!("Could not resolve {}", quote(path)),
                "",
                &notes,
            );
        }
        None
    }
}

impl Scanner<'_, '_> {
    fn add_entry_points(&mut self, entry_points: &[EntryPoint]) -> Vec<graph::EntryPoint> {
        self.timer.begin("Add entry points");
        let result = self.add_entry_points_impl(entry_points);
        self.timer.end("Add entry points");
        result
    }

    fn add_entry_points_impl(&mut self, entry_points: &[EntryPoint]) -> Vec<graph::EntryPoint> {
        // Reserve a slot for each entry point
        let mut entry_metas = Vec::with_capacity(entry_points.len() + 1);

        // Treat stdin as an extra entry point
        if let Some(stdin) = &self.options.stdin {
            let mut stdin_path = Path { text: b"<stdin>".to_vec(), ..Default::default() };
            if !stdin.source_file.is_empty() {
                let source_file = stdin.source_file.as_bytes();
                if stdin.abs_resolve_dir.is_empty() {
                    stdin_path.text = source_file.to_vec();
                } else {
                    stdin_path.namespace = "file".into();
                    stdin_path.text = if self.fs.is_abs(source_file) {
                        source_file.to_vec()
                    } else {
                        self.fs.join(&[stdin.abs_resolve_dir.as_bytes(), source_file])
                    };
                }
            }
            let pretty_paths = resolver::make_pretty_paths(self.fs.as_ref(), &stdin_path);
            let result = resolver::ResolveResult {
                path_pair: resolver::PathPair { primary: stdin_path, ..Default::default() },
                ..Default::default()
            };
            let source_index =
                self.maybe_parse_file(&result, pretty_paths, None, Range::default(), None, InputKind::Stdin, None);
            entry_metas.push(graph::EntryPoint { output_path: b"stdin".to_vec(), source_index, ..Default::default() });
        }
        if self.did_cancel() {
            return Vec::new();
        }

        // Check each entry point ahead of time to see if it's a real file
        let cwd = self.fs.cwd();
        // Note: Keep the caller's entry points unchanged, including on rebuild.
        let mut entry_points = entry_points.to_vec();
        for entry in &mut entry_points {
            if entry.input_path.contains(&b'*') {
                continue; // Ignore glob patterns
            }
            self.check_entry_point(entry);
        }

        if self.did_cancel() {
            return Vec::new();
        }

        // Add any remaining entry points. Run resolver plugins on these entry points
        // so plugins can alter where they resolve to. These are run in parallel in
        // case any of these plugins block.
        #[derive(Default)]
        struct EntryPointInfo {
            results: Vec<resolver::ResolveResult>,
            is_glob: bool,
        }
        let infos = run_callbacks(&entry_points, self.has_resolve_plugins(), |entry| {
            // Special-case glob patterns here
            if entry.input_path.contains(&b'*') {
                let pattern = helpers::parse_glob_pattern(&to_string_like_go(&entry.input_path));
                if pattern.len() > 1 {
                    let pretty_pattern = quote(&entry.input_path);
                    if let (Some(results), msg) =
                        self.res.resolve_glob(cwd, &pattern, ast::ImportEntryPoint, &pretty_pattern)
                    {
                        let mut sorted = results.into_iter().collect::<Vec<_>>();
                        sorted.sort_by(|a, b| a.0.cmp(&b.0));
                        let info = EntryPointInfo {
                            results: sorted.into_iter().map(|(_, value)| value).collect(),
                            is_glob: true,
                        };
                        if let Some(msg) = msg {
                            self.log.add_id(msg.id, msg.kind, None, Range::default(), msg.data.text);
                        }
                        return info;
                    }
                    self.log.add_error(None, Range::default(), format!("Could not resolve {pretty_pattern}"));
                    return EntryPointInfo::default();
                }
            }

            EntryPointInfo { results: self.resolve_entry(entry, false).into_iter().collect(), is_glob: false }
        });

        if self.did_cancel() {
            return Vec::new();
        }

        // Determine output paths for all entry points that were resolved successfully
        let mut entry_points_to_parse = Vec::new();
        for (entry, info) in entry_points.into_iter().zip(infos) {
            for result in info.results {
                let pretty_paths = resolver::make_pretty_paths(self.fs.as_ref(), &result.path_pair.primary);
                let mut output_path = entry.output_path.clone();
                let mut output_path_was_auto_generated = false;

                // If the output path is missing, automatically generate one from the input path
                if output_path.is_empty() {
                    let input_path =
                        if info.is_glob { pretty_paths.rel.as_bytes() } else { entry.input_path.as_slice() };

                    // The ":" character is invalid in file paths on Windows except when
                    // it's used as a volume separator. Special-case that here so volume
                    // labels don't break on Windows.
                    let (volume, path) = if self.fs.is_abs(input_path)
                        && input_path.len() >= 3
                        && input_path[1] == b':'
                        && input_path[0].is_ascii_alphabetic()
                        && matches!(input_path[2], b'/' | b'\\')
                    {
                        input_path.split_at(3)
                    } else {
                        (b"".as_slice(), input_path)
                    };

                    // For cross-platform robustness, do not allow characters in the output
                    // path that are invalid on Windows. This is especially relevant when
                    // the input path is something other than a file path, such as a URL.
                    output_path.extend_from_slice(volume);
                    output_path.extend_from_slice(&sanitize_file_path_for_virtual_module_path(path));
                    output_path_was_auto_generated = true;
                }

                // Defer parsing for this entry point until later
                entry_points_to_parse.push((entry_metas.len(), result, pretty_paths));
                entry_metas.push(graph::EntryPoint {
                    output_path,
                    source_index: ast::INVALID_REF.source_index,
                    output_path_was_auto_generated,
                });
            }
        }

        // Turn all automatically-generated output paths into absolute paths
        for meta in &mut entry_metas {
            if meta.output_path_was_auto_generated && !self.fs.is_abs(&meta.output_path) {
                meta.output_path = self.fs.join(&[cwd, &meta.output_path]);
            }
        }

        // Automatically compute "outbase" if it wasn't provided
        if self.options.abs_output_base.is_empty() {
            let base = lowest_common_ancestor_directory(self.fs.as_ref(), &entry_metas);
            // Note: config::Options uses a String for outbase.
            self.options.abs_output_base = to_string_like_go(if base.is_empty() { cwd } else { &base }).into_owned();
        }

        // Only parse entry points after "AbsOutputBase" has been determined
        for (index, result, pretty_paths) in entry_points_to_parse {
            entry_metas[index].source_index =
                self.maybe_parse_file(&result, pretty_paths, None, Range::default(), None, InputKind::EntryPoint, None);
        }

        // Turn all output paths back into relative paths, but this time relative to
        // the "outbase" value we computed above
        for meta in &mut entry_metas {
            if self.fs.is_abs(&meta.output_path) {
                if !meta.output_path_was_auto_generated {
                    // If an explicit absolute output path was specified, use the path
                    // relative to the "outdir" directory
                    if let Some(rel) = self.fs.rel(self.options.abs_output_dir.as_bytes(), &meta.output_path) {
                        meta.output_path = rel;
                    }
                } else {
                    // Otherwise if the absolute output path was derived from the input
                    // path, use the path relative to the "outbase" directory
                    if let Some(rel) = self.fs.rel(self.options.abs_output_base.as_bytes(), &meta.output_path) {
                        meta.output_path = rel;
                    }

                    // Strip the file extension from the output path if there is one so the
                    // "out extension" setting is used instead
                    if let Some(last) = meta.output_path.iter().rposition(|b| matches!(b, b'/' | b'.' | b'\\')) {
                        if meta.output_path[last] == b'.' {
                            meta.output_path.truncate(last);
                        }
                    }
                }
            }
        }

        entry_metas
    }
}

pub fn lowest_common_ancestor_directory(fs: &dyn fs::FS, entry_points: &[graph::EntryPoint]) -> Vec<u8> {
    // Ignore any explicitly-specified output paths
    let mut abs_paths = entry_points.iter().filter(|e| e.output_path_was_auto_generated).map(|e| &e.output_path);
    let Some(first) = abs_paths.next() else { return Vec::new() };
    let mut lowest_abs_dir = fs.dir(first);

    for abs_path in abs_paths {
        let abs_dir = fs.dir(abs_path);
        let (mut last_slash, mut a, mut b) = (0, 0, 0);
        loop {
            let (rune_a, width_a) = decode_rune(&abs_dir[a..]);
            let (rune_b, width_b) = decode_rune(&lowest_abs_dir[b..]);
            let boundary_a = width_a == 0 || matches!(rune_a, '/' | '\\');
            let boundary_b = width_b == 0 || matches!(rune_b, '/' | '\\');

            if boundary_a && boundary_b {
                if width_a == 0 || width_b == 0 {
                    // Truncate to the smaller path if one path is a prefix of the other
                    lowest_abs_dir = abs_dir[..a].to_vec();
                    break;
                } else {
                    // Track the longest common directory so far
                    last_slash = a;
                }
            } else if boundary_a != boundary_b || rune_a.to_lowercase().next() != rune_b.to_lowercase().next() {
                // If we're at the top-level directory, then keep the slash
                if last_slash < abs_dir.len() && !abs_dir[..last_slash].iter().any(|b| matches!(b, b'\\' | b'/')) {
                    last_slash += 1;
                }
                // If both paths are different at this point, stop and set the lowest so
                // far to the common parent directory. Compare using a case-insensitive
                // comparison to handle paths on Windows.
                lowest_abs_dir = abs_dir[..last_slash].to_vec();
                break;
            }

            a += width_a;
            b += width_b;
        }
    }
    lowest_abs_dir
}

impl Scanner<'_, '_> {
    fn scan_all_dependencies(&mut self, results: std::sync::mpsc::Receiver<std::thread::Result<ParseResult>>) {
        self.timer.begin("Scan all dependencies");

        // Continue scanning until all dependencies have been discovered
        while !self.pending.is_empty() || self.remaining != 0 {
            let mut result = self.pending.pop_front().unwrap_or_else(|| {
                self.remaining -= 1;
                match results.recv().expect("parse worker exited") {
                    Ok(result) => result,
                    Err(panic) => std::panic::resume_unwind(panic),
                }
            });
            if self.did_cancel() {
                break;
            }
            if !result.ok {
                continue;
            }

            // Don't try to resolve paths if we're not bundling
            let source = &result.file.input_file.source;
            if self.options.mode == config::ModeBundle {
                for (index, record) in result.import_records.iter_mut().enumerate() {
                    // This is used for error messages
                    let with = record.assert_or_with.as_deref().filter(|a| a.keyword == ast::WithKeyword);

                    // Skip this import record if the previous resolver call failed
                    let Some(resolved) = &result.resolve_results[index] else {
                        if let Some(glob) = result.glob_resolve_results.remove(&(index as u32)) {
                            let source_index = self.allocate_glob_source_index(source.index, index as u32);
                            record.source_index = ast::make_index32(source_index);
                            self.results[source_index as usize] = self.generate_result_for_glob_resolve(
                                source_index,
                                source,
                                record.range,
                                with,
                                record.glob_pattern.as_ref().unwrap().kind,
                                record.phase,
                                glob,
                                record.assert_or_with.clone(),
                            );
                        }
                        continue;
                    };

                    let path = &resolved.path_pair.primary;
                    if !resolved.path_pair.is_external {
                        // Handle a path within the bundle
                        let source_index = self.maybe_parse_file(
                            resolved,
                            resolver::make_pretty_paths(self.fs.as_ref(), path),
                            Some(source),
                            record.range,
                            with,
                            InputKind::Normal,
                            None,
                        );
                        record.source_index = ast::make_index32(source_index);
                    } else {
                        // Allow this import statement to be removed if something marked it as "sideEffects: false"
                        if resolved.primary_side_effects_data.is_some() {
                            record.flags |= ast::IS_EXTERNAL_WITHOUT_SIDE_EFFECTS;
                        }

                        // If the path to the external module is relative to the source
                        // file, rewrite the path to be relative to the working directory
                        if let Some(rel_path) = self.relative_external_path(path) {
                            record.path.text = rel_path;
                        } else {
                            record.path.clone_from(path);
                        }
                    }
                }
            }
            let index = source.index as usize;
            self.results[index] = result;
        }
        self.timer.end("Scan all dependencies");
    }

    fn relative_external_path(&self, path: &Path) -> Option<Vec<u8>> {
        if path.namespace != "file" {
            return None;
        }
        let mut rel_path = self.fs.rel(self.options.abs_output_dir.as_bytes(), &path.text)?;
        // Prevent issues with path separators being different on Windows
        for c in &mut rel_path {
            if *c == b'\\' {
                *c = b'/';
            }
        }
        if resolver::is_package_path(&rel_path) {
            rel_path = [b"./".as_slice(), &rel_path].concat();
        }
        Some(rel_path)
    }

    #[allow(clippy::too_many_arguments)]
    fn generate_result_for_glob_resolve(
        &mut self,
        source_index: u32,
        import_source: &Source,
        import_range: Range,
        import_with: Option<&ast::ImportAssertOrWith>,
        kind: ast::ImportKind,
        phase: ast::ImportPhase,
        result: GlobResolveResult,
        assertions: Option<Arc<ast::ImportAssertOrWith>>,
    ) -> ParseResult {
        use js_ast::{Expr, Stmt, E, S};

        let mut sorted: Vec<_> = result.resolve_results.into_iter().collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let mut import_records = Vec::with_capacity(sorted.len());
        let mut resolve_results = Vec::with_capacity(sorted.len());

        for (_, resolved) in &sorted {
            let mut index = ast::Index32::default();
            if !resolved.path_pair.is_external {
                index = ast::make_index32(self.maybe_parse_file(
                    resolved,
                    resolver::make_pretty_paths(self.fs.as_ref(), &resolved.path_pair.primary),
                    Some(import_source),
                    import_range,
                    import_with,
                    InputKind::Normal,
                    None,
                ));
            }

            let mut path = resolved.path_pair.primary.clone();
            // If the path to the external module is relative to the source
            // file, rewrite the path to be relative to the working directory
            if let Some(rel_path) = self.relative_external_path(&path) {
                path.text = rel_path;
            }

            import_records.push(ast::ImportRecord {
                path,
                source_index: index,
                assert_or_with: assertions.clone(),
                kind,
                phase,
                ..Default::default()
            });
        }

        let source = Arc::new(Source {
            key_path: Path { text: result.abs_path, namespace: "file".into(), ..Default::default() },
            pretty_paths: result.pretty_paths,
            index: source_index,
            ..Default::default()
        });

        // Note: Construct the object in the generated module's own arena
        // so the AST outlives the scanner and the previous parser arenas.
        let ast = Arc::new(arena::Frozen::<cache::CachedJS>::new_with(source.clone(), |alloc, src| {
            let mut properties = Vec::with_capacity(sorted.len());
            for (key, resolved) in sorted {
                let import_record_index = resolve_results.len() as u32;
                resolve_results.push(Some(resolved));
                let data = match kind {
                    ast::ImportDynamic => E::EImportString(
                        alloc.new_box(js_ast::EImportString { import_record_index, ..Default::default() }),
                    ),
                    ast::ImportRequire => E::ERequireString(
                        alloc.new_box(js_ast::ERequireString { import_record_index, ..Default::default() }),
                    ),
                    _ => panic!("Internal error"),
                };
                let value = Expr { data, ..Default::default() };
                let stmt = Stmt {
                    data: S::SReturn(alloc.new_box(js_ast::SReturn { value_or_nil: Some(value) })),
                    ..Default::default()
                };
                let arrow = js_ast::EArrow {
                    body: js_ast::FnBody {
                        block: js_ast::SBlock { stmts: alloc.vec_from_std(vec![stmt]), ..Default::default() },
                        ..Default::default()
                    },
                    prefer_expr: true,
                    ..Default::default()
                };
                properties.push(js_ast::Property {
                    key: Expr {
                        data: E::EString(alloc.new_box(js_ast::EString {
                            value: alloc.slice(&helpers::string_to_utf16(&key)),
                            ..Default::default()
                        })),
                        ..Default::default()
                    },
                    value_or_nil: Some(Expr { data: E::EArrow(alloc.new_box(arrow)), ..Default::default() }),
                    ..Default::default()
                });
            }
            let object =
                alloc.new_box(js_ast::EObject { properties: alloc.vec_from_std(properties), ..Default::default() });
            js_parser::glob_resolve_ast(
                alloc,
                self.log.clone(),
                src,
                import_records,
                object,
                alloc.str(&result.export_alias),
            )
        }));

        // Fill out "nil" for any additional imports (i.e. from the runtime)
        resolve_results.resize_with(ast.get().import_records.len(), || None);
        ParseResult {
            resolve_results,
            import_records: ast.get().import_records.clone(),
            file: ScannerFile {
                input_file: graph::InputFile {
                    source,
                    repr: graph::InputFileRepr::JS(graph::InputJSRepr {
                        ast,
                        import_records: None,
                        css_source_index: Default::default(),
                    }),
                    omit_from_source_maps_and_metafile: true,
                    ..Default::default()
                },
                ..Default::default()
            },
            ok: true,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn scan<'a>(paths: &[&str], caches: Arc<cache::CacheSet>, options: config::Options<'a>) -> Bundle<'a> {
        let fs = fs::mock_fs(
            [
                ("/src/index.js", "import './shared.js'; export {x} from './shared.js'"),
                ("/src/other.js", "import './shared.js'"),
                ("/src/shared.js", "export const x = 1"),
            ],
            fs::MockKind::MockUnix,
            b"/src",
        );
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let entries = paths
            .iter()
            .map(|path| EntryPoint { input_path: path.as_bytes().to_vec(), ..Default::default() })
            .collect::<Vec<_>>();
        let bundle =
            scan_bundle(config::BuildCall, log.clone(), fs, caches, &entries, options, &mut helpers::Timer::default());
        assert!(!log.has_errors(), "{:?}", log.done());
        bundle
    }

    #[test]
    fn cache_reuses_indices_across_sparse_rebuilds() {
        let caches = Arc::new(cache::make_cache_set());
        let build = |paths: &[&str]| {
            scan(
                paths,
                caches.clone(),
                config::Options { mode: config::ModeBundle, abs_output_dir: "/out".into(), ..Default::default() },
            )
        };
        let a = build(&["index.js", "other.js", "./index.js"]);
        let b = build(&["other.js"]);
        assert_eq!(a.entry_points[0].source_index, a.entry_points[2].source_index);
        assert_eq!(a.entry_points[1].source_index, b.entry_points[0].source_index);
        assert!(matches!(b.files[a.entry_points[0].source_index as usize].input_file.repr, graph::InputFileRepr::None));
        let first = &a.files[a.entry_points[0].source_index as usize].input_file;
        let records = first.repr.import_records().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].source_index, records[1].source_index);
        let other = &b.files[b.entry_points[0].source_index as usize].input_file;
        let shared = other.repr.import_records().unwrap()[0].source_index;
        assert_eq!(shared, records[0].source_index);
        assert_eq!(b.files[shared.get_index() as usize].input_file.source.key_path.text, b"/src/shared.js");
        assert_ne!(a.unique_key_prefix, b.unique_key_prefix);
        for key in [a.unique_key_prefix, b.unique_key_prefix] {
            assert_eq!(key.len(), 16);
            assert!(key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')));
        }
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn plugin_load_can_wait_for_a_transitive_dependency() {
        use std::sync::{Condvar, Mutex};
        use std::time::Duration;
        let ready = Arc::new((Mutex::new(false), Condvar::new()));
        let signal = ready.clone();
        let plugin = config::Plugin {
            on_load: vec![config::OnLoad {
                name: "wait".into(),
                namespace: "file".into(),
                filter: config::Regexp::compile(".*").unwrap(),
                callback: Arc::new(move |args| {
                    let (mutex, cv) = &*signal;
                    if args.path.text == b"/src/index.js" {
                        let guard = mutex.lock().unwrap();
                        let (done, _) = cv.wait_timeout_while(guard, Duration::from_secs(5), |v| !*v).unwrap();
                        assert!(*done, "a blocked hook prevented another file from loading");
                    } else if args.path.text == b"/src/shared.js" {
                        *mutex.lock().unwrap() = true;
                        cv.notify_all();
                    }
                    config::OnLoadResult::default()
                }),
            }],
            ..Default::default()
        };
        let result = scan(
            &["index.js", "other.js"],
            Arc::new(cache::make_cache_set()),
            config::Options { plugins: vec![plugin], mode: config::ModeBundle, ..Default::default() },
        );
        assert!(*ready.0.lock().unwrap());
        assert_eq!(result.entry_points.len(), 2);
    }

    #[test]
    fn cancellation_still_runs_all_start_callbacks() {
        let flag = Arc::new(config::CancelFlag::default());
        flag.cancel();
        let count = Arc::new(AtomicUsize::new(0));
        let callback = {
            let count = count.clone();
            Arc::new(move || {
                count.fetch_add(1, Ordering::Relaxed);
                config::OnStartResult::default()
            })
        };
        let plugin = config::Plugin {
            on_start: vec![config::OnStart { name: String::new(), callback }; 3],
            ..Default::default()
        };
        let result = scan(
            &["no-such-file"],
            Arc::new(cache::make_cache_set()),
            config::Options { cancel_flag: Some(flag), plugins: vec![plugin], ..Default::default() },
        );
        assert_eq!(count.load(Ordering::Relaxed), 3);
        assert!(result.entry_points.is_empty() && result.files.is_empty() && result.unique_key_prefix.is_empty());
        assert_eq!(result.options.output_extension_js, ".js");
    }

    #[test]
    fn cancel_during_load_discards_scanner_options() {
        let flag = Arc::new(config::CancelFlag::default());
        let cancel = flag.clone();
        let plugin = config::Plugin {
            on_load: vec![config::OnLoad {
                name: "end".into(),
                namespace: "file".into(),
                filter: config::Regexp::compile("index").unwrap(),
                callback: Arc::new(move |_| {
                    cancel.cancel();
                    config::OnLoadResult::default()
                }),
            }],
            ..Default::default()
        };
        let result = scan(
            &["index.js"],
            Arc::new(cache::make_cache_set()),
            config::Options {
                cancel_flag: Some(flag),
                plugins: vec![plugin],
                inject_paths: vec!["shared.js".into()],
                ..Default::default()
            },
        );
        assert!(result.entry_points.is_empty() && result.files.is_empty() && result.unique_key_prefix.is_empty());
        assert!(result.options.injected_files.is_empty());
        assert_eq!(result.options.abs_output_base, "");
    }

    #[test]
    fn injected_define_outlives_input_arena() {
        let tree = {
            let arena = arena::Arena::new();
            let value = br#"{"__proto__":[true,false,-3,null,123n,"\uD800"]}"#;
            let (_, data) = js_parser::parse_define_expr(arena.alloc(), value);
            let options = config::Options {
                mode: config::ModeBundle,
                injected_defines: vec![config::InjectedDefine {
                    data: data.unwrap(),
                    name: "process.env".into(),
                    source: Source { contents: value.as_slice().into(), ..Default::default() },
                }],
                ..Default::default()
            };
            let result = scan(&["other.js"], Arc::new(cache::make_cache_set()), options);
            let injected = &result.options.injected_files[0];
            assert_eq!(injected.define_name, "process.env");
            let file = &result.files[injected.source.index as usize].input_file;
            assert_eq!(file.source.key_path.text, b"<define:process.env>");
            assert_eq!(file.side_effects.kind, graph::NoSideEffects_PureData);
            let graph::InputFileRepr::JS(js) = &file.repr else { panic!() };
            js.ast.clone()
        };
        assert!(tree.get().has_lazy_export);
        let js_ast::S::SLazyExport(export) = &tree.get().parts[1].stmts[0].data else { panic!() };
        let js_ast::E::EObject(object) = &export.value.data else { panic!() };
        assert!(object.properties[0].flags.has(js_ast::PROPERTY_IS_COMPUTED));
        let js_ast::E::EArray(array) = &object.properties[0].value_or_nil.as_ref().unwrap().data else { panic!() };
        let js_ast::E::EString(string) = &array.items[5].data else { panic!() };
        assert_eq!(string.value, &[0xd800]);
    }
}
