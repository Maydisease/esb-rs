//! Replay the option defaults and feature implications in options_test.go.

use esbuild_bundler::{
    apply_option_defaults, default_extension_to_loader_map, fix_invalid_unsupported_js_feature_overrides,
};
use std::collections::HashMap;

fn loaders(map: &HashMap<String, config::Loader>) -> String {
    let mut entries: Vec<_> = map.iter().map(|(ext, loader)| format!("{ext}={}", *loader as u8)).collect();
    entries.sort();
    entries.join(",")
}

fn template(parts: &[config::PathTemplate]) -> String {
    parts.iter().map(|p| format!("{}={}", p.data, p.placeholder as u8)).collect::<Vec<_>>().join(",")
}

#[test]
fn options_against_go() {
    let mut count = 0;
    for line in include_str!("golden/bundler.tsv").lines().filter(|s| s.starts_with("options-")) {
        let p: Vec<_> = line.split('\t').collect();
        let bits = |i: usize| compat::JSFeature(p[i].parse().unwrap());
        match p[0] {
            // The runtime cache is private and tested inside compile.rs.
            "options-runtime" => continue,
            "options-loaders" => assert_eq!(loaders(&default_extension_to_loader_map()), p[1]),
            "options-defaults" => {
                let flags: u8 = p[1].parse().unwrap();
                let mut o = config::Options {
                    minify_identifiers: flags & 1 != 0,
                    profiler_names: flags & 1 != 0,
                    ..Default::default()
                };
                if flags & 2 != 0 {
                    o.extension_to_loader.insert(".x".into(), config::LoaderEmpty);
                }
                if flags & 4 != 0 {
                    o.output_extension_js = ".custom-js".into();
                }
                if flags & 8 != 0 {
                    o.output_extension_css = ".custom-css".into();
                }
                if flags & 16 != 0 {
                    o.entry_path_template
                        .push(config::PathTemplate { data: "entry".into(), placeholder: config::ExtPlaceholder });
                }
                if flags & 32 != 0 {
                    o.chunk_path_template
                        .push(config::PathTemplate { data: "chunk".into(), placeholder: config::DirPlaceholder });
                }
                if flags & 64 != 0 {
                    o.asset_path_template
                        .push(config::PathTemplate { data: "asset".into(), placeholder: config::NoPlaceholder });
                }
                apply_option_defaults(&mut o);
                assert_eq!(o.profiler_names.to_string(), p[2], "{line}");
                assert_eq!(loaders(&o.extension_to_loader), p[3], "{line}");
                assert_eq!(o.output_extension_js, p[4], "{line}");
                assert_eq!(o.output_extension_css, p[5], "{line}");
                assert_eq!(template(&o.entry_path_template), p[6], "{line}");
                assert_eq!(template(&o.chunk_path_template), p[7], "{line}");
                assert_eq!(template(&o.asset_path_template), p[8], "{line}");
            }
            "options-features" => {
                let flags: u8 = p[3].parse().unwrap();
                let mut o = config::Options {
                    platform: match p[2] {
                        "0" => config::PlatformBrowser,
                        "1" => config::PlatformNode,
                        "2" => config::PlatformNeutral,
                        _ => panic!("{line}"),
                    },
                    unsupported_js_features: compat::ARRAY_SPREAD,
                    unsupported_css_features: compat::HWB,
                    unsupported_js_feature_overrides: bits(1),
                    unsupported_js_feature_overrides_mask: compat::BIGINT,
                    ..Default::default()
                };
                if flags & 1 != 0 {
                    o.unsupported_js_feature_overrides_mask |= compat::INLINE_SCRIPT;
                }
                if flags & 2 != 0 {
                    o.unsupported_css_feature_overrides_mask |= compat::INLINE_STYLE;
                }
                apply_option_defaults(&mut o);
                assert_eq!(o.unsupported_js_features, bits(4), "{line}");
                assert_eq!(o.unsupported_css_features.0.to_string(), p[5], "{line}");
                assert_eq!(o.unsupported_js_feature_overrides, bits(6), "{line}");
                assert_eq!(o.unsupported_js_feature_overrides_mask, bits(7), "{line}");
                assert_eq!(o.unsupported_css_feature_overrides_mask.0.to_string(), p[8], "{line}");
            }
            "options-fix" => {
                let mut o = config::Options {
                    unsupported_js_features: compat::CONST_AND_LET,
                    unsupported_js_feature_overrides: bits(1),
                    unsupported_js_feature_overrides_mask: compat::DYNAMIC_IMPORT,
                    ..Default::default()
                };
                fix_invalid_unsupported_js_feature_overrides(&mut o, bits(2), bits(3));
                assert_eq!(o.unsupported_js_features, bits(4), "{line}");
                assert_eq!(o.unsupported_js_feature_overrides, bits(5), "{line}");
                assert_eq!(o.unsupported_js_feature_overrides_mask, bits(6), "{line}");
            }
            _ => panic!("unknown row {line}"),
        }
        count += 1;
    }
    assert_eq!(count, 1 + 128 + 67 * 3 * 4 + 4 * 3 * 3);
}
