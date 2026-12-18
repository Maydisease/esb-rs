//! Ultra-fast, zero-copy WebAssembly transform kernel for browsers.
//!
//! Bypasses WASI, CLI flag parsing, MockFS, bundler, linker, and RPC
//! serialization to invoke `js_parser -> renamer -> js_printer -> sourcemap`
//! (and `css_parser -> css_printer` for CSS) directly on persistent reusable
//! WASM linear-memory buffers.
//!
//! Supports modular Cargo feature builds (`js`, `css`, or both) so browsers can
//! load a sub-800 KB `esbuild-js.wasm` (>15x smaller than Go `esbuild.wasm`)
//! and lazy-load a tiny ~250 KB `esbuild-css.wasm` only when CSS is transformed.

use std::cell::RefCell;
use std::collections::HashMap as StdHashMap;
#[cfg(feature = "js")]
use std::sync::Arc;

use arena::Arena;
use ast::SymbolMap;
#[cfg(feature = "js")]
use go_std::FxHashMap;
use go_std::SharedBytes;
#[cfg(feature = "js")]
use js_ast::{Stmt, S};

/// Loader selection (bits 0..=2 of `flags`).
pub const LOADER_MASK: u32 = 0b111;
pub const LOADER_JS: u32 = 0;
pub const LOADER_JSX: u32 = 1;
pub const LOADER_TS: u32 = 2;
pub const LOADER_TSX: u32 = 3;
pub const LOADER_CSS: u32 = 4;

/// Minification flags (bits 3..=5).
pub const FLAG_MINIFY_WHITESPACE: u32 = 1 << 3;
pub const FLAG_MINIFY_IDENTIFIERS: u32 = 1 << 4;
pub const FLAG_MINIFY_SYNTAX: u32 = 1 << 5;

/// Source map mode (bits 6..=7).
pub const SOURCEMAP_SHIFT: u32 = 6;
pub const SOURCEMAP_MASK: u32 = 0b11 << SOURCEMAP_SHIFT;
pub const SOURCEMAP_NONE: u32 = 0 << SOURCEMAP_SHIFT;
pub const SOURCEMAP_INLINE: u32 = 1 << SOURCEMAP_SHIFT;
pub const SOURCEMAP_EXTERNAL: u32 = 2 << SOURCEMAP_SHIFT;

/// JSX mode (bits 8..=9).
pub const JSX_SHIFT: u32 = 8;
pub const JSX_MASK: u32 = 0b11 << JSX_SHIFT;
pub const JSX_TRANSFORM: u32 = 0 << JSX_SHIFT;
pub const JSX_PRESERVE: u32 = 1 << JSX_SHIFT;
pub const JSX_AUTOMATIC: u32 = 2 << JSX_SHIFT;

/// Extra boolean flags (bits 10..=12).
pub const FLAG_JSX_DEV: u32 = 1 << 10;
/// Emit UTF-8 characters directly instead of escaping non-ASCII (matches `--charset=utf8`; default is ASCII like esbuild).
pub const FLAG_CHARSET_UTF8: u32 = 1 << 11;
pub const FLAG_KEEP_NAMES: u32 = 1 << 12;

/// Legacy ES target version (bits 13..=15) used when no `T<target>` entry is present in config.
pub const TARGET_SHIFT: u32 = 13;
pub const TARGET_MASK: u32 = 0b111 << TARGET_SHIFT;
pub const TARGET_ESNEXT: u32 = 0 << TARGET_SHIFT;
pub const TARGET_ES2022: u32 = 1 << TARGET_SHIFT;
pub const TARGET_ES2020: u32 = 2 << TARGET_SHIFT;
pub const TARGET_ES2018: u32 = 3 << TARGET_SHIFT;
pub const TARGET_ES2017: u32 = 4 << TARGET_SHIFT;
pub const TARGET_ES2015: u32 = 5 << TARGET_SHIFT;

/// Output module format (bits 16..=17).
pub const FORMAT_SHIFT: u32 = 16;
pub const FORMAT_MASK: u32 = 0b11 << FORMAT_SHIFT;
pub const FORMAT_PRESERVE: u32 = 0 << FORMAT_SHIFT;
pub const FORMAT_ESM: u32 = 1 << FORMAT_SHIFT;
pub const FORMAT_CJS: u32 = 2 << FORMAT_SHIFT;
pub const FORMAT_IIFE: u32 = 3 << FORMAT_SHIFT;

pub struct TransformOutput {
    pub code: Vec<u8>,
    pub map: Vec<u8>,
    pub error: Vec<u8>,
    pub ok: bool,
}

#[derive(Default)]
struct ScratchState {
    input: Vec<u8>,
    sourcefile: Vec<u8>,
    config: Vec<u8>,
    code: Vec<u8>,
    map: Vec<u8>,
    error: Vec<u8>,
}

thread_local! {
    static STATE: RefCell<ScratchState> = RefCell::new(ScratchState::default());
}

#[derive(Default)]
struct ExtraConfig<'a> {
    targets: Vec<&'a str>,
    import_map: Vec<(&'a str, &'a str)>,
    #[cfg(feature = "js")]
    defines: Vec<(&'a str, &'a str)>,
    #[cfg(feature = "js")]
    jsx_factory: Option<&'a str>,
    #[cfg(feature = "js")]
    jsx_fragment: Option<&'a str>,
    #[cfg(feature = "js")]
    jsx_import_source: Option<&'a str>,
}

/// Parses a NUL-separated config buffer:
/// - `T<target>` (e.g. `Tchrome80`, `Tes2020`, `Tchrome80,firefox78`)
/// - `M<specifier>=<url>` (compile-time AST importMap rewrite; exact or trailing-`/` longest-prefix match)
/// - `D<key>=<value>` (e.g. `Dimport.meta.url="http://localhost:3000/app.tsx"`)
/// - `F<jsxFactory>`
/// - `G<jsxFragment>`
/// - `I<jsxImportSource>`
fn parse_extra_config(buf: &[u8]) -> ExtraConfig<'_> {
    let mut cfg = ExtraConfig::default();
    if buf.is_empty() {
        return cfg;
    }
    let Ok(text) = std::str::from_utf8(buf) else {
        return cfg;
    };
    for entry in text.split('\0') {
        if entry.is_empty() {
            continue;
        }
        let tag = entry.as_bytes()[0];
        let rest = &entry[1..];
        match tag {
            b'T' => {
                for t in rest.split(',') {
                    let t = t.trim();
                    if !t.is_empty() {
                        cfg.targets.push(t);
                    }
                }
            }
            b'M' => {
                if let Some(eq) = rest.find('=') {
                    let key = &rest[..eq];
                    let val = &rest[eq + 1..];
                    if !key.is_empty() && !val.is_empty() {
                        cfg.import_map.push((key, val));
                    }
                }
            }
            #[cfg(feature = "js")]
            b'D' => {
                if let Some(eq) = rest.find('=') {
                    cfg.defines.push((&rest[..eq], &rest[eq + 1..]));
                }
            }
            #[cfg(feature = "js")]
            b'F' if !rest.is_empty() => cfg.jsx_factory = Some(rest),
            #[cfg(feature = "js")]
            b'G' if !rest.is_empty() => cfg.jsx_fragment = Some(rest),
            #[cfg(feature = "js")]
            b'I' if !rest.is_empty() => cfg.jsx_import_source = Some(rest),
            _ => {}
        }
    }
    cfg
}

/// Rewrites module specifiers in `import_records` using WHATWG Import Map resolution rules:
/// 1. Exact match (`specifier == key`) wins over prefix matches.
/// 2. Trailing-slash prefix match (`key.ends_with('/') && specifier.starts_with(key)`),
///    where the longest matching prefix wins, replaces the prefix with `value`.
///
/// Only rewrites module/at-rule imports (never CSS `url(...)` asset paths) and never touches
/// ordinary JS string literals or comments.
#[cfg(any(feature = "js", feature = "css"))]
fn rewrite_import_records(records: &mut [ast::ImportRecord], import_map: &[(&str, &str)]) {
    if import_map.is_empty() || records.is_empty() {
        return;
    }
    for record in records.iter_mut() {
        if record.kind == ast::ImportURL {
            continue;
        }
        let Ok(spec) = std::str::from_utf8(&record.path.text) else {
            continue;
        };
        let mut exact: Option<&str> = None;
        let mut best_prefix: Option<(&str, &str)> = None;
        for &(key, val) in import_map {
            if spec == key {
                exact = Some(val);
                break;
            }
            if key.ends_with('/') && spec.starts_with(key) {
                match best_prefix {
                    Some((prev_k, _)) if key.len() <= prev_k.len() => {}
                    _ => best_prefix = Some((key, val)),
                }
            }
        }
        if let Some(target) = exact {
            record.path.text = target.as_bytes().to_vec();
        } else if let Some((prefix, target)) = best_prefix {
            let suffix = &spec[prefix.len()..];
            let mut out = Vec::with_capacity(target.len() + suffix.len());
            out.extend_from_slice(target.as_bytes());
            out.extend_from_slice(suffix.as_bytes());
            record.path.text = out;
        }
    }
}

fn parse_single_target(raw: &str) -> Option<(compat::Engine, compat::Semver)> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "esnext" {
        return None;
    }
    if lower == "es6" {
        return Some((compat::ES, compat::Semver { parts: vec![2015], ..Default::default() }));
    }
    let prefixes: &[(&str, compat::Engine)] = &[
        ("chrome", compat::Chrome),
        ("firefox", compat::Firefox),
        ("safari", compat::Safari),
        ("edge", compat::Edge),
        ("opera", compat::Opera),
        ("node", compat::Node),
        ("deno", compat::Deno),
        ("hermes", compat::Hermes),
        ("rhino", compat::Rhino),
        ("ios", compat::IOS),
        ("ie", compat::IE),
        ("es", compat::ES),
    ];
    for &(prefix, engine) in prefixes {
        if let Some(ver) = lower.strip_prefix(prefix) {
            if ver.is_empty() {
                return None;
            }
            let (nums, pre_release) = match ver.find('-') {
                Some(i) => (&ver[..i], ver[i..].to_string()),
                None => (ver, String::new()),
            };
            let mut parts = Vec::new();
            for p in nums.split('.') {
                let n = p.parse::<isize>().ok()?;
                parts.push(n);
            }
            if parts.is_empty() {
                return None;
            }
            return Some((engine, compat::Semver { parts, pre_release }));
        }
    }
    None
}

fn build_constraints(target_bits: u32, extra_targets: &[&str]) -> StdHashMap<compat::Engine, compat::Semver> {
    let mut constraints = StdHashMap::new();
    if !extra_targets.is_empty() {
        for &t in extra_targets {
            if let Some((engine, ver)) = parse_single_target(t) {
                constraints.insert(engine, ver);
            }
        }
        return constraints;
    }
    let year = match target_bits {
        TARGET_ESNEXT => return constraints,
        TARGET_ES2022 => 2022,
        TARGET_ES2020 => 2020,
        TARGET_ES2018 => 2018,
        TARGET_ES2017 => 2017,
        TARGET_ES2015 => 2015,
        _ => return constraints,
    };
    constraints.insert(compat::ES, compat::Semver { parts: vec![year], ..Default::default() });
    constraints
}

#[cfg(feature = "js")]
fn build_defines<'a>(
    alloc: arena::Alloc<'a>,
    log: &logger::Log,
    pairs: &[(&str, &str)],
) -> Arc<config::ProcessedDefines<'a>> {
    if pairs.is_empty() {
        return config::process_defines(&[]);
    }
    let mut defines_array: Vec<config::DefineData<'a>> = Vec::with_capacity(pairs.len());
    for &(key, value) in pairs {
        let key_source = logger::Source {
            key_path: logger::Path { text: b"(define name)".to_vec(), ..Default::default() },
            pretty_paths: logger::PrettyPaths { abs: "(define name)".into(), rel: "(define name)".into() },
            contents: SharedBytes::from(key.as_bytes()),
            ..Default::default()
        };
        let (raw_parts, ok) = js_parser::parse_global_name(log.clone(), &key_source);
        if !ok {
            continue;
        }
        let key_parts: Vec<String> = raw_parts
            .into_iter()
            .map(|p| String::from_utf8(p).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
            .collect();
        let (define_expr, _inject_expr) = js_parser::parse_define_expr(alloc, value.as_bytes());
        if define_expr.constant.is_some() || !define_expr.parts.is_empty() {
            let entry = config::DefineData {
                key_parts: key_parts.clone(),
                define_expr: Some(Arc::new(define_expr)),
                ..Default::default()
            };
            if let Some(slot) = defines_array.iter_mut().find(|d| d.key_parts == key_parts) {
                *slot = entry;
            } else {
                defines_array.push(entry);
            }
        }
    }
    config::process_defines(&defines_array)
}

#[cfg(feature = "js")]
fn merge_adjacent_local_stmts<'a>(alloc: arena::Alloc<'a>, stmts: &mut arena::Vec<'a, Stmt<'a>>) {
    if stmts.len() <= 1 {
        return;
    }
    let mut end = 1;
    for i in 1..stmts.len() {
        let (before, after) = stmts.split_at_mut(i);
        if let (S::SLocal(before_local), S::SLocal(after_local)) = (&mut before[end - 1].data, &mut after[0].data) {
            if before_local.kind == after_local.kind && before_local.is_export == after_local.is_export {
                before_local.decls.append(alloc, &mut after_local.decls);
                continue;
            }
        }
        stmts.swap(end, i);
        end += 1;
    }
    stmts.truncate(end);
}

/// Lightweight error formatter that avoids linking CLI/Clang/VisualStudio/ANSI terminal
/// formatters from `esbuild_logger` into the browser WASM binary (~25 KB saved).
fn format_log_errors(log: logger::Log) -> Vec<u8> {
    let msgs = log.done();
    let mut err = Vec::new();
    for msg in msgs {
        if msg.kind == logger::Error {
            if let Some(loc) = &msg.data.location {
                err.extend_from_slice(loc.file.rel.as_bytes());
                err.push(b':');
                err.extend_from_slice(loc.line.to_string().as_bytes());
                err.push(b':');
                err.extend_from_slice(loc.column.to_string().as_bytes());
                err.extend_from_slice(b": ERROR: ");
            } else {
                err.extend_from_slice(b"ERROR: ");
            }
            err.extend_from_slice(msg.data.text.as_bytes());
            err.push(b'\n');
        }
    }
    err
}

fn build_sourcemap_json(
    chunk: &sourcemap::Chunk,
    sourcefile: &str,
    source_contents: &[u8],
    ascii_only: bool,
) -> Vec<u8> {
    let sm_source = if sourcefile.is_empty() { b"<stdin>".as_slice() } else { sourcefile.as_bytes() };
    let quoted_source = helpers::quote_for_json(sm_source, ascii_only);
    let quoted_content = helpers::quote_for_json(source_contents, ascii_only);

    let mut sm = Vec::with_capacity(
        quoted_source.len() + quoted_content.len() + chunk.buffer.data.len() + chunk.quoted_names.len() * 12 + 128,
    );
    sm.extend_from_slice(b"{\n  \"version\": 3,\n  \"sources\": [");
    sm.extend_from_slice(&quoted_source);
    sm.extend_from_slice(b"],\n  \"sourcesContent\": [");
    sm.extend_from_slice(&quoted_content);
    sm.extend_from_slice(b"],\n  \"mappings\": \"");
    sm.extend_from_slice(&chunk.buffer.data);
    sm.extend_from_slice(b"\",\n  \"names\": [");
    for (i, qname) in chunk.quoted_names.iter().enumerate() {
        if i != 0 {
            sm.extend_from_slice(b", ");
        }
        sm.extend_from_slice(qname);
    }
    sm.extend_from_slice(b"]\n}\n");
    sm
}

/// Pure Rust single-file JS/JSX/TS/TSX/CSS transform entry point (legacy 3-arg form).
pub fn transform_bytes(input: &[u8], sourcefile: &str, flags: u32) -> TransformOutput {
    transform_bytes_ex(input, sourcefile, &[], flags)
}

/// Pure Rust single-file JS/JSX/TS/TSX/CSS transform entry point with extended config buffer.
pub fn transform_bytes_ex(input: &[u8], sourcefile: &str, config_buf: &[u8], flags: u32) -> TransformOutput {
    let loader = flags & LOADER_MASK;
    let minify_whitespace = (flags & FLAG_MINIFY_WHITESPACE) != 0;
    let minify_identifiers = (flags & FLAG_MINIFY_IDENTIFIERS) != 0;
    let minify_syntax = (flags & FLAG_MINIFY_SYNTAX) != 0;
    let sourcemap_mode = flags & SOURCEMAP_MASK;
    let ascii_only = (flags & FLAG_CHARSET_UTF8) == 0;

    let extra = parse_extra_config(config_buf);
    let constraints = build_constraints(flags & TARGET_MASK, &extra.targets);

    // Note: Source index 0 is reserved for esbuild's internal runtime (`runtime::SOURCE_INDEX`),
    // so user input uses index 1 to ensure parser heuristics (like `char_freq`) run identically.
    let display_name = if sourcefile.is_empty() { "<stdin>" } else { sourcefile };
    #[cfg(feature = "js")]
    let identifier_name = js_ast::ensure_valid_identifier(display_name);
    #[cfg(not(feature = "js"))]
    let identifier_name = String::new();

    let source = logger::Source {
        index: 1,
        key_path: logger::Path {
            text: display_name.as_bytes().to_vec(),
            namespace: if sourcefile.is_empty() { "stdin".into() } else { "file".into() },
            ..Default::default()
        },
        pretty_paths: logger::PrettyPaths { abs: display_name.into(), rel: display_name.into() },
        contents: SharedBytes::from(input),
        identifier_name,
    };

    let source_map = match sourcemap_mode {
        SOURCEMAP_INLINE => config::SourceMapInline,
        SOURCEMAP_EXTERNAL => config::SourceMapExternalWithoutComment,
        _ => config::SourceMapNone,
    };
    let want_sm = sourcemap_mode != SOURCEMAP_NONE;

    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, logger::Overrides::default());
    let arena = Arena::new();
    let alloc = arena.alloc();

    if loader == LOADER_CSS {
        #[cfg(not(feature = "css"))]
        {
            let _ = (
                minify_whitespace,
                minify_identifiers,
                minify_syntax,
                ascii_only,
                constraints,
                source,
                source_map,
                want_sm,
                log,
                alloc,
            );
            return TransformOutput {
                code: Vec::new(),
                map: Vec::new(),
                error: b"CSS loader not enabled in this WASM module (load esbuild-css.wasm)\n".to_vec(),
                ok: false,
            };
        }
        #[cfg(feature = "css")]
        {
            let unsupported_css = compat::unsupported_css_features(&constraints);
            let css_prefix_data = compat::css_prefix_data(&constraints);
            let cfg = config::Options {
                mode: config::ModePassThrough,
                unsupported_css_features: unsupported_css,
                css_prefix_data,
                minify_whitespace,
                minify_identifiers,
                minify_syntax,
                ascii_only,
                source_map,
                ..Default::default()
            };
            let parse_opts = css_parser::options_from_config(config::LoaderCSS, &cfg);
            let mut ast = css_parser::parse(alloc, &log, &source, parse_opts);
            if log.has_errors() {
                return TransformOutput { code: Vec::new(), map: Vec::new(), error: format_log_errors(log), ok: false };
            }
            rewrite_import_records(&mut ast.import_records, &extra.import_map);
            let symbols = SymbolMap { symbols_for_source: vec![Vec::new(), std::mem::take(&mut ast.symbols)] };
            let line_offset_tables = if want_sm {
                sourcemap::generate_line_offset_tables(&source.contents, ast.approximate_line_count)
            } else {
                Vec::new()
            };
            let mut printed = css_printer::print(
                &ast,
                &symbols,
                css_printer::Options {
                    line_offset_tables: &line_offset_tables,
                    unsupported_features: unsupported_css,
                    minify_whitespace,
                    ascii_only,
                    source_map,
                    add_source_mappings: want_sm,
                    ..Default::default()
                },
            );
            if minify_whitespace && !printed.css.is_empty() && !printed.css.ends_with(b"\n") {
                printed.css.push(b'\n');
            }
            let mut map_bytes = Vec::new();
            if want_sm {
                let sm = build_sourcemap_json(&printed.source_map_chunk, sourcefile, &source.contents, ascii_only);
                if sourcemap_mode == SOURCEMAP_INLINE {
                    if !printed.css.is_empty() && !printed.css.ends_with(b"\n") {
                        printed.css.push(b'\n');
                    }
                    let b64 = go_std::base64::std_encode_to_string(&sm);
                    printed.css.extend_from_slice(b"/*# sourceMappingURL=data:application/json;base64,");
                    printed.css.extend_from_slice(b64.as_bytes());
                    printed.css.extend_from_slice(b" */\n");
                } else {
                    map_bytes = sm;
                }
            }
            return TransformOutput { code: printed.css, map: map_bytes, error: Vec::new(), ok: true };
        }
    }

    #[cfg(not(feature = "js"))]
    {
        let _ = (
            minify_whitespace,
            minify_identifiers,
            minify_syntax,
            ascii_only,
            constraints,
            source,
            source_map,
            want_sm,
            log,
            alloc,
        );
        TransformOutput {
            code: Vec::new(),
            map: Vec::new(),
            error: b"JS/TS loader not enabled in this WASM module (load esbuild-js.wasm)\n".to_vec(),
            ok: false,
        }
    }

    #[cfg(feature = "js")]
    {
        let jsx_mode = flags & JSX_MASK;
        let jsx_dev = (flags & FLAG_JSX_DEV) != 0;
        let keep_names = (flags & FLAG_KEEP_NAMES) != 0;
        let output_format = match flags & FORMAT_MASK {
            FORMAT_ESM => config::FormatESModule,
            FORMAT_CJS => config::FormatCommonJS,
            FORMAT_IIFE => config::FormatIIFE,
            _ => config::FormatPreserve,
        };

        let is_ts = matches!(loader, LOADER_TS | LOADER_TSX);
        let is_jsx = matches!(loader, LOADER_JSX | LOADER_TSX);

        let defines = build_defines(alloc, &log, &extra.defines);
        let jsx_factory = match extra.jsx_factory {
            Some(f) => js_parser::parse_define_expr(alloc, f.as_bytes()).0,
            None => config::DefineExpr { parts: vec!["React".into(), "createElement".into()], ..Default::default() },
        };
        let jsx_fragment = match extra.jsx_fragment {
            Some(g) => js_parser::parse_define_expr(alloc, g.as_bytes()).0,
            None => config::DefineExpr { parts: vec!["React".into(), "Fragment".into()], ..Default::default() },
        };
        let jsx_import_source = match extra.jsx_import_source {
            Some(s) => s.to_string(),
            None if jsx_mode == JSX_AUTOMATIC => "react".into(),
            None => String::new(),
        };

        let mut cfg = config::Options {
            mode: config::ModePassThrough,
            output_format,
            unsupported_js_features: compat::unsupported_js_features(&constraints),
            minify_whitespace,
            minify_identifiers,
            minify_syntax,
            ascii_only,
            keep_names,
            defines: Some(defines),
            ts: config::TSOptions { parse: is_ts, ..Default::default() },
            jsx: config::JSXOptions {
                parse: is_jsx,
                preserve: jsx_mode == JSX_PRESERVE,
                automatic_runtime: jsx_mode == JSX_AUTOMATIC,
                development: jsx_dev,
                factory: jsx_factory,
                fragment: jsx_fragment,
                import_source: jsx_import_source,
                ..Default::default()
            },
            source_map,
            ..Default::default()
        };
        if is_jsx && jsx_mode == JSX_AUTOMATIC && extra.jsx_factory.is_none() {
            cfg.jsx.factory.parts.clear();
        }
        if is_jsx && jsx_mode == JSX_AUTOMATIC && extra.jsx_fragment.is_none() {
            cfg.jsx.fragment.parts.clear();
        }

        let parse_opts = js_parser::options_from_config(&cfg);
        let (mut ast, ok) = js_parser::parse(alloc, log.clone(), &source, parse_opts);

        if !ok || log.has_errors() {
            return TransformOutput { code: Vec::new(), map: Vec::new(), error: format_log_errors(log), ok: false };
        }

        // Compile-time AST importMap rewrite for zero-importmap Chrome 61+ / 80+ native ESM.
        rewrite_import_records(&mut ast.import_records, &extra.import_map);

        // Merge adjacent local statements when syntax minification is enabled (matches linker).
        if minify_syntax {
            for part in &mut ast.parts {
                merge_adjacent_local_stmts(alloc, &mut part.stmts);
            }
        }

        let mut symbols = SymbolMap { symbols_for_source: vec![Vec::new(), std::mem::take(&mut ast.symbols)] };

        // Preserve exported / script-level symbol names in ModePassThrough (matches linker_codegen_chunkjs.rs).
        {
            let mut has_import_or_export = false;
            for part in &ast.parts {
                for stmt in &part.stmts {
                    match &stmt.data {
                        S::SImport(_) => has_import_or_export = true,
                        S::SLocal(s) if s.is_export => {
                            js_ast::for_each_identifier_binding_in_decls(&s.decls, &mut |_, b| {
                                symbols.get_mut(b.r#ref).flags |= ast::MUST_NOT_BE_RENAMED;
                            });
                            has_import_or_export = true;
                        }
                        S::SFunction(s) if s.is_export => {
                            if let Some(name) = s.r#fn.name {
                                symbols.get_mut(name.r#ref).kind = ast::SymbolUnbound;
                            }
                            has_import_or_export = true;
                        }
                        S::SClass(s) if s.is_export => {
                            if let Some(name) = s.class.name {
                                symbols.get_mut(name.r#ref).kind = ast::SymbolUnbound;
                            }
                            has_import_or_export = true;
                        }
                        S::SExportClause(_) | S::SExportDefault(_) | S::SExportStar(_) | S::SExportFrom(_) => {
                            has_import_or_export = true;
                        }
                        _ => {}
                    }
                }
            }
            if !has_import_or_export {
                for member in ast.scopes[ast.module_scope].members.values() {
                    symbols.get_mut(member.r#ref).flags |= ast::MUST_NOT_BE_RENAMED;
                }
            }
        }

        ast::follow_all_symbols(&symbols);

        let reserved_names = renamer::compute_reserved_names(&[(&ast.scopes, ast.module_scope)], &symbols);
        let renamer_box: Box<dyn renamer::Renamer> = if minify_identifiers {
            let mut r = renamer::new_minify_renamer(&symbols, ast.nested_scope_slot_counts, reserved_names);
            let mut top_level_symbols = Vec::new();
            let stable = [0u32, 0u32];
            if ast.uses_exports_ref {
                r.accumulate_symbol_count(&mut top_level_symbols, ast.exports_ref, 1, &stable);
            }
            if ast.uses_module_ref {
                r.accumulate_symbol_count(&mut top_level_symbols, ast.module_ref, 1, &stable);
            }
            for part in &ast.parts {
                r.accumulate_symbol_use_counts(&mut top_level_symbols, &part.symbol_uses, &stable);
                for (&sym_ref, call_use) in &part.symbol_call_uses {
                    let flags = symbols.get(sym_ref).flags;
                    let mut count = call_use.call_count_estimate;
                    if (flags & (ast::IS_EMPTY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED)) == ast::IS_EMPTY_FUNCTION
                    {
                        continue;
                    } else if (flags & (ast::IS_IDENTITY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED))
                        == ast::IS_IDENTITY_FUNCTION
                    {
                        count = count.wrapping_sub(call_use.single_arg_non_spread_call_count_estimate);
                        if count == 0 {
                            continue;
                        }
                    }
                    r.accumulate_symbol_count(&mut top_level_symbols, sym_ref, count, &stable);
                }
                for declared in &part.declared_symbols {
                    r.accumulate_symbol_count(&mut top_level_symbols, declared.r#ref, 1, &stable);
                }
            }
            top_level_symbols.sort_by_key(renamer::StableSymbolCount::sort_key);
            r.allocate_top_level_symbol_slots(&top_level_symbols);
            let freq = ast.char_freq.as_deref().copied().unwrap_or_default();
            let minifier = ast::default_name_minifier_js().shuffle_by_char_freq(&freq);
            r.assign_names_by_frequency(&minifier);
            Box::new(r)
        } else {
            let mut r = renamer::new_number_renamer(&symbols, reserved_names);
            let module_scope = &ast.scopes[ast.module_scope];
            let mut top_level: Vec<ast::Ref> =
                module_scope.members.values().map(|m| m.r#ref).chain(module_scope.generated.iter().copied()).collect();
            top_level.sort_by_key(|r| r.inner_index);
            for sym_ref in top_level {
                r.add_top_level_symbol(sym_ref);
            }
            let mut nested = FxHashMap::default();
            nested.insert(1u32, (&ast.scopes, module_scope.children.as_slice()));
            r.assign_names_by_scope(&nested);
            Box::new(r)
        };

        let line_offset_tables = if want_sm {
            sourcemap::generate_line_offset_tables(&source.contents, ast.approximate_line_count)
        } else {
            Vec::new()
        };

        let print_opts = js_printer::Options {
            output_format,
            minify_whitespace,
            minify_identifiers,
            minify_syntax,
            ascii_only,
            unsupported_features: cfg.unsupported_js_features,
            source_map: cfg.source_map,
            add_source_mappings: want_sm,
            line_offset_tables: &line_offset_tables,
            ..Default::default()
        };

        let mut printed = js_printer::print(&ast, &symbols, renamer_box.as_ref(), print_opts);

        // Prepend hashbang if present.
        if !ast.hashbang.is_empty() {
            let mut prefixed = Vec::with_capacity(ast.hashbang.len() + 1 + printed.js.len());
            prefixed.extend_from_slice(ast.hashbang);
            prefixed.push(b'\n');
            prefixed.extend_from_slice(&printed.js);
            printed.js = prefixed;
        }

        // Ensure trailing newline for non-empty minified output (matches CLI stdout/bundle).
        if minify_whitespace && !printed.js.is_empty() && !printed.js.ends_with(b"\n") {
            printed.js.push(b'\n');
        }

        let mut map_bytes = Vec::new();
        if want_sm {
            let sm = build_sourcemap_json(&printed.source_map_chunk, sourcefile, &source.contents, ascii_only);
            if sourcemap_mode == SOURCEMAP_INLINE {
                if !printed.js.is_empty() && !printed.js.ends_with(b"\n") {
                    printed.js.push(b'\n');
                }
                let b64 = go_std::base64::std_encode_to_string(&sm);
                printed.js.extend_from_slice(b"//# sourceMappingURL=data:application/json;base64,");
                printed.js.extend_from_slice(b64.as_bytes());
                printed.js.push(b'\n');
            } else {
                map_bytes = sm;
            }
        }

        TransformOutput { code: printed.js, map: map_bytes, error: Vec::new(), ok: true }
    }
}

// ============================================================================
// Zero-copy C/WASM ABI (reuses persistent linear-memory buffers across calls)
// ============================================================================

#[no_mangle]
pub extern "C" fn prepare_input(len: usize) -> *mut u8 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.input.clear();
        s.input.resize(len, 0);
        s.input.as_mut_ptr()
    })
}

#[no_mangle]
pub extern "C" fn prepare_sourcefile(len: usize) -> *mut u8 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.sourcefile.clear();
        s.sourcefile.resize(len, 0);
        s.sourcefile.as_mut_ptr()
    })
}

#[no_mangle]
pub extern "C" fn prepare_config(len: usize) -> *mut u8 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.config.clear();
        s.config.resize(len, 0);
        s.config.as_mut_ptr()
    })
}

#[no_mangle]
pub extern "C" fn transform(input_len: usize, sourcefile_len: usize, flags: u32) -> i32 {
    transform_ex(input_len, sourcefile_len, 0, flags)
}

#[no_mangle]
pub extern "C" fn transform_ex(input_len: usize, sourcefile_len: usize, config_len: usize, flags: u32) -> i32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let input_len = input_len.min(s.input.len());
        let sf_len = sourcefile_len.min(s.sourcefile.len());
        let cfg_len = config_len.min(s.config.len());
        let sf = std::str::from_utf8(&s.sourcefile[..sf_len]).unwrap_or("");
        let out = transform_bytes_ex(&s.input[..input_len], sf, &s.config[..cfg_len], flags);
        s.code = out.code;
        s.map = out.map;
        s.error = out.error;
        if out.ok {
            0
        } else {
            1
        }
    })
}

#[no_mangle]
pub extern "C" fn result_ptr() -> *const u8 {
    STATE.with(|s| s.borrow().code.as_ptr())
}

#[no_mangle]
pub extern "C" fn result_len() -> usize {
    STATE.with(|s| s.borrow().code.len())
}

#[no_mangle]
pub extern "C" fn map_ptr() -> *const u8 {
    STATE.with(|s| s.borrow().map.as_ptr())
}

#[no_mangle]
pub extern "C" fn map_len() -> usize {
    STATE.with(|s| s.borrow().map.len())
}

#[no_mangle]
pub extern "C" fn error_ptr() -> *const u8 {
    STATE.with(|s| s.borrow().error.as_ptr())
}

#[no_mangle]
pub extern "C" fn error_len() -> usize {
    STATE.with(|s| s.borrow().error.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "js")]
    #[test]
    fn transform_tsx_classic_and_automatic() {
        let src = br#"
            interface Props { name: string; count?: number; }
            export const Hello = ({ name, count = 1 }: Props) => <div className="hi">{name}: {count}</div>;
        "#;
        let out = transform_bytes(src, "index.tsx", LOADER_TSX | JSX_TRANSFORM);
        assert!(out.ok, "err: {}", String::from_utf8_lossy(&out.error));
        let js = String::from_utf8(out.code).unwrap();
        assert!(js.contains("React.createElement"));
        assert!(!js.contains("interface Props"));

        let out_auto = transform_bytes(src, "index.tsx", LOADER_TSX | JSX_AUTOMATIC);
        assert!(out_auto.ok);
        let js_auto = String::from_utf8(out_auto.code).unwrap();
        assert!(js_auto.contains("jsx"));
    }

    #[cfg(feature = "js")]
    #[test]
    fn transform_js_minify_and_sourcemap() {
        let src = b"function hello(world) { const x = world + 1; return x * 2; }\nconsole.log(hello(41));\n";
        let out = transform_bytes(
            src,
            "app.js",
            LOADER_JS | FLAG_MINIFY_WHITESPACE | FLAG_MINIFY_IDENTIFIERS | FLAG_MINIFY_SYNTAX | SOURCEMAP_INLINE,
        );
        assert!(out.ok);
        let js = String::from_utf8(out.code).unwrap();
        assert!(js.contains("//# sourceMappingURL=data:application/json;base64,"));
    }

    #[cfg(feature = "js")]
    #[test]
    fn transform_tsx_chrome80_with_define_import_meta_url() {
        let src = br#"
            export const load = (x?: { a?: number }) => {
                let v = x?.a ?? 1;
                v ??= 2;
                return <><span>{v}</span><span>{import.meta.url}</span></>;
            };
        "#;
        let cfg = b"Tchrome80\0Dimport.meta.url=\"http://localhost:3000/pages/asset-discovery-api/index.tsx\"";
        let out = transform_bytes_ex(
            src,
            "/pages/asset-discovery-api/index.tsx",
            cfg,
            LOADER_TSX | FORMAT_ESM | JSX_TRANSFORM | SOURCEMAP_INLINE,
        );
        assert!(out.ok, "err: {}", String::from_utf8_lossy(&out.error));
        let js = String::from_utf8(out.code).unwrap();
        assert!(js.contains("React.createElement(React.Fragment"));
        assert!(js.contains("\"http://localhost:3000/pages/asset-discovery-api/index.tsx\""));
        assert!(!js.contains("??="), "logical assignment must be lowered for chrome80: {js}");
        assert!(js.contains("//# sourceMappingURL=data:application/json;base64,"));
    }

    #[cfg(feature = "css")]
    #[test]
    fn transform_css_nesting_chrome80() {
        let css = br#"
            .kpi-grid {
                display: grid;
                & .kpi-card {
                    inset: 0;
                    &:hover { color: red; }
                    &.tone-primary .kpi-val { color: blue; }
                }
            }
        "#;
        let out = transform_bytes_ex(css, "/pages/asset-discovery-api/index.css", b"Tchrome80", LOADER_CSS);
        assert!(out.ok, "err: {}", String::from_utf8_lossy(&out.error));
        let rendered = String::from_utf8(out.code).unwrap();
        assert!(rendered.contains(".kpi-grid .kpi-card"), "nesting must be lowered for chrome80: {rendered}");
        assert!(rendered.contains(".kpi-grid .kpi-card:hover"), "hover nesting must be lowered: {rendered}");
        assert!(rendered.contains("top: 0;"), "inset must be lowered for chrome80: {rendered}");
        assert!(!rendered.contains("& "), "no raw & nesting should remain: {rendered}");
    }

    #[cfg(feature = "js")]
    #[test]
    fn transform_js_compile_time_import_map_ast_rewrite() {
        let src = br#"
            import React, { useState } from "react";
            import { createRoot } from "react-dom/client";
            import { helper } from "pkg/sub/util.js";
            export { x } from "pkg/reexport.js";
            export const literal = "react";
            export const loadDyn = () => import("react");
            export class SecretBox {
                #secret = 42;
                read() { return this.#secret; }
            }
            export const App = () => {
                const [n] = useState(0);
                return <div>{n}{helper()}{String(Boolean(createRoot))}</div>;
            };
        "#;
        let cfg = concat!(
            "Tchrome80\0",
            "Mreact=/platform/dist/react.mjs?v=4\0",
            "Mreact-dom/client=/platform/dist/react.mjs?v=4\0",
            "Mpkg/=/cdn/pkg/\0",
            "Mpkg/sub/=/cdn/override-sub/\0",
            "M<runtime>=/platform/dist/runtime.mjs"
        );
        let out = transform_bytes_ex(src, "App.tsx", cfg.as_bytes(), LOADER_TSX | FORMAT_ESM | JSX_TRANSFORM);
        assert!(out.ok, "err: {}", String::from_utf8_lossy(&out.error));
        let js = String::from_utf8(out.code).unwrap();
        assert!(js.contains("from \"/platform/dist/react.mjs?v=4\""), "exact match failed: {js}");
        assert!(js.contains("from \"/cdn/override-sub/util.js\""), "longest prefix match failed: {js}");
        assert!(js.contains("from \"/cdn/pkg/reexport.js\""), "prefix match failed: {js}");
        assert!(js.contains("import(\"/platform/dist/react.mjs?v=4\")"), "dynamic import rewrite failed: {js}");
        assert!(js.contains("from \"/platform/dist/runtime.mjs\""), "<runtime> rewrite failed: {js}");
        assert!(js.contains("const literal = \"react\";"), "string literal must NOT be rewritten: {js}");
        assert!(!js.contains("from \"react\""), "bare react import should not remain: {js}");
        assert!(!js.contains("from \"<runtime>\""), "bare <runtime> import should not remain: {js}");
    }

    #[cfg(feature = "css")]
    #[test]
    fn transform_css_import_map_rewrites_at_import_only() {
        let css = br#"
            @import "theme/tokens.css";
            .hero { background: url("theme/bg.png"); }
        "#;
        let cfg = b"Tchrome80\0Mtheme/=/assets/theme/";
        let out = transform_bytes_ex(css, "app.css", cfg, LOADER_CSS);
        assert!(out.ok, "err: {}", String::from_utf8_lossy(&out.error));
        let rendered = String::from_utf8(out.code).unwrap();
        assert!(rendered.contains("@import \"/assets/theme/tokens.css\";"), "CSS @import rewrite failed: {rendered}");
        assert!(
            rendered.contains("url(\"theme/bg.png\")") || rendered.contains("url(theme/bg.png)"),
            "CSS url() must NOT be rewritten: {rendered}"
        );
    }
}
