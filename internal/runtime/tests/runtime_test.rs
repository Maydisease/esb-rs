//! Port of runtime_test.go's TestUnsupportedFeatures.
mod common;

use std::collections::HashSet;

#[test]
fn unsupported_features() {
    // Note: Until js_parser is ported, the oracle runs Parse with tree shaking
    // enabled for every entry in StringToJSFeature. Match the exact source and
    // feature passed to each successful parse, including the source metadata.
    let sources = common::sources();
    let mut keys = HashSet::new();
    for line in common::GOLDEN.lines().filter(|s| s.starts_with("parsed\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let key = f[3];
        assert!(keys.insert(key), "duplicate feature {key}");
        let feature = compat::string_to_js_feature(key).unwrap();
        assert_eq!(feature.0, u64::from_str_radix(f[1], 16).unwrap(), "{key}");
        common::check_source(feature, &sources[f[2].parse::<usize>().unwrap()], key);
    }
    assert_eq!(keys.len(), 61);
}
