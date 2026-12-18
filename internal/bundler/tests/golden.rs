//! Replay tools/oracle/bundler against the Go checkout.
use esbuild_bundler::*;
use std::sync::Arc;

fn bytes(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0);
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

const GOLDEN: &str = include_str!("golden/bundler.tsv");

#[test]
fn helpers_against_go() {
    let mocks = [fs::MockKind::MockUnix, fs::MockKind::MockWindows]
        .map(|kind| fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), kind, b""));
    for (index, line) in GOLDEN.lines().enumerate() {
        let p: Vec<_> = line.split('\t').collect();
        match p[0] {
            "sanitize" => assert_eq!(sanitize_file_path_for_virtual_module_path(&bytes(p[1])), bytes(p[2]), "{line}"),
            "hash" => assert_eq!(hash_for_file_name(&bytes(p[1])), p[2], "{line}"),
            "path" => {
                let mut input = graph::InputFile::default();
                let path = &mut Arc::make_mut(&mut input.source).key_path;
                path.text = bytes(p[3]);
                path.namespace = p[5].to_string();
                let options =
                    config::Options { abs_output_base: String::from_utf8(bytes(p[2])).unwrap(), ..Default::default() };
                assert_eq!(
                    path_relative_to_outbase(
                        &input,
                        &options,
                        mocks[p[1].parse::<usize>().unwrap()].as_ref(),
                        p[6] == "true",
                        &bytes(p[4])
                    ),
                    (bytes(p[7]), bytes(p[8])),
                    "{} {line}",
                    index + 1
                );
            }
            k if k.starts_with("ancestor") || k.starts_with("loader-") || k.starts_with("options-") || k == "scan" => {
                continue
            }
            _ => panic!("unknown row {line}"),
        }
    }
}

use std::collections::HashMap;
use std::fmt::Write;

fn hex(s: impl AsRef<[u8]>) -> String {
    let mut result = String::with_capacity(2 * s.as_ref().len());
    for b in s.as_ref() {
        write!(result, "{b:02x}").unwrap()
    }
    result
}

fn entries(out: &mut String, ep: &[graph::EntryPoint]) {
    for e in ep {
        writeln!(out, "E {} {} {}", e.source_index, hex(&e.output_path), e.output_path_was_auto_generated).unwrap()
    }
}

fn indices(items: &[u32]) -> String {
    format!("{items:?}").replace(',', "")
}

fn record_message(out: &mut String, d: &logger::MsgData) {
    write!(out, " {} {}", hex(&d.text), d.disable_maximum_width).unwrap();
    if let Some(l) = &d.location {
        write!(
            out,
            " @{}:{}:{}:{}:{}:{}:{}:{}",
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
    out.push('\n');
}

fn pipeline(mode: &str, names: &str, files: HashMap<Vec<u8>, Vec<u8>>) -> String {
    let mut log = logger::new_defer_log(logger::DeferLogAll, Default::default());
    let mut o = config::Options {
        mode: config::ModeBundle,
        abs_output_dir: "/out".into(),
        output_format: config::FormatESModule,
        needs_metafile: true,
        source_map: config::SourceMapInline,
        extension_order: [".tsx", ".ts", ".jsx", ".js", ".css", ".json"].map(String::from).to_vec(),
        extension_to_loader: default_extension_to_loader_map(),
        ..Default::default()
    };
    o.extension_to_loader.extend(
        [
            (".gcss", config::LoaderGlobalCSS),
            (".copy", config::LoaderCopy),
            (".asset", config::LoaderFile),
            (".bytes", config::LoaderBinary),
            (".b64", config::LoaderBase64),
            (".url", config::LoaderDataURL),
            (".empty", config::LoaderEmpty),
        ]
        .map(|(k, v)| (k.to_owned(), v)),
    );
    let mut inputs = names
        .split(',')
        .map(|name| EntryPoint { input_path: name.as_bytes().to_vec(), ..Default::default() })
        .collect::<Vec<_>>();
    let mut call = config::BuildCall;
    match mode {
        "min" => {
            o.metafile_format = config::MinifiedMetafile;
            o.minify_identifiers = true
        }
        "nomap" => o.source_map = config::SourceMapNone,
        "exclude" => o.exclude_sources_content = true,
        "ascii" => o.ascii_only = true,
        "pass" => o.mode = config::ModePassThrough,
        "split" => o.code_splitting = true,
        "nometafile" => o.needs_metafile = false,
        "abs" => {
            o.log_path_style = logger::AbsPath;
            o.metafile_path_style = logger::AbsPath
        }
        "stdout" => o.write_to_stdout = true,
        "out" => o.abs_output_file = "/out/custom.zip".into(),
        "custom" => inputs[0].output_path = b"other/name.xyz".to_vec(),
        "namespace" => inputs[0].input_path_in_file_namespace = true,
        "stdin" | "transform" => {
            let mut stdin = config::StdinInfo {
                contents: files[format!("/p/{names}").as_bytes()].clone().into(),
                abs_resolve_dir: "/p".into(),
                loader: config::LoaderJS,
                source_file: "stdin.js".into(),
            };
            inputs.clear();
            if mode == "transform" {
                call = config::TransformCall;
                stdin.loader = config::LoaderTS;
                o.mode = config::ModePassThrough
            }
            o.stdin = Some(Arc::new(stdin));
        }
        "inject" => o.inject_paths = vec!["/p/inject.js".into()],
        "volume" => {
            o.plugins = vec![config::Plugin {
                name: "volume".into(),
                on_resolve: vec![config::OnResolve {
                    name: String::new(),
                    namespace: String::new(),
                    filter: config::Regexp::compile(".*").unwrap(),
                    callback: Arc::new(|_| config::OnResolveResult {
                        path: logger::Path { namespace: "v".into(), text: b"input".to_vec(), ..Default::default() },
                        ..Default::default()
                    }),
                }],
                on_load: vec![config::OnLoad {
                    name: String::new(),
                    namespace: "v".into(),
                    filter: config::Regexp::compile(".*").unwrap(),
                    callback: Arc::new(|_| config::OnLoadResult {
                        contents: Some("export default 1".into()),
                        loader: config::LoaderJS,
                        ..Default::default()
                    }),
                }],
                ..Default::default()
            }]
        }
        "plugin" => {
            o.plugins = vec![config::Plugin {
                name: "example".into(),
                on_resolve: vec![config::OnResolve {
                    filter: config::Regexp::compile("^(virtual|outside)$").unwrap(),
                    name: String::new(),
                    namespace: String::new(),
                    callback: Arc::new(|a| {
                        if a.path == "outside" {
                            return config::OnResolveResult {
                                external: true,
                                path: logger::Path {
                                    namespace: "file".into(),
                                    text: b"/p/outside.js".to_vec(),
                                    ..Default::default()
                                },
                                is_side_effect_free: true,
                                ..Default::default()
                            };
                        }
                        config::OnResolveResult {
                            path: logger::Path {
                                namespace: "v".into(),
                                text: b"virtual".to_vec(),
                                ..Default::default()
                            },
                            plugin_data: Some(Arc::new("plugin-data")),
                            is_side_effect_free: true,
                            ..Default::default()
                        }
                    }),
                }],
                on_load: vec![config::OnLoad {
                    filter: config::Regexp::compile(".*").unwrap(),
                    name: String::new(),
                    namespace: "v".into(),
                    callback: Arc::new(|a| {
                        let data = a.plugin_data.unwrap();
                        let text = format!("export default '{}'", data.downcast_ref::<&str>().unwrap());
                        config::OnLoadResult {
                            contents: Some(text.into_bytes().into()),
                            loader: config::LoaderJS,
                            ..Default::default()
                        }
                    }),
                }],
                ..Default::default()
            }]
        }
        "verbose" => log.level = logger::LevelVerbose,
        "debug" => log.level = logger::LevelDebug,
        "info" => log.level = logger::LevelInfo,
        "std" | "overwrite" | "windows" => {}
        _ => panic!("unknown mode {mode}"),
    }
    let mut timer = helpers::Timer::default();
    let b = scan_bundle(
        call,
        log.clone(),
        if mode == "windows" || mode == "volume" {
            fs::mock_fs(files, fs::MockWindows, br"C:\p")
        } else {
            fs::mock_fs(files, fs::MockKind::MockUnix, b"/p")
        },
        Arc::new(cache::make_cache_set()),
        &inputs,
        o,
        &mut timer,
    );
    let mut s = String::new();
    writeln!(s, "B {} {}", hex(&b.options.abs_output_base), b.options.metafile_format as u8).unwrap();
    entries(&mut s, &b.entry_points);
    let mut inputs_for_link = Vec::new();
    for (i, sf) in b.files.iter().enumerate() {
        let f = &sf.input_file;
        inputs_for_link.push(f.clone());
        let p = &f.source.key_path;
        writeln!(
            s,
            "F {i} {} {}:{}:{} {} {} {} {} {} {} {:x} {:x}",
            f.source.index,
            hex(&p.namespace),
            hex(&p.text),
            hex(&p.ignored_suffix),
            hex(&f.source.pretty_paths.abs),
            hex(&f.source.pretty_paths.rel),
            hex(&f.source.identifier_name),
            f.loader as u8,
            f.side_effects.kind as u8,
            f.omit_from_source_maps_and_metafile,
            xxhash::sum64(&f.source.contents),
            xxhash::sum64(sf.json_metadata_chunk.as_bytes())
        )
        .unwrap();
        match &f.repr {
            graph::InputFileRepr::JS(r) => {
                let tree = if i == 0 {
                    String::new()
                } else {
                    js_ast_text::dump_with_import_records(r.ast.get(), r.import_records())
                        .replace(&b.unique_key_prefix, "<prefix>")
                };
                writeln!(
                    s,
                    "J {} {} {:x}",
                    r.css_source_index.get_index(),
                    sf.is_async_or_has_async_dependency,
                    xxhash::sum64(tree.as_bytes())
                )
                .unwrap();
            }
            graph::InputFileRepr::CSS(r) => {
                let t = r.ast.get();
                writeln!(
                    s,
                    "C {} {} {} {} {}",
                    r.js_source_index.get_index(),
                    t.rules.len(),
                    t.local_scope.len(),
                    t.global_scope.len(),
                    css_ast::hash_rules(0, &t.rules)
                )
                .unwrap()
            }
            graph::InputFileRepr::Copy(r) => writeln!(
                s,
                "U {}",
                hex(String::from_utf8(r.url_for_code.clone()).unwrap().replace(&b.unique_key_prefix, "<prefix>"))
            )
            .unwrap(),
            _ => {}
        }
        for r in f.repr.import_records().unwrap_or_default() {
            writeln!(
                s,
                "R {} {} {} {} {} {} {} {} {}",
                r.kind as u8,
                r.phase as u8,
                r.flags.0,
                hex(&r.path.text),
                hex(&r.path.namespace),
                r.source_index.get_index(),
                r.copy_source_index.get_index(),
                r.range.loc.start,
                r.range.len
            )
            .unwrap();
        }
        for a in &f.additional_files {
            writeln!(
                s,
                "A {} {} {} {}",
                hex(&a.abs_path),
                hex(&a.contents),
                hex(&a.json_metadata_chunk),
                a.can_be_merged
            )
            .unwrap()
        }
    }
    if !log.has_errors() {
        writeln!(s, "DFS {}", indices(&find_reachable_files(&inputs_for_link, &b.entry_points))).unwrap();
        let (out, meta) = b.compile(
            log.clone(),
            &mut timer,
            Some(&mut config::MangleCache::new()),
            &mut |_, _, _, _, _, files, ep, prefix, reach, data| {
                let mut record = String::new();
                let linked = files.clone_linker_graph(reach.to_vec(), ep, b.options.code_splitting);
                for &index in reach {
                    if let graph::LinkerRepr::JS(js) = &linked.files[index as usize].repr {
                        assert_eq!(
                            js.meta.is_async_or_has_async_dependency,
                            b.files[index as usize].is_async_or_has_async_dependency
                        );
                    }
                }
                writeln!(record, "L {} {} {}", files.len(), prefix == b.unique_key_prefix, indices(reach)).unwrap();
                entries(&mut record, ep);
                for (i, d) in data().iter().enumerate() {
                    write!(record, "M {i} {}", d.line_offset_tables.len()).unwrap();
                    for q in &d.quoted_contents {
                        write!(record, " {}", hex(q)).unwrap()
                    }
                    // Exercise the private byte-to-UTF-16 tables at every source offset.
                    if !d.line_offset_tables.is_empty() {
                        let mut cb = sourcemap::make_chunk_builder(None, &d.line_offset_tables, false);
                        let contents = &files[i].source.contents;
                        for j in 0..=contents.len() {
                            cb.add_source_mapping(logger::Loc { start: j as i32 }, "", &contents[..j])
                        }
                        write!(record, " :{}", hex(cb.generate_chunk(contents).buffer.data)).unwrap();
                    }
                    record.push('\n');
                }
                let path =
                    if mode == "overwrite" { "/p/x.js".into() } else { format!("/out/{}.js", ep[0].source_index) };
                let mut result = vec![graph::OutputFile {
                    abs_path: path.into_bytes(),
                    contents: record.into_bytes(),
                    json_metadata_chunk: r#"{"bytes":42}"#.into(),
                    ..Default::default()
                }];
                for &i in reach {
                    result.extend_from_slice(&files[i as usize].additional_files)
                }
                result
            },
        );
        for f in out {
            writeln!(s, "O {} {}", hex(f.abs_path), hex(f.contents)).unwrap()
        }
        writeln!(s, "JSON {}", hex(meta)).unwrap()
    }
    for m in log.done() {
        write!(s, "D {} {} {}", m.kind as u8, m.id.0, hex(&m.plugin_name)).unwrap();
        record_message(&mut s, &m.data);
        for n in m.notes {
            s.push('N');
            record_message(&mut s, &n)
        }
    }
    s
}

#[test]
fn scan_and_compile_against_go() {
    let mut count = 0;
    for line in GOLDEN.lines().filter(|s| s.starts_with("scan\t")) {
        let p: Vec<_> = line.split('\t').collect();
        let files = p[4]
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|pair| {
                let (path, text) = pair.split_once(':').unwrap();
                (bytes(path), bytes(text))
            })
            .collect();
        let actual = pipeline(p[2], p[3], files);
        if let Some(hash) = p[5].strip_prefix('#') {
            assert_eq!(
                format!("{:x}", xxhash::sum64(actual.as_bytes())),
                hash,
                "scan-{} {} {}\n{actual}",
                p[1],
                p[2],
                p[3]
            );
        } else {
            assert_eq!(actual, String::from_utf8(bytes(p[5])).unwrap(), "scan-{} {} {}", p[1], p[2], p[3]);
        }
        count += 1;
    }
    assert!(count >= 1000);
}
