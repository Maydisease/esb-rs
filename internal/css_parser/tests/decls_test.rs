//! Direct unit and edge-case tests for declaration processing and calc() reduction,
//! including invalid UTF-8 handling and boundary values.

use arena::Arena;
use compat::{INSET_PROPERTY, MOZ_PREFIX, WEBKIT_PREFIX};
use config::{LoaderCSS, LoaderLocalCSS};
use css_ast::{DWidth, R};
use css_lexer::{TDimension, TIdent, TNumber, TSymbol};
use esbuild_css_parser::{options_from_config, parse};
use logger::{new_defer_log, DeferLogNoVerboseOrDebug};

#[test]
fn invalid_utf8_in_declarations() {
    // 1. font-family with invalid UTF-8 inside a string: Go's for-range sees U+FFFD
    //    (>= 0x80, so isNameContinue is true and wouldStartIdentifierWithoutEscapes is true),
    //    so it unquotes to a TIdent preserving the raw bytes!
    let arena = Arena::new();
    let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let input = b"a { font-family: \"a\xff b\"; }";
    let ast = parse(
        arena.alloc(),
        &log,
        &test_util::source_for_test_bytes(input),
        options_from_config(LoaderCSS, &config::Options { minify_syntax: true, ..Default::default() }),
    );
    let R::RSelector(sel) = &ast.rules[0].data else { panic!("expected selector") };
    let R::RDeclaration(decl) = &sel.rules[0].data else { panic!("expected declaration") };
    assert_eq!(decl.value.len(), 2);
    assert_eq!(decl.value[0].kind, TIdent);
    assert_eq!(decl.value[0].text, b"a\xff");
    assert_eq!(decl.value[1].kind, TIdent);
    assert_eq!(decl.value[1].text, b"b");

    // 2. calc() with invalid UTF-8 dimension units: Go's strings.EqualFold decodes each
    //    invalid byte to U+FFFD, so "\xff" and "\xfe" fold equal and combine keeping the first unit.
    let arena2 = Arena::new();
    let log2 = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let input2 = b"a { width: calc(1\xff + 2\xfe); }";
    let ast2 = parse(
        arena2.alloc(),
        &log2,
        &test_util::source_for_test_bytes(input2),
        options_from_config(LoaderCSS, &config::Options { minify_syntax: true, ..Default::default() }),
    );
    let R::RSelector(sel2) = &ast2.rules[0].data else { panic!("expected selector") };
    let R::RDeclaration(decl2) = &sel2.rules[0].data else { panic!("expected declaration") };
    assert_eq!(decl2.value.len(), 1);
    assert_eq!(decl2.value[0].kind, TDimension);
    assert_eq!(decl2.value[0].text, b"3\xff");
    assert_eq!(decl2.value[0].unit_offset, 1);

    // 3. composes with invalid UTF-8 in invalid location error message quotes raw bytes
    let arena3 = Arena::new();
    let log3 = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let input3 = b".a { composes: b from x\xff; }";
    let _ast3 = parse(
        arena3.alloc(),
        &log3,
        &test_util::source_for_test_bytes(input3),
        options_from_config(LoaderLocalCSS, &config::Options::default()),
    );
    let msgs3 = log3.done();
    assert_eq!(msgs3.len(), 1);
    assert_eq!(msgs3[0].data.text, "\"composes\" declaration uses invalid location \"x\\xff\"");
}

#[test]
fn composes_ast_fields_and_symbol_modes() {
    let arena = Arena::new();
    let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let css = ".a { composes: b c; composes: g from global; composes: ext from \"other.css\"; display: block; }";
    let ast = parse(
        arena.alloc(),
        &log,
        &test_util::source_for_test(css),
        options_from_config(LoaderLocalCSS, &config::Options::default()),
    );
    assert!(log.done().is_empty());
    let a_ref = ast.local_scope[b"a".as_slice()].r#ref;
    let comp = &ast.composes[&a_ref];
    assert_eq!(comp.names.len(), 3);
    assert_eq!(comp.imported_names.len(), 1);
    assert_eq!(comp.imported_names[0].alias, b"ext");
    assert_eq!(comp.properties.len(), 1);
    assert!(comp.properties.contains_key(b"display".as_slice()));
    assert_eq!(ast.import_records.len(), 1);
    assert_eq!(ast.import_records[0].kind, ast::ImportComposesFrom);
    assert_eq!(ast.import_records[0].path.text, b"other.css");
    // "b" and "c" are local, "g" is global
    assert!(ast.local_scope.contains_key(b"b".as_slice()));
    assert!(ast.local_scope.contains_key(b"c".as_slice()));
    assert!(ast.global_scope.contains_key(b"g".as_slice()));
}

#[test]
fn decl_boundaries_direct() {
    // Font weight boundaries: 0.999 (bail), 1 (mangle), 1000 (mangle), 1000.001 (bail)
    let run_mangle = |css: &str| {
        let arena = Arena::new();
        let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
        let ast = parse(
            arena.alloc(),
            &log,
            &test_util::source_for_test(css),
            options_from_config(LoaderCSS, &config::Options { minify_syntax: true, ..Default::default() }),
        );
        let R::RSelector(sel) = &ast.rules[0].data else { panic!("expected selector") };
        let R::RDeclaration(decl) = &sel.rules[0].data else { panic!("expected decl") };
        decl.value.iter().map(|t| (t.kind, t.text.to_vec())).collect::<Vec<_>>()
    };

    assert_eq!(run_mangle("a { font: 1 12px 'Arial' }").last().unwrap().0, TIdent);
    assert_eq!(run_mangle("a { font: 1000 12px 'Arial' }").last().unwrap().0, TIdent);
    assert_eq!(run_mangle("a { font: 0.999 12px 'Arial' }").last().unwrap().0, css_lexer::TString);
    assert_eq!(run_mangle("a { font: 1000.001 12px 'Arial' }").last().unwrap().0, css_lexer::TString);

    // Calc round-half-to-even at 5 decimal places
    assert_eq!(
        run_mangle("a { b: calc(70368744177664.015625 + 0) }"),
        vec![(TNumber, b"70368744177664.01562".to_vec())]
    );
    assert_eq!(
        run_mangle("a { b: calc(70368744177664.046875 + 0) }"),
        vec![(TNumber, b"70368744177664.04688".to_vec())]
    );

    // Inset lowering with custom moz width prefix
    let arena = Arena::new();
    let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let ast = parse(
        arena.alloc(),
        &log,
        &test_util::source_for_test("a { inset: 1px 2px; width: stretch; animation-name: fade; }"),
        options_from_config(
            LoaderLocalCSS,
            &config::Options {
                unsupported_css_features: INSET_PROPERTY,
                css_prefix_data: [(DWidth, WEBKIT_PREFIX | MOZ_PREFIX)].into_iter().collect(),
                ..Default::default()
            },
        ),
    );
    let R::RSelector(sel) = &ast.rules[0].data else { panic!("expected selector") };
    // 4 lowered inset decls + 3 width decls (-webkit-fill-available, -moz-available, stretch) + 1 animation-name
    assert_eq!(sel.rules.len(), 8);
    let R::RDeclaration(anim) = &sel.rules[7].data else { panic!("expected anim decl") };
    assert_eq!(anim.value[0].kind, TSymbol);
}

#[test]
fn distinct_byte_names_survive_local_renaming() {
    let arena = Arena::new();
    let log = new_defer_log(DeferLogNoVerboseOrDebug, Default::default());
    let source = test_util::source_for_test_bytes(
        b"@layer pre\xff.inner\xfe; @import 'file\xff.css'; @layer post\x80;\
          @keyframes f\xff { from { opacity: 0 } }\
          .x\xff { composes: x\xfe; composes: x\xff from global; composes: e\x80 from 'other\xfe.css';\
            --p\xff: 1; --p\xfe: 2; animation: 1s f\xff; container-name: c\xfe; background: url(img\x80) }\
          .x\xfe, .x\xef\xbf\xbd, #x\xff, #\\78 \xff { container: c\xfe }",
    );
    let options = config::Options { minify_whitespace: true, ..Default::default() };
    let mut tree = parse(arena.alloc(), &log, &source, options_from_config(LoaderLocalCSS, &options));
    assert!(log.done().is_empty());

    assert_eq!(tree.layers_pre_import, [vec![b"pre\xff".as_slice(), b"inner\xfe"]]);
    assert_eq!(tree.layers_post_import, [vec![b"post\x80".as_slice()]]);
    let x = tree.local_scope[b"x\xff".as_slice()].r#ref;
    let y = tree.local_scope[b"x\xfe".as_slice()].r#ref;
    let replacement = tree.local_scope["x\u{fffd}".as_bytes()].r#ref;
    let global = tree.global_scope[b"x\xff".as_slice()].r#ref;
    assert_ne!(x, global);
    let composes = &tree.composes[&x];
    assert_eq!(composes.names.iter().map(|n| n.r#ref).collect::<Vec<_>>(), [y, global]);
    assert_eq!(composes.imported_names[0].alias, b"e\x80");
    assert!(composes.properties.contains_key(b"--p\xff".as_slice()));
    assert!(composes.properties.contains_key(b"--p\xfe".as_slice()));
    let paths: Vec<_> = tree.import_records.iter().map(|r| r.path.text.as_slice()).collect();
    assert_eq!(paths[composes.imported_names[0].import_record_index as usize], b"other\xfe.css");
    assert!(paths.contains(&b"file\xff.css".as_slice()));
    assert!(paths.contains(&b"img\x80".as_slice()));

    let names = [
        (x, b"x".to_vec()),
        (y, b"y".to_vec()),
        (replacement, b"z".to_vec()),
        (tree.local_scope[b"f\xff".as_slice()].r#ref, b"f".to_vec()),
        (tree.local_scope[b"c\xfe".as_slice()].r#ref, b"c".to_vec()),
    ]
    .into_iter()
    .collect();
    let mut symbols = ast::new_symbol_map(1);
    symbols.symbols_for_source[0] = std::mem::take(&mut tree.symbols);
    let result = css_printer::print(
        &tree,
        &symbols,
        css_printer::Options { local_names: Some(&names), minify_whitespace: true, ..Default::default() },
    );
    // After the first escape, decodeEscapesInToken decodes the suffix as runes,
    // so "#\\78 \xff" refers to "x\u{fffd}" while "#x\xff" keeps the raw byte.
    // Go copies layer names and paths directly, but ranges over runes in printIdent.
    assert_eq!(
        result.css,
        b"@layer pre\xff.inner\xfe;@import\"file\xff.css\";@layer post\x80;\
          @keyframes f{from{opacity:0}}\
          .x{--p\xef\xbf\xbd: 1;--p\xef\xbf\xbd: 2;animation:1s f;container-name:c;background:url(img\x80)}\
          .y,.z,#x,#z{container:c}"
    );
}
