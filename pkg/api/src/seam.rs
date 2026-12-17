//! Seam for items called by `api_impl.rs` from packages that are not yet
//! ported (or private helpers in already-ported packages).
//!
//! Each item here has the exact signature and behavior of its Go counterpart
//! and a `TODO:` naming the Go function and file so it can be replaced with a
//! direct call once that crate exports it.

use std::collections::HashMap;

use arena::Alloc;
use config::{DefineConstant, DefineExpr};
use go_std::SharedBytes;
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

/// TODO: Port `js_parser.ParseDefineExpr` in `reference/esbuild/internal/js_parser/js_parser.go`
/// (line 18224) into `internal/js_parser` (being ported by another agent) and call
/// `js_parser::parse_define_expr`.
pub(crate) fn js_parser_parse_define_expr<'a>(alloc: Alloc<'a>, text: &str) -> (DefineExpr<'a>, Option<E<'a>>) {
    if text.is_empty() {
        return (DefineExpr::default(), None);
    }

    // Try a property chain
    let mut parts: Option<Vec<String>> = Some(text.split('.').map(str::to_owned).collect());
    if let Some(ref p) = parts {
        for (i, part) in p.iter().enumerate() {
            if !js_ast::is_identifier(part) {
                parts = None;
                break;
            }

            // Don't allow most keywords as the identifier
            if i == 0 {
                if let Some(token) = js_lexer::keywords(part.as_bytes()) {
                    if token != js_lexer::TNull
                        && token != js_lexer::TThis
                        && (token != js_lexer::TImport || p.len() < 2 || p[1] != "meta")
                    {
                        parts = None;
                        break;
                    }
                }
            }
        }
    }
    if let Some(parts) = parts {
        return (DefineExpr { parts, ..Default::default() }, None);
    }

    // Try parsing a value
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let source = logger::Source { contents: SharedBytes::from(text), ..Default::default() };
    let (expr, ok) = js_parser::parse_json(
        alloc,
        log,
        &source,
        js_parser::JSONOptions { is_for_define: true, ..Default::default() },
    );
    if !ok {
        return (DefineExpr::default(), None);
    }

    // Only primitive literals are inlined directly
    match expr.data {
        E::ENull(e) => (DefineExpr { constant: Some(DefineConstant::ENull(e)), ..Default::default() }, None),
        E::EBoolean(e) => (DefineExpr { constant: Some(DefineConstant::EBoolean(e)), ..Default::default() }, None),
        E::EString(e) => {
            (DefineExpr { constant: Some(DefineConstant::EString(e.into_inner())), ..Default::default() }, None)
        }
        E::ENumber(e) => (DefineExpr { constant: Some(DefineConstant::ENumber(e)), ..Default::default() }, None),
        E::EBigInt(e) => {
            (DefineExpr { constant: Some(DefineConstant::EBigInt(e.into_inner())), ..Default::default() }, None)
        }
        // If it's not a primitive, return the whole compound JSON value to be injected out-of-line
        other => (DefineExpr::default(), Some(other)),
    }
}

/// TODO: Export `logger::sort_msgs_stable` (Go: `sort.Stable(logger.SortableMsgs(msgs))`)
/// from `internal/logger/src/lib.rs` (currently private at line 261) and call it directly.
pub(crate) fn logger_sort_msgs_stable(msgs: &mut [logger::Msg]) {
    fn msg_less(ai: &logger::Msg, aj: &logger::Msg) -> bool {
        let (ai_loc, aj_loc) = match (&ai.data.location, &aj.data.location) {
            (Some(ai_loc), Some(aj_loc)) => (ai_loc, aj_loc),
            (ai_loc, aj_loc) => return ai_loc.is_none() && aj_loc.is_some(),
        };
        if ai_loc.file != aj_loc.file {
            return ai_loc.file.abs < aj_loc.file.abs
                || (ai_loc.file.abs == aj_loc.file.abs && ai_loc.file.rel < aj_loc.file.rel);
        }
        if ai_loc.line != aj_loc.line {
            return ai_loc.line < aj_loc.line;
        }
        if ai_loc.column != aj_loc.column {
            return ai_loc.column < aj_loc.column;
        }
        if ai.kind != aj.kind {
            return ai.kind < aj.kind;
        }
        ai.data.text < aj.data.text
    }

    msgs.sort_by(|a, b| {
        if msg_less(a, b) {
            std::cmp::Ordering::Less
        } else if msg_less(b, a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
}
