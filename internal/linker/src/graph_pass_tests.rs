use crate::*;
use std::sync::Arc;
use types::{ChunkInfo, ChunkRepr, LinkerContext};

fn source(index: u32, text: &[u8]) -> Arc<logger::Source> {
    let name = format!("file{index}");
    Arc::new(logger::Source {
        index,
        identifier_name: name.clone(),
        key_path: logger::Path { text: name.as_bytes().to_vec(), namespace: "file".into(), ..Default::default() },
        pretty_paths: logger::PrettyPaths { rel: name.clone(), abs: name },
        contents: text.to_vec().into(),
    })
}

fn js_input<'a>(index: u32, text: &[u8], options: &'a config::Options<'a>) -> graph::InputFile {
    let source = source(index, text);
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let (ast, ok) = cache::JSCache::new().parse(&log, &source, &js_parser::options_from_config(options));
    assert!(ok, "{text:?}: {:?}", log.done());
    graph::InputFile {
        source,
        loader: config::LoaderJS,
        repr: graph::InputFileRepr::JS(graph::InputJSRepr {
            ast,
            import_records: None,
            css_source_index: Default::default(),
        }),
        ..Default::default()
    }
}

#[allow(dead_code)]
fn css_input(index: u32, text: &[u8], options: &config::Options<'_>) -> graph::InputFile {
    let source = source(index, text);
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let ast =
        cache::CSSCache::new().parse(&log, &source, css_parser::options_from_config(config::LoaderLocalCSS, options));
    graph::InputFile {
        source,
        loader: config::LoaderLocalCSS,
        repr: graph::InputFileRepr::CSS(graph::InputCSSRepr {
            ast,
            import_records: None,
            js_source_index: Default::default(),
        }),
        ..Default::default()
    }
}

fn with_context(
    files: &[graph::InputFile],
    entries: &[u32],
    options: &config::Options<'_>,
    run: impl FnOnce(&mut LinkerContext<'_, '_>),
) {
    with_scan_context(files, entries, options, |c, _| run(c));
}

fn with_scan_context(
    files: &[graph::InputFile],
    entries: &[u32],
    options: &config::Options<'_>,
    run: impl for<'g> FnOnce(&mut LinkerContext<'g, '_>, &'g mut ScanStorage<'g>),
) {
    with_ordered_context(files, entries, options, (0..files.len() as u32).collect(), run);
}

fn with_ordered_context(
    files: &[graph::InputFile],
    entries: &[u32],
    options: &config::Options<'_>,
    reachable: Vec<u32>,
    run: impl for<'g> FnOnce(&mut LinkerContext<'g, '_>, &'g mut ScanStorage<'g>),
) {
    let arena = arena::Arena::new();
    let mut timer = helpers::Timer::default();
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/");
    let res = resolver::new_resolver(
        config::BuildCall,
        fs.clone(),
        log.clone(),
        Arc::new(cache::make_cache_set()),
        &mut config::Options::default(),
    );
    let entries: Vec<_> =
        entries.iter().map(|&source_index| graph::EntryPoint { source_index, ..Default::default() }).collect();
    // Keep the fixture's invariant Options lifetime local to the link.
    let options = &config::Options {
        mode: options.mode,
        output_format: options.output_format,
        tree_shaking: options.tree_shaking,
        code_splitting: options.code_splitting,
        minify_identifiers: options.minify_identifiers,
        minify_syntax: options.minify_syntax,
        minify_whitespace: options.minify_whitespace,
        ignore_dce_annotations: options.ignore_dce_annotations,
        profiler_names: options.profiler_names,
        unsupported_js_features: options.unsupported_js_features,
        original_target_env: options.original_target_env.clone(),
        global_name: options.global_name.clone(),
        platform: options.platform,
        public_path: options.public_path.clone(),
        abs_output_dir: options.abs_output_dir.clone(),
        ..Default::default()
    };
    let mut storage = ScanStorage::default();
    let mut c = LinkerContext {
        alloc: arena.alloc(),
        options,
        timer: &mut timer,
        log,
        fs,
        res: &res,
        graph: graph::clone_linker_graph(files, reachable, &entries, options.code_splitting),
        chunks: Vec::new(),
        cycle_detector: Vec::new(),
        data_for_source_maps: &|| Arc::default(),
        unique_key_prefix: "KEY".into(),
        unique_key_prefix_bytes: b"KEY".to_vec(),
        mangled_props: Default::default(),
        unbound_module_ref: ast::INVALID_REF,
        cjs_runtime_ref: Default::default(),
        esm_runtime_ref: Default::default(),
    };
    run(&mut c, &mut storage);
}

fn chunk<'a>(index: usize) -> ChunkInfo<'a> {
    ChunkInfo {
        unique_key: format!("KEY{index}").into_bytes(),
        files_with_parts_in_chunk: Default::default(),
        entry_bits: Default::default(),
        cross_chunk_imports: Vec::new(),
        chunk_repr: ChunkRepr::JS(Box::default()),
        final_template: Vec::new(),
        final_rel_path: Vec::new(),
        external_legal_comments: Vec::new(),
        isolated_hash: Vec::new(),
        json_metadata_chunk_callback: None,
        output_source_map: Default::default(),
        intermediate_output: Default::default(),
        entry_point_bit: 0,
        source_index: 0,
        is_entry_point: false,
        is_executable: false,
    }
}

fn encoded(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in bytes {
        write!(out, "{b:02x}").unwrap();
    }
    out
}
fn decoded(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn chunk_cycles_golden() {
    with_context(&[], &[], &Default::default(), |c| {
        let mut count = 0;
        for line in include_str!("../tests/golden/linker.tsv").lines().filter(|line| line.starts_with("cycle\t")) {
            let fields: Vec<_> = line.split('\t').collect();
            let mut n: usize = fields[1].parse().unwrap();
            let log = logger::new_defer_log(logger::DeferLogAll, None);
            if n & 1 != 0 {
                log.add_error(None, Default::default(), "prior error");
            }
            c.log = linker_graph::wrapped_log(log.clone());
            c.chunks = (0..3).map(chunk).collect();
            for i in 0..3 {
                for j in 0..3 {
                    if i == j {
                        continue;
                    }
                    if n % 3 != 0 {
                        let import_kind = if n % 3 == 2 { ast::ImportDynamic } else { ast::ImportStmt };
                        c.chunks[i].cross_chunk_imports.push(types::ChunkImport { chunk_index: j as u32, import_kind });
                    }
                    n /= 3;
                }
            }
            c.enforce_no_cyclic_chunk_imports();
            assert_eq!(c.log.has_errors().to_string(), fields[2], "{line}");
            assert_eq!(log.has_errors().to_string(), fields[3], "{line}");
            if c.log.has_errors() {
                assert!(log
                    .done()
                    .iter()
                    .any(|msg| msg.data.text == "Internal error: generated chunks contain a circular import"));
            }
            count += 1;
        }
        assert_eq!(count, 729);
    });
}

#[test]
fn property_mangling_golden() {
    let mut count = 0;
    for line in include_str!("../tests/golden/linker.tsv").lines().filter(|line| line.starts_with("mangle\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        let mask: usize = fields[1].parse().unwrap();
        let options = config::Options {
            mode: config::ModeBundle,
            mangle_props: Some(config::Regexp::compile("_$").unwrap()),
            reserve_props: Some(config::Regexp::compile("^keep").unwrap()),
            mangle_quoted: mask & 1 != 0,
            minify_identifiers: mask & 2 != 0,
            ..Default::default()
        };
        let files = [
            js_input(0, b"x.runtime_;", &options),
            js_input(1, &decoded(fields[2]), &options),
            js_input(2, &decoded(fields[3]), &options),
        ];
        with_context(&files, &[], &options, |c| {
            if mask & 4 != 0 {
                c.graph.reachable_files.swap(1, 2);
                c.graph.stable_source_indices.swap(1, 2);
            }
            let mut cache = (mask & 8 != 0).then(|| {
                config::MangleCache::from([
                    (b"cached_".to_vec(), Some(b"d".to_vec())),
                    (b"never_".to_vec(), None),
                    (b"escaped_".to_vec(), Some(vec![255])),
                ])
            });
            c.mangle_props(cache.as_mut());
            let mut entries = Vec::new();
            for (r, name) in &c.mangled_props {
                entries.push(format!("{}.{}={}", r.source_index, r.inner_index, encoded(name)));
            }
            for (k, v) in cache.unwrap_or_default() {
                entries.push(match v {
                    None => format!("!{}", encoded(&k)),
                    Some(v) => format!("{}:{}", encoded(&k), encoded(&v)),
                });
            }
            for &i in &c.graph.reachable_files {
                let graph::LinkerRepr::JS(js) = &c.graph.files[i as usize].repr else { panic!() };
                for (name, &r) in &js.ast.mangled_props {
                    let target = ast::follow_symbols(&c.graph.symbols, r);
                    entries.push(format!("{i}/{}>{}.{}", encoded(name), target.source_index, target.inner_index));
                }
            }
            entries.sort();
            assert_eq!(entries.join(","), fields[4], "mask {mask}");
        });
        count += 1;
    }
    assert_eq!(count, 64);
}

// Resolve records before freezing so CloneLinkerGraph can discover dynamic entries.
fn pipeline_input<'a>(index: u32, text: &[u8], options: &'a config::Options<'a>) -> graph::InputFile {
    pipeline_input_with_len(index, text, options, None)
}

fn pipeline_input_with_len<'a>(
    index: u32,
    text: &[u8],
    options: &'a config::Options<'a>,
    keyword_len: Option<i32>,
) -> graph::InputFile {
    let source = source(index, text);
    let opts = js_parser::options_from_config(options);
    let ast = arena::Frozen::<cache::CachedJS>::new_with(source.clone(), |alloc, source| {
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let (mut tree, ok) = js_parser::parse(alloc, log.clone(), source, opts.clone_in_with(alloc, &[], &[]));
        assert!(ok, "{:?}", log.done());
        if let Some(len) = keyword_len {
            tree.export_keyword.len = len;
        }
        for record in &mut tree.import_records {
            if let Ok(target) = std::str::from_utf8(&record.path.text).unwrap().parse() {
                record.source_index = ast::make_index32(target);
            }
        }
        tree
    });
    graph::InputFile {
        source,
        loader: config::LoaderJS,
        repr: graph::InputFileRepr::JS(graph::InputJSRepr {
            ast: Arc::new(ast),
            import_records: None,
            css_source_index: Default::default(),
        }),
        ..Default::default()
    }
}

// The sibling pass owns computeChunks. Reconstruct just its JS partitions
// from the reachability bits. Go's oracle calls the real computeChunks.
fn js_partitions(c: &mut LinkerContext<'_, '_>) {
    let entries = c.graph.entry_points();
    let mut partitions = std::collections::BTreeMap::new();
    for (bit, entry) in entries.iter().enumerate() {
        let mut bits = helpers::new_bit_set(entries.len());
        bits.set_bit(bit);
        let mut ch = chunk(0);
        ch.entry_point_bit = bit;
        ch.source_index = entry.source_index;
        ch.is_entry_point = true;
        ch.entry_bits = bits.clone();
        partitions.insert(bits.string().to_vec(), ch);
    }
    for &i in &c.graph.reachable_files {
        let file = &c.graph.files[i as usize];
        if file.is_live {
            let ch = partitions.entry(file.entry_bits.string().to_vec()).or_insert_with(|| {
                let mut ch = chunk(0);
                ch.entry_bits = file.entry_bits.clone();
                ch
            });
            ch.files_with_parts_in_chunk.insert(i, true);
        }
    }
    for (i, mut ch) in partitions.into_values().enumerate() {
        ch.unique_key = format!("KEYC{i:08}").into_bytes();
        if ch.is_entry_point {
            c.graph.files[ch.source_index as usize].entry_point_chunk_index = i as u32;
        }
        c.chunks.push(ch);
    }
}

fn graph_state(c: &LinkerContext<'_, '_>) -> String {
    use linker_graph_match::LinkerFileExt;
    use std::fmt::Write;
    let mut b = String::new();
    for (i, file) in c.graph.files.iter().enumerate() {
        let js = file.js();
        let m = &js.meta;
        write!(
            b,
            "F{i}:{}/{}/{}/{}/{}/{}/{}/{}/{}/{}",
            file.is_live,
            encoded(file.entry_bits.string()),
            file.distance_from_entry_point,
            js.exports_kind as u8,
            m.wrap as u8,
            m.needs_exports_variable,
            m.force_include_exports_for_entry_point,
            m.needs_export_symbol_from_runtime,
            m.wrapper_part_index.get_index(),
            m.entry_point_part_index.get_index()
        )
        .unwrap();
        for name in &m.sorted_and_filtered_export_aliases {
            let r = m.resolved_exports[name].r#ref;
            write!(b, "={name}:{}.{}", r.source_index, r.inner_index).unwrap();
        }
        for r in &js.import_records {
            write!(b, "@{}:{}/{}", std::str::from_utf8(&r.path.text).unwrap(), r.source_index.get_index(), r.flags.0)
                .unwrap();
        }
        for p in &js.parts {
            let mut deps: Vec<_> =
                p.dependencies.iter().map(|d| format!("{}.{}", d.source_index, d.part_index)).collect();
            deps.sort();
            write!(b, ";{}:{}", p.is_live, deps.join(",")).unwrap();
        }
        for (k, s) in c.graph.symbols.symbols_for_source[i].iter().enumerate() {
            if s.chunk_index.is_valid() {
                write!(b, "${}:{}", k, s.chunk_index.get_index()).unwrap();
            }
        }
    }
    fn items(b: &mut String, list: &[js_ast::ClauseItem<'_>]) {
        for item in list {
            let r = item.name.r#ref;
            write!(b, "={}:{}.{}", item.alias, r.source_index, r.inner_index).unwrap();
        }
    }
    for (i, ch) in c.chunks.iter().enumerate() {
        write!(b, "C{i}:{}", encoded(ch.entry_bits.string())).unwrap();
        for im in &ch.cross_chunk_imports {
            write!(b, "/{}.{}", im.import_kind as u8, im.chunk_index).unwrap();
        }
        let ChunkRepr::JS(js) = &ch.chunk_repr else { panic!() };
        for s in &js.cross_chunk_prefix_stmts {
            let js_ast::S::SImport(im) = &s.data else { panic!() };
            write!(b, "I{}", im.import_record_index).unwrap();
            if let Some(list) = &im.items {
                b.push('+');
                items(&mut b, list);
            }
        }
        for s in &js.cross_chunk_suffix_stmts {
            let js_ast::S::SExportClause(e) = &s.data else { panic!() };
            b.push('E');
            items(&mut b, &e.items);
        }
    }
    for m in c.log.done() {
        write!(b, "M{}.{}", m.kind as u8, m.id.0).unwrap();
        for d in std::iter::once(m.data).chain(m.notes) {
            write!(b, ":{}", encoded(d.text.as_bytes())).unwrap();
            if let Some(l) = d.location {
                write!(b, "/{}.{}.{}.{}.{}", l.file.rel, l.line, l.column, l.length, encoded(l.suggestion.as_bytes()))
                    .unwrap();
            }
        }
    }
    b
}

#[test]
fn pipeline_golden() {
    let mut count = 0;
    for (line_no, line) in
        include_str!("../tests/golden/linker.tsv").lines().enumerate().filter(|(_, l)| l.starts_with("pipeline\t"))
    {
        let fields: Vec<_> = line.split('\t').collect();
        let mask: usize = fields[1].parse().unwrap();
        let mut o = config::Options {
            mode: config::ModeBundle,
            tree_shaking: mask & 1 != 0,
            code_splitting: mask & 2 != 0,
            minify_identifiers: mask & 4 != 0,
            minify_syntax: mask & 4 != 0,
            output_format: config::FormatESModule,
            profiler_names: mask & 8 != 0,
            ignore_dce_annotations: mask & 16 != 0,
            ..Default::default()
        };
        if !o.code_splitting && mask & 8 != 0 {
            o.output_format = config::FormatCommonJS;
            if mask & 16 != 0 {
                o.output_format = config::FormatIIFE;
                if mask & 4 != 0 {
                    o.global_name.push("lib".into());
                }
            }
        }
        let sources = &fields[2..fields.len() - 1];
        let mut files: Vec<_> = sources
            .iter()
            .enumerate()
            .map(|(i, s)| {
                pipeline_input_with_len(
                    i as u32,
                    s.as_bytes(),
                    &o,
                    (i == 1 && s.starts_with("export const a=1;")).then_some((mask % 3) as i32 - 1),
                )
            })
            .collect();
        if mask & 8 != 0 {
            files[3].side_effects.kind = graph::NoSideEffects_PackageJSON;
        }
        let entries: &[u32] = if o.code_splitting { &[1, 2] } else { &[1] };
        let mut reachable: Vec<_> = (0..files.len() as u32).collect();
        if mask & 16 != 0 {
            reachable[1..].reverse();
        }
        with_ordered_context(&files, entries, &o, reachable, |c, storage| {
            let entries: Vec<_> =
                entries.iter().map(|&source_index| graph::EntryPoint { source_index, ..Default::default() }).collect();
            assert!(c.prepare_entry_points(&entries).is_empty());
            c.scan_imports_and_exports(storage);
            if !c.log.has_errors() {
                c.tree_shaking_and_code_splitting();
                if o.code_splitting {
                    js_partitions(c);
                }
                c.compute_cross_chunk_dependencies();
                c.enforce_no_cyclic_chunk_imports();
            }
            assert_eq!(graph_state(c), *fields.last().unwrap(), "line {}, mask {mask}: {sources:?}", line_no + 1);
        });
        count += 1;
    }
    assert_eq!(count, 640);
}

fn css_connect(c: &mut crate::types::LinkerContext<'_, '_>) {
    for (i, file) in c.graph.files.iter_mut().enumerate() {
        if i == 4 || i == 5 {
            let graph::LinkerRepr::JS(js) = &mut file.repr else { panic!() };
            js.css_source_index = ast::make_index32(i as u32 + 2);
        }
        for record in file.repr.import_records_mut().unwrap() {
            if let Ok(index) = std::str::from_utf8(&record.path.text).unwrap().parse::<u32>() {
                record.source_index = ast::make_index32(index);
            } else if record.path.text == b"empty" {
                record.flags |= ast::WAS_LOADED_WITH_EMPTY_LOADER;
            }
        }
    }
}

fn css_order_snapshot(c: &mut crate::types::LinkerContext<'_, '_>) -> String {
    use std::fmt::Write as _;
    let mut result = String::new();
    let order = c.find_imported_css_files_in_js_order(1);
    for index in &order {
        write!(result, "{index},").unwrap();
    }
    for entry in c.find_imported_files_in_css_order(&order) {
        write!(result, "|{}:{}:{}", entry.kind as u8, entry.source_index, encoded(&entry.external_path.text)).unwrap();
        for names in entry.layers {
            result.push('/');
            for name in names {
                write!(result, ".{}", encoded(name)).unwrap();
            }
        }
        for cond in entry.conditions {
            write!(
                result,
                "({:x},{:x},{:x})",
                css_ast::hash_tokens(0, &cond.layers),
                css_ast::hash_tokens(0, &cond.supports),
                css_ast::hash_media_queries(0, &cond.queries)
            )
            .unwrap();
        }
        for record in entry.condition_import_records {
            write!(result, "@{}:{}", record.kind as u8, encoded(&record.path.text)).unwrap();
        }
    }
    let mut used = std::collections::HashMap::from([
        (b"a".to_vec(), true),
        (b"file6_x".to_vec(), true),
        (b"file6_x2".to_vec(), true),
        (b"file7_x".to_vec(), true),
    ]);
    c.mangle_local_css(&mut used);
    for (i, symbols) in c.graph.symbols.symbols_for_source.iter().enumerate() {
        for j in 0..symbols.len() {
            let r = ast::Ref { source_index: i as u32, inner_index: j as u32 };
            if let Some(name) = c.mangled_props.get(&r) {
                write!(result, "#{i}.{j}={}", encoded(name)).unwrap();
            }
        }
    }
    result
}

fn css_diagnostics(log: &logger::Log) -> String {
    use std::fmt::Write as _;
    let mut result = String::new();
    for msg in log.done() {
        write!(result, "|{}.{}", msg.kind as u8, msg.id.0).unwrap();
        for data in std::iter::once(msg.data).chain(msg.notes) {
            write!(result, "/{}", encoded(data.text.as_bytes())).unwrap();
            if let Some(loc) = data.location {
                write!(
                    result,
                    "@{}:{}:{}:{}:{}",
                    loc.file.rel,
                    loc.line,
                    loc.column,
                    loc.length,
                    encoded(&loc.line_text)
                )
                .unwrap();
            }
        }
    }
    result
}

#[test]
fn css_order_golden() {
    let mut count = 0;
    for (n, line) in include_str!("../tests/golden/linker.tsv").lines().enumerate() {
        if !line.starts_with("css\t") {
            continue;
        }
        let fields: Vec<_> = line.split('\t').collect();
        let options = config::Options {
            mode: config::ModeBundle,
            minify_identifiers: fields[2].parse().unwrap(),
            ..Default::default()
        };
        let files: Vec<_> = fields[3]
            .split(',')
            .enumerate()
            .map(|(i, s)| {
                let text = decoded(s);
                if i == 0 || (fields[1] == "order" && i < 6) {
                    js_input(i as u32, &text, &options)
                } else {
                    css_input(i as u32, &text, &options)
                }
            })
            .collect();
        match fields[1] {
            "order" => with_context(&files, &[1], &options, |c| {
                css_connect(c);
                assert_eq!(css_order_snapshot(c), fields[4], "CSS order, golden line {}", n + 1);
            }),
            "compose" => with_scan_context(&files, &[1], &options, |c, storage| {
                css_connect(c);
                c.scan_imports_and_exports(storage);
                assert_eq!(css_diagnostics(&c.log), fields[4], "CSS composes, golden line {}", n + 1);
            }),
            other => panic!("unknown CSS case {other}"),
        }
        count += 1;
    }
    assert!(count >= 379);
}

fn with_match_context(
    sources: &[&str],
    in_package: bool,
    ts: bool,
    env: &str,
    run: impl FnOnce(&mut LinkerContext<'_, '_>),
) {
    use linker_graph_match::LinkerFileExt;
    let options = config::Options {
        mode: config::ModeBundle,
        output_format: config::FormatESModule,
        tree_shaking: true,
        ts: config::TSOptions { parse: ts, ..Default::default() },
        original_target_env: env.to_owned(),
        code_splitting: true,
        ..Default::default()
    };
    let mut files = vec![graph::InputFile::default()];
    for (j, source) in sources.iter().enumerate() {
        let mut file = js_input(j as u32 + 1, source.as_bytes(), &options);
        if ts {
            file.loader = config::LoaderTS;
        }
        files.push(file);
    }
    if in_package {
        Arc::make_mut(&mut files[1].source).key_path.text = b"/node_modules/pkg/a.js".to_vec();
    }
    with_context(&files, &[1, 2], &options, |c| {
        c.log = logger::new_defer_log(logger::DeferLogAll, None);
        for (i, file) in c.graph.files.iter_mut().enumerate().skip(1) {
            let repr = file.js_mut();
            for record in &mut repr.import_records {
                if let [digit @ b'1'..=b'4'] = record.path.text.as_slice() {
                    record.source_index = ast::make_index32((digit - b'0') as u32);
                }
            }
            repr.meta.resolved_export_star = Some(Box::new(graph::ExportData {
                source_index: i as u32,
                r#ref: repr.ast.exports_ref,
                ..Default::default()
            }));
        }
        run(c);
    });
}

fn match_messages(out: &mut String, log: &logger::Log) {
    use std::fmt::Write;
    for msg in log.done() {
        write!(out, "|{}.{}", msg.kind as u8, msg.id.0).unwrap();
        for data in std::iter::once(msg.data).chain(msg.notes) {
            write!(out, "/{}", data.text).unwrap();
            if let Some(loc) = data.location {
                write!(out, "@{}.{}.{}.{}={}", loc.file.rel, loc.line, loc.column, loc.length, loc.suggestion).unwrap();
            }
        }
    }
}

#[test]
fn match_import_golden() {
    use linker_graph_match::LinkerFileExt;
    use std::fmt::Write;
    let mut count = 0;
    for line in include_str!("../tests/golden/linker.tsv").lines().filter(|line| line.starts_with("match\timport\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        let mask: u32 = fields[2].parse().unwrap();
        let n = fields[3].parse().unwrap();
        with_match_context(&fields[4..8], mask & 2 != 0, false, "", |c| {
            c.has_dynamic_exports_due_to_export_star(2, &mut Default::default());
            c.add_exports_for_export_star(2, &mut Vec::new());
            let mut refs = Vec::new();
            for (&r, named) in &c.graph.files[1].js().named_imports {
                if !named.alias_is_star {
                    c.graph.symbols.get_mut(r).use_count_estimate = n;
                }
                refs.push(r);
            }
            refs.sort_by_key(|r| r.inner_index);
            c.match_imports_with_exports_for_file(1);
            let mut out = String::new();
            for r in refs {
                let symbol = c.graph.symbols.get(r);
                write!(out, "s{}:{}", r.inner_index, symbol.import_item_status as u8).unwrap();
                if let Some(alias) = &symbol.namespace_alias {
                    write!(
                        out,
                        "={}.{}/{}",
                        alias.namespace_ref.source_index,
                        alias.namespace_ref.inner_index,
                        String::from_utf8_lossy(alias.alias)
                    )
                    .unwrap();
                }
                if let Some(bound) = c.graph.files[1].js().meta.imports_to_bind.get(&r) {
                    write!(out, ">{}.{}", bound.source_index, bound.r#ref.inner_index).unwrap();
                    for dep in &bound.re_exports {
                        write!(out, "+{}.{}", dep.source_index, dep.part_index).unwrap();
                    }
                }
            }
            match_messages(&mut out, &c.log);
            assert_eq!(out, fields[8], "{line}");
        });
        count += 1;
    }
    assert_eq!(count, 192);
}

#[test]
fn match_distance_golden() {
    use linker_graph_match::LinkerFileExt;
    let mut count = 0;
    for line in include_str!("../tests/golden/linker.tsv").lines().filter(|line| line.starts_with("match\tdistance\t"))
    {
        let fields: Vec<_> = line.split('\t').collect();
        let previous = fields[3].parse().unwrap();
        let distance = fields[4].parse().unwrap();
        let mask: u32 = fields[5].parse().unwrap();
        with_match_context(&[fields[2], "alert(2)"], false, false, "", |c| {
            c.graph.files[2].is_live = mask & 2 != 0;
            let root = &mut c.graph.files[1];
            root.is_live = true;
            root.distance_from_entry_point = previous;
            if mask & 1 != 0 {
                root.entry_bits.set_bit(0);
            }
            let external = c.is_external_dynamic_import(&c.graph.files[1].js().import_records[0], 1);
            c.mark_file_reachable_for_code_splitting(1, 0, distance);
            let root = &c.graph.files[1];
            let child = &c.graph.files[2];
            let out = format!(
                "{external},{},{},{},{}",
                root.distance_from_entry_point,
                encoded(root.entry_bits.string()),
                child.distance_from_entry_point,
                encoded(child.entry_bits.string()),
            );
            assert_eq!(out, fields[6], "{line}");
        });
        count += 1;
    }
    assert_eq!(count, 560);
}

#[test]
fn match_typescript_golden() {
    use linker_graph_match::LinkerFileExt;
    use std::fmt::Write;
    let mut count = 0;
    for line in include_str!("../tests/golden/linker.tsv").lines().filter(|line| line.starts_with("match\ttype\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        with_match_context(&fields[3..5], false, fields[2] == "true", "", |c| {
            c.match_imports_with_exports_for_file(1);
            let repr = c.graph.files[1].js();
            let mut out = format!("{}/{}", repr.named_imports.len(), repr.meta.imports_to_bind.len());
            let mut refs: Vec<_> = repr.meta.is_probably_type_script_type.keys().collect();
            refs.sort();
            for r in refs {
                write!(out, "+{}", r.inner_index).unwrap();
            }
            match_messages(&mut out, &c.log);
            assert_eq!(out, fields[5], "{line}");
        });
        count += 1;
    }
    assert_eq!(count, 32);
}

#[test]
fn match_arbitrary_name_golden() {
    let mut count = 0;
    for line in include_str!("../tests/golden/linker.tsv").lines().filter(|line| line.starts_with("match\tname\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        let source = fields[5];
        with_match_context(&[source, "export {}"], false, false, fields[4], |c| {
            let loc = logger::Loc { start: source.find('"').unwrap() as i32 };
            c.maybe_forbid_arbitrary_module_namespace_identifier(fields[2], 1, loc, fields[3]);
            let mut out = String::new();
            match_messages(&mut out, &c.log);
            assert_eq!(out, fields[6], "{line}");
        });
        count += 1;
    }
    assert_eq!(count, 40);
}

fn scan_lazy_input<'a>(sample: &[u8], mask: u8, options: &'a config::Options<'a>) -> graph::InputFile {
    let css = sample == b"css";
    let text = if css { b"null" } else { sample };
    let source = source(1, text);
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let options = js_parser::options_from_config(options);
    let tree = arena::Frozen::<cache::CachedJS>::new_with(source.clone(), |alloc, src| {
        let (expr, ok) = js_parser::parse_json(alloc, log.clone(), src, Default::default());
        assert!(ok);
        let mut tree = js_parser::lazy_export_ast(alloc, log, src, options.clone_in_with(alloc, &[], &[]), expr, None);
        tree.url_for_css =
            if mask & 1 != 0 { "preKEYpost".into() } else { format!("data:{}", std::str::from_utf8(text).unwrap()) };
        tree
    });
    let loader = if css {
        config::LoaderEmpty
    } else if mask & 2 != 0 {
        config::LoaderWithTypeJSON
    } else {
        config::LoaderJSON
    };
    graph::InputFile {
        source,
        loader,
        repr: graph::InputFileRepr::JS(graph::InputJSRepr {
            ast: Arc::new(tree),
            import_records: None,
            css_source_index: if css { ast::make_index32(2) } else { Default::default() },
        }),
        additional_files: vec![graph::OutputFile { abs_path: b"one".to_vec(), ..Default::default() }],
        ..Default::default()
    }
}

fn scan_snapshot(c: &LinkerContext<'_, '_>) -> String {
    use arena::CloneIn;
    use std::fmt::Write as _;
    let mut result = String::new();
    let renamer = renamer::new_no_op_renamer(&c.graph.symbols);
    let empty = &c.graph.files[4].input_file.source;
    let alloc = c.alloc;
    let (mut tree, ok) = js_parser::parse(alloc, c.log.clone(), empty, Default::default());
    assert!(ok);
    for i in [1, 2, 3, 5] {
        let file = &c.graph.files[i];
        write!(result, "|{i}").unwrap();
        for extra in &file.input_file.additional_files {
            write!(result, "+{}", encoded(&extra.abs_path)).unwrap();
        }
        for r in file.repr.import_records().unwrap() {
            write!(
                result,
                "@{}/{}/{}/{}/{}",
                encoded(&r.path.text),
                encoded(r.path.namespace.as_bytes()),
                r.source_index.get_index(),
                r.copy_source_index.get_index(),
                r.flags.0
            )
            .unwrap();
        }
        if let graph::LinkerRepr::JS(js) = &file.repr {
            write!(
                result,
                "={},{},{},{}",
                js.exports_kind as u8, js.meta.wrap as u8, js.uses_exports_ref, js.uses_module_ref
            )
            .unwrap();
            for alias in &js.meta.sorted_and_filtered_export_aliases {
                let e = &js.meta.resolved_exports[alias];
                write!(result, "#{}:{}:{}", encoded(alias.as_bytes()), e.r#ref.inner_index, e.name_loc.start).unwrap();
            }
            for (j, p) in js.parts.iter().enumerate() {
                let mut deps: Vec<_> =
                    p.dependencies.iter().map(|d| format!("{}.{}", d.source_index, d.part_index)).collect();
                deps.sort();
                write!(result, ";{j}:{}:{}:{}", p.can_be_removed_if_unused, p.force_tree_shaking, deps.join(","))
                    .unwrap();
                if i == 1 || j == 0 {
                    // Note: The printer takes an owned tree, so copy just this
                    // part's statements without disturbing the linked graph.
                    tree.parts = vec![js_ast::Part {
                        stmts: alloc.vec_from_iter(p.stmts.iter().map(|stmt| stmt.clone_in(alloc))),
                        ..Default::default()
                    }];
                    tree.has_lazy_export = js.ast.has_lazy_export;
                    let printed = js_printer::print(&tree, &c.graph.symbols, &renamer, Default::default());
                    write!(result, "~{}", encoded(&printed.js)).unwrap();
                }
            }
        }
    }
    result
}

#[test]
fn scan_golden() {
    let mut count = 0;
    for line in include_str!("../tests/golden/linker.tsv").lines().filter(|line| line.starts_with("scan\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        let mask: u8 = fields[1].parse().unwrap();
        let sample = decoded(fields[2]);
        let options = config::Options {
            mode: config::ModeBundle,
            tree_shaking: true,
            output_format: if mask & 8 != 0 { config::FormatCommonJS } else { config::FormatESModule },
            unsupported_js_features: if mask & 1 != 0 {
                compat::ARROW | compat::ARBITRARY_MODULE_NAMESPACE_NAMES | compat::OBJECT_EXTENSIONS
            } else {
                Default::default()
            },
            ..Default::default()
        };
        let mut files = [
            js_input(0, &decoded(fields[3]), &options),
            scan_lazy_input(&sample, mask, &options),
            css_input(2, &decoded(fields[4]), &options),
            css_input(3, &decoded(fields[5]), &options),
            graph::InputFile {
                loader: config::LoaderCopy,
                repr: graph::InputFileRepr::Copy(graph::CopyRepr { url_for_code: b"KEY4\xff".to_vec() }),
                additional_files: vec![graph::OutputFile { abs_path: b"four\xff".to_vec(), ..Default::default() }],
                ..Default::default()
            },
            js_input(5, &decoded(fields[6]), &options),
        ];
        files[2].additional_files.push(graph::OutputFile { abs_path: b"original".to_vec(), ..Default::default() });
        let entry = if mask & 4 != 0 { 5 } else { 1 };
        with_scan_context(&files, &[entry], &options, |c, storage| {
            for i in [2, 3, 5] {
                for r in c.graph.files[i].repr.import_records_mut().unwrap() {
                    r.path.namespace = "original".into();
                    if r.path.text == b"4" {
                        r.copy_source_index = ast::make_index32(4);
                    } else {
                        r.source_index = ast::make_index32(u32::from(r.path.text[0] - b'0'));
                    }
                }
            }
            c.prepare_entry_points(&[graph::EntryPoint { source_index: entry, ..Default::default() }]);
            c.scan_imports_and_exports(storage);
            assert_eq!(scan_snapshot(c), fields[7], "mask {mask} sample {:?}", std::str::from_utf8(&sample).unwrap());
        });
        assert_eq!(files[2].additional_files.len(), 1);
        let graph::InputFileRepr::JS(js) = &files[1].repr else { panic!() };
        assert!(matches!(js.ast.get().parts.last().unwrap().stmts[0].data, js_ast::S::SLazyExport(_)));
        count += 1;
    }
    assert_eq!(count, 160);
}

#[test]
fn path_substitution_golden() {
    use std::fmt::Write;
    use types::{OutputPiece, OutputPieceIndexKind::*};
    let mut count = 0;
    for line in include_str!("../tests/golden/linker.tsv").lines().filter(|line| line.starts_with("paths\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        let options = config::Options {
            public_path: String::from_utf8(decoded(fields[1])).unwrap(),
            abs_output_dir: "/out".into(),
            ..Default::default()
        };
        let dir = decoded(fields[2]);
        let input = graph::InputFile {
            unique_key_for_additional_file: "asset".into(),
            additional_files: vec![graph::OutputFile {
                abs_path: b"/out/assets/a\\b\xff.png".to_vec(),
                ..Default::default()
            }],
            ..Default::default()
        };
        with_context(&[input], &[], &options, |c| {
            let mut ch = chunk(0);
            ch.unique_key = b"KEYC00000000".to_vec();
            ch.final_rel_path = decoded(fields[3]);
            c.chunks.push(ch);
            let output = types::IntermediateOutput {
                pieces: vec![
                    OutputPiece { data: "α😀\r\nz".as_bytes().to_vec(), kind: OutputPieceChunkIndex, index: 0 },
                    OutputPiece { data: vec![255, 194], kind: OutputPieceAssetIndex, index: 0 },
                    OutputPiece { data: b"\nend".to_vec(), ..Default::default() },
                ],
                ..Default::default()
            };
            let fp = c.final_paths();
            let count = fp.accurate_final_byte_count(&output, &dir);
            let (joiner, shifts) = fp.substitute_final_paths(output, |path| fp.path_between_chunks(&dir, path));
            let bytes = joiner.done();
            assert_eq!(count, bytes.len());
            let mut result = format!("{count}/{}", encoded(&bytes));
            for s in shifts {
                write!(result, "@{}.{}/{}.{}", s.before.lines, s.before.columns, s.after.lines, s.after.columns)
                    .unwrap();
            }
            for m in c.log.done() {
                write!(result, "!{}", encoded(m.data.text.as_bytes())).unwrap();
            }
            assert_eq!(result, fields[4], "{line}");
        });
        count += 1;
    }
    assert_eq!(count, 176);
    with_context(&[], &[], &Default::default(), |c| {
        let mut output = types::IntermediateOutput::default();
        output.joiner.add_bytes(vec![0xff, 0x00]);
        let fp = c.final_paths();
        let (joined, shifts) = fp.substitute_final_paths(output, |_| panic!("no substitutions"));
        assert_eq!(joined.done(), [255, 0]);
        assert_eq!(shifts, [sourcemap::SourceMapShift::default()]);
    });
}

#[test]
fn link_error_releases_shared_cache() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let updates = Arc::new(AtomicUsize::new(0));
    let calls = updates.clone();
    let arena = arena::Arena::new();
    let mut storage = ScanStorage::default();
    let options = config::Options {
        mode: config::ModeBundle,
        output_format: config::FormatESModule,
        tree_shaking: true,
        exclusive_mangle_cache_update: Some(Arc::new(move |call| {
            calls.fetch_add(1, Ordering::Relaxed);
            call(None, &mut Default::default());
        })),
        ..Default::default()
    };
    let files = [
        pipeline_input(0, b"export var __export, __commonJSMin, __esmMin;", &options),
        pipeline_input(1, b"import {missing} from '2'; use(missing);", &options),
        pipeline_input(2, b"export const x=1;", &options),
    ];
    let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/");
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let res = resolver::new_resolver(
        config::BuildCall,
        fs.clone(),
        log.clone(),
        Arc::new(cache::make_cache_set()),
        &mut Default::default(),
    );
    let mut timer = helpers::Timer::new();
    let result = link(
        arena.alloc(),
        &mut storage,
        &options,
        &mut timer,
        log.clone(),
        fs,
        &res,
        &files,
        &[graph::EntryPoint { source_index: 1, ..Default::default() }],
        "KEY".into(),
        vec![0, 1, 2],
        &|| Arc::default(),
    );
    assert!(result.is_empty());
    assert!(log.has_errors());
    assert_eq!(updates.load(Ordering::Relaxed), 1);
}
