// Port of "pkg/api/api_impl.go": Transform API.

use std::sync::Arc;

use crate::api_impl::*;
use crate::*;

pub(crate) fn transform_impl(input: SharedBytes, mut transform_opts: TransformOptions) -> TransformResult {
    let log = stderr_log(
        logger::OutputOptions {
            include_source: true,
            message_limit: transform_opts.log_limit.max(0) as usize,
            color: validate_color(transform_opts.color),
            log_level: validate_log_level(transform_opts.log_level),
            log_style: validate_log_style(transform_opts.log_style),
            path_style: extract_path_style(transform_opts.abs_paths, LOG_ABS_PATH),
            overrides: Some(Arc::new(validate_log_overrides(&transform_opts.log_override))),
        },
        transform_opts.log_limit,
    );
    let caches = Arc::new(cache::make_cache_set());

    // Apply default values
    if transform_opts.sourcefile.is_empty() {
        transform_opts.sourcefile = "<stdin>".into();
    }
    if transform_opts.loader == LoaderNone {
        transform_opts.loader = LoaderJS;
    }

    // Convert and validate the transformOpts
    let (js_features, css_features, css_prefix_data, target_env) =
        validate_features(&log, transform_opts.target, &transform_opts.engines);
    let (js_overrides, js_mask, css_overrides, css_mask) = validate_supported(&log, &transform_opts.supported);
    let platform = validate_platform(transform_opts.platform);
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let (defines, injected_defines) = validate_defines(
        alloc,
        &log,
        &transform_opts.define,
        &transform_opts.pure,
        platform,
        false, // isBuildAPI
        false, // minify
        transform_opts.drop,
    );
    let mut mangle_cache = clone_mangle_cache(&log, transform_opts.mangle_cache.as_ref());
    let mut options = config::Options {
        css_prefix_data,
        unsupported_js_features: js_features.apply_overrides(js_overrides, js_mask),
        unsupported_css_features: css_features.apply_overrides(css_overrides, css_mask),
        unsupported_js_feature_overrides: js_overrides,
        unsupported_js_feature_overrides_mask: js_mask,
        unsupported_css_feature_overrides: css_overrides,
        unsupported_css_feature_overrides_mask: css_mask,
        original_target_env: target_env,
        ts_config_raw: transform_opts.tsconfig_raw,
        jsx: config::JSXOptions {
            preserve: transform_opts.jsx == JSXPreserve,
            automatic_runtime: transform_opts.jsx == JSXAutomatic,
            factory: validate_jsx_expr(alloc, &log, &transform_opts.jsx_factory, "factory"),
            fragment: validate_jsx_expr(alloc, &log, &transform_opts.jsx_fragment, "fragment"),
            development: transform_opts.jsx_dev,
            import_source: transform_opts.jsx_import_source,
            side_effects: transform_opts.jsx_side_effects,
            ..Default::default()
        },
        defines: Some(defines),
        injected_defines,
        platform,
        source_map: validate_source_map(transform_opts.sourcemap),
        legal_comments: validate_legal_comments(transform_opts.legal_comments, false /* bundle */),
        source_root: transform_opts.source_root,
        exclude_sources_content: transform_opts.sources_content == SourcesContentExclude,
        output_format: validate_format(transform_opts.format),
        global_name: validate_global_name(&log, transform_opts.global_name, "(global name)").unwrap_or_default(),
        minify_syntax: transform_opts.minify_syntax,
        minify_whitespace: transform_opts.minify_whitespace,
        minify_identifiers: transform_opts.minify_identifiers,
        line_limit: transform_opts.line_limit,
        mangle_props: validate_regex(&log, "mangle props", &transform_opts.mangle_props),
        reserve_props: validate_regex(&log, "reserve props", &transform_opts.reserve_props),
        mangle_quoted: transform_opts.mangle_quoted == MangleQuotedTrue,
        drop_labels: transform_opts.drop_labels,
        drop_debugger: transform_opts.drop.has(DROP_DEBUGGER),
        ascii_only: validate_ascii_only(transform_opts.charset),
        ignore_dce_annotations: transform_opts.ignore_annotations,
        tree_shaking: validate_tree_shaking(
            transform_opts.tree_shaking,
            false, /* bundle */
            transform_opts.format,
        ),
        abs_output_file: format!("{}-out", transform_opts.sourcefile),
        keep_names: transform_opts.keep_names,
        code_path_style: extract_path_style(transform_opts.abs_paths, CODE_ABS_PATH),
        log_path_style: extract_path_style(transform_opts.abs_paths, LOG_ABS_PATH),
        metafile_path_style: extract_path_style(transform_opts.abs_paths, METAFILE_ABS_PATH),
        stdin: Some(Arc::new(config::StdinInfo {
            loader: validate_loader(transform_opts.loader),
            contents: input,
            source_file: transform_opts.sourcefile,
            ..Default::default()
        })),
        ..Default::default()
    };
    validate_keep_names(&log, &options);
    let stdin = options.stdin.as_ref().unwrap();
    if stdin.loader.is_css() {
        options.css_banner = transform_opts.banner;
        options.css_footer = transform_opts.footer;
    } else {
        options.js_banner = transform_opts.banner;
        options.js_footer = transform_opts.footer;
    }
    if options.source_map == config::SourceMapLinkedWithComment {
        // Linked source maps don't make sense because there's no output file name
        log.add_error(None, logger::Range::default(), "Cannot transform with linked source maps");
    }
    if options.source_map != config::SourceMapNone && stdin.source_file.is_empty() {
        log.add_error(
            None,
            logger::Range::default(),
            "Must use \"sourcefile\" with \"sourcemap\" to set the original file name",
        );
    }
    if logger::api() == logger::CLIAPI {
        if options.legal_comments.has_external_file() {
            log.add_error(None, logger::Range::default(), "Cannot transform with linked or external legal comments");
        }
    } else if options.legal_comments == config::LegalCommentsLinkedWithComment {
        log.add_error(None, logger::Range::default(), "Cannot transform with linked legal comments");
    }

    // Set the output mode using other settings
    if options.output_format != config::FormatPreserve {
        options.mode = config::ModeConvertFormat;
    }

    let mut results = Vec::new();
    let log_path_style = options.log_path_style;

    // Stop now if there were errors
    if !log.has_errors() {
        let mut timer = if api_helpers::use_timer() { helpers::Timer::new() } else { helpers::Timer::default() };

        // Scan over the bundle
        let mock_fs = fs::mock_fs::<&str, &str>([], fs::MockUnix, b"/");
        let bundle =
            bundler::scan_bundle(config::TransformCall, log.clone(), mock_fs, caches, &[], options, &mut timer);

        // Stop now if there were errors
        if !log.has_errors() {
            // Compile the bundle
            (results, _) = bundle.compile(log.clone(), &mut timer, mangle_cache.as_mut(), &mut linker::link_bundle);
        }
        timer.log(&log);
    }

    // Return the results
    let mut code = Vec::new();
    let mut source_map = Vec::new();
    let mut legal_comments = Vec::new();

    let mut shortest_abs_path: &[u8] = &[];
    for result in &results {
        if shortest_abs_path.is_empty() || result.abs_path.len() < shortest_abs_path.len() {
            shortest_abs_path = &result.abs_path;
        }
    }

    // Unpack the JavaScript file, the source map file, and the legal comments file
    let shortest_abs_path = shortest_abs_path.to_vec();
    for result in results {
        match result.abs_path.strip_prefix(shortest_abs_path.as_slice()) {
            Some(b"") => code = result.contents,
            Some(b".map") => source_map = result.contents,
            Some(b".LEGAL.txt") => legal_comments = result.contents,
            _ => {}
        }
    }

    // Only return the mangle cache for a successful build
    if log.has_errors() {
        mangle_cache = None;
    }

    let msgs = log.done();
    TransformResult {
        errors: convert_messages_to_public(logger::Error, &msgs, log_path_style),
        warnings: convert_messages_to_public(logger::Warning, &msgs, log_path_style),
        code,
        map: source_map,
        legal_comments,
        mangle_cache,
    }
}
