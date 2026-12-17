//! Port of esbuild's "internal/resolver/resolver.go".

use js_ast::{Expr, E};
use logger::{Loc, MsgData, Path, PrettyPaths, Range, Source};
use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};

use crate::{dataurl::*, package_json::*, tsconfig_json::*, yarnpnp::*};
use go_std::strconv::quote;
use std::collections::HashMap;

mod directories;
mod files;
mod packages;
use directories::ParseError;
use packages::FinalizeImportsExportsKind;
pub use packages::BUILT_IN_NODE_MODULES;

type FileResult = Option<(PathPair, Option<fs::DifferentCase>)>;
type PackageResult = Option<(PathPair, Option<fs::DifferentCase>, Option<SideEffectsData>)>;

fn file_path(path: &[u8]) -> Path {
    Path { text: path.to_vec(), namespace: "file".into(), ..Default::default() }
}

pub fn default_main_fields(platform: config::Platform) -> &'static [&'static str] {
    match platform {
        // Note that this means if a package specifies "main", "module", and
        // "browser" then "browser" will win out over "module". This is the
        // same behavior as webpack: https://github.com/webpack/webpack/issues/4674.
        //
        // This is deliberate because the presence of the "browser" field is a
        // good signal that the "module" field may have non-browser stuff in it,
        // which will crash or fail to be bundled when targeting the browser.
        config::PlatformBrowser => &["browser", "module", "main"],
        // Note that this means if a package specifies "module" and "main", the ES6
        // module will not be selected. This means tree shaking will not work when
        // targeting node environments.
        //
        // This is unfortunately necessary for compatibility. Some packages
        // incorrectly treat the "module" field as "code for the browser". It
        // actually means "code for ES6 environments" which includes both node
        // and the browser.
        //
        // For example, the package "@firebase/app" prints a warning on startup about
        // the bundler incorrectly using code meant for the browser if the bundler
        // selects the "module" field instead of the "main" field.
        //
        // If you want to enable tree shaking when targeting node, you will have to
        // configure the main fields to be "module" and then "main". Keep in mind
        // that some packages may break if you do this.
        config::PlatformNode => &["main", "module"],
        // The neutral platform is for people that don't want esbuild to try to
        // pick good defaults for their platform. In that case, the list of main
        // fields is empty by default. You must explicitly configure it yourself.
        config::PlatformNeutral => &[],
    }
}

// These are the main fields to use when the "main fields" setting is configured
// to something unusual, such as something without the "main" field.
pub const MAIN_FIELDS_FOR_FAILURE: &[&str] = &["main", "module"];

// Path resolution is a mess. One tricky issue is the "module" override for the
// "main" field in "package.json" files. Bundlers generally prefer "module" over
// "main" but that breaks packages that export a function in "main" for use with
// "require()", since resolving to "module" means an object will be returned. We
// attempt to handle this automatically by having import statements resolve to
// "module" but switch that out later for "main" if "require()" is used too.
#[derive(Clone, Default, Debug)]
pub struct PathPair {
    // Either secondary will be empty, or primary will be "module" and secondary
    // will be "main"
    pub primary: Path,
    pub secondary: Path,
    pub is_external: bool,
}

impl PathPair {
    fn iter_mut(&mut self) -> impl Iterator<Item = &mut Path> {
        let secondary = self.has_secondary().then_some(&mut self.secondary);
        std::iter::once(&mut self.primary).chain(secondary)
    }

    pub fn has_secondary(&self) -> bool {
        !self.secondary.text.is_empty()
    }
}

#[derive(Clone, Default, Debug)]
pub struct SideEffectsData {
    pub source: Option<Arc<Source>>,
    // If non-empty, this false value came from a plugin
    pub plugin_name: String,
    pub range: logger::Range,
    // If true, "sideEffects" was an array. If false, "sideEffects" was false.
    pub is_side_effects_array_in_json: bool,
}

#[derive(Clone, Default)]
pub struct ResolveResult {
    pub path_pair: PathPair,
    // If this was resolved by a plugin, the plugin gets to store its data here
    pub plugin_data: Option<Arc<dyn std::any::Any + Send + Sync>>,
    pub different_case: Option<fs::DifferentCase>,
    // If present, any ES6 imports to this file can be considered to have no side
    // effects. This means they should be removed if unused.
    pub primary_side_effects_data: Option<SideEffectsData>,
    // These are from "tsconfig.json"
    pub ts_config_jsx: config::TSConfigJSX,
    pub ts_config: Option<config::TSConfig>,
    pub ts_always_strict: Option<Arc<config::TSAlwaysStrict>>,
    // This is the "type" field from "package.json"
    pub module_type_data: js_ast::ModuleTypeData,
}

impl ResolveResult {
    fn primary(primary: Path) -> Self {
        Self { path_pair: PathPair { primary, ..Default::default() }, ..Default::default() }
    }
    fn external(text: &[u8]) -> Self {
        let mut result = Self::primary(Path { text: text.to_vec(), ..Default::default() });
        result.path_pair.is_external = true;
        result
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SuggestionRange {
    #[default]
    Full,
    End,
}

#[derive(Clone, Default, Debug)]
pub struct DebugMeta {
    pub notes: Vec<MsgData>,
    pub suggestion_text: String,
    pub suggestion_message: String,
    pub suggestion_range: SuggestionRange,
    pub modified_import_path: Vec<u8>,
}

impl DebugMeta {
    pub fn log_error_msg(
        &self,
        log: &logger::Log,
        source: Option<&Source>,
        r: Range,
        text: &str,
        suggestion: &str,
        notes: &[MsgData],
    ) {
        let mut tracker = logger::make_line_column_tracker(source);
        let mut all_notes = self.notes.clone();
        if source.is_some() && !self.suggestion_message.is_empty() {
            let suggestion_range = if self.suggestion_range == SuggestionRange::End {
                Range { loc: Loc { start: r.end() - 1 }, len: 0 }
            } else {
                r
            };
            let mut data = tracker.msg_data(suggestion_range, &self.suggestion_message);
            if let Some(loc) = &mut data.location {
                loc.suggestion.clone_from(&self.suggestion_text);
            }
            all_notes.push(data);
        }
        all_notes.extend_from_slice(notes);
        let mut msg = logger::Msg {
            kind: logger::Error,
            data: tracker.msg_data(r, text),
            notes: all_notes,
            ..Default::default()
        };
        if let Some(loc) = &mut msg.data.location {
            if !suggestion.is_empty() {
                loc.suggestion = suggestion.to_owned();
            }
        }
        log.add_msg(msg);
    }
}

pub struct Resolver {
    fs: Arc<dyn fs::FS>,
    log: logger::Log,
    caches: Arc<cache::CacheSet>,
    ts_config_override: Option<Arc<TSConfigJSON>>,
    // These are sets that represent various conditions for the "exports" field
    // in package.json.
    esm_conditions_default: HashMap<Vec<u8>, bool>,
    esm_conditions_import: HashMap<Vec<u8>, bool>,
    esm_conditions_require: HashMap<Vec<u8>, bool>,
    // A special filtered import order for CSS "@import" imports.
    //
    // The "resolve extensions" setting determines the order of implicit
    // extensions to try when resolving imports with the extension omitted.
    // Sometimes people create a JavaScript/TypeScript file and a CSS file with
    // the same name when they create a component. At a high level, users expect
    // implicit extensions to resolve to the JS file when being imported from JS
    // and to resolve to the CSS file when being imported from CSS.
    //
    // Different bundlers handle this in different ways. Parcel handles this by
    // having the resolver prefer the same extension as the importing file in
    // front of the configured "resolve extensions" order. Webpack's "css-loader"
    // plugin just explicitly configures a special "resolve extensions" order
    // consisting of only ".css" for CSS files.
    //
    // It's unclear what behavior is best here. What we currently do is to create
    // a special filtered version of the configured "resolve extensions" order
    // for CSS files that filters out any extension that has been explicitly
    // configured with a non-CSS loader. This still gives users control over the
    // order but avoids the scenario where we match an import in a CSS file to a
    // JavaScript-related file. It's probably not perfect with plugins in the
    // picture but it's better than some alternatives and probably pretty good.
    css_extension_order: Vec<String>,
    // A special sorted import order for imports inside packages.
    //
    // The "resolve extensions" setting determines the order of implicit
    // extensions to try when resolving imports with the extension omitted.
    // Sometimes people author a package using TypeScript and publish both the
    // compiled JavaScript and the original TypeScript. The compiled JavaScript
    // depends on the "tsconfig.json" settings that were passed to "tsc" when
    // it was compiled, and we don't know what they are (they may even be
    // unknowable if the "tsconfig.json" file wasn't published).
    //
    // To work around this, we sort TypeScript file extensions after JavaScript
    // file extensions (but only within packages) so that esbuild doesn't load
    // the original source code in these scenarios. Instead we should load the
    // compiled code, which is what will be loaded by node at run-time.
    node_modules_extension_order: Vec<String>,
    options: config::Options<'static>,
    main_fields_explicit: bool,
    // This mutex serves two purposes. First of all, it guards access to "dirCache"
    // which is potentially mutated during path resolution. But this mutex is also
    // necessary for performance. The "React admin" benchmark mysteriously runs
    // twice as fast when this mutex is locked around the whole resolve operation
    // instead of around individual accesses to "dirCache". For some reason,
    // reducing parallelism in the resolver helps the rest of the bundler go
    // faster. I'm not sure why this is but please don't change this unless you
    // do a lot of testing with various benchmarks and there aren't any regressions.
    state: Mutex<RefCell<ResolverState>>,
}

#[derive(Default)]
struct ResolverState {
    // This cache maps a directory path to information about that directory and
    // all parent directories
    dir_cache: HashMap<Vec<u8>, Option<Arc<DirInfo>>>,
    pnp_manifest_was_checked: bool,
    pnp_manifest: Option<Arc<PnpData>>,
}

// Note: these borrow the resolver's shared services for the duration of a query.
pub struct ResolverQuery<'a, 'ast> {
    pub fs: &'a dyn fs::FS,
    pub log: &'a logger::Log,
    pub caches: &'a cache::CacheSet,
    pub options: &'a config::Options<'ast>,
    pub debug_logs: Option<&'a DebugLogs>,
}

// Note: The manifest readers only need the shared services. A full resolution
// also borrows the locked cache, with short RefCell borrows for recursive calls.
struct Query<'a, 'ast> {
    services: ResolverQuery<'a, 'ast>,
    resolver: &'a Resolver,
    state: &'a RefCell<ResolverState>,
    debug_meta: RefCell<DebugMeta>,
    kind: ast::ImportKind,
}

impl<'a, 'ast> std::ops::Deref for Query<'a, 'ast> {
    type Target = ResolverQuery<'a, 'ast>;
    fn deref(&self) -> &Self::Target {
        &self.services
    }
}

pub fn new_resolver(
    call: config::APICall,
    fs: Arc<dyn fs::FS>,
    log: logger::Log,
    caches: Arc<cache::CacheSet>,
    options: &mut config::Options<'_>,
) -> Resolver {
    let explicit = options.main_fields_explicit || !options.main_fields.is_empty();
    new_resolver_with_main_fields(call, fs, log, caches, options, explicit)
}

// Note: Callers that track whether MainFields was provided separately can
// also pass that information directly.
pub fn new_resolver_with_main_fields(
    call: config::APICall,
    fs: Arc<dyn fs::FS>,
    log: logger::Log,
    caches: Arc<cache::CacheSet>,
    options: &mut config::Options<'_>,
    main_fields_explicit: bool,
) -> Resolver {
    // Filter out non-CSS extensions for CSS "@import" imports
    let loader = |ext: &String| config::loader_from_file_extension(&options.extension_to_loader, ext);
    let mut css_extension_order = Vec::with_capacity(options.extension_order.len());
    for ext in &options.extension_order {
        let loader = loader(ext);
        if loader == config::LoaderNone || loader.is_css() {
            css_extension_order.push(ext.clone());
        }
    }

    // Sort all TypeScript file extensions after all JavaScript file extensions
    // for imports of files inside of "node_modules" directories. But insert
    // the TypeScript file extensions right after the last JavaScript file
    // extension instead of at the end so that they might come before the
    // first CSS file extension, which is important to people that publish
    // TypeScript and CSS code to npm with the same file names for both.
    let mut node_modules_extension_order = Vec::with_capacity(options.extension_order.len());
    let mut split = 0;
    for (i, ext) in options.extension_order.iter().enumerate() {
        if matches!(loader(ext), config::LoaderJS | config::LoaderJSX) {
            split = i + 1; // Split after the last JavaScript extension
        }
    }
    if split != 0 {
        // Only do this if there are any JavaScript extensions
        // Non-TypeScript extensions before the split
        for ext in &options.extension_order[..split] {
            if !loader(ext).is_type_script() {
                node_modules_extension_order.push(ext.clone());
            }
        }
        // All TypeScript extensions
        for ext in &options.extension_order {
            if loader(ext).is_type_script() {
                node_modules_extension_order.push(ext.clone());
            }
        }
        // Non-TypeScript extensions after the split
        for ext in &options.extension_order[split..] {
            if !loader(ext).is_type_script() {
                node_modules_extension_order.push(ext.clone());
            }
        }
    }

    // Generate the condition sets for interpreting the "exports" field
    let mut esm_conditions_default = HashMap::from([(b"default".to_vec(), true)]);
    for condition in &options.conditions {
        esm_conditions_default.insert(condition.as_bytes().to_vec(), true);
    }
    match options.platform {
        config::PlatformBrowser => {
            esm_conditions_default.insert(b"browser".to_vec(), true);
        }
        config::PlatformNode => {
            esm_conditions_default.insert(b"node".to_vec(), true);
        }
        config::PlatformNeutral => {}
    }
    let mut esm_conditions_import = esm_conditions_default.clone();
    esm_conditions_import.insert(b"import".to_vec(), true);
    let mut esm_conditions_require = esm_conditions_default.clone();
    esm_conditions_require.insert(b"require".to_vec(), true);
    fs.cwd();

    // Note: Snapshot just the fields used by the resolver. This avoids tying
    // its lifetime to the parser's arena or retaining unrelated plugin state.
    let mut res = Resolver {
        fs,
        log,
        caches,
        ts_config_override: None,
        css_extension_order,
        node_modules_extension_order,
        esm_conditions_default,
        esm_conditions_import,
        esm_conditions_require,
        main_fields_explicit,
        state: Default::default(),
        options: config::Options {
            extension_order: options.extension_order.clone(),
            main_fields: options.main_fields.clone(),
            abs_node_paths: options.abs_node_paths.clone(),
            external_settings: options.external_settings.clone(),
            external_packages: options.external_packages,
            package_aliases: options.package_aliases.clone(),
            log_path_style: options.log_path_style,
            platform: options.platform,
            preserve_symlinks: options.preserve_symlinks,
            output_format: options.output_format,
            unsupported_js_features: options.unsupported_js_features,
            ..Default::default()
        },
    };

    // Handle the "tsconfig.json" override when the resolver is created. This
    // isn't done when we validate the build options both because the code for
    // "tsconfig.json" handling is already in the resolver, and because we want
    // watch mode to pick up changes to "tsconfig.json" and rebuild.
    if !options.ts_config_path.is_empty() || !options.ts_config_raw.is_empty() {
        let path = options.ts_config_path.as_bytes();
        let logs = (!path.is_empty() && res.log.level <= logger::LevelDebug)
            .then(|| DebugLogs { what: format!("Resolving tsconfig file {}", quote(path)), ..Default::default() });
        let parsed = {
            let state = res.lock();
            let r = res.query(&state, Default::default(), logs.as_ref());
            let mut visited = (call == config::BuildCall).then(HashMap::new);
            let parsed = if !path.is_empty() {
                r.parse_ts_config(path, visited.as_mut(), &r.fs.dir(path))
            } else {
                let source = Source {
                    key_path: file_path(&r.fs.join(&[r.fs.cwd(), b"<tsconfig.json>"])),
                    pretty_paths: PrettyPaths { abs: "<tsconfig.json>".into(), rel: "<tsconfig.json>".into() },
                    contents: options.ts_config_raw.clone(),
                    ..Default::default()
                };
                r.parse_ts_config_from_source(&source, visited.as_mut(), r.fs.cwd())
            };
            match parsed {
                Ok(ts) => {
                    r.flush_debug_logs(FlushMode::Success);
                    Some(Arc::new(ts))
                }
                Err(ParseError::AlreadyLogged) => None,
                Err(err) => {
                    let pretty = r.quote_file_path(path);
                    let message = if matches!(&err,ParseError::Read(e) if *e==fs::ENOENT) {
                        format!("Cannot find tsconfig file {pretty}")
                    } else {
                        format!("Cannot read file {pretty}: {err}")
                    };
                    r.log.add_error(None, Range::default(), message);
                    None
                }
            }
        };
        res.ts_config_override = parsed;
    }

    // Mutate the provided options by settings from "tsconfig.json" if present
    if let Some(ts) = &res.ts_config_override {
        options.ts.config = ts.settings;
        ts.jsx_settings.apply_to(&mut options.jsx);
        options.ts_always_strict = ts.ts_always_strict_or_strict();
    }
    res
}

impl Resolver {
    fn lock(&self) -> std::sync::MutexGuard<'_, RefCell<ResolverState>> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn manifest_query(&self) -> ResolverQuery<'_, 'static> {
        ResolverQuery {
            fs: self.fs.as_ref(),
            log: &self.log,
            caches: &self.caches,
            options: &self.options,
            debug_logs: None,
        }
    }

    fn query<'a>(
        &'a self,
        state: &'a RefCell<ResolverState>,
        kind: ast::ImportKind,
        debug_logs: Option<&'a DebugLogs>,
    ) -> Query<'a, 'static> {
        Query {
            services: ResolverQuery { debug_logs, ..self.manifest_query() },
            resolver: self,
            state,
            debug_meta: Default::default(),
            kind,
        }
    }

    // Note: This is equivalent to starting with a fresh directory cache.
    // Shared file/AST caches and the build's explicit tsconfig stay intact.
    pub fn flush_cache(&self) {
        self.lock().replace(ResolverState::default());
    }

    pub fn pretty_paths(&self, path: &Path) -> PrettyPaths {
        make_pretty_paths(self.fs.as_ref(), path)
    }

    // Note: This checkout resolves absolute files through Resolve itself.
    pub fn resolve_abs_file(&self, path: &[u8], kind: ast::ImportKind) -> (Option<ResolveResult>, DebugMeta) {
        self.resolve(self.fs.cwd(), path, kind)
    }
}

impl Resolver {
    pub fn resolve(
        &self,
        source_dir: &[u8],
        import_path: &[u8],
        kind: ast::ImportKind,
    ) -> (Option<ResolveResult>, DebugMeta) {
        let logs = (self.log.level <= logger::LevelDebug).then(|| DebugLogs {
            what: format!(
                "Resolving import {} in directory {} of type {}",
                quote(import_path),
                quote(source_dir),
                quote(kind.string_for_metafile().as_bytes())
            ),
            ..Default::default()
        });
        // Note: the early exits (external paths, built-ins, and data URLs)
        // don't need the shared directory cache or its mutex.
        let empty = RefCell::default();
        let mut r = self.query(&empty, kind, logs.as_ref());
        let mut source_dir = source_dir;
        let mut import_path = import_path;
        let mut modified = Vec::new();

        // Apply package alias substitutions first
        if !r.options.package_aliases.is_empty() && is_package_path(import_path) {
            if let Some(logs) = r.debug_logs {
                logs.add_note("Checking for package alias matches");
            }
            let mut longest_key = &[][..];
            let mut longest_value = &[][..];
            for (key, value) in &r.options.package_aliases {
                let key = key.as_bytes();
                if key.len() > longest_key.len()
                    && import_path.starts_with(key)
                    && (import_path.len() == key.len() || import_path[key.len()] == b'/')
                {
                    longest_key = key;
                    longest_value = value.as_bytes();
                }
            }
            if !longest_key.is_empty() {
                modified.extend_from_slice(longest_value);
                let tail = &import_path[longest_key.len()..];
                if tail != b"/" {
                    // Don't include the trailing characters if they are equal to a
                    // single slash. This comes up because you can abuse this quirk of
                    // node's path resolution to force node to load the package from the
                    // file system instead of as a built-in module. For example, "util"
                    // is node's built-in module while "util/" is one on the file system.
                    // Leaving the trailing slash in place causes problems for people:
                    // https://github.com/evanw/esbuild/issues/2730. It should be ok to
                    // always strip the trailing slash even when using the alias feature
                    // to swap one package for another (except when you swap a reference
                    // to one built-in node module with another but really why would you
                    // do that).
                    modified.extend_from_slice(tail);
                }
                if let Some(logs) = r.debug_logs {
                    logs.add_note(format!(
                        "  Matched with alias from {} to {}",
                        quote(longest_key),
                        quote(longest_value)
                    ));
                    logs.add_note(format!(
                        "  Modified import path from {} to {}",
                        quote(import_path),
                        quote(&modified)
                    ));
                }
                r.debug_meta.get_mut().modified_import_path.clone_from(&modified);
                import_path = &modified;
                // Resolve the package using the current path instead of the original
                // path. This is trying to resolve the substitute in the top-level
                // package instead of the nested package, which lets the top-level
                // package control the version of the substitution. It's also critical
                // when using Yarn PnP because Yarn PnP doesn't allow nested packages
                // to "reach outside" of their normal dependency lists.
                source_dir = self.fs.cwd();
                if let Some(logs) = r.debug_logs {
                    logs.add_note(format!("  Changed resolve directory to {}", quote(source_dir)));
                }
            } else if let Some(logs) = r.debug_logs {
                logs.add_note("  Failed to find any package alias matches");
            }
        }
        // Certain types of URLs default to being external for convenience
        let explicitly_external = r.is_external(&r.options.external_settings.pre_resolve, import_path);
        if explicitly_external ||
            // "fill: url(#filter);"
            (kind == ast::ImportURL && import_path.starts_with(b"#")) ||
            // "background: url(http://example.com/images/image.png);"
            import_path.starts_with(b"http://") ||
            // "background: url(https://example.com/images/image.png);"
            import_path.starts_with(b"https://") ||
            // "background: url(//example.com/images/image.png);"
            import_path.starts_with(b"//")
        {
            if let Some(logs) = r.debug_logs {
                if explicitly_external {
                    logs.add_note(format!("The path {} was marked as external by the user", quote(import_path)));
                } else {
                    logs.add_note("Marking this path as implicitly external");
                }
            }
            r.flush_debug_logs(FlushMode::Success);
            return (Some(ResolveResult::external(import_path)), r.debug_meta.into_inner());
        }
        if let Some((path_pair, primary_side_effects_data)) = r.check_for_built_in_node_modules(import_path) {
            r.flush_debug_logs(FlushMode::Success);
            return (
                Some(ResolveResult { path_pair, primary_side_effects_data, ..Default::default() }),
                r.debug_meta.into_inner(),
            );
        }
        if let Some(parsed) = parse_data_url(import_path) {
            // "import 'data:text/javascript,console.log(123)';"
            // "@import 'data:text/css,body{background:white}';"
            if parsed.decode_mime_type() != MIMETypeUnsupported {
                if let Some(logs) = r.debug_logs {
                    logs.add_note("Putting this path in the \"dataurl\" namespace");
                }
                r.flush_debug_logs(FlushMode::Success);
                let path = Path { text: import_path.to_vec(), namespace: "dataurl".into(), ..Default::default() };
                return (Some(ResolveResult::primary(path)), r.debug_meta.into_inner());
            }
            // "background: url(data:image/png;base64,iVBORw0KGgo=);"
            if let Some(logs) = r.debug_logs {
                logs.add_note("Marking this data URL as external");
            }
            r.flush_debug_logs(FlushMode::Success);
            return (Some(ResolveResult::external(import_path)), r.debug_meta.into_inner());
        }
        // Fail now if there is no directory to resolve in. This can happen for
        // virtual modules (e.g. stdin) if a resolve directory is not specified.
        if source_dir.is_empty() {
            if let Some(logs) = r.debug_logs {
                logs.add_note("Cannot resolve this path without a directory");
            }
            r.flush_debug_logs(FlushMode::Failure);
            return (None, r.debug_meta.into_inner());
        }
        // Glob imports only work in a multi-path context
        if import_path.contains(&b'*') {
            if let Some(logs) = r.debug_logs {
                logs.add_note("Cannot resolve a path containing a wildcard character in a single-path context");
            }
            r.flush_debug_logs(FlushMode::Failure);
            return (None, r.debug_meta.into_inner());
        }
        let state = self.lock();
        r.state = &state;

        // Check for the Yarn PnP manifest if it hasn't already been checked for
        if !r.state.borrow().pnp_manifest_was_checked {
            r.state.borrow_mut().pnp_manifest_was_checked = true;
            // Use the current working directory to find the Yarn PnP manifest. We
            // can't necessarily use the entry point locations because the entry
            // point locations aren't necessarily file paths. For example, they could
            // be HTTP URLs that will be handled by a plugin.
            let mut dir = r.dir_info_cached(r.fs.cwd());
            while let Some(info) = dir {
                let abs_path = &info.pnp_manifest_abs_path;
                if !abs_path.is_empty() {
                    let extracted = if abs_path.ends_with(b".json") {
                        r.extract_yarn_pnp_data_from_json(abs_path, PnpReportErrorsAboutMissingFiles)
                    } else {
                        r.try_to_extract_yarn_pnp_data_from_js(abs_path, PnpReportErrorsAboutMissingFiles)
                    };
                    if let Some((json, source)) = extracted {
                        if !matches!(json.get().data, E::EMissing(_)) {
                            let manifest = compile_yarn_pnp_data(abs_path, &r.fs.dir(abs_path), json.get(), &source);
                            if let Some(logs) = r.debug_logs {
                                if !manifest.invalid_ignore_pattern_data.is_empty() {
                                    logs.add_note(format!(
                                        "  Invalid Go regular expression for \"ignorePatternData\": {}",
                                        go_std::utf8::to_string_like_go(&manifest.invalid_ignore_pattern_data)
                                    ));
                                }
                            }
                            r.state.borrow_mut().pnp_manifest = Some(Arc::new(manifest));
                        }
                    }
                    break;
                }
                dir = info.parent.clone();
            }
        }
        let Some(source_dir_info) = r.dir_info_cached(source_dir) else {
            // Bail if the directory is missing for some reason
            return (None, r.debug_meta.into_inner());
        };
        let mut result = r.resolve_without_symlinks(source_dir, &source_dir_info, import_path);
        if result.is_none() {
            // If resolution failed, try again with the URL query and/or hash removed
            if let Some(suffix) = import_path.iter().position(|&c| matches!(c, b'?' | b'#')).filter(|&i| i >= 1) {
                if let Some(logs) = r.debug_logs {
                    logs.add_note(format!(
                        "Retrying resolution after removing the suffix {}",
                        quote(&import_path[suffix..])
                    ));
                }
                result = r.resolve_without_symlinks(source_dir, &source_dir_info, &import_path[..suffix]);
                if let Some(result) = &mut result {
                    // Note: logger::Path uses a UTF-8 string for the ignored suffix.
                    let suffix = go_std::utf8::to_string_like_go(&import_path[suffix..]).into_owned();
                    if result.path_pair.has_secondary() {
                        result.path_pair.secondary.ignored_suffix = suffix.clone();
                    }
                    result.path_pair.primary.ignored_suffix = suffix;
                }
            }
        }
        let Some(resolved) = &mut result else {
            r.flush_debug_logs(FlushMode::Failure);
            return (None, r.debug_meta.into_inner());
        };
        // If successful, resolve symlinks using the directory info cache
        r.finalize_resolve(resolved);
        r.flush_debug_logs(FlushMode::Success);
        (result, r.debug_meta.into_inner())
    }
}

pub type GlobResults = HashMap<Vec<u8>, ResolveResult>;

impl Resolver {
    // This returns nil on failure and non-nil on success. Note that this may
    // return an empty array to indicate a successful search that returned zero
    // results.
    pub fn resolve_glob(
        &self,
        source_dir: &[u8],
        import_path_pattern: &[helpers::GlobPart],
        kind: ast::ImportKind,
        pretty_pattern: &str,
    ) -> (Option<GlobResults>, Option<logger::Msg>) {
        let logs = (self.log.level <= logger::LevelDebug).then(|| DebugLogs {
            what: format!(
                "Resolving glob import {pretty_pattern} in directory {} of type {}",
                quote(source_dir),
                quote(kind.string_for_metafile().as_bytes())
            ),
            ..Default::default()
        });
        let empty = RefCell::default();
        let mut r = self.query(&empty, kind, logs.as_ref());
        let Some(first) = import_path_pattern.first() else {
            if let Some(logs) = r.debug_logs {
                logs.add_note("Ignoring empty glob pattern");
            }
            r.flush_debug_logs(FlushMode::Failure);
            return (None, None);
        };
        let mut first_prefix = std::borrow::Cow::Borrowed(first.prefix.as_str());
        // Glob patterns only work for relative URLs
        if !first_prefix.starts_with("./")
            && !first_prefix.starts_with("../")
            && !first_prefix.starts_with(".\\")
            && !first_prefix.starts_with("..\\")
        {
            if kind == ast::ImportEntryPoint {
                // Be permissive about forgetting "./" for entry points since it's common
                // to omit "./" on the command line. But don't accidentally treat absolute
                // paths as relative (even on Windows).
                if !r.fs.is_abs(first_prefix.as_bytes()) {
                    first_prefix = std::borrow::Cow::Owned(format!("./{first_prefix}"));
                }
            } else {
                // Don't allow omitting "./" for other imports since node doesn't let you do this either
                if let Some(logs) = r.debug_logs {
                    logs.add_note("Ignoring glob import that doesn't start with \"./\" or \"../\"");
                }
                r.flush_debug_logs(FlushMode::Failure);
                return (None, None);
            }
        }
        // Handle leading directories in the pattern (including "../")
        let mut dir_prefix = 0;
        while let Some(slash) = first_prefix[dir_prefix..].find(['/', '\\']) {
            if first_prefix[dir_prefix..].find('*').is_some_and(|star| slash > star) {
                break;
            }
            dir_prefix += slash + 1;
        }

        // If the pattern is an absolute path, then just replace source directory.
        // Otherwise join the source directory with the prefix from the pattern.
        let suffix = &first_prefix.as_bytes()[..dir_prefix];
        let source_dir = if r.fs.is_abs(suffix) { suffix.to_vec() } else { r.fs.join(&[source_dir, suffix]) };
        let state = self.lock();
        r.state = &state;

        // Look up the directory to start from
        let Some(source_dir_info) = r.dir_info_cached(&source_dir) else {
            if let Some(logs) = r.debug_logs {
                logs.add_note(format!("Failed to find the directory {}", quote(&source_dir)));
            }
            r.flush_debug_logs(FlushMode::Failure);
            return (None, None);
        };
        // Turn the glob pattern into a regular expression
        let mut can_match_on_slash = false;
        let mut was_glob_star = false;
        let mut sb = String::from("^");
        for (i, part) in import_path_pattern.iter().enumerate() {
            let mut prefix = if i == 0 { &*first_prefix } else { &part.prefix };
            if was_glob_star && prefix.starts_with(['/', '\\']) {
                prefix = &prefix[1..]; // Move over the "/" after a globstar
            }
            // regexp.QuoteMeta escapes just the ASCII metacharacters.
            let mut start = 0;
            for (i, c) in prefix.bytes().enumerate() {
                if br"\.+*?()|[]{}^$".contains(&c) {
                    sb.push_str(&prefix[start..i]);
                    sb.push('\\');
                    start = i;
                }
            }
            sb.push_str(&prefix[start..]);
            match part.wildcard {
                helpers::GlobWildcard::GlobAllIncludingSlash => {
                    // It's a globstar, so match zero or more path segments
                    sb.push_str("(?:[^/]*(?:/|$))*");
                    can_match_on_slash = true;
                    was_glob_star = true;
                }
                helpers::GlobWildcard::GlobAllExceptSlash => {
                    // It's not a globstar, so only match one path segment
                    sb.push_str("[^/]*");
                    was_glob_star = false;
                }
                helpers::GlobWildcard::GlobNone => {}
            }
        }
        sb.push('$');
        let re = config::Regexp::compile(&sb).expect("escaped glob");
        // Initialize "results" to a non-nil value to indicate that the glob is valid
        let mut results = GlobResults::new();
        r.resolve_glob_helper(&source_dir_info, suffix, &re, can_match_on_slash, &mut results);
        let warning = results.is_empty().then(|| logger::Msg {
            id: logger::MSG_ID_BUNDLER_EMPTY_GLOB,
            kind: logger::Warning,
            data: MsgData {
                text: format!("The glob pattern {pretty_pattern} did not match any files"),
                ..Default::default()
            },
            ..Default::default()
        });
        r.flush_debug_logs(FlushMode::Success);
        (Some(results), warning)
    }
}
impl Query<'_, '_> {
    fn resolve_glob_helper(
        &self,
        info: &DirInfo,
        dir: &[u8],
        re: &config::Regexp,
        can_match_on_slash: bool,
        results: &mut GlobResults,
    ) {
        for key in info.entries.sorted_keys() {
            let (Some(entry), _) = info.entries.get(&key) else {
                continue;
            };
            let _indent = self.debug_logs.map(|logs| {
                logs.add_note(format!("Considering entry {}", quote(&self.fs.join(&[&info.abs_path, &key]))));
                logs.indent()
            });
            match entry.kind(self.fs) {
                fs::DirEntry => {
                    // To avoid infinite loops, don't follow any symlinks
                    if can_match_on_slash && entry.symlink(self.fs).is_empty() {
                        if let Some(child) = self.dir_info_cached(&self.fs.join(&[&info.abs_path, &key])) {
                            self.resolve_glob_helper(
                                &child,
                                &[dir, &key, b"/"].concat(),
                                re,
                                can_match_on_slash,
                                results,
                            );
                        }
                    }
                }
                fs::FileEntry => {
                    let rel_path = [dir, &key].concat();
                    if re.match_bytes(&rel_path) {
                        let mut result = if self.is_external(&self.options.external_settings.pre_resolve, &rel_path) {
                            if let Some(logs) = self.debug_logs {
                                logs.add_note(format!(
                                    "The path {} was marked as external by the user",
                                    quote(&rel_path)
                                ));
                            }
                            ResolveResult::external(&rel_path)
                        } else {
                            ResolveResult::primary(Path {
                                text: self.fs.join(&[&info.abs_path, &key]),
                                namespace: "file".into(),
                                ..Default::default()
                            })
                        };
                        self.finalize_resolve(&mut result);
                        results.insert(rel_path, result);
                    }
                }
                fs::NoEntry => {}
            }
        }
    }
}

impl Query<'_, '_> {
    fn is_external(&self, matchers: &config::ExternalMatchers, path: &[u8]) -> bool {
        if self.kind == ast::ImportEntryPoint {
            // Never mark an entry point as external. This is not useful.
            return false;
        }
        if !matchers.exact.is_empty() && std::str::from_utf8(path).is_ok_and(|s| matchers.exact.contains_key(s)) {
            return true;
        }
        for pattern in &matchers.patterns {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!(
                    "Checking {} against the external pattern {}",
                    quote(path),
                    quote(format!("{}*{}", pattern.prefix, pattern.suffix).as_bytes())
                ));
            }
            if path.len() >= pattern.prefix.len() + pattern.suffix.len()
                && path.starts_with(pattern.prefix.as_bytes())
                && path.ends_with(pattern.suffix.as_bytes())
            {
                return true;
            }
        }
        false
    }
}

impl Resolver {
    // This tries to run "Resolve" on a package path as a relative path. If
    // successful, the user just forgot a leading "./" in front of the path.
    pub fn probe_resolve_package_as_relative(
        &self,
        source_dir: &[u8],
        import_path: &[u8],
        kind: ast::ImportKind,
    ) -> (Option<ResolveResult>, DebugMeta) {
        let abs_path = self.fs.join(&[source_dir, import_path]);
        let state = self.lock();
        let r = self.query(&state, kind, None);
        let result = r.load_as_file_or_directory(&abs_path).map(|(path_pair, different_case)| {
            let mut result = ResolveResult { path_pair, different_case, ..Default::default() };
            r.finalize_resolve(&mut result);
            r.flush_debug_logs(FlushMode::Success);
            result
        });
        (result, r.debug_meta.into_inner())
    }
}

#[derive(Default)]
pub struct DebugLogs {
    pub what: String,
    indent: Cell<usize>,
    pub notes: RefCell<Vec<MsgData>>,
}

impl DebugLogs {
    pub fn add_note(&self, text: impl Into<String>) {
        let mut text = text.into();
        if self.indent.get() != 0 {
            text.insert_str(0, &"  ".repeat(self.indent.get()));
        }
        self.notes.borrow_mut().push(MsgData { text, disable_maximum_width: true, ..Default::default() });
    }

    pub fn notes(&self) -> Vec<String> {
        self.notes.borrow().iter().map(|note| note.text.clone()).collect()
    }

    pub fn indent(&self) -> DebugIndent<'_> {
        self.indent.set(self.indent.get() + 1);
        DebugIndent(self)
    }
}

// Note: Go uses "defer" to restore the indentation on all return paths.
pub struct DebugIndent<'a>(&'a DebugLogs);

impl Drop for DebugIndent<'_> {
    fn drop(&mut self) {
        self.0.indent.set(self.0.indent.get() - 1);
    }
}

enum FlushMode {
    Failure,
    Success,
}

impl Query<'_, '_> {
    fn parse_package_json(&self, input_path: &[u8]) -> Option<PackageJSON> {
        self.parse_package_json_with_main_fields(
            input_path,
            self.resolver.main_fields_explicit.then_some(&self.options.main_fields),
        )
    }

    fn flush_debug_logs(&self, mode: FlushMode) {
        if let Some(logs) = self.debug_logs {
            let kind = match mode {
                FlushMode::Failure => logger::Debug,
                FlushMode::Success if self.log.level <= logger::LevelVerbose => logger::Verbose,
                FlushMode::Success => return,
            };
            self.log.add_id_with_notes(
                logger::MSG_ID_NONE,
                kind,
                None,
                Range::default(),
                &logs.what,
                logs.notes.borrow().clone(),
            );
        }
    }
}

impl Query<'_, '_> {
    fn finalize_resolve(&self, result: &mut ResolveResult) {
        let pair = &mut result.path_pair;
        if !pair.is_external && self.is_external(&self.options.external_settings.post_resolve, &pair.primary.text) {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("The path {} was marked as external by the user", quote(&pair.primary.text)));
            }
            pair.is_external = true;
        } else {
            for (i, path) in pair.iter_mut().enumerate() {
                if path.namespace != "file" {
                    continue;
                }
                let Some(mut info) = self.dir_info_cached(&self.fs.dir(&path.text)) else {
                    continue;
                };
                let base = self.fs.base(&path.text);

                // If the path contains symlinks, rewrite the path to the real path
                if !self.options.preserve_symlinks {
                    if let (Some(entry), _) = info.entries.get(&base) {
                        let symlink = entry.symlink(self.fs);
                        let new_path = if !symlink.is_empty() {
                            // This means the entry itself is a symlink
                            Some(symlink.to_vec())
                        } else if !info.abs_real_path.is_empty() {
                            // There is at least one parent directory with a symlink
                            Some(self.fs.join(&[&info.abs_real_path, &base]))
                        } else {
                            None
                        };
                        if let Some(symlink) = new_path {
                            if let Some(logs) = self.debug_logs {
                                logs.add_note(format!("Resolved symlink {} to {}", quote(&path.text), quote(&symlink)));
                            }
                            path.text = symlink;
                            // Look up the directory over again if it was changed
                            let Some(new_info) = self.dir_info_cached(&self.fs.dir(&path.text)) else {
                                continue;
                            };
                            info = new_info;
                        }
                    }
                }
                // Path attributes are only taken from the primary path
                if i > 0 {
                    continue;
                }
                // Path attributes are not taken from disabled files
                if path.is_disabled() {
                    continue;
                }

                // Look up this file in the "sideEffects" map in the nearest enclosing
                // directory with a "package.json" file.
                //
                // Only do this for the primary path. Some packages have the primary
                // path marked as having side effects and the secondary path marked
                // as not having side effects. This is likely a bug in the package
                // definition but we don't want to consider the primary path as not
                // having side effects just because the secondary path is marked as
                // not having side effects.
                if let Some(pkg) = &info.enclosing_package_json {
                    if let Some(map) = &pkg.side_effects_map {
                        // Avoid problems with Windows-style slashes
                        let mut lookup = std::borrow::Cow::Borrowed(path.text.as_slice());
                        if lookup.contains(&b'\\') {
                            for c in lookup.to_mut() {
                                if *c == b'\\' {
                                    *c = b'/';
                                }
                            }
                        }
                        // Fast path: map lookup. Slow path: glob tests.
                        let has_side_effects = map.get(lookup.as_ref()).copied().unwrap_or(false)
                            || pkg.side_effects_regexps.iter().any(|re| re.match_bytes(&lookup));
                        if !has_side_effects {
                            if let Some(logs) = self.debug_logs {
                                logs.add_note(format!(
                                    "Marking this file as having no side effects due to {}",
                                    quote(&pkg.source.key_path.text)
                                ));
                            }
                            result.primary_side_effects_data.clone_from(&pkg.side_effects_data);
                        }
                    }
                    // Also copy over the "type" field
                    result.module_type_data.clone_from(&pkg.module_type_data);
                }
                // Copy various fields from the nearest enclosing "tsconfig.json" file if present
                if let Some(ts) = self.ts_config_for_dir(&info) {
                    result.ts_config = Some(ts.settings);
                    result.ts_config_jsx.clone_from(&ts.jsx_settings);
                    result.ts_always_strict = ts.ts_always_strict_or_strict();
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!("This import is under the effect of {}", quote(&ts.abs_path)));
                        if let Some(factory) = &ts.jsx_settings.jsx_factory {
                            logs.add_note(format!(
                                "\"jsxFactory\" is {} due to {}",
                                quote(factory.join(".").as_bytes()),
                                quote(&ts.abs_path)
                            ));
                        }
                        if let Some(factory) = &ts.jsx_settings.jsx_fragment_factory {
                            logs.add_note(format!(
                                "\"jsxFragment\" is {} due to {}",
                                quote(factory.join(".").as_bytes()),
                                quote(&ts.abs_path)
                            ));
                        }
                    }
                }
            }
        }
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!(
                "Primary path is {} in namespace {}",
                quote(&pair.primary.text),
                quote(pair.primary.namespace.as_bytes())
            ));
            if pair.has_secondary() {
                logs.add_note(format!(
                    "Secondary path is {} in namespace {}",
                    quote(&pair.secondary.text),
                    quote(pair.secondary.namespace.as_bytes())
                ));
            }
        }
    }

    fn resolve_without_symlinks(
        &self,
        source_dir: &[u8],
        source_dir_info: &DirInfo,
        import_path: &[u8],
    ) -> Option<ResolveResult> {
        // This implements the module resolution algorithm from node.js, which is
        // described here: https://nodejs.org/api/modules.html#modules_all_together
        let mut result = ResolveResult::default();
        // Return early if this is already an absolute path. In addition to asking
        // the file system whether this is an absolute path, we also explicitly check
        // whether it starts with a "/" and consider that an absolute path too. This
        // is because relative paths can technically start with a "/" on Windows
        // because it's not an absolute path on Windows. Then people might write code
        // with imports that start with a "/" that works fine on Windows only to
        // experience unexpected build failures later on other operating systems.
        // Treating these paths as absolute paths on all platforms means Windows
        // users will not be able to accidentally make use of these paths.
        if import_path.starts_with(b"/") || self.fs.is_abs(import_path) {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("The import {} is being treated as an absolute path", quote(import_path)));
            }
            // First, check path overrides from the nearest enclosing TypeScript "tsconfig.json" file
            if let Some(ts) = self.ts_config_for_dir(source_dir_info).filter(|t| t.paths.is_some()) {
                if let Some((path_pair, different_case)) = self.match_ts_config_paths(ts, import_path) {
                    return Some(ResolveResult { path_pair, different_case, ..Default::default() });
                }
            }
            // Run node's resolution rules (e.g. adding ".js")
            let (path_pair, different_case) = self.load_as_file_or_directory(import_path)?;
            return Some(ResolveResult { path_pair, different_case, ..Default::default() });
        }

        // Check both relative and package paths for CSS URL tokens, with relative
        // paths taking precedence over package paths to match Webpack behavior.
        let is_package_path = is_package_path(import_path);
        let mut check_relative = !is_package_path || self.kind.is_from_css();
        let mut check_package = is_package_path;
        if check_relative {
            let abs_path = self.fs.join(&[source_dir, import_path]);
            // Check for external packages first
            if self.is_external(&self.options.external_settings.post_resolve, &abs_path) {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("The path {} was marked as external by the user", quote(&abs_path)));
                }
                result.path_pair = PathPair { primary: file_path(&abs_path), is_external: true, ..Default::default() };
                return Some(result);
            }
            // Node's actual behavior deviates from its published algorithm by not
            // running the "LOAD_AS_FILE" step if the import path looks like it
            // resolves to a directory instead of a file. Attempt to replicate that
            // behavior here. This really only matters for intentionally confusing
            // edge cases where a directory is named the same thing as a file.
            // Unfortunately people actually create situations like this.
            let mut has_trailing_slash = matches!(import_path, b"." | b"..")
                || import_path.ends_with(b"/")
                || import_path.ends_with(b"/.")
                || import_path.ends_with(b"/..");
            // Check the "browser" map
            if let Some(import_dir_info) = self.dir_info_cached(&self.fs.dir(&abs_path)) {
                if let Some(remapped) = self.check_browser_map(&import_dir_info, &abs_path, AbsolutePathKind) {
                    let Some(remapped) = remapped else {
                        return Some(ResolveResult::primary(Path {
                            flags: logger::PATH_DISABLED,
                            ..file_path(&abs_path)
                        }));
                    };
                    if let Some((path_pair, different_case, primary_side_effects_data)) =
                        self.resolve_without_remapping(import_dir_info.enclosing_browser_scope()?, remapped)
                    {
                        result = ResolveResult {
                            path_pair,
                            different_case,
                            primary_side_effects_data,
                            ..Default::default()
                        };
                        has_trailing_slash = false;
                        check_relative = false;
                        check_package = false;
                    }
                }
            }
            if has_trailing_slash || check_relative {
                let loaded = if has_trailing_slash {
                    self.load_as_directory(&abs_path)
                } else {
                    self.load_as_file_or_directory(&abs_path)
                };
                if let Some((path_pair, different_case)) = loaded {
                    check_package = false;
                    result = ResolveResult { path_pair, different_case, ..Default::default() };
                } else if !check_package {
                    return None;
                }
            }
        }
        if check_package {
            // Support remapping one package path to another via the "browser" field
            let (source_dir_info, import_path) =
                match self.check_browser_map(source_dir_info, import_path, PackagePathKind) {
                    Some(None) => {
                        // "browser": {"module": false}
                        if let Some((mut path_pair, different_case, primary_side_effects_data)) =
                            self.load_node_modules(import_path, source_dir_info, false)
                        {
                            let disable = |p: &mut Path| {
                                *p = Path {
                                    text: std::mem::take(&mut p.text),
                                    namespace: "file".into(),
                                    flags: logger::PATH_DISABLED,
                                    ..Default::default()
                                }
                            };
                            disable(&mut path_pair.primary);
                            if path_pair.has_secondary() {
                                disable(&mut path_pair.secondary);
                            }
                            return Some(ResolveResult {
                                path_pair,
                                different_case,
                                primary_side_effects_data,
                                ..Default::default()
                            });
                        }
                        return Some(ResolveResult::primary(Path {
                            text: import_path.to_vec(),
                            flags: logger::PATH_DISABLED,
                            ..Default::default()
                        }));
                    }
                    // "browser": {"module": "./some-file"}
                    // "browser": {"module": "another-module"}
                    Some(Some(remapped)) => (source_dir_info.enclosing_browser_scope()?, remapped),
                    None => (source_dir_info, import_path),
                };
            let Some((path_pair, different_case, primary_side_effects_data)) =
                self.resolve_without_remapping(source_dir_info, import_path)
            else {
                // Note: node's "self references" are not currently supported
                return None;
            };
            result = ResolveResult { path_pair, different_case, primary_side_effects_data, ..Default::default() };
        }
        Some(result)
    }

    fn resolve_without_remapping(&self, source_dir_info: &DirInfo, import_path: &[u8]) -> PackageResult {
        if is_package_path(import_path) {
            self.load_node_modules(import_path, source_dir_info, false)
        } else {
            let (absolute, diff_case) =
                self.load_as_file_or_directory(&self.fs.join(&[&source_dir_info.abs_path, import_path]))?;
            Some((absolute, diff_case, None))
        }
    }
}

pub fn make_pretty_paths(fs: &dyn fs::FS, path: &Path) -> PrettyPaths {
    // Note: logger.PrettyPaths holds UTF-8 text. Keep the original byte path for FS operations.
    let mut abs = go_std::utf8::to_string_like_go(&path.text).into_owned();
    let mut rel = abs.clone();
    if path.namespace == "file" {
        rel = go_std::utf8::to_string_like_go(&relative_file_path(fs, &path.text)).into_owned();
    } else if !path.namespace.is_empty() {
        abs = format!("{}:{abs}", path.namespace);
        rel = format!("{}:{rel}", path.namespace);
    }
    if path.is_disabled() {
        abs.insert_str(0, "(disabled):");
        rel.insert_str(0, "(disabled):");
    }
    PrettyPaths { abs: abs + &path.ignored_suffix, rel: rel + &path.ignored_suffix }
}

fn relative_file_path(fs: &dyn fs::FS, path: &[u8]) -> Vec<u8> {
    let mut rel = fs.rel(fs.cwd(), path).unwrap_or_else(|| path.to_vec());
    // These human-readable paths are used in error messages, comments in output
    // files, source names in source maps, and paths in the metadata JSON file.
    // These should be platform-independent so our output doesn't depend on which
    // operating system it was run. Replace Windows backward slashes with standard
    // forward slashes.
    for byte in &mut rel {
        if *byte == b'\\' {
            *byte = b'/';
        }
    }
    rel
}

// Note: Go quotes the selected file path before converting it to diagnostic
// text. Going through PrettyPaths first would lose non-UTF-8 filename bytes.
impl ResolverQuery<'_, '_> {
    pub(crate) fn quote_file_path(&self, path: &[u8]) -> String {
        match self.options.log_path_style {
            logger::AbsPath => go_std::strconv::quote(path),
            logger::RelPath => go_std::strconv::quote(&relative_file_path(self.fs, path)),
        }
    }
}

// These objects are immutable, so we can just point to the parent directory
// and avoid having to lock the cache again
#[derive(Default)]
pub struct DirInfo {
    pub parent: Option<Arc<DirInfo>>,
    // A pointer to the enclosing dirInfo with a valid "browser" field in
    // package.json. We need this to remap paths after they have been resolved.
    pub enclosing_browser_scope: Option<Arc<DirInfo>>,
    // All relevant information about this directory
    pub abs_path: Vec<u8>,
    pub pnp_manifest_abs_path: Vec<u8>,
    pub entries: fs::DirEntries,
    pub package_json: Option<Arc<crate::PackageJSON>>, // Is there a "package.json" file in this directory?
    pub enclosing_package_json: Option<Arc<crate::PackageJSON>>, // In this directory or a parent directory
    pub enclosing_ts_config_json: Option<Arc<crate::TSConfigJSON>>,
    pub abs_real_path: Vec<u8>, // If non-empty, this is the real absolute path resolving any symlinks
    pub is_node_modules: bool,  // Is the base name "node_modules"?
    pub has_node_modules: bool, // Is there a "node_modules" subdirectory?
    pub is_inside_node_modules: bool, // Is this within a "node_modules" subtree?
}

impl DirInfo {
    pub fn enclosing_browser_scope(&self) -> Option<&Self> {
        // Note: Go sets enclosingBrowserScope to the directory itself when
        // it has a browser map. Avoid creating an Arc cycle in that case.
        if self.package_json.as_ref().is_some_and(|pkg| pkg.browser_map.is_some()) {
            Some(self)
        } else {
            self.enclosing_browser_scope.as_deref()
        }
    }
}

pub fn get_property<'s, 'a>(json: &'s Expr<'a>, name: &str) -> Option<(&'s Expr<'a>, Loc)> {
    if let E::EObject(obj) = &json.data {
        for prop in &obj.properties {
            if let E::EString(key) = &prop.key.data {
                if helpers::utf16_equals_string(key.value, name) {
                    return Some((prop.value_or_nil.as_ref()?, prop.key.loc));
                }
            }
        }
    }
    None
}

pub fn get_string(json: &Expr<'_>) -> Option<Vec<u8>> {
    if let E::EString(value) = &json.data {
        return Some(helpers::utf16_to_string(value.value));
    }
    None
}

pub fn get_bool(json: &Expr<'_>) -> Option<bool> {
    if let E::EBoolean(value) = &json.data {
        return Some(value.value);
    }
    None
}

// Package paths are loaded from a "node_modules" directory. Non-package paths
// are relative or absolute paths.
pub fn is_package_path(path: &[u8]) -> bool {
    !path.starts_with(b"/") && !path.starts_with(b"./") && !path.starts_with(b"../") && path != b"." && path != b".."
}
