// Port of "pkg/cli/cli_impl.go" (lines 1-1197, 1427-1496, 1558-1594)
//
// This file implements the public CLI. It's deliberately implemented using
// esbuild's public "Build", "Transform", and "AnalyzeMetafile" APIs instead of
// using internal APIs so that any tests that cover the CLI also implicitly
// cover the public API as well.

use std::io::Write;
use std::sync::Arc;

use go_std::{strconv, strings as go_strings, SharedBytes};

use crate::cli_js_table::VALID_ENGINES;
use crate::seam;

// Note: internal/cli_helpers currently defines its own Loader enum until it is
// updated to depend on pkg/api. Both enums have identical variants.
fn convert_loader(loader: cli_helpers::Loader) -> api::Loader {
    match loader {
        cli_helpers::LoaderNone => api::LoaderNone,
        cli_helpers::LoaderBase64 => api::LoaderBase64,
        cli_helpers::LoaderBinary => api::LoaderBinary,
        cli_helpers::LoaderCopy => api::LoaderCopy,
        cli_helpers::LoaderCSS => api::LoaderCSS,
        cli_helpers::LoaderDataURL => api::LoaderDataURL,
        cli_helpers::LoaderDefault => api::LoaderDefault,
        cli_helpers::LoaderEmpty => api::LoaderEmpty,
        cli_helpers::LoaderFile => api::LoaderFile,
        cli_helpers::LoaderGlobalCSS => api::LoaderGlobalCSS,
        cli_helpers::LoaderJS => api::LoaderJS,
        cli_helpers::LoaderJSON => api::LoaderJSON,
        cli_helpers::LoaderJSX => api::LoaderJSX,
        cli_helpers::LoaderLocalCSS => api::LoaderLocalCSS,
        cli_helpers::LoaderText => api::LoaderText,
        cli_helpers::LoaderTS => api::LoaderTS,
        cli_helpers::LoaderTSX => api::LoaderTSX,
    }
}

pub(crate) fn new_build_options() -> api::BuildOptions {
    api::BuildOptions::default()
}

pub(crate) fn new_transform_options() -> api::TransformOptions {
    api::TransformOptions::default()
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ParseOptionsKind {
    /// This means we're parsing it for our own internal use
    KindInternal,

    /// This means the result is returned through a public API
    KindExternal,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub(crate) struct ParseOptionsExtras {
    pub(crate) watch: bool,
    pub(crate) watch_delay: isize,
    pub(crate) metafile: Option<String>,
    pub(crate) mangle_cache: Option<String>,
}

fn is_bool_flag(arg: &str, flag: &str) -> bool {
    if let Some(remainder) = arg.strip_prefix(flag) {
        return remainder.is_empty() || remainder.as_bytes()[0] == b'=';
    }
    false
}

fn parse_bool_flag(arg: &str, default_value: bool) -> Result<bool, cli_helpers::ErrorWithNote> {
    let Some(equals) = arg.find('=') else {
        return Ok(default_value);
    };
    let value = &arg[equals + 1..];
    match value {
        "false" => return Ok(false),
        "true" => return Ok(true),
        _ => {}
    }
    Err(cli_helpers::make_error_with_note(
        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
        "Valid values are \"true\" or \"false\".",
    ))
}

#[allow(clippy::cognitive_complexity)]
pub(crate) fn parse_options_impl(
    os_args: &[String],
    mut build_opts: Option<&mut api::BuildOptions>,
    mut transform_opts: Option<&mut api::TransformOptions>,
    kind: ParseOptionsKind,
) -> Result<ParseOptionsExtras, cli_helpers::ErrorWithNote> {
    let mut extras = ParseOptionsExtras::default();
    let mut has_bare_source_map_flag = false;

    // Parse the arguments now that we know what we're parsing
    for arg in os_args {
        let arg = arg.as_str();
        if is_bool_flag(arg, "--bundle") && build_opts.is_some() {
            let value = parse_bool_flag(arg, true)?;
            build_opts.as_deref_mut().unwrap().bundle = value;
        } else if is_bool_flag(arg, "--preserve-symlinks") && build_opts.is_some() {
            let value = parse_bool_flag(arg, true)?;
            build_opts.as_deref_mut().unwrap().preserve_symlinks = value;
        } else if is_bool_flag(arg, "--splitting") && build_opts.is_some() {
            let value = parse_bool_flag(arg, true)?;
            build_opts.as_deref_mut().unwrap().splitting = value;
        } else if is_bool_flag(arg, "--allow-overwrite") && build_opts.is_some() {
            let value = parse_bool_flag(arg, true)?;
            build_opts.as_deref_mut().unwrap().allow_overwrite = value;
        } else if is_bool_flag(arg, "--watch") && build_opts.is_some() {
            let value = parse_bool_flag(arg, true)?;
            extras.watch = value;
        } else if let Some(value) = arg.strip_prefix("--watch-delay=").filter(|_| build_opts.is_some()) {
            let Ok(delay) = value.parse::<isize>() else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                    "The watch delay must be an integer.",
                ));
            };
            extras.watch_delay = delay;
        } else if is_bool_flag(arg, "--minify") {
            let value = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.minify_syntax = value;
                build_opts.minify_whitespace = value;
                build_opts.minify_identifiers = value;
            } else {
                let transform_opts = transform_opts.as_deref_mut().unwrap();
                transform_opts.minify_syntax = value;
                transform_opts.minify_whitespace = value;
                transform_opts.minify_identifiers = value;
            }
        } else if is_bool_flag(arg, "--minify-syntax") {
            let value = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.minify_syntax = value;
            } else {
                transform_opts.as_deref_mut().unwrap().minify_syntax = value;
            }
        } else if is_bool_flag(arg, "--minify-whitespace") {
            let value = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.minify_whitespace = value;
            } else {
                transform_opts.as_deref_mut().unwrap().minify_whitespace = value;
            }
        } else if is_bool_flag(arg, "--minify-identifiers") {
            let value = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.minify_identifiers = value;
            } else {
                transform_opts.as_deref_mut().unwrap().minify_identifiers = value;
            }
        } else if is_bool_flag(arg, "--mangle-quoted") {
            let value = parse_bool_flag(arg, true)?;
            let mangle_quoted = if let Some(build_opts) = build_opts.as_deref_mut() {
                &mut build_opts.mangle_quoted
            } else {
                &mut transform_opts.as_deref_mut().unwrap().mangle_quoted
            };
            if value {
                *mangle_quoted = api::MangleQuotedTrue;
            } else {
                *mangle_quoted = api::MangleQuotedFalse;
            }
        } else if let Some(value) = arg.strip_prefix("--mangle-props=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.mangle_props = value.to_string();
            } else {
                transform_opts.as_deref_mut().unwrap().mangle_props = value.to_string();
            }
        } else if let Some(value) = arg.strip_prefix("--reserve-props=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.reserve_props = value.to_string();
            } else {
                transform_opts.as_deref_mut().unwrap().reserve_props = value.to_string();
            }
        } else if let Some(value) = arg
            .strip_prefix("--mangle-cache=")
            .filter(|_| build_opts.is_some() && kind == ParseOptionsKind::KindInternal)
        {
            extras.mangle_cache = Some(value.to_string());
        } else if let Some(value) = arg.strip_prefix("--drop:") {
            match value {
                "console" => {
                    if let Some(build_opts) = build_opts.as_deref_mut() {
                        build_opts.drop |= api::DROP_CONSOLE;
                    } else {
                        transform_opts.as_deref_mut().unwrap().drop |= api::DROP_CONSOLE;
                    }
                }
                "debugger" => {
                    if let Some(build_opts) = build_opts.as_deref_mut() {
                        build_opts.drop |= api::DROP_DEBUGGER;
                    } else {
                        transform_opts.as_deref_mut().unwrap().drop |= api::DROP_DEBUGGER;
                    }
                }
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "Valid values are \"console\" or \"debugger\".",
                    ));
                }
            }
        } else if let Some(value) = arg.strip_prefix("--drop-labels=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.drop_labels = split_with_empty_check(value, ",");
            } else {
                transform_opts.as_deref_mut().unwrap().drop_labels = split_with_empty_check(value, ",");
            }
        } else if let Some(value) = arg.strip_prefix("--legal-comments=") {
            let legal_comments = match value {
                "none" => api::LegalCommentsNone,
                "inline" => api::LegalCommentsInline,
                "eof" => api::LegalCommentsEndOfFile,
                "linked" => api::LegalCommentsLinked,
                "external" => api::LegalCommentsExternal,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "Valid values are \"none\", \"inline\", \"eof\", \"linked\", or \"external\".",
                    ));
                }
            };
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.legal_comments = legal_comments;
            } else {
                transform_opts.as_deref_mut().unwrap().legal_comments = legal_comments;
            }
        } else if let Some(name) = arg.strip_prefix("--charset=") {
            let value = if let Some(build_opts) = build_opts.as_deref_mut() {
                &mut build_opts.charset
            } else {
                &mut transform_opts.as_deref_mut().unwrap().charset
            };
            match name {
                "ascii" => *value = api::CharsetASCII,
                "utf8" => *value = api::CharsetUTF8,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(name), strconv::quote_str(arg)),
                        "Valid values are \"ascii\" or \"utf8\".",
                    ));
                }
            }
        } else if is_bool_flag(arg, "--tree-shaking") {
            let value = parse_bool_flag(arg, true)?;
            let tree_shaking = if let Some(build_opts) = build_opts.as_deref_mut() {
                &mut build_opts.tree_shaking
            } else {
                &mut transform_opts.as_deref_mut().unwrap().tree_shaking
            };
            if value {
                *tree_shaking = api::TreeShakingTrue;
            } else {
                *tree_shaking = api::TreeShakingFalse;
            }
        } else if is_bool_flag(arg, "--ignore-annotations") {
            let value = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.ignore_annotations = value;
            } else {
                transform_opts.as_deref_mut().unwrap().ignore_annotations = value;
            }
        } else if is_bool_flag(arg, "--keep-names") {
            let value = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.keep_names = value;
            } else {
                transform_opts.as_deref_mut().unwrap().keep_names = value;
            }
        } else if arg == "--sourcemap" {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.sourcemap = api::SourceMapLinked;
            } else {
                transform_opts.as_deref_mut().unwrap().sourcemap = api::SourceMapInline;
            }
            has_bare_source_map_flag = true;
        } else if let Some(value) = arg.strip_prefix("--sourcemap=") {
            let sourcemap = match value {
                "linked" => api::SourceMapLinked,
                "inline" => api::SourceMapInline,
                "external" => api::SourceMapExternal,
                "both" => api::SourceMapInlineAndExternal,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "Valid values are \"linked\", \"inline\", \"external\", or \"both\".",
                    ));
                }
            };
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.sourcemap = sourcemap;
            } else {
                transform_opts.as_deref_mut().unwrap().sourcemap = sourcemap;
            }
            has_bare_source_map_flag = false;
        } else if let Some(source_root) = arg.strip_prefix("--source-root=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.source_root = source_root.to_string();
            } else {
                transform_opts.as_deref_mut().unwrap().source_root = source_root.to_string();
            }
        } else if is_bool_flag(arg, "--sources-content") {
            let value = parse_bool_flag(arg, true)?;
            let sources_content = if let Some(build_opts) = build_opts.as_deref_mut() {
                &mut build_opts.sources_content
            } else {
                &mut transform_opts.as_deref_mut().unwrap().sources_content
            };
            if value {
                *sources_content = api::SourcesContentInclude;
            } else {
                *sources_content = api::SourcesContentExclude;
            }
        } else if let Some(sourcefile) = arg.strip_prefix("--sourcefile=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.stdin.get_or_insert_with(api::StdinOptions::default).sourcefile = sourcefile.to_string();
            } else {
                transform_opts.as_deref_mut().unwrap().sourcefile = sourcefile.to_string();
            }
        } else if let Some(value) = arg.strip_prefix("--resolve-extensions=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().resolve_extensions = Some(split_with_empty_check(value, ","));
        } else if let Some(value) = arg.strip_prefix("--main-fields=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().main_fields = Some(split_with_empty_check(value, ","));
        } else if let Some(value) = arg.strip_prefix("--conditions=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().conditions = Some(split_with_empty_check(value, ","));
        } else if let Some(value) = arg.strip_prefix("--public-path=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().public_path = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--global-name=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.global_name = value.to_string();
            } else {
                transform_opts.as_deref_mut().unwrap().global_name = value.to_string();
            }
        } else if arg == "--metafile" && build_opts.is_some() && kind == ParseOptionsKind::KindExternal {
            build_opts.as_deref_mut().unwrap().metafile = true;
        } else if let Some(value) =
            arg.strip_prefix("--metafile=").filter(|_| build_opts.is_some() && kind == ParseOptionsKind::KindInternal)
        {
            build_opts.as_deref_mut().unwrap().metafile = true;
            extras.metafile = Some(value.to_string());
        } else if let Some(value) = arg.strip_prefix("--outfile=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().outfile = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--outdir=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().outdir = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--outbase=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().outbase = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--tsconfig=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().tsconfig = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--tsconfig-raw=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.tsconfig_raw = SharedBytes::from(value);
            } else {
                transform_opts.as_deref_mut().unwrap().tsconfig_raw = SharedBytes::from(value);
            }
        } else if let Some(value) = arg.strip_prefix("--entry-names=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().entry_names = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--chunk-names=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().chunk_names = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--asset-names=").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().asset_names = value.to_string();
        } else if let Some(value) = arg.strip_prefix("--define:") {
            let Some(equals) = value.find('=') else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Missing \"=\" in {}", strconv::quote_str(arg)),
                    "You need to use \"=\" to specify both the original value and the replacement value. \
                    For example, \"--define:DEBUG=true\" replaces \"DEBUG\" with \"true\".",
                ));
            };
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.define.insert(value[..equals].to_string(), value[equals + 1..].to_string());
            } else {
                transform_opts
                    .as_deref_mut()
                    .unwrap()
                    .define
                    .insert(value[..equals].to_string(), value[equals + 1..].to_string());
            }
        } else if let Some(value) = arg.strip_prefix("--log-override:") {
            let Some(equals) = value.find('=') else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Missing \"=\" in {}", strconv::quote_str(arg)),
                    "You need to use \"=\" to specify both the message name and the log level. \
                    For example, \"--log-override:css-syntax-error=error\" turns all \"css-syntax-error\" log messages into errors.",
                ));
            };
            let log_level = parse_log_level(&value[equals + 1..], arg)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.log_override.insert(value[..equals].to_string(), log_level);
            } else {
                transform_opts.as_deref_mut().unwrap().log_override.insert(value[..equals].to_string(), log_level);
            }
        } else if let Some(raw_values) = arg.strip_prefix("--abs-paths=") {
            let values = split_with_empty_check(raw_values, ",");
            let mut abs_paths = api::AbsPaths::default();
            for value in values {
                match value.as_str() {
                    "code" => abs_paths |= api::CODE_ABS_PATH,
                    "log" => abs_paths |= api::LOG_ABS_PATH,
                    "metafile" => abs_paths |= api::METAFILE_ABS_PATH,
                    _ => {
                        return Err(cli_helpers::make_error_with_note(
                            format!("Invalid value {} in {}", strconv::quote_str(&value), strconv::quote_str(arg)),
                            "Valid values are \"code\", \"log\", or \"metafile\".",
                        ));
                    }
                }
            }
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.abs_paths = abs_paths;
            } else {
                transform_opts.as_deref_mut().unwrap().abs_paths = abs_paths;
            }
        } else if let Some(value) = arg.strip_prefix("--supported:") {
            let Some(equals) = value.find('=') else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Missing \"=\" in {}", strconv::quote_str(arg)),
                    "You need to use \"=\" to specify both the name of the feature and whether it is supported or not. \
                    For example, \"--supported:arrow=false\" marks arrow functions as unsupported.",
                ));
            };
            let is_supported = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.supported.insert(value[..equals].to_string(), is_supported);
            } else {
                transform_opts.as_deref_mut().unwrap().supported.insert(value[..equals].to_string(), is_supported);
            }
        } else if let Some(value) = arg.strip_prefix("--pure:") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.pure.push(value.to_string());
            } else {
                transform_opts.as_deref_mut().unwrap().pure.push(value.to_string());
            }
        } else if let Some(value) = arg.strip_prefix("--loader:").filter(|_| build_opts.is_some()) {
            let Some(equals) = value.find('=') else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Missing \"=\" in {}", strconv::quote_str(arg)),
                    "You need to specify the file extension that the loader applies to. \
                    For example, \"--loader:.js=jsx\" applies the \"jsx\" loader to files with the \".js\" extension.",
                ));
            };
            let (ext, text) = (&value[..equals], &value[equals + 1..]);
            let loader = convert_loader(cli_helpers::parse_loader(text)?);
            build_opts.as_deref_mut().unwrap().loader.insert(ext.to_string(), loader);
        } else if let Some(value) = arg.strip_prefix("--loader=") {
            let loader = convert_loader(cli_helpers::parse_loader(value)?);
            if loader == api::LoaderFile || loader == api::LoaderCopy {
                return Err(cli_helpers::make_error_with_note(
                    format!("{} is not supported when transforming stdin", strconv::quote_str(arg)),
                    format!(
                        "Using esbuild to transform stdin only generates one output file, so you cannot use the {} loader \
                        since that needs to generate two output files.",
                        strconv::quote_str(value),
                    ),
                ));
            }
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.stdin.get_or_insert_with(api::StdinOptions::default).loader = loader;
            } else {
                transform_opts.as_deref_mut().unwrap().loader = loader;
            }
        } else if let Some(value) = arg.strip_prefix("--target=") {
            let (target, engines) = parse_targets(&split_with_empty_check(value, ","), arg)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.target = target;
                build_opts.engines = engines;
            } else {
                let transform_opts = transform_opts.as_deref_mut().unwrap();
                transform_opts.target = target;
                transform_opts.engines = engines;
            }
        } else if let Some(value) = arg.strip_prefix("--out-extension:").filter(|_| build_opts.is_some()) {
            let Some(equals) = value.find('=') else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Missing \"=\" in {}", strconv::quote_str(arg)),
                    "You need to use either \"--out-extension:.js=...\" or \"--out-extension:.css=...\" \
                    to specify the file type that the output extension applies to .",
                ));
            };
            build_opts
                .as_deref_mut()
                .unwrap()
                .out_extension
                .insert(value[..equals].to_string(), value[equals + 1..].to_string());
        } else if let Some(value) = arg.strip_prefix("--platform=") {
            let platform = match value {
                "browser" => api::PlatformBrowser,
                "node" => api::PlatformNode,
                "neutral" => api::PlatformNeutral,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "Valid values are \"browser\", \"node\", or \"neutral\".",
                    ));
                }
            };
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.platform = platform;
            } else {
                transform_opts.as_deref_mut().unwrap().platform = platform;
            }
        } else if let Some(value) = arg.strip_prefix("--format=") {
            let format = match value {
                "iife" => api::FormatIIFE,
                "cjs" => api::FormatCommonJS,
                "esm" => api::FormatESModule,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "Valid values are \"iife\", \"cjs\", or \"esm\".",
                    ));
                }
            };
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.format = format;
            } else {
                transform_opts.as_deref_mut().unwrap().format = format;
            }
        } else if let Some(value) = arg.strip_prefix("--packages=").filter(|_| build_opts.is_some()) {
            let packages = match value {
                "bundle" => api::PackagesBundle,
                "external" => api::PackagesExternal,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "Valid values are \"bundle\" or \"external\".",
                    ));
                }
            };
            build_opts.as_deref_mut().unwrap().packages = packages;
        } else if let Some(value) = arg.strip_prefix("--external:").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().external.push(value.to_string());
        } else if let Some(value) = arg.strip_prefix("--inject:").filter(|_| build_opts.is_some()) {
            build_opts.as_deref_mut().unwrap().inject.push(value.to_string());
        } else if let Some(value) = arg.strip_prefix("--alias:").filter(|_| build_opts.is_some()) {
            let Some(equals) = value.find('=') else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Missing \"=\" in {}", strconv::quote_str(arg)),
                    "You need to use \"=\" to specify both the original package name and the replacement package name. \
                    For example, \"--alias:old=new\" replaces package \"old\" with package \"new\".",
                ));
            };
            build_opts
                .as_deref_mut()
                .unwrap()
                .alias
                .insert(value[..equals].to_string(), value[equals + 1..].to_string());
        } else if let Some(value) = arg.strip_prefix("--jsx=") {
            let mode = match value {
                "transform" => api::JSXTransform,
                "preserve" => api::JSXPreserve,
                "automatic" => api::JSXAutomatic,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "Valid values are \"transform\", \"automatic\", or \"preserve\".",
                    ));
                }
            };
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.jsx = mode;
            } else {
                transform_opts.as_deref_mut().unwrap().jsx = mode;
            }
        } else if let Some(value) = arg.strip_prefix("--jsx-factory=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.jsx_factory = value.to_string();
            } else {
                transform_opts.as_deref_mut().unwrap().jsx_factory = value.to_string();
            }
        } else if let Some(value) = arg.strip_prefix("--jsx-fragment=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.jsx_fragment = value.to_string();
            } else {
                transform_opts.as_deref_mut().unwrap().jsx_fragment = value.to_string();
            }
        } else if let Some(value) = arg.strip_prefix("--jsx-import-source=") {
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.jsx_import_source = value.to_string();
            } else {
                transform_opts.as_deref_mut().unwrap().jsx_import_source = value.to_string();
            }
        } else if is_bool_flag(arg, "--jsx-dev") {
            let value = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.jsx_dev = value;
            } else {
                transform_opts.as_deref_mut().unwrap().jsx_dev = value;
            }
        } else if is_bool_flag(arg, "--jsx-side-effects") {
            let value = parse_bool_flag(arg, true)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.jsx_side_effects = value;
            } else {
                transform_opts.as_deref_mut().unwrap().jsx_side_effects = value;
            }
        } else if let Some(value) = arg.strip_prefix("--banner=").filter(|_| transform_opts.is_some()) {
            transform_opts.as_deref_mut().unwrap().banner = SharedBytes::from(value);
        } else if let Some(value) = arg.strip_prefix("--footer=").filter(|_| transform_opts.is_some()) {
            transform_opts.as_deref_mut().unwrap().footer = SharedBytes::from(value);
        } else if let Some(value) = arg.strip_prefix("--banner:").filter(|_| build_opts.is_some()) {
            let Some(equals) = value.find('=') else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Missing \"=\" in {}", strconv::quote_str(arg)),
                    "You need to use either \"--banner:js=...\" or \"--banner:css=...\" to specify the language that the banner applies to.",
                ));
            };
            build_opts
                .as_deref_mut()
                .unwrap()
                .banner
                .insert(value[..equals].to_string(), SharedBytes::from(&value[equals + 1..]));
        } else if let Some(value) = arg.strip_prefix("--footer:").filter(|_| build_opts.is_some()) {
            let Some(equals) = value.find('=') else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Missing \"=\" in {}", strconv::quote_str(arg)),
                    "You need to use either \"--footer:js=...\" or \"--footer:css=...\" to specify the language that the footer applies to.",
                ));
            };
            build_opts
                .as_deref_mut()
                .unwrap()
                .footer
                .insert(value[..equals].to_string(), SharedBytes::from(&value[equals + 1..]));
        } else if let Some(value) = arg.strip_prefix("--log-limit=") {
            let limit = match value.parse::<isize>() {
                Ok(limit) if limit >= 0 => limit,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "The log limit must be a non-negative integer.",
                    ));
                }
            };
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.log_limit = limit;
            } else {
                transform_opts.as_deref_mut().unwrap().log_limit = limit;
            }
        } else if let Some(value) = arg.strip_prefix("--line-limit=") {
            let limit = match value.parse::<isize>() {
                Ok(limit) if limit >= 0 => limit,
                _ => {
                    return Err(cli_helpers::make_error_with_note(
                        format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
                        "The line limit must be a non-negative integer.",
                    ));
                }
            };
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.line_limit = limit;
            } else {
                transform_opts.as_deref_mut().unwrap().line_limit = limit;
            }
        } else if is_bool_flag(arg, "--color") {
            // Make sure this stays in sync with "PrintErrorToStderr"
            let value = parse_bool_flag(arg, true)?;
            let color = if let Some(build_opts) = build_opts.as_deref_mut() {
                &mut build_opts.color
            } else {
                &mut transform_opts.as_deref_mut().unwrap().color
            };
            if value {
                *color = api::ColorAlways;
            } else {
                *color = api::ColorNever;
            }
        } else if let Some(value) = arg.strip_prefix("--log-level=") {
            // Make sure this stays in sync with "PrintErrorToStderr"
            let log_level = parse_log_level(value, arg)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.log_level = log_level;
            } else {
                transform_opts.as_deref_mut().unwrap().log_level = log_level;
            }
        } else if let Some(value) = arg.strip_prefix("--log-style=") {
            // Make sure this stays in sync with "PrintErrorToStderr"
            let log_style = parse_log_style(value, arg)?;
            if let Some(build_opts) = build_opts.as_deref_mut() {
                build_opts.log_style = log_style;
            } else {
                transform_opts.as_deref_mut().unwrap().log_style = log_style;
            }
        } else if arg.starts_with("'--") {
            return Err(cli_helpers::make_error_with_note(
                format!("Unexpected single quote character before flag: {arg}"),
                "This typically happens when attempting to use single quotes to quote arguments with a shell that doesn't recognize single quotes. \
                Try using double quote characters to quote arguments instead.",
            ));
        } else if !arg.starts_with('-') && build_opts.is_some() {
            let build_opts = build_opts.as_deref_mut().unwrap();
            if let Some(equals) = arg.find('=') {
                build_opts.entry_points_advanced.push(api::EntryPoint {
                    output_path: arg[..equals].to_string(),
                    input_path: arg[equals + 1..].to_string(),
                });
            } else {
                build_opts.entry_points.push(arg.to_string());
            }
        } else {
            let is_bare = |name: &str| {
                matches!(
                    name,
                    "allow-overwrite"
                        | "bundle"
                        | "ignore-annotations"
                        | "jsx-dev"
                        | "jsx-side-effects"
                        | "keep-names"
                        | "minify-identifiers"
                        | "minify-syntax"
                        | "minify-whitespace"
                        | "minify"
                        | "preserve-symlinks"
                        | "sourcemap"
                        | "splitting"
                        | "watch"
                )
            };

            let is_equals = |name: &str| {
                matches!(
                    name,
                    "abs-paths"
                        | "allow-overwrite"
                        | "asset-names"
                        | "banner"
                        | "bundle"
                        | "certfile"
                        | "charset"
                        | "chunk-names"
                        | "color"
                        | "conditions"
                        | "cors-origin"
                        | "drop-labels"
                        | "entry-names"
                        | "footer"
                        | "format"
                        | "global-name"
                        | "ignore-annotations"
                        | "jsx-factory"
                        | "jsx-fragment"
                        | "jsx-import-source"
                        | "jsx"
                        | "keep-names"
                        | "keyfile"
                        | "legal-comments"
                        | "loader"
                        | "log-level"
                        | "log-limit"
                        | "main-fields"
                        | "mangle-cache"
                        | "mangle-props"
                        | "mangle-quoted"
                        | "metafile"
                        | "minify-identifiers"
                        | "minify-syntax"
                        | "minify-whitespace"
                        | "minify"
                        | "outbase"
                        | "outdir"
                        | "outfile"
                        | "packages"
                        | "platform"
                        | "preserve-symlinks"
                        | "public-path"
                        | "reserve-props"
                        | "resolve-extensions"
                        | "serve-fallback"
                        | "serve"
                        | "servedir"
                        | "source-root"
                        | "sourcefile"
                        | "sourcemap"
                        | "sources-content"
                        | "splitting"
                        | "target"
                        | "tree-shaking"
                        | "tsconfig-raw"
                        | "tsconfig"
                        | "watch"
                        | "watch-delay"
                )
            };

            let is_colon = |name: &str| {
                matches!(
                    name,
                    "alias"
                        | "banner"
                        | "define"
                        | "drop"
                        | "external"
                        | "footer"
                        | "inject"
                        | "loader"
                        | "log-override"
                        | "out-extension"
                        | "pure"
                        | "supported"
                )
            };

            let mut note = String::new();

            // Try to provide helpful hints when we can recognize the mistake
            if arg == "-o" {
                note = "Use \"--outfile=\" to configure the output file instead of \"-o\".".to_string();
            } else if arg == "-v" {
                note = "Use \"--log-level=verbose\" to generate verbose logs instead of \"-v\".".to_string();
            } else if arg.starts_with("--") {
                if let Some(i) = arg.find('=') {
                    if is_colon(&arg[2..i]) {
                        let fixed = format!("{}:{}", &arg[..i], &arg[i + 1..]);
                        note = format!(
                            "Use {} instead of {}. Flags that can be re-specified multiple times use \":\" instead of \"=\".",
                            strconv::quote_str(&fixed),
                            strconv::quote_str(arg),
                        );
                    }
                }

                if let Some(i) = arg.find(':') {
                    if is_equals(&arg[2..i]) {
                        let fixed = format!("{}={}", &arg[..i], &arg[i + 1..]);
                        note = format!(
                            "Use {} instead of {}. Flags that can only be specified once use \"=\" instead of \":\".",
                            strconv::quote_str(&fixed),
                            strconv::quote_str(arg),
                        );
                    }
                }
            } else if let Some(stripped) = arg.strip_prefix('-') {
                let mut is_valid = is_bare(stripped);
                let mut fix = format!("-{arg}");

                if let Some(i) = arg.find('=') {
                    if is_equals(&arg[1..i]) {
                        is_valid = true;
                    } else if is_colon(&arg[1..i]) {
                        is_valid = true;
                        fix = format!("-{}:{}", &arg[..i], &arg[i + 1..]);
                    } else if let Some(j) = arg.find(':') {
                        if is_colon(&arg[1..j]) {
                            is_valid = true;
                        } else if is_equals(&arg[1..j]) {
                            is_valid = true;
                            fix = format!("-{}={}", &arg[..j], &arg[j + 1..]);
                        }
                    }
                } else if let Some(j) = arg.find(':') {
                    if is_colon(&arg[1..j]) {
                        is_valid = true;
                    } else if is_equals(&arg[1..j]) {
                        is_valid = true;
                        fix = format!("-{}={}", &arg[..j], &arg[j + 1..]);
                    }
                }

                if is_valid {
                    note = format!(
                        "Use {} instead of {}. Flags are always specified with two dashes instead of one dash.",
                        strconv::quote_str(&fix),
                        strconv::quote_str(arg),
                    );
                }
            }

            if build_opts.is_some() {
                return Err(cli_helpers::make_error_with_note(
                    format!("Invalid build flag: {}", strconv::quote_str(arg)),
                    note,
                ));
            } else {
                return Err(cli_helpers::make_error_with_note(
                    format!("Invalid transform flag: {}", strconv::quote_str(arg)),
                    note,
                ));
            }
        }
    }

    // If we're building, the last source map flag is "--sourcemap", and there
    // is no output path, change the source map option to "inline" because we're
    // going to be writing to stdout which can only represent a single file.
    if let Some(build_opts) = build_opts {
        if has_bare_source_map_flag && build_opts.outfile.is_empty() && build_opts.outdir.is_empty() {
            build_opts.sourcemap = api::SourceMapInline;
        }
    }

    Ok(extras)
}

pub(crate) fn parse_targets(
    targets: &[String],
    arg: &str,
) -> Result<(api::Target, Vec<api::Engine>), cli_helpers::ErrorWithNote> {
    let mut target = api::DefaultTarget;
    let mut engines = Vec::new();

    'outer: for value in targets {
        let lower = go_strings::to_lower(value);
        let valid_target = match lower.as_str() {
            "esnext" => Some(api::ESNext),
            "es5" => Some(api::ES5),
            "es6" | "es2015" => Some(api::ES2015),
            "es2016" => Some(api::ES2016),
            "es2017" => Some(api::ES2017),
            "es2018" => Some(api::ES2018),
            "es2019" => Some(api::ES2019),
            "es2020" => Some(api::ES2020),
            "es2021" => Some(api::ES2021),
            "es2022" => Some(api::ES2022),
            "es2023" => Some(api::ES2023),
            "es2024" => Some(api::ES2024),
            "es2025" => Some(api::ES2025),
            "es2026" => Some(api::ES2026),
            _ => None,
        };
        if let Some(valid) = valid_target {
            target = valid;
            continue;
        }

        for &(engine, name) in VALID_ENGINES {
            if let Some(version) = value.strip_prefix(engine) {
                if version.is_empty() {
                    return Err(cli_helpers::make_error_with_note(
                        format!(
                            "Target {} is missing a version number in {}",
                            strconv::quote_str(value),
                            strconv::quote_str(arg),
                        ),
                        "",
                    ));
                }
                engines.push(api::Engine { name, version: version.to_string() });
                continue 'outer;
            }
        }

        let mut engine_names = Vec::with_capacity(VALID_ENGINES.len() + 1);
        engine_names.push("\"esN\"".to_string());
        for &(key, _) in VALID_ENGINES {
            engine_names.push(strconv::quote_str(&format!("{key}N")));
        }
        engine_names.sort();
        return Err(cli_helpers::make_error_with_note(
            format!("Invalid target {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
            format!(
                "Valid values are {}, or {} where N is a version number.",
                engine_names[..engine_names.len() - 1].join(", "),
                engine_names[engine_names.len() - 1],
            ),
        ));
    }

    Ok((target, engines))
}

#[allow(dead_code)] // TODO: Called by runImpl/serveImpl once ported
pub(crate) fn is_arg_for_build(arg: &str) -> bool {
    !arg.starts_with('-') || arg == "--bundle"
}

#[allow(dead_code)] // TODO: Called by runImpl once ported
#[derive(Clone, Debug)]
pub(crate) enum RunOptions {
    Build(Box<api::BuildOptions>, ParseOptionsExtras),
    Transform(Box<api::TransformOptions>),
}

/// This returns either BuildOptions, TransformOptions, or an error
#[allow(dead_code)] // TODO: Called by runImpl once ported
pub(crate) fn parse_options_for_run(os_args: &[String]) -> Result<RunOptions, cli_helpers::ErrorWithNote> {
    // If there's an entry point or we're bundling, then we're building
    for arg in os_args {
        if is_arg_for_build(arg) {
            let mut options = new_build_options();

            // Apply defaults appropriate for the CLI
            options.log_limit = 6;
            options.log_level = api::LogLevelInfo;
            options.write = true;

            let extras = parse_options_impl(os_args, Some(&mut options), None, ParseOptionsKind::KindInternal)?;
            return Ok(RunOptions::Build(Box::new(options), extras));
        }
    }

    // Otherwise, we're transforming
    let mut options = new_transform_options();

    // Apply defaults appropriate for the CLI
    options.log_limit = 6;
    options.log_level = api::LogLevelInfo;

    parse_options_impl(os_args, None, Some(&mut options), ParseOptionsKind::KindInternal)?;
    if options.sourcemap != api::SourceMapNone && options.sourcemap != api::SourceMapInline {
        let source_map_mode = match options.sourcemap {
            api::SourceMapExternal => "external",
            api::SourceMapInlineAndExternal => "both",
            api::SourceMapLinked => "linked",
            _ => "",
        };
        return Err(cli_helpers::make_error_with_note(
            format!("Use \"--sourcemap\" instead of \"--sourcemap={source_map_mode}\" when transforming stdin"),
            format!(
                "Using esbuild to transform stdin only generates one output file. You cannot use the {} source map mode \
                since that needs to generate two output files.",
                strconv::quote_str(source_map_mode),
            ),
        ));
    }
    Ok(RunOptions::Transform(Box::new(options)))
}

fn split_with_empty_check(s: &str, sep: &str) -> Vec<String> {
    // Special-case the empty string to return [] instead of [""]
    if s.is_empty() {
        return Vec::new();
    }

    s.split(sep).map(str::to_string).collect()
}

#[allow(dead_code, clippy::enum_variant_names)] // TODO: Called by runImpl/serveImpl once ported
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum AnalyzeMode {
    AnalyzeDisabled,
    AnalyzeEnabled,
    AnalyzeVerbose,
}

#[allow(dead_code)] // TODO: Called by runImpl/serveImpl once ported
pub(crate) fn filter_analyze_flags(mut os_args: Vec<String>) -> (Vec<String>, AnalyzeMode) {
    if os_args.iter().any(|arg| is_arg_for_build(arg)) {
        let mut analyze = AnalyzeMode::AnalyzeDisabled;
        let mut end = 0;
        for i in 0..os_args.len() {
            match os_args[i].as_str() {
                "--analyze" => analyze = AnalyzeMode::AnalyzeEnabled,
                "--analyze=verbose" => analyze = AnalyzeMode::AnalyzeVerbose,
                _ => {
                    if end != i {
                        os_args.swap(end, i);
                    }
                    end += 1;
                }
            }
        }
        os_args.truncate(end);
        return (os_args, analyze);
    }
    (os_args, AnalyzeMode::AnalyzeDisabled)
}

/// Print metafile analysis after the build if it's enabled
#[allow(dead_code)] // TODO: Called by runImpl/serveImpl once ported
pub(crate) fn add_analyze_plugin(build_options: &mut api::BuildOptions, analyze: AnalyzeMode, os_args: &[String]) {
    let os_args = os_args.to_vec();
    build_options.plugins.push(api::Plugin {
        name: "PrintAnalysis".to_string(),
        setup: Arc::new(move |build: &mut api::PluginBuild<'_>| {
            let color = logger::output_options_for_args(&os_args).color;
            build.on_end(move |result: &mut api::BuildResult| {
                if !result.metafile.is_empty() {
                    let metafile = &result.metafile;
                    logger::print_text_with_color(logger::OsFile::Stderr, color, |colors| {
                        seam::api_analyze_metafile(
                            metafile,
                            api::AnalyzeMetafileOptions {
                                color: colors != logger::Colors::default(),
                                verbose: analyze == AnalyzeMode::AnalyzeVerbose,
                            },
                        )
                    });
                    let mut stderr = std::io::stderr().lock();
                    let _ = stderr.write_all(b"\n");
                    let _ = stderr.flush();
                }
                (api::OnEndResult::default(), None)
            });
        }),
    });

    // Always generate a metafile if we're analyzing, even if it won't be written out
    build_options.metafile = true;
}

// TODO: Port `runImpl` (lines 1198-1425) once the build/transform/context APIs
// in `pkg/api` are ported.

/// Port of Go's `net.SplitHostPort` (from Go's `net/ipsock.go`), preserving the
/// exact error strings returned by `parseServeOptionsImpl`.
fn go_split_host_port(hostport: &str) -> Result<(&str, &str), String> {
    const MISSING_PORT: &str = "missing port in address";
    const TOO_MANY_COLONS: &str = "too many colons in address";
    let addr_err = |addr: &str, why: &str| {
        if addr.is_empty() {
            why.to_string()
        } else {
            format!("address {addr}: {why}")
        }
    };

    let mut j = 0usize;
    let mut k = 0usize;

    // The port starts after the last colon.
    let Some(i) = hostport.rfind(':') else {
        return Err(addr_err(hostport, MISSING_PORT));
    };

    let host;
    if hostport.starts_with('[') {
        // Expect the first ']' just before the last ':'.
        let Some(end) = hostport.find(']') else {
            return Err(addr_err(hostport, "missing ']' in address"));
        };
        if end + 1 == hostport.len() {
            // There can't be a ':' behind the ']' now.
            return Err(addr_err(hostport, MISSING_PORT));
        } else if end + 1 == i {
            // The expected result.
        } else {
            // Either ']' isn't followed by a colon, or it is
            // followed by a colon that is not the last one.
            if hostport.as_bytes()[end + 1] == b':' {
                return Err(addr_err(hostport, TOO_MANY_COLONS));
            }
            return Err(addr_err(hostport, MISSING_PORT));
        }
        host = &hostport[1..end];
        j = 1;
        k = end + 1; // there can't be a '[' resp. ']' before these positions
    } else {
        host = &hostport[..i];
        if host.contains(':') {
            return Err(addr_err(hostport, TOO_MANY_COLONS));
        }
    }

    if hostport[j..].contains('[') {
        return Err(addr_err(hostport, "unexpected '[' in address"));
    }
    if hostport[k..].contains(']') {
        return Err(addr_err(hostport, "unexpected ']' in address"));
    }

    let port = &hostport[i + 1..];
    Ok((host, port))
}

/// Port of Go's `strconv.ParseInt(s, 10, 32)` (from Go's `strconv/atoi.go`),
/// preserving the exact `*strconv.NumError` messages (including syntax vs range
/// precedence) returned by `parseServeOptionsImpl`.
fn go_parse_int_base10_32(s: &str) -> Result<i64, String> {
    let num_err = |msg: &str| format!("strconv.ParseInt: parsing {}: {msg}", strconv::quote_str(s));
    if s.is_empty() {
        return Err(num_err("invalid syntax"));
    }

    // Pick off leading sign.
    let (neg, digits) = match s.as_bytes()[0] {
        b'+' => (false, &s[1..]),
        b'-' => (true, &s[1..]),
        _ => (false, s),
    };

    if digits.is_empty() {
        return Err(num_err("invalid syntax"));
    }

    const MAX_VAL: u64 = (1u64 << 32) - 1;
    const CUTOFF: u64 = u64::MAX / 10 + 1;

    let mut n: u64 = 0;
    let mut range_err = false;
    for &c in digits.as_bytes() {
        if !c.is_ascii_digit() {
            return Err(num_err("invalid syntax"));
        }
        let d = (c - b'0') as u64;
        if n >= CUTOFF {
            range_err = true;
            break;
        }
        n *= 10;
        let (n1, overflow) = n.overflowing_add(d);
        if overflow || n1 > MAX_VAL {
            range_err = true;
            break;
        }
        n = n1;
    }

    if range_err {
        return Err(num_err("value out of range"));
    }

    const INT_CUTOFF: u64 = 1u64 << 31;
    if !neg && n >= INT_CUTOFF {
        return Err(num_err("value out of range"));
    }
    if neg && n > INT_CUTOFF {
        return Err(num_err("value out of range"));
    }

    let val = n as i64;
    Ok(if neg { -val } else { val })
}

pub(crate) fn parse_serve_options_impl(os_args: &[String]) -> Result<(api::ServeOptions, Vec<String>), String> {
    let mut host = "";
    let mut port_text = "";
    let mut servedir = "";
    let mut keyfile = "";
    let mut certfile = "";
    let mut fallback = "";
    let mut cors_origin: Vec<String> = Vec::new();

    // Filter out server-specific flags
    let mut filtered_args = Vec::with_capacity(os_args.len());
    for arg in os_args {
        let arg = arg.as_str();
        if arg == "--serve" {
            // Just ignore this flag
        } else if let Some(value) = arg.strip_prefix("--serve=") {
            port_text = value;
        } else if let Some(value) = arg.strip_prefix("--servedir=") {
            servedir = value;
        } else if let Some(value) = arg.strip_prefix("--keyfile=") {
            keyfile = value;
        } else if let Some(value) = arg.strip_prefix("--certfile=") {
            certfile = value;
        } else if let Some(value) = arg.strip_prefix("--serve-fallback=") {
            fallback = value;
        } else if let Some(value) = arg.strip_prefix("--cors-origin=") {
            cors_origin = value.split(',').map(str::to_string).collect();
        } else {
            filtered_args.push(arg.to_string());
        }
    }

    // Specifying the host is optional
    if port_text.contains(':') {
        let (h, p) = go_split_host_port(port_text)?;
        host = h;
        port_text = p;
    }

    // Parse the port
    let mut port: i64 = 0;
    if !port_text.is_empty() {
        port = go_parse_int_base10_32(port_text)?;
        if !(0..=0xFFFF).contains(&port) {
            return Err(format!("Invalid port number: {port_text}"));
        }
        if port == 0 {
            // 0 is the default value in Go, which we interpret as "try to
            // pick port 8000". So Go uses -1 as the sentinel value instead.
            port = -1;
        }
    }

    Ok((
        api::ServeOptions {
            port: port as isize,
            host: host.to_string(),
            servedir: servedir.to_string(),
            keyfile: keyfile.to_string(),
            certfile: certfile.to_string(),
            fallback: fallback.to_string(),
            cors: api::CORSOptions { origin: cors_origin },
            on_request: None,
        },
        filtered_args,
    ))
}

// TODO: Port `serveImpl` (lines 1497-1556) once the context/serve APIs in
// `pkg/api` are ported.

pub(crate) fn parse_log_level(value: &str, arg: &str) -> Result<api::LogLevel, cli_helpers::ErrorWithNote> {
    match value {
        "verbose" => Ok(api::LogLevelVerbose),
        "debug" => Ok(api::LogLevelDebug),
        "info" => Ok(api::LogLevelInfo),
        "warning" => Ok(api::LogLevelWarning),
        "error" => Ok(api::LogLevelError),
        "silent" => Ok(api::LogLevelSilent),
        _ => Err(cli_helpers::make_error_with_note(
            format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
            "Valid values are \"verbose\", \"debug\", \"info\", \"warning\", \"error\", or \"silent\".",
        )),
    }
}

pub(crate) fn parse_log_style(value: &str, arg: &str) -> Result<api::LogStyle, cli_helpers::ErrorWithNote> {
    match value {
        "default" => Ok(api::LogStyleDefault),
        "clang" => Ok(api::LogStyleClang),
        "visualstudio" => Ok(api::LogStyleVisualStudio),
        _ => Err(cli_helpers::make_error_with_note(
            format!("Invalid value {} in {}", strconv::quote_str(value), strconv::quote_str(arg)),
            "Valid values are \"default\", \"clang\", or \"visualstudio\".",
        )),
    }
}
