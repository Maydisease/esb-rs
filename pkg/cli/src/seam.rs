// Seam for functions in other crates or later parts of pkg/cli that are not
// ported yet. Each item has the signature needed by the ported code and a TODO
// naming the Go function and file.

/// TODO: Replace with `resolver::make_pretty_paths` once
/// `internal/resolver/resolver.go` (`MakePrettyPaths`, lines 1093–1122) is ported.
pub(crate) fn resolver_make_pretty_paths(fs: &dyn fs::FS, path: &logger::Path) -> logger::PrettyPaths {
    // Note: PrettyPaths is display text. Resolve the original bytes before conversion.
    let mut abs_path = go_std::utf8::to_string_like_go(&path.text).into_owned();
    let mut rel_path;

    if path.namespace == "file" {
        let rel = fs.rel(fs.cwd(), &path.text);
        rel_path = go_std::utf8::to_string_like_go(rel.as_deref().unwrap_or(&path.text)).into_owned();

        // These human-readable paths are used in error messages, comments in output
        // files, source names in source maps, and paths in the metadata JSON file.
        // These should be platform-independent so our output doesn't depend on which
        // operating system it was run. Replace Windows backward slashes with standard
        // forward slashes.
        rel_path = rel_path.replace('\\', "/");
    } else {
        if !path.namespace.is_empty() {
            abs_path = format!("{}:{}", path.namespace, abs_path);
        }
        rel_path = abs_path.clone();
    }

    if path.is_disabled() {
        abs_path = format!("(disabled):{abs_path}");
        rel_path = format!("(disabled):{rel_path}");
    }

    logger::PrettyPaths {
        abs: format!("{abs_path}{}", path.ignored_suffix),
        rel: format!("{rel_path}{}", path.ignored_suffix),
    }
}

/// TODO: Replace with `api::analyze_metafile` once `pkg/api/api.go` and
/// `pkg/api/api_impl.go` (`AnalyzeMetafile`) are ported.
#[allow(dead_code)] // Called by add_analyze_plugin, which is called by runImpl/serveImpl
pub(crate) fn api_analyze_metafile(_metafile: &str, _options: api::AnalyzeMetafileOptions) -> String {
    String::new()
}
