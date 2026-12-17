//! Checks the public CLI option parsers ("parse_build_options",
//! "parse_transform_options", "parse_serve_options") against golden data
//! generated from Go's "pkg/cli". Regenerate with:
//! `tools/run_oracle.sh cli pkg/cli`.

use std::collections::HashMap;

use esbuild_cli as cli;
use go_std::{strconv, SharedBytes};

const GOLDEN: &str = include_str!("golden/cli.tsv");

fn unhex(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

fn decode_args(field: &str) -> Vec<String> {
    if field == "0" {
        return Vec::new();
    }
    let (count_str, rest) = field.split_once(':').unwrap();
    let count: usize = count_str.parse().unwrap();
    let args: Vec<String> = rest.split(',').map(unhex_str).collect();
    assert_eq!(args.len(), count);
    args
}

fn format_string_slice(s: &[String]) -> String {
    let parts: Vec<String> = s.iter().map(|v| strconv::quote_str(v)).collect();
    format!("[{}]", parts.join(","))
}

fn format_string_map(m: &HashMap<String, String>) -> String {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort();
    let parts: Vec<String> =
        keys.iter().map(|k| format!("{}:{}", strconv::quote_str(k), strconv::quote_str(&m[*k]))).collect();
    format!("{{{}}}", parts.join(","))
}

fn format_shared_bytes_map(m: &HashMap<String, SharedBytes>) -> String {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort();
    let parts: Vec<String> =
        keys.iter().map(|k| format!("{}:{}", strconv::quote_str(k), strconv::quote(m[*k].as_bytes()))).collect();
    format!("{{{}}}", parts.join(","))
}

fn format_bool_map(m: &HashMap<String, bool>) -> String {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort();
    let parts: Vec<String> = keys.iter().map(|k| format!("{}:{}", strconv::quote_str(k), m[*k])).collect();
    format!("{{{}}}", parts.join(","))
}

fn format_log_level_map(m: &HashMap<String, api::LogLevel>) -> String {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort();
    let parts: Vec<String> = keys.iter().map(|k| format!("{}:{}", strconv::quote_str(k), m[*k] as u8)).collect();
    format!("{{{}}}", parts.join(","))
}

fn format_loader_map(m: &HashMap<String, api::Loader>) -> String {
    let mut keys: Vec<&String> = m.keys().collect();
    keys.sort();
    let parts: Vec<String> = keys.iter().map(|k| format!("{}:{}", strconv::quote_str(k), m[*k] as u16)).collect();
    format!("{{{}}}", parts.join(","))
}

fn format_engines(engines: &[api::Engine]) -> String {
    let parts: Vec<String> =
        engines.iter().map(|e| format!("{}:{}", e.name as u8, strconv::quote_str(&e.version))).collect();
    format!("[{}]", parts.join(","))
}

fn format_entry_points_advanced(eps: &[api::EntryPoint]) -> String {
    let parts: Vec<String> = eps
        .iter()
        .map(|e| format!("{}={}", strconv::quote_str(&e.output_path), strconv::quote_str(&e.input_path)))
        .collect();
    format!("[{}]", parts.join(","))
}

fn format_build_options(o: &api::BuildOptions) -> String {
    let mut parts = Vec::new();
    let mut add = |k: &str, v: String| parts.push(format!("{k}={v}"));
    if o.color != api::ColorIfTerminal {
        add("color", (o.color as u8).to_string());
    }
    if o.log_level != api::LogLevelSilent {
        add("log_level", (o.log_level as u8).to_string());
    }
    if o.log_style != api::LogStyleDefault {
        add("log_style", (o.log_style as u8).to_string());
    }
    if o.log_limit != 0 {
        add("log_limit", o.log_limit.to_string());
    }
    if !o.log_override.is_empty() {
        add("log_override", format_log_level_map(&o.log_override));
    }
    if o.abs_paths.0 != 0 {
        add("abs_paths", o.abs_paths.0.to_string());
    }
    if o.sourcemap != api::SourceMapNone {
        add("sourcemap", (o.sourcemap as u8).to_string());
    }
    if !o.source_root.is_empty() {
        add("source_root", strconv::quote_str(&o.source_root));
    }
    if o.sources_content != api::SourcesContentInclude {
        add("sources_content", (o.sources_content as u8).to_string());
    }
    if o.target != api::DefaultTarget {
        add("target", (o.target as u8).to_string());
    }
    if !o.engines.is_empty() {
        add("engines", format_engines(&o.engines));
    }
    if !o.supported.is_empty() {
        add("supported", format_bool_map(&o.supported));
    }
    if !o.mangle_props.is_empty() {
        add("mangle_props", strconv::quote_str(&o.mangle_props));
    }
    if !o.reserve_props.is_empty() {
        add("reserve_props", strconv::quote_str(&o.reserve_props));
    }
    if o.mangle_quoted != api::MangleQuotedFalse {
        add("mangle_quoted", (o.mangle_quoted as u8).to_string());
    }
    if o.mangle_cache.is_some() {
        add("mangle_cache", "some".to_string());
    }
    if o.drop.0 != 0 {
        add("drop", o.drop.0.to_string());
    }
    if !o.drop_labels.is_empty() {
        add("drop_labels", format_string_slice(&o.drop_labels));
    }
    if o.minify_whitespace {
        add("minify_whitespace", "true".to_string());
    }
    if o.minify_identifiers {
        add("minify_identifiers", "true".to_string());
    }
    if o.minify_syntax {
        add("minify_syntax", "true".to_string());
    }
    if o.line_limit != 0 {
        add("line_limit", o.line_limit.to_string());
    }
    if o.charset != api::CharsetDefault {
        add("charset", (o.charset as u8).to_string());
    }
    if o.tree_shaking != api::TreeShakingDefault {
        add("tree_shaking", (o.tree_shaking as u8).to_string());
    }
    if o.ignore_annotations {
        add("ignore_annotations", "true".to_string());
    }
    if o.legal_comments != api::LegalCommentsDefault {
        add("legal_comments", (o.legal_comments as u8).to_string());
    }
    if o.jsx != api::JSXTransform {
        add("jsx", (o.jsx as u8).to_string());
    }
    if !o.jsx_factory.is_empty() {
        add("jsx_factory", strconv::quote_str(&o.jsx_factory));
    }
    if !o.jsx_fragment.is_empty() {
        add("jsx_fragment", strconv::quote_str(&o.jsx_fragment));
    }
    if !o.jsx_import_source.is_empty() {
        add("jsx_import_source", strconv::quote_str(&o.jsx_import_source));
    }
    if o.jsx_dev {
        add("jsx_dev", "true".to_string());
    }
    if o.jsx_side_effects {
        add("jsx_side_effects", "true".to_string());
    }
    if !o.define.is_empty() {
        add("define", format_string_map(&o.define));
    }
    if !o.pure.is_empty() {
        add("pure", format_string_slice(&o.pure));
    }
    if o.keep_names {
        add("keep_names", "true".to_string());
    }
    if !o.global_name.is_empty() {
        add("global_name", strconv::quote_str(&o.global_name));
    }
    if o.bundle {
        add("bundle", "true".to_string());
    }
    if o.preserve_symlinks {
        add("preserve_symlinks", "true".to_string());
    }
    if o.splitting {
        add("splitting", "true".to_string());
    }
    if !o.outfile.is_empty() {
        add("outfile", strconv::quote_str(&o.outfile));
    }
    if o.metafile {
        add("metafile", "true".to_string());
    }
    if !o.outdir.is_empty() {
        add("outdir", strconv::quote_str(&o.outdir));
    }
    if !o.outbase.is_empty() {
        add("outbase", strconv::quote_str(&o.outbase));
    }
    if !o.abs_working_dir.is_empty() {
        add("abs_working_dir", strconv::quote_str(&o.abs_working_dir));
    }
    if o.platform != api::PlatformDefault {
        add("platform", (o.platform as u8).to_string());
    }
    if o.format != api::FormatDefault {
        add("format", (o.format as u8).to_string());
    }
    if !o.external.is_empty() {
        add("external", format_string_slice(&o.external));
    }
    if o.packages != api::PackagesDefault {
        add("packages", (o.packages as u8).to_string());
    }
    if !o.alias.is_empty() {
        add("alias", format_string_map(&o.alias));
    }
    if let Some(ref mf) = o.main_fields {
        add("main_fields", format_string_slice(mf));
    }
    if let Some(ref cond) = o.conditions {
        add("conditions", format_string_slice(cond));
    }
    if !o.loader.is_empty() {
        add("loader", format_loader_map(&o.loader));
    }
    if let Some(ref exts) = o.resolve_extensions {
        add("resolve_extensions", format_string_slice(exts));
    }
    if !o.tsconfig.is_empty() {
        add("tsconfig", strconv::quote_str(&o.tsconfig));
    }
    if !o.tsconfig_raw.is_empty() {
        add("tsconfig_raw", strconv::quote(o.tsconfig_raw.as_bytes()));
    }
    if !o.out_extension.is_empty() {
        add("out_extension", format_string_map(&o.out_extension));
    }
    if !o.public_path.is_empty() {
        add("public_path", strconv::quote_str(&o.public_path));
    }
    if !o.inject.is_empty() {
        add("inject", format_string_slice(&o.inject));
    }
    if !o.banner.is_empty() {
        add("banner", format_shared_bytes_map(&o.banner));
    }
    if !o.footer.is_empty() {
        add("footer", format_shared_bytes_map(&o.footer));
    }
    if !o.node_paths.is_empty() {
        add("node_paths", format_string_slice(&o.node_paths));
    }
    if !o.entry_names.is_empty() {
        add("entry_names", strconv::quote_str(&o.entry_names));
    }
    if !o.chunk_names.is_empty() {
        add("chunk_names", strconv::quote_str(&o.chunk_names));
    }
    if !o.asset_names.is_empty() {
        add("asset_names", strconv::quote_str(&o.asset_names));
    }
    if !o.entry_points.is_empty() {
        add("entry_points", format_string_slice(&o.entry_points));
    }
    if !o.entry_points_advanced.is_empty() {
        add("entry_points_advanced", format_entry_points_advanced(&o.entry_points_advanced));
    }
    if let Some(ref stdin) = o.stdin {
        add(
            "stdin",
            format!(
                "{{contents:{},resolve_dir:{},sourcefile:{},loader:{}}}",
                strconv::quote(stdin.contents.as_bytes()),
                strconv::quote_str(&stdin.resolve_dir),
                strconv::quote_str(&stdin.sourcefile),
                stdin.loader as u16,
            ),
        );
    }
    if o.write {
        add("write", "true".to_string());
    }
    if o.allow_overwrite {
        add("allow_overwrite", "true".to_string());
    }
    if !o.plugins.is_empty() {
        let names: Vec<String> = o.plugins.iter().map(|p| p.name.clone()).collect();
        add("plugins", format_string_slice(&names));
    }
    parts.join(";")
}

fn format_transform_options(o: &api::TransformOptions) -> String {
    let mut parts = Vec::new();
    let mut add = |k: &str, v: String| parts.push(format!("{k}={v}"));
    if o.color != api::ColorIfTerminal {
        add("color", (o.color as u8).to_string());
    }
    if o.log_level != api::LogLevelSilent {
        add("log_level", (o.log_level as u8).to_string());
    }
    if o.log_style != api::LogStyleDefault {
        add("log_style", (o.log_style as u8).to_string());
    }
    if o.log_limit != 0 {
        add("log_limit", o.log_limit.to_string());
    }
    if !o.log_override.is_empty() {
        add("log_override", format_log_level_map(&o.log_override));
    }
    if o.abs_paths.0 != 0 {
        add("abs_paths", o.abs_paths.0.to_string());
    }
    if o.sourcemap != api::SourceMapNone {
        add("sourcemap", (o.sourcemap as u8).to_string());
    }
    if !o.source_root.is_empty() {
        add("source_root", strconv::quote_str(&o.source_root));
    }
    if o.sources_content != api::SourcesContentInclude {
        add("sources_content", (o.sources_content as u8).to_string());
    }
    if o.target != api::DefaultTarget {
        add("target", (o.target as u8).to_string());
    }
    if !o.engines.is_empty() {
        add("engines", format_engines(&o.engines));
    }
    if !o.supported.is_empty() {
        add("supported", format_bool_map(&o.supported));
    }
    if o.platform != api::PlatformDefault {
        add("platform", (o.platform as u8).to_string());
    }
    if o.format != api::FormatDefault {
        add("format", (o.format as u8).to_string());
    }
    if !o.global_name.is_empty() {
        add("global_name", strconv::quote_str(&o.global_name));
    }
    if !o.mangle_props.is_empty() {
        add("mangle_props", strconv::quote_str(&o.mangle_props));
    }
    if !o.reserve_props.is_empty() {
        add("reserve_props", strconv::quote_str(&o.reserve_props));
    }
    if o.mangle_quoted != api::MangleQuotedFalse {
        add("mangle_quoted", (o.mangle_quoted as u8).to_string());
    }
    if o.mangle_cache.is_some() {
        add("mangle_cache", "some".to_string());
    }
    if o.drop.0 != 0 {
        add("drop", o.drop.0.to_string());
    }
    if !o.drop_labels.is_empty() {
        add("drop_labels", format_string_slice(&o.drop_labels));
    }
    if o.minify_whitespace {
        add("minify_whitespace", "true".to_string());
    }
    if o.minify_identifiers {
        add("minify_identifiers", "true".to_string());
    }
    if o.minify_syntax {
        add("minify_syntax", "true".to_string());
    }
    if o.line_limit != 0 {
        add("line_limit", o.line_limit.to_string());
    }
    if o.charset != api::CharsetDefault {
        add("charset", (o.charset as u8).to_string());
    }
    if o.tree_shaking != api::TreeShakingDefault {
        add("tree_shaking", (o.tree_shaking as u8).to_string());
    }
    if o.ignore_annotations {
        add("ignore_annotations", "true".to_string());
    }
    if o.legal_comments != api::LegalCommentsDefault {
        add("legal_comments", (o.legal_comments as u8).to_string());
    }
    if o.jsx != api::JSXTransform {
        add("jsx", (o.jsx as u8).to_string());
    }
    if !o.jsx_factory.is_empty() {
        add("jsx_factory", strconv::quote_str(&o.jsx_factory));
    }
    if !o.jsx_fragment.is_empty() {
        add("jsx_fragment", strconv::quote_str(&o.jsx_fragment));
    }
    if !o.jsx_import_source.is_empty() {
        add("jsx_import_source", strconv::quote_str(&o.jsx_import_source));
    }
    if o.jsx_dev {
        add("jsx_dev", "true".to_string());
    }
    if o.jsx_side_effects {
        add("jsx_side_effects", "true".to_string());
    }
    if !o.tsconfig_raw.is_empty() {
        add("tsconfig_raw", strconv::quote(o.tsconfig_raw.as_bytes()));
    }
    if !o.banner.is_empty() {
        add("banner", strconv::quote(o.banner.as_bytes()));
    }
    if !o.footer.is_empty() {
        add("footer", strconv::quote(o.footer.as_bytes()));
    }
    if !o.define.is_empty() {
        add("define", format_string_map(&o.define));
    }
    if !o.pure.is_empty() {
        add("pure", format_string_slice(&o.pure));
    }
    if o.keep_names {
        add("keep_names", "true".to_string());
    }
    if !o.sourcefile.is_empty() {
        add("sourcefile", strconv::quote_str(&o.sourcefile));
    }
    if o.loader != api::LoaderNone {
        add("loader", (o.loader as u16).to_string());
    }
    parts.join(";")
}

fn format_serve_options(o: &api::ServeOptions) -> String {
    let mut parts = Vec::new();
    let mut add = |k: &str, v: String| parts.push(format!("{k}={v}"));
    if o.port != 0 {
        add("port", o.port.to_string());
    }
    if !o.host.is_empty() {
        add("host", strconv::quote_str(&o.host));
    }
    if !o.servedir.is_empty() {
        add("servedir", strconv::quote_str(&o.servedir));
    }
    if !o.keyfile.is_empty() {
        add("keyfile", strconv::quote_str(&o.keyfile));
    }
    if !o.certfile.is_empty() {
        add("certfile", strconv::quote_str(&o.certfile));
    }
    if !o.fallback.is_empty() {
        add("fallback", strconv::quote_str(&o.fallback));
    }
    if !o.cors.origin.is_empty() {
        add("cors_origin", format_string_slice(&o.cors.origin));
    }
    parts.join(";")
}

#[test]
fn golden_public_cli_parsers() {
    let mut build_count = 0usize;
    let mut transform_count = 0usize;
    let mut serve_count = 0usize;

    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        let ctx = format!("golden line {} ({})", i + 1, f[0]);
        match f[0] {
            "build_ext" => {
                let args = decode_args(f[1]);
                match cli::parse_build_options(&args) {
                    Ok(opts) => {
                        assert_eq!(f[2], "ok", "{ctx}: expected err, got ok for {args:?}");
                        assert_eq!(format_build_options(&opts), unhex_str(f[3]), "{ctx}: args={args:?}");
                    }
                    Err(err) => {
                        assert_eq!(f[2], "err", "{ctx}: expected ok, got err {err:?} for {args:?}");
                        assert_eq!(err, unhex_str(f[3]), "{ctx}: args={args:?}");
                    }
                }
                build_count += 1;
            }
            "transform_ext" => {
                let args = decode_args(f[1]);
                match cli::parse_transform_options(&args) {
                    Ok(opts) => {
                        assert_eq!(f[2], "ok", "{ctx}: expected err, got ok for {args:?}");
                        assert_eq!(format_transform_options(&opts), unhex_str(f[3]), "{ctx}: args={args:?}");
                    }
                    Err(err) => {
                        assert_eq!(f[2], "err", "{ctx}: expected ok, got err {err:?} for {args:?}");
                        assert_eq!(err, unhex_str(f[3]), "{ctx}: args={args:?}");
                    }
                }
                transform_count += 1;
            }
            "serve" => {
                let args = decode_args(f[1]);
                match cli::parse_serve_options(&args) {
                    Ok((opts, rem)) => {
                        assert_eq!(f[2], "ok", "{ctx}: expected err, got ok for {args:?}");
                        assert_eq!(format_serve_options(&opts), unhex_str(f[3]), "{ctx}: args={args:?}");
                        assert_eq!(rem, decode_args(f[4]), "{ctx}: remaining args for {args:?}");
                    }
                    Err(err) => {
                        assert_eq!(f[2], "err", "{ctx}: expected ok, got err {err:?} for {args:?}");
                        assert_eq!(err, unhex_str(f[3]), "{ctx}: args={args:?}");
                    }
                }
                serve_count += 1;
            }
            _ => {}
        }
    }

    assert!(build_count >= 500, "too few build_ext cases: {build_count}");
    assert!(transform_count >= 500, "too few transform_ext cases: {transform_count}");
    assert!(serve_count >= 400, "too few serve cases: {serve_count}");
}

// These transcripts include Unix file errors and a directory as stdin.
#[cfg(unix)]
mod execution;
