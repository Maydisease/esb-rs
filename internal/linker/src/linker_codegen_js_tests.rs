use super::*;
use crate::linker_codegen_tests::{hex, unhex, with_context};
use std::fmt::Write;

pub(crate) fn check_case(fields: &[&str]) {
    match fields[1] {
        "move" => {
            let text = unhex(fields[2]);
            let i = fields[3].parse().unwrap();
            assert_eq!(crate::debug::move_before_export(&text, i).to_string(), fields[4]);
            return;
        }
        "file" => return check_file(fields),
        "merge" => {}
        _ => panic!("{fields:?}"),
    }
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let stmts = fields[2]
        .bytes()
        .enumerate()
        .map(|(i, c)| {
            let loc = Loc { start: i as i32 };
            let data = if c == b'x' {
                S::SEmpty(SEmpty)
            } else {
                S::SLocal(alloc.new_box(SLocal {
                    kind: [LocalVar, LocalLet, LocalConst][(c.to_ascii_lowercase() - b'a') as usize],
                    is_export: c.is_ascii_uppercase(),
                    decls:
                        alloc.vec_from_iter([Decl {
                            binding: Binding { loc, ..Default::default() },
                            ..Default::default()
                        }]),
                    ..Default::default()
                }))
            };
            PrintStmt::Owned(Stmt { loc, data })
        })
        .collect();
    let mut actual = String::new();
    for stmt in merge_adjacent_local_stmts(alloc, stmts) {
        let PrintStmt::Owned(stmt) = stmt else { unreachable!() };
        write!(&mut actual, "{}:", stmt.loc.start).unwrap();
        if let S::SLocal(s) = stmt.data {
            for d in s.decls.iter() {
                write!(&mut actual, "{},", d.binding.loc.start).unwrap();
            }
        }
    }
    assert_eq!(actual, fields[3], "{fields:?}");
}

fn check_file(fields: &[&str]) {
    let n: usize = fields[2].parse().unwrap();
    let text = String::from_utf8(unhex(fields[3])).unwrap();
    let parser_options = config::Options {
        tree_shaking: true,
        mode: config::ModeBundle,
        output_format: config::FormatESModule,
        mangle_props: Some(config::Regexp::compile("_$").unwrap()),
        ..Default::default()
    };
    let mut options = config::Options {
        mode: if n >= 36 { config::ModePassThrough } else { config::ModeBundle },
        output_format: [config::FormatPreserve, config::FormatIIFE, config::FormatCommonJS, config::FormatESModule]
            [n & 3],
        minify_syntax: n & 8 != 0,
        minify_whitespace: n & 16 != 0,
        profiler_names: n & 4 != 0,
        platform: config::PlatformNode,
        ascii_only: n & 16 == 0,
        needs_metafile: true,
        metafile_format: if n & 4 != 0 { config::MinifiedMetafile } else { config::UnminifiedMetafile },
        ..Default::default()
    };
    if n & 8 != 0 {
        options.unsupported_js_features |= compat::ARROW | compat::OBJECT_EXTENSIONS;
    }
    if n & 16 != 0 {
        options.unsupported_js_features |= compat::ARBITRARY_MODULE_NAMESPACE_NAMES;
        options.global_name = vec!["global".into()];
    }
    let mut files = Vec::new();
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    for (i, source_text) in
        ["var __reExport, __toCommonJS, __toESM, __require, __commonJS, __esm, module", &text, "export var value=4"]
            .into_iter()
            .enumerate()
    {
        let source = logger::Source {
            index: i as u32,
            identifier_name: ["runtime", "main", "dep"][i].into(),
            contents: source_text.as_bytes().to_vec().into(),
            pretty_paths: logger::PrettyPaths { rel: "dir/foo 雪.js".into(), ..Default::default() },
            ..Default::default()
        };
        let ast = arena::Frozen::<cache::CachedJS>::new_with(source.clone(), |alloc, src| {
            let opts = js_parser::options_from_config(&parser_options).clone_in_with(alloc, &[], &[]);
            let (mut tree, ok) = js_parser::parse(alloc, log.clone(), src, opts);
            assert!(ok, "{source_text}");
            if i == 1 && (text == "export default 5" || text.starts_with("export default {")) {
                tree.has_lazy_export = true;
            }
            if i == 1 && n < 4 && tree.parts.len() > 1 {
                // Note: Go shares the slice with part 1.
                tree.parts[0].stmts =
                    alloc.vec_from_iter(tree.parts[1].stmts.iter().map(|s| s.clone_into_arena(alloc)));
            }
            tree
        });
        files.push(graph::InputFile {
            source: source.into(),
            repr: graph::InputFileRepr::JS(graph::InputJSRepr {
                ast: ast.into(),
                import_records: None,
                css_source_index: Default::default(),
            }),
            loader: config::LoaderJS,
            ..Default::default()
        });
    }
    if n == 27 || n == 32 {
        files[1].loader = config::LoaderFile;
        files[1].unique_key_for_additional_file = "KEYA00000001".into();
    }
    let mut entries = Vec::new();
    if n % 5 != 0 || n >= 36 {
        entries.push(graph::EntryPoint { source_index: 1, ..Default::default() });
    }
    with_context(&options, &files, &entries, |c| {
        let graph::LinkerRepr::JS(runtime) = &c.graph.files[0].repr else { unreachable!() };
        let members = &runtime.ast.scopes[runtime.ast.module_scope].members;
        let runtime = |name: &[u8]| members[name].r#ref;
        c.cjs_runtime_ref = runtime(b"__commonJS");
        c.esm_runtime_ref = runtime(b"__esm");
        c.unbound_module_ref = runtime(b"module");
        let wraps = [graph::WrapNone, graph::WrapCJS, graph::WrapESM];
        c.graph.files[2].is_live = n % 7 != 0;
        let graph::LinkerRepr::JS(other) = &mut c.graph.files[2].repr else { unreachable!() };
        other.meta.wrap = wraps[(n / 3) % 3];
        other.meta.is_async_or_has_async_dependency = n % 2 != 0;
        let namespace_ref = other.ast.exports_ref;
        if n & 8 != 0 {
            other.exports_kind = ExportsESMWithDynamicFallback;
        }
        let graph::LinkerRepr::JS(repr) = &mut c.graph.files[1].repr else { unreachable!() };
        for &r in repr.ast.mangled_props.values() {
            c.mangled_props.insert(r, b"q");
        }
        for record in &mut repr.import_records {
            if (12..36).contains(&n) {
                record.source_index = ast::make_index32(2);
            }
            if n % 3 != 0 {
                record.flags |= ast::CALLS_RUN_TIME_RE_EXPORT_FN;
            }
        }
        for (i, part) in repr.parts.iter_mut().enumerate() {
            part.is_live = n % 11 != 6 || i % 2 == 0;
        }
        repr.meta.wrap = wraps[(n / 4) % 3];
        repr.meta.is_async_or_has_async_dependency = n % 2 != 0;
        repr.meta.force_include_exports_for_entry_point = n & 8 != 0;
        if repr.meta.wrap != graph::WrapNone {
            repr.meta.wrapper_part_index = ast::make_index32(repr.parts.len() as u32);
            repr.parts.push(graph::LinkerPart { is_live: true, ..Default::default() });
        }
        let mut aliases: Vec<_> = repr.meta.resolved_exports.keys().copied().collect();
        aliases.sort();
        repr.meta.sorted_and_filtered_export_aliases.clone_from(&aliases);
        for (i, alias) in aliases.iter().enumerate() {
            let tmp = c.graph.generate_new_symbol(1, ast::SymbolOther, b"tmp");
            let target = if i == 0 && n % 3 == 0 {
                let target = c.graph.generate_new_symbol(1, ast::SymbolOther, b"ns_value");
                c.graph.symbols.get_mut(target).namespace_alias =
                    Some(Box::new(ast::NamespaceAlias { alias: b"prop", namespace_ref }));
                Some(target)
            } else {
                None
            };
            let graph::LinkerRepr::JS(repr) = &mut c.graph.files[1].repr else { unreachable!() };
            repr.meta.cjs_export_copies.push(tmp);
            if let Some(target) = target {
                repr.meta.imports_to_bind.insert(
                    repr.meta.resolved_exports[alias].r#ref,
                    graph::ImportData { source_index: 1, r#ref: target, ..Default::default() },
                );
            }
        }
        let print = PrintContext::from(&*c);
        let mut parts =
            PartRange { source_index: 1, part_index_end: print.repr(1).parts.len() as u32, ..Default::default() };
        match n {
            0 => parts.part_index_end = 0,
            1 => parts.part_index_end = 1,
            2 => parts.part_index_begin = 1,
            3 => {
                parts.part_index_begin = 1;
                parts.part_index_end = 1;
            }
            _ => {}
        }
        let r = renamer::new_no_op_renamer(&c.graph.symbols);
        let result = print
            .generate_code_for_file_in_chunk_js(
                &r,
                parts,
                runtime(b"__toCommonJS"),
                runtime(b"__toESM"),
                runtime(b"__require"),
                &[],
            )
            .print_result;
        let tail =
            print.generate_entry_point_tail_js(&r, runtime(b"__toCommonJS"), runtime(b"__toESM"), 1).print_result;
        assert_eq!(hex(&result.js), fields[4], "body n={n} {text}");
        assert_eq!(hex(&tail.js), fields[5], "tail n={n} {text}");
        assert_eq!(hex(result.json_metadata_imports.join("\n").as_bytes()), fields[6], "metadata n={n} {text}");
        let mut errors = String::new();
        for msg in c.log.done() {
            if msg.kind == logger::Error {
                write!(errors, "{},", hex(msg.data.text.as_bytes())).unwrap();
            }
        }
        assert_eq!(errors, fields[7], "errors n={n} {text}");
        assert_eq!(c.generate_extra_data_for_file_js(1), "");
    });
}
