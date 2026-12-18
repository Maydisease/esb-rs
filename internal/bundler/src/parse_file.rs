//! Parsing, loading and resolving an individual input file in "internal/bundler/bundler.go".

use crate::*;
use config::Loader::*;
use go_std::FxHashMap as HashMap;
use go_std::{base64::std_encode_to_string, strconv::quote, utf8::to_string_like_go};
use graph::InputFileRepr;
use std::sync::Arc;

pub(super) fn parse_file(args: ParseArgs<'_, '_>) -> (ParseResult, config::InjectedFile) {
    // Note: Injected defines have already been processed. Dropping that
    // invariant field lets options_from_config borrow the per-file settings
    // for this call without tying them to the original option arena.
    let mut args = ParseArgs { options: config::Options { injected_defines: Vec::new(), ..args.options }, ..args };
    // Identifier name generation may use the name of the parent folder if the
    // file name starts with "index". However, this is problematic when the
    // parent folder includes the parent directory of what the developer
    // considers to be the root of the source tree. If that happens, strip the
    // parent folder to avoid including it in the generated name.
    let relative = args.fs.rel(args.options.abs_output_base.as_bytes(), &args.key_path.text);
    let mut path_for_identifier_name = args.key_path.text.as_slice();
    if let Some(mut path) = relative.as_deref() {
        loop {
            let next = path.strip_prefix(b"../").unwrap_or(path);
            let next = next.strip_prefix(b"..\\").unwrap_or(next);
            if path == next {
                break;
            }
            path = next;
        }
        path_for_identifier_name = path;
    }

    let mut source = logger::Source {
        index: args.source_index,
        identifier_name: js_ast::generate_non_unique_name_from_path(&to_string_like_go(path_for_identifier_name)),
        key_path: std::mem::take(&mut args.key_path),
        pretty_paths: args.pretty_paths.clone(),
        ..Default::default()
    };

    let (mut loader, abs_resolve_dir, plugin_name, plugin_data) = if let Some(stdin) = &args.options.stdin {
        // Special-case stdin
        source.contents = stdin.contents.clone();
        let loader = if stdin.loader == LoaderNone { LoaderJS } else { stdin.loader };
        (loader, stdin.abs_resolve_dir.as_bytes().to_vec(), String::new(), None)
    } else {
        let Some(result) = plugins::run_on_load_plugins(
            &args.options.plugins,
            args.fs,
            &args.caches.fs_cache,
            args.log,
            &mut source,
            args.import_source,
            args.import_path_range,
            args.plugin_data.take(),
            args.options.watch_mode,
            args.options.log_path_style,
        ) else {
            return (ParseResult::default(), config::InjectedFile { source, ..Default::default() });
        };
        (result.loader, result.abs_resolve_dir, result.plugin_name, result.plugin_data)
    };

    let path = to_string_like_go(&source.key_path.text);
    let (_, base, ext) = logger::platform_independent_path_dir_base_ext(&path);

    // The special "default" loader determines the loader from the file path
    if loader == LoaderDefault {
        loader = config::loader_from_file_extension(&args.options.extension_to_loader, &format!("{base}{ext}"));
    }

    // Reject unsupported import attributes when the loader isn't "copy" (since
    // "copy" is kind of like "external"). But only do this if this file was not
    // loaded by a plugin. Plugins are allowed to assign whatever semantics they
    // want to import attributes.
    if loader != LoaderCopy && plugin_name.is_empty() {
        for attr in source.key_path.import_attributes.decode_into_array() {
            // We currently only handle a few standardized types:
            let (error_text, error_range) = if attr.key != "type" {
                (
                    format!("Importing with the {} attribute is not supported", quote(attr.key.as_bytes())),
                    js_lexer::KeyRange,
                )
            } else if attr.value == "json" {
                loader = LoaderWithTypeJSON;
                continue;
            } else if attr.value == "bytes" {
                loader = LoaderBinary;
                continue;
            } else if attr.value == "text" {
                loader = LoaderText;
                continue;
            } else {
                (
                    format!("Importing with a type attribute of {} is not supported", quote(attr.value.as_bytes())),
                    js_lexer::ValueRange,
                )
            };

            // Everything else is an error
            let mut r = args.import_path_range;
            if let (Some(with), Some(import_source)) = (args.import_with, args.import_source) {
                if let Some(entry) = ast::find_assert_or_with_entry(&with.entries, &attr.key) {
                    r = js_lexer::range_of_import_assert_or_with(import_source, entry, error_range);
                }
            }
            let mut tracker = logger::make_line_column_tracker(args.import_source);
            args.log.add_error(Some(&mut tracker), r, error_text);
            return (ParseResult::default(), config::InjectedFile { source, ..Default::default() });
        }
    }

    if loader == LoaderEmpty {
        source.contents = Default::default();
    }

    let mut result = ParseResult {
        file: ScannerFile {
            input_file: graph::InputFile {
                source: Arc::new(source.clone()),
                loader,
                side_effects: std::mem::take(&mut args.side_effects),
                ..Default::default()
            },
            plugin_data,
            ..Default::default()
        },
        ..Default::default()
    };

    match loader {
        // Strip any UTF-8 BOM from the text. The graph retains the original
        // contents, but the injected file and lazy export see the new slice.
        LoaderText if source.contents.starts_with(b"\xef\xbb\xbf") => {
            source.contents = source.contents.slice(3..source.contents.len());
        }
        LoaderJSX => args.options.jsx.parse = true,
        LoaderTS | LoaderTSNoAmbiguousLessThan => {
            args.options.ts.parse = true;
            args.options.ts.no_ambiguous_less_than = loader == LoaderTSNoAmbiguousLessThan;
        }
        LoaderTSX => {
            args.options.ts.parse = true;
            args.options.jsx.parse = true;
        }
        _ => {}
    }
    // Note: Go uses defer/recover here. Ordinary lexer and parser failures are
    // returned as values. On targets that unwind, report unexpected panics too.
    let mut parse = || {
        parse_with_loader(&args, &mut result, &source, &plugin_name, ext);
        // Only continue now if parsing was successful
        if result.ok {
            // Clone the import records because they will be mutated later
            if let Some(records) = result.file.input_file.repr.import_records() {
                result.import_records = records.to_vec();
                // Run the resolver on the parse thread so it's not run on the main thread.
                // That way the main thread isn't blocked if the resolver takes a while.
                if args.options.mode == config::ModeBundle && !args.skip_resolve {
                    resolve_imports(&args, &mut result, &source, &plugin_name, &abs_resolve_dir);
                }
            }

            // Attempt to parse the source map if present
            if loader.can_have_source_map() && args.options.source_map != config::SourceMapNone {
                parse_source_map(&args, &mut result.file.input_file, &source, &abs_resolve_dir);
            }
        }
    };
    #[cfg(panic = "unwind")]
    if let Err(err) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(&mut parse)) {
        let text = err
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| err.downcast_ref::<&str>().copied())
            .unwrap_or("unknown panic");
        args.log.add_error_with_notes(
            None,
            logger::Range::default(),
            format!(
                "panic: {text} (while parsing {})",
                quote(source.pretty_paths.select(args.options.log_path_style).as_bytes())
            ),
            vec![logger::MsgData { text: helpers::pretty_printed_stack(), ..Default::default() }],
        );
        return (result, config::InjectedFile::default());
    }
    #[cfg(not(panic = "unwind"))]
    parse();

    // Note: We must always send on the "inject" channel before we send on the
    // "results" channel to avoid deadlock. Here both results return together.
    let mut injected = config::InjectedFile::default();
    if args.inject {
        if let InputFileRepr::JS(repr) = &result.file.input_file.repr {
            let named_exports = &repr.ast.get().named_exports;
            let mut aliases: Vec<_> = named_exports.keys().copied().collect();
            aliases.sort(); // Sort for determinism
            injected.exports = aliases
                .into_iter()
                .map(|alias| config::InjectableExport { alias: alias.to_owned(), loc: named_exports[alias].alias_loc })
                .collect();
        }

        // Once we send on the "inject" channel, the main thread may mutate the
        // "options" object to populate the "InjectedFiles" field. So we must
        // only send on the "inject" channel after we're done using the "options"
        // object so we don't introduce a data race.
        injected.is_copy_loader = loader == LoaderCopy;
        if injected.is_copy_loader && args.skip_resolve {
            // This is not allowed because the import path would have to be rewritten,
            // but import paths are not rewritten when bundling isn't enabled.
            args.log.add_error(
                None,
                logger::Range::default(),
                format!(
                    "Cannot inject {} with the \"copy\" loader without bundling enabled",
                    quote(source.pretty_paths.select(args.options.log_path_style).as_bytes())
                ),
            );
        }
        injected.source = source;
    }
    (result, injected)
}

fn parse_with_loader<'a>(
    args: &'a ParseArgs<'_, 'a>,
    result: &mut ParseResult,
    source: &logger::Source,
    plugin_name: &str,
    ext: &str,
) {
    let file = &mut result.file.input_file;
    let loader = file.loader;
    let pure_data =
        if !plugin_name.is_empty() { graph::NoSideEffects_PureData_FromPlugin } else { graph::NoSideEffects_PureData };
    let js =
        |ast| InputFileRepr::JS(graph::InputJSRepr { ast, import_records: None, css_source_index: Default::default() });

    match loader {
        LoaderJS | LoaderEmpty | LoaderJSX | LoaderTS | LoaderTSNoAmbiguousLessThan | LoaderTSX => {
            let (ast, ok) =
                args.caches.js_cache.parse(args.log, source, &js_parser::options_from_config(&args.options));
            if ast.get().parts.len() <= 1 {
                // Ignore the implicitly-generated namespace export part
                file.side_effects.kind = graph::NoSideEffects_EmptyAST;
            }
            file.repr = js(ast);
            result.ok = ok;
        }

        LoaderCSS | LoaderGlobalCSS | LoaderLocalCSS => {
            let ast =
                args.caches.css_cache.parse(args.log, source, css_parser::options_from_config(loader, &args.options));
            file.repr = InputFileRepr::CSS(graph::InputCSSRepr {
                ast,
                import_records: None,
                js_source_index: Default::default(),
            });
            result.ok = true;
        }

        LoaderJSON | LoaderWithTypeJSON => {
            let (expr, ok) = args.caches.json_cache.parse(
                args.log,
                source,
                js_parser::JSONOptions {
                    unsupported_js_features: args.options.unsupported_js_features,
                    ..Default::default()
                },
            );
            let options = js_parser::options_from_config(&args.options);
            // Note: Pin the cached JSON and the input alongside the lazy export.
            // Copy the expression nodes into this tree and share immutable slices.
            let ast = arena::Frozen::<cache::CachedJS>::new_with(
                (source.clone(), expr, options.injected_files().to_vec(), options.drop_labels().to_vec()),
                |alloc, (source, expr, injected, labels)| {
                    let mut ast = js_parser::lazy_export_ast(
                        alloc,
                        args.log.clone(),
                        source,
                        options.clone_in_with(alloc, injected, labels),
                        expr.get().clone_into_arena(alloc),
                        None,
                    );
                    if loader == LoaderWithTypeJSON {
                        // The exports kind defaults to "none", in which case the linker picks
                        // either ESM or CommonJS depending on the situation. Dynamic imports
                        // causes the linker to pick CommonJS which uses "require()" and then
                        // converts the return value to ESM, which adds extra properties that
                        // aren't supposed to be there when "{ with: { type: 'json' } }" is
                        // present. So if there's an import attribute, we force the type to
                        // be ESM to avoid this.
                        ast.exports_kind = js_ast::ExportsESM;
                    }
                    ast
                },
            );
            file.side_effects.kind = pure_data;
            file.repr = js(Arc::new(ast));
            result.ok = ok;
        }

        LoaderText | LoaderBase64 | LoaderBinary | LoaderDataURL | LoaderFile => {
            let mut helper = None;
            let (value, url) = match loader {
                LoaderText => {
                    let encoded = std_encode_to_string(&source.contents);
                    (helpers::string_to_utf16(&source.contents), format!("data:text/plain;base64,{encoded}"))
                }
                LoaderBase64 => {
                    let mime_type = guess_mime_type(ext, &source.contents);
                    let encoded = std_encode_to_string(&source.contents);
                    (helpers::string_to_utf16(encoded.as_bytes()), format!("data:{mime_type};base64,{encoded}"))
                }
                LoaderBinary => {
                    let encoded = std_encode_to_string(&source.contents);
                    helper = Some(if args.options.unsupported_js_features.has(compat::FROM_BASE64) {
                        js_parser::HelperCall {
                            runtime: if args.options.platform == config::PlatformNode {
                                "__toBinaryNode"
                            } else {
                                "__toBinary"
                            },
                            ..Default::default()
                        }
                    } else {
                        js_parser::HelperCall { global: vec!["Uint8Array", "fromBase64"], ..Default::default() }
                    });
                    (
                        helpers::string_to_utf16(encoded.as_bytes()),
                        format!("data:application/octet-stream;base64,{encoded}"),
                    )
                }
                LoaderDataURL => {
                    let mime_type = guess_mime_type(ext, &source.contents);
                    let mut url = helpers::encode_string_as_shortest_data_url(&mime_type, &source.contents);
                    if source.key_path.ignored_suffix.starts_with('#') {
                        // Preserve URL fragments as they are meaningful in CSS
                        url.push_str(&source.key_path.ignored_suffix);
                    }
                    (helpers::string_to_utf16(url.as_bytes()), url)
                }
                _ => {
                    let unique_key = format!("{}A{:08}", args.unique_key_prefix, args.source_index);
                    let unique_key_path = format!("{unique_key}{}", source.key_path.ignored_suffix);
                    // Mark that this file is from the "file" loader
                    file.unique_key_for_additional_file = unique_key;
                    (helpers::string_to_utf16(unique_key_path.as_bytes()), unique_key_path)
                }
            };
            let options = js_parser::options_from_config(&args.options);
            let ast = arena::Frozen::<cache::CachedJS>::new_with(
                (source.clone(), value, options.injected_files().to_vec(), options.drop_labels().to_vec()),
                |alloc, (source, value, injected, labels)| {
                    let expr = js_ast::Expr {
                        data: js_ast::E::EString(alloc.new_box(js_ast::EString {
                            value,
                            contains_unique_key: loader == LoaderFile,
                            ..Default::default()
                        })),
                        ..Default::default()
                    };
                    let mut ast = js_parser::lazy_export_ast(
                        alloc,
                        args.log.clone(),
                        source,
                        options.clone_in_with(alloc, injected, labels),
                        expr,
                        helper.as_ref(),
                    );
                    ast.url_for_css = url;
                    ast
                },
            );
            file.side_effects.kind = pure_data;
            file.repr = js(Arc::new(ast));
            result.ok = true;
        }

        LoaderCopy => {
            let unique_key = format!("{}A{:08}", args.unique_key_prefix, args.source_index);
            let unique_key_path = format!("{unique_key}{}", source.key_path.ignored_suffix);
            file.repr = InputFileRepr::Copy(graph::CopyRepr { url_for_code: unique_key_path.into_bytes() });
            result.ok = true;
            // Mark that this file is from the "copy" loader
            file.unique_key_for_additional_file = unique_key;
        }

        _ => {
            let pretty_path = source.pretty_paths.select(args.options.log_path_style);
            let message = if source.key_path.namespace == "file" && !ext.is_empty() {
                format!("No loader is configured for {} files: {pretty_path}", quote(ext.as_bytes()))
            } else {
                format!("Do not know how to load path: {pretty_path}")
            };
            let mut tracker = logger::make_line_column_tracker(args.import_source);
            args.log.add_error(Some(&mut tracker), args.import_path_range, message);
        }
    }
}

fn resolve_imports(
    args: &ParseArgs<'_, '_>,
    result: &mut ParseResult,
    source: &logger::Source,
    plugin_name: &str,
    abs_resolve_dir: &[u8],
) {
    let records = &result.import_records;
    result.resolve_results.resize(records.len(), None);
    if records.is_empty() {
        return;
    }

    struct CacheEntry {
        resolve_result: Option<resolver::ResolveResult>,
        debug: resolver::DebugMeta,
        did_log_error: bool,
    }
    let mut resolver_cache = HashMap::default();
    let mut tracker = logger::make_line_column_tracker(Some(source));

    for (import_record_index, record) in records.iter().enumerate() {
        // Don't try to resolve imports that are already resolved
        if record.source_index.is_valid() {
            continue;
        }

        // Encode the import attributes
        let mut attrs = logger::ImportAttributes::default();
        if let Some(with) = record.assert_or_with.as_ref().filter(|with| with.keyword == ast::WithKeyword) {
            // Note: The logger API takes UTF-8 strings for import attributes.
            let mut data = std::collections::HashMap::with_capacity(with.entries.len());
            for entry in &with.entries {
                data.insert(
                    to_string_like_go(&helpers::utf16_to_string(&entry.key)).into_owned(),
                    to_string_like_go(&helpers::utf16_to_string(&entry.value)).into_owned(),
                );
            }
            attrs = logger::encode_import_attributes(&data);
        }
        let set_attrs = |result: &mut resolver::ResolveResult| {
            result.path_pair.primary.import_attributes = attrs.clone();
            if result.path_pair.has_secondary() {
                result.path_pair.secondary.import_attributes = attrs.clone();
            }
        };

        // Special-case glob pattern imports
        if let Some(glob) = &record.glob_pattern {
            let mut pretty_path = helpers::glob_pattern_to_string(&glob.parts);
            let phase = match record.phase {
                ast::DeferPhase => ".defer",
                ast::SourcePhase => ".source",
                _ => "",
            };
            match glob.kind {
                ast::ImportRequire => pretty_path = format!("require{phase}({})", quote(pretty_path.as_bytes())),
                ast::ImportDynamic => pretty_path = format!("import{phase}({})", quote(pretty_path.as_bytes())),
                _ => {}
            }
            let (results, msg) = args.res.resolve_glob(abs_resolve_dir, &glob.parts, glob.kind, &pretty_path);
            if let Some(mut results) = results {
                if let Some(msg) = msg {
                    args.log.add_id(msg.id, msg.kind, Some(&mut tracker), record.range, msg.data.text);
                }
                let mut all_are_external = true;
                for resolved in results.values_mut() {
                    if !resolved.path_pair.is_external {
                        all_are_external = false;
                    }
                    set_attrs(resolved);
                }
                result.glob_resolve_results.insert(
                    import_record_index as u32,
                    GlobResolveResult {
                        resolve_results: results,
                        abs_path: args.fs.join(&[abs_resolve_dir, b"(glob)"]),
                        pretty_paths: logger::PrettyPaths {
                            abs: format!("{pretty_path} in {}", source.pretty_paths.abs),
                            rel: format!("{pretty_path} in {}", source.pretty_paths.rel),
                        },
                        export_alias: glob.export_alias.clone(),
                    },
                );

                // Forbid bundling of imports with explicit phases
                if record.phase != ast::EvaluationPhase {
                    report_explicit_phase_import(
                        args.log,
                        &mut tracker,
                        record.range,
                        record.phase,
                        all_are_external,
                        args.options.output_format,
                    );
                }
            } else {
                args.log.add_error(Some(&mut tracker), record.range, format!("Could not resolve {pretty_path}"));
            }
            continue;
        }

        // Ignore records that the parser has discarded. This is used to remove
        // type-only imports in TypeScript files.
        if record.flags.has(ast::IS_UNUSED) {
            continue;
        }

        // Cache the path in case it's imported multiple times in this file
        let cache_key = (record.kind, &record.path.text, attrs.clone());
        let entry = match resolver_cache.entry(cache_key) {
            std::collections::hash_map::Entry::Occupied(slot) => slot.into_mut(),
            std::collections::hash_map::Entry::Vacant(slot) => {
                // Run the resolver and log an error if the path couldn't be resolved
                let (mut resolve_result, did_log_error, debug) = run_on_resolve_plugins(
                    &args.options.plugins,
                    args.res,
                    args.log,
                    args.fs,
                    &args.caches.fs_cache,
                    Some(source),
                    record.range,
                    &source.key_path,
                    &record.path.text,
                    &attrs,
                    record.kind,
                    abs_resolve_dir,
                    result.file.plugin_data.clone(),
                    args.options.log_path_style,
                );
                if let Some(resolved) = &mut resolve_result {
                    set_attrs(resolved);
                }
                let entry = slot.insert(CacheEntry { resolve_result, debug, did_log_error });

                // All "require.resolve()" imports should be external because we don't
                // want to waste effort traversing into them
                if record.kind == ast::ImportRequireResolve {
                    if entry.resolve_result.as_ref().is_some_and(|r| r.path_pair.is_external) {
                        // Allow path substitution as long as the result is external
                        result.resolve_results[import_record_index] = entry.resolve_result.clone();
                    } else if !record.flags.has(ast::HANDLES_IMPORT_ERRORS) {
                        args.log.add_id(
                            logger::MSG_ID_BUNDLER_REQUIRE_RESOLVE_NOT_EXTERNAL,
                            logger::Warning,
                            Some(&mut tracker),
                            record.range,
                            format!(
                                "{} should be marked as external for use with \"require.resolve\"",
                                quote(&record.path.text)
                            ),
                        );
                    }
                    continue;
                }
                entry
            }
        };

        // Check whether we should log an error every time the result is nil,
        // even if it's from the cache. Do this because the error may not
        // have been logged for nil entries if the previous instances had
        // the "HandlesImportErrors" flag.
        let Some(resolved) = &entry.resolve_result else {
            // Failed imports inside a try/catch are silently turned into
            // external imports instead of causing errors. This matches a common
            // code pattern for conditionally importing a module with a graceful
            // fallback.
            if !entry.did_log_error && !record.flags.has(ast::HANDLES_IMPORT_ERRORS) {
                // Report an error
                let (text, suggestion, notes) = resolve_failure_error_text_suggestion_notes(
                    args.res,
                    &record.path.text,
                    record.kind,
                    plugin_name,
                    args.fs,
                    abs_resolve_dir,
                    args.options.platform,
                    &source.pretty_paths,
                    &entry.debug.modified_import_path,
                    args.options.log_path_style,
                );
                entry.debug.log_error_msg(args.log, Some(source), record.range, &text, &suggestion, &notes);

                // Only report this error once per unique import path in the file
                entry.did_log_error = true;
            } else if !entry.did_log_error && record.flags.has(ast::HANDLES_IMPORT_ERRORS) {
                // Report a debug message about why there was no error
                let note = tracker.msg_data(
                    js_lexer::range_of_identifier(source, record.error_handler_loc),
                    "The handler for dynamic import failures is here:",
                );
                args.log.add_id_with_notes(logger::MSG_ID_BUNDLER_IGNORED_DYNAMIC_IMPORT, logger::Debug,
                    Some(&mut tracker), record.range,
                    format!("Importing {} was allowed even though it could not be resolved because dynamic import failures appear to be handled here:",
                    quote(&record.path.text)), vec![note]);
            }
            continue;
        };

        // Forbid bundling of imports with explicit phases
        if record.phase != ast::EvaluationPhase {
            report_explicit_phase_import(
                args.log,
                &mut tracker,
                record.range,
                record.phase,
                resolved.path_pair.is_external,
                args.options.output_format,
            );
        }
        result.resolve_results[import_record_index] = Some(resolved.clone());
    }
}

fn parse_source_map(
    args: &ParseArgs<'_, '_>,
    file: &mut graph::InputFile,
    source: &logger::Source,
    abs_resolve_dir: &[u8],
) {
    let comment = match &file.repr {
        InputFileRepr::JS(repr) => &repr.ast.get().source_map_comment,
        InputFileRepr::CSS(repr) => &repr.ast.get().source_map_comment,
        _ => return,
    };
    if comment.text.is_empty() {
        return;
    }

    let mut tracker = logger::make_line_column_tracker(Some(source));
    let Some((path, contents)) = extract_source_map_from_comment(
        args.log,
        args.fs,
        &args.caches.fs_cache,
        source,
        &mut tracker,
        comment,
        abs_resolve_dir,
        args.options.log_path_style,
    ) else {
        return;
    };

    let pretty_paths = resolver::make_pretty_paths(args.fs, &path);
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, args.log.overrides.clone());
    let mut source_map = js_parser::parse_source_map(
        log.clone(),
        &logger::Source { key_path: path.clone(), pretty_paths: pretty_paths.clone(), contents, ..Default::default() },
    );

    let msgs = log.done();
    if !msgs.is_empty() {
        let origin = quote(args.pretty_paths.select(args.options.log_path_style).as_bytes());
        let text = if path.namespace == "file" {
            format!(
                "The source map {} was referenced by the file {origin} here:",
                quote(pretty_paths.select(args.options.log_path_style).as_bytes())
            )
        } else {
            format!("This source map came from the file {origin} here:")
        };
        let note = tracker.msg_data(comment.range, text);
        for mut msg in msgs {
            msg.notes.push(note.clone());
            args.log.add_msg(msg);
        }
    }

    // If "sourcesContent" entries aren't present, try filling them in
    // using the file system. This includes both generating the entire
    // "sourcesContent" array if it's absent as well as filling in
    // individual null entries in the array if the array is present.
    if let Some(source_map) = source_map.as_mut().filter(|_| !args.options.exclude_sources_content) {
        // Make sure "sourcesContent" is big enough
        if source_map.sources_content.len() < source_map.sources.len() {
            source_map.sources_content.resize_with(source_map.sources.len(), sourcemap::SourceContent::default);
        }

        for (i, source) in source_map.sources.iter_mut().enumerate() {
            // Convert absolute paths to "file://" URLs, which is especially important
            // for Windows where file paths don't look like URLs at all (they use "\"
            // as a path separator and start with a "C:\" volume label instead of "/").
            //
            // The new source map specification (https://tc39.es/ecma426/) says that
            // each source is "a string that is a (potentially relative) URL". So we
            // should technically not be finding absolute paths here in the first place.
            //
            // However, for a long time source maps was poorly-specified. The old source
            // map specification (https://sourcemaps.info/spec.html) only says "sources"
            // is "a list of original sources used by the mappings entry" which could
            // be anything, really.
            //
            // So it makes sense that software which predates the formal specification
            // of source maps might fill in the sources array with absolute file paths
            // instead of URLs. Here are some cases where that happened:
            //
            // - https://github.com/mozilla/source-map/issues/355
            // - https://github.com/webpack/webpack/issues/8226
            //
            if path.namespace == "file" && args.fs.is_abs(source.as_bytes()) {
                *source = String::from_utf8(helpers::file_url_from_file_path(source.as_bytes()).string()).unwrap();
            }

            // Attempt to fill in null entries using the file system
            if source_map.sources_content[i].value.is_none() {
                if let Some(source_url) = go_url::parse(source.as_bytes()).ok().filter(helpers::is_file_url) {
                    if let Ok(contents) =
                        args.caches.fs_cache.read_file(args.fs, &helpers::file_path_from_file_url(args.fs, &source_url))
                    {
                        source_map.sources_content[i].value = Some(helpers::string_to_utf16(&contents));
                    }
                }
            }
        }
    }
    file.input_source_map = source_map.map(Arc::new);
}

fn report_explicit_phase_import(
    log: &logger::Log,
    tracker: &mut logger::LineColumnTracker,
    r: logger::Range,
    phase: ast::ImportPhase,
    is_external: bool,
    format: config::Format,
) {
    let phase_text = match phase {
        ast::DeferPhase => "deferred",
        ast::SourcePhase => "source phase",
        _ => return,
    };
    if format != config::FormatESModule {
        log.add_error(
            Some(tracker),
            r,
            format!(
                "Bundling {phase_text} imports with the {} output format is not supported",
                quote(format.string().as_bytes())
            ),
        );
    } else if !is_external {
        log.add_error(
            Some(tracker),
            r,
            format!("Bundling with {phase_text} imports is not supported unless they are external"),
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_failure_error_text_suggestion_notes(
    res: &resolver::Resolver,
    path: &[u8],
    kind: ast::ImportKind,
    plugin_name: &str,
    fs: &dyn fs::FS,
    abs_resolve_dir: &[u8],
    platform: config::Platform,
    originating_file_paths: &logger::PrettyPaths,
    modified_import_path: &[u8],
    log_path_style: logger::PathStyle,
) -> (String, String, Vec<logger::MsgData>) {
    let mut suggestion = String::new();
    let mut notes = Vec::new();
    let (text, path) = if !modified_import_path.is_empty() {
        let text = format!("Could not resolve {} (originally {})", quote(modified_import_path), quote(path));
        notes.push(logger::MsgData {
            text: format!("The path {} was remapped to {} using the alias feature, which then couldn't be resolved. Keep in mind that import path aliases are resolved in the current working directory.",
                quote(path), quote(modified_import_path)), ..Default::default()
        });
        (text, modified_import_path)
    } else {
        (format!("Could not resolve {}", quote(path)), path)
    };
    let mut hint = String::new();
    if resolver::is_package_path(path) && !fs.is_abs(path) {
        hint = format!("You can mark the path {} as external to exclude it from the bundle, which will remove this error and leave the unresolved path in the bundle.", quote(path));
        if kind == ast::ImportRequire {
            hint.push_str(" You can also surround this \"require\" call with a try/catch block to handle this failure at run-time instead of bundle-time.");
        } else if kind == ast::ImportDynamic {
            hint.push_str(
                " You can also add \".catch()\" here to handle this failure at run-time instead of bundle-time.",
            );
        }
        if plugin_name.is_empty() && !fs.is_abs(path) {
            if let (Some(query), _) = res.probe_resolve_package_as_relative(abs_resolve_dir, path, kind) {
                let pretty_paths = resolver::make_pretty_paths(fs, &query.path_pair.primary);
                let relative = [b"./".as_slice(), path].concat();
                hint = format!("Use the relative path {} to reference the file {}. Without the leading \"./\", the path {} is being interpreted as a package path instead.",
                    quote(&relative), quote(pretty_paths.select(log_path_style).as_bytes()), quote(path));
                suggestion = String::from_utf8(helpers::quote_for_json(&relative, false)).unwrap();
            }
        }
    }

    if platform != config::PlatformNode {
        let pkg = path.strip_prefix(b"node:").unwrap_or(path);
        if resolver::BUILT_IN_NODE_MODULES.binary_search(&pkg).is_ok() {
            let how = match logger::api() {
                logger::CLIAPI => "--platform=node",
                logger::JSAPI => "platform: 'node'",
                logger::GoAPI => "Platform: api.PlatformNode",
            };
            hint = format!("The package {} wasn't found on the file system but is built into node. Are you trying to bundle for node? You can use {} to do that, which will remove this error.",
                quote(path), quote(how.as_bytes()));
        }
    }

    if abs_resolve_dir.is_empty() && !plugin_name.is_empty() {
        let where_ = if *originating_file_paths != logger::PrettyPaths::default() {
            format!(" for the file {}", quote(originating_file_paths.select(log_path_style).as_bytes()))
        } else {
            String::new()
        };
        hint = format!("The plugin {} didn't set a resolve directory{where_}, so esbuild did not search for {} on the file system.",
            quote(plugin_name.as_bytes()), quote(path));
    }

    if !hint.is_empty() {
        if !modified_import_path.is_empty() {
            // Add a newline if there's already a paragraph of text
            notes.push(logger::MsgData::default());
            // Don't add a suggestion if the path was rewritten using an alias
            suggestion.clear();
        }
        notes.push(logger::MsgData { text: hint, ..Default::default() });
    }
    (text, suggestion, notes)
}

pub fn is_ascii_only(text: &[u8]) -> bool {
    // Note: Every non-ASCII byte belongs to a rune (or decoding error)
    // outside of the printable ASCII range.
    text.iter().all(|byte| (0x20..=0x7e).contains(byte))
}

pub fn guess_mime_type(extension: &str, contents: &[u8]) -> String {
    let mut mime_type = helpers::mime_type_by_extension(extension);
    if mime_type.is_empty() {
        mime_type = go_std::http::detect_content_type(contents);
    }
    // Turn "text/plain; charset=utf-8" into "text/plain;charset=utf-8"
    mime_type.replace("; ", ";")
}

#[allow(clippy::too_many_arguments)]
fn extract_source_map_from_comment(
    log: &logger::Log,
    fs: &dyn fs::FS,
    fs_cache: &cache::FSCache,
    source: &logger::Source,
    tracker: &mut logger::LineColumnTracker,
    comment: &logger::Span,
    abs_resolve_dir: &[u8],
    log_path_style: logger::PathStyle,
) -> Option<(logger::Path, go_std::SharedBytes)> {
    let mut unsupported = |level, detail: String| {
        log.add_id(
            logger::MSG_ID_SOURCE_MAP_UNSUPPORTED_SOURCE_MAP_COMMENT,
            level,
            Some(tracker),
            comment.range,
            format!("Unsupported source map comment: {detail}"),
        );
        None
    };
    // Support data URLs
    if let Some(parsed) = resolver::parse_data_url(&comment.text) {
        let contents = match parsed.decode_data() {
            Ok(contents) => contents,
            Err(err) => return unsupported(logger::Warning, err),
        };
        let mut path = source.key_path.clone();
        path.ignored_suffix = "#sourceMappingURL".into();
        return Some((path, contents.into()));
    }

    // Support file URLs of two forms:
    //
    //   Relative: "./foo.js.map"
    //   Absolute: "file:///Users/User/Desktop/foo.js.map"
    //
    let comment_url = match go_url::parse(&comment.text) {
        Ok(url) => url,
        // Show a warning if the comment can't be parsed as a URL
        Err(err) => return unsupported(logger::Warning, err.to_string()),
    };
    let abs_path = if !comment_url.scheme.is_empty() && comment_url.scheme != "file" {
        // URLs with schemes other than "file" are unsupported (e.g. "https"),
        // but don't warn the user about this because it's not a bug they can fix
        return unsupported(logger::Debug, format!("Unsupported URL scheme {}", quote(comment_url.scheme.as_bytes())));
    } else if !comment_url.host.is_empty() && comment_url.host != b"localhost" {
        // File URLs with hosts are unsupported (e.g. "file://foo.js.map")
        return unsupported(logger::Warning, format!("Unsupported host {} in file URL", quote(&comment_url.host)));
    } else if helpers::is_file_url(&comment_url) {
        // Handle absolute file URLs
        helpers::file_path_from_file_url(fs, &comment_url)
    } else if abs_resolve_dir.is_empty() {
        // Fail if plugins don't set a resolve directory
        return unsupported(logger::Debug, "Cannot resolve relative URL without a resolve directory".into());
    } else {
        // Join the (potentially relative) URL path from the comment text
        // to the resolve directory path to form the final absolute path
        let mut abs_resolve_url = helpers::file_url_from_file_path(abs_resolve_dir);
        if !abs_resolve_url.path.ends_with(b"/") {
            abs_resolve_url.path.push(b'/');
        }
        helpers::file_path_from_file_url(fs, &abs_resolve_url.resolve_reference(&comment_url))
    };

    // Try to read the file contents
    let path = logger::Path { text: abs_path, namespace: "file".into(), ..Default::default() };
    match fs_cache.read_file(fs, &path.text) {
        Err(error) if error.canonical_error == fs::ENOENT => {
            log.add_id(
                logger::MSG_ID_SOURCE_MAP_MISSING_SOURCE_MAP,
                logger::Debug,
                Some(tracker),
                comment.range,
                format!("Cannot read file: {}", to_string_like_go(&path.text)),
            );
            None
        }
        Err(error) => {
            let pretty_paths = resolver::make_pretty_paths(fs, &path);
            log.add_id(
                logger::MSG_ID_SOURCE_MAP_MISSING_SOURCE_MAP,
                logger::Warning,
                Some(tracker),
                comment.range,
                format!(
                    "Cannot read file {}: {}",
                    quote(pretty_paths.select(log_path_style).as_bytes()),
                    error.canonical_error
                ),
            );
            None
        }
        Ok(contents) => Some((path, contents)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fmt::Write as _;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    fn hex(s: impl AsRef<[u8]>) -> String {
        let mut out = String::new();
        for byte in s.as_ref() {
            write!(out, "{byte:02x}").unwrap();
        }
        out
    }

    fn plugins(mode: &'static str, loader: config::Loader, contents: go_std::SharedBytes) -> Vec<config::Plugin> {
        let mut plugin = config::Plugin { name: "plugin".into(), ..Default::default() };
        if mode.starts_with("plugin") {
            plugin.on_load.push(config::OnLoad {
                name: String::new(),
                namespace: String::new(),
                filter: config::Regexp::compile(".*").unwrap(),
                callback: Arc::new(move |_| {
                    let mut result = config::OnLoadResult {
                        contents: Some(contents.clone()),
                        loader,
                        plugin_data: Some(Arc::new("loaded")),
                        abs_watch_files: vec!["/p/watch.js".into()],
                        abs_watch_dirs: vec!["/p".into()],
                        ..Default::default()
                    };
                    match mode {
                        "plugin-fallback" => result.contents = None,
                        "plugin-warning" => result.msgs.push(logger::Msg {
                            kind: logger::Warning,
                            data: logger::MsgData {
                                text: "warning".into(),
                                location: Some(Box::new(logger::MsgLocation {
                                    file: logger::PrettyPaths { abs: "/p/warn.js".into(), ..Default::default() },
                                    ..Default::default()
                                })),
                                ..Default::default()
                            },
                            ..Default::default()
                        }),
                        "plugin-error" => result.msgs.push(logger::Msg {
                            kind: logger::Error,
                            data: logger::MsgData { text: "error".into(), ..Default::default() },
                            ..Default::default()
                        }),
                        "plugin-throw" => result.thrown_error = Some(Arc::new(std::io::Error::other("thrown"))),
                        _ => {}
                    }
                    result
                }),
            });
        }
        if mode.starts_with("resolve-") {
            plugin.on_resolve.push(config::OnResolve {
                name: String::new(),
                namespace: String::new(),
                filter: config::Regexp::compile(".*").unwrap(),
                callback: Arc::new(move |_| {
                    let mut result = config::OnResolveResult {
                        plugin_name: "custom".into(),
                        abs_watch_files: vec!["/p/watch.js".into()],
                        abs_watch_dirs: vec!["/p".into()],
                        ..Default::default()
                    };
                    match mode {
                        "resolve-filter" | "resolve-namespace" => {
                            result.thrown_error = Some(Arc::new(std::io::Error::other("unexpected callback")))
                        }
                        "resolve-absolute" => result.path.text = b"/p/other.js".to_vec(),
                        "resolve-virtual" => {
                            result.path.text = b"virtual".to_vec();
                            result.path.namespace = "custom".into();
                        }
                        "resolve-error" => result.msgs.push(logger::Msg {
                            kind: logger::Error,
                            data: logger::MsgData {
                                text: "error".into(),
                                location: Some(Default::default()),
                                ..Default::default()
                            },
                            notes: vec![logger::MsgData {
                                text: "note".into(),
                                location: Some(Box::new(logger::MsgLocation {
                                    file: logger::PrettyPaths { abs: "/p/note.js".into(), ..Default::default() },
                                    ..Default::default()
                                })),
                                ..Default::default()
                            }],
                            ..Default::default()
                        }),
                        "resolve-throw" => result.thrown_error = Some(Arc::new(std::io::Error::other("thrown"))),
                        "resolve-file" => {
                            result.path.text = b"relative".to_vec();
                            result.path.namespace = "file".into();
                        }
                        "resolve-relative" => result.path.text = b"relative".to_vec(),
                        "resolve-external" => {
                            result.external = true;
                            result.is_side_effect_free = true;
                        }
                        _ => {}
                    }
                    result
                }),
            });
        }
        match mode {
            "plugin-filter" => plugin.on_load[0].filter = config::Regexp::compile("^never$").unwrap(),
            "plugin-namespace" => plugin.on_load[0].namespace = "custom".into(),
            "resolve-filter" => plugin.on_resolve[0].filter = config::Regexp::compile("^never$").unwrap(),
            "resolve-namespace" => plugin.on_resolve[0].namespace = "custom".into(),
            _ => {}
        }
        vec![plugin]
    }

    fn run(mode: &'static str, loader: config::Loader, contents: go_std::SharedBytes) -> (String, String) {
        let mut files = vec![
            ("/p/dep.js", go_std::SharedBytes::from("export const y = 2")),
            ("/p/orig.ts", "file content".into()),
            ("/p/in.js.map", r#"{"version":3,"sources":["/p/orig.ts","/p/missing.ts"],"mappings":"AAAA"}"#.into()),
        ];
        let mut path = logger::Path { text: b"/p/in.js".to_vec(), namespace: "file".into(), ..Default::default() };
        let mut options = config::Options {
            mode: config::ModeBundle,
            abs_output_base: "/p".into(),
            extension_to_loader: default_extension_to_loader_map(),
            source_map: config::SourceMapInline,
            watch_mode: true,
            stdin: Some(Arc::new(config::StdinInfo {
                contents: contents.clone(),
                abs_resolve_dir: "/p".into(),
                loader,
                ..Default::default()
            })),
            plugins: plugins(mode, loader, contents.clone()),
            ..Default::default()
        };
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        match mode {
            "fragment" => path.ignored_suffix = "#fragment".into(),
            "query" => path.ignored_suffix = "?query".into(),
            "node" | "old" => {
                options.unsupported_js_features = compat::FROM_BASE64;
                if mode == "node" {
                    options.platform = config::PlatformNode;
                }
            }
            "esm" => options.output_format = config::FormatESModule,
            "exclude" => options.exclude_sources_content = true,
            "disabled" => {
                path.flags = logger::PATH_DISABLED;
                options.stdin = None;
            }
            "missing" => options.stdin = None,
            "fallback" => {
                files.push(("/p/in.js", contents));
                options.stdin = None;
            }
            "dataurl" => {
                path.text = contents.to_vec();
                path.namespace = "dataurl".into();
                options.stdin = None;
            }
            "attr-unknown" => {
                path.import_attributes = logger::encode_import_attributes(&std::collections::HashMap::from([(
                    "other".to_owned(),
                    "value".to_owned(),
                )]))
            }
            mode if mode.starts_with("attr-") => {
                path.import_attributes = logger::encode_import_attributes(&std::collections::HashMap::from([(
                    "type".to_owned(),
                    mode[5..].to_owned(),
                )]))
            }
            mode if mode.starts_with("plugin") => {
                options.stdin = None;
                if mode == "plugin" {
                    path.namespace = "virtual".into();
                }
            }
            _ => {}
        }
        let source_index = mode.strip_prefix("index-").map_or(42, |n| n.parse().unwrap());
        match mode {
            "unknown-ext" => path.text = b"/p/path.unknown".to_vec(),
            "unknown-ns" => {
                path.namespace = "custom".into();
                options.stdin = None;
            }
            "plugin-filter" | "plugin-namespace" | "plugin-fallback" => {
                files.push(("/p/in.js", "export default 23".into()))
            }
            "plugin-attr" => {
                path.import_attributes = logger::encode_import_attributes(&std::collections::HashMap::from([(
                    "other".into(),
                    "ignored".into(),
                )]))
            }
            _ => {}
        }
        let mock = fs::mock_fs(files, fs::MockKind::MockUnix, b"/p");
        let caches = Arc::new(cache::make_cache_set());
        let res = resolver::new_resolver(config::BuildCall, mock.clone(), log.clone(), caches.clone(), &mut options);
        let (r, inj) = parse_file(ParseArgs {
            fs: mock.as_ref(),
            log: &log,
            res: &res,
            caches: &caches,
            pretty_paths: resolver::make_pretty_paths(mock.as_ref(), &path),
            import_source: None,
            import_with: None,
            side_effects: Default::default(),
            plugin_data: None,
            inject: true,
            unique_key_prefix: "0123456789abcdef",
            key_path: path,
            options,
            import_path_range: Default::default(),
            source_index,
            skip_resolve: mode == "skip",
        });
        let f = &r.file.input_file;
        let mut out = format!(
            "{}:{}:{}:{}:{}:{}:{}:{}",
            r.ok,
            f.loader as u8,
            f.side_effects.kind as u8,
            hex(&f.source.identifier_name),
            hex(&f.source.contents),
            hex(&f.unique_key_for_additional_file),
            inj.is_copy_loader,
            hex(&inj.source.contents)
        );
        for exp in inj.exports {
            write!(out, ";e{}:{}", hex(exp.alias), exp.loc.start).unwrap();
        }
        let mut tree = String::new();
        match &f.repr {
            InputFileRepr::JS(repr) => {
                let ast = repr.ast.get();
                write!(out, ";j{}:{}", ast.parts.len(), hex(&ast.url_for_css)).unwrap();
                if r.ok {
                    tree = js_ast_text::dump(ast);
                }
            }
            InputFileRepr::CSS(repr) => {
                let ast = repr.ast.get();
                write!(out, ";c{}:{}:{}", ast.rules.len(), ast.local_scope.len(), ast.global_scope.len()).unwrap();
            }
            InputFileRepr::Copy(repr) => write!(out, ";u{}", hex(&repr.url_for_code)).unwrap(),
            InputFileRepr::None => {}
        }
        for resolved in &r.resolve_results {
            if let Some(resolved) = resolved {
                let x = &resolved.path_pair;
                write!(
                    out,
                    ";r{}:{}:{}:{}",
                    hex(&x.primary.namespace),
                    hex(&x.primary.text),
                    x.is_external,
                    resolved.primary_side_effects_data.is_some()
                )
                .unwrap();
                for attr in x.primary.import_attributes.decode_into_array() {
                    write!(out, ":{}={}", hex(attr.key), hex(attr.value)).unwrap();
                }
            } else {
                out.push_str(";r-");
            }
        }
        write!(out, ";g{}", r.glob_resolve_results.len()).unwrap();
        if let Some(sm) = &f.input_source_map {
            write!(out, ";m{}", sm.mappings.len()).unwrap();
            for src in &sm.sources {
                write!(out, ":{}", hex(src)).unwrap();
            }
            for c in &sm.sources_content {
                match &c.value {
                    Some(value) => write!(out, ":+{}", hex(helpers::utf16_to_string(value))).unwrap(),
                    None => out.push_str(":-"),
                }
            }
        }
        let record = |out: &mut String, d: &logger::MsgData| {
            write!(out, ":{}", hex(&d.text)).unwrap();
            if let Some(l) = &d.location {
                write!(
                    out,
                    "@{}:{}:{}:{}:{}:{}:{}:{}",
                    hex(&l.file.abs),
                    hex(&l.file.rel),
                    hex(&l.namespace),
                    l.line,
                    l.column,
                    l.length,
                    hex(&l.line_text),
                    hex(&l.suggestion)
                )
                .unwrap();
            }
        };
        for msg in log.done() {
            write!(out, ";l{}:{}:{}", msg.kind as u8, msg.id.0, hex(msg.plugin_name)).unwrap();
            record(&mut out, &msg.data);
            for note in &msg.notes {
                out.push_str(";n");
                record(&mut out, note);
            }
        }
        (out, tree)
    }

    #[test]
    fn canonical_paths_against_go() {
        const GOLDEN: &str = include_str!("../tests/golden/bundler.tsv");
        let mut count = 0;
        for line in GOLDEN.lines().filter(|line| line.starts_with("loader-canonical\t")) {
            let p: Vec<_> = line.split('\t').collect();
            assert_eq!(canonical_file_system_path_for_windows(&unhex(p[1])), unhex(p[2]), "{line}");
            count += 1;
        }
        assert!(count >= 10);
    }

    #[test]
    fn parse_file_against_go() {
        const GOLDEN: &str = include_str!("../tests/golden/bundler.tsv");
        let loaders = [
            LoaderNone,
            LoaderBase64,
            LoaderBinary,
            LoaderCopy,
            LoaderCSS,
            LoaderDataURL,
            LoaderDefault,
            LoaderEmpty,
            LoaderFile,
            LoaderGlobalCSS,
            LoaderJS,
            LoaderJSON,
            LoaderWithTypeJSON,
            LoaderJSX,
            LoaderLocalCSS,
            LoaderText,
            LoaderTS,
            LoaderTSNoAmbiguousLessThan,
            LoaderTSX,
        ];
        let mut count = 0;
        for line in GOLDEN.lines().filter(|line| line.starts_with("loader-file\t")) {
            let p: Vec<_> = line.split('\t').collect();
            let loader = loaders[p[3].parse::<usize>().unwrap()];
            let (transcript, tree) = run(p[2], loader, unhex(p[4]).into());
            assert_eq!(transcript, String::from_utf8(unhex(p[5])).unwrap(), "loader-{} {} {loader:?}", p[1], p[2]);
            assert_eq!(
                format!("{:x}", xxhash::sum64(tree.as_bytes())),
                p[6],
                "loader-{} {} {loader:?}\n{tree}",
                p[1],
                p[2]
            );
            count += 1;
        }
        assert!(count >= 266);
    }
}
