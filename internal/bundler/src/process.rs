//! Final import resolution, metadata, additional files, and top-level await.
use crate::*;
use go_std::strconv::quote;
use graph::InputFileRepr::{Copy, CSS, JS};
use logger::{make_line_column_tracker, MsgData};

impl Scanner<'_, '_> {
    pub(super) fn process_scanned_files(&mut self, entry_point_meta: &[graph::EntryPoint]) -> Vec<ScannerFile> {
        self.timer.begin("Process scanned files");
        // Build a set of entry point source indices for quick lookup
        let entries: HashMap<_, _> = entry_point_meta.iter().map(|e| (e.source_index, e)).collect();

        // Check for pretty-printed path collisions
        let mut collisions = HashMap::<_, Vec<usize>>::new();
        for (i, result) in self.results.iter().enumerate() {
            if result.ok {
                collisions.entry(result.file.input_file.source.pretty_paths.clone()).or_default().push(i)
            }
        }

        // Import attributes can result in the same file being imported multiple
        // times in different ways. If that happens, append the import attributes
        // to the pretty-printed file names to disambiguate them. This renaming
        // must happen before we construct the metafile JSON chunks below.
        for indices in collisions.values() {
            if indices.len() == 1 {
                continue;
            }
            for &i in indices {
                let source = Arc::make_mut(&mut self.results[i].file.input_file.source);
                let attrs = source.key_path.import_attributes.decode_into_array();
                if attrs.is_empty() {
                    continue;
                }
                let mut suffix = String::from(" with {");
                for (i, attr) in attrs.iter().enumerate() {
                    if i > 0 {
                        suffix.push(',')
                    }
                    suffix.push(' ');
                    if js_ast::is_identifier(&attr.key) {
                        suffix.push_str(&attr.key)
                    } else {
                        suffix.push_str(&String::from_utf8_lossy(&helpers::quote_single(attr.key.as_bytes(), false)))
                    }
                    suffix.push_str(": ");
                    suffix.push_str(&String::from_utf8_lossy(&helpers::quote_single(attr.value.as_bytes(), false)));
                }
                suffix.push_str(" }");
                source.pretty_paths.abs.push_str(&suffix);
                source.pretty_paths.rel.push_str(&suffix);
            }
        }

        // Automatically minify the metafile JSON if the bundle is really big
        if self.results.len() > 256 {
            self.options.metafile_format = config::MinifiedMetafile
        }

        // Now that all files have been scanned, process the final file import records
        for i in 0..self.results.len() {
            if !self.results[i].ok {
                continue;
            }
            // Note: Keep the file in its slot so self-imports see its original data.
            let source = self.results[i].file.input_file.source.clone();
            let is_js = matches!(self.results[i].file.input_file.repr, JS(_));
            let mut sb = Metadata::new(&self.options);
            let mut first = true;
            // Begin the metadata chunk
            if self.options.needs_metafile {
                sb.quote(source.pretty_paths.select(self.options.metafile_path_style).as_bytes());
                sb.text(": {\n      \"bytes\": ");
                sb.number(source.contents.len());
                sb.text(",\n      \"imports\": [");
            }

            // Don't try to resolve paths if we're not bundling
            if self.options.mode == config::ModeBundle {
                let mut records = std::mem::take(&mut self.results[i].import_records);
                let mut tracker = make_line_column_tracker(Some(&source));
                for (j, record) in records.iter_mut().enumerate() {
                    // Save the import attributes to the metafile
                    let mut with = Metadata::new(&self.options);
                    if self.options.needs_metafile {
                        if let Some(attrs) = record
                            .assert_or_with
                            .as_ref()
                            .filter(|a| a.keyword == ast::WithKeyword && !a.entries.is_empty())
                        {
                            with.text(",\n          \"with\": {");
                            for (index, entry) in attrs.entries.iter().enumerate() {
                                if index > 0 {
                                    with.text(",")
                                }
                                with.text("\n            ");
                                with.quote(&helpers::utf16_to_string(&entry.key));
                                with.text(": ");
                                with.quote(&helpers::utf16_to_string(&entry.value));
                            }
                            with.text("\n          }");
                        }
                        sb.text(if first { "\n        " } else { ",\n        " });
                        first = false;
                        sb.text("{\n          \"path\": ");
                    }
                    // Skip this import record if the previous resolver call failed
                    let Some(resolved) =
                        self.results[i].resolve_results[j].as_ref().filter(|_| record.source_index.is_valid())
                    else {
                        if self.options.needs_metafile {
                            sb.quote(&record.path.text);
                            sb.text(",\n          \"kind\": ");
                            sb.quote(record.kind.string_for_metafile().as_bytes());
                            sb.text(",\n          \"external\": true");
                            sb.data.push_str(&with.data);
                            sb.text("\n        }");
                        }
                        continue;
                    };
                    // Now that all files have been scanned, look for packages that are imported
                    // both with "import" and "require". Rewrite any imports that reference the
                    // "module" package.json field to the "main" package.json field instead.
                    //
                    // This attempts to automatically avoid the "dual package hazard" where a
                    // package has both a CommonJS module version and an ECMAScript module
                    // version and exports a non-object in CommonJS (often a function). If we
                    // pick the "module" field and the package is imported with "require" then
                    // code expecting a function will crash.
                    if resolved.path_pair.has_secondary() {
                        let mut secondary = resolved.path_pair.secondary.clone();
                        if secondary.namespace == "file" {
                            secondary.text = canonical_file_system_path_for_windows(&secondary.text)
                        }
                        if let Some(&visited) = self.visited.get(&secondary) {
                            record.source_index = ast::make_index32(visited)
                        }
                    }
                    // Generate metadata about each import
                    let other_index = record.source_index.get_index() as usize;
                    let other_result = &self.results[other_index];
                    let other = &other_result.file.input_file;
                    if self.options.needs_metafile {
                        sb.quote(other.source.pretty_paths.select(self.options.metafile_path_style).as_bytes());
                        sb.text(",\n          \"kind\": ");
                        sb.quote(record.kind.string_for_metafile().as_bytes());
                        sb.text(",\n          \"original\": ");
                        sb.quote(&record.path.text);
                        sb.data.push_str(&with.data);
                        sb.text("\n        }");
                    }
                    // Validate that imports with "assert { type: 'json' }" were imported
                    // with the JSON loader. This is done to match the behavior of these
                    // import assertions in a real JavaScript runtime. In addition, we also
                    // allow the copy loader since this is sort of like marking the path
                    // as external (the import assertions are kept and the real JavaScript
                    // runtime evaluates them, not us).
                    let path = || quote(other.source.pretty_paths.select(self.options.log_path_style).as_bytes());
                    let loader = || quote(config::LOADER_TO_STRING[other.loader as usize].as_bytes());
                    if record.flags.has(ast::ASSERT_TYPE_JSON)
                        && other_result.ok
                        && !matches!(other.loader, config::LoaderJSON | config::LoaderCopy)
                    {
                        let entry =
                            ast::find_assert_or_with_entry(&record.assert_or_with.as_ref().unwrap().entries, "type")
                                .unwrap();
                        let range =
                            js_lexer::range_of_import_assert_or_with(&source, entry, js_lexer::KeyAndValueRange);
                        let notes = vec![
                            tracker
                                .msg_data(range, "This import assertion requires the loader to be \"json\" instead:"),
                            MsgData {
                                text: concat!(
                                    "You need to either reconfigure esbuild to ensure that the loader for this file ",
                                    "is \"json\" or you need to remove this import assertion."
                                )
                                .into(),
                                ..Default::default()
                            },
                        ];
                        self.log.add_error_with_notes(
                            Some(&mut tracker),
                            record.range,
                            format!("The file {} was loaded with the {} loader", path(), loader()),
                            notes,
                        );
                    }

                    let mut error = |text: String, note: String| {
                        self.log.add_error_with_notes(
                            Some(&mut tracker),
                            record.range,
                            text,
                            vec![MsgData { text: note, ..Default::default() }],
                        )
                    };
                    let non_empty_js = matches!(&other.repr, JS(_)) && other.loader != config::LoaderEmpty;
                    match record.kind {
                        // Using a JavaScript file with CSS "composes" is not allowed
                        ast::ImportComposesFrom if non_empty_js => error(
                            format!("Cannot use \"composes\" with {}", path()),
                            format!(
                                "You can only use \"composes\" with CSS files and {} is not a CSS file (it was loaded with the {} loader).",
                                path(), loader()
                            ),
                        ),
                        // Using a JavaScript file with CSS "@import" is not allowed
                        ast::ImportAt if non_empty_js => error(
                            format!("Cannot import {} into a CSS file", path()),
                            format!(
                                "An \"@import\" rule can only be used to import another CSS file and {} is not a CSS file (it was loaded with the {} loader).",
                                path(), loader()
                            ),
                        ),
                        // Using a JavaScript or CSS file with CSS "url()" is not allowed
                        ast::ImportURL => match &other.repr {
                            CSS(_) => error(
                                format!("Cannot use {} as a URL", path()),
                                format!(
                                    "You can't use a \"url()\" token to reference a CSS file, and {} is a CSS file (it was loaded with the {} loader).",
                                    path(), loader()
                                ),
                            ),
                            JS(js) if js.ast.get().url_for_css.is_empty() && other.loader != config::LoaderEmpty => {
                                error(
                                    format!("Cannot use {} as a URL", path()),
                                    format!(
                                        "You can't use a \"url()\" token to reference the file {} because it was loaded with the {} loader, which doesn't provide a URL to embed in the resulting CSS.",
                                        path(), loader()
                                    ),
                                )
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                    // If the imported file uses the "copy" loader, then move it from
                    // "SourceIndex" to "CopySourceIndex" so we don't end up bundling it.
                    if matches!(other.repr, Copy(_)) {
                        record.copy_source_index = std::mem::take(&mut record.source_index);
                        continue;
                    }
                    // If an import from a JavaScript file targets a CSS file, generate a
                    // JavaScript stub to ensure that JavaScript files only ever import
                    // other JavaScript files.
                    if is_js {
                        if let CSS(css) = &other.repr {
                            let mut index = css.js_source_index;
                            if self.options.write_to_stdout {
                                self.log.add_error(
                                    Some(&mut tracker),
                                    record.range,
                                    format!(
                                        "Cannot import {} into a JavaScript file without an output path configured",
                                        path()
                                    ),
                                );
                            } else if !index.is_valid() {
                                let mut stub_key = other.source.key_path.clone();
                                if stub_key.namespace == "file" {
                                    stub_key.text = canonical_file_system_path_for_windows(&stub_key.text)
                                }
                                let mut stub = (*other.source).clone();
                                let loader = other.loader;
                                let n = self.allocate_source_index(stub_key, cache::SourceIndexJSStubForCSS);
                                stub.index = n;
                                let stub = Arc::new(stub);
                                // Note: The actual export object will be filled in by the linker.
                                let opts = clone_options(&self.options);
                                let opts = js_parser::options_from_config(&opts);
                                let tree = arena::Frozen::<cache::CachedJS>::new_with(
                                    (stub.clone(), opts.injected_files().to_vec(), opts.drop_labels().to_vec()),
                                    |a, (src, inj, labels)| {
                                        js_parser::lazy_export_ast(
                                            a,
                                            self.log.clone(),
                                            src,
                                            opts.clone_in_with(a, inj, labels),
                                            js_ast::Expr {
                                                data: js_ast::E::ENull(js_ast::ENull),
                                                ..Default::default()
                                            },
                                            None,
                                        )
                                    },
                                );
                                self.results[n as usize] = ParseResult {
                                    ok: true,
                                    file: ScannerFile {
                                        input_file: graph::InputFile {
                                            source: stub,
                                            loader,
                                            repr: JS(graph::InputJSRepr {
                                                ast: Arc::new(tree),
                                                import_records: None,
                                                css_source_index: record.source_index,
                                            }),
                                            ..Default::default()
                                        },
                                        ..Default::default()
                                    },
                                    ..Default::default()
                                };
                                index = ast::make_index32(n);
                                if let CSS(css) = &mut self.results[other_index].file.input_file.repr {
                                    css.js_source_index = index
                                }
                            }
                            record.source_index = index;
                            if !index.is_valid() {
                                continue;
                            }
                        }
                    }
                    // Warn about this import if it's a bare import statement without any
                    // imported names (i.e. a side-effect-only import) and the module has
                    // been marked as having no side effects.
                    //
                    // Except don't do this if this file is inside "node_modules" since
                    // it's a bug in the package and the user won't be able to do anything
                    // about it. Note that this can result in esbuild silently generating
                    // broken code. If this actually happens for people, it's probably worth
                    // re-enabling the warning about code inside "node_modules".
                    if record.flags.has(ast::WAS_ORIGINALLY_BARE_IMPORT)
                        && !self.options.ignore_dce_annotations
                        && !helpers::is_inside_node_modules(&source.key_path.text)
                    {
                        let module = &self.results[record.source_index.get_index() as usize].file.input_file;
                        // Do not warn if this is from a plugin, since removing the import
                        // would cause the plugin to not run, and running a plugin is a side
                        // effect.
                        //
                        // Do not warn if this has no side effects because the parsed AST
                        // is empty. This is the case for ".d.ts" files, for example.
                        if !matches!(
                            module.side_effects.kind,
                            graph::HasSideEffects
                                | graph::NoSideEffects_PureData_FromPlugin
                                | graph::NoSideEffects_EmptyAST
                        ) {
                            let mut notes = Vec::new();
                            let mut by = String::new();
                            if let Some(data) = &module.side_effects.data {
                                if !data.plugin_name.is_empty() {
                                    by = format!(" by plugin {}", quote(data.plugin_name.as_bytes()))
                                } else {
                                    let text = if data.is_side_effects_array_in_json {
                                        "It was excluded from the \"sideEffects\" array in the enclosing \"package.json\" file:"
                                    } else {
                                        "\"sideEffects\" is false in the enclosing \"package.json\" file:"
                                    };
                                    notes.push(
                                        make_line_column_tracker(data.source.as_deref()).msg_data(data.range, text),
                                    );
                                }
                            }
                            self.log.add_id_with_notes(
                                logger::MSG_ID_BUNDLER_IGNORED_BARE_IMPORT,
                                logger::Warning,
                                Some(&mut tracker),
                                record.range,
                                format!(
                                    "Ignoring this import because {} was marked as having no side effects{by}",
                                    quote(module.source.pretty_paths.select(self.options.log_path_style).as_bytes())
                                ),
                                notes,
                            );
                        }
                    }
                }
                records::install_records(&mut self.results[i].file.input_file.repr, records);
            }
            let file = &mut self.results[i].file;
            // End the metadata chunk
            if self.options.needs_metafile {
                if !first {
                    sb.text("\n      ")
                }
                sb.text("]");
                if let JS(js) = &file.input_file.repr {
                    match js.ast.get().exports_kind {
                        js_ast::ExportsCommonJS => sb.text(",\n      \"format\": \"cjs\""),
                        js_ast::ExportsESM => sb.text(",\n      \"format\": \"esm\""),
                        _ => {}
                    }
                }
                let attrs = source.key_path.import_attributes.decode_into_array();
                if !attrs.is_empty() {
                    sb.text(",\n      \"with\": {");
                    for (j, attr) in attrs.iter().enumerate() {
                        if j > 0 {
                            sb.text(",")
                        }
                        sb.text("\n        ");
                        sb.quote(attr.key.as_bytes());
                        sb.text(": ");
                        sb.quote(attr.value.as_bytes());
                    }
                    sb.text("\n      }");
                }
                sb.text("\n    }");
            }
            file.json_metadata_chunk = sb.data;
            // If this file is from the "file" or "copy" loaders, generate an additional file
            if !file.input_file.unique_key_for_additional_file.is_empty() {
                additional_file(
                    &mut file.input_file,
                    &self.options,
                    self.fs.as_ref(),
                    entries.get(&(i as u32)).copied(),
                );
            }
        }

        // Traverse the graph to check top-level await
        if self.iteratively_validate_tla() {
            self.report_invalid_tla()
        }

        // The linker operates on an array of files, so construct that now. This
        // can't be constructed earlier because we generate new parse results for
        // JavaScript stub files for CSS imports above.
        let files = self.results.drain(..).map(|r| if r.ok { r.file } else { ScannerFile::default() }).collect();
        self.timer.end("Process scanned files");
        files
    }
}

// Note: Minify the fixed format strings, never the interpolated values.
struct Metadata {
    data: String,
    format: config::MetafileFormat,
    ascii_only: bool,
}
impl Metadata {
    fn new(o: &config::Options<'_>) -> Self {
        Self { data: String::new(), format: o.metafile_format, ascii_only: o.ascii_only }
    }
    fn text(&mut self, text: &str) {
        self.data.push_str(std::str::from_utf8(&self.format.maybe_remove_whitespace(text.as_bytes())).unwrap())
    }
    fn number(&mut self, n: usize) {
        self.data.push_str(&n.to_string())
    }
    fn quote(&mut self, b: &[u8]) {
        self.data.push_str(std::str::from_utf8(&helpers::quote_for_json(b, self.ascii_only)).unwrap())
    }
}

fn additional_file(
    file: &mut graph::InputFile,
    o: &config::Options<'_>,
    fs: &dyn fs::FS,
    entry: Option<&graph::EntryPoint>,
) {
    let bytes = &file.source.contents;
    let mut template = &o.asset_path_template;
    // Use the entry path template instead of the asset path template if this
    // file is an entry point and uses the "copy" loader. With the "file" loader
    // the JS stub is the entry point, but with the "copy" loader the file is
    // the entry point itself.
    let entry = entry.filter(|_| file.loader == config::LoaderCopy);
    let mut custom: &[u8] = &[];
    if let Some(meta) = entry {
        template = &o.entry_path_template;
        custom = &meta.output_path;
    }

    // Add a hash to the file name to prevent multiple files with the same name
    // but different contents from colliding
    let mut hash = String::new();
    if config::has_placeholder(template, config::HashPlaceholder) {
        let mut h = xxhash::new();
        h.write(bytes);
        hash = hash_for_file_name(&h.sum(Vec::new()));
    }
    // This should use similar logic to how the linker computes output paths
    let (dir, base, ext) = if entry.is_some() && !o.abs_output_file.is_empty() {
        // If the output path was configured explicitly, use it verbatim
        let mut base = fs.base(o.abs_output_file.as_bytes());
        let ext = fs.ext(&base);
        base.truncate(base.len() - ext.len());
        (b"/".to_vec(), base, ext)
    } else {
        // Otherwise, derive the output path from the input path
        // Generate the input for the template
        let path = &file.source.key_path.text;
        let end = path.iter().rposition(|&b| b != b'/' && b != b'\\').map_or(0, |i| i + 1);
        let name = path[..end].rsplit(|&b| b == b'/' || b == b'\\').next().unwrap_or_default();
        // Match logger::platform_independent_path_dir_base_ext, including
        // its special handling of the compound CSS module extension.
        let ext = if name.ends_with(b".module.css") {
            b".module.css".to_vec()
        } else {
            name.iter().rposition(|&b| b == b'.').map_or_else(Vec::new, |i| name[i..].to_vec())
        };
        let (dir, base) = path_relative_to_outbase(file, o, fs, false, custom);
        (dir, base, ext)
    };
    // Apply the path template
    // Note: config::PathPlaceholders takes str, so expand directly to bytes
    // here to preserve non-UTF-8 directory names, stems and extensions.
    let mut rel = Vec::new();
    for part in template {
        rel.extend_from_slice(part.data.as_bytes());
        rel.extend_from_slice(match part.placeholder {
            config::DirPlaceholder => &dir,
            config::NamePlaceholder => &base,
            config::HashPlaceholder => hash.as_bytes(),
            config::ExtPlaceholder => ext.strip_prefix(b".").unwrap_or(&ext),
            config::NoPlaceholder => &[],
        });
    }
    rel.extend_from_slice(&ext);

    // Optionally add metadata about the file
    let mut meta = Metadata::new(o);
    if o.needs_metafile {
        let path = file.source.pretty_paths.select(o.metafile_path_style).as_bytes();
        meta.text("{\n      \"imports\": [],\n      \"exports\": [],\n      ");
        if entry.is_some() {
            meta.text("\"entryPoint\": ");
            meta.quote(path);
            meta.text(",\n      ");
        }
        meta.text("\"inputs\": {\n        ");
        meta.quote(path);
        meta.text(": {\n          \"bytesInOutput\": ");
        meta.number(bytes.len());
        meta.text("\n        }\n      },\n      \"bytes\": ");
        meta.number(bytes.len());
        meta.text("\n    }");
    }
    // Generate the additional file to copy into the output directory
    file.additional_files = vec![graph::OutputFile {
        abs_path: fs.join(&[o.abs_output_dir.as_bytes(), &rel]),
        contents: bytes.to_vec(),
        json_metadata_chunk: meta.data,
        can_be_merged: true,
        ..Default::default()
    }];
}

impl Scanner<'_, '_> {
    fn iteratively_validate_tla(&mut self) -> bool {
        let mut pass = 1;
        let mut has_tla = false;
        // Iterate until a fixed point has been reached to handle graph cycles
        loop {
            let mut changed = false;
            for index in 0..self.results.len() {
                self.recursively_validate_tla(index as u32, pass, &mut changed);
            }
            if !changed {
                return has_tla;
            }
            pass += 1;
            has_tla = true;
        }
    }

    fn recursively_validate_tla(&mut self, source_index: u32, pass: u32, changed: &mut bool) -> TlaCheck {
        let i = source_index as usize;
        let result = &mut self.results[i];
        // Use a "pass" integer instead of a separate "visited" set
        if result.ok && result.tla_check.pass != pass {
            result.tla_check.pass = pass;
            if let JS(js) = &result.file.input_file.repr {
                let tree = js.ast.clone();
                let records_override = js.import_records.clone();
                let tree = tree.get();
                let records = records_override.as_deref().unwrap_or(&tree.import_records);
                // If this module contains top-level await, set its parent to itself
                if tree.live_top_level_await_keyword.len > 0 && result.tla_check.parent.get_index() != source_index {
                    result.tla_check.parent = ast::make_index32(source_index);
                    result.tla_check.depth = ast::make_index32(1);
                    *changed = true;
                }
                // Check all import statements and require calls (only import statements are valid)
                for (j, record) in records.iter().enumerate() {
                    if record.source_index.is_valid() && matches!(record.kind, ast::ImportRequire | ast::ImportStmt) {
                        let parent = self.recursively_validate_tla(record.source_index.get_index(), pass, changed);
                        let check = &mut self.results[i].tla_check;
                        // Track the shallowest top-level await parent (used to report invalid import chains later on)
                        if record.kind == ast::ImportStmt && parent.depth.get_index() < check.depth.get_index() - 1 {
                            check.parent = record.source_index;
                            check.depth = ast::make_index32(parent.depth.get_index() + 1);
                            check.import_record_index = j as u32;
                            *changed = true;
                        }
                    }
                }
            }
        }
        self.results[i].tla_check
    }

    fn report_invalid_tla(&mut self) {
        for i in 0..self.results.len() {
            let result = &self.results[i];
            if !result.ok || !result.tla_check.parent.is_valid() {
                continue;
            }
            let JS(js) = &result.file.input_file.repr else { continue };
            let style = self.options.log_path_style;
            let pretty = |p: &logger::PrettyPaths| quote(p.select(style).as_bytes());
            for record in js.import_records() {
                // Require of a top-level await chain is forbidden
                if record.kind == ast::ImportRequire
                    && record.source_index.is_valid()
                    && self.results[record.source_index.get_index() as usize].tla_check.parent.is_valid()
                {
                    let mut notes = Vec::new();
                    let mut tla = logger::PrettyPaths::default();
                    let mut index = record.source_index.get_index() as usize;
                    let imported = &self.results[index].file.input_file.source.pretty_paths;
                    // Build up a chain of relevant notes for all of the imports
                    loop {
                        let parent = &self.results[index];
                        let file = &parent.file.input_file;
                        let JS(repr) = &file.repr else { unreachable!() };
                        let tree = repr.ast.get();
                        let mut tracker = make_line_column_tracker(Some(&file.source));
                        if tree.live_top_level_await_keyword.len > 0 {
                            tla = file.source.pretty_paths.clone();
                            notes.push(tracker.msg_data(
                                tree.live_top_level_await_keyword,
                                format!("The top-level await in {} is here:", pretty(&tla)),
                            ));
                            break;
                        }
                        if !parent.tla_check.parent.is_valid() {
                            notes.push(MsgData { text: "unexpected invalid index".into(), ..Default::default() });
                            break;
                        }
                        index = parent.tla_check.parent.get_index() as usize;
                        notes.push(tracker.msg_data(
                            repr.import_records()[parent.tla_check.import_record_index as usize].range,
                            format!(
                                "The file {} imports the file {} here:",
                                pretty(&file.source.pretty_paths),
                                pretty(&self.results[index].file.input_file.source.pretty_paths)
                            ),
                        ));
                    }
                    let text = if *imported == tla {
                        format!(
                            "This require call is not allowed because the imported file {} contains a top-level await",
                            pretty(imported)
                        )
                    } else {
                        format!("This require call is not allowed because the transitive dependency {} contains a top-level await",pretty(&tla))
                    };
                    let mut tracker = make_line_column_tracker(Some(&result.file.input_file.source));
                    self.log.add_error_with_notes(Some(&mut tracker), record.range, text, notes);
                }
            }
            // Make sure that if we wrap this module in a closure, the closure is also
            // async. This happens when you call "import()" on this module and code
            // splitting is off.
            self.results[i].file.is_async_or_has_async_dependency = true;
        }
    }
}
