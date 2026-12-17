//! Port of esbuild's "internal/config/config.go".

use std::any::Any;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use go_std::{go_flags, strconv, SharedBytes};

use crate::{DefineExpr, ProcessedDefines};

// Go constants are package-level names (e.g. "config.TSJSXReact"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "config::TSJSXReact").
pub use MaybeBool::*;
pub use TSImportsNotUsedAsValues::*;
pub use TSTarget::*;
pub use TSJSX::*;

#[derive(Default, Debug)]
pub struct JSXOptions<'a> {
    pub factory: DefineExpr<'a>,
    pub fragment: DefineExpr<'a>,
    pub parse: bool,
    pub preserve: bool,
    pub automatic_runtime: bool,
    pub import_source: String,
    pub development: bool,
    pub side_effects: bool,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum TSJSX {
    #[default]
    TSJSXNone,
    TSJSXPreserve,
    TSJSXReactNative,
    TSJSXReact,
    TSJSXReactJSX,
    TSJSXReactJSXDev,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct TSOptions {
    pub config: TSConfig,
    pub parse: bool,
    pub no_ambiguous_less_than: bool,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct TSConfigJSX {
    // If not empty, these should override the default values
    // Note: "extends" distinguishes a nil slice from an explicitly empty slice.
    pub jsx_factory: Option<Vec<String>>, // Default if empty: "React.createElement"
    pub jsx_fragment_factory: Option<Vec<String>>, // Default if empty: "React.Fragment"
    pub jsx_import_source: Option<String>, // Default if empty: "react"
    pub jsx: TSJSX,
}

impl TSConfigJSX {
    /// This is used for "extends" in "tsconfig.json"
    pub fn apply_extended_config(&mut self, base: &Self) {
        if base.jsx_factory.is_some() {
            self.jsx_factory.clone_from(&base.jsx_factory);
        }
        if base.jsx_fragment_factory.is_some() {
            self.jsx_fragment_factory.clone_from(&base.jsx_fragment_factory);
        }
        if base.jsx_import_source.is_some() {
            self.jsx_import_source.clone_from(&base.jsx_import_source);
        }
        if base.jsx != TSJSXNone {
            self.jsx = base.jsx;
        }
    }

    pub fn apply_to(&self, jsx_options: &mut JSXOptions<'_>) {
        match self.jsx {
            TSJSXNone => {}
            TSJSXPreserve | TSJSXReactNative => {
                // Deliberately don't set "Preserve = true" here. Some tools from Vercel
                // apparently automatically set "jsx": "preserve" in "tsconfig.json" and
                // people are then confused when esbuild preserves their JSX. Ignoring this
                // value means you now have to explicitly pass "--jsx=preserve" to esbuild
                // to get this behavior.
            }
            TSJSXReact => {
                jsx_options.automatic_runtime = false;
                jsx_options.development = false;
            }
            TSJSXReactJSX => {
                jsx_options.automatic_runtime = true;
                // Deliberately don't set "Development = false" here. People want to be
                // able to have "react-jsx" in their "tsconfig.json" file and then swap
                // that to "react-jsxdev" by passing "--jsx-dev" to esbuild.
            }
            TSJSXReactJSXDev => {
                jsx_options.automatic_runtime = true;
                jsx_options.development = true;
            }
        }

        if let Some(parts) = self.jsx_factory.as_ref().filter(|parts| !parts.is_empty()) {
            jsx_options.factory = DefineExpr { parts: parts.clone(), ..Default::default() };
        }
        if let Some(parts) = self.jsx_fragment_factory.as_ref().filter(|parts| !parts.is_empty()) {
            jsx_options.fragment = DefineExpr { parts: parts.clone(), ..Default::default() };
        }
        if let Some(source) = &self.jsx_import_source {
            jsx_options.import_source.clone_from(source);
        }
    }
}

/// Note: This can currently only contain primitive values. It's compared
/// for equality using a structural equality comparison by the JS parser.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct TSConfig {
    pub experimental_decorators: MaybeBool,
    pub imports_not_used_as_values: TSImportsNotUsedAsValues,
    pub preserve_value_imports: MaybeBool,
    pub target: TSTarget,
    pub use_define_for_class_fields: MaybeBool,
    pub verbatim_module_syntax: MaybeBool,
}

impl TSConfig {
    /// This is used for "extends" in "tsconfig.json"
    pub fn apply_extended_config(&mut self, base: TSConfig) {
        if base.experimental_decorators != Unspecified {
            self.experimental_decorators = base.experimental_decorators;
        }
        if base.imports_not_used_as_values != TSImportsNotUsedAsValues_None {
            self.imports_not_used_as_values = base.imports_not_used_as_values;
        }
        if base.preserve_value_imports != Unspecified {
            self.preserve_value_imports = base.preserve_value_imports;
        }
        if base.target != TSTargetUnspecified {
            self.target = base.target;
        }
        if base.use_define_for_class_fields != Unspecified {
            self.use_define_for_class_fields = base.use_define_for_class_fields;
        }
        if base.verbatim_module_syntax != Unspecified {
            self.verbatim_module_syntax = base.verbatim_module_syntax;
        }
    }

    pub fn unused_import_flags(&self) -> TSUnusedImportFlags {
        let mut flags = TSUnusedImportFlags(0);
        if self.verbatim_module_syntax == True {
            return TS_UNUSED_IMPORT_KEEP_STMT | TS_UNUSED_IMPORT_KEEP_VALUES;
        }
        if self.preserve_value_imports == True {
            flags |= TS_UNUSED_IMPORT_KEEP_VALUES;
        }
        if self.imports_not_used_as_values == TSImportsNotUsedAsValues_Preserve
            || self.imports_not_used_as_values == TSImportsNotUsedAsValues_Error
        {
            flags |= TS_UNUSED_IMPORT_KEEP_STMT;
        }
        flags
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum MaybeBool {
    #[default]
    Unspecified,
    True,
    False,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
#[allow(non_camel_case_types)] // These are the names used in the Go code
pub enum TSImportsNotUsedAsValues {
    #[default]
    TSImportsNotUsedAsValues_None,
    TSImportsNotUsedAsValues_Remove,
    TSImportsNotUsedAsValues_Preserve,
    TSImportsNotUsedAsValues_Error,
}

go_flags! {
    /// These flags represent the following separate "tsconfig.json" settings:
    ///
    /// - importsNotUsedAsValues
    /// - preserveValueImports
    /// - verbatimModuleSyntax
    ///
    /// TypeScript prefers for people to use "verbatimModuleSyntax" and has
    /// deprecated the other two settings, but we must still support them.
    /// All settings are combined into these two behavioral flags for us.
    ///
    /// With !TSUnusedImport_KeepStmt && !TSUnusedImport_KeepValues:
    ///
    ///   "import 'foo'"                      => "import 'foo'"
    ///   "import * as unused from 'foo'"     => ""
    ///   "import { unused } from 'foo'"      => ""
    ///   "import { type unused } from 'foo'" => ""
    ///
    /// With TSUnusedImport_KeepStmt && !TSUnusedImport_KeepValues:
    ///
    ///   "import 'foo'"                      => "import 'foo'"
    ///   "import * as unused from 'foo'"     => "import 'foo'"
    ///   "import { unused } from 'foo'"      => "import 'foo'"
    ///   "import { type unused } from 'foo'" => "import 'foo'"
    ///
    /// With !TSUnusedImport_KeepStmt && TSUnusedImport_KeepValues:
    ///
    ///   "import 'foo'"                      => "import 'foo'"
    ///   "import * as unused from 'foo'"     => "import * as unused from 'foo'"
    ///   "import { unused } from 'foo'"      => "import { unused } from 'foo'"
    ///   "import { type unused } from 'foo'" => ""
    ///
    /// With TSUnusedImport_KeepStmt && TSUnusedImport_KeepValues:
    ///
    ///   "import 'foo'"                      => "import 'foo'"
    ///   "import * as unused from 'foo'"     => "import * as unused from 'foo'"
    ///   "import { unused } from 'foo'"      => "import { unused } from 'foo'"
    ///   "import { type unused } from 'foo'" => "import {} from 'foo'"
    pub struct TSUnusedImportFlags(u8);

    /// "importsNotUsedAsValues" != "remove"
    const TS_UNUSED_IMPORT_KEEP_STMT = 1 << 0;

    /// "preserveValueImports" == true
    const TS_UNUSED_IMPORT_KEEP_VALUES = 1 << 1;
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum TSTarget {
    #[default]
    TSTargetUnspecified,

    /// "useDefineForClassFields" defaults to false
    TSTargetBelowES2022,

    /// "useDefineForClassFields" defaults to true
    TSTargetAtOrAboveES2022,
}

pub use Platform::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum Platform {
    #[default]
    PlatformBrowser,
    PlatformNode,
    PlatformNeutral,
}

pub use SourceMap::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum SourceMap {
    #[default]
    SourceMapNone,
    SourceMapInline,
    SourceMapLinkedWithComment,
    SourceMapExternalWithoutComment,
    SourceMapInlineAndExternal,
}

pub use LegalComments::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum LegalComments {
    #[default]
    LegalCommentsInline,
    LegalCommentsNone,
    LegalCommentsEndOfFile,
    LegalCommentsLinkedWithComment,
    LegalCommentsExternalWithoutComment,
}

impl LegalComments {
    pub fn has_external_file(self) -> bool {
        matches!(self, LegalCommentsLinkedWithComment | LegalCommentsExternalWithoutComment)
    }
}

pub use Loader::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum Loader {
    #[default]
    LoaderNone,
    LoaderBase64,
    LoaderBinary,
    LoaderCopy,
    LoaderCSS,
    LoaderDataURL,
    LoaderDefault,
    LoaderEmpty,
    LoaderFile,
    LoaderGlobalCSS,
    LoaderJS,
    LoaderJSON,
    LoaderWithTypeJSON, // Has a "with { type: 'json' }" attribute
    LoaderJSX,
    LoaderLocalCSS,
    LoaderText,
    LoaderTS,
    LoaderTSNoAmbiguousLessThan, // Used with ".mts" and ".cts"
    LoaderTSX,
}

pub const LOADER_TO_STRING: [&str; LoaderTSX as usize + 1] = [
    "none",
    "base64",
    "binary",
    "copy",
    "css",
    "dataurl",
    "default",
    "empty",
    "file",
    "global-css",
    "js",
    "json",
    "json",
    "jsx",
    "local-css",
    "text",
    "ts",
    "ts",
    "tsx",
];

impl Loader {
    pub fn is_type_script(self) -> bool {
        matches!(self, LoaderTS | LoaderTSNoAmbiguousLessThan | LoaderTSX)
    }

    pub fn is_css(self) -> bool {
        matches!(self, LoaderCSS | LoaderGlobalCSS | LoaderLocalCSS)
    }

    pub fn can_have_source_map(self) -> bool {
        self.is_type_script()
            || self.is_css()
            || matches!(self, LoaderJS | LoaderJSX | LoaderJSON | LoaderWithTypeJSON | LoaderText)
    }
}

pub fn loader_from_file_extension(extension_to_loader: &HashMap<String, Loader>, base: &str) -> Loader {
    // Pick the loader with the longest matching extension. So if there's an
    // extension for ".css" and for ".module.css", we want to match the one for
    // ".module.css" before the one for ".css".
    let mut dots = base.match_indices('.').peekable();
    if dots.peek().is_none() {
        // If there's no extension, explicitly check for an extensionless loader
        return extension_to_loader.get("").copied().unwrap_or(LoaderNone);
    }
    for (i, _) in dots {
        if let Some(&loader) = extension_to_loader.get(&base[i..]) {
            return loader;
        }
    }
    LoaderNone
}

pub use Format::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum Format {
    // This is used when not bundling. It means to preserve whatever form the
    // import or export was originally in. ES6 syntax stays ES6 syntax and
    // CommonJS syntax stays CommonJS syntax.
    #[default]
    FormatPreserve,

    // IIFE stands for immediately-invoked function expression. That looks like
    // this:
    //
    //   (() => {
    //     ... bundled code ...
    //   })();
    //
    // If the optional GlobalName is configured, then we'll write out this:
    //
    //   let globalName = (() => {
    //     ... bundled code ...
    //     return exports;
    //   })();
    //
    FormatIIFE,

    // The CommonJS format looks like this:
    //
    //   ... bundled code ...
    //   module.exports = exports;
    //
    FormatCommonJS,

    // The ES module format looks like this:
    //
    //   ... bundled code ...
    //   export {...};
    //
    FormatESModule,
}

impl Format {
    pub fn keep_esm_import_export_syntax(self) -> bool {
        matches!(self, FormatPreserve | FormatESModule)
    }

    pub fn string(self) -> &'static str {
        match self {
            FormatIIFE => "iife",
            FormatCommonJS => "cjs",
            FormatESModule => "esm",
            FormatPreserve => "",
        }
    }
}

#[derive(Clone, Default, Debug)]
pub struct StdinInfo {
    pub contents: SharedBytes,
    pub source_file: String,
    pub abs_resolve_dir: String,
    pub loader: Loader,
}

#[derive(Clone, Default, Debug)]
pub struct WildcardPattern {
    pub prefix: String,
    pub suffix: String,
}

#[derive(Clone, Default, Debug)]
pub struct ExternalMatchers {
    pub exact: HashMap<String, bool>,
    pub patterns: Vec<WildcardPattern>,
}

impl ExternalMatchers {
    pub fn has_matchers(&self) -> bool {
        !self.exact.is_empty() || !self.patterns.is_empty()
    }
}

#[derive(Clone, Default, Debug)]
pub struct ExternalSettings {
    pub pre_resolve: ExternalMatchers,
    pub post_resolve: ExternalMatchers,
}

pub use APICall::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum APICall {
    #[default]
    BuildCall,
    TransformCall,
}

pub use Mode::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum Mode {
    #[default]
    ModePassThrough,
    ModeConvertFormat,
    ModeBundle,
}

#[derive(Default, Debug)]
pub struct CancelFlag(AtomicU32);

impl CancelFlag {
    pub fn cancel(&self) {
        self.0.store(1, Ordering::SeqCst);
    }

    /// This checks for nil in one place so we don't have to do that everywhere
    pub fn did_cancel(flag: Option<&Self>) -> bool {
        flag.is_some_and(|flag| flag.0.load(Ordering::SeqCst) != 0)
    }
}

// Note: The validated mangle cache contains strings or false. A missing
// mapping, a reserved name (false), and a disabled cache (nil) are distinct.
// Note: The names are bytes and not strings because they can come from string literals with
// lone surrogates (in the JSON file of the cache, or in the code), which Go keeps as bytes
pub type MangleCache = HashMap<Vec<u8>, Option<Vec<u8>>>;
pub type MangleCacheCallback<'cb> = dyn FnMut(Option<&mut MangleCache>, &mut HashMap<Vec<u8>, bool>) + 'cb;
pub type ExclusiveMangleCacheUpdate = Arc<dyn Fn(&mut MangleCacheCallback<'_>) + Send + Sync>;

#[derive(Default)]
pub struct Options<'a> {
    pub module_type_data: js_ast::ModuleTypeData,
    pub defines: Option<Arc<ProcessedDefines<'a>>>,
    pub ts_always_strict: Option<Arc<TSAlwaysStrict>>,
    pub mangle_props: Option<Regexp>,
    pub reserve_props: Option<Regexp>,
    pub cancel_flag: Option<Arc<CancelFlag>>,

    // When mangling property names, call this function with a callback and do
    // the property name mangling inside the callback. The callback takes an
    // argument which is the mangle cache map to mutate. These callbacks are
    // serialized so mutating the map does not require extra synchronization.
    //
    // This is a callback for determinism reasons. We may be building multiple
    // entry points in parallel that are supposed to share a single cache. We
    // don't want the order that each entry point mangles properties in to cause
    // the output to change, so we serialize the property mangling over all entry
    // points in entry point order. However, we still want to link everything in
    // parallel so only property mangling is serialized, which is implemented by
    // this function blocking until the previous entry point's property mangling
    // has finished.
    pub exclusive_mangle_cache_update: Option<ExclusiveMangleCacheUpdate>,

    // This is the original information that was used to generate the
    // unsupported feature sets above. It's used for error messages.
    pub original_target_env: String,

    pub drop_labels: Vec<String>,
    pub extension_order: Vec<String>,
    pub main_fields: Vec<String>,
    pub conditions: Vec<String>,
    pub abs_node_paths: Vec<String>, // The "NODE_PATH" variable from Node.js
    pub external_settings: ExternalSettings,
    pub external_packages: bool,
    pub package_aliases: HashMap<String, String>,

    pub abs_output_file: String,
    pub abs_output_dir: String,
    pub abs_output_base: String,
    pub output_extension_js: String,
    pub output_extension_css: String,
    pub global_name: Vec<String>,
    pub ts_config_path: String,
    pub ts_config_raw: SharedBytes,
    pub extension_to_loader: HashMap<String, Loader>,

    pub public_path: String,
    pub inject_paths: Vec<String>,
    pub injected_defines: Vec<InjectedDefine<'a>>,
    pub injected_files: Vec<InjectedFile>,

    pub js_banner: SharedBytes,
    pub js_footer: SharedBytes,
    pub css_banner: SharedBytes,
    pub css_footer: SharedBytes,

    pub entry_path_template: Vec<PathTemplate>,
    pub chunk_path_template: Vec<PathTemplate>,
    pub asset_path_template: Vec<PathTemplate>,

    pub plugins: Vec<Plugin>,
    pub source_root: String,
    pub stdin: Option<Arc<StdinInfo>>,
    pub jsx: JSXOptions<'a>,
    pub line_limit: isize,

    pub css_prefix_data: HashMap<css_ast::D, compat::CSSPrefix>,
    pub unsupported_js_features: compat::JSFeature,
    pub unsupported_css_features: compat::CSSFeature,

    pub unsupported_js_feature_overrides: compat::JSFeature,
    pub unsupported_js_feature_overrides_mask: compat::JSFeature,
    pub unsupported_css_feature_overrides: compat::CSSFeature,
    pub unsupported_css_feature_overrides_mask: compat::CSSFeature,

    pub ts: TSOptions,
    pub mode: Mode,
    pub preserve_symlinks: bool,
    pub minify_whitespace: bool,
    pub minify_identifiers: bool,
    pub minify_syntax: bool,
    pub profiler_names: bool,
    pub code_splitting: bool,
    pub watch_mode: bool,
    pub allow_overwrite: bool,
    pub legal_comments: LegalComments,

    pub log_path_style: logger::PathStyle,
    pub code_path_style: logger::PathStyle,
    pub metafile_path_style: logger::PathStyle,
    pub sourcemap_path_style: logger::PathStyle,

    // If true, make sure to generate a single file that can be written to stdout
    pub write_to_stdout: bool,

    // Large bundles minify the metafile JSON to reduce its size
    pub metafile_format: MetafileFormat,

    pub omit_runtime_for_tests: bool,
    pub omit_jsx_runtime_for_tests: bool,
    pub ascii_only: bool,
    pub keep_names: bool,
    pub ignore_dce_annotations: bool,
    pub tree_shaking: bool,
    pub drop_debugger: bool,
    pub mangle_quoted: bool,
    pub platform: Platform,
    pub output_format: Format,
    pub needs_metafile: bool,
    pub source_map: SourceMap,
    pub exclude_sources_content: bool,
}

#[derive(Clone, Default, Debug)]
pub struct TSAlwaysStrict {
    // This information is only used for error messages
    pub name: String,
    pub source: logger::Source,
    pub range: logger::Range,

    // This information can affect code transformation
    pub value: bool,
}

pub use PathPlaceholder::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum PathPlaceholder {
    #[default]
    NoPlaceholder,

    // The relative path from the original parent directory to the configured
    // "outbase" directory, or to the lowest common ancestor directory
    DirPlaceholder,

    // The original name of the file, or the manual chunk name, or the name of
    // the type of output file ("entry" or "chunk" or "asset")
    NamePlaceholder,

    // A hash of the contents of this file, and the contents and output paths of
    // all dependencies (except for their hash placeholders)
    HashPlaceholder,

    // The original extension of the file, or the name of the output file
    // (e.g. "css", "svg", "png")
    ExtPlaceholder,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct PathTemplate {
    pub data: String,
    pub placeholder: PathPlaceholder,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct PathPlaceholders<'a> {
    pub dir: Option<&'a str>,
    pub name: Option<&'a str>,
    pub hash: Option<&'a str>,
    pub ext: Option<&'a str>,
}

impl<'a> PathPlaceholders<'a> {
    pub fn get(self, placeholder: PathPlaceholder) -> Option<&'a str> {
        match placeholder {
            DirPlaceholder => self.dir,
            NamePlaceholder => self.name,
            HashPlaceholder => self.hash,
            ExtPlaceholder => self.ext,
            NoPlaceholder => None,
        }
    }
}

pub fn template_to_string(template: &[PathTemplate]) -> Cow<'_, str> {
    if let [PathTemplate { data, placeholder: NoPlaceholder }] = template {
        // Avoid allocations in this case
        return Cow::Borrowed(data);
    }
    let mut sb = String::new();
    for part in template {
        sb.push_str(&part.data);
        sb.push_str(match part.placeholder {
            DirPlaceholder => "[dir]",
            NamePlaceholder => "[name]",
            HashPlaceholder => "[hash]",
            ExtPlaceholder => "[ext]",
            NoPlaceholder => "",
        });
    }
    Cow::Owned(sb)
}

pub fn has_placeholder(template: &[PathTemplate], placeholder: PathPlaceholder) -> bool {
    template.iter().any(|part| part.placeholder == placeholder)
}

pub fn substitute_template<'t>(
    template: &'t [PathTemplate],
    placeholders: PathPlaceholders<'_>,
) -> Cow<'t, [PathTemplate]> {
    // Don't allocate if no substitution is possible and the template is already minimal
    let should_substitute = template.iter().enumerate().any(|(i, part)| {
        placeholders.get(part.placeholder).is_some() || (part.placeholder == NoPlaceholder && i + 1 < template.len())
    });
    if !should_substitute {
        return Cow::Borrowed(template);
    }

    // Otherwise, substitute and merge as appropriate
    let mut result: Vec<PathTemplate> = Vec::with_capacity(template.len());
    for part in template {
        let last = match result.last_mut() {
            Some(last) if last.placeholder == NoPlaceholder => {
                last.data.push_str(&part.data);
                last.placeholder = part.placeholder;
                last
            }
            _ => {
                result.push(part.clone());
                result.last_mut().unwrap()
            }
        };
        if let Some(sub) = placeholders.get(part.placeholder) {
            last.data.push_str(sub);
            last.placeholder = NoPlaceholder;
        }
    }
    Cow::Owned(result)
}

pub fn should_call_runtime_require(mode: Mode, output_format: Format) -> bool {
    mode == ModeBundle && output_format != FormatCommonJS
}

#[derive(Debug)]
pub struct InjectedDefine<'a> {
    pub data: js_ast::E<'a>,
    pub name: String,
    pub source: logger::Source,
}

#[derive(Clone, Default, Debug)]
pub struct InjectedFile {
    pub exports: Vec<InjectableExport>,
    pub define_name: String, // For injected files generated when you "--define" a non-literal
    pub source: logger::Source,
    pub is_copy_loader: bool, // If you set the loader to "copy" (see https://github.com/evanw/esbuild/issues/3041)
}

#[derive(Clone, Default, Debug)]
pub struct InjectableExport {
    pub alias: String,
    pub loc: logger::Loc,
}

// Note: Go uses *regexp.Regexp. The embedding API supplies the matcher so
// this crate does not depend on a regular expression engine.
#[derive(Clone)]
pub struct Regexp(pub Arc<dyn Fn(&str) -> bool + Send + Sync>);

impl Regexp {
    pub fn match_string(&self, text: &str) -> bool {
        (self.0)(text)
    }
}

static FILTER_CACHE: LazyLock<Mutex<HashMap<String, Regexp>>> = LazyLock::new(Default::default);

fn compile_filter(filter: &str, compile: impl FnOnce(&str) -> Option<Regexp>) -> Option<Regexp> {
    if filter.is_empty() {
        // Must provide a filter
        return None;
    }

    // Cache hit?
    if let Some(result) = FILTER_CACHE.lock().unwrap().get(filter) {
        return Some(result.clone());
    }

    // Cache miss
    let result = compile(filter)?;

    // Cache for next time
    FILTER_CACHE.lock().unwrap().insert(filter.to_owned(), result.clone());
    Some(result)
}

/// Note: The caller supplies the equivalent of Go's regexp.Compile on a cache
/// miss. It must implement the same syntax for all callers sharing the cache.
/// Invalid UTF-8 is rejected before compilation, but quoted byte-for-byte.
pub fn compile_filter_for_plugin(
    plugin_name: &str,
    kind: &str,
    filter: impl AsRef<[u8]>,
    compile: impl FnOnce(&str) -> Option<Regexp>,
) -> Result<Regexp, String> {
    let filter = filter.as_ref();
    if filter.is_empty() {
        return Err(format!("[{plugin_name}] {} is missing a filter", strconv::quote_str(kind)));
    }

    std::str::from_utf8(filter).ok().and_then(|s| compile_filter(s, compile)).ok_or_else(|| {
        format!(
            "[{plugin_name}] {} filter is not a valid Go regular expression: {}",
            strconv::quote_str(kind),
            strconv::quote(filter)
        )
    })
}

pub fn plugin_applies_to_path(path: &logger::Path, filter: &Regexp, namespace: &str) -> bool {
    (namespace.is_empty() || path.namespace == namespace) && filter.match_string(&path.text)
}

////////////////////////////////////////////////////////////////////////////////
// Plugin API

pub type PluginData = Arc<dyn Any + Send + Sync>;
pub type PluginError = Arc<dyn std::error::Error + Send + Sync>;

#[derive(Clone, Default)]
pub struct Plugin {
    pub name: String,
    pub on_start: Vec<OnStart>,
    pub on_resolve: Vec<OnResolve>,
    pub on_load: Vec<OnLoad>,
}

#[derive(Clone)]
pub struct OnStart {
    pub callback: Arc<dyn Fn() -> OnStartResult + Send + Sync>,
    pub name: String,
}

#[derive(Default)]
pub struct OnStartResult {
    pub thrown_error: Option<PluginError>,
    pub msgs: Vec<logger::Msg>,
}

#[derive(Clone)]
pub struct OnResolve {
    pub filter: Regexp,
    pub callback: Arc<dyn Fn(OnResolveArgs) -> OnResolveResult + Send + Sync>,
    pub name: String,
    pub namespace: String,
}

#[derive(Default)]
pub struct OnResolveArgs {
    pub path: String,
    pub resolve_dir: String,
    pub plugin_data: Option<PluginData>,
    pub importer: logger::Path,
    pub kind: ast::ImportKind,
    pub with: logger::ImportAttributes,
}

#[derive(Default)]
pub struct OnResolveResult {
    pub plugin_name: String,

    pub msgs: Vec<logger::Msg>,
    pub thrown_error: Option<PluginError>,

    pub abs_watch_files: Vec<String>,
    pub abs_watch_dirs: Vec<String>,

    pub plugin_data: Option<PluginData>,
    pub path: logger::Path,
    pub external: bool,
    pub is_side_effect_free: bool,
}

#[derive(Clone)]
pub struct OnLoad {
    pub filter: Regexp,
    pub callback: Arc<dyn Fn(OnLoadArgs) -> OnLoadResult + Send + Sync>,
    pub name: String,
    pub namespace: String,
}

#[derive(Default)]
pub struct OnLoadArgs {
    pub plugin_data: Option<PluginData>,
    pub path: logger::Path,
}

#[derive(Default)]
pub struct OnLoadResult {
    pub plugin_name: String,

    pub contents: Option<SharedBytes>,
    pub abs_resolve_dir: String,
    pub plugin_data: Option<PluginData>,

    pub msgs: Vec<logger::Msg>,
    pub thrown_error: Option<PluginError>,

    pub abs_watch_files: Vec<String>,
    pub abs_watch_dirs: Vec<String>,

    pub loader: Loader,
}

pub fn pretty_print_target_environment(
    original_target_env: &str,
    unsupported_js_feature_overrides_mask: compat::JSFeature,
) -> String {
    let mut description = String::from("the configured target environment");
    if !original_target_env.is_empty() {
        description.push_str(" (");
        description.push_str(original_target_env);
        let count = unsupported_js_feature_overrides_mask.0.count_ones();
        if count != 0 {
            let s = if count == 1 { "" } else { "s" };
            description.push_str(&format!(" + {count} override{s}"));
        }
        description.push(')');
    }
    description
}

pub use MetafileFormat::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum MetafileFormat {
    #[default]
    UnminifiedMetafile,
    MinifiedMetafile,
}

impl MetafileFormat {
    pub fn maybe_remove_whitespace(self, fmt: &[u8]) -> Cow<'_, [u8]> {
        if self == MinifiedMetafile {
            let keep = |&c: &u8| c != b' ' && c != b'\n';
            let result_len = fmt.iter().copied().filter(keep).count();
            let mut result = Vec::with_capacity(result_len);
            result.extend(fmt.iter().copied().filter(keep));
            Cow::Owned(result)
        } else {
            Cow::Borrowed(fmt)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_cache() {
        assert!(compile_filter("", |_| panic!()).is_none());
        let re = Regexp(Arc::new(|s| s == "cached"));
        let first = compile_filter("^cached$", |_| Some(re)).unwrap();
        let second = compile_filter("^cached$", |_| panic!()).unwrap();
        assert!(Arc::ptr_eq(&first.0, &second.0));
        for _ in 0..2 {
            let mut called = false;
            assert!(compile_filter("(", |_| {
                called = true;
                None
            })
            .is_none());
            assert!(called);
        }
        let reject = Regexp(Arc::new(|_| panic!()));
        assert!(!plugin_applies_to_path(&logger::Path::default(), &reject, "file"));
    }
}
