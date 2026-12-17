//! Seam for items called by `api_impl.rs` from packages that are not yet
//! ported (or private helpers in already-ported packages).
//!
//! Each item here has the exact signature and behavior of its Go counterpart
//! and a `TODO:` naming the Go function and file so it can be replaced with a
//! direct call once that crate exports it.

use std::collections::HashMap;

use arena::Alloc;
use config::DefineExpr;
use js_ast::E;

/// TODO: Port `resolver.IsPackagePath` in `reference/esbuild/internal/resolver/resolver.go`
/// (line 2895) into `internal/resolver` and call `resolver::is_package_path`.
///
/// Package paths are loaded from a "node_modules" directory. Non-package paths
/// are relative or absolute paths.
pub(crate) fn resolver_is_package_path(path: &str) -> bool {
    !path.starts_with('/') && !path.starts_with("./") && !path.starts_with("../") && path != "." && path != ".."
}

/// TODO: Port `bundler.DefaultExtensionToLoaderMap` in `reference/esbuild/internal/bundler/bundler.go`
/// (line 2954) into `internal/bundler` and call `bundler::default_extension_to_loader_map`.
pub(crate) fn bundler_default_extension_to_loader_map() -> HashMap<String, config::Loader> {
    HashMap::from([
        (String::new(), config::LoaderJS), // This represents files without an extension
        (".js".into(), config::LoaderJS),
        (".mjs".into(), config::LoaderJS),
        (".cjs".into(), config::LoaderJS),
        (".jsx".into(), config::LoaderJSX),
        (".ts".into(), config::LoaderTS),
        (".cts".into(), config::LoaderTSNoAmbiguousLessThan),
        (".mts".into(), config::LoaderTSNoAmbiguousLessThan),
        (".tsx".into(), config::LoaderTSX),
        (".css".into(), config::LoaderCSS),
        (".module.css".into(), config::LoaderLocalCSS),
        (".json".into(), config::LoaderJSON),
        (".txt".into(), config::LoaderText),
    ])
}

pub(crate) fn js_parser_parse_define_expr<'a>(alloc: Alloc<'a>, text: &str) -> (DefineExpr<'a>, Option<E<'a>>) {
    js_parser::parse_define_expr(alloc, text.as_bytes())
}

pub(crate) fn logger_sort_msgs_stable(msgs: &mut [logger::Msg]) {
    logger::sort_msgs_stable(msgs);
}
