//! Test support for the in-package linker oracle.
use crate::types::*;
use std::sync::Arc;

pub(crate) fn with_context(
    options: &config::Options<'_>,
    files: &[graph::InputFile],
    entries: &[graph::EntryPoint],
    f: impl FnOnce(&mut LinkerContext<'_, '_>),
) {
    let arena = arena::Arena::new();
    let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/");
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let res = resolver::new_resolver(
        config::BuildCall,
        fs.clone(),
        log.clone(),
        Arc::new(cache::make_cache_set()),
        &mut config::Options::default(),
    );
    let mut timer = helpers::Timer::default();
    let graph = graph::clone_linker_graph(files, (0..files.len() as u32).collect(), entries, options.code_splitting);
    let data: Arc<[_]> = files
        .iter()
        .map(|file| {
            let text = &file.source.contents;
            let quoted_contents = if options.exclude_sources_content {
                vec![]
            } else if let Some(sm) = &file.input_source_map {
                (0..sm.sources.len())
                    .map(|i| {
                        if let Some(v) = sm.sources_content.get(i) {
                            if !v.quoted.is_empty()
                                && (!options.ascii_only || !v.quoted.iter().all(|b| (0x20..=0x7e).contains(b)))
                            {
                                return v.quoted.clone();
                            }
                            if let Some(value) = &v.value {
                                return helpers::quote_for_json(&helpers::utf16_to_string(value), options.ascii_only);
                            }
                        }
                        b"null".to_vec()
                    })
                    .collect()
            } else {
                vec![helpers::quote_for_json(text, options.ascii_only)]
            };
            bundler::DataForSourceMap {
                line_offset_tables: sourcemap::generate_line_offset_tables(text, 0),
                quoted_contents,
            }
        })
        .collect();
    // Note: Options is invariant in its arena lifetime. Copy the code generation
    // settings into the test arena's lifetime, leaving parser/plugin state empty.
    let options = &config::Options {
        abs_output_file: options.abs_output_file.clone(),
        abs_output_dir: options.abs_output_dir.clone(),
        abs_output_base: options.abs_output_base.clone(),
        output_extension_js: options.output_extension_js.clone(),
        output_extension_css: options.output_extension_css.clone(),
        global_name: options.global_name.clone(),
        public_path: options.public_path.clone(),
        js_banner: options.js_banner.clone(),
        js_footer: options.js_footer.clone(),
        css_banner: options.css_banner.clone(),
        css_footer: options.css_footer.clone(),
        entry_path_template: options.entry_path_template.clone(),
        chunk_path_template: options.chunk_path_template.clone(),
        asset_path_template: options.asset_path_template.clone(),
        source_root: options.source_root.clone(),
        line_limit: options.line_limit,
        unsupported_js_features: options.unsupported_js_features,
        unsupported_css_features: options.unsupported_css_features,
        mode: options.mode,
        minify_whitespace: options.minify_whitespace,
        minify_identifiers: options.minify_identifiers,
        minify_syntax: options.minify_syntax,
        profiler_names: options.profiler_names,
        code_splitting: options.code_splitting,
        legal_comments: options.legal_comments,
        log_path_style: options.log_path_style,
        code_path_style: options.code_path_style,
        metafile_path_style: options.metafile_path_style,
        sourcemap_path_style: options.sourcemap_path_style,
        write_to_stdout: options.write_to_stdout,
        metafile_format: options.metafile_format,
        omit_runtime_for_tests: options.omit_runtime_for_tests,
        ascii_only: options.ascii_only,
        keep_names: options.keep_names,
        tree_shaking: options.tree_shaking,
        mangle_quoted: options.mangle_quoted,
        platform: options.platform,
        output_format: options.output_format,
        needs_metafile: options.needs_metafile,
        source_map: options.source_map,
        exclude_sources_content: options.exclude_sources_content,
        mangle_props: options.mangle_props.clone(),
        reserve_props: options.reserve_props.clone(),
        ..Default::default()
    };
    let mut context = LinkerContext {
        alloc: arena.alloc(),
        options,
        timer: &mut timer,
        log,
        fs,
        res: &res,
        graph,
        chunks: vec![],
        cycle_detector: vec![],
        data_for_source_maps: &|| data.clone(),
        unique_key_prefix: "KEY".into(),
        unique_key_prefix_bytes: b"KEY".to_vec(),
        mangled_props: Default::default(),
        unbound_module_ref: ast::INVALID_REF,
        cjs_runtime_ref: ast::INVALID_REF,
        esm_runtime_ref: ast::INVALID_REF,
    };
    f(&mut context)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        write!(&mut result, "{byte:02x}").unwrap();
    }
    result
}

pub(crate) fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

const GOLDEN: &str = include_str!("../tests/golden/linker_codegen.tsv");

fn rows(kind: &str) -> impl Iterator<Item = Vec<&'static str>> + '_ {
    GOLDEN.lines().filter(move |line| line.split('\t').next() == Some(kind)).map(|line| line.split('\t').collect())
}

#[test]
fn final_paths_and_shifts() {
    for fields in rows("path").chain(rows("pieces")) {
        crate::linker_codegen::check_paths(&fields);
    }
}

#[test]
fn css_and_source_maps() {
    for fields in rows("css") {
        crate::linker_codegen_css::check_case(&fields);
    }
}

#[test]
fn chunk_js() {
    for fields in rows("chunkjs") {
        crate::linker_codegen_chunkjs::check_case(&fields);
    }
}

#[test]
fn js_statements() {
    for fields in rows("js") {
        crate::linker_codegen_js::check_case(&fields);
    }
}

#[test]
fn chunk_order_and_hashes() {
    use config::{DirPlaceholder, ExtPlaceholder, HashPlaceholder, NamePlaceholder, PathTemplate};
    use std::fmt::Write;
    for fields in rows("order") {
        let n = fields[1].parse::<usize>().unwrap();
        let part = |s: &str, placeholder| PathTemplate { data: s.into(), placeholder };
        let options = config::Options {
            code_splitting: n & 1 != 0,
            abs_output_base: "/src".into(),
            abs_output_dir: "/out".into(),
            output_extension_js: ".mjs".into(),
            output_extension_css: ".css".into(),
            entry_path_template: vec![
                part(".", DirPlaceholder),
                part("/", NamePlaceholder),
                part("-", HashPlaceholder),
                part(".", ExtPlaceholder),
            ],
            chunk_path_template: vec![part("dyn/", NamePlaceholder), part("-", HashPlaceholder)],
            abs_output_file: if n % 5 == 0 { "/out/fixed.foo".into() } else { String::new() },
            public_path: if n % 3 == 0 { "https://a/b".into() } else { String::new() },
            ..Default::default()
        };
        let files: Vec<_> = [
            "/src/runtime.js",
            "/src/lib/a.js",
            "/src/δ/b.js",
            "/src/common.js",
            "/src/dyn/index.js",
            "/src/theme.css",
        ]
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let key_path = if i == 3 && n % 7 == 0 {
                logger::Path { namespace: "virtual".into(), text: b"\xffraw".to_vec(), ..Default::default() }
            } else {
                logger::Path { namespace: "file".into(), text: p.as_bytes().to_vec(), ..Default::default() }
            };
            let source = logger::Source {
                key_path,
                index: i as u32,
                pretty_paths: logger::PrettyPaths { rel: p[1..].into(), ..Default::default() },
                ..Default::default()
            };
            let repr = if i == 5 {
                graph::InputFileRepr::CSS(graph::InputCSSRepr {
                    ast: Arc::new(arena::Frozen::<cache::CachedCSS>::new(|_| css_ast::AST::default())),
                    import_records: None,
                    js_source_index: Default::default(),
                })
            } else {
                let ast = arena::Frozen::<cache::CachedJS>::new(|a| {
                    let mut tree = crate::linker_codegen_js::print_tree(a.new_vec(), vec![]);
                    tree.module_scope = tree.scopes.new_scope(js_ast::Scope::default());
                    tree.parts =
                        (0..5).map(|j| js_ast::Part { is_live: (j + n + i) % 4 != 0, ..Default::default() }).collect();
                    if (1..=3).contains(&i) {
                        tree.import_records = vec![
                            ast::ImportRecord {
                                source_index: ast::make_index32(if i == 3 { 1 } else { 3 }),
                                kind: ast::ImportStmt,
                                ..Default::default()
                            },
                            ast::ImportRecord {
                                source_index: ast::make_index32(4),
                                kind: ast::ImportDynamic,
                                ..Default::default()
                            },
                        ];
                        tree.parts[1].import_record_indices = vec![0];
                        tree.parts[2].import_record_indices = vec![1];
                        tree.parts[1].stmts = a.vec_from_iter((0..n % 3).map(|_| js_ast::Stmt {
                            data: js_ast::S::SImport(a.new_box(js_ast::SImport::default())),
                            ..Default::default()
                        }));
                    }
                    tree
                });
                graph::InputFileRepr::JS(graph::InputJSRepr {
                    ast: Arc::new(ast),
                    import_records: None,
                    css_source_index: Default::default(),
                })
            };
            graph::InputFile { source: Arc::new(source), repr, ..Default::default() }
        })
        .collect();
        let mut entries = [1, 2, 5].map(|source_index| graph::EntryPoint { source_index, ..Default::default() });
        entries[1].output_path = match n % 4 {
            0 => b"custom\xff/alt\xfe".to_vec(),
            1 => b"../other/index.ts".to_vec(),
            _ => vec![],
        };
        with_context(&options, &files, &entries, |c| {
            for (i, file) in c.graph.files.iter_mut().enumerate() {
                file.distance_from_entry_point = ((n + i) % 3) as u32;
                file.is_live = i != 2 || n % 6 != 0;
                if i == 5 {
                    file.entry_bits.set_bit(2);
                    continue;
                }
                let graph::LinkerRepr::JS(r) = &mut file.repr else { unreachable!() };
                if i == 3 {
                    r.meta.wrap = [graph::WrapNone, graph::WrapCJS, graph::WrapESM][n / 3 % 3];
                }
                if i == 4 && options.code_splitting {
                    file.entry_bits.set_bit(3);
                } else if i == 2 {
                    file.entry_bits.set_bit(1);
                } else {
                    file.entry_bits.set_bit(0);
                    if (i == 0 || i == 3) && n & 2 != 0 {
                        file.entry_bits.set_bit(1);
                    }
                }
            }
            c.compute_chunks();
            for j in 0..c.chunks.len() {
                c.chunks[j].intermediate_output = crate::linker_codegen_js::PrintContext::from(&*c)
                    .break_output_into_pieces(&[format!("x{n}KEYA00000000").as_bytes(), b"\xff"].concat());
            }
            c.generate_isolated_hash_in_parallel();
            assert_eq!(fields.len(), c.chunks.len() + 3);
            for (chunk, expected) in c.chunks.iter().zip(&fields[2..]) {
                let template =
                    crate::linker_codegen_chunks::template_path(c.fs.as_ref(), c.options, &c.graph, chunk, None);
                let mut got = format!(
                    "{}:{}:{}:{}:{}:{}:",
                    hex(chunk.entry_bits.string()),
                    chunk.source_index,
                    chunk.is_entry_point,
                    chunk.entry_point_bit,
                    std::str::from_utf8(&chunk.unique_key).unwrap(),
                    hex(&template)
                );
                if let ChunkRepr::JS(js) = &chunk.chunk_repr {
                    for i in &js.files_in_chunk_in_order {
                        write!(got, "{i},").unwrap();
                    }
                    got.push('/');
                    for p in &js.parts_in_chunk_in_order {
                        write!(got, "{}.{}-{},", p.source_index, p.part_index_begin, p.part_index_end).unwrap();
                    }
                } else {
                    got.push_str("css");
                }
                write!(got, ":{}", hex(&chunk.isolated_hash)).unwrap();
                assert_eq!(got, *expected, "case {n}");
            }
            let indices: String = c.graph.files.iter().map(|f| format!("{},", f.entry_point_chunk_index)).collect();
            assert_eq!(indices, *fields.last().unwrap());
        });
    }
}

#[test]
fn legal_comments() {
    use crate::linker_codegen::LegalCommentEntry;
    let paths: &[&[u8]] = &[
        b"x",
        b"node_modules/a/dist.js",
        "/p/node_modules/a/node_modules/β/lib.js".as_bytes(),
        b"c:\\dir\\node_modules\\pkg\\lib.js",
        b"node_modules",
        b"/node_modules/",
        b"x/node_modules/d.js",
        b"node_modules/x\xff/</script>",
        b"",
        b"/",
        b"node_module/x",
        b"node_modulesx/x",
        b"node_modules//x",
    ];
    let files: Vec<_> = paths
        .iter()
        .enumerate()
        .map(|(i, &p)| graph::InputFile {
            source: Arc::new(logger::Source {
                key_path: logger::Path {
                    text: p.to_vec(),
                    namespace: if i == 6 { "dataurl" } else { "file" }.into(),
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        })
        .collect();
    with_context(&config::Options::default(), &files, &[], |c| {
        for fields in rows("legal") {
            let n = fields[1].parse::<usize>().unwrap();
            let list = (0..paths.len())
                .filter(|i| (i + n / 5) % 4 != 0)
                .map(|i| {
                    let comments = if i % 3 == 0 {
                        vec![b"// License".to_vec(), b"/*\xff*/".to_vec(), b"// License".to_vec()]
                    } else {
                        vec![
                            b"/*! Copy\nrights </SCRIPT> */".to_vec(),
                            "// © </style>".as_bytes().to_vec(),
                            b"raw".to_vec(),
                        ]
                    };
                    LegalCommentEntry { source_index: i as u32, comments }
                })
                .collect();
            let mode = [
                config::LegalCommentsInline,
                config::LegalCommentsNone,
                config::LegalCommentsEndOfFile,
                config::LegalCommentsLinkedWithComment,
                config::LegalCommentsExternalWithoutComment,
            ][n % 5];
            let mut j = helpers::Joiner::default();
            let external = crate::linker_codegen_js::PrintContext::from(&*c).maybe_append_legal_comments(
                mode,
                list,
                &mut j,
                [b"".as_slice(), b"/script", b"/style"][n / 5 % 3],
            );
            assert_eq!(hex(&j.done()), fields[2], "case {n}");
            assert_eq!(hex(&external), fields[3], "case {n}");
        }
    });
}

#[test]
fn diagnostics() {
    let mut files = [graph::InputFile::default(), graph::InputFile::default()];
    Arc::make_mut(&mut files[1].source).pretty_paths.rel = "one\n雪.js".into();
    for fields in rows("error") {
        with_context(&Default::default(), &files, &[], |c| {
            let i = fields[1].parse::<u32>().unwrap();
            if i == 2 {
                c.fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockWindows, br"C:\");
                assert!(c.final_paths().path_between_chunks(br"C:\from", br"D:\dest").is_empty());
            } else {
                let ctx = crate::linker_codegen_js::PrintContext::from(&*c);
                #[cfg(not(target_arch = "wasm32"))]
                assert!(ctx.recover_internal_error(i, || panic!("test printing error")).is_err());
                #[cfg(target_arch = "wasm32")]
                ctx.report_internal_error(i, "test printing error");
            }
            let msgs = c.log.done();
            assert_eq!(msgs.len(), 1);
            assert_eq!(hex(msgs[0].data.text.as_bytes()), fields[2]);
            assert_eq!(msgs[0].notes.len().to_string(), fields[3]);
        })
    }
}
