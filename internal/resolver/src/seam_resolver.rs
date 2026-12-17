//! Interfaces used by the manifest readers until the rest of resolver.go lands.

use js_ast::{Expr, E};
use logger::{Loc, MsgData, Path, PrettyPaths, Source};
use std::cell::{Cell, RefCell};
use std::sync::Arc;

// TODO: resolverQuery and the fields promoted from *Resolver in resolver.go.
// Note: these borrow the resolver's shared services for the duration of a query.
pub struct ResolverQuery<'a, 'ast> {
    pub fs: &'a dyn fs::FS,
    pub log: &'a logger::Log,
    pub caches: &'a cache::CacheSet,
    pub options: &'a config::Options<'ast>,
    pub debug_logs: Option<&'a DebugLogs>,
}

// TODO: debugLogs, addNote, increaseIndent and decreaseIndent in resolver.go.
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

// TODO: MakePrettyPaths in resolver.go.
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

// TODO: getProperty, getString, and getBool in resolver.go.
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

// TODO: IsPackagePath in resolver.go.
pub fn is_package_path(path: &[u8]) -> bool {
    !path.starts_with(b"/") && !path.starts_with(b"./") && !path.starts_with(b"../") && path != b"." && path != b".."
}

// TODO: SideEffectsData in resolver.go.
#[derive(Default, Debug)]
pub struct SideEffectsData {
    pub source: Option<Arc<Source>>,
    // If non-empty, this false value came from a plugin
    pub plugin_name: String,
    pub range: logger::Range,
    // If true, "sideEffects" was an array. If false, "sideEffects" was false.
    pub is_side_effects_array_in_json: bool,
}

// TODO: defaultMainFields and mainFieldsForFailure in resolver.go.
pub fn default_main_fields(platform: config::Platform) -> &'static [&'static str] {
    match platform {
        config::PlatformBrowser => &["browser", "module", "main"],
        config::PlatformNode => &["main", "module"],
        config::PlatformNeutral => &[],
    }
}

pub const MAIN_FIELDS_FOR_FAILURE: &[&str] = &["main", "module"];

// TODO: dirInfo in resolver.go. These objects are immutable, so we can just
// point to the parent directory and avoid having to lock the cache again.
#[derive(Default)]
pub struct DirInfo {
    pub parent: Option<Arc<DirInfo>>,
    pub enclosing_browser_scope: Option<Arc<DirInfo>>,
    pub abs_path: Vec<u8>,
    pub package_json: Option<Arc<crate::PackageJSON>>,
    pub is_node_modules: bool,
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

impl ResolverQuery<'_, '_> {
    // TODO: tryToExtractYarnPnPDataFromJS in yarnpnp.go:655-684. After the
    // js_parser visit pass, call JSCache.Parse with OptionsForYarnPnP and
    // return ManifestForYarnPnP, logging a successful extraction. Until then,
    // preserve the real read errors and source, with no extracted expression.
    pub fn try_to_extract_yarn_pnp_data_from_js(
        &self,
        pnp_data_path: &[u8],
        mode: crate::PnpDataMode,
    ) -> Option<(Arc<arena::Frozen<cache::CachedJSON>>, Source)> {
        let source = self.read_yarn_pnp_source(pnp_data_path, mode)?;
        Some((Arc::new(arena::Frozen::new(|_| Expr::default())), source))
    }
}
