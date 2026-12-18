//! Ultra-fast, zero-copy WebAssembly transform kernel for browsers.
//!
//! Bypasses WASI, CLI flag parsing, MockFS, bundler, linker, CSS, and RPC
//! serialization to invoke `js_parser -> renamer -> js_printer -> sourcemap`
//! directly on persistent reusable WASM linear-memory buffers.

use std::cell::RefCell;
use std::collections::HashMap as StdHashMap;

use arena::Arena;
use ast::SymbolMap;
use go_std::{FxHashMap, SharedBytes};
use js_ast::{Stmt, S};

/// Loader selection (bits 0..=2 of `flags`).
pub const LOADER_MASK: u32 = 0b111;
pub const LOADER_JS: u32 = 0;
pub const LOADER_JSX: u32 = 1;
pub const LOADER_TS: u32 = 2;
pub const LOADER_TSX: u32 = 3;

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

/// JS target version (bits 13..=15).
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
    code: Vec<u8>,
    map: Vec<u8>,
    error: Vec<u8>,
}

thread_local! {
    static STATE: RefCell<ScratchState> = RefCell::new(ScratchState::default());
}

fn unsupported_features_for_target(target_bits: u32) -> compat::JSFeature {
    let year = match target_bits {
        TARGET_ESNEXT => return compat::JSFeature(0),
        TARGET_ES2022 => 2022,
        TARGET_ES2020 => 2020,
        TARGET_ES2018 => 2018,
        TARGET_ES2017 => 2017,
        TARGET_ES2015 => 2015,
        _ => return compat::JSFeature(0),
    };
    let mut constraints = StdHashMap::with_capacity(1);
    constraints.insert(compat::ES, compat::Semver { parts: vec![year], ..Default::default() });
    compat::unsupported_js_features(&constraints)
}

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

/// Pure Rust single-file JS/JSX/TS/TSX transform entry point.
pub fn transform_bytes(input: &[u8], sourcefile: &str, flags: u32) -> TransformOutput {
    let loader = flags & LOADER_MASK;
    let is_ts = matches!(loader, LOADER_TS | LOADER_TSX);
    let is_jsx = matches!(loader, LOADER_JSX | LOADER_TSX);
    let minify_whitespace = (flags & FLAG_MINIFY_WHITESPACE) != 0;
    let minify_identifiers = (flags & FLAG_MINIFY_IDENTIFIERS) != 0;
    let minify_syntax = (flags & FLAG_MINIFY_SYNTAX) != 0;
    let sourcemap_mode = flags & SOURCEMAP_MASK;
    let jsx_mode = flags & JSX_MASK;
    let jsx_dev = (flags & FLAG_JSX_DEV) != 0;
    let ascii_only = (flags & FLAG_CHARSET_UTF8) == 0;
    let keep_names = (flags & FLAG_KEEP_NAMES) != 0;
    let output_format = match flags & FORMAT_MASK {
        FORMAT_ESM => config::FormatESModule,
        FORMAT_CJS => config::FormatCommonJS,
        FORMAT_IIFE => config::FormatIIFE,
        _ => config::FormatPreserve,
    };

    // Note: Source index 0 is reserved for esbuild's internal runtime (`runtime::SOURCE_INDEX`),
    // so user input uses index 1 to ensure parser heuristics (like `char_freq`) run identically.
    let display_name = if sourcefile.is_empty() { "<stdin>" } else { sourcefile };
    let source = logger::Source {
        index: 1,
        key_path: logger::Path {
            text: display_name.as_bytes().to_vec(),
            namespace: if sourcefile.is_empty() { "stdin".into() } else { "file".into() },
            ..Default::default()
        },
        pretty_paths: logger::PrettyPaths { abs: display_name.into(), rel: display_name.into() },
        contents: SharedBytes::from(input),
        identifier_name: js_ast::ensure_valid_identifier(display_name),
    };

    let mut cfg = config::Options {
        mode: config::ModePassThrough,
        output_format,
        unsupported_js_features: unsupported_features_for_target(flags & TARGET_MASK),
        minify_whitespace,
        minify_identifiers,
        minify_syntax,
        ascii_only,
        keep_names,
        defines: Some(config::process_defines(&[])),
        ts: config::TSOptions { parse: is_ts, ..Default::default() },
        jsx: config::JSXOptions {
            parse: is_jsx,
            preserve: jsx_mode == JSX_PRESERVE,
            automatic_runtime: jsx_mode == JSX_AUTOMATIC,
            development: jsx_dev,
            factory: config::DefineExpr { parts: vec!["React".into(), "createElement".into()], ..Default::default() },
            fragment: config::DefineExpr { parts: vec!["React".into(), "Fragment".into()], ..Default::default() },
            import_source: if jsx_mode == JSX_AUTOMATIC { "react".into() } else { String::new() },
            ..Default::default()
        },
        source_map: match sourcemap_mode {
            SOURCEMAP_INLINE => config::SourceMapInline,
            SOURCEMAP_EXTERNAL => config::SourceMapExternalWithoutComment,
            _ => config::SourceMapNone,
        },
        ..Default::default()
    };
    if is_jsx && jsx_mode == JSX_AUTOMATIC {
        cfg.jsx.factory.parts.clear();
        cfg.jsx.fragment.parts.clear();
    }

    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, logger::Overrides::default());
    let arena = Arena::new();
    let alloc = arena.alloc();
    let parse_opts = js_parser::options_from_config(&cfg);
    let (mut ast, ok) = js_parser::parse(alloc, log.clone(), &source, parse_opts);

    if !ok || log.has_errors() {
        let msgs = log.done();
        let mut err = Vec::new();
        let out_opts = logger::OutputOptions::default();
        for msg in msgs {
            if msg.kind == logger::Error {
                err.extend_from_slice(&msg.to_bytes(&out_opts, logger::TerminalInfo::default()));
            }
        }
        return TransformOutput { code: Vec::new(), map: Vec::new(), error: err, ok: false };
    }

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
                if (flags & (ast::IS_EMPTY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED)) == ast::IS_EMPTY_FUNCTION {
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

    let want_sm = sourcemap_mode != SOURCEMAP_NONE;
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
        let chunk = &printed.source_map_chunk;
        let sm_source = if sourcefile.is_empty() { b"<stdin>".as_slice() } else { sourcefile.as_bytes() };
        let quoted_source = helpers::quote_for_json(sm_source, ascii_only);
        let quoted_content = helpers::quote_for_json(&source.contents, ascii_only);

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
pub extern "C" fn transform(input_len: usize, sourcefile_len: usize, flags: u32) -> i32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let input_len = input_len.min(s.input.len());
        let sf_len = sourcefile_len.min(s.sourcefile.len());
        let sf = std::str::from_utf8(&s.sourcefile[..sf_len]).unwrap_or("");
        let out = transform_bytes(&s.input[..input_len], sf, flags);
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
}
