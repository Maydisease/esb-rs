//! Checks internal pkg/cli functions ("parse_options_impl", "parse_options_for_run",
//! "filter_analyze_flags", "add_analyze_plugin", "parse_mangle_cache",
//! "print_mangle_cache") against golden data generated from Go's "pkg/cli".

use std::collections::HashMap;
use std::process::Command;
use std::sync::Arc;

use go_std::{strconv, SharedBytes};

use crate::cli_impl::{
    add_analyze_plugin, filter_analyze_flags, new_build_options, new_transform_options, parse_options_for_run,
    parse_options_impl, AnalyzeMode, ParseOptionsExtras, ParseOptionsKind, RunOptions,
};
use crate::mangle_cache::{parse_mangle_cache, print_mangle_cache};

const GOLDEN: &str = include_str!("../tests/golden/cli.tsv");
const MC_CHILD_VAR: &str = "ESBUILD_CLI_MC_CASE";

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

fn format_extras(e: &ParseOptionsExtras) -> String {
    let mut parts = Vec::new();
    if e.watch {
        parts.push("watch=true".to_string());
    }
    if e.watch_delay != 0 {
        parts.push(format!("watch_delay={}", e.watch_delay));
    }
    if let Some(ref m) = e.metafile {
        parts.push(format!("metafile={}", strconv::quote_str(m)));
    }
    if let Some(ref mc) = e.mangle_cache {
        parts.push(format!("mangle_cache={}", strconv::quote_str(mc)));
    }
    parts.join(";")
}

fn format_mangle_cache(res: Option<(api::MangleCache, Vec<Vec<u8>>)>) -> String {
    let Some((mc, order)) = res else {
        return "nil".to_string();
    };
    let mut keys: Vec<&Vec<u8>> = mc.keys().collect();
    keys.sort();
    let entries: Vec<String> = keys
        .iter()
        .map(|k| match &mc[*k] {
            Some(v) => format!("{}={}", strconv::quote(k), strconv::quote(v)),
            None => format!("{}=false", strconv::quote(k)),
        })
        .collect();
    let order: Vec<String> = order.iter().map(|v| strconv::quote(v)).collect();
    format!("{{{}}}|[{}]", entries.join(","), order.join(","))
}

struct ErrorMockFS {
    inner: Arc<dyn fs::FS>,
}

impl fs::FS for ErrorMockFS {
    fn read_directory(&self, path: &[u8]) -> Result<fs::DirEntries, fs::ReadError> {
        self.inner.read_directory(path)
    }

    fn read_file(&self, path: &[u8]) -> Result<SharedBytes, fs::ReadError> {
        if path.ends_with(b"/read-error.json") || path.ends_with(b"\\read-error.json") {
            return Err(fs::ReadError::both(fs::Error::Other(b"permission denied".to_vec())));
        }
        self.inner.read_file(path)
    }

    fn open_file(&self, path: &[u8]) -> Result<Box<dyn fs::OpenedFile>, fs::ReadError> {
        self.inner.open_file(path)
    }

    fn mod_key(&self, path: &[u8]) -> Result<fs::ModKey, fs::Error> {
        self.inner.mod_key(path)
    }

    fn is_abs(&self, path: &[u8]) -> bool {
        self.inner.is_abs(path)
    }

    fn abs(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.inner.abs(path)
    }

    fn dir(&self, path: &[u8]) -> Vec<u8> {
        self.inner.dir(path)
    }

    fn base(&self, path: &[u8]) -> Vec<u8> {
        self.inner.base(path)
    }

    fn ext(&self, path: &[u8]) -> Vec<u8> {
        self.inner.ext(path)
    }

    fn join(&self, parts: &[&[u8]]) -> Vec<u8> {
        self.inner.join(parts)
    }

    fn rel(&self, base: &[u8], target: &[u8]) -> Option<Vec<u8>> {
        self.inner.rel(base, target)
    }

    fn cwd(&self) -> &[u8] {
        self.inner.cwd()
    }

    fn eval_symlinks(&self, path: &[u8]) -> Option<Vec<u8>> {
        self.inner.eval_symlinks(path)
    }

    fn watch_data(&self) -> fs::WatchData {
        self.inner.watch_data()
    }

    fn kind(&self, dir: &[u8], base: &[u8]) -> (Vec<u8>, fs::EntryKind) {
        self.inner.kind(dir, base)
    }
}

fn run_mc_parse_case(line: &str) -> String {
    let f: Vec<&str> = line.split('\t').collect();
    let os_args = decode_args(f[1]);
    let mock_kind = if f[2] == "1" { fs::MockWindows } else { fs::MockUnix };
    let cwd = unhex(f[3]);
    let path = unhex(f[4]);
    let present = f[5] == "1";
    let contents = unhex(f[6]);

    let mut files = HashMap::new();
    if present {
        files.insert(path.clone(), SharedBytes::from(contents));
    }
    let mock = ErrorMockFS { inner: fs::mock_fs(files, mock_kind, &cwd) };
    let res = parse_mangle_cache(&os_args, &mock, &path);
    format_mangle_cache(res)
}

#[test]
fn golden_internal_cli() {
    let mut impl_count = 0usize;
    let mut run_count = 0usize;
    let mut analyze_count = 0usize;
    let mut mc_print_count = 0usize;

    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        let ctx = format!("golden line {} ({})", i + 1, f[0]);
        match f[0] {
            "impl" => {
                let is_build = f[1] == "b";
                let kind = if f[2] == "ext" { ParseOptionsKind::KindExternal } else { ParseOptionsKind::KindInternal };
                let args = decode_args(f[3]);
                if is_build {
                    let mut opts = new_build_options();
                    match parse_options_impl(&args, Some(&mut opts), None, kind) {
                        Ok(extras) => {
                            assert_eq!(f[4], "ok", "{ctx}: expected err, got ok for {args:?}");
                            assert_eq!(format_build_options(&opts), unhex_str(f[5]), "{ctx}: opts for {args:?}");
                            assert_eq!(format_extras(&extras), unhex_str(f[6]), "{ctx}: extras for {args:?}");
                        }
                        Err(err) => {
                            assert_eq!(f[4], "err", "{ctx}: expected ok, got err {err:?} for {args:?}");
                            assert_eq!(err.text, unhex_str(f[5]), "{ctx}: err.text for {args:?}");
                            assert_eq!(err.note, unhex_str(f[6]), "{ctx}: err.note for {args:?}");
                        }
                    }
                } else {
                    let mut opts = new_transform_options();
                    match parse_options_impl(&args, None, Some(&mut opts), kind) {
                        Ok(extras) => {
                            assert_eq!(f[4], "ok", "{ctx}: expected err, got ok for {args:?}");
                            assert_eq!(format_transform_options(&opts), unhex_str(f[5]), "{ctx}: opts for {args:?}");
                            assert_eq!(format_extras(&extras), unhex_str(f[6]), "{ctx}: extras for {args:?}");
                        }
                        Err(err) => {
                            assert_eq!(f[4], "err", "{ctx}: expected ok, got err {err:?} for {args:?}");
                            assert_eq!(err.text, unhex_str(f[5]), "{ctx}: err.text for {args:?}");
                            assert_eq!(err.note, unhex_str(f[6]), "{ctx}: err.note for {args:?}");
                        }
                    }
                }
                impl_count += 1;
            }
            "run" => {
                let args = decode_args(f[1]);
                match parse_options_for_run(&args) {
                    Ok(RunOptions::Build(opts, extras)) => {
                        assert_eq!(f[2], "build", "{ctx}: args={args:?}");
                        assert_eq!(format_build_options(&opts), unhex_str(f[3]), "{ctx}: build opts for {args:?}");
                        assert_eq!(format_extras(&extras), unhex_str(f[4]), "{ctx}: extras for {args:?}");
                    }
                    Ok(RunOptions::Transform(opts)) => {
                        assert_eq!(f[2], "transform", "{ctx}: args={args:?}");
                        assert_eq!(
                            format_transform_options(&opts),
                            unhex_str(f[3]),
                            "{ctx}: transform opts for {args:?}"
                        );
                        assert_eq!("", unhex_str(f[4]), "{ctx}: extras for {args:?}");
                    }
                    Err(err) => {
                        assert_eq!(f[2], "err", "{ctx}: expected ok, got err {err:?} for {args:?}");
                        assert_eq!(err.text, unhex_str(f[3]), "{ctx}: err.text for {args:?}");
                        assert_eq!(err.note, unhex_str(f[4]), "{ctx}: err.note for {args:?}");
                    }
                }
                run_count += 1;
            }
            "analyze" => {
                let args = decode_args(f[1]);
                let (filtered, mode) = filter_analyze_flags(args.clone());
                assert_eq!(mode as u8, f[2].parse::<u8>().unwrap(), "{ctx}: mode for {args:?}");
                assert_eq!(filtered, decode_args(f[3]), "{ctx}: filtered for {args:?}");
                analyze_count += 1;
            }
            "mc_print" => {
                let mut mc: api::MangleCache = HashMap::new();
                if !f[1].is_empty() {
                    for entry in f[1].split(',') {
                        let parts: Vec<&str> = entry.split(':').collect();
                        let k = unhex(parts[0]);
                        let v = if parts[1] == "f" { None } else { Some(unhex(parts[2])) };
                        mc.insert(k, v);
                    }
                }
                // The names aren't necessarily UTF-8
                let orig_order: Vec<Vec<u8>> = match f[2].split_once(':') {
                    Some((count, rest)) => {
                        let order: Vec<Vec<u8>> = rest.split(',').map(unhex).collect();
                        assert_eq!(order.len(), count.parse::<usize>().unwrap());
                        order
                    }
                    None => Vec::new(),
                };
                let ascii_only = f[3] == "1";
                let got = print_mangle_cache(&mc, &orig_order, ascii_only);
                assert_eq!(got, unhex(f[4]), "{ctx}: print_mangle_cache mismatch");
                mc_print_count += 1;
            }
            _ => {}
        }
    }

    assert!(impl_count >= 1000, "too few impl cases: {impl_count}");
    assert!(run_count >= 400, "too few run cases: {run_count}");
    assert!(analyze_count >= 10, "too few analyze cases: {analyze_count}");
    assert!(mc_print_count >= 160, "too few mc_print cases: {mc_print_count}");
}

#[test]
fn mc_parse_child() {
    if let Ok(line) = std::env::var(MC_CHILD_VAR) {
        println!("RESULT:{}", run_mc_parse_case(&line));
    }
}

#[test]
fn golden_mangle_cache_parse_stderr() {
    let exe = std::env::current_exe().unwrap();
    let mut count = 0usize;

    for (i, line) in GOLDEN.lines().enumerate() {
        if !line.starts_with("mc_parse\t") {
            continue;
        }
        let ctx = format!("golden line {} (mc_parse)", i + 1);
        let f: Vec<&str> = line.split('\t').collect();
        let expected_res = unhex_str(f[7]);
        let expected_stderr = unhex(f[8]);

        let output = Command::new(&exe)
            .args(["--exact", "golden_tests::mc_parse_child", "--nocapture"])
            .env(MC_CHILD_VAR, line)
            .output()
            .unwrap();
        assert!(output.status.success(), "{ctx}: child failed: {output:?}");

        let stdout = String::from_utf8(output.stdout).unwrap();
        let got_res = stdout
            .lines()
            .find_map(|l| l.strip_prefix("RESULT:"))
            .unwrap_or_else(|| panic!("{ctx}: missing RESULT in stdout: {stdout:?}"));
        assert_eq!(got_res, expected_res, "{ctx}: parsed mangle cache mismatch");
        assert_eq!(
            output.stderr,
            expected_stderr,
            "{ctx}: stderr mismatch\ngot:\n{}\nexpected:\n{}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&expected_stderr),
        );
        count += 1;
    }

    assert!(count >= 30, "too few mc_parse cases: {count}");
}

#[test]
fn test_add_analyze_plugin() {
    let mut opts = new_build_options();
    assert!(!opts.metafile);
    assert!(opts.plugins.is_empty());

    add_analyze_plugin(&mut opts, AnalyzeMode::AnalyzeVerbose, &["--color=false".to_string()]);
    assert!(opts.metafile);
    assert_eq!(opts.plugins.len(), 1);
    assert_eq!(opts.plugins[0].name, "PrintAnalysis");
}

#[test]
fn golden_request_log() {
    let mut cases = 0;
    for line in GOLDEN.lines().filter(|l| l.starts_with("request\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let colors = if f[1] == "true" { logger::TERMINAL_COLORS } else { logger::Colors::default() };
        let args = api::ServeOnRequestArgs {
            remote_address: unhex_str(f[2]),
            method: unhex_str(f[3]),
            path: unhex_str(f[4]),
            status: f[5].parse().unwrap(),
            time_in_ms: f[6].parse().unwrap(),
        };
        let expected = unhex_str(f[7]);
        assert_eq!(crate::cli_impl::format_request(&args, colors), expected, "status {}", args.status);
        // Check both ranges independently. A redirect range that includes 299
        // would otherwise be masked by the success branch.
        if colors == logger::TERMINAL_COLORS {
            assert_eq!(crate::cli_impl::SUCCESS_STATUS.contains(&args.status), expected.contains(colors.green));
            assert_eq!(crate::cli_impl::REDIRECT_STATUS.contains(&args.status), expected.contains(colors.yellow));
        }
        cases += 1;
    }
    assert_eq!(cases, 32);
}

#[test]
fn transform_streams() {
    // Also replay the successful transform rows directly, without modifying
    // any of the test runner's streams.
    let mut cases = 0;
    for line in GOLDEN.lines().filter(|l| l.starts_with("exec\trun\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let args = decode_args(f[2]);
        if f[5] == "0" && matches!(parse_options_for_run(&args), Ok(RunOptions::Transform(_))) {
            let input = unhex(f[4]);
            let mut output = Vec::new();
            let code = crate::cli_impl::run_impl_with_io(&args, vec![], &mut input.as_slice(), &mut output);
            assert_eq!(code, 0);
            assert_eq!(output, unhex(f[6]));
            cases += 1;
        }
    }
    assert!(cases >= 5);
}
