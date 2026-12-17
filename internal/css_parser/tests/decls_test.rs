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
    let a_ref = ast.local_scope["a"].r#ref;
    let comp = &ast.composes[&a_ref];
    assert_eq!(comp.names.len(), 3);
    assert_eq!(comp.imported_names.len(), 1);
    assert_eq!(comp.imported_names[0].alias, "ext");
    assert_eq!(comp.properties.len(), 1);
    assert!(comp.properties.contains_key("display"));
    assert_eq!(ast.import_records.len(), 1);
    assert_eq!(ast.import_records[0].kind, ast::ImportComposesFrom);
    assert_eq!(ast.import_records[0].path.text, b"other.css");
    // "b" and "c" are local, "g" is global
    assert!(ast.local_scope.contains_key("b"));
    assert!(ast.local_scope.contains_key("c"));
    assert!(ast.global_scope.contains_key("g"));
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
