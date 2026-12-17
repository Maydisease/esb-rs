// Port of "pkg/api/api.go"

use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use go_std::{go_flags, SharedBytes};

use crate::EngineName;

// Note: Go's "interface{}" for Message.Detail and PluginData becomes a
// thread-safe trait object matching logger::MsgData::user_detail and
// config::PluginData.
pub type UserDetail = Arc<dyn Any + Send + Sync>;
pub type PluginData = Arc<dyn Any + Send + Sync>;

// Note: Go's "error" interface in BuildContext and plugin callbacks becomes a
// thread-safe, cheaply clonable trait object matching config::PluginError.
pub type Error = Arc<dyn std::error::Error + Send + Sync>;

// Note: Go represents MangleCache as "map[string]interface{}" where valid values
// are string (mapped name) or false (do not mangle), and a nil map disables the
// cache. Here a validated cache is HashMap<Vec<u8>, Option<Vec<u8>>> (matching
// config::MangleCache, with None representing false) and options/results wrap
// it in Option<MangleCache> so None represents Go's nil map.
//
// The names are bytes and not strings because they can come from string
// literals with lone surrogates, which Go keeps as bytes that aren't UTF-8.
// For a name that is text, use "name.as_bytes().to_vec()" or "name.into_bytes()".
pub type MangleCache = HashMap<Vec<u8>, Option<Vec<u8>>>;

// Note: Go callbacks are invoked from worker, watcher, and HTTP server
// goroutines, so they are represented as Arc<dyn Fn(...) + Send + Sync>
// closures. Plugin callbacks return "(ResultStruct, Option<Error>)" rather
// than "Result<ResultStruct, Error>" because Go's api_impl.go inspects fields
// such as PluginName, WatchFiles, WatchDirs, Errors, and Warnings even when
// the callback also returns a non-nil error.
pub type OnRequestCallback = Arc<dyn Fn(ServeOnRequestArgs) + Send + Sync>;
pub type PluginSetupCallback = Arc<dyn Fn(&mut PluginBuild<'_>) + Send + Sync>;
pub type ResolveCallback = Arc<dyn Fn(&str, ResolveOptions) -> ResolveResult + Send + Sync>;
pub type OnStartCallback = Arc<dyn Fn() -> (OnStartResult, Option<Error>) + Send + Sync>;
pub type OnEndCallback = Arc<dyn Fn(&mut BuildResult) -> (OnEndResult, Option<Error>) + Send + Sync>;
pub type OnResolveCallback = Arc<dyn Fn(OnResolveArgs) -> (OnResolveResult, Option<Error>) + Send + Sync>;
pub type OnLoadCallback = Arc<dyn Fn(OnLoadArgs) -> (OnLoadResult, Option<Error>) + Send + Sync>;
pub type OnDisposeCallback = Arc<dyn Fn() + Send + Sync>;

// Go constants are package-level names (e.g. "api.LogLevelInfo"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "api::LogLevelInfo").
pub use Charset::*;
pub use Format::*;
pub use LegalComments::*;
pub use Loader::*;
pub use LogLevel::*;
pub use LogStyle::*;
pub use MangleQuoted::*;
pub use MessageKind::*;
pub use Packages::*;
pub use Platform::*;
pub use ResolveKind::*;
pub use SideEffects::*;
pub use SourceMap::*;
pub use SourcesContent::*;
pub use StderrColor::*;
pub use Target::*;
pub use TreeShaking::*;
pub use JSX::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum SourceMap {
    #[default]
    SourceMapNone,
    SourceMapInline,
    SourceMapLinked,
    SourceMapExternal,
    SourceMapInlineAndExternal,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum SourcesContent {
    #[default]
    SourcesContentInclude,
    SourcesContentExclude,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum LegalComments {
    #[default]
    LegalCommentsDefault,
    LegalCommentsNone,
    LegalCommentsInline,
    LegalCommentsEndOfFile,
    LegalCommentsLinked,
    LegalCommentsExternal,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum JSX {
    #[default]
    JSXTransform,
    JSXPreserve,
    JSXAutomatic,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum Target {
    #[default]
    DefaultTarget,
    ESNext,
    ES5,
    ES2015,
    ES2016,
    ES2017,
    ES2018,
    ES2019,
    ES2020,
    ES2021,
    ES2022,
    ES2023,
    ES2024,
    ES2025,
    ES2026,
}

#[repr(u16)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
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
    LoaderJSX,
    LoaderLocalCSS,
    LoaderText,
    LoaderTS,
    LoaderTSX,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum Platform {
    #[default]
    PlatformDefault,
    PlatformBrowser,
    PlatformNode,
    PlatformNeutral,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum Format {
    #[default]
    FormatDefault,
    FormatIIFE,
    FormatCommonJS,
    FormatESModule,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum Packages {
    #[default]
    PackagesDefault,
    PackagesBundle,
    PackagesExternal,
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct Engine {
    pub name: EngineName,
    pub version: String,
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct Location {
    pub file: String,
    pub namespace: String,
    /// 1-based
    pub line: isize,
    /// 0-based, in bytes
    pub column: isize,
    /// in bytes
    pub length: isize,
    // Note: LineText is a substring of source file contents and may contain
    // invalid UTF-8; Column and Length are byte offsets into it.
    pub line_text: SharedBytes,
    pub suggestion: String,
}

#[derive(Clone, Default)]
pub struct Message {
    pub id: String,
    pub plugin_name: String,
    pub text: String,
    pub location: Option<Box<Location>>,
    pub notes: Vec<Note>,

    /// Optional user-specified data that is passed through unmodified. You can
    /// use this to stash the original error, for example.
    pub detail: Option<UserDetail>,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Message")
            .field("id", &self.id)
            .field("plugin_name", &self.plugin_name)
            .field("text", &self.text)
            .field("location", &self.location)
            .field("notes", &self.notes)
            .field("detail", &self.detail.as_ref().map(|_| "..."))
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct Note {
    pub text: String,
    pub location: Option<Box<Location>>,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum StderrColor {
    #[default]
    ColorIfTerminal,
    ColorNever,
    ColorAlways,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum LogLevel {
    #[default]
    LogLevelSilent,
    LogLevelVerbose,
    LogLevelDebug,
    LogLevelInfo,
    LogLevelWarning,
    LogLevelError,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum LogStyle {
    #[default]
    LogStyleDefault,
    LogStyleClang,
    LogStyleVisualStudio,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum Charset {
    #[default]
    CharsetDefault,
    CharsetASCII,
    CharsetUTF8,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum TreeShaking {
    #[default]
    TreeShakingDefault,
    TreeShakingFalse,
    TreeShakingTrue,
}

go_flags! {
    pub struct Drop(u8);
    const DROP_CONSOLE = 1 << 0;
    const DROP_DEBUGGER = 1 << 1;
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum MangleQuoted {
    #[default]
    MangleQuotedFalse,
    MangleQuotedTrue,
}

go_flags! {
    pub struct AbsPaths(u8);
    const CODE_ABS_PATH = 1 << 0;
    const LOG_ABS_PATH = 1 << 1;
    const METAFILE_ABS_PATH = 1 << 2;
}

////////////////////////////////////////////////////////////////////////////////
// Build API

#[derive(Clone, Default, Debug)]
pub struct BuildOptions {
    /// Documentation: <https://esbuild.github.io/api/#color>
    pub color: StderrColor,
    /// Documentation: <https://esbuild.github.io/api/#log-level>
    pub log_level: LogLevel,
    /// Documentation: <https://esbuild.github.io/api/#log-style>
    pub log_style: LogStyle,
    /// Documentation: <https://esbuild.github.io/api/#log-limit>
    pub log_limit: isize,
    /// Documentation: <https://esbuild.github.io/api/#log-override>
    pub log_override: HashMap<String, LogLevel>,
    /// Documentation: <https://esbuild.github.io/api/#abs-path>
    pub abs_paths: AbsPaths,

    /// Documentation: <https://esbuild.github.io/api/#sourcemap>
    pub sourcemap: SourceMap,
    /// Documentation: <https://esbuild.github.io/api/#source-root>
    pub source_root: String,
    /// Documentation: <https://esbuild.github.io/api/#sources-content>
    pub sources_content: SourcesContent,

    /// Documentation: <https://esbuild.github.io/api/#target>
    pub target: Target,
    /// Documentation: <https://esbuild.github.io/api/#target>
    pub engines: Vec<Engine>,
    /// Documentation: <https://esbuild.github.io/api/#supported>
    pub supported: HashMap<String, bool>,

    /// Documentation: <https://esbuild.github.io/api/#mangle-props>
    pub mangle_props: String,
    /// Documentation: <https://esbuild.github.io/api/#mangle-props>
    pub reserve_props: String,
    /// Documentation: <https://esbuild.github.io/api/#mangle-props>
    pub mangle_quoted: MangleQuoted,
    /// Documentation: <https://esbuild.github.io/api/#mangle-props>
    // Note: Option distinguishes nil (cache disabled) from an empty map (cache enabled).
    pub mangle_cache: Option<MangleCache>,
    /// Documentation: <https://esbuild.github.io/api/#drop>
    pub drop: Drop,
    /// Documentation: <https://esbuild.github.io/api/#drop-labels>
    pub drop_labels: Vec<String>,
    /// Documentation: <https://esbuild.github.io/api/#minify>
    pub minify_whitespace: bool,
    /// Documentation: <https://esbuild.github.io/api/#minify>
    pub minify_identifiers: bool,
    /// Documentation: <https://esbuild.github.io/api/#minify>
    pub minify_syntax: bool,
    /// Documentation: <https://esbuild.github.io/api/#line-limit>
    pub line_limit: isize,
    /// Documentation: <https://esbuild.github.io/api/#charset>
    pub charset: Charset,
    /// Documentation: <https://esbuild.github.io/api/#tree-shaking>
    pub tree_shaking: TreeShaking,
    /// Documentation: <https://esbuild.github.io/api/#ignore-annotations>
    pub ignore_annotations: bool,
    /// Documentation: <https://esbuild.github.io/api/#legal-comments>
    pub legal_comments: LegalComments,

    /// Documentation: <https://esbuild.github.io/api/#jsx-mode>
    pub jsx: JSX,
    /// Documentation: <https://esbuild.github.io/api/#jsx-factory>
    pub jsx_factory: String,
    /// Documentation: <https://esbuild.github.io/api/#jsx-fragment>
    pub jsx_fragment: String,
    /// Documentation: <https://esbuild.github.io/api/#jsx-import-source>
    pub jsx_import_source: String,
    /// Documentation: <https://esbuild.github.io/api/#jsx-dev>
    pub jsx_dev: bool,
    /// Documentation: <https://esbuild.github.io/api/#jsx-side-effects>
    pub jsx_side_effects: bool,

    /// Documentation: <https://esbuild.github.io/api/#define>
    pub define: HashMap<String, String>,
    /// Documentation: <https://esbuild.github.io/api/#pure>
    pub pure: Vec<String>,
    /// Documentation: <https://esbuild.github.io/api/#keep-names>
    pub keep_names: bool,

    /// Documentation: <https://esbuild.github.io/api/#global-name>
    pub global_name: String,
    /// Documentation: <https://esbuild.github.io/api/#bundle>
    pub bundle: bool,
    /// Documentation: <https://esbuild.github.io/api/#preserve-symlinks>
    pub preserve_symlinks: bool,
    /// Documentation: <https://esbuild.github.io/api/#splitting>
    pub splitting: bool,
    /// Documentation: <https://esbuild.github.io/api/#outfile>
    pub outfile: String,
    /// Documentation: <https://esbuild.github.io/api/#metafile>
    pub metafile: bool,
    /// Documentation: <https://esbuild.github.io/api/#outdir>
    pub outdir: String,
    /// Documentation: <https://esbuild.github.io/api/#outbase>
    pub outbase: String,
    /// Documentation: <https://esbuild.github.io/api/#working-directory>
    pub abs_working_dir: String,
    /// Documentation: <https://esbuild.github.io/api/#platform>
    pub platform: Platform,
    /// Documentation: <https://esbuild.github.io/api/#format>
    pub format: Format,
    /// Documentation: <https://esbuild.github.io/api/#external>
    pub external: Vec<String>,
    /// Documentation: <https://esbuild.github.io/api/#packages>
    pub packages: Packages,
    /// Documentation: <https://esbuild.github.io/api/#alias>
    pub alias: HashMap<String, String>,
    /// Documentation: <https://esbuild.github.io/api/#main-fields>
    // Note: Option distinguishes nil (use platform defaults) from an explicit empty slice.
    pub main_fields: Option<Vec<String>>,
    /// Documentation: <https://esbuild.github.io/api/#conditions>
    // Note: Option distinguishes nil (enable default "module" condition) from an explicit empty slice.
    pub conditions: Option<Vec<String>>,
    /// Documentation: <https://esbuild.github.io/api/#loader>
    pub loader: HashMap<String, Loader>,
    /// Documentation: <https://esbuild.github.io/api/#resolve-extensions>
    // Note: Option distinguishes nil (use default extension list) from an explicit empty slice.
    pub resolve_extensions: Option<Vec<String>>,
    /// Documentation: <https://esbuild.github.io/api/#tsconfig>
    pub tsconfig: String,
    /// Documentation: <https://esbuild.github.io/api/#tsconfig-raw>
    // Note: Source file contents (matches config::Options::ts_config_raw).
    pub tsconfig_raw: SharedBytes,
    /// Documentation: <https://esbuild.github.io/api/#out-extension>
    pub out_extension: HashMap<String, String>,
    /// Documentation: <https://esbuild.github.io/api/#public-path>
    pub public_path: String,
    /// Documentation: <https://esbuild.github.io/api/#inject>
    pub inject: Vec<String>,
    /// Documentation: <https://esbuild.github.io/api/#banner>
    // Note: Banner values are raw output bytes (matches config::Options::{js_banner, css_banner}).
    pub banner: HashMap<String, SharedBytes>,
    /// Documentation: <https://esbuild.github.io/api/#footer>
    // Note: Footer values are raw output bytes (matches config::Options::{js_footer, css_footer}).
    pub footer: HashMap<String, SharedBytes>,
    /// Documentation: <https://esbuild.github.io/api/#node-paths>
    pub node_paths: Vec<String>,

    /// Documentation: <https://esbuild.github.io/api/#entry-names>
    pub entry_names: String,
    /// Documentation: <https://esbuild.github.io/api/#chunk-names>
    pub chunk_names: String,
    /// Documentation: <https://esbuild.github.io/api/#asset-names>
    pub asset_names: String,

    /// Documentation: <https://esbuild.github.io/api/#entry-points>
    pub entry_points: Vec<String>,
    /// Documentation: <https://esbuild.github.io/api/#entry-points>
    pub entry_points_advanced: Vec<EntryPoint>,

    /// Documentation: <https://esbuild.github.io/api/#stdin>
    pub stdin: Option<StdinOptions>,
    /// Documentation: <https://esbuild.github.io/api/#write>
    pub write: bool,
    /// Documentation: <https://esbuild.github.io/api/#allow-overwrite>
    pub allow_overwrite: bool,
    /// Documentation: <https://esbuild.github.io/plugins/>
    pub plugins: Vec<Plugin>,
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct EntryPoint {
    pub input_path: String,
    pub output_path: String,
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct StdinOptions {
    // Note: Stdin may hold arbitrary binary or non-UTF-8 source bytes
    // (matches config::StdinInfo::contents).
    pub contents: SharedBytes,
    pub resolve_dir: String,
    pub sourcefile: String,
    pub loader: Loader,
}

#[derive(Clone, Default, Debug)]
pub struct BuildResult {
    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,

    pub output_files: Vec<OutputFile>,
    pub metafile: String,
    pub mangle_cache: Option<MangleCache>,
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct OutputFile {
    pub path: String,
    pub contents: Vec<u8>,
    pub hash: String,
}

/// Documentation: <https://esbuild.github.io/api/#build>
pub fn build(options: BuildOptions) -> BuildResult {
    // Note: wasm32-unknown-unknown has no system clock.
    #[cfg(not(target_arch = "wasm32"))]
    let start = Some(std::time::Instant::now());
    #[cfg(target_arch = "wasm32")]
    let start = None;
    let arena = arena::Arena::new();
    let (ctx, options) = match crate::context::context_impl(arena.alloc(), options) {
        Ok(pair) => pair,
        Err(errors) => return BuildResult { errors, ..Default::default() },
    };
    let state = ctx.rebuild_state(Some(options));
    let result = Arc::try_unwrap(state).map_or_else(|s| s.result.clone(), |s| s.result);

    // Print a summary of the generated files to stderr. Except don't do
    // this if the terminal is already being used for something else.
    if ctx.args.log_options.log_level <= logger::LevelInfo && !ctx.args.write_to_stdout {
        crate::api_impl::print_summary(ctx.args.log_options.color, &result.output_files, start);
    }

    ctx.dispose();
    result
}

////////////////////////////////////////////////////////////////////////////////
// Transform API

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct TransformOptions {
    /// Documentation: <https://esbuild.github.io/api/#color>
    pub color: StderrColor,
    /// Documentation: <https://esbuild.github.io/api/#log-level>
    pub log_level: LogLevel,
    /// Documentation: <https://esbuild.github.io/api/#log-style>
    pub log_style: LogStyle,
    /// Documentation: <https://esbuild.github.io/api/#log-limit>
    pub log_limit: isize,
    /// Documentation: <https://esbuild.github.io/api/#log-override>
    pub log_override: HashMap<String, LogLevel>,
    /// Documentation: <https://esbuild.github.io/api/#abs-path>
    pub abs_paths: AbsPaths,

    /// Documentation: <https://esbuild.github.io/api/#sourcemap>
    pub sourcemap: SourceMap,
    /// Documentation: <https://esbuild.github.io/api/#source-root>
    pub source_root: String,
    /// Documentation: <https://esbuild.github.io/api/#sources-content>
    pub sources_content: SourcesContent,

    /// Documentation: <https://esbuild.github.io/api/#target>
    pub target: Target,
    /// Documentation: <https://esbuild.github.io/api/#target>
    pub engines: Vec<Engine>,
    /// Documentation: <https://esbuild.github.io/api/#supported>
    pub supported: HashMap<String, bool>,

    /// Documentation: <https://esbuild.github.io/api/#platform>
    pub platform: Platform,
    /// Documentation: <https://esbuild.github.io/api/#format>
    pub format: Format,
    /// Documentation: <https://esbuild.github.io/api/#global-name>
    pub global_name: String,

    /// Documentation: <https://esbuild.github.io/api/#mangle-props>
    pub mangle_props: String,
    /// Documentation: <https://esbuild.github.io/api/#mangle-props>
    pub reserve_props: String,
    /// Documentation: <https://esbuild.github.io/api/#mangle-props>
    pub mangle_quoted: MangleQuoted,
    /// Documentation: <https://esbuild.github.io/api/#mangle-props>
    pub mangle_cache: Option<MangleCache>,
    /// Documentation: <https://esbuild.github.io/api/#drop>
    pub drop: Drop,
    /// Documentation: <https://esbuild.github.io/api/#drop-labels>
    pub drop_labels: Vec<String>,
    /// Documentation: <https://esbuild.github.io/api/#minify>
    pub minify_whitespace: bool,
    /// Documentation: <https://esbuild.github.io/api/#minify>
    pub minify_identifiers: bool,
    /// Documentation: <https://esbuild.github.io/api/#minify>
    pub minify_syntax: bool,
    /// Documentation: <https://esbuild.github.io/api/#line-limit>
    pub line_limit: isize,
    /// Documentation: <https://esbuild.github.io/api/#charset>
    pub charset: Charset,
    /// Documentation: <https://esbuild.github.io/api/#tree-shaking>
    pub tree_shaking: TreeShaking,
    /// Documentation: <https://esbuild.github.io/api/#ignore-annotations>
    pub ignore_annotations: bool,
    /// Documentation: <https://esbuild.github.io/api/#legal-comments>
    pub legal_comments: LegalComments,

    /// Documentation: <https://esbuild.github.io/api/#jsx>
    pub jsx: JSX,
    /// Documentation: <https://esbuild.github.io/api/#jsx-factory>
    pub jsx_factory: String,
    /// Documentation: <https://esbuild.github.io/api/#jsx-fragment>
    pub jsx_fragment: String,
    /// Documentation: <https://esbuild.github.io/api/#jsx-import-source>
    pub jsx_import_source: String,
    /// Documentation: <https://esbuild.github.io/api/#jsx-dev>
    pub jsx_dev: bool,
    /// Documentation: <https://esbuild.github.io/api/#jsx-side-effects>
    pub jsx_side_effects: bool,

    /// Documentation: <https://esbuild.github.io/api/#tsconfig-raw>
    // Note: Source file contents (matches config::Options::ts_config_raw).
    pub tsconfig_raw: SharedBytes,
    /// Documentation: <https://esbuild.github.io/api/#banner>
    // Note: Raw output bytes (matches config::Options::{js_banner, css_banner}).
    pub banner: SharedBytes,
    /// Documentation: <https://esbuild.github.io/api/#footer>
    // Note: Raw output bytes (matches config::Options::{js_footer, css_footer}).
    pub footer: SharedBytes,

    /// Documentation: <https://esbuild.github.io/api/#define>
    pub define: HashMap<String, String>,
    /// Documentation: <https://esbuild.github.io/api/#pure>
    pub pure: Vec<String>,
    /// Documentation: <https://esbuild.github.io/api/#keep-names>
    pub keep_names: bool,

    /// Documentation: <https://esbuild.github.io/api/#sourcefile>
    pub sourcefile: String,
    /// Documentation: <https://esbuild.github.io/api/#loader>
    pub loader: Loader,
}

#[derive(Clone, Default, Debug)]
pub struct TransformResult {
    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,

    pub code: Vec<u8>,
    pub map: Vec<u8>,
    pub legal_comments: Vec<u8>,

    pub mangle_cache: Option<MangleCache>,
}

/// Documentation: <https://esbuild.github.io/api/#transform>
pub fn transform(code: impl Into<Vec<u8>>, options: TransformOptions) -> TransformResult {
    crate::transform::transform_impl(SharedBytes::from(code.into()), options)
}

////////////////////////////////////////////////////////////////////////////////
// Context API

/// Documentation: <https://esbuild.github.io/api/#serve-arguments>
#[derive(Clone, Default)]
pub struct ServeOptions {
    pub port: isize,
    pub host: String,
    pub servedir: String,
    pub keyfile: String,
    pub certfile: String,
    pub fallback: String,
    pub cors: CORSOptions,
    pub on_request: Option<OnRequestCallback>,
}

impl fmt::Debug for ServeOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServeOptions")
            .field("port", &self.port)
            .field("host", &self.host)
            .field("servedir", &self.servedir)
            .field("keyfile", &self.keyfile)
            .field("certfile", &self.certfile)
            .field("fallback", &self.fallback)
            .field("cors", &self.cors)
            .field("on_request", &self.on_request.as_ref().map(|_| "..."))
            .finish()
    }
}

/// Documentation: <https://esbuild.github.io/api/#cors>
#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct CORSOptions {
    pub origin: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct ServeOnRequestArgs {
    pub remote_address: String,
    pub method: String,
    pub path: String,
    pub status: isize,
    /// The time to generate the response, not to send it
    pub time_in_ms: isize,
}

/// Documentation: <https://esbuild.github.io/api/#serve-return-values>
#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct ServeResult {
    pub port: u16,
    pub hosts: Vec<String>,
}

/// Documentation: <https://esbuild.github.io/api/#watch-arguments>
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct WatchOptions {
    /// In milliseconds
    pub delay: isize,
}

pub trait BuildContext: Send + Sync {
    /// Documentation: <https://esbuild.github.io/api/#rebuild>
    fn rebuild(&self) -> BuildResult;

    /// Documentation: <https://esbuild.github.io/api/#watch>
    fn watch(&self, options: WatchOptions) -> Result<(), Error>;

    /// Documentation: <https://esbuild.github.io/api/#serve>
    fn serve(&self, options: ServeOptions) -> Result<ServeResult, Error>;

    fn cancel(&self);
    fn dispose(&self);
}

#[derive(Clone, Default, Debug)]
pub struct ContextError {
    /// Option validation errors are returned here
    pub errors: Vec<Message>,
}

impl ContextError {
    pub fn error(&self) -> &str {
        if !self.errors.is_empty() {
            return &self.errors[0].text;
        }
        "Context creation failed"
    }
}

impl fmt::Display for ContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.error())
    }
}

impl std::error::Error for ContextError {}

/// Documentation: <https://esbuild.github.io/api/#build>
// Note: BuildContext is a Go interface. Return a shared trait object and
// validation messages so callers can also cancel an in-flight build.
pub fn context(options: BuildOptions) -> (Option<Arc<dyn BuildContext>>, Vec<Message>) {
    let arena = arena::Arena::new();
    match crate::context::context_impl(arena.alloc(), options) {
        Ok((ctx, _)) => (Some(ctx), Vec::new()),
        Err(errors) => (None, errors),
    }
}

////////////////////////////////////////////////////////////////////////////////
// Plugin API

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum SideEffects {
    #[default]
    SideEffectsTrue,
    SideEffectsFalse,
}

#[derive(Clone)]
pub struct Plugin {
    pub name: String,
    pub setup: PluginSetupCallback,
}

impl fmt::Debug for Plugin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plugin").field("name", &self.name).field("setup", &"...").finish()
    }
}

pub struct PluginBuild<'a> {
    /// Documentation: <https://esbuild.github.io/plugins/#build-options>
    pub initial_options: &'a mut BuildOptions,

    /// Documentation: <https://esbuild.github.io/plugins/#resolve>
    pub resolve: ResolveCallback,

    /// Documentation: <https://esbuild.github.io/plugins/#on-start>
    pub on_start: Arc<dyn Fn(OnStartCallback) + Send + Sync + 'a>,

    /// Documentation: <https://esbuild.github.io/plugins/#on-end>
    pub on_end: Arc<dyn Fn(OnEndCallback) + Send + Sync + 'a>,

    /// Documentation: <https://esbuild.github.io/plugins/#on-resolve>
    pub on_resolve: Arc<dyn Fn(OnResolveOptions, OnResolveCallback) + Send + Sync + 'a>,

    /// Documentation: <https://esbuild.github.io/plugins/#on-load>
    pub on_load: Arc<dyn Fn(OnLoadOptions, OnLoadCallback) + Send + Sync + 'a>,

    /// Documentation: <https://esbuild.github.io/plugins/#on-dispose>
    pub on_dispose: Arc<dyn Fn(OnDisposeCallback) + Send + Sync + 'a>,
}

impl PluginBuild<'_> {
    /// The upstream esbuild version implemented by this API.
    // Note: Go exposes the version in cmd/esbuild. A method keeps PluginBuild
    // construction compatible with existing Rust plugins.
    pub fn esbuild_version(&self) -> &'static str {
        "0.28.2"
    }

    #[inline]
    pub fn resolve(&self, path: &str, options: ResolveOptions) -> ResolveResult {
        (self.resolve)(path, options)
    }

    #[inline]
    pub fn on_start(&self, callback: impl Fn() -> (OnStartResult, Option<Error>) + Send + Sync + 'static) {
        (self.on_start)(Arc::new(callback))
    }

    #[inline]
    pub fn on_end(&self, callback: impl Fn(&mut BuildResult) -> (OnEndResult, Option<Error>) + Send + Sync + 'static) {
        (self.on_end)(Arc::new(callback))
    }

    #[inline]
    pub fn on_resolve(
        &self,
        options: OnResolveOptions,
        callback: impl Fn(OnResolveArgs) -> (OnResolveResult, Option<Error>) + Send + Sync + 'static,
    ) {
        (self.on_resolve)(options, Arc::new(callback))
    }

    #[inline]
    pub fn on_load(
        &self,
        options: OnLoadOptions,
        callback: impl Fn(OnLoadArgs) -> (OnLoadResult, Option<Error>) + Send + Sync + 'static,
    ) {
        (self.on_load)(options, Arc::new(callback))
    }

    #[inline]
    pub fn on_dispose(&self, callback: impl Fn() + Send + Sync + 'static) {
        (self.on_dispose)(Arc::new(callback))
    }
}

impl fmt::Debug for PluginBuild<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PluginBuild")
            .field("initial_options", &self.initial_options)
            .field("resolve", &"...")
            .field("on_start", &"...")
            .field("on_end", &"...")
            .field("on_resolve", &"...")
            .field("on_load", &"...")
            .field("on_dispose", &"...")
            .finish()
    }
}

/// Documentation: <https://esbuild.github.io/plugins/#resolve-options>
#[derive(Clone, Default)]
pub struct ResolveOptions {
    pub plugin_name: String,
    pub importer: String,
    pub namespace: String,
    pub resolve_dir: String,
    pub kind: ResolveKind,
    pub plugin_data: Option<PluginData>,
    pub with: HashMap<String, String>,
}

impl fmt::Debug for ResolveOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolveOptions")
            .field("plugin_name", &self.plugin_name)
            .field("importer", &self.importer)
            .field("namespace", &self.namespace)
            .field("resolve_dir", &self.resolve_dir)
            .field("kind", &self.kind)
            .field("plugin_data", &self.plugin_data.as_ref().map(|_| "..."))
            .field("with", &self.with)
            .finish()
    }
}

/// Documentation: <https://esbuild.github.io/plugins/#resolve-results>
#[derive(Clone, Default)]
pub struct ResolveResult {
    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,

    pub path: String,
    pub external: bool,
    pub side_effects: bool,
    pub namespace: String,
    pub suffix: String,
    pub plugin_data: Option<PluginData>,
}

impl fmt::Debug for ResolveResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolveResult")
            .field("errors", &self.errors)
            .field("warnings", &self.warnings)
            .field("path", &self.path)
            .field("external", &self.external)
            .field("side_effects", &self.side_effects)
            .field("namespace", &self.namespace)
            .field("suffix", &self.suffix)
            .field("plugin_data", &self.plugin_data.as_ref().map(|_| "..."))
            .finish()
    }
}

#[derive(Clone, Default, Debug)]
pub struct OnStartResult {
    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,
}

#[derive(Clone, Default, Debug)]
pub struct OnEndResult {
    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,
}

/// Documentation: <https://esbuild.github.io/plugins/#on-resolve-options>
#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct OnResolveOptions {
    pub filter: String,
    pub namespace: String,
}

/// Documentation: <https://esbuild.github.io/plugins/#on-resolve-arguments>
#[derive(Clone, Default)]
pub struct OnResolveArgs {
    pub path: String,
    pub importer: String,
    pub namespace: String,
    pub resolve_dir: String,
    pub kind: ResolveKind,
    pub plugin_data: Option<PluginData>,
    pub with: HashMap<String, String>,
}

impl fmt::Debug for OnResolveArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OnResolveArgs")
            .field("path", &self.path)
            .field("importer", &self.importer)
            .field("namespace", &self.namespace)
            .field("resolve_dir", &self.resolve_dir)
            .field("kind", &self.kind)
            .field("plugin_data", &self.plugin_data.as_ref().map(|_| "..."))
            .field("with", &self.with)
            .finish()
    }
}

/// Documentation: <https://esbuild.github.io/plugins/#on-resolve-results>
#[derive(Clone, Default)]
pub struct OnResolveResult {
    pub plugin_name: String,

    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,

    pub path: String,
    pub external: bool,
    pub side_effects: SideEffects,
    pub namespace: String,
    pub suffix: String,
    pub plugin_data: Option<PluginData>,

    // Note: Option distinguishes nil from an explicitly returned empty slice,
    // which Go's api_impl.go warns about when Path is empty and !External.
    pub watch_files: Option<Vec<String>>,
    pub watch_dirs: Option<Vec<String>>,
}

impl fmt::Debug for OnResolveResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OnResolveResult")
            .field("plugin_name", &self.plugin_name)
            .field("errors", &self.errors)
            .field("warnings", &self.warnings)
            .field("path", &self.path)
            .field("external", &self.external)
            .field("side_effects", &self.side_effects)
            .field("namespace", &self.namespace)
            .field("suffix", &self.suffix)
            .field("plugin_data", &self.plugin_data.as_ref().map(|_| "..."))
            .field("watch_files", &self.watch_files)
            .field("watch_dirs", &self.watch_dirs)
            .finish()
    }
}

/// Documentation: <https://esbuild.github.io/plugins/#on-load-options>
#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct OnLoadOptions {
    pub filter: String,
    pub namespace: String,
}

/// Documentation: <https://esbuild.github.io/plugins/#on-load-arguments>
#[derive(Clone, Default)]
pub struct OnLoadArgs {
    pub path: String,
    pub namespace: String,
    pub suffix: String,
    pub plugin_data: Option<PluginData>,
    pub with: HashMap<String, String>,
}

impl fmt::Debug for OnLoadArgs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OnLoadArgs")
            .field("path", &self.path)
            .field("namespace", &self.namespace)
            .field("suffix", &self.suffix)
            .field("plugin_data", &self.plugin_data.as_ref().map(|_| "..."))
            .field("with", &self.with)
            .finish()
    }
}

/// Documentation: <https://esbuild.github.io/plugins/#on-load-results>
#[derive(Clone, Default)]
pub struct OnLoadResult {
    pub plugin_name: String,

    pub errors: Vec<Message>,
    pub warnings: Vec<Message>,

    // Note: Option distinguishes nil (not handled by this plugin) from
    // Some(empty) (empty file); SharedBytes holds arbitrary binary or
    // non-UTF-8 file contents (matches config::OnLoadResult::contents).
    pub contents: Option<SharedBytes>,
    pub resolve_dir: String,
    pub loader: Loader,
    pub plugin_data: Option<PluginData>,

    pub watch_files: Vec<String>,
    pub watch_dirs: Vec<String>,
}

impl fmt::Debug for OnLoadResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OnLoadResult")
            .field("plugin_name", &self.plugin_name)
            .field("errors", &self.errors)
            .field("warnings", &self.warnings)
            .field("contents", &self.contents)
            .field("resolve_dir", &self.resolve_dir)
            .field("loader", &self.loader)
            .field("plugin_data", &self.plugin_data.as_ref().map(|_| "..."))
            .field("watch_files", &self.watch_files)
            .field("watch_dirs", &self.watch_dirs)
            .finish()
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum ResolveKind {
    #[default]
    ResolveNone,
    ResolveEntryPoint,
    ResolveJSImportStatement,
    ResolveJSRequireCall,
    ResolveJSDynamicImport,
    ResolveJSRequireResolve,
    ResolveCSSImportRule,
    ResolveCSSComposesFrom,
    ResolveCSSURLToken,
}

////////////////////////////////////////////////////////////////////////////////
// FormatMessages API

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum MessageKind {
    #[default]
    ErrorMessage,
    WarningMessage,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct FormatMessagesOptions {
    pub terminal_width: isize,
    pub kind: MessageKind,
    pub color: bool,
    pub log_style: LogStyle,
}

pub fn format_messages(messages: &[Message], options: FormatMessagesOptions) -> Vec<String> {
    crate::api_impl::format_msgs_impl(messages, options)
}

////////////////////////////////////////////////////////////////////////////////
// AnalyzeMetafile API

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct AnalyzeMetafileOptions {
    pub color: bool,
    pub verbose: bool,
}

/// Documentation: <https://esbuild.github.io/api/#analyze>
pub fn analyze_metafile(metafile: &str, options: AnalyzeMetafileOptions) -> String {
    crate::api_impl::analyze_metafile_impl(metafile, options)
}
