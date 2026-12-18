//! Replay the CSS and source map cases from codegen_css_test.go.
use crate::linker_codegen_sourcemap::CompileResultForSourceMap;
use crate::linker_codegen_tests::{unhex, with_context};

pub(crate) fn check_case(fields: &[&str]) {
    let n: usize = fields[2].parse().unwrap();
    match fields[1] {
        "map" => check_map(n, &fields[3..]),
        "chunk" => check_chunk(n, &fields[3..]),
        other => panic!("unknown CSS case {other}"),
    }
}

fn check_map(n: usize, expected: &[&str]) {
    let options = config::Options {
        ascii_only: n & 1 != 0,
        exclude_sources_content: n & 2 != 0,
        source_root: if n & 4 != 0 { "https://cdn.test/雪/" } else { "" }.into(),
        ..Default::default()
    };
    let paths: [(&str, &[u8], &str); 4] = [
        ("file", b"/a b/\xe9\x9b\xaa#\xc3\xa9\xff.css", ""),
        ("https", "//example.org/雪.css".as_bytes(), "?raw"),
        ("", b"/bad%zz", "#x"),
        ("file", b"/input.css", ""),
    ];
    let mut files: Vec<_> = paths
        .into_iter()
        .enumerate()
        .map(|(index, (ns, text, suffix))| graph::InputFile {
            source: logger::Source {
                index: index as u32,
                key_path: logger::Path {
                    namespace: ns.into(),
                    text: text.to_vec(),
                    ignored_suffix: suffix.into(),
                    ..Default::default()
                },
                contents: "雪\n".into(),
                ..Default::default()
            }
            .into(),
            ..Default::default()
        })
        .collect();
    files[3].input_source_map = Some(
        sourcemap::SourceMap {
            sources: vec!["file:///root/a%20b.ts".into(), "https://a.org/é.ts".into()],
            sources_content: vec![sourcemap::SourceContent {
                value: Some("α".encode_utf16().collect()),
                ..Default::default()
            }],
            ..Default::default()
        }
        .into(),
    );
    with_context(&options, &files, &[], |c| {
        let mut results = Vec::new();
        for (i, k) in [0, 3, 1, 0, 2, 1].into_iter().enumerate() {
            let mut r = CompileResultForSourceMap {
                source_index: k,
                generated_offset: sourcemap::LineColumnOffset {
                    lines: ((n / 16 + i) % 3) as isize,
                    columns: ((n + i) % 4) as isize,
                },
                ..Default::default()
            };
            let chunk = &mut r.source_map_chunk;
            chunk.buffer.data = b"AAAA".to_vec();
            chunk.final_generated_column = (2 + i) as isize;
            if i % 2 == 0 {
                chunk.buffer.data = b"AAAAA,CACAC".to_vec();
                chunk.buffer.first_name_offset = ast::make_index32(4);
                chunk.quoted_names = vec![b"\"b\"".to_vec(), b"\"c\"".to_vec()];
                chunk.end_state = sourcemap::SourceMapState {
                    generated_column: 1,
                    original_line: 1,
                    original_name: 1,
                    ..Default::default()
                };
            } else if i == 3 {
                chunk.buffer.data = b";AAAA".to_vec();
                chunk.end_state.generated_line = 1;
            }
            results.push(r);
            if n & 16 != 0 && i == 2 {
                results.push(CompileResultForSourceMap { source_index: 9, is_null_entry: true, ..Default::default() });
            }
        }
        if n >= 80 {
            results.clear();
        }
        let pieces = crate::linker_codegen_js::PrintContext::from(&*c).generate_source_map_for_chunk(
            &results,
            b"/out/d",
            &(c.data_for_source_maps)(),
            n & 8 != 0,
        );
        for (actual, expected) in [pieces.prefix, pieces.mappings, pieces.suffix].iter().zip(expected) {
            assert_eq!(*actual, unhex(expected), "map {n}");
        }
    });
}

fn check_chunk(n: usize, fields: &[&str]) {
    use crate::types::{CSSImportKind::*, CSSImportOrder, ChunkInfo, ChunkRepr, ChunkReprCSS};
    use go_std::base64::std_encode_to_string as encode;
    let mut options = config::Options {
        abs_output_dir: "/out".into(),
        mode: config::ModeBundle,
        minify_whitespace: n & 1 != 0,
        minify_syntax: n & 2 != 0,
        ascii_only: n & 4 != 0,
        needs_metafile: n % 3 != 0,
        exclude_sources_content: n & 8 != 0,
        source_map: [
            config::SourceMapNone,
            config::SourceMapInline,
            config::SourceMapLinkedWithComment,
            config::SourceMapExternalWithoutComment,
            config::SourceMapInlineAndExternal,
        ][n % 5],
        legal_comments: [
            config::LegalCommentsInline,
            config::LegalCommentsNone,
            config::LegalCommentsEndOfFile,
            config::LegalCommentsLinkedWithComment,
            config::LegalCommentsExternalWithoutComment,
        ][n / 5 % 5],
        line_limit: [0, 15, 16, 17][n / 5 % 4],
        ..Default::default()
    };
    if n & 8 != 0 {
        options.css_banner = "/* 雪 banner */".into();
        options.css_footer = "/* end */".into();
    }
    if n & 16 != 0 {
        options.metafile_format = config::MinifiedMetafile;
        options.source_root = "https://host/root/".into();
    }
    if n & 32 != 0 {
        options.public_path = "/static/".into();
    }
    if n % 7 == 0 {
        options.unsupported_css_features = compat::INLINE_STYLE;
    }
    if n % 11 == 0 {
        options.mode = config::ModePassThrough;
    }
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let cache = cache::CSSCache::new();
    let mut files: Vec<_> = fields[..3]
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let name = format!("src/f{i}.css");
            let src = logger::Source {
                index: i as u32,
                contents: unhex(text).into(),
                pretty_paths: logger::PrettyPaths { abs: format!("/{name}"), rel: name.clone() },
                key_path: logger::Path {
                    namespace: "file".into(),
                    text: format!("/{name}").into_bytes(),
                    ..Default::default()
                },
                ..Default::default()
            };
            let ast = cache.parse(&log, &src, css_parser::options_from_config(config::LoaderCSS, &options));
            graph::InputFile {
                source: src.into(),
                loader: config::LoaderCSS,
                repr: graph::InputFileRepr::CSS(graph::InputCSSRepr {
                    ast,
                    import_records: None,
                    js_source_index: Default::default(),
                }),
                ..Default::default()
            }
        })
        .collect();
    if n % 6 == 3 {
        files[0].input_source_map = Some(
            sourcemap::SourceMap {
                sources: vec!["file:///src/a%20b.scss".into(), "https://origin.test/other.scss".into()],
                sources_content: vec![sourcemap::SourceContent {
                    value: Some("original 雪".encode_utf16().collect()),
                    ..Default::default()
                }],
                names: vec!["雪".as_bytes().to_vec()],
                mappings: vec![
                    sourcemap::Mapping {
                        original_line: 3,
                        original_column: 4,
                        original_name: ast::make_index32(0),
                        ..Default::default()
                    },
                    sourcemap::Mapping {
                        generated_column: 85,
                        source_index: 1,
                        original_line: 5,
                        original_column: 1,
                        ..Default::default()
                    },
                ],
            }
            .into(),
        );
    }
    if n % 3 != 1 {
        files[0].unique_key_for_additional_file = "KEYA00000000".into();
        files[0].additional_files = vec![graph::OutputFile {
            abs_path: "/out/img/雪 logo.svg".as_bytes().to_vec(),
            contents: b"<svg/>".to_vec(),
            ..Default::default()
        }];
    }
    assert!(!log.has_errors());
    with_context(&options, &files, &[], |c| {
        let graph::LinkerRepr::CSS(conditions) = &c.graph.files[2].repr else { panic!() };
        let make_entry = |kind, source_index, count: usize| {
            let mut item = CSSImportOrder { kind, source_index, ..Default::default() };
            for i in 0..count {
                let css_ast::R::RAtImport(rule) = &conditions.ast.rules[(i + n / 4) % 3].data else { panic!() };
                let mut copy = rule.import_conditions.as_ref().unwrap().clone_with_import_records(
                    c.alloc,
                    &conditions.import_records,
                    &mut item.condition_import_records,
                );
                // The synthetic import tree has unrelated offsets.
                for query in &mut copy.queries {
                    query.loc = logger::Loc::default();
                }
                item.conditions.push(copy);
            }
            item
        };
        let mut layers = make_entry(CSSImportLayers, 0, n % 3);
        if n & 1 == 0 {
            layers.layers = vec![vec![b"base"], vec![b"nested", b"theme"]];
        }
        let mut ext = make_entry(CSSImportExternalPath, 0, n % 4);
        ext.external_path.text = "https://cdn.test/雪.css".as_bytes().to_vec();
        let mut entries =
            vec![layers, ext, make_entry(CSSImportSourceIndex, 1, n % 4), make_entry(CSSImportSourceIndex, 0, 0)];
        if n == 98 {
            entries.clear();
        }
        if n == 99 {
            entries = vec![entries.remove(2)];
        }
        c.chunks.push(ChunkInfo {
            unique_key: b"KEYC00000000".to_vec(),
            chunk_repr: ChunkRepr::CSS(Box::new(ChunkReprCSS { imports_in_chunk_in_order: entries })),
            final_template: vec![
                config::PathTemplate { data: "css/site-".into(), placeholder: config::HashPlaceholder },
                config::PathTemplate { data: ".css".into(), ..Default::default() },
            ],
            is_entry_point: n % 4 != 3,
            ..Default::default()
        });
        let output = c.generate_chunks_in_parallel(vec![]);
        assert!(!c.log.has_errors(), "CSS chunk {n}");
        assert_eq!(output.len() * 5, fields.len() - 3, "CSS chunk {n}");
        for (i, (file, expected)) in output.iter().zip(fields[3..].chunks_exact(5)).enumerate() {
            assert_eq!(encode(&file.contents), expected[1], "CSS chunk {n}, file {i} contents");
            assert_eq!(encode(file.json_metadata_chunk.as_bytes()), expected[2], "CSS chunk {n}, file {i} metafile");
            assert_eq!(encode(&file.abs_path), expected[0], "CSS chunk {n}, file {i} path");
            assert_eq!(file.is_executable.to_string(), expected[3], "CSS chunk {n}, file {i} executable");
            assert_eq!(file.can_be_merged.to_string(), expected[4], "CSS chunk {n}, file {i} mergeable");
        }
    });
}
