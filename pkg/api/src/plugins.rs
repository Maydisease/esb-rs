// Port of the Plugin API in "pkg/api/api_impl.go".

use std::sync::{Arc, Mutex, OnceLock};

use go_std::{strconv::quote_str, utf8::to_string_like_go};

use crate::api_impl::*;
use crate::*;

struct PluginImpl {
    log: logger::Log,
    fs: Arc<dyn fs::FS>,
    plugin: Mutex<config::Plugin>,
}

impl PluginImpl {
    fn on_start(&self, callback: OnStartCallback) {
        let mut plugin = self.plugin.lock().unwrap();
        let name = plugin.name.clone();
        plugin.on_start.push(config::OnStart {
            name,
            callback: Arc::new(move || {
                let (response, err) = callback();
                if err.is_some() {
                    return config::OnStartResult { thrown_error: err, ..Default::default() };
                }

                // Convert log messages
                config::OnStartResult {
                    msgs: convert_errors_and_warnings_to_internal(&response.errors, &response.warnings),
                    ..Default::default()
                }
            }),
        });
    }
}

fn import_kind_to_resolve_kind(kind: ast::ImportKind) -> ResolveKind {
    match kind {
        ast::ImportEntryPoint => ResolveEntryPoint,
        ast::ImportStmt => ResolveJSImportStatement,
        ast::ImportRequire => ResolveJSRequireCall,
        ast::ImportDynamic => ResolveJSDynamicImport,
        ast::ImportRequireResolve => ResolveJSRequireResolve,
        ast::ImportAt => ResolveCSSImportRule,
        ast::ImportComposesFrom => ResolveCSSComposesFrom,
        ast::ImportURL => ResolveCSSURLToken,
    }
}

fn resolve_kind_to_import_kind(kind: ResolveKind) -> ast::ImportKind {
    match kind {
        ResolveEntryPoint => ast::ImportEntryPoint,
        ResolveJSImportStatement => ast::ImportStmt,
        ResolveJSRequireCall => ast::ImportRequire,
        ResolveJSDynamicImport => ast::ImportDynamic,
        ResolveJSRequireResolve => ast::ImportRequireResolve,
        ResolveCSSImportRule => ast::ImportAt,
        ResolveCSSComposesFrom => ast::ImportComposesFrom,
        ResolveCSSURLToken => ast::ImportURL,
        ResolveNone => panic!("Internal error"),
    }
}

impl PluginImpl {
    fn on_resolve(&self, options: OnResolveOptions, callback: OnResolveCallback) {
        let mut plugin = self.plugin.lock().unwrap();
        let name = plugin.name.clone();
        let filter = match config::compile_filter_for_plugin(&name, "OnResolve", &options.filter) {
            Ok(filter) => filter,
            Err(err) => {
                self.log.add_error(None, logger::Range::default(), err);
                return;
            }
        };

        let log = self.log.clone();
        let fs = self.fs.clone();
        plugin.on_resolve.push(config::OnResolve {
            name: name.clone(),
            filter,
            namespace: options.namespace,
            callback: Arc::new(move |args| {
                let (response, mut err) = callback(OnResolveArgs {
                    path: args.path,
                    // Note: The public plugin API uses UTF-8 strings for paths.
                    importer: to_string_like_go(&args.importer.text).into_owned(),
                    namespace: args.importer.namespace,
                    resolve_dir: args.resolve_dir,
                    kind: import_kind_to_resolve_kind(args.kind),
                    plugin_data: args.plugin_data,
                    with: args.with.decode_into_map(),
                });
                let mut result = config::OnResolveResult {
                    plugin_name: response.plugin_name,
                    abs_watch_files: validate_paths_array(
                        &log,
                        fs.as_ref(),
                        &name,
                        response.watch_files.as_deref().unwrap_or_default(),
                        "watch file",
                    ),
                    abs_watch_dirs: validate_paths_array(
                        &log,
                        fs.as_ref(),
                        &name,
                        response.watch_dirs.as_deref().unwrap_or_default(),
                        "watch directory",
                    ),
                    ..Default::default()
                };

                // Restrict the suffix to start with "?" or "#" for now to match esbuild's behavior
                if err.is_none() && !response.suffix.is_empty() && !response.suffix.starts_with(['?', '#']) {
                    err = Some(Arc::new(std::io::Error::other(format!(
                        "Invalid path suffix {} returned from plugin (must start with \"?\" or \"#\")",
                        quote_str(&response.suffix)
                    ))));
                }
                if err.is_some() {
                    result.thrown_error = err;
                    return result;
                }

                result.path = logger::Path {
                    text: response.path.into_bytes(),
                    namespace: response.namespace,
                    ignored_suffix: response.suffix,
                    ..Default::default()
                };
                result.external = response.external;
                result.is_side_effect_free = response.side_effects == SideEffectsFalse;
                result.plugin_data = response.plugin_data;

                // Convert log messages
                result.msgs = convert_errors_and_warnings_to_internal(&response.errors, &response.warnings);

                // Warn if the plugin returned things without resolving the path
                if result.path.text.is_empty() && !result.external {
                    let what = if !result.path.namespace.is_empty() {
                        "namespace"
                    } else if !result.path.ignored_suffix.is_empty() {
                        "suffix"
                    } else if result.plugin_data.is_some() {
                        "pluginData"
                    } else if response.watch_files.is_some() {
                        "watchFiles"
                    } else if response.watch_dirs.is_some() {
                        "watchDirs"
                    } else {
                        ""
                    };
                    if !what.is_empty() {
                        let mut what = what.to_owned();
                        let mut path = "path";
                        if logger::api() == logger::GoAPI {
                            what[..1].make_ascii_uppercase();
                            path = "Path";
                        }
                        result.msgs.push(logger::Msg {
                            kind: logger::Warning,
                            data: logger::MsgData {
                                text: format!("Returning \"{what}\" doesn't do anything when \"{path}\" is empty"),
                                ..Default::default()
                            },
                            ..Default::default()
                        });
                    }
                }
                result
            }),
        });
    }

    fn on_load(&self, options: OnLoadOptions, callback: OnLoadCallback) {
        let mut plugin = self.plugin.lock().unwrap();
        let name = plugin.name.clone();
        let filter = match config::compile_filter_for_plugin(&name, "OnLoad", &options.filter) {
            Ok(filter) => filter,
            Err(err) => {
                self.log.add_error(None, logger::Range::default(), err);
                return;
            }
        };

        let log = self.log.clone();
        let fs = self.fs.clone();
        plugin.on_load.push(config::OnLoad {
            name: String::new(),
            filter,
            namespace: options.namespace,
            callback: Arc::new(move |args| {
                let (response, err) = callback(OnLoadArgs {
                    path: to_string_like_go(&args.path.text).into_owned(),
                    namespace: args.path.namespace,
                    plugin_data: args.plugin_data,
                    suffix: args.path.ignored_suffix,
                    with: args.path.import_attributes.decode_into_map(),
                });
                let mut result = config::OnLoadResult {
                    plugin_name: response.plugin_name,
                    abs_watch_files: validate_paths_array(
                        &log,
                        fs.as_ref(),
                        &name,
                        &response.watch_files,
                        "watch file",
                    ),
                    abs_watch_dirs: validate_paths_array(
                        &log,
                        fs.as_ref(),
                        &name,
                        &response.watch_dirs,
                        "watch directory",
                    ),
                    ..Default::default()
                };
                if err.is_some() {
                    result.thrown_error = err;
                    return result;
                }

                result.contents = response.contents;
                result.loader = validate_loader(response.loader);
                result.plugin_data = response.plugin_data;
                let path_kind = format!("resolve directory path for plugin {}", quote_str(&name));
                result.abs_resolve_dir = validate_path(&log, fs.as_ref(), &response.resolve_dir, &path_kind);

                // Convert log messages
                result.msgs = convert_errors_and_warnings_to_internal(&response.errors, &response.warnings);
                result
            }),
        });
    }
}

// Note: Keep just the fields needed by the callbacks. Capturing the plugin
// itself here would create a reference cycle through its callback list.
fn validate_paths_array(
    log: &logger::Log,
    fs: &dyn fs::FS,
    plugin_name: &str,
    paths: &[String],
    name: &str,
) -> Vec<String> {
    let mut paths_out = Vec::new();
    if !paths.is_empty() {
        let path_kind = format!("{name} path for plugin {}", quote_str(plugin_name));
        for rel_path in paths {
            let abs_path = validate_path(log, fs, rel_path, &path_kind);
            if !abs_path.is_empty() {
                paths_out.push(abs_path);
            }
        }
    }
    paths_out
}

// Note: A resolver only reads this subset of the validated options. Leave out
// all references to the build arena so a plugin can call resolve on any thread.
fn resolver_options(options: &config::Options<'_>) -> config::Options<'static> {
    config::Options {
        extension_to_loader: options.extension_to_loader.clone(),
        extension_order: options.extension_order.clone(),
        conditions: options.conditions.clone(),
        platform: options.platform,
        main_fields: options.main_fields.clone(),
        abs_node_paths: options.abs_node_paths.clone(),
        external_settings: options.external_settings.clone(),
        external_packages: options.external_packages,
        package_aliases: options.package_aliases.clone(),
        log_path_style: options.log_path_style,
        preserve_symlinks: options.preserve_symlinks,
        output_format: options.output_format,
        unsupported_js_features: options.unsupported_js_features,
        ts_config_path: options.ts_config_path.clone(),
        ts_config_raw: options.ts_config_raw.clone(),
        ..Default::default()
    }
}

struct ResolveState {
    options: config::Options<'static>,
    main_fields_explicit: bool,
    overrides: logger::Overrides,
    plugins: Vec<config::Plugin>,
}

#[derive(Clone, Default)]
pub(crate) struct LoadedPlugins {
    pub(crate) plugins: Vec<config::Plugin>,
    pub(crate) on_end_callbacks: Vec<(String, OnEndCallback)>,
    pub(crate) on_dispose_callbacks: Vec<OnDisposeCallback>,
    options_for_resolve: Arc<OnceLock<ResolveState>>,
}

impl LoadedPlugins {
    // This is called after the build options have been validated
    pub(crate) fn finalize_build_options(&self, options: &mut config::Options<'_>, build_opts: &BuildOptions) {
        options.plugins = self.plugins.clone();
        if !self.plugins.is_empty() {
            self.options_for_resolve.get_or_init(|| ResolveState {
                options: resolver_options(options),
                main_fields_explicit: build_opts.main_fields.is_some(),
                overrides: Some(Arc::new(validate_log_overrides(&build_opts.log_override))),
                plugins: self.plugins.clone(),
            });
        }
    }
}

pub(crate) fn load_plugins(
    initial_options: &mut BuildOptions,
    fs: Arc<dyn fs::FS>,
    log: logger::Log,
    caches: Arc<cache::CacheSet>,
) -> LoadedPlugins {
    // Clone the plugin array to guard against mutation during iteration
    let clone = initial_options.plugins.clone();
    let mut loaded = LoadedPlugins::default();
    let on_end_callbacks = Mutex::new(Vec::new());
    let on_dispose_callbacks = Mutex::new(Vec::new());

    for (i, item) in clone.into_iter().enumerate() {
        if item.name.is_empty() {
            log.add_error(None, logger::Range::default(), format!("Plugin at index {i} is missing a name"));
            continue;
        }

        let plugin = PluginImpl {
            fs: fs.clone(),
            log: log.clone(),
            plugin: Mutex::new(config::Plugin { name: item.name.clone(), ..Default::default() }),
        };

        // Note: A callback can retain its own resolve function. Use a weak
        // reference back to the context's plugin list to avoid a cycle. A
        // detached resolve callback loses its resolver when the last context
        // owner is dropped and gets the same error as a call during setup.
        let options_for_resolve = Arc::downgrade(&loaded.options_for_resolve);
        let name = item.name.clone();
        let fs = fs.clone();
        let caches = caches.clone();
        let resolve = move |path: &str, options: ResolveOptions| {
            let mut result = ResolveResult::default();

            // If options are missing, then this is being called before plugin setup
            // has finished. That isn't allowed because plugin setup is allowed to
            // change the initial options object, which can affect path resolution.
            let state = options_for_resolve.upgrade();
            let Some(state) = state.as_ref().and_then(|state| state.get()) else {
                result.errors.push(Message {
                    text: "Cannot call \"resolve\" before plugin setup has completed".into(),
                    ..Default::default()
                });
                return result;
            };

            if options.kind == ResolveNone {
                result.errors.push(Message {
                    text: "Must specify \"kind\" when calling \"resolve\"".into(),
                    ..Default::default()
                });
                return result;
            }

            // Make a new resolver so it has its own log
            let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, state.overrides.clone());
            let mut options_clone = resolver_options(&state.options);
            let resolver = resolver::new_resolver_with_main_fields(
                config::BuildCall,
                fs.clone(),
                log.clone(),
                caches.clone(),
                &mut options_clone,
                state.main_fields_explicit,
            );

            // Make sure the resolve directory is an absolute path, which can fail
            let abs_resolve_dir = validate_path(&log, fs.as_ref(), &options.resolve_dir, "resolve directory");
            if log.has_errors() {
                let msgs = log.done();
                result.errors = convert_messages_to_public(logger::Error, &msgs, options_clone.log_path_style);
                result.warnings = convert_messages_to_public(logger::Warning, &msgs, options_clone.log_path_style);
                return result;
            }

            // Run path resolution
            let kind = resolve_kind_to_import_kind(options.kind);
            let (resolve_result, _, _) = bundler::run_on_resolve_plugins(
                &state.plugins,
                &resolver,
                &log,
                fs.as_ref(),
                &caches.fs_cache,
                None,                     // importSource
                logger::Range::default(), // importPathRange
                &logger::Path {
                    text: options.importer.into_bytes(),
                    namespace: options.namespace,
                    ..Default::default()
                },
                path.as_bytes(),
                &logger::encode_import_attributes(&options.with),
                kind,
                abs_resolve_dir.as_bytes(),
                options.plugin_data,
                options_clone.log_path_style,
            );
            let msgs = log.done();

            // Populate the result
            result.errors = convert_messages_to_public(logger::Error, &msgs, options_clone.log_path_style);
            result.warnings = convert_messages_to_public(logger::Warning, &msgs, options_clone.log_path_style);
            if let Some(resolved) = resolve_result {
                result.path = to_string_like_go(&resolved.path_pair.primary.text).into_owned();
                result.external = resolved.path_pair.is_external;
                result.side_effects = resolved.primary_side_effects_data.is_none();
                result.namespace = resolved.path_pair.primary.namespace;
                result.suffix = resolved.path_pair.primary.ignored_suffix;
                result.plugin_data = resolved.plugin_data;
            } else if result.errors.is_empty() {
                // Always fail with at least one error
                let plugin_name = if options.plugin_name.is_empty() { &name } else { &options.plugin_name };
                let (text, _, notes) = bundler::resolve_failure_error_text_suggestion_notes(
                    &resolver,
                    path.as_bytes(),
                    kind,
                    plugin_name,
                    fs.as_ref(),
                    abs_resolve_dir.as_bytes(),
                    state.options.platform,
                    &logger::PrettyPaths::default(),
                    b"",
                    options_clone.log_path_style,
                );
                result.errors = convert_messages_to_public(
                    logger::Error,
                    &[logger::Msg {
                        data: logger::MsgData { text, ..Default::default() },
                        notes,
                        ..Default::default()
                    }],
                    options_clone.log_path_style,
                );
            }
            result
        };

        let on_end = |callback| on_end_callbacks.lock().unwrap().push((item.name.clone(), callback));
        let on_dispose = |callback| on_dispose_callbacks.lock().unwrap().push(callback);

        (item.setup)(&mut PluginBuild {
            initial_options,
            resolve: Arc::new(resolve),
            on_start: Arc::new(|callback| plugin.on_start(callback)),
            on_end: Arc::new(on_end),
            on_dispose: Arc::new(on_dispose),
            on_resolve: Arc::new(|options, callback| plugin.on_resolve(options, callback)),
            on_load: Arc::new(|options, callback| plugin.on_load(options, callback)),
        });

        loaded.plugins.push(plugin.plugin.into_inner().unwrap());
    }

    loaded.on_end_callbacks = on_end_callbacks.into_inner().unwrap();
    loaded.on_dispose_callbacks = on_dispose_callbacks.into_inner().unwrap();
    loaded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_watch_paths_and_callback_lifetimes() {
        let fs = fs::mock_fs::<&str, &str>([], fs::MockUnix, b"/");
        let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
        let token = Arc::new(());
        let weak = Arc::downgrade(&token);
        let mut opts = BuildOptions {
            plugins: vec![Plugin {
                name: "owner".into(),
                setup: Arc::new(move |b| {
                    let token = token.clone();
                    let resolve = b.resolve.clone();
                    b.on_resolve(OnResolveOptions { filter: ".".into(), ..Default::default() }, move |_| {
                        let _keep = (&token, &resolve);
                        (
                            OnResolveResult {
                                watch_files: Some(vec!["a/../b".into(), "".into()]),
                                watch_dirs: Some(vec!["/other".into()]),
                                ..Default::default()
                            },
                            Some(Arc::new(std::io::Error::other("test"))),
                        )
                    });
                    b.on_load(OnLoadOptions { filter: ".".into(), ..Default::default() }, |_| {
                        (
                            OnLoadResult {
                                contents: Some(vec![0, 255].into()),
                                resolve_dir: "foo".into(),
                                watch_files: vec!["x".into(), "../y".into()],
                                watch_dirs: vec![".".into()],
                                ..Default::default()
                            },
                            None,
                        )
                    });
                }),
            }],
            ..Default::default()
        };
        let plugins = load_plugins(&mut opts, fs, log, Arc::new(cache::make_cache_set()));
        plugins.finalize_build_options(&mut config::Options::default(), &opts);
        drop(opts);
        let p = &plugins.plugins[0];
        let resolved = (p.on_resolve[0].callback)(Default::default());
        assert_eq!(resolved.thrown_error.unwrap().to_string(), "test");
        assert_eq!(resolved.abs_watch_files, ["/b"]);
        assert_eq!(resolved.abs_watch_dirs, ["/other"]);
        let loaded = (p.on_load[0].callback)(Default::default());
        assert_eq!(loaded.contents.unwrap().as_bytes(), [0, 255]);
        assert_eq!(loaded.abs_resolve_dir, "/foo");
        assert_eq!(loaded.abs_watch_files, ["/x", "/y"]);
        assert_eq!(loaded.abs_watch_dirs, ["/"]);
        assert!(weak.upgrade().is_some());
        drop(plugins);
        assert!(weak.upgrade().is_none());
    }
}
