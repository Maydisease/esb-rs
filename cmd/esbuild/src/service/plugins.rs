// Port of resolveKindToString, stringToResolveKind and convertPlugins in service.go.
use super::*;

fn resolve_kind_to_string(kind: api::ResolveKind) -> &'static str {
    match kind {
        api::ResolveEntryPoint => "entry-point",
        // JS
        api::ResolveJSImportStatement => "import-statement",
        api::ResolveJSRequireCall => "require-call",
        api::ResolveJSDynamicImport => "dynamic-import",
        api::ResolveJSRequireResolve => "require-resolve",
        // CSS
        api::ResolveCSSImportRule => "import-rule",
        api::ResolveCSSComposesFrom => "composes-from",
        api::ResolveCSSURLToken => "url-token",
        api::ResolveNone => panic!("Internal error"),
    }
}

fn string_to_resolve_kind(kind: &[u8]) -> Option<api::ResolveKind> {
    Some(match kind {
        b"entry-point" => api::ResolveEntryPoint,
        // JS
        b"import-statement" => api::ResolveJSImportStatement,
        b"require-call" => api::ResolveJSRequireCall,
        b"dynamic-import" => api::ResolveJSDynamicImport,
        b"require-resolve" => api::ResolveJSRequireResolve,
        // CSS
        b"import-rule" => api::ResolveCSSImportRule,
        b"composes-from" => api::ResolveCSSComposesFrom,
        b"url-token" => api::ResolveCSSURLToken,
        _ => return None,
    })
}

struct FilteredCallback {
    filter: config::Regexp,
    plugin_name: String,
    namespace: String,
    id: isize,
}

fn filtered_callbacks(plugin_name: &str, kind: &str, items: &[Value]) -> Result<Vec<FilteredCallback>, String> {
    let mut result = Vec::with_capacity(items.len());
    for item in items {
        let item = item.object();
        let filter = config::compile_filter_for_plugin(plugin_name, kind, field(item, "filter").raw())?;
        result.push(FilteredCallback {
            plugin_name: plugin_name.into(),
            id: field(item, "id").int(),
            filter,
            namespace: field(item, "namespace").text(),
        });
    }
    Ok(result)
}

fn matching_ids(callbacks: &[FilteredCallback], path: &str, namespace: &str) -> Vec<Value> {
    let apply_path = logger::Path { text: path.as_bytes().to_vec(), namespace: namespace.into(), ..Default::default() };
    let mut ids = Vec::new();
    for item in callbacks {
        if config::plugin_applies_to_path(&apply_path, &item.filter, &item.namespace) {
            ids.push(Value::Int(item.id));
        }
    }
    ids
}

fn plugin_name_from_id(callbacks: &[FilteredCallback], reply: &Object) -> String {
    if let Value::Int(id) = field(reply, "id") {
        for item in callbacks {
            if item.id == *id {
                return item.plugin_name.clone();
            }
        }
    }
    String::new()
}

fn plugin_data(map: &Object) -> Option<api::PluginData> {
    if let Value::Int(value) = field(map, "pluginData") {
        Some(Arc::new(*value))
    } else {
        None
    }
}

fn encode_plugin_data(data: Option<api::PluginData>) -> Value {
    data.and_then(|value| value.downcast_ref::<isize>().copied()).map_or(Value::Null, Value::Int)
}

fn encode_with(attributes: HashMap<String, String>) -> Value {
    Value::Map(attributes.into_iter().map(|(k, v)| (k.into_bytes(), Value::String(v.into_bytes()))).collect())
}

fn watch_paths(reply: &Object, key: &str) -> Option<Vec<String>> {
    if let Value::Array(values) = field(reply, key) {
        Some(decode_string_array(values))
    } else {
        None
    }
}

// Note: cli_helpers and api still export separate Loader enums.
fn convert_loader(loader: cli_helpers::Loader) -> api::Loader {
    match loader {
        cli_helpers::LoaderNone => api::LoaderNone,
        cli_helpers::LoaderBase64 => api::LoaderBase64,
        cli_helpers::LoaderBinary => api::LoaderBinary,
        cli_helpers::LoaderCopy => api::LoaderCopy,
        cli_helpers::LoaderCSS => api::LoaderCSS,
        cli_helpers::LoaderDataURL => api::LoaderDataURL,
        cli_helpers::LoaderDefault => api::LoaderDefault,
        cli_helpers::LoaderEmpty => api::LoaderEmpty,
        cli_helpers::LoaderFile => api::LoaderFile,
        cli_helpers::LoaderGlobalCSS => api::LoaderGlobalCSS,
        cli_helpers::LoaderJS => api::LoaderJS,
        cli_helpers::LoaderJSON => api::LoaderJSON,
        cli_helpers::LoaderJSX => api::LoaderJSX,
        cli_helpers::LoaderLocalCSS => api::LoaderLocalCSS,
        cli_helpers::LoaderText => api::LoaderText,
        cli_helpers::LoaderTS => api::LoaderTS,
        cli_helpers::LoaderTSX => api::LoaderTSX,
    }
}

impl ServiceType {
    pub(super) fn convert_plugins(
        self: &Arc<Self>,
        key: isize,
        js_plugins: &[Value],
        active_build: &Arc<ActiveBuild>,
    ) -> Result<(Vec<api::Plugin>, bool), String> {
        let mut on_resolve_callbacks = Vec::new();
        let mut on_load_callbacks = Vec::new();
        let mut has_on_end = false;
        for plugin in js_plugins {
            let plugin = plugin.object();
            let name = field(plugin, "name").text();
            if field(plugin, "onEnd").boolean() {
                has_on_end = true;
            }
            on_resolve_callbacks.extend(filtered_callbacks(&name, "onResolve", field(plugin, "onResolve").array())?);
            on_load_callbacks.extend(filtered_callbacks(&name, "onLoad", field(plugin, "onLoad").array())?);
        }

        // We want to minimize the amount of IPC traffic. Instead of adding one Go
        // plugin for every JavaScript plugin, we just add a single Go plugin that
        // proxies the plugin queries to the list of JavaScript plugins in the host.
        let service = self.clone();
        let active_build = active_build.clone();
        let on_resolve_callbacks = Arc::new(on_resolve_callbacks);
        let on_load_callbacks = Arc::new(on_load_callbacks);
        let plugin = api::Plugin {
            name: "JavaScript plugins".into(),
            setup: Arc::new(move |build| {
                // Note: PluginBuild borrows the options. Only retain its owned resolve function.
                active_build.state.lock().unwrap().plugin_resolve = Some(build.resolve.clone());

                // Always register "OnStart" to clear "pluginData"
                let start_service = service.clone();
                build.on_start(move || {
                    let request = obj([("command", string("on-start")), ("key", Value::Int(key))]);
                    let Some(Value::Map(reply)) = start_service.send_request(request) else {
                        return (api::OnStartResult::default(), Some(service_stopped()));
                    };
                    (
                        api::OnStartResult {
                            errors: decode_messages(field(&reply, "errors").array()),
                            warnings: decode_messages(field(&reply, "warnings").array()),
                        },
                        None,
                    )
                });

                // Only register "OnResolve" if needed
                if !on_resolve_callbacks.is_empty() {
                    let callbacks = on_resolve_callbacks.clone();
                    let service = service.clone();
                    build.on_resolve(
                        api::OnResolveOptions { filter: ".*".into(), ..Default::default() },
                        move |args| {
                            let ids = matching_ids(&callbacks, &args.path, &args.namespace);
                            let mut result = api::OnResolveResult::default();
                            if ids.is_empty() {
                                return (result, None);
                            }
                            let request = obj([
                                ("command", string("on-resolve")),
                                ("key", Value::Int(key)),
                                ("ids", Value::Array(ids)),
                                ("path", string(args.path)),
                                ("importer", string(args.importer)),
                                ("namespace", string(args.namespace)),
                                ("resolveDir", string(args.resolve_dir)),
                                ("kind", string(resolve_kind_to_string(args.kind))),
                                ("pluginData", encode_plugin_data(args.plugin_data)),
                                ("with", encode_with(args.with)),
                            ]);
                            let Some(Value::Map(reply)) = service.send_request(request) else {
                                return (result, Some(service_stopped()));
                            };
                            result.plugin_name = plugin_name_from_id(&callbacks, &reply);
                            if let Value::String(_) = field(&reply, "error") {
                                return (result, Some(Arc::new(io::Error::other(field(&reply, "error").text()))));
                            }
                            if let Value::String(_) = field(&reply, "pluginName") {
                                result.plugin_name = field(&reply, "pluginName").text();
                            }
                            result.path = field(&reply, "path").text();
                            result.namespace = field(&reply, "namespace").text();
                            result.suffix = field(&reply, "suffix").text();
                            result.external = field(&reply, "external").boolean();
                            if let Value::Bool(value) = field(&reply, "sideEffects") {
                                result.side_effects = if *value { api::SideEffectsTrue } else { api::SideEffectsFalse };
                            }
                            result.plugin_data = plugin_data(&reply);
                            result.errors = decode_messages(field(&reply, "errors").array());
                            result.warnings = decode_messages(field(&reply, "warnings").array());
                            result.watch_files = watch_paths(&reply, "watchFiles");
                            result.watch_dirs = watch_paths(&reply, "watchDirs");
                            (result, None)
                        },
                    );
                }

                // Only register "OnLoad" if needed
                if !on_load_callbacks.is_empty() {
                    let callbacks = on_load_callbacks.clone();
                    let service = service.clone();
                    build.on_load(api::OnLoadOptions { filter: ".*".into(), ..Default::default() }, move |args| {
                        let ids = matching_ids(&callbacks, &args.path, &args.namespace);
                        let mut result = api::OnLoadResult::default();
                        if ids.is_empty() {
                            return (result, None);
                        }
                        let request = obj([
                            ("command", string("on-load")),
                            ("key", Value::Int(key)),
                            ("ids", Value::Array(ids)),
                            ("path", string(args.path)),
                            ("namespace", string(args.namespace)),
                            ("suffix", string(args.suffix)),
                            ("pluginData", encode_plugin_data(args.plugin_data)),
                            ("with", encode_with(args.with)),
                        ]);
                        let Some(Value::Map(reply)) = service.send_request(request) else {
                            return (result, Some(service_stopped()));
                        };
                        result.plugin_name = plugin_name_from_id(&callbacks, &reply);
                        if let Value::String(_) = field(&reply, "error") {
                            return (result, Some(Arc::new(io::Error::other(field(&reply, "error").text()))));
                        }
                        if let Value::String(_) = field(&reply, "pluginName") {
                            result.plugin_name = field(&reply, "pluginName").text();
                        }
                        if let Value::String(loader) = field(&reply, "loader") {
                            match cli_helpers::parse_loader(loader) {
                                Ok(loader) => result.loader = convert_loader(loader),
                                Err(err) => return (result, Some(Arc::new(io::Error::other(err.text)))),
                            }
                        }
                        if let Value::Bytes(contents) = field(&reply, "contents") {
                            result.contents = Some(contents.as_slice().into());
                        }
                        result.resolve_dir = field(&reply, "resolveDir").text();
                        result.plugin_data = plugin_data(&reply);
                        result.errors = decode_messages(field(&reply, "errors").array());
                        result.warnings = decode_messages(field(&reply, "warnings").array());
                        result.watch_files = decode_string_array(field(&reply, "watchFiles").array());
                        result.watch_dirs = decode_string_array(field(&reply, "watchDirs").array());
                        (result, None)
                    });
                }
                // onDispose runs on the host after the "dispose" response (lib/shared/common.ts).
            }),
        };
        Ok((vec![plugin], has_on_end))
    }
}

pub(super) fn plugin_resolve(resolve: api::ResolveCallback, id: u32, request: &Object) -> Vec<u8> {
    let path = field(request, "path").text();
    let mut options = api::ResolveOptions {
        plugin_name: field(request, "pluginName").text(),
        importer: field(request, "importer").text(),
        namespace: field(request, "namespace").text(),
        resolve_dir: field(request, "resolveDir").text(),
        ..Default::default()
    };
    if let Value::String(kind) = field(request, "kind") {
        let Some(kind) = string_to_resolve_kind(kind) else {
            return encode_error_packet(id, format!("Invalid kind: {}", go_std::strconv::quote(kind)));
        };
        options.kind = kind;
    }
    options.plugin_data = plugin_data(request);
    if let Value::Map(with) = field(request, "with") {
        options.with = with.iter().map(|(k, v)| (String::from_utf8_lossy(k).into_owned(), v.text())).collect();
    }

    let result = resolve(&path, options);
    response(
        id,
        obj([
            ("errors", encode_messages(&result.errors)),
            ("warnings", encode_messages(&result.warnings)),
            ("path", string(result.path)),
            ("external", Value::Bool(result.external)),
            ("sideEffects", Value::Bool(result.side_effects)),
            ("namespace", string(result.namespace)),
            ("suffix", string(result.suffix)),
            ("pluginData", encode_plugin_data(result.plugin_data)),
        ]),
    )
}
