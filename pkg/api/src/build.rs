// Port of validateBuildOptions and rebuildImpl in "pkg/api/api_impl.go".

use std::io::Write;
use std::sync::Arc;

use arena::Alloc;
use go_std::utf8::to_string_like_go;
use logger::{Log, Range};

use crate::api_impl::*;
use crate::plugins::LoadedPlugins;
use crate::serve::Hashes;
use crate::*;

pub(crate) fn validate_build_options<'a>(
    alloc: Alloc<'a>,
    build_opts: &BuildOptions,
    log: &Log,
    real_fs: &dyn fs::FS,
) -> (config::Options<'a>, Vec<bundler::EntryPoint>) {
    let (js_features, css_features, css_prefix_data, target_env) =
        validate_features(log, build_opts.target, &build_opts.engines);
    let (js_overrides, js_mask, css_overrides, css_mask) = validate_supported(log, &build_opts.supported);
    let (out_js, out_css) = validate_output_extensions(log, &build_opts.out_extension);
    let (banner_js, banner_css) = validate_banner_or_footer(log, "banner", &build_opts.banner);
    let (footer_js, footer_css) = validate_banner_or_footer(log, "footer", &build_opts.footer);
    let minify = build_opts.minify_whitespace && build_opts.minify_identifiers && build_opts.minify_syntax;
    let platform = validate_platform(build_opts.platform);
    let (defines, injected_defines) = validate_defines(
        alloc,
        log,
        &build_opts.define,
        &build_opts.pure,
        platform,
        true, /* isBuildAPI */
        minify,
        build_opts.drop,
    );
    let mut options = config::Options {
        css_prefix_data,
        unsupported_js_features: js_features.apply_overrides(js_overrides, js_mask),
        unsupported_css_features: css_features.apply_overrides(css_overrides, css_mask),
        unsupported_js_feature_overrides: js_overrides,
        unsupported_js_feature_overrides_mask: js_mask,
        unsupported_css_feature_overrides: css_overrides,
        unsupported_css_feature_overrides_mask: css_mask,
        original_target_env: target_env,
        jsx: config::JSXOptions {
            preserve: build_opts.jsx == JSXPreserve,
            automatic_runtime: build_opts.jsx == JSXAutomatic,
            factory: validate_jsx_expr(alloc, log, &build_opts.jsx_factory, "factory"),
            fragment: validate_jsx_expr(alloc, log, &build_opts.jsx_fragment, "fragment"),
            development: build_opts.jsx_dev,
            import_source: build_opts.jsx_import_source.clone(),
            side_effects: build_opts.jsx_side_effects,
            ..Default::default()
        },
        defines: Some(defines),
        injected_defines,
        platform,
        source_map: validate_source_map(build_opts.sourcemap),
        legal_comments: validate_legal_comments(build_opts.legal_comments, build_opts.bundle),
        source_root: build_opts.source_root.clone(),
        exclude_sources_content: build_opts.sources_content == SourcesContentExclude,
        minify_syntax: build_opts.minify_syntax,
        minify_whitespace: build_opts.minify_whitespace,
        minify_identifiers: build_opts.minify_identifiers,
        line_limit: build_opts.line_limit,
        mangle_props: validate_regex(log, "mangle props", &build_opts.mangle_props),
        reserve_props: validate_regex(log, "reserve props", &build_opts.reserve_props),
        mangle_quoted: build_opts.mangle_quoted == MangleQuotedTrue,
        drop_labels: build_opts.drop_labels.clone(),
        drop_debugger: build_opts.drop.has(DROP_DEBUGGER),
        allow_overwrite: build_opts.allow_overwrite,
        ascii_only: validate_ascii_only(build_opts.charset),
        ignore_dce_annotations: build_opts.ignore_annotations,
        tree_shaking: validate_tree_shaking(build_opts.tree_shaking, build_opts.bundle, build_opts.format),
        global_name: validate_global_name(log, &build_opts.global_name, "(global name)").unwrap_or_default(),
        code_splitting: build_opts.splitting,
        output_format: validate_format(build_opts.format),
        abs_output_file: validate_path(log, real_fs, &build_opts.outfile, "outfile path"),
        abs_output_dir: validate_path(log, real_fs, &build_opts.outdir, "outdir path"),
        abs_output_base: validate_path(log, real_fs, &build_opts.outbase, "outbase path"),
        needs_metafile: build_opts.metafile,
        entry_path_template: validate_path_template(&build_opts.entry_names),
        chunk_path_template: validate_path_template(&build_opts.chunk_names),
        asset_path_template: validate_path_template(&build_opts.asset_names),
        output_extension_js: out_js,
        output_extension_css: out_css,
        extension_to_loader: validate_loaders(log, &build_opts.loader),
        extension_order: validate_resolve_extensions(log, build_opts.resolve_extensions.as_deref()),
        external_settings: validate_externals(log, real_fs, &build_opts.external),
        external_packages: validate_external_packages(build_opts.packages),
        package_aliases: validate_alias(log, real_fs, &build_opts.alias),
        ts_config_path: validate_path(log, real_fs, &build_opts.tsconfig, "tsconfig path"),
        ts_config_raw: build_opts.tsconfig_raw.clone(),
        main_fields: build_opts.main_fields.clone().unwrap_or_default(),
        main_fields_explicit: build_opts.main_fields.is_some(),
        public_path: build_opts.public_path.clone(),
        keep_names: build_opts.keep_names,
        code_path_style: extract_path_style(build_opts.abs_paths, CODE_ABS_PATH),
        log_path_style: extract_path_style(build_opts.abs_paths, LOG_ABS_PATH),
        metafile_path_style: extract_path_style(build_opts.abs_paths, METAFILE_ABS_PATH),
        inject_paths: build_opts.inject.clone(),
        abs_node_paths: Vec::with_capacity(build_opts.node_paths.len()),
        js_banner: banner_js,
        js_footer: footer_js,
        css_banner: banner_css,
        css_footer: footer_css,
        preserve_symlinks: build_opts.preserve_symlinks,
        ..Default::default()
    };
    validate_keep_names(log, &options);
    if let Some(conditions) = &build_opts.conditions {
        options.conditions = conditions.clone();
    }
    for path in &build_opts.node_paths {
        options.abs_node_paths.push(validate_path(log, real_fs, path, "node path"));
    }
    let mut entry_points = Vec::with_capacity(build_opts.entry_points.len() + build_opts.entry_points_advanced.len());
    let mut has_entry_point_with_wildcard = false;
    for ep in &build_opts.entry_points {
        entry_points.push(bundler::EntryPoint { input_path: ep.as_bytes().to_vec(), ..Default::default() });
        if ep.contains('*') {
            has_entry_point_with_wildcard = true;
        }
    }
    for ep in &build_opts.entry_points_advanced {
        entry_points.push(bundler::EntryPoint {
            input_path: ep.input_path.as_bytes().to_vec(),
            output_path: ep.output_path.as_bytes().to_vec(),
            ..Default::default()
        });
        if ep.input_path.contains('*') {
            has_entry_point_with_wildcard = true;
        }
    }
    let mut entry_point_count = entry_points.len();
    if let Some(stdin) = &build_opts.stdin {
        entry_point_count += 1;
        options.stdin = Some(Arc::new(config::StdinInfo {
            loader: validate_loader(stdin.loader),
            contents: stdin.contents.clone(),
            source_file: stdin.sourcefile.clone(),
            abs_resolve_dir: validate_path(log, real_fs, &stdin.resolve_dir, "resolve directory path"),
        }));
    }

    if options.abs_output_dir.is_empty() && (entry_point_count > 1 || has_entry_point_with_wildcard) {
        log.add_error(None, Range::default(), "Must use \"outdir\" when there are multiple input files");
    } else if options.abs_output_dir.is_empty() && options.code_splitting {
        log.add_error(None, Range::default(), "Must use \"outdir\" when code splitting is enabled");
    } else if !options.abs_output_file.is_empty() && !options.abs_output_dir.is_empty() {
        log.add_error(None, Range::default(), "Cannot use both \"outfile\" and \"outdir\"");
    } else if !options.abs_output_file.is_empty() {
        // If the output file is specified, use it to derive the output directory
        options.abs_output_dir = to_string_like_go(&real_fs.dir(options.abs_output_file.as_bytes())).into_owned();
    } else if options.abs_output_dir.is_empty() {
        options.write_to_stdout = true;

        // Forbid certain features when writing to stdout
        if options.source_map != config::SourceMapNone && options.source_map != config::SourceMapInline {
            log.add_error(None, Range::default(), "Cannot use an external source map without an output path");
        }
        if options.legal_comments.has_external_file() {
            log.add_error(
                None,
                Range::default(),
                "Cannot use linked or external legal comments without an output path",
            );
        }
        for &loader in options.extension_to_loader.values() {
            let name = match loader {
                config::LoaderFile => "file",
                config::LoaderCopy => "copy",
                _ => continue,
            };
            log.add_error(None, Range::default(), format!("Cannot use the \"{name}\" loader without an output path"));
            break;
        }

        // Use the current directory as the output directory instead of an empty
        // string because external modules with relative paths need a base directory.
        options.abs_output_dir = to_string_like_go(real_fs.cwd()).into_owned();
    }

    if !build_opts.bundle {
        // Disallow bundle-only options when not bundling
        if options.external_settings.pre_resolve.has_matchers() || options.external_settings.post_resolve.has_matchers()
        {
            log.add_error(None, Range::default(), "Cannot use \"external\" without \"bundle\"");
        }
        if !options.package_aliases.is_empty() {
            log.add_error(None, Range::default(), "Cannot use \"alias\" without \"bundle\"");
        }
    } else if options.output_format == config::FormatPreserve {
        // If the format isn't specified, set the default format using the platform
        options.output_format = match options.platform {
            config::PlatformBrowser => config::FormatIIFE,
            config::PlatformNode => config::FormatCommonJS,
            config::PlatformNeutral => config::FormatESModule,
        };
    }

    // Set the output mode using other settings
    if build_opts.bundle {
        options.mode = config::ModeBundle;
    } else if options.output_format != config::FormatPreserve {
        options.mode = config::ModeConvertFormat;
    }

    // Automatically enable the "module" condition for better tree shaking
    if build_opts.conditions.is_none() && options.platform != config::PlatformNeutral {
        options.conditions.push("module".into());
    }

    // Code splitting is experimental and currently only enabled for ES6 modules
    if options.code_splitting && options.output_format != config::FormatESModule {
        log.add_error(None, Range::default(), "Splitting currently only works with the \"esm\" format");
    }
    if !options.ts_config_path.is_empty() && !options.ts_config_raw.is_empty() {
        log.add_error(None, Range::default(), "Cannot provide \"tsconfig\" as both a raw string and a path");
    }

    // If we aren't writing the output to the file system, then we can allow the
    // output paths to be the same as the input paths. This helps when serving.
    if !build_opts.write {
        options.allow_overwrite = true;
    }
    (options, entry_points)
}

pub(crate) struct RebuildArgs {
    pub caches: Arc<cache::CacheSet>,
    pub plugins: Arc<LoadedPlugins>,
    pub log_options: logger::OutputOptions,
    pub log_limit: isize,
    pub log_warnings: Vec<logger::Msg>,
    pub entry_points: Vec<bundler::EntryPoint>,
    pub build_opts: BuildOptions,
    pub write_to_stdout: bool,
    pub abs_output_dir: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct RebuildState {
    pub result: BuildResult,
    pub watch_data: Arc<fs::WatchData>,
}

pub(crate) fn rebuild_impl(
    args: &RebuildArgs,
    options: config::Options<'_>,
    old_hashes: &Hashes,
) -> (RebuildState, Hashes) {
    let log = stderr_log(args.log_options.clone(), args.log_limit);

    // All validation warnings are repeated for every rebuild
    for msg in &args.log_warnings {
        log.add_msg(msg.clone());
    }

    // Convert and validate the buildOpts
    let real_fs = fs::real_fs(fs::RealFSOptions {
        abs_working_dir: args.build_opts.abs_working_dir.as_bytes().to_vec(),
        want_watch_data: options.watch_mode,
        ..Default::default()
    })
    .unwrap_or_else(|err| panic!("{err}")); // This should already have been checked by the caller

    let mut result = BuildResult::default();
    let mut to_write_to_stdout = None;
    let mut timer = if api_helpers::use_timer() { helpers::Timer::new() } else { helpers::Timer::default() };

    // Scan over the bundle
    let cancel = options.cancel_flag.clone();
    let log_path_style = options.log_path_style;
    let bundle = bundler::scan_bundle(
        config::BuildCall,
        log.clone(),
        real_fs.clone(),
        args.caches.clone(),
        &args.entry_points,
        options,
        &mut timer,
    );
    let watch_data = Arc::new(real_fs.watch_data());
    let mut new_hashes = Hashes::new();

    // Stop now if there were errors
    let mut results = Vec::new();
    if !log.has_errors() {
        // Compile the bundle
        result.mangle_cache = clone_mangle_cache(&log, args.build_opts.mangle_cache.as_ref());
        let metafile;
        (results, metafile) =
            bundle.compile(log.clone(), &mut timer, result.mangle_cache.as_mut(), &mut linker::link_bundle);

        // Canceling a build generates a single error at the end of the build
        if config::CancelFlag::did_cancel(cancel.as_deref()) {
            log.add_error(None, Range::default(), "The build was canceled");
        }

        // Stop now if there were errors
        if !log.has_errors() {
            result.metafile = metafile;

            // Populate the results to return
            result.output_files.reserve(results.len());
            for item in &results {
                let path = if args.write_to_stdout { b"<stdout>".as_slice() } else { &item.abs_path };
                let hash_bytes = xxhash::sum64(&item.contents).to_le_bytes();
                let hash = go_std::base64::std_encode_to_string(&hash_bytes).trim_end_matches('=').to_owned();
                result.output_files.push(OutputFile {
                    // Note: Keep raw paths for file operations and live reload. The
                    // existing public API exposes file names as UTF-8 strings.
                    path: to_string_like_go(path).into_owned(),
                    // Note: Move these bytes into the result after writing below.
                    contents: Vec::new(),
                    hash: hash.clone(),
                });
                new_hashes.insert(path.to_vec(), hash);
            }
        }
    }

    // Write output files before "OnEnd" callbacks run so they can expect
    // output files to exist on the file system. "OnEnd" callbacks can be
    // used to move output files to a different location after the build.
    if args.build_opts.write {
        timer.begin("Write output files");
        if args.write_to_stdout {
            // Special-case writing to stdout
            if log.has_errors() {
                // No output is printed if there were any build errors
            } else if results.len() != 1 {
                log.add_error(
                    None,
                    Range::default(),
                    format!(
                        "Internal error: did not expect to generate {} files when writing to stdout",
                        results.len()
                    ),
                );
            } else {
                // Print this later on, at the end of the current function
                to_write_to_stdout = Some(results[0].contents.clone());
            }
        } else {
            // Delete old files that are no longer relevant
            let to_delete: Vec<_> = old_hashes.keys().filter(|p| !new_hashes.contains_key(*p)).collect();

            // Only write output files if there were no errors. See this issue
            // for why: https://github.com/evanw/esbuild/issues/3643
            let should_write_files = !log.has_errors();

            // Process all file operations in parallel
            for_each_file(results.len() + to_delete.len(), |i| {
                if let Some(item) = results.get(i) {
                    if !should_write_files {
                        return;
                    }
                    let _guard = FileOpenGuard::new();
                    if let Some(old_hash) = old_hashes.get(&item.abs_path) {
                        if Some(old_hash) == new_hashes.get(&item.abs_path)
                            && std::fs::read(fs::os_path(&item.abs_path))
                                .is_ok_and(|contents| contents == item.contents)
                        {
                            // Skip writing out files that haven't changed since last time
                            return;
                        }
                    }
                    write_file_with_create_dir(&log, real_fs.as_ref(), item);
                } else {
                    let _guard = FileOpenGuard::new();
                    let _ = std::fs::remove_file(fs::os_path(to_delete[i - results.len()]));
                }
            });
        }
        timer.end("Write output files");
    }

    for (file, item) in result.output_files.iter_mut().zip(results) {
        file.contents = item.contents;
    }

    // Only return the mangle cache for a successful build
    if log.has_errors() {
        result.mangle_cache = None;
    }

    // Populate the result object with the messages so far
    let msgs = log.peek();
    result.errors = convert_messages_to_public(logger::Error, &msgs, log_path_style);
    result.warnings = convert_messages_to_public(logger::Warning, &msgs, log_path_style);

    // Run any registered "OnEnd" callbacks now. These always run regardless of
    // whether the current build has been canceled or not. They can check for
    // errors by checking the error array in the build result, and canceled
    // builds should always have at least one error.
    timer.begin("On-end callbacks");
    for (plugin_name, on_end) in &args.plugins.on_end_callbacks {
        let (mut from_plugin, thrown) = on_end(&mut result);

        // Report errors and warnings generated by the plugin
        for msg in from_plugin.errors.iter_mut().chain(&mut from_plugin.warnings) {
            if msg.plugin_name.is_empty() {
                msg.plugin_name.clone_from(plugin_name);
            }
        }

        // Report errors thrown by the plugin itself
        if let Some(err) = thrown {
            from_plugin.errors.push(Message {
                plugin_name: plugin_name.clone(),
                text: err.to_string(),
                ..Default::default()
            });
        }

        // Log any errors and warnings generated above
        for msg in convert_errors_and_warnings_to_internal(&from_plugin.errors, &from_plugin.warnings) {
            log.add_msg(msg);
        }

        // Add the errors and warnings to the result object
        let failed = !from_plugin.errors.is_empty();
        result.errors.extend(from_plugin.errors);
        result.warnings.extend(from_plugin.warnings);

        // Stop if an "onEnd" callback failed. This counts as a build failure.
        if failed {
            break;
        }
    }
    timer.end("On-end callbacks");

    // Log timing information now that we're all done
    timer.log(&log);

    // End the log after "OnEnd" callbacks have added any additional errors and/or
    // warnings. This may print any warnings that were deferred up until this
    // point, as well as a message with the number of errors and/or warnings
    // omitted due to the configured log limit.
    log.done();

    // Only write to stdout after the log has been finalized. We want this output
    // to show up in the terminal after the message that was printed above.
    if let Some(bytes) = to_write_to_stdout {
        let _ = std::io::stdout().write_all(&bytes);
    }
    (RebuildState { result, watch_data }, new_hashes)
}

// Note: fs's own guard is private. Restore its descriptor budget even on early returns.
struct FileOpenGuard;
impl FileOpenGuard {
    fn new() -> Self {
        fs::before_file_open();
        Self
    }
}
impl std::ops::Drop for FileOpenGuard {
    fn drop(&mut self) {
        fs::after_file_close();
    }
}

// Note: Native threads are more expensive than goroutines. Use bounded
// parallelism for a large output directory and run inline on WebAssembly.
#[cfg(not(target_arch = "wasm32"))]
fn file_workers(count: usize) -> Option<usize> {
    // Avoid querying the OS for parallelism for the common case of a single output.
    (count > 1).then(|| std::thread::available_parallelism().map_or(1, usize::from).min(count))
}

fn for_each_file(count: usize, visit: impl Fn(usize) + Sync) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(workers) = file_workers(count) {
        std::thread::scope(|scope| {
            let visit = &visit;
            for worker in 1..workers {
                scope.spawn(move || (worker..count).step_by(workers).for_each(visit));
            }
            (0..count).step_by(workers).for_each(visit);
        });
        return;
    }
    (0..count).for_each(visit);
}

fn write_file_with_create_dir(log: &Log, real_fs: &dyn fs::FS, item: &graph::OutputFile) {
    if let Err(err) = fs::mkdir_all(real_fs, &real_fs.dir(&item.abs_path), 0o755) {
        log.add_error(None, Range::default(), format!("Failed to create output directory: {err}"));
    } else {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).write(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(if item.is_executable { 0o777 } else { 0o666 });
        }
        let path = &item.abs_path;
        let written =
            options.open(fs::os_path(path)).map_err(|err| fs::Error::path_error("open", path, &err)).and_then(
                |mut file| file.write_all(&item.contents).map_err(|err| fs::Error::path_error("write", path, &err)),
            );
        if let Err(err) = written {
            log.add_error(None, Range::default(), format!("Failed to write to output file: {err}"));
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn file_operation_boundaries() {
    use std::sync::Mutex;
    assert_eq!(file_workers(0), None);
    assert_eq!(file_workers(1), None);
    assert!((1..=2).contains(&file_workers(2).unwrap()));
    for count in [0, 1, 2, 3, 33] {
        let visited = Mutex::new(vec![0; count]);
        for_each_file(count, |i| visited.lock().unwrap()[i] += 1);
        assert_eq!(visited.into_inner().unwrap(), vec![1; count]);
    }
}
