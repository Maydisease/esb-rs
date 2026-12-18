//! Compare against Go's Print, including the entire source map chunk. To see
//! the original output use tools/oracle/js_printer/transcript.sh <row>.
use std::io::Write;

use arena::Arena;
use ast::Ref;
use esbuild_js_printer::{print, Options, PrintResult, RequireOrImportMeta};
use js_ast::{ConstValue, ConstValueKind::*, TSEnumValue, AST};
use renamer::Renamer;

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch)
        } else {
            out.push(match chars.next().unwrap() {
                '\\' => '\\',
                'n' => '\n',
                other => panic!("bad dump escape {other}"),
            });
        }
    }
    out
}

fn unhex(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0);
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

// Match the length-prefixed Go transcript. This includes distinct lengths for
// every byte string as well as the number of entries in every list.
fn digest(result: &PrintResult) -> u64 {
    fn add(buf: &mut Vec<u8>, value: &[u8]) {
        write!(buf, "{}:", value.len()).unwrap();
        buf.extend_from_slice(value);
    }
    let mut buf = Vec::new();
    add(&mut buf, &result.js);
    write!(buf, "{}:", result.extracted_legal_comments.len()).unwrap();
    for value in &result.extracted_legal_comments {
        add(&mut buf, value)
    }
    write!(buf, "{}:", result.json_metadata_imports.len()).unwrap();
    for value in &result.json_metadata_imports {
        add(&mut buf, value.as_bytes())
    }
    let chunk = &result.source_map_chunk;
    add(&mut buf, &chunk.buffer.data);
    write!(buf, "{}:{}:", chunk.buffer.first_name_offset.get_index(), chunk.quoted_names.len()).unwrap();
    for name in &chunk.quoted_names {
        add(&mut buf, name)
    }
    let s = &chunk.end_state;
    write!(
        buf,
        "{},{},{},{},{},{},{},{},{}",
        s.generated_line,
        s.generated_column,
        s.source_index,
        s.original_line,
        s.original_column,
        s.original_name,
        s.has_original_name,
        chunk.final_generated_column,
        chunk.should_ignore
    )
    .unwrap();
    buf.iter().fold(0xcbf29ce484222325_u64, |h, &byte| (h ^ u64::from(byte)).wrapping_mul(0x100000001b3))
}

fn input_map() -> sourcemap::SourceMap {
    let mut map = sourcemap::SourceMap {
        sources: vec!["source0".into(), "source1".into()],
        names: vec!["π".as_bytes().to_vec(), "from-input💐".as_bytes().to_vec()],
        ..Default::default()
    };
    for i in 0..16 {
        for col in [0, 10, 24] {
            map.mappings.push(sourcemap::Mapping {
                generated_line: i,
                generated_column: col,
                source_index: i % 2,
                original_line: 20 - i,
                original_column: col + 3,
                original_name: ast::make_index32((i % 2) as u32),
            });
        }
    }
    map
}

fn symbol(i: usize) -> Ref {
    Ref { source_index: 0, inner_index: i as u32 }
}

fn inlining(tree: &AST, opts: &mut Options) {
    for (i, s) in tree.symbols.iter().enumerate() {
        let value = match s.original_name {
            b"E" => {
                opts.ts_enums.insert(
                    symbol(i),
                    [
                        (&b"A"[..], TSEnumValue { number: 4., string: None }),
                        (b"B", TSEnumValue { number: 0., string: Some(&[0xe9, 0xd800]) }),
                        (b"*/", TSEnumValue { number: -3., string: None }),
                        // The last two names are lone surrogates the way Go writes them
                        (b"\xed\xa0\x80", TSEnumValue { number: 7., string: None }),
                        (b"\xed\xa0\x80_", TSEnumValue { number: 0., string: Some(&[b'y' as u16]) }),
                    ]
                    .into_iter()
                    .collect(),
                );
                continue;
            }
            b"N" => ConstValue { kind: ConstValueNumber, number: 3., ..Default::default() },
            b"Str" => ConstValue { kind: ConstValueString, string: &[b'x' as u16, 0xdc00], ..Default::default() },
            b"U" => ConstValue { kind: ConstValueUndefined, ..Default::default() },
            b"T" => ConstValue { kind: ConstValueTrue, ..Default::default() },
            b"F" => ConstValue { kind: ConstValueFalse, ..Default::default() },
            b"Null" => ConstValue { kind: ConstValueNull, ..Default::default() },
            _ => continue,
        };
        opts.const_values.insert(symbol(i), value);
    }
}

fn print_tree(tree: &AST, src: &[u8], encoded: &str) -> PrintResult {
    let fields = encoded.split(',').collect::<Vec<_>>();
    let mask = u32::from_str_radix(fields[0], 16).unwrap();
    let enabled = |flag: u32| mask & flag != 0;
    let mut opts = Options {
        minify_whitespace: enabled(1),
        minify_syntax: enabled(2),
        minify_identifiers: enabled(4),
        ascii_only: enabled(8),
        add_source_mappings: enabled(16),
        needs_metafile: enabled(64),
        metafile_format: if enabled(128) { config::MinifiedMetafile } else { config::UnminifiedMetafile },
        unsupported_features: compat::JSFeature(u64::from_str_radix(fields[1], 16).unwrap()),
        indent: fields[2].parse().unwrap(),
        line_limit: fields[3].parse().unwrap(),
        output_format: [config::FormatPreserve, config::FormatIIFE, config::FormatCommonJS, config::FormatESModule]
            [fields[4].parse::<usize>().unwrap()],
        legal_comments: [
            config::LegalCommentsInline,
            config::LegalCommentsNone,
            config::LegalCommentsEndOfFile,
            config::LegalCommentsLinkedWithComment,
            config::LegalCommentsExternalWithoutComment,
        ][fields[5].parse::<usize>().unwrap()],
        source_map: [
            config::SourceMapNone,
            config::SourceMapInline,
            config::SourceMapLinkedWithComment,
            config::SourceMapExternalWithoutComment,
            config::SourceMapInlineAndExternal,
        ][fields[6].parse::<usize>().unwrap()],
        ..Default::default()
    };
    let tables;
    if opts.add_source_mappings {
        tables = sourcemap::generate_line_offset_tables(src, tree.approximate_line_count);
        opts.line_offset_tables = &tables;
    }
    let input = enabled(32).then(input_map);
    opts.input_source_map = input.as_ref();
    if enabled(256) {
        for &r in tree.mangled_props.values() {
            opts.mangled_props.insert(r, format!("m{}", r.inner_index));
        }
    }
    let find = |name: &str| symbol(tree.symbols.iter().position(|s| s.original_name == name.as_bytes()).unwrap());
    let meta = |index| RequireOrImportMeta {
        exports_ref: if index == 0 { ast::INVALID_REF } else { find("exportsMod") },
        wrapper_ref: find("initMod"),
        is_wrapper_async: index == 2,
    };
    if enabled(512) {
        opts.require_or_import_meta_for_source = Some(&meta);
        opts.to_common_js_ref = find("__toCommonJS");
        opts.to_esm_ref = find("__toESM");
        opts.runtime_require_ref = find("__require");
    }
    if enabled(1024) {
        inlining(tree, &mut opts);
    }
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = tree.symbols.clone();
    let r: Box<dyn Renamer + '_> = match fields[7] {
        "" => Box::new(renamer::new_no_op_renamer(&symbols)),
        "min" => {
            let reserved = renamer::compute_reserved_names(&[(&tree.scopes, tree.module_scope)], &symbols);
            let first =
                renamer::assign_nested_scope_slots(&tree.scopes, tree.module_scope, &mut symbols.symbols_for_source[0]);
            let mut min = renamer::new_minify_renamer(&symbols, first, reserved);
            let mut top = Vec::new();
            for (i, s) in tree.symbols.iter().enumerate() {
                min.accumulate_symbol_count(&mut top, symbol(i), s.use_count_estimate + 1, &[0]);
            }
            top.sort_by_key(renamer::StableSymbolCount::sort_key);
            min.allocate_top_level_symbol_slots(&top);
            min.assign_names_by_frequency(&ast::default_name_minifier_js());
            Box::new(min)
        }
        "number" => {
            let mut num = renamer::new_number_renamer(
                &symbols,
                [("longName".into(), 1), ("value".into(), 1), ("first".into(), 1)].into_iter().collect(),
            );
            for i in 0..tree.symbols.len() {
                num.add_top_level_symbol(symbol(i));
            }
            Box::new(num)
        }
        other => panic!("unknown renamer {other}"),
    };
    print(tree, &symbols, r.as_ref(), opts)
}

#[test]
fn golden() {
    let data = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/js_printer.tsv")).unwrap();
    let corpus =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../js_ast_text/tests/golden/js_ast_text.tsv"))
            .unwrap();
    let parser = corpus.lines().collect::<Vec<_>>();
    let mut previous = None;
    let (mut upstream, mut parsed, mut generated) = (0, 0, 0);
    for (index, line) in data.lines().enumerate() {
        let row = index + 1;
        let fields = line.split('\t').collect::<Vec<_>>();
        let (source, dump) = match fields[0] {
            "T" => {
                upstream += 1;
                (fields[4], fields[5])
            }
            "P" => {
                parsed += 1;
                let index = fields[1].parse::<usize>().unwrap();
                let parts = parser[index - 1].splitn(3, '\t').collect::<Vec<_>>();
                (parts[1], parts[2])
            }
            "G" => {
                generated += 1;
                if fields.len() == 6 {
                    previous = Some((fields[4], fields[5]));
                }
                previous.expect("missing generated tree")
            }
            "D" => {
                // js_printer_test.rs checks the actual bytes against this same
                // expression without storing the quadratic-size indented dump.
                let count = fields[1].parse::<usize>().unwrap();
                let js = format!("x = f(){};\n", " || f()".repeat(count)).into_bytes();
                let expected = u64::from_str_radix(fields[2], 16).unwrap();
                assert_eq!(digest(&PrintResult { js, ..Default::default() }), expected);
                continue;
            }
            "H" => continue, // Helper tests have their own driver.
            other => panic!("unexpected case {other:?} on row {row}"),
        };
        let arena = Arena::new();
        let src = unhex(source);
        let tree =
            js_ast_text::try_load(&unescape(dump), arena.alloc()).unwrap_or_else(|err| panic!("row {row}: {err}"));
        let result = print_tree(&tree, &src, fields[2]);
        let expected = u64::from_str_radix(fields[3], 16).unwrap();
        assert_eq!(
            digest(&result),
            expected,
            "tools/oracle/js_printer/transcript.sh {row}\n\
             {} {} options={} source={:?}\nJS={:?}\ncomments={:?}\nimports={:?}\nchunk={:?}",
            fields[0],
            fields[1],
            fields[2],
            String::from_utf8_lossy(&src),
            String::from_utf8_lossy(&result.js),
            result.extracted_legal_comments,
            result.json_metadata_imports,
            result.source_map_chunk
        );
    }
    assert_eq!(upstream, 694);
    assert_eq!(parsed, 2 * parser.iter().filter(|line| !line.starts_with("synthetic\t")).count());
    assert!(generated >= 839);
}
