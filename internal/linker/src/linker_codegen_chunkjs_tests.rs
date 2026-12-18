//! Cases from codegen_chunkjs_test.go.
use super::*;
use crate::linker_codegen_tests::{hex, unhex, with_context};
use crate::types::CrossChunkImportItem;
use std::fmt::Write;

pub(crate) fn check_case(fields: &[&str]) {
    let n: usize = fields[2].parse().unwrap();
    let input = String::from_utf8(unhex(fields[3])).unwrap();
    match fields[1] {
        "prefix" => {
            let mut options = config::Options {
                global_name: input.split('\0').map(str::to_owned).collect(),
                minify_whitespace: n & 1 != 0,
                ascii_only: n & 2 != 0,
                ..Default::default()
            };
            if n & 4 != 0 {
                options.unsupported_js_features |= compat::LOGICAL_ASSIGNMENT;
            }
            if n & 8 != 0 {
                options.unsupported_js_features |= compat::UNICODE_ESCAPES;
            }
            with_context(&options, &[], &[], |c| {
                assert_eq!(
                    hex(crate::linker_codegen_js::PrintContext::from(&*c).generate_global_name_prefix().as_bytes()),
                    fields[4],
                    "{fields:?}"
                );
            });
        }
        "rename" => check_rename(n, &input, fields[4]),
        "output" => check_output(n, &input, &fields[4..]),
        _ => panic!("{fields:?}"),
    }
}

fn parse_file<'a>(index: u32, text: &str, options: &'a config::Options<'a>) -> graph::InputFile {
    let source = logger::Source {
        index,
        identifier_name: "xyz".to_owned(),
        contents: text.as_bytes().to_vec().into(),
        ..Default::default()
    };
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let (ast, ok) = cache::JSCache::new().parse(&log, &source, &js_parser::options_from_config(options));
    assert!(ok, "{text}");
    graph::InputFile {
        source: source.into(),
        repr: graph::InputFileRepr::JS(graph::InputJSRepr {
            ast,
            import_records: None,
            css_source_index: Default::default(),
        }),
        ..Default::default()
    }
}

const FORMATS: [config::Format; 4] =
    [config::FormatPreserve, config::FormatIIFE, config::FormatCommonJS, config::FormatESModule];

fn check_rename(n: usize, source: &str, expected: &str) {
    let options = config::Options {
        minify_identifiers: n & 1 != 0,
        output_format: FORMATS[n >> 1 & 3],
        platform: config::PlatformNode,
        mode: if n & 8 != 0 { config::ModeBundle } else { config::ModePassThrough },
        ..Default::default()
    };
    let files =
        [parse_file(0, "var again = 3; var longName = again + again", &options), parse_file(1, source, &options)];
    with_context(&options, &files, &[], |c| {
        for file in &mut c.graph.files {
            let graph::LinkerRepr::JS(repr) = &mut file.repr else { unreachable!() };
            for (j, part) in repr.parts.iter_mut().enumerate() {
                part.is_live = n % 3 != 0 || j % 2 == 0;
            }
        }
        let graph::LinkerRepr::JS(repr) = &mut c.graph.files[1].repr else { unreachable!() };
        if n & 16 != 0 {
            repr.meta.wrap = graph::WrapCJS;
            if n & 8 == 0 && !repr.import_records.is_empty() {
                repr.import_records[0].source_index = ast::make_index32(0);
            }
        } else if n & 8 != 0 {
            repr.meta.wrap = graph::WrapESM;
        }
        if n & 8 == 0 {
            c.prevent_exports_from_being_renamed(1);
        }
        if n & 2 != 0 {
            c.graph.generate_new_symbol(1, ast::SymbolUnbound, b"longName");
            c.graph.generate_new_symbol(1, ast::SymbolOther, b"again");
        }
        let mut chunk = ChunkInfo::default();
        let ChunkRepr::JS(repr) = &mut chunk.chunk_repr else { unreachable!() };
        repr.imports_from_other_chunks.insert(
            0,
            [1, 0]
                .into_iter()
                .map(|source_index| CrossChunkImportItem {
                    r#ref: ast::Ref { source_index, inner_index: 0 },
                    ..Default::default()
                })
                .collect(),
        );
        let ctx = PrintContext::from(&*c);
        let r = ctx.rename_symbols_in_chunk(&chunk, &[0, 1], c.timer);
        let mut got = String::new();
        for (i, syms) in c.graph.symbols.symbols_for_source.iter().enumerate() {
            for (j, s) in syms.iter().enumerate() {
                let name = r.name_for_symbol(ast::Ref { source_index: i as u32, inner_index: j as u32 });
                write!(
                    got,
                    "{}/{}/{},",
                    hex(name),
                    s.flags.has(ast::MUST_NOT_BE_RENAMED),
                    s.kind == ast::SymbolUnbound
                )
                .unwrap();
            }
        }
        assert_eq!(got, expected, "{n}: {source}");
    });
}

fn check_output(n: usize, input: &str, expected: &[&str]) {
    use crate::types::{ChunkImport, ChunkReprJS, PartRange};
    let mut options = config::Options {
        output_format: FORMATS[n & 3],
        mode: config::ModeBundle,
        minify_whitespace: n & 4 != 0,
        minify_identifiers: n & 8 != 0,
        minify_syntax: n & 16 != 0,
        ascii_only: n & 32 != 0,
        keep_names: n & 64 != 0,
        source_map: [
            config::SourceMapNone,
            config::SourceMapInline,
            config::SourceMapLinkedWithComment,
            config::SourceMapExternalWithoutComment,
            config::SourceMapInlineAndExternal,
        ][n % 5],
        exclude_sources_content: n & 16 != 0,
        legal_comments: [
            config::LegalCommentsInline,
            config::LegalCommentsNone,
            config::LegalCommentsEndOfFile,
            config::LegalCommentsLinkedWithComment,
            config::LegalCommentsExternalWithoutComment,
        ][n / 5 % 5],
        needs_metafile: n % 7 != 0,
        metafile_format: [config::UnminifiedMetafile, config::MinifiedMetafile][n >> 3 & 1],
        abs_output_dir: "/out".into(),
        omit_runtime_for_tests: n & 16 == 0,
        ..Default::default()
    };
    if n & 8 != 0 {
        options.js_banner = "/* header 雪 */".into();
        options.js_footer = "/* footer */".into();
        options.public_path = "https://cdn.test/".into();
    }
    if n & 16 != 0 {
        options.global_name = vec!["this".into(), "abc".into(), "v-x".into()];
        options.unsupported_js_features = compat::ARROW | compat::LOGICAL_ASSIGNMENT;
    }
    if n & 32 != 0 {
        options.source_root = "/source root/".into();
    }
    if n & 64 != 0 {
        options.unsupported_js_features |= compat::INLINE_SCRIPT;
        options.line_limit = 23;
    }
    let contents = [
        "var __toCommonJS, __toESM, __require;",
        input,
        "/*! lib */\nfunction twice(v) { return v+v } twice('KEYC00000001');",
    ];
    let paths = ["runtime.js", "src/雪\r\n\u{2028}\u{2029}.js", "node_modules/pkg/lib.js"];
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let mut files: Vec<_> = contents
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            let path = paths[i];
            let source = logger::Source {
                index: i as u32,
                identifier_name: "xyz".into(),
                contents: text.into(),
                pretty_paths: logger::PrettyPaths { rel: path.into(), abs: format!("/{path}") },
                key_path: logger::Path {
                    namespace: "file".into(),
                    text: format!("/{path}").into_bytes(),
                    ..Default::default()
                },
            };
            let (ast, ok) = cache::JSCache::new().parse(&log, &source, &js_parser::options_from_config(&options));
            assert!(ok, "{text}");
            graph::InputFile {
                source: source.into(),
                loader: config::LoaderJS,
                omit_from_source_maps_and_metafile: i == 0,
                repr: graph::InputFileRepr::JS(graph::InputJSRepr {
                    ast,
                    import_records: None,
                    css_source_index: Default::default(),
                }),
                ..Default::default()
            }
        })
        .collect();
    files[2].additional_files = vec![graph::OutputFile {
        abs_path: "/out/images/雪.png".as_bytes().to_vec(),
        contents: vec![0, 255, 1],
        ..Default::default()
    }];
    files[2].unique_key_for_additional_file = "KEYA00000002".into();
    with_context(&options, &files, &[graph::EntryPoint { source_index: 1, ..Default::default() }], |c| {
        let mut ranges = Vec::new();
        for (i, file) in c.graph.files.iter_mut().enumerate() {
            let graph::LinkerRepr::JS(repr) = &mut file.repr else { unreachable!() };
            for part in &mut repr.parts {
                part.is_live = true;
            }
            ranges.push(PartRange {
                source_index: i as u32,
                part_index_begin: 0,
                part_index_end: repr.parts.len() as u32,
            });
        }
        let mut js = ChunkReprJS {
            files_in_chunk_in_order: vec![0, 1, 2],
            parts_in_chunk_in_order: ranges,
            ..Default::default()
        };
        if n == 126 {
            js.files_in_chunk_in_order = vec![1];
            js.parts_in_chunk_in_order = vec![js.parts_in_chunk_in_order[1]];
        } else if n == 127 {
            let mut tail = js.parts_in_chunk_in_order[1];
            js.parts_in_chunk_in_order[1].part_index_end = 1;
            tail.part_index_begin = 1;
            js.parts_in_chunk_in_order.push(tail);
        }
        let other = ChunkReprJS {
            exports_to_other_chunks: [
                (ast::Ref { inner_index: 1, ..Default::default() }, "z".into()),
                (ast::Ref::default(), "a".into()),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        if n & 8 != 0 {
            js.cross_chunk_prefix_stmts
                .push(js_ast::Stmt { data: S::SImport(c.alloc.new_box(Default::default())), ..Default::default() });
            js.cross_chunk_suffix_stmts.push(js_ast::Stmt {
                data: S::SExportClause(c.alloc.new_box(Default::default())),
                ..Default::default()
            });
        }
        let template = |data: &str| {
            vec![
                config::PathTemplate { data: data.into(), placeholder: config::HashPlaceholder },
                config::PathTemplate { data: ".js".into(), ..Default::default() },
            ]
        };
        c.chunks = vec![
            ChunkInfo {
                chunk_repr: ChunkRepr::JS(Box::new(js)),
                unique_key: b"KEYC00000000".to_vec(),
                source_index: 1,
                is_entry_point: true,
                final_template: template("js/main-"),
                ..Default::default()
            },
            ChunkInfo {
                chunk_repr: ChunkRepr::JS(Box::new(other)),
                unique_key: b"KEYC00000001".to_vec(),
                final_template: template("shared/lib-"),
                ..Default::default()
            },
        ];
        if n & 8 != 0 {
            c.chunks[0].cross_chunk_imports.push(ChunkImport { chunk_index: 1, import_kind: ast::ImportStmt });
            c.chunks[1].cross_chunk_imports.push(ChunkImport { chunk_index: 0, import_kind: ast::ImportDynamic });
        }
        if n % 11 == 0 {
            c.chunks[1].final_template =
                vec![config::PathTemplate { data: "shared/no hash.js".into(), ..Default::default() }];
        }
        let additional = if n % 3 == 1 {
            vec![graph::OutputFile {
                abs_path: b"/out/copy.bin".to_vec(),
                contents: b"copy".to_vec(),
                ..Default::default()
            }]
        } else {
            vec![]
        };
        let files = c.generate_chunks_in_parallel(additional);
        assert!(!c.log.has_errors(), "JS output {n}");
        assert_eq!(files.len(), expected.len(), "JS output {n}");
        for (i, (file, row)) in files.iter().zip(expected).enumerate() {
            let fields: Vec<_> = row.split(':').collect();
            assert_eq!(hex(&file.contents), fields[1], "JS output {n} file {i} bytes");
            assert_eq!(hex(file.json_metadata_chunk.as_bytes()), fields[2], "JS output {n} file {i} metadata");
            assert_eq!(hex(&file.abs_path), fields[0], "JS output {n} file {i} path");
            assert_eq!(file.is_executable.to_string(), fields[3], "JS output {n} file {i} executable");
            assert_eq!(file.can_be_merged.to_string(), fields[4], "JS output {n} file {i} mergeable");
        }
    });
}
