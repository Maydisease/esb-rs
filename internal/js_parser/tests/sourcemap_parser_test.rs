use esbuild_js_parser::parse_source_map;

#[test]
fn out_of_range_offsets() {
    // Note: Go's out-of-range floating-point casts depend on the CPU. Match
    // arm64 here and keep this case separate from the portable golden data.
    let source = test_util::source_for_test(
        r#"{
        "sections": [
            {"offset": {"line": 1e100}, "map": {"version":3, "sources":["a"], "mappings":"AAAA;AAAA"}},
            {"offset": {"line": -1e100, "column": 1e100}, "map": {"version":3, "sources":["b"], "mappings":"AAAA"}}
        ]
    }"#,
    );
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let sm = parse_source_map(log.clone(), &source).unwrap();
    assert!(log.done().is_empty());
    let positions: Vec<_> = sm.mappings.iter().map(|m| (m.generated_line, m.generated_column)).collect();
    // The line break wraps from MaxInt32 to MinInt32. Go only requests a
    // sort for a negative column delta or an out-of-order section.
    assert_eq!(positions, [(i32::MAX, 0), (i32::MIN, 0), (i32::MIN, i32::MAX)]);
}
