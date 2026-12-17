//! Port of esbuild's "internal/bundler/bundler.go".
//!
//! The bundler is the core of the "build" and "transform" API calls. Each
//! operation has two phases. The first phase scans the module graph, and is
//! represented by the "scan_bundle" function. The second phase generates the
//! output files from the module graph, and is implemented by the "compile"
//! function.
#![forbid(unsafe_code)]

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

// This is data related to source maps. It's computed in parallel with linking
// and must be ready by the time printing happens. This is beneficial because
// it is somewhat expensive to produce.
mod shared;
pub use shared::*;

#[derive(Default)]
pub struct ScannerFile {
    // If "AbsMetadataFile" is present, this will be filled out with information
    // about this file in JSON format. This is a partial JSON file that will be
    // fully assembled later.
    pub json_metadata_chunk: String,
    pub plugin_data: Option<config::PluginData>,
    pub input_file: graph::InputFile,
    // Note: graph::InputJSRepr doesn't have the linker's mutable JSReprMeta.
    pub is_async_or_has_async_dependency: bool,
}

pub struct Bundle<'a> {
    // The unique key prefix is a random string that is unique to every bundling
    // operation. It is used as a prefix for the unique keys assigned to every
    // chunk during linking. These unique keys are used to identify each chunk
    // before the final output paths have been computed.
    pub unique_key_prefix: String,
    pub fs: Arc<dyn fs::FS>,
    pub res: Arc<resolver::Resolver>,
    pub files: Vec<ScannerFile>,
    pub entry_points: Vec<graph::EntryPoint>,
    pub options: config::Options<'a>,
}

struct ParseArgs<'s, 'a> {
    fs: &'s dyn fs::FS,
    log: &'s logger::Log,
    res: &'s resolver::Resolver,
    caches: &'s cache::CacheSet,
    pretty_paths: logger::PrettyPaths,
    import_source: Option<&'s logger::Source>,
    import_with: Option<&'s ast::ImportAssertOrWith>,
    side_effects: graph::SideEffects,
    plugin_data: Option<config::PluginData>,
    inject: bool,
    unique_key_prefix: &'s str,
    key_path: logger::Path,
    options: config::Options<'a>,
    import_path_range: logger::Range,
    source_index: u32,
    skip_resolve: bool,
}

#[derive(Default)]
struct ParseResult {
    resolve_results: Vec<Option<resolver::ResolveResult>>,
    glob_resolve_results: HashMap<u32, GlobResolveResult>,
    file: ScannerFile,
    tla_check: TlaCheck,
    ok: bool,
    // Note: Keep the scan's mutable records separate from the cached trees.
    import_records: Vec<ast::ImportRecord>,
}

#[derive(Default)]
struct GlobResolveResult {
    resolve_results: HashMap<Vec<u8>, resolver::ResolveResult>,
    abs_path: Vec<u8>,
    pretty_paths: logger::PrettyPaths,
    export_alias: String,
}

#[derive(Clone, Copy, Default)]
struct TlaCheck {
    parent: ast::Index32,
    depth: ast::Index32,
    pass: u32,
    import_record_index: u32,
}

type ParseJob<'a> = Box<dyn FnOnce() + Send + 'a>;
type ResultChannel = std::sync::mpsc::Sender<std::thread::Result<ParseResult>>;

struct Scanner<'a, 't> {
    log: logger::Log,
    fs: Arc<dyn fs::FS>,
    res: Arc<resolver::Resolver>,
    caches: Arc<cache::CacheSet>,
    timer: &'t mut helpers::Timer,
    unique_key_prefix: String,

    // These are not guarded by a mutex because they're only ever modified by a single
    // thread. Note that not all results in the "results" array are necessarily
    // valid. Make sure to check the "ok" flag before using them.
    results: Vec<ParseResult>,
    visited: HashMap<logger::Path, u32>,
    pending: VecDeque<ParseResult>,
    dispatch: Option<&'t (dyn Fn(ParseJob<'a>) + Sync)>,
    result_channel: ResultChannel,
    // Also not guarded by a mutex for the same reason
    remaining: usize,
    options: config::Options<'a>,
}

#[derive(Clone, Default, Debug)]
pub struct EntryPoint {
    pub input_path: Vec<u8>,
    pub output_path: Vec<u8>,
    pub input_path_in_file_namespace: bool,
}
// Note: Shallow option copies in Go share immutable parser data. Injected
// defines contain owned nodes. Only preprocess_injected_files reads those,
// and all subsequent per-file and linker copies use injected_files instead.
fn clone_options<'old: 'a, 'a>(o: &config::Options<'old>) -> config::Options<'a> {
    config::Options {
        module_type_data: o.module_type_data.clone(),
        defines: o.defines.clone(),
        ts_always_strict: o.ts_always_strict.clone(),
        mangle_props: o.mangle_props.clone(),
        reserve_props: o.reserve_props.clone(),
        cancel_flag: o.cancel_flag.clone(),
        exclusive_mangle_cache_update: o.exclusive_mangle_cache_update.clone(),
        original_target_env: o.original_target_env.clone(),
        drop_labels: o.drop_labels.clone(),
        extension_order: o.extension_order.clone(),
        main_fields: o.main_fields.clone(),
        main_fields_explicit: o.main_fields_explicit,
        conditions: o.conditions.clone(),
        abs_node_paths: o.abs_node_paths.clone(),
        external_settings: o.external_settings.clone(),
        external_packages: o.external_packages,
        package_aliases: o.package_aliases.clone(),
        abs_output_file: o.abs_output_file.clone(),
        abs_output_dir: o.abs_output_dir.clone(),
        abs_output_base: o.abs_output_base.clone(),
        output_extension_js: o.output_extension_js.clone(),
        output_extension_css: o.output_extension_css.clone(),
        global_name: o.global_name.clone(),
        ts_config_path: o.ts_config_path.clone(),
        ts_config_raw: o.ts_config_raw.clone(),
        extension_to_loader: o.extension_to_loader.clone(),
        public_path: o.public_path.clone(),
        inject_paths: o.inject_paths.clone(),
        injected_defines: Vec::new(),
        injected_files: o.injected_files.clone(),
        js_banner: o.js_banner.clone(),
        js_footer: o.js_footer.clone(),
        css_banner: o.css_banner.clone(),
        css_footer: o.css_footer.clone(),
        entry_path_template: o.entry_path_template.clone(),
        chunk_path_template: o.chunk_path_template.clone(),
        asset_path_template: o.asset_path_template.clone(),
        plugins: o.plugins.clone(),
        source_root: o.source_root.clone(),
        stdin: o.stdin.clone(),
        jsx: copy_jsx_options(&o.jsx),
        line_limit: o.line_limit,
        css_prefix_data: o.css_prefix_data.clone(),
        unsupported_js_features: o.unsupported_js_features,
        unsupported_css_features: o.unsupported_css_features,
        unsupported_js_feature_overrides: o.unsupported_js_feature_overrides,
        unsupported_js_feature_overrides_mask: o.unsupported_js_feature_overrides_mask,
        unsupported_css_feature_overrides: o.unsupported_css_feature_overrides,
        unsupported_css_feature_overrides_mask: o.unsupported_css_feature_overrides_mask,
        ts: o.ts,
        mode: o.mode,
        preserve_symlinks: o.preserve_symlinks,
        minify_whitespace: o.minify_whitespace,
        minify_identifiers: o.minify_identifiers,
        minify_syntax: o.minify_syntax,
        profiler_names: o.profiler_names,
        code_splitting: o.code_splitting,
        watch_mode: o.watch_mode,
        allow_overwrite: o.allow_overwrite,
        legal_comments: o.legal_comments,
        log_path_style: o.log_path_style,
        code_path_style: o.code_path_style,
        metafile_path_style: o.metafile_path_style,
        sourcemap_path_style: o.sourcemap_path_style,
        write_to_stdout: o.write_to_stdout,
        metafile_format: o.metafile_format,
        omit_runtime_for_tests: o.omit_runtime_for_tests,
        omit_jsx_runtime_for_tests: o.omit_jsx_runtime_for_tests,
        ascii_only: o.ascii_only,
        keep_names: o.keep_names,
        ignore_dce_annotations: o.ignore_dce_annotations,
        tree_shaking: o.tree_shaking,
        drop_debugger: o.drop_debugger,
        mangle_quoted: o.mangle_quoted,
        platform: o.platform,
        output_format: o.output_format,
        needs_metafile: o.needs_metafile,
        source_map: o.source_map,
        exclude_sources_content: o.exclude_sources_content,
    }
}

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

mod compile;
pub use compile::*;
mod parse_file;
pub use parse_file::*;
mod plugins;
pub use plugins::*;

mod scan;
pub use scan::*;
mod process;
mod records;
