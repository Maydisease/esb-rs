use ast::{make_index32, Ref, INVALID_REF};
use std::fmt::Write;
use std::sync::Arc;

use arena::Frozen;
use esbuild_graph::*;

const GOLDEN: &str = include_str!("golden/graph.tsv");

fn empty_js(alloc: arena::Alloc<'_>) -> js_ast::AST<'_> {
    let mut tree = js_ast_text::load(
        "AST
  exports_kind: ExportsNone
  exports_ref: 0:0
  module_ref: 0:0
  wrapper_ref: 0:0
  symbols [0]
  scopes [0]
  parts [0]
",
        alloc,
    );
    tree.module_scope = tree.scopes.new_scope(js_ast::Scope::default());
    tree
}

#[test]
fn input_and_meta() {
    let mut rows = GOLDEN.lines();
    assert_eq!(
        rows.next().unwrap(),
        format!(
            "kinds\t{} {} {} {} {} {} {} {}",
            SideEffectsKind::default() as u8,
            NoSideEffects_PackageJSON as u8,
            NoSideEffects_EmptyAST as u8,
            NoSideEffects_PureData as u8,
            NoSideEffects_PureData_FromPlugin as u8,
            WrapKind::default() as u8,
            WrapCJS as u8,
            WrapESM as u8
        )
    );
    let mut checked = 0;
    for row in rows.filter(|row| row.starts_with("input\t")) {
        let mut fields = row.split('\t').skip(1);
        let n = fields.next().unwrap().parse().unwrap();
        let records = vec![ast::ImportRecord::default(); n];
        let repr = match fields.next().unwrap() {
            "*graph.JSRepr" => InputFileRepr::JS(InputJSRepr {
                ast: Arc::new(Frozen::<cache::CachedJS>::new(|alloc| {
                    let mut tree = empty_js(alloc);
                    tree.import_records = records;
                    tree
                })),
                import_records: None,
                css_source_index: Default::default(),
            }),
            "*graph.CSSRepr" => InputFileRepr::CSS(InputCSSRepr {
                ast: Arc::new(Frozen::<cache::CachedCSS>::new(|_| css_ast::AST {
                    import_records: records,
                    ..Default::default()
                })),
                import_records: None,
                js_source_index: Default::default(),
            }),
            "*graph.CopyRepr" => InputFileRepr::Copy(CopyRepr::default()),
            _ => panic!("{row}"),
        };
        assert_eq!(
            repr.import_records().map_or(-1, |r| r.len() as i32),
            fields.next().unwrap().parse::<i32>().unwrap(),
            "{row}"
        );
        checked += 1;
    }
    assert_eq!(checked, 9);
    assert!(InputFileRepr::None.import_records().is_none());
}

// Same scan inputs as fixture in the Go oracle.
const ENUM_KEY: &[u8] = b"\xed\xa0\x80";

fn sym(source_index: u32, inner_index: u32) -> Ref {
    Ref { source_index, inner_index }
}

fn symbol(name: &[u8]) -> ast::Symbol<'_> {
    ast::Symbol { original_name: name, link: ast::AtomicRef::new(INVALID_REF), ..Default::default() }
}

fn js_file(id: u32, targets: &[u32]) -> InputFileRepr {
    let frozen = Frozen::<cache::CachedJS>::new(|alloc| {
        let mut tree = empty_js(alloc);
        let r = sym(id, 2);
        tree.scopes[tree.module_scope].generated.push(r);
        tree.exports_ref = sym(id, 0);
        tree.module_ref = sym(id, 1);
        tree.exports_kind =
            [js_ast::ExportsNone, js_ast::ExportsCommonJS, js_ast::ExportsESM, js_ast::ExportsESMWithDynamicFallback]
                [(id % 4) as usize];
        tree.uses_exports_ref = id == 2;
        tree.uses_module_ref = id == 3;
        tree.symbols =
            vec![symbol(b"exports"), symbol(b"module"), ast::Symbol { use_count_estimate: id + 1, ..symbol(b"x\xff") }];
        tree.named_exports
            .insert("__helper", js_ast::NamedExport { r#ref: r, alias_loc: logger::Loc { start: id as i32 + 10 } });
        tree.named_imports.insert(
            r,
            js_ast::NamedImport { alias: "π".as_bytes(), local_parts_with_uses: vec![2, 0], ..Default::default() },
        );
        tree.top_level_symbol_to_parts_from_parser.insert(r, vec![2, 0]);
        tree.top_level_symbol_to_parts_from_parser.insert(tree.exports_ref, vec![0]);
        tree.parts = vec![
            js_ast::Part {
                stmts: alloc.vec_from_iter([js_ast::Stmt {
                    data: js_ast::S::SEmpty(js_ast::SEmpty),
                    loc: logger::Loc { start: id as i32 + 1 },
                }]),
                scopes: vec![tree.module_scope],
                import_record_indices: vec![0],
                declared_symbols: vec![js_ast::DeclaredSymbol { r#ref: r, is_top_level: true }],
                symbol_uses: [(r, js_ast::SymbolUse { count_estimate: u32::MAX - 1 })].into_iter().collect(),
                symbol_call_uses: [(
                    r,
                    js_ast::SymbolCallUse { call_count_estimate: 3, single_arg_non_spread_call_count_estimate: 1 },
                )]
                .into_iter()
                .collect(),
                import_symbol_property_uses: [(
                    r,
                    [(ENUM_KEY, js_ast::SymbolUse { count_estimate: 5 })].into_iter().collect(),
                )]
                .into_iter()
                .collect(),
                dependencies: vec![js_ast::Dependency { source_index: id, part_index: 1 }],
                can_be_removed_if_unused: id == 0,
                force_tree_shaking: id == 1,
                is_live: id == 2,
            },
            Default::default(),
            Default::default(),
        ];
        if id != 0 {
            tree.ts_enums.insert(
                r,
                [(ENUM_KEY, js_ast::TSEnumValue { string: Some(alloc.slice(&[0xdc00, id as u16])), number: 0.0 })]
                    .into_iter()
                    .collect(),
            );
            tree.ts_enums.insert(
                INVALID_REF,
                [(b"n".as_slice(), js_ast::TSEnumValue { string: None, number: id as f64 })].into_iter().collect(),
            );
            tree.const_values.insert(
                r,
                js_ast::ConstValue { kind: js_ast::ConstValueNumber, number: -(id as f64), ..Default::default() },
            );
            tree.const_values.insert(
                INVALID_REF,
                js_ast::ConstValue {
                    kind: js_ast::ConstValueString,
                    string: alloc.slice(&[0xd800, id as u16]),
                    ..Default::default()
                },
            );
        }
        let assertion = |keyword| Some(Arc::new(ast::ImportAssertOrWith { keyword, ..Default::default() }));
        if id == 1 {
            tree.import_records = vec![
                ast::ImportRecord {
                    kind: ast::ImportStmt,
                    source_index: make_index32(3),
                    assert_or_with: assertion(ast::AssertKeyword),
                    ..Default::default()
                },
                ast::ImportRecord {
                    kind: ast::ImportDynamic,
                    assert_or_with: assertion(ast::WithKeyword),
                    ..Default::default()
                },
            ];
        }
        for (j, &target) in targets.iter().enumerate() {
            if id == 1 + (j % 2) as u32 {
                tree.import_records.push(ast::ImportRecord {
                    kind: ast::ImportDynamic,
                    source_index: make_index32(target),
                    assert_or_with: if j % 3 == 2 {
                        None
                    } else {
                        assertion(if j % 2 == 0 { ast::AssertKeyword } else { ast::WithKeyword })
                    },
                    ..Default::default()
                });
            }
        }
        tree
    });
    InputFileRepr::JS(InputJSRepr {
        ast: Arc::new(frozen),
        import_records: None,
        css_source_index: if id == 3 { make_index32(4) } else { Default::default() },
    })
}

fn fixture(targets: &[u32]) -> Vec<InputFile> {
    (0..8)
        .map(|id| {
            let repr = match id {
                4 => InputFileRepr::CSS(InputCSSRepr {
                    import_records: None,
                    js_source_index: make_index32(3),
                    ast: Arc::new(Frozen::<cache::CachedCSS>::new(|_| css_ast::AST {
                        symbols: vec![symbol(b"c\xff")],
                        import_records: vec![ast::ImportRecord {
                            kind: ast::ImportAt,
                            source_index: make_index32(5),
                            ..Default::default()
                        }],
                        ..Default::default()
                    })),
                }),
                5 => InputFileRepr::Copy(CopyRepr { url_for_code: b"./\xfe.png".to_vec() }),
                6 => InputFileRepr::None,
                _ => js_file(id, targets),
            };
            let source =
                logger::Source { index: id, contents: b"a\r\n\xcf\x80\xff\nz".as_slice().into(), ..Default::default() };
            InputFile { repr, source: Arc::new(source), ..Default::default() }
        })
        .collect()
}

fn entries(ids: &[u32]) -> Vec<EntryPoint> {
    ids.iter()
        .enumerate()
        .map(|(j, &id)| EntryPoint {
            source_index: id,
            output_path: vec![b'/', 0xff, id as u8],
            output_path_was_auto_generated: j % 2 == 0,
        })
        .collect()
}

fn parse_list(s: &str) -> Vec<u32> {
    s[1..s.len() - 1].split_whitespace().map(|n| n.parse().unwrap()).collect()
}

fn list<T: std::fmt::Debug>(items: &[T]) -> String {
    format!("{items:?}").replace(", ", " ")
}

fn show_ref(r: Ref) -> String {
    format!("{{{} {}}}", r.source_index, r.inner_index)
}

fn refs(items: &[Ref]) -> String {
    format!("[{}]", items.iter().map(|&r| show_ref(r)).collect::<Vec<_>>().join(" "))
}

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(s, "{byte:02x}").unwrap();
    }
    s
}

fn describe(g: &mut LinkerGraph<'_>) -> String {
    let mut b = String::new();
    for ep in g.entry_points() {
        write!(b, "{}:{}:{},", ep.source_index, hex(&ep.output_path), ep.output_path_was_auto_generated).unwrap();
    }
    write!(b, "|{}|{}", list(&g.reachable_files), list(&g.stable_source_indices)).unwrap();
    for (i, f) in g.files.iter().enumerate() {
        write!(
            b,
            "|{}:{}:{}:{}:{}",
            f.input_file.source.index,
            f.is_entry_point(),
            f.is_user_specified_entry_point(),
            f.distance_from_entry_point,
            hex(f.entry_bits.string())
        )
        .unwrap();
        let symbols = &g.symbols.symbols_for_source[i];
        write!(b, ":{}", symbols.len()).unwrap();
        if let Some(last) = symbols.last() {
            write!(b, ":{}:{}", hex(last.original_name), last.use_count_estimate).unwrap();
        }
        match &f.repr {
            LinkerRepr::JS(repr) => {
                let r = sym(i as u32, 2);
                let ex = &repr.meta.resolved_exports["__helper"];
                write!(
                    b,
                    ":J{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
                    repr.css_source_index.get_index(),
                    repr.exports_kind as u8,
                    repr.uses_exports_ref,
                    repr.uses_module_ref,
                    repr.meta.resolved_exports.len(),
                    show_ref(ex.r#ref),
                    ex.source_index,
                    ex.name_loc.start,
                    refs(&repr.module_scope_generated),
                    list(&repr.named_imports[&r].local_parts_with_uses),
                    list(repr.top_level_symbol_to_parts(r))
                )
                .unwrap();
                if let Some(m) = g.ts_enums.get(&r) {
                    write!(
                        b,
                        ":{}:{}:{:.0}",
                        list(m[ENUM_KEY].string.unwrap()),
                        g.const_values[&r].kind as u8,
                        g.const_values[&r].number
                    )
                    .unwrap();
                }
            }
            LinkerRepr::CSS(repr) => write!(b, ":C{}", repr.js_source_index.get_index()).unwrap(),
            LinkerRepr::Copy(repr) => write!(b, ":U{}", hex(&repr.url_for_code)).unwrap(),
            LinkerRepr::None => b.push_str(":-"),
        }
        if let Some(records) = f.repr.import_records() {
            b.push('/');
            for rec in records {
                let a = rec.assert_or_with.as_ref().map_or_else(|| "-".to_string(), |a| (a.keyword as u8).to_string());
                write!(b, "{}.{}.{a},", rec.kind as u8, rec.source_index.get_index()).unwrap();
            }
        }
    }
    write!(
        b,
        "|{}:{}:{:.0}:{}",
        g.ts_enums.len(),
        g.const_values.len(),
        g.ts_enums[&INVALID_REF][b"n".as_slice()].number,
        list(g.const_values[&INVALID_REF].string)
    )
    .unwrap();
    let f = &mut g.files[1];
    for start in [6, 0, 3, 5, 8] {
        let loc =
            f.line_column_tracker().msg_location_or_nil(logger::Range { loc: logger::Loc { start }, len: 0 }).unwrap();
        write!(b, "|{}:{}:{}", loc.line, loc.column, hex(&loc.line_text)).unwrap();
    }
    b
}

#[test]
fn clone_graph() {
    let mut checked = 0;
    for (line, row) in GOLDEN.lines().enumerate().filter(|(_, r)| r.starts_with("clone\t")) {
        let fields: Vec<_> = row.split('\t').collect();
        let inputs = fixture(&parse_list(fields[4]));
        let mut g = clone_linker_graph(
            &inputs,
            parse_list(fields[2]),
            &entries(&parse_list(fields[3])),
            fields[1].parse().unwrap(),
        );
        check_transcript(line + 1, fields[5], describe(&mut g));
        checked += 1;
    }
    assert_eq!(checked, 1152);
}

#[test]
fn entry_bits() {
    let mut checked = 0;
    for row in GOLDEN.lines().filter(|r| r.starts_with("bits\t")) {
        let fields: Vec<_> = row.split('\t').collect();
        let n: u32 = fields[1].parse().unwrap();
        let files = vec![InputFile::default(); n as usize + 1];
        let reach: Vec<_> = (0..=n).collect();
        let points = entries(&reach[1..]);
        let g = clone_linker_graph(&files, reach, &points, false);
        assert_eq!(g.entry_points(), points);
        for file in &g.files {
            assert_eq!(hex(file.entry_bits.string()), fields[2], "{row}");
        }
        checked += 1;
    }
    assert_eq!(checked, 15);
}

fn check_transcript(line: usize, expected: &str, transcript: String) {
    if let Some(hash) = expected.strip_prefix("fnv:") {
        let actual =
            transcript.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
        assert_eq!(format!("{actual:016x}"), hash, "graph.tsv line {line}: {transcript}");
    } else {
        assert_eq!(transcript, expected, "graph.tsv line {line}");
    }
}

fn exercise(g: &mut LinkerGraph<'_>, src: u32, mode: &str, additions: u32, count: u32) -> String {
    let mut b = String::new();
    let target = match mode {
        "other" | "generated" | "reexport" => (src + 1) % 4,
        "runtime" | "missing" => 0,
        _ => src,
    };
    let old = sym(target, 2);
    let fresh = g.generate_new_symbol(target, ast::SymbolConst, b"\xff\x00");
    let local = g.generate_new_symbol(target, ast::SymbolHoisted, b"");
    for r in [fresh, local] {
        let symbol = g.symbols.get(r);
        write!(b, "{}:{}:{}:{},", show_ref(r), symbol.kind as u8, hex(symbol.original_name), show_ref(symbol.link()))
            .unwrap();
    }
    let declared = |r, is_top_level| js_ast::DeclaredSymbol { r#ref: r, is_top_level };
    for j in 0..additions {
        let part = LinkerPart {
            declared_symbols: vec![
                declared(old, true),
                declared(fresh, true),
                declared(local, false),
                declared(old, j != 0),
            ],
            ..Default::default()
        };
        write!(b, "+{}", g.add_part_to_file(target, part)).unwrap();
    }
    let LinkerRepr::JS(to) = &g.files[target as usize].repr else { panic!() };
    write!(
        b,
        "|{}:{}:{}:{}:{}:{}",
        refs(&to.module_scope_generated),
        to.parts.len(),
        to.meta.top_level_symbol_to_parts_overlay.len(),
        list(to.top_level_symbol_to_parts(old)),
        list(to.top_level_symbol_to_parts(fresh)),
        list(to.top_level_symbol_to_parts(local))
    )
    .unwrap();

    let r = match mode {
        "exports" => sym(src, 0),
        "module" => sym(src, 1),
        "generated" => fresh,
        "missing" => Ref::default(),
        "reexport" => sym(src, 2),
        "runtime" | "local" | "other" => old,
        _ => panic!("unknown mode {mode}"),
    };
    let part_index = if additions == 2 { g.add_part_to_file(src, LinkerPart::default()) } else { 0 };
    for _ in 0..2 {
        match mode {
            "runtime" => g.generate_runtime_symbol_import_and_use(src, part_index, "__helper", count),
            "missing" => g.generate_runtime_symbol_import_and_use(src, part_index, "missing", count),
            _ => g.generate_symbol_import_and_use(src, part_index, r, count, target),
        }
        let LinkerRepr::JS(from) = &g.files[src as usize].repr else { panic!() };
        let part = &from.parts[part_index as usize];
        let binding = from.meta.imports_to_bind.get(&r).cloned().unwrap_or_default();
        let uses = part.symbol_uses.get(&r).copied().unwrap_or_default();
        let deps: Vec<_> = part.dependencies.iter().map(|d| sym(d.source_index, d.part_index)).collect();
        write!(
            b,
            "|{}:{}:{}:{}:{}:{}:{}:{}:{}",
            part_index,
            part.symbol_uses.len(),
            uses.count_estimate,
            from.uses_exports_ref,
            from.uses_module_ref,
            from.meta.imports_to_bind.len(),
            show_ref(binding.r#ref),
            binding.source_index,
            refs(&deps)
        )
        .unwrap();
    }
    b
}

#[test]
fn symbol_operations() {
    let mut checked = 0;
    for (line, row) in GOLDEN.lines().enumerate().filter(|(_, r)| r.starts_with("use\t")) {
        let fields: Vec<_> = row.split('\t').collect();
        let inputs = fixture(&[]);
        let mut g = clone_linker_graph(&inputs, vec![0, 1, 2, 3], &[], false);
        let transcript = exercise(
            &mut g,
            fields[1].parse().unwrap(),
            fields[2],
            fields[3].parse().unwrap(),
            fields[4].parse().unwrap(),
        );
        check_transcript(line + 1, fields[5], transcript);
        checked += 1;
    }
    assert_eq!(checked, 480);
}

#[test]
fn invalid_inputs() {
    let mut checked = 0;
    for row in GOLDEN.lines().filter(|r| r.starts_with("guard\t")) {
        let fields: Vec<_> = row.split('\t').collect();
        let count = fields[2].parse().unwrap();
        let panicked = std::panic::catch_unwind(|| {
            let inputs = fixture(&[]);
            let mut g = clone_linker_graph(&inputs, vec![1, 4], &[], false);
            match fields[1] {
                "source" => g.generate_symbol_import_and_use(u32::MAX, 0, Ref::default(), count, 1),
                "runtime" => g.generate_runtime_symbol_import_and_use(1, 0, "__helper", count),
                "part" => g.generate_symbol_import_and_use(1, u32::MAX, Ref::default(), count, 1),
                "target" => g.generate_symbol_import_and_use(1, 0, Ref::default(), count, 4),
                "css" => g.generate_symbol_import_and_use(4, 0, Ref::default(), count, 1),
                "add" => {
                    g.add_part_to_file(4, LinkerPart::default());
                }
                "symbol" => {
                    g.generate_new_symbol(4, ast::SymbolConst, b"");
                }
                _ => unreachable!(),
            }
        })
        .is_err();
        assert_eq!(panicked.to_string(), fields[3], "{row}");
        checked += 1;
    }
    assert_eq!(checked, 21);
}

#[test]
fn concurrent_links_share_only_immutable_input() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<InputFile>();
    let inputs = fixture(&[3, 1, 2, 3]);
    let start = std::sync::Barrier::new(2);
    let run = |split| {
        start.wait();
        let mut g = clone_linker_graph(&inputs, vec![3, 1, 2, 0, 4, 5, 6], &entries(&[1]), split);
        if split {
            let r = sym(1, 2);
            g.symbols.get(r).set_link(sym(1, 0));
            g.symbols.get_mut(sym(4, 0)).original_name = b"new";
            g.generate_new_symbol(1, ast::SymbolOther, b"new");
            g.generate_symbol_import_and_use(1, 0, r, 2, 1);
            g.generate_runtime_symbol_import_and_use(1, 0, "__helper", 1);
            g.add_part_to_file(
                1,
                LinkerPart {
                    declared_symbols: vec![js_ast::DeclaredSymbol { r#ref: r, is_top_level: true }],
                    ..Default::default()
                },
            );
            g.files[1].repr.import_records_mut().unwrap()[0].path.text.push(0xff);
            g.files[4].repr.import_records_mut().unwrap().clear();
            g.files[1].entry_bits.set_bit(0);
            let LinkerRepr::JS(js) = &mut g.files[1].repr else { panic!() };
            js.meta.resolved_exports.clear();
            js.named_imports.get_mut(&r).unwrap().local_parts_with_uses.clear();
            js.parts[0].stmts = &[];
            js.exports_kind = js_ast::ExportsNone;
        }
        g
    };
    let (changed, untouched) = std::thread::scope(|s| {
        let a = s.spawn(|| run(true));
        let b = s.spawn(|| run(false));
        (a.join().unwrap(), b.join().unwrap())
    });
    let InputFileRepr::JS(scan) = &inputs[1].repr else { panic!() };
    let LinkerRepr::JS(a) = &changed.files[1].repr else { panic!() };
    let LinkerRepr::JS(b) = &untouched.files[1].repr else { panic!() };
    let tree = scan.ast.get();
    let r = sym(1, 2);
    assert!(std::ptr::eq(a.ast, tree) && std::ptr::eq(b.ast, tree));
    assert!(std::ptr::eq(b.parts[0].stmts, &tree.parts[0].stmts[..]));
    assert!(a.parts[0].stmts.is_empty());
    assert_eq!(b.parts[0].stmts.len(), 1);
    assert_eq!(changed.entry_points().len(), 3);
    assert_eq!(untouched.entry_points().len(), 1);
    assert!(changed.files[1].entry_bits.has_bit(0));
    assert!(!untouched.files[1].entry_bits.has_bit(0));
    assert_eq!(changed.symbols.get(r).link(), sym(1, 0));
    assert_eq!(untouched.symbols.get(r).link(), INVALID_REF);
    assert_eq!(tree.symbols[2].link(), INVALID_REF);
    assert_eq!(tree.symbols.len(), 3);
    assert_eq!(a.module_scope_generated, [r, sym(1, 3)]);
    assert_eq!(b.module_scope_generated, [r]);
    assert_eq!(tree.scopes[tree.module_scope].generated, [r]);
    assert_eq!(a.top_level_symbol_to_parts(r), [2, 0, 3]);
    assert_eq!(b.top_level_symbol_to_parts(r), [2, 0]);
    assert_eq!(tree.top_level_symbol_to_parts_from_parser[&r], [2, 0]);
    assert!(a.import_records[2].assert_or_with.is_none());
    assert!(b.import_records[2].assert_or_with.is_some());
    assert!(tree.import_records[2].assert_or_with.is_some());
    assert!(b.import_records[0].path.text.is_empty());
    assert!(tree.import_records[0].path.text.is_empty());
    assert_eq!(a.parts[0].symbol_uses[&r].count_estimate, 0);
    assert_eq!(b.parts[0].symbol_uses[&r].count_estimate, u32::MAX - 1);
    assert_eq!(tree.parts[0].symbol_uses[&r].count_estimate, u32::MAX - 1);
    assert_eq!(b.parts[0].dependencies.len(), 1);
    assert_eq!(tree.parts[0].dependencies.len(), 1);
    assert!(b.meta.imports_to_bind.is_empty());
    assert_eq!(b.meta.resolved_exports["__helper"].r#ref, r);
    assert_eq!(b.named_imports[&r].local_parts_with_uses, [2, 0]);
    assert_eq!(tree.named_imports[&r].local_parts_with_uses, [2, 0]);
    assert_eq!(b.exports_kind, js_ast::ExportsCommonJS);
    let InputFileRepr::CSS(scan) = &inputs[4].repr else { panic!() };
    let LinkerRepr::CSS(css) = &untouched.files[4].repr else { panic!() };
    assert!(std::ptr::eq(css.ast, scan.ast.get()));
    assert_eq!(css.import_records.len(), 1);
    assert_eq!(css.ast.import_records.len(), 1);
    assert_eq!(untouched.symbols.get(sym(4, 0)).original_name, b"c\xff");
    assert_eq!(css.ast.symbols[0].original_name, b"c\xff");
}

#[test]
fn linker_statements_and_names() {
    let inputs = fixture(&[]);
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let stmts = alloc.vec_from_iter([js_ast::Stmt {
        data: js_ast::S::SExpr(alloc.new_box(js_ast::SExpr {
            value: js_ast::Expr { data: js_ast::E::ENull(js_ast::ENull), ..Default::default() },
            ..Default::default()
        })),
        loc: logger::Loc { start: 42 },
    }]);
    let mut g = clone_linker_graph(&inputs, vec![1], &[], false);
    let r = g.generate_new_symbol(1, ast::SymbolOther, alloc.slice(b"new\xff"));
    assert_eq!(g.symbols.get(r).original_name, b"new\xff");
    let idx = g.add_part_to_file(1, LinkerPart { stmts: &stmts, ..Default::default() });
    let LinkerRepr::JS(js) = &mut g.files[1].repr else { panic!() };
    js.parts[0].stmts = &stmts;
    assert!(std::ptr::eq(js.parts[idx as usize].stmts, &stmts[..]));
    assert_eq!(js.parts[0].stmts[0].loc.start, 42);
    assert_eq!(js.ast.parts[0].stmts[0].loc.start, 2);
    js.meta.top_level_symbol_to_parts_overlay.insert(sym(1, 2), vec![]);
    assert!(js.top_level_symbol_to_parts(sym(1, 2)).is_empty());
}

#[test]
fn part_metadata_and_empty_slots() {
    let inputs = fixture(&[]);
    let mut g = clone_linker_graph(&inputs, (0..7).collect(), &[], false);
    for (file, input) in g.files.iter_mut().zip(&inputs).take(4) {
        assert!(std::ptr::eq(file.input_file, input));
        assert!(!file.is_live);
        assert_eq!(file.entry_point_chunk_index, 0);
        let ptr = std::ptr::from_mut(file.line_column_tracker());
        assert_eq!(ptr, std::ptr::from_mut(file.line_column_tracker()));
        let LinkerRepr::JS(js) = &file.repr else { panic!() };
        assert_eq!(js.parts.len(), js.ast.parts.len());
        for (part, parsed) in js.parts.iter().zip(&js.ast.parts) {
            assert!(std::ptr::eq(part.stmts, &parsed.stmts[..]));
            assert_eq!(part.scopes, parsed.scopes);
            assert_eq!(part.import_record_indices, parsed.import_record_indices);
            assert_eq!(part.declared_symbols, parsed.declared_symbols);
            assert_eq!(part.symbol_uses, parsed.symbol_uses);
            assert_eq!(part.symbol_call_uses, parsed.symbol_call_uses);
            assert_eq!(part.import_symbol_property_uses, parsed.import_symbol_property_uses);
            assert_eq!(part.dependencies, parsed.dependencies);
            assert_eq!(part.can_be_removed_if_unused, parsed.can_be_removed_if_unused);
            assert_eq!(part.force_tree_shaking, parsed.force_tree_shaking);
            assert_eq!(part.is_live, parsed.is_live);
        }
    }
    for file in &mut g.files[5..] {
        assert!(file.repr.import_records_mut().is_none());
    }
    let g = clone_linker_graph(&[], vec![], &[], true);
    assert!(g.files.is_empty() && g.entry_points().is_empty() && g.symbols.symbols_for_source.is_empty());
    assert!(g.const_values.is_empty() && g.ts_enums.is_empty());
}
