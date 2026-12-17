// Port of "pkg/api/api_impl.go"
//
// This file implements most of the API. This includes the "Build", "Transform",
// "FormatMessages", and "AnalyzeMetafile" functions.

#![allow(dead_code)] // TODO: Remove once build/transform/context/format_messages/analyze_metafile are ported

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use arena::Alloc;
use go_std::{strconv, utf8, SharedBytes};
use logger::Log;

use crate::api_js_table::convert_engine_name;
use crate::seam;
use crate::*;

pub(crate) fn validate_path_template(template: &str) -> Vec<config::PathTemplate> {
    if template.is_empty() {
        return Vec::new();
    }
    let template_owned = format!("./{}", template.replace('\\', "/"));
    let mut template = template_owned.as_str();

    let mut parts = Vec::with_capacity(4);
    let mut search = 0;

    // Split by placeholders
    while search < template.len() {
        // Jump to the next "["
        let Some(found) = template[search..].find('[') else {
            break;
        };
        search += found;
        let (head, tail) = template.split_at(search);
        let placeholder;

        // Check for a placeholder
        if tail.starts_with("[dir]") {
            placeholder = config::DirPlaceholder;
            search += "[dir]".len();
        } else if tail.starts_with("[name]") {
            placeholder = config::NamePlaceholder;
            search += "[name]".len();
        } else if tail.starts_with("[hash]") {
            placeholder = config::HashPlaceholder;
            search += "[hash]".len();
        } else if tail.starts_with("[ext]") {
            placeholder = config::ExtPlaceholder;
            search += "[ext]".len();
        } else {
            // Skip past the "[" so we don't find it again
            search += 1;
            continue;
        }

        // Add a part for everything up to and including this placeholder
        parts.push(config::PathTemplate { data: head.to_owned(), placeholder });

        // Reset the search after this placeholder
        template = &template[search..];
        search = 0;
    }

    // Append any remaining data as a part without a placeholder
    if search < template.len() {
        parts.push(config::PathTemplate { data: template.to_owned(), placeholder: config::NoPlaceholder });
    }

    parts
}

// Note: Go's default arm panics on invalid enum values because Go enums are
// integer types. Rust's exhaustive enums make invalid values unrepresentable.
pub(crate) fn validate_platform(value: Platform) -> config::Platform {
    match value {
        PlatformDefault | PlatformBrowser => config::PlatformBrowser,
        PlatformNode => config::PlatformNode,
        PlatformNeutral => config::PlatformNeutral,
    }
}

pub(crate) fn validate_format(value: Format) -> config::Format {
    match value {
        FormatDefault => config::FormatPreserve,
        FormatIIFE => config::FormatIIFE,
        FormatCommonJS => config::FormatCommonJS,
        FormatESModule => config::FormatESModule,
    }
}

pub(crate) fn validate_source_map(value: SourceMap) -> config::SourceMap {
    match value {
        SourceMapNone => config::SourceMapNone,
        SourceMapLinked => config::SourceMapLinkedWithComment,
        SourceMapInline => config::SourceMapInline,
        SourceMapExternal => config::SourceMapExternalWithoutComment,
        SourceMapInlineAndExternal => config::SourceMapInlineAndExternal,
    }
}

pub(crate) fn validate_legal_comments(value: LegalComments, bundle: bool) -> config::LegalComments {
    match value {
        LegalCommentsDefault => {
            if bundle {
                config::LegalCommentsEndOfFile
            } else {
                config::LegalCommentsInline
            }
        }
        LegalCommentsNone => config::LegalCommentsNone,
        LegalCommentsInline => config::LegalCommentsInline,
        LegalCommentsEndOfFile => config::LegalCommentsEndOfFile,
        LegalCommentsLinked => config::LegalCommentsLinkedWithComment,
        LegalCommentsExternal => config::LegalCommentsExternalWithoutComment,
    }
}

pub(crate) fn validate_color(value: StderrColor) -> logger::UseColor {
    match value {
        ColorIfTerminal => logger::ColorIfTerminal,
        ColorNever => logger::ColorNever,
        ColorAlways => logger::ColorAlways,
    }
}

pub(crate) fn validate_log_level(value: LogLevel) -> logger::LogLevel {
    match value {
        LogLevelVerbose => logger::LevelVerbose,
        LogLevelDebug => logger::LevelDebug,
        LogLevelInfo => logger::LevelInfo,
        LogLevelWarning => logger::LevelWarning,
        LogLevelError => logger::LevelError,
        LogLevelSilent => logger::LevelSilent,
    }
}

pub(crate) fn validate_log_style(value: LogStyle) -> logger::LogStyle {
    match value {
        LogStyleDefault => logger::StyleDefault,
        LogStyleClang => logger::StyleClang,
        LogStyleVisualStudio => logger::StyleVisualStudio,
    }
}

pub(crate) fn validate_ascii_only(value: Charset) -> bool {
    match value {
        CharsetDefault | CharsetASCII => true,
        CharsetUTF8 => false,
    }
}

pub(crate) fn validate_external_packages(value: Packages) -> bool {
    match value {
        PackagesDefault | PackagesBundle => false,
        PackagesExternal => true,
    }
}

pub(crate) fn validate_tree_shaking(value: TreeShaking, bundle: bool, format: Format) -> bool {
    match value {
        TreeShakingDefault => {
            // If we're in an IIFE then there's no way to concatenate additional code
            // to the end of our output so we assume tree shaking is safe. And when
            // bundling we assume that tree shaking is safe because if you want to add
            // code to the bundle, you should be doing that by including it in the
            // bundle instead of concatenating it afterward, so we also assume tree
            // shaking is safe then. Otherwise we assume tree shaking is not safe.
            bundle || format == FormatIIFE
        }
        TreeShakingFalse => false,
        TreeShakingTrue => true,
    }
}

pub(crate) fn validate_loader(value: Loader) -> config::Loader {
    match value {
        LoaderBase64 => config::LoaderBase64,
        LoaderBinary => config::LoaderBinary,
        LoaderCopy => config::LoaderCopy,
        LoaderCSS => config::LoaderCSS,
        LoaderDataURL => config::LoaderDataURL,
        LoaderDefault => config::LoaderDefault,
        LoaderEmpty => config::LoaderEmpty,
        LoaderFile => config::LoaderFile,
        LoaderGlobalCSS => config::LoaderGlobalCSS,
        LoaderJS => config::LoaderJS,
        LoaderJSON => config::LoaderJSON,
        LoaderJSX => config::LoaderJSX,
        LoaderLocalCSS => config::LoaderLocalCSS,
        LoaderNone => config::LoaderNone,
        LoaderText => config::LoaderText,
        LoaderTS => config::LoaderTS,
        LoaderTSX => config::LoaderTSX,
    }
}

pub(crate) fn extract_path_style(abs_paths: AbsPaths, flag: AbsPaths) -> logger::PathStyle {
    if (abs_paths & flag).0 != 0 {
        logger::AbsPath
    } else {
        logger::RelPath
    }
}

// Note: Go uses:
//   regexp.MustCompile(`^([0-9]+)(?:\.([0-9]+))?(?:\.([0-9]+))?(-[A-Za-z0-9]+(?:\.[A-Za-z0-9]+)*)?$`)
// Matching it by hand avoids a regex engine dependency while keeping the exact
// same grammar and capture groups.
fn match_version_regex(version: &str) -> Option<(&str, &str, &str, &str)> {
    let bytes = version.as_bytes();
    let n = bytes.len();
    let mut i = 0;

    let start = i;
    while i < n && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start {
        return None;
    }
    let major = &version[start..i];

    let mut minor = "";
    if i < n && bytes[i] == b'.' {
        i += 1;
        let start = i;
        while i < n && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        minor = &version[start..i];
    }

    let mut patch = "";
    if i < n && bytes[i] == b'.' {
        i += 1;
        let start = i;
        while i < n && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
        patch = &version[start..i];
    }

    let mut pre_release = "";
    if i < n && bytes[i] == b'-' {
        let pre_start = i;
        i += 1;
        let seg_start = i;
        while i < n && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        if i == seg_start {
            return None;
        }
        while i < n && bytes[i] == b'.' {
            i += 1;
            let seg_start = i;
            while i < n && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            if i == seg_start {
                return None;
            }
        }
        pre_release = &version[pre_start..i];
    }

    if i != n {
        return None;
    }
    Some((major, minor, patch, pre_release))
}

pub(crate) fn validate_features(
    log: &Log,
    target: Target,
    engines: &[Engine],
) -> (compat::JSFeature, compat::CSSFeature, HashMap<css_ast::D, compat::CSSPrefix>, String) {
    if target == DefaultTarget && engines.is_empty() {
        return (compat::JSFeature(0), compat::CSSFeature(0), HashMap::new(), String::new());
    }

    let mut constraints: HashMap<compat::Engine, compat::Semver> = HashMap::new();
    let mut targets: Vec<String> = Vec::with_capacity(1 + engines.len());

    match target {
        ES5 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![5], ..Default::default() });
        }
        ES2015 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2015], ..Default::default() });
        }
        ES2016 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2016], ..Default::default() });
        }
        ES2017 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2017], ..Default::default() });
        }
        ES2018 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2018], ..Default::default() });
        }
        ES2019 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2019], ..Default::default() });
        }
        ES2020 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2020], ..Default::default() });
        }
        ES2021 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2021], ..Default::default() });
        }
        ES2022 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2022], ..Default::default() });
        }
        ES2023 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2023], ..Default::default() });
        }
        ES2024 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2024], ..Default::default() });
        }
        ES2025 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2025], ..Default::default() });
        }
        ES2026 => {
            constraints.insert(compat::ES, compat::Semver { parts: vec![2026], ..Default::default() });
        }
        ESNext | DefaultTarget => {}
    }

    for engine in engines {
        if let Some((major_str, minor_str, patch_str, pre_release)) = match_version_regex(&engine.version) {
            if let Ok(major) = major_str.parse::<isize>() {
                let mut parts = vec![major];
                if let Ok(minor) = minor_str.parse::<isize>() {
                    parts.push(minor);
                    if let Ok(patch) = patch_str.parse::<isize>() {
                        parts.push(patch);
                    }
                }
                let name = convert_engine_name(engine.name);
                let new = compat::Semver { parts, pre_release: pre_release.to_owned() };
                if let Some(old) = constraints.get(&name) {
                    if compat::compare_semver(old, &new) < 0 {
                        continue;
                    }
                }
                constraints.insert(name, new);
                continue;
            }
        }

        let text = "All version numbers passed to esbuild must be in the format \"X\", \"X.Y\", or \"X.Y.Z\" where X, Y, and Z are non-negative integers.";

        log.add_error_with_notes(
            None,
            logger::Range::default(),
            format!("Invalid version: {}", strconv::quote_str(&engine.version)),
            vec![logger::MsgData { text: text.to_owned(), ..Default::default() }],
        );
    }

    for (&engine, version) in &constraints {
        targets.push(format!("{}{}", engine.string(), version.string()));
    }
    if target == ESNext {
        targets.push("esnext".to_owned());
    }

    targets.sort();
    let target_env = helpers::string_array_to_quoted_comma_separated_string(&targets);

    (
        compat::unsupported_js_features(&constraints),
        compat::unsupported_css_features(&constraints),
        compat::css_prefix_data(&constraints),
        target_env,
    )
}

pub(crate) fn validate_supported(
    log: &Log,
    supported: &HashMap<String, bool>,
) -> (compat::JSFeature, compat::JSFeature, compat::CSSFeature, compat::CSSFeature) {
    let mut js_feature = compat::JSFeature(0);
    let mut js_mask = compat::JSFeature(0);
    let mut css_feature = compat::CSSFeature(0);
    let mut css_mask = compat::CSSFeature(0);
    for (k, &v) in supported {
        if let Some(js) = compat::string_to_js_feature(k) {
            js_mask |= js;
            if !v {
                js_feature |= js;
            }
        } else if let Some(css) = compat::string_to_css_feature(k) {
            css_mask |= css;
            if !v {
                css_feature |= css;
            }
        } else {
            log.add_error(
                None,
                logger::Range::default(),
                format!("{} is not a valid feature name for the \"supported\" setting", strconv::quote_str(k)),
            );
        }
    }
    (js_feature, js_mask, css_feature, css_mask)
}

pub(crate) fn validate_global_name(log: &Log, text: impl AsRef<[u8]>, path: &str) -> Option<Vec<String>> {
    let text = text.as_ref();
    if !text.is_empty() {
        let source = logger::Source {
            key_path: logger::Path { text: path.to_owned(), ..Default::default() },
            pretty_paths: logger::PrettyPaths { abs: path.to_owned(), rel: path.to_owned() },
            contents: SharedBytes::from(text),
            ..Default::default()
        };

        let (result, ok) = js_parser::parse_global_name(log.clone(), &source);
        if ok {
            // Note: config::Options::global_name and config::DefineData::key_parts are Vec<String>,
            // while parse_global_name preserves WTF-8 bytes for lone surrogates in quoted indices.
            return Some(
                result
                    .into_iter()
                    .map(|part| {
                        String::from_utf8(part)
                            .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
                    })
                    .collect(),
            );
        }
    }

    None
}

// Note: Go compiles the regular expression with regexp.Compile. Because
// config::Regexp wraps a caller-supplied matcher instead of depending on a
// regex crate, this takes the compiler as a parameter.
pub(crate) fn validate_regex(
    log: &Log,
    what: &str,
    value: &str,
    compile: impl FnOnce(&str) -> Option<config::Regexp>,
) -> Option<config::Regexp> {
    if value.is_empty() {
        return None;
    }
    let Some(regex) = compile(value) else {
        log.add_error(
            None,
            logger::Range::default(),
            format!("The {} setting is not a valid Go regular expression: {value}", strconv::quote_str(what)),
        );
        return None;
    };
    Some(regex)
}

pub(crate) fn validate_externals(log: &Log, fs: &dyn fs::FS, paths: &[String]) -> config::ExternalSettings {
    let mut result = config::ExternalSettings {
        pre_resolve: config::ExternalMatchers { exact: HashMap::new(), patterns: Vec::new() },
        post_resolve: config::ExternalMatchers { exact: HashMap::new(), patterns: Vec::new() },
    };

    for path in paths {
        if let Some(index) = path.find('*') {
            // Wildcard behavior
            if path[index + 1..].contains('*') {
                log.add_error(
                    None,
                    logger::Range::default(),
                    format!("External path {} cannot have more than one \"*\" wildcard", strconv::quote_str(path)),
                );
            } else {
                result.pre_resolve.patterns.push(config::WildcardPattern {
                    prefix: path[..index].to_owned(),
                    suffix: path[index + 1..].to_owned(),
                });
                if !seam::resolver_is_package_path(path) {
                    let abs_path = validate_path(log, fs, path, "external path");
                    if !abs_path.is_empty() {
                        if let Some(abs_index) = abs_path.find('*') {
                            if !abs_path[abs_index + 1..].contains('*') {
                                result.post_resolve.patterns.push(config::WildcardPattern {
                                    prefix: abs_path[..abs_index].to_owned(),
                                    suffix: abs_path[abs_index + 1..].to_owned(),
                                });
                            }
                        }
                    }
                }
            }
        } else {
            // Non-wildcard behavior
            result.pre_resolve.exact.insert(path.clone(), true);
            if seam::resolver_is_package_path(path) {
                result
                    .pre_resolve
                    .patterns
                    .push(config::WildcardPattern { prefix: format!("{path}/"), suffix: String::new() });
            } else {
                let abs_path = validate_path(log, fs, path, "external path");
                if !abs_path.is_empty() {
                    result.post_resolve.exact.insert(abs_path, true);
                }
            }
        }
    }

    result
}

// Port of Go's standard library "path.Clean" (slash-separated lexical path cleaning).
fn go_path_clean(path: &str) -> String {
    if path.is_empty() {
        return ".".to_owned();
    }
    let bytes = path.as_bytes();
    let rooted = bytes[0] == b'/';
    let n = bytes.len();

    let mut out: Vec<u8> = Vec::with_capacity(n);
    let (mut r, mut dotdot) = (0usize, 0usize);
    if rooted {
        out.push(b'/');
        r = 1;
        dotdot = 1;
    }

    while r < n {
        if bytes[r] == b'/' {
            // empty path element
            r += 1;
        } else if bytes[r] == b'.' && (r + 1 == n || bytes[r + 1] == b'/') {
            // . element
            r += 1;
        } else if bytes[r] == b'.' && bytes[r + 1] == b'.' && (r + 2 == n || bytes[r + 2] == b'/') {
            // .. element: remove to last /
            r += 2;
            if out.len() > dotdot {
                // can backtrack
                out.pop();
                while out.len() > dotdot && out[out.len() - 1] != b'/' {
                    out.pop();
                }
                if out.len() > dotdot {
                    // Wait: remove the '/' separator too (matching Go's lazybuf backtracking)
                    out.pop();
                }
            } else if !rooted {
                // cannot backtrack, but not rooted, so append .. element.
                if !out.is_empty() {
                    out.push(b'/');
                }
                out.push(b'.');
                out.push(b'.');
                dotdot = out.len();
            }
        } else {
            // real path element.
            // add slash if needed
            if rooted && out.len() != 1 || !rooted && !out.is_empty() {
                out.push(b'/');
            }
            // copy element
            while r < n && bytes[r] != b'/' {
                out.push(bytes[r]);
                r += 1;
            }
        }
    }

    // Turn empty string into "."
    if out.is_empty() {
        return ".".to_owned();
    }

    String::from_utf8(out).expect("cleaned UTF-8 path is valid UTF-8")
}

pub(crate) fn validate_alias(log: &Log, fs: &dyn fs::FS, alias: &HashMap<String, String>) -> HashMap<String, String> {
    let mut valid = HashMap::with_capacity(alias.len());

    for (old, new) in alias {
        if new.is_empty() {
            log.add_error(
                None,
                logger::Range::default(),
                format!("Invalid alias substitution: {}", strconv::quote_str(new)),
            );
            continue;
        }

        // Valid alias names:
        //   "foo"
        //   "foo/bar"
        //   "@foo"
        //   "@foo/bar"
        //   "@foo/bar/baz"
        //
        // Invalid alias names:
        //   "./foo"
        //   "../foo"
        //   "/foo"
        //   "C:\\foo"
        //   ".foo"
        //   "foo/"
        //   "@foo/"
        //   "foo/../bar"
        //
        if !old.starts_with('.')
            && !old.starts_with('/')
            && !fs.is_abs(old)
            && go_path_clean(&old.replace('\\', "/")) == *old
        {
            valid.insert(old.clone(), new.clone());
            continue;
        }

        log.add_error(None, logger::Range::default(), format!("Invalid alias name: {}", strconv::quote_str(old)));
    }

    valid
}

pub(crate) fn is_valid_extension(ext: &str) -> bool {
    let bytes = ext.as_bytes();
    bytes.len() >= 2 && bytes[0] == b'.' && bytes[bytes.len() - 1] != b'.'
}

pub(crate) fn validate_resolve_extensions(log: &Log, order: Option<&[String]>) -> Vec<String> {
    let Some(order) = order else {
        return vec![
            ".tsx".to_owned(),
            ".ts".to_owned(),
            ".jsx".to_owned(),
            ".js".to_owned(),
            ".css".to_owned(),
            ".json".to_owned(),
        ];
    };
    for ext in order {
        if !is_valid_extension(ext) {
            log.add_error(
                None,
                logger::Range::default(),
                format!("Invalid file extension: {}", strconv::quote_str(ext)),
            );
        }
    }
    order.to_vec()
}

pub(crate) fn validate_loaders(log: &Log, loaders: &HashMap<String, Loader>) -> HashMap<String, config::Loader> {
    let mut result = seam::bundler_default_extension_to_loader_map();
    for (ext, &loader) in loaders {
        if !ext.is_empty() && !is_valid_extension(ext) {
            log.add_error(
                None,
                logger::Range::default(),
                format!("Invalid file extension: {}", strconv::quote_str(ext)),
            );
        }
        result.insert(ext.clone(), validate_loader(loader));
    }
    result
}

pub(crate) fn validate_jsx_expr<'a>(alloc: Alloc<'a>, log: &Log, text: &str, name: &str) -> config::DefineExpr<'a> {
    if !text.is_empty() {
        let (expr, _) = seam::js_parser_parse_define_expr(alloc, text);
        if !expr.parts.is_empty() || (name == "fragment" && expr.constant.is_some()) {
            return expr;
        }
        log.add_error(None, logger::Range::default(), format!("Invalid JSX {name}: {}", strconv::quote_str(text)));
    }
    config::DefineExpr::default()
}

// This returns an arbitrary but unique key for each unique array of strings
fn map_key_for_define(parts: &[String]) -> Vec<u8> {
    let mut sb = Vec::new();
    for part in parts {
        sb.extend_from_slice(&(part.len() as u32).to_le_bytes());
        sb.extend_from_slice(part.as_bytes());
    }
    sb
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_defines<'a>(
    alloc: Alloc<'a>,
    log: &Log,
    defines: &HashMap<String, String>,
    pure_fns: &[String],
    platform: config::Platform,
    is_build_api: bool,
    minify: bool,
    drop: Drop,
) -> (Arc<config::ProcessedDefines<'a>>, Vec<config::InjectedDefine<'a>>) {
    // Sort injected defines for determinism, since the imports will be injected
    // into every file in the order that we return them from this function
    let mut sorted_keys: Vec<&String> = defines.keys().collect();
    sorted_keys.sort();

    let mut raw_defines: HashMap<Vec<u8>, config::DefineData<'a>> = HashMap::new();
    let node_env_parts = vec!["process".to_owned(), "env".to_owned(), "NODE_ENV".to_owned()];
    let node_env_map_key = map_key_for_define(&node_env_parts);
    let mut injected_defines: Vec<config::InjectedDefine<'a>> = Vec::new();

    for key in sorted_keys {
        let value = &defines[key];
        let Some(key_parts) = validate_global_name(log, key, "(define name)") else {
            continue;
        };
        let map_key = map_key_for_define(&key_parts);

        // Parse the value
        let (define_expr, inject_expr) = seam::js_parser_parse_define_expr(alloc, value);

        // Define simple expressions
        if define_expr.constant.is_some() || !define_expr.parts.is_empty() {
            // Try to be helpful for common mistakes
            if define_expr.parts.len() == 1 && map_key == node_env_map_key {
                let part = &define_expr.parts[0];
                let mut data = logger::MsgData {
                    text: format!(
                        "{} is defined as an identifier instead of a string (surround {} with quotes to get a string)",
                        strconv::quote_str(key),
                        strconv::quote_str(value),
                    ),
                    ..Default::default()
                };

                match logger::api() {
                    logger::CLIAPI => {
                        data.location = Some(Box::new(logger::MsgLocation {
                            file: logger::PrettyPaths { abs: "<cli>".to_owned(), rel: "<cli>".to_owned() },
                            line: 1,
                            column: 30,
                            length: part.len() as isize,
                            line_text: SharedBytes::from(format!("--define:process.env.NODE_ENV={part}")),
                            suggestion: format!("\\\"{part}\\\""),
                            ..Default::default()
                        }));
                    }

                    logger::JSAPI => {
                        data.location = Some(Box::new(logger::MsgLocation {
                            file: logger::PrettyPaths { abs: "<js>".to_owned(), rel: "<js>".to_owned() },
                            line: 1,
                            column: 34,
                            length: (part.len() + 2) as isize,
                            line_text: SharedBytes::from(format!("define: {{ 'process.env.NODE_ENV': '{part}' }}")),
                            suggestion: format!("'\"{part}\"'"),
                            ..Default::default()
                        }));
                    }

                    logger::GoAPI => {
                        data.location = Some(Box::new(logger::MsgLocation {
                            file: logger::PrettyPaths { abs: "<go>".to_owned(), rel: "<go>".to_owned() },
                            line: 1,
                            column: 50,
                            length: (part.len() + 2) as isize,
                            line_text: SharedBytes::from(format!(
                                "Define: map[string]string{{\"process.env.NODE_ENV\": \"{part}\"}}"
                            )),
                            suggestion: format!("\"\\\"{part}\\\"\""),
                            ..Default::default()
                        }));
                    }
                }

                log.add_msg_id(
                    logger::MSG_ID_JS_SUSPICIOUS_DEFINE,
                    logger::Msg { kind: logger::Warning, data, ..Default::default() },
                );
            }

            raw_defines.insert(
                map_key,
                config::DefineData { key_parts, define_expr: Some(Arc::new(define_expr)), ..Default::default() },
            );
            continue;
        }

        // Inject complex expressions
        if let Some(inject_expr) = inject_expr {
            let index = ast::make_index32(injected_defines.len() as u32);
            injected_defines.push(config::InjectedDefine {
                source: logger::Source { contents: SharedBytes::from(value.as_str()), ..Default::default() },
                data: inject_expr,
                name: key.clone(),
            });
            raw_defines.insert(
                map_key,
                config::DefineData {
                    key_parts,
                    define_expr: Some(Arc::new(config::DefineExpr {
                        injected_define_index: index,
                        ..Default::default()
                    })),
                    ..Default::default()
                },
            );
            continue;
        }

        // Anything else is unsupported
        log.add_error(
            None,
            logger::Range::default(),
            format!("Invalid define value (must be an entity name or JS literal): {value}"),
        );
    }

    // If we're bundling for the browser, add a special-cased define for
    // "process.env.NODE_ENV" that is "development" when not minifying and
    // "production" when minifying. This is a convention from the React world
    // that must be handled to avoid all React code crashing instantly. This
    // is only done if it's not already defined so that you can override it if
    // necessary.
    if is_build_api
        && platform == config::PlatformBrowser
        && !raw_defines.contains_key(&map_key_for_define(&["process".to_owned()]))
        // Note: The Go code checks []string{"process.env"} (a single part) rather
        // than []string{"process", "env"}. Keep the exact Go behavior.
        && !raw_defines.contains_key(&map_key_for_define(&["process.env".to_owned()]))
        && !raw_defines.contains_key(&node_env_map_key)
    {
        let value =
            if minify { helpers::string_to_utf16(b"production") } else { helpers::string_to_utf16(b"development") };
        raw_defines.insert(
            node_env_map_key,
            config::DefineData {
                key_parts: node_env_parts,
                define_expr: Some(Arc::new(config::DefineExpr {
                    constant: Some(config::DefineConstant::EString(js_ast::EString {
                        value: alloc.slice(&value),
                        ..Default::default()
                    })),
                    ..Default::default()
                })),
                ..Default::default()
            },
        );
    }

    // If we're dropping all console API calls, replace each one with undefined
    if (drop & DROP_CONSOLE).0 != 0 {
        let console_parts = vec!["console".to_owned()];
        let console_map_key = map_key_for_define(&console_parts);
        let define = raw_defines.entry(console_map_key).or_default();
        define.key_parts = console_parts;
        define.flags |= config::METHOD_CALLS_MUST_BE_REPLACED_WITH_UNDEFINED;
    }

    for key in pure_fns {
        let Some(key_parts) = validate_global_name(log, key, "(pure name)") else {
            continue;
        };
        let map_key = map_key_for_define(&key_parts);

        // Merge with any previously-specified defines
        let define = raw_defines.entry(map_key).or_default();
        define.key_parts = key_parts;
        define.flags |= config::CALL_CAN_BE_UNWRAPPED_IF_UNUSED;
    }

    // Processing defines is expensive. Process them once here so the same object
    // can be shared between all parsers we create using these arguments.
    let defines_array: Vec<config::DefineData<'a>> = raw_defines.into_values().collect();
    let processed = config::process_defines(&defines_array);
    (processed, injected_defines)
}

pub(crate) fn validate_log_overrides(input: &HashMap<String, LogLevel>) -> HashMap<logger::MsgID, logger::LogLevel> {
    let mut output = HashMap::new();
    for (k, &v) in input {
        logger::string_to_msg_ids(k, validate_log_level(v), &mut output);
    }
    output
}

pub(crate) fn validate_path(log: &Log, fs: &dyn fs::FS, rel_path: &str, path_kind: &str) -> String {
    if rel_path.is_empty() {
        return String::new();
    }
    match fs.abs(rel_path) {
        Some(abs_path) => abs_path,
        None => {
            log.add_error(None, logger::Range::default(), format!("Invalid {path_kind}: {rel_path}"));
            String::new()
        }
    }
}

pub(crate) fn validate_output_extensions(log: &Log, out_extensions: &HashMap<String, String>) -> (String, String) {
    let mut js = String::new();
    let mut css = String::new();
    for (key, value) in out_extensions {
        if !is_valid_extension(value) {
            log.add_error(
                None,
                logger::Range::default(),
                format!("Invalid output extension: {}", strconv::quote_str(value)),
            );
        }
        match key.as_str() {
            ".js" => js = value.clone(),
            ".css" => css = value.clone(),
            _ => {
                log.add_error(
                    None,
                    logger::Range::default(),
                    format!("Invalid output extension: {} (valid: .css, .js)", strconv::quote_str(key)),
                );
            }
        }
    }
    (js, css)
}

pub(crate) fn validate_banner_or_footer(
    log: &Log,
    name: &str,
    values: &HashMap<String, SharedBytes>,
) -> (SharedBytes, SharedBytes) {
    let mut js = SharedBytes::default();
    let mut css = SharedBytes::default();
    for (key, value) in values {
        match key.as_str() {
            "js" => js = value.clone(),
            "css" => css = value.clone(),
            _ => {
                log.add_error(
                    None,
                    logger::Range::default(),
                    format!("Invalid {name} file type: {} (valid: css, js)", strconv::quote_str(key)),
                );
            }
        }
    }
    (js, css)
}

pub(crate) fn validate_keep_names(log: &Log, options: &config::Options<'_>) {
    if options.keep_names && options.unsupported_js_features.has(compat::FUNCTION_NAME_CONFIGURABLE) {
        let where_desc = config::pretty_print_target_environment(
            &options.original_target_env,
            options.unsupported_js_feature_overrides_mask,
        );
        log.add_error_with_notes(
            None,
            logger::Range::default(),
            format!("The \"keep names\" setting cannot be used with {where_desc}"),
            vec![logger::MsgData {
                text: "In this environment, the \"Function.prototype.name\" property is not configurable and assigning to it will throw an error. \
                    Either use a newer target environment or disable the \"keep names\" setting."
                    .to_owned(),
                ..Default::default()
            }],
        );
    }
}

pub(crate) fn convert_location_to_public(
    loc: Option<&logger::MsgLocation>,
    path_style: logger::PathStyle,
) -> Option<Box<Location>> {
    loc.map(|loc| {
        Box::new(Location {
            file: loc.file.select(path_style).to_owned(),
            namespace: loc.namespace.clone(),
            line: loc.line,
            column: loc.column,
            length: loc.length,
            line_text: loc.line_text.clone(),
            suggestion: loc.suggestion.clone(),
        })
    })
}

pub(crate) fn convert_messages_to_public(
    kind: logger::MsgKind,
    msgs: &[logger::Msg],
    path_style: logger::PathStyle,
) -> Vec<Message> {
    let mut filtered = Vec::new();
    for msg in msgs {
        if msg.kind == kind {
            let mut notes = Vec::with_capacity(msg.notes.len());
            for note in &msg.notes {
                notes.push(Note {
                    text: note.text.clone(),
                    location: convert_location_to_public(note.location.as_deref(), path_style),
                });
            }
            filtered.push(Message {
                id: logger::msg_id_to_string(msg.id).to_owned(),
                plugin_name: msg.plugin_name.clone(),
                text: msg.data.text.clone(),
                location: convert_location_to_public(msg.data.location.as_deref(), path_style),
                notes,
                detail: msg.data.user_detail.clone(),
            });
        }
    }
    filtered
}

pub(crate) fn convert_location_to_internal(loc: Option<&Location>) -> Option<Box<logger::MsgLocation>> {
    loc.map(|loc| {
        let namespace = if loc.namespace.is_empty() { "file".to_owned() } else { loc.namespace.clone() };
        Box::new(logger::MsgLocation {
            file: logger::PrettyPaths { abs: loc.file.clone(), rel: loc.file.clone() },
            namespace,
            line: loc.line,
            column: loc.column,
            length: loc.length,
            line_text: loc.line_text.clone(),
            suggestion: loc.suggestion.clone(),
        })
    })
}

pub(crate) fn convert_messages_to_internal(msgs: &mut Vec<logger::Msg>, kind: logger::MsgKind, messages: &[Message]) {
    for message in messages {
        let mut notes = Vec::with_capacity(message.notes.len());
        for note in &message.notes {
            notes.push(logger::MsgData {
                text: note.text.clone(),
                location: convert_location_to_internal(note.location.as_deref()),
                ..Default::default()
            });
        }
        msgs.push(logger::Msg {
            id: logger::string_to_maximum_msg_id(&message.id),
            plugin_name: message.plugin_name.clone(),
            kind,
            data: logger::MsgData {
                text: message.text.clone(),
                location: convert_location_to_internal(message.location.as_deref()),
                user_detail: message.detail.clone(),
                ..Default::default()
            },
            notes,
        });
    }
}

pub(crate) fn convert_errors_and_warnings_to_internal(errors: &[Message], warnings: &[Message]) -> Vec<logger::Msg> {
    if !errors.is_empty() || !warnings.is_empty() {
        let mut msgs = Vec::with_capacity(errors.len() + warnings.len());
        convert_messages_to_internal(&mut msgs, logger::Error, errors);
        convert_messages_to_internal(&mut msgs, logger::Warning, warnings);
        seam::logger_sort_msgs_stable(&mut msgs);
        return msgs;
    }
    Vec::new()
}

// Note: In Go, mangleCache is "map[string]interface{}" and values other than
// string or false report "Expected %q in mangle cache to map to either a string
// or false". Here MangleCache is typed as HashMap<Vec<u8>, Option<Vec<u8>>>
// (with None representing false), so invalid value types are unrepresentable.
pub(crate) fn clone_mangle_cache(log: &Log, mangle_cache: Option<&MangleCache>) -> Option<MangleCache> {
    let mangle_cache = mangle_cache?;
    let mut clone = HashMap::with_capacity(mangle_cache.len());
    for (k, v) in mangle_cache {
        if v.as_deref() == Some(&b"__proto__"[..]) {
            // This could cause problems for our binary serialization protocol. It's
            // also unnecessary because we already avoid mangling this property name.
            log.add_error(
                None,
                logger::Range::default(),
                format!("Invalid identifier name {} in mangle cache", strconv::quote(k)),
            );
        } else {
            clone.insert(k.clone(), v.clone());
        }
    }
    Some(clone)
}

////////////////////////////////////////////////////////////////////////////////
// Summary helpers (lines 1201-1253)

// Go's fmt.Sprintf("%.1f", v) formats infinities as "+Inf"/"-Inf" (Rust uses
// "inf"/"-inf") and rounds half-to-even (matching Rust's "{v:.1}").
fn format_float_1(v: f64) -> String {
    if v.is_nan() {
        return "NaN".to_owned();
    }
    if v.is_infinite() {
        return if v > 0.0 { "+Inf" } else { "-Inf" }.to_owned();
    }
    format!("{v:.1}")
}

pub(crate) fn pretty_print_byte_count(n: isize) -> String {
    if n < 1024 {
        format!("{n}b ")
    } else if n < 1024 * 1024 {
        format!("{}kb", format_float_1((n as f64) / 1024.0))
    } else if n < 1024 * 1024 * 1024 {
        format!("{}mb", format_float_1((n as f64) / (1024.0 * 1024.0)))
    } else {
        format!("{}gb", format_float_1((n as f64) / (1024.0 * 1024.0 * 1024.0)))
    }
}

pub(crate) fn print_summary(color: logger::UseColor, output_files: &[OutputFile], start: Instant) {
    if output_files.is_empty() {
        return;
    }

    let mut table: logger::SummaryTable = vec![logger::SummaryTableEntry::default(); output_files.len()];

    if let Ok(cwd) = std::env::current_dir() {
        if let Some(cwd) = cwd.to_str() {
            if let Ok(real_fs) =
                fs::real_fs(fs::RealFSOptions { abs_working_dir: cwd.to_owned(), ..Default::default() })
            {
                for (i, file) in output_files.iter().enumerate() {
                    let path = real_fs.rel(real_fs.cwd(), &file.path).unwrap_or_else(|| file.path.clone());
                    let base = real_fs.base(&path);
                    let n = file.contents.len();
                    table[i] = logger::SummaryTableEntry {
                        dir: path[..path.len() - base.len()].to_owned(),
                        base: base.clone(),
                        size: pretty_print_byte_count(n as isize),
                        bytes: n,
                        is_source_map: base.ends_with(".map"),
                    };
                }
            }
        }
    }

    // Don't print the time taken by the build if we're running under Yarn 1
    // since Yarn 1 always prints its own copy of the time taken by each command
    if let Ok(user_agent) = std::env::var("npm_config_user_agent") {
        if user_agent.contains("yarn/1.") {
            logger::print_summary(color, table, None);
            return;
        }
    }

    logger::print_summary(color, table, Some(start));
}

////////////////////////////////////////////////////////////////////////////////
// FormatMessages API (lines 2216-2236)

pub(crate) fn format_msgs_impl(msgs: &[Message], opts: FormatMessagesOptions) -> Vec<String> {
    let mut kind = logger::Error;
    if opts.kind == WarningMessage {
        kind = logger::Warning;
    }
    let mut log_msgs = Vec::with_capacity(msgs.len());
    convert_messages_to_internal(&mut log_msgs, kind, msgs);
    let output_opts = logger::OutputOptions {
        include_source: true,
        log_style: validate_log_style(opts.log_style),
        ..Default::default()
    };
    let terminal_info =
        logger::TerminalInfo { use_color_escapes: opts.color, width: opts.terminal_width, ..Default::default() };
    let mut strings = Vec::with_capacity(log_msgs.len());
    for msg in &log_msgs {
        strings.push(msg.string(&output_opts, terminal_info));
    }
    strings
}

////////////////////////////////////////////////////////////////////////////////
// AnalyzeMetafile API (lines 2238-2591)

struct MetafileEntry {
    name: String,
    entry_point: String,
    entries: Vec<MetafileEntry>,
    size: isize,
}

fn sort_metafile_entries(entries: &mut [MetafileEntry]) {
    entries.sort_by(|ai, aj| aj.size.cmp(&ai.size).then_with(|| ai.name.cmp(&aj.name)));
}

fn utf16_to_utf8_string(value: &[u16]) -> String {
    // Note: Metafile analysis returns a Rust String (valid UTF-8). Any lone
    // surrogates in JSON strings become U+FFFD instead of WTF-8 bytes.
    let bytes = helpers::utf16_to_string(value);
    String::from_utf8(bytes).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
}

fn get_object_property<'a, 'b>(expr: &'b js_ast::Expr<'a>, key: &str) -> Option<&'b js_ast::Expr<'a>> {
    if let js_ast::E::EObject(obj) = &expr.data {
        for prop in &obj.properties {
            if let js_ast::E::EString(key_str) = &prop.key.data {
                if helpers::utf16_equals_string(key_str.value, key) {
                    return prop.value_or_nil.as_ref();
                }
            }
        }
    }
    None
}

fn get_object_property_number<'a, 'b>(expr: &'b js_ast::Expr<'a>, key: &str) -> Option<&'b js_ast::ENumber> {
    match get_object_property(expr, key) {
        Some(js_ast::Expr { data: js_ast::E::ENumber(value), .. }) => Some(value),
        _ => None,
    }
}

fn get_object_property_string<'a, 'b>(expr: &'b js_ast::Expr<'a>, key: &str) -> Option<&'b js_ast::EString<'a>> {
    match get_object_property(expr, key) {
        Some(js_ast::Expr { data: js_ast::E::EString(value), .. }) => Some(value),
        _ => None,
    }
}

fn get_object_property_object<'a, 'b>(expr: &'b js_ast::Expr<'a>, key: &str) -> Option<&'b js_ast::EObject<'a>> {
    match get_object_property(expr, key) {
        Some(js_ast::Expr { data: js_ast::E::EObject(value), .. }) => Some(value),
        _ => None,
    }
}

fn get_object_property_array<'a, 'b>(expr: &'b js_ast::Expr<'a>, key: &str) -> Option<&'b js_ast::EArray<'a>> {
    match get_object_property(expr, key) {
        Some(js_ast::Expr { data: js_ast::E::EArray(value), .. }) => Some(value),
        _ => None,
    }
}

pub(crate) fn analyze_metafile_impl(metafile: impl Into<SharedBytes>, opts: AnalyzeMetafileOptions) -> String {
    let arena = arena::Arena::new();
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let source = logger::Source { contents: metafile.into(), ..Default::default() };

    let (result, ok) = js_parser::parse_json(arena.alloc(), log, &source, js_parser::JSONOptions::default());
    if ok {
        if let Some(outputs) = get_object_property_object(&result, "outputs") {
            let mut entries: Vec<MetafileEntry> = Vec::new();
            let mut entry_points: Vec<String> = Vec::new();

            // Scan over the "outputs" object
            for output in &outputs.properties {
                let js_ast::E::EString(key_str) = &output.key.data else {
                    continue;
                };
                let key = utf16_to_utf8_string(key_str.value);
                if !key.ends_with(".map") {
                    let Some(output_val) = output.value_or_nil.as_ref() else {
                        continue;
                    };
                    let mut entry_point_path = String::new();
                    if let Some(entry_point) = get_object_property_string(output_val, "entryPoint") {
                        entry_point_path = utf16_to_utf8_string(entry_point.value);
                        entry_points.push(entry_point_path.clone());
                    }

                    if let Some(bytes) = get_object_property_number(output_val, "bytes") {
                        if let Some(inputs) = get_object_property_object(output_val, "inputs") {
                            let mut children: Vec<MetafileEntry> = Vec::new();

                            for input in &inputs.properties {
                                let Some(input_val) = input.value_or_nil.as_ref() else {
                                    continue;
                                };
                                if let Some(bytes_in_output) = get_object_property_number(input_val, "bytesInOutput") {
                                    if bytes_in_output.value > 0.0 {
                                        if let js_ast::E::EString(input_key) = &input.key.data {
                                            children.push(MetafileEntry {
                                                name: utf16_to_utf8_string(input_key.value),
                                                entry_point: String::new(),
                                                entries: Vec::new(),
                                                size: bytes_in_output.value as isize,
                                            });
                                        }
                                    }
                                }
                            }

                            sort_metafile_entries(&mut children);

                            entries.push(MetafileEntry {
                                name: key,
                                size: bytes.value as isize,
                                entries: children,
                                entry_point: entry_point_path,
                            });
                        }
                    }
                }
            }

            sort_metafile_entries(&mut entries);

            #[derive(Default)]
            struct ImportData {
                imports: Vec<String>,
            }

            #[derive(Clone, Default)]
            struct GraphData {
                parent: String,
                depth: u32,
            }

            let mut imports_for_path: HashMap<String, ImportData> = HashMap::new();

            // Scan over the "inputs" object
            if let Some(inputs) = get_object_property_object(&result, "inputs") {
                for prop in &inputs.properties {
                    let Some(prop_val) = prop.value_or_nil.as_ref() else {
                        continue;
                    };
                    if let Some(imports) = get_object_property_array(prop_val, "imports") {
                        let mut data = ImportData::default();

                        for item in &imports.items {
                            if let Some(path) = get_object_property_string(item, "path") {
                                data.imports.push(utf16_to_utf8_string(path.value));
                            }
                        }

                        if let js_ast::E::EString(prop_key) = &prop.key.data {
                            imports_for_path.insert(utf16_to_utf8_string(prop_key.value), data);
                        }
                    }
                }
            }

            // Returns a graph with links pointing from imports to importers
            let graph_for_entry_points = |mut worklist: Vec<String>| -> HashMap<String, GraphData> {
                if !opts.verbose {
                    return HashMap::new();
                }

                let mut graph: HashMap<String, GraphData> = HashMap::new();

                for entry_point in &worklist {
                    graph.insert(entry_point.clone(), GraphData::default());
                }

                while let Some(top) = worklist.pop() {
                    let child_depth = graph.get(&top).map_or(0, |d| d.depth).wrapping_add(1);

                    if let Some(import_data) = imports_for_path.get(&top) {
                        for import_path in &import_data.imports {
                            let mut imported = graph
                                .get(import_path)
                                .cloned()
                                .unwrap_or(GraphData { parent: String::new(), depth: u32::MAX });

                            if imported.depth > child_depth {
                                imported.depth = child_depth;
                                imported.parent = top.clone();
                                graph.insert(import_path.clone(), imported);
                                worklist.push(import_path.clone());
                            }
                        }
                    }
                }

                graph
            };

            let graph_for_all_entry_points = graph_for_entry_points(entry_points);

            #[derive(Default)]
            struct TableEntry {
                first: String,
                second: String,
                third: String,
                first_len: usize,
                second_len: usize,
                third_len: usize,
                is_top_level: bool,
            }

            let mut table: Vec<TableEntry> = Vec::new();
            let colors = if opts.color { logger::TERMINAL_COLORS } else { logger::Colors::default() };

            // Build up the table with an entry for each output file (other than ".map" files)
            for entry in &entries {
                let second = pretty_print_byte_count(entry.size);
                let third = "100.0%".to_owned();

                table.push(TableEntry {
                    first_len: utf8::rune_count(entry.name.as_bytes()),
                    first: entry.name.clone(),
                    second_len: second.len(),
                    second,
                    third_len: third.len(),
                    third,
                    is_top_level: true,
                });

                let entry_graph;
                let graph = if !entry.entry_point.is_empty() {
                    // If there are multiple entry points and this output file is from an
                    // entry point, prefer import paths for this entry point. This is less
                    // confusing than showing import paths for another entry point.
                    entry_graph = graph_for_entry_points(vec![entry.entry_point.clone()]);
                    &entry_graph
                } else {
                    &graph_for_all_entry_points
                };

                // Add a sub-entry for each input file in this output file
                for (j, child) in entry.entries.iter().enumerate() {
                    let mut indent = " ├ ";
                    if j + 1 == entry.entries.len() {
                        indent = " └ ";
                    }
                    let percent = 100.0 * (child.size as f64) / (entry.size as f64);

                    let first = format!("{indent}{}", child.name);
                    let second = pretty_print_byte_count(child.size);
                    let third = format!("{}%", format_float_1(percent));

                    table.push(TableEntry {
                        first_len: utf8::rune_count(first.as_bytes()),
                        first,
                        second_len: second.len(),
                        second,
                        third_len: third.len(),
                        third,
                        is_top_level: false,
                    });

                    // If we're in verbose mode, also print the import chain from this file
                    // up toward an entry point to show why this file is in the bundle
                    if opts.verbose {
                        indent = " │ ";
                        if j + 1 == entry.entries.len() {
                            indent = "   ";
                        }
                        let mut data = graph.get(&child.name).cloned().unwrap_or_default();
                        let mut depth = 0usize;

                        while data.depth != 0 {
                            table.push(TableEntry {
                                first: format!(
                                    "{indent}{}{} └ {}{}",
                                    colors.dim,
                                    " ".repeat(depth),
                                    data.parent,
                                    colors.reset
                                ),
                                ..Default::default()
                            });
                            data = graph.get(&data.parent).cloned().unwrap_or_default();
                            depth += 3;
                        }
                    }
                }
            }

            let mut max_first_len = 0usize;
            let mut max_second_len = 0usize;
            let mut max_third_len = 0usize;

            // Calculate column widths
            for entry in &table {
                if max_first_len < entry.first_len {
                    max_first_len = entry.first_len;
                }
                if max_second_len < entry.second_len {
                    max_second_len = entry.second_len;
                }
                if max_third_len < entry.third_len {
                    max_third_len = entry.third_len;
                }
            }

            let mut sb = String::new();

            // Render the columns now that we know the widths
            for entry in &table {
                let mut prefix = "\n";
                let mut color = colors.bold;
                if !entry.is_top_level {
                    prefix = "";
                    color = "";
                }

                // Import paths don't have second and third columns
                if entry.second.is_empty() && entry.third.is_empty() {
                    sb.push_str(&format!("{prefix}  {}\n", entry.first));
                    continue;
                }

                let second = &entry.second;
                let second_trimmed = second.trim_end_matches(' ');
                let mut line_char = " ";
                let mut extra_space = 0usize;

                if opts.verbose {
                    line_char = "─";
                    extra_space = 1;
                }

                sb.push_str(&format!(
                    "{prefix}  {color}{}{reset} {dim}{}{reset} {color}{second_trimmed}{reset} {dim}{}{reset} {color}{}{reset}\n",
                    entry.first,
                    line_char.repeat(extra_space + max_first_len - entry.first_len + max_second_len - entry.second_len),
                    line_char.repeat(extra_space + max_third_len - entry.third_len + second.len() - second_trimmed.len()),
                    entry.third,
                    dim = colors.dim,
                    reset = colors.reset,
                ));
            }

            return sb;
        }
    }

    String::new()
}

pub(crate) fn strip_dir_prefix<'a>(path: &'a str, prefix: &str, allowed_slashes: &str) -> Option<&'a str> {
    if path.starts_with(prefix) {
        let path_len = path.len();
        let prefix_len = prefix.len();

        // Just return the path if there is no prefix
        if prefix_len == 0 {
            return Some(path);
        }

        // Return the empty string if the path equals the prefix
        if path_len == prefix_len {
            return Some("");
        }

        let allowed = allowed_slashes.as_bytes();
        if allowed.contains(&prefix.as_bytes()[prefix_len - 1]) {
            // Return the suffix if the prefix ends in a slash. Examples:
            //
            //   stripDirPrefix(`/foo`, `/`, `/`) => `foo`
            //   stripDirPrefix(`C:\foo`, `C:\`, `\/`) => `foo`
            //
            return Some(&path[prefix_len..]);
        } else if allowed.contains(&path.as_bytes()[prefix_len]) {
            // Return the suffix if there's a slash after the prefix. Examples:
            //
            //   stripDirPrefix(`/foo/bar`, `/foo`, `/`) => `bar`
            //   stripDirPrefix(`C:\foo\bar`, `C:\foo`, `\/`) => `bar`
            //
            return Some(&path[prefix_len + 1..]);
        }
    }

    None
}

#[cfg(test)]
#[path = "../tests/api_impl_unit/mod.rs"]
mod api_impl_tests;
