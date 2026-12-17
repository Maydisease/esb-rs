//! Port of internal/runtime/runtime_test.go. See test_unsupported_features
//! in js_parser_test.rs for the full set of keys from compat.StringToJSFeature.

use esbuild_js_parser::{options_from_config, parse};

pub fn check(key: &str, expected: u64) {
    let feature = if key == "default" { Default::default() } else { compat::string_to_js_feature(key).unwrap() };
    let source = runtime::source(feature);
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let arena = arena::Arena::new();
    let config = config::Options { unsupported_js_features: feature, tree_shaking: true, ..Default::default() };
    let (mut tree, ok) = parse(arena.alloc(), log.clone(), &source, options_from_config(&config));
    if !ok || log.has_errors() {
        let options = logger::OutputOptions { include_source: true, ..Default::default() };
        let msgs: String = log.done().iter().map(|msg| msg.string(&options, logger::TerminalInfo::default())).collect();
        panic!("{key}: Internal error: failed to parse runtime:\n{msgs}");
    }

    // Note: Also print the result and compare it to Go. To see the full output:
    // ORACLE_TRANSCRIPT=arrow python3 tools/port_js_parser_tests.py
    let js =
        crate::upstream::print(&mut tree, js_printer::Options { unsupported_features: feature, ..Default::default() });
    let hash = js.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
    assert_eq!(hash, expected, "runtime for {key}:\n{}", String::from_utf8_lossy(&js));
}
