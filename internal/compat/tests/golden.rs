//! Compares this crate (and the part of "css_ast" that it depends on) against
//! output captured from the real Go implementation. Regenerate the data with
//! "tools/run_oracle.sh compat".

use std::collections::HashMap;

use esbuild_compat as compat;

const ENGINES: [compat::Engine; 12] = [
    compat::Chrome,
    compat::Deno,
    compat::Edge,
    compat::ES,
    compat::Firefox,
    compat::Hermes,
    compat::IE,
    compat::IOS,
    compat::Node,
    compat::Opera,
    compat::Rhino,
    compat::Safari,
];

const SYMBOL_KINDS: [ast::SymbolKind; 28] = [
    ast::SymbolUnbound,
    ast::SymbolHoisted,
    ast::SymbolHoistedFunction,
    ast::SymbolCatchIdentifier,
    ast::SymbolGeneratorOrAsyncFunction,
    ast::SymbolArguments,
    ast::SymbolClass,
    ast::SymbolClassInComputedPropertyKey,
    ast::SymbolPrivateField,
    ast::SymbolPrivateMethod,
    ast::SymbolPrivateGet,
    ast::SymbolPrivateSet,
    ast::SymbolPrivateGetSetPair,
    ast::SymbolPrivateStaticField,
    ast::SymbolPrivateStaticMethod,
    ast::SymbolPrivateStaticGet,
    ast::SymbolPrivateStaticSet,
    ast::SymbolPrivateStaticGetSetPair,
    ast::SymbolLabel,
    ast::SymbolTSEnum,
    ast::SymbolTSNamespace,
    ast::SymbolImport,
    ast::SymbolConst,
    ast::SymbolInjected,
    ast::SymbolMangledProp,
    ast::SymbolGlobalCSS,
    ast::SymbolLocalCSS,
    ast::SymbolOther,
];

fn semver(text: &str) -> compat::Semver {
    let (parts, pre_release) = text.split_once('|').unwrap();
    compat::Semver {
        parts: parts.split('.').filter(|part| !part.is_empty()).map(|part| part.parse().unwrap()).collect(),
        pre_release: pre_release.to_string(),
    }
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/compat.tsv");
    let mut counts: HashMap<&str, usize> = HashMap::new();

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        *counts.entry(f[0]).or_default() += 1;

        match f[0] {
            "engine" => {
                let index: usize = f[1].parse().unwrap();
                let engine = ENGINES[index];
                assert_eq!(engine as usize, index, "{context}");
                assert_eq!(engine.string(), f[2], "{context}");
                assert_eq!(engine.is_browser().to_string(), f[3], "{context}");
            }

            "unsupported" => {
                let mut constraints = HashMap::new();
                for item in f[1].split(',').filter(|item| !item.is_empty()) {
                    let (engine, version) = item.split_once('=').unwrap();
                    constraints.insert(ENGINES[engine.parse::<usize>().unwrap()], semver(version));
                }
                assert_eq!(
                    compat::unsupported_js_features(&constraints).0.to_string(),
                    f[2],
                    "{context}: {constraints:?}"
                );
                assert_eq!(
                    compat::unsupported_css_features(&constraints).0.to_string(),
                    f[3],
                    "{context}: {constraints:?}"
                );

                let mut prefixes: Vec<String> = compat::css_prefix_data(&constraints)
                    .iter()
                    .map(|(&property, prefix)| format!("{:05}={}", property as u16, prefix.0))
                    .collect();
                prefixes.sort();
                assert_eq!(prefixes.join(","), f[4], "{context}: {constraints:?}");
            }

            "jsfeature" => {
                assert_eq!(
                    compat::string_to_js_feature(f[1]).map(|feature| feature.0.to_string()).as_deref(),
                    Some(f[2])
                );
            }

            "cssfeature" => {
                assert_eq!(
                    compat::string_to_css_feature(f[1]).map(|feature| feature.0.to_string()).as_deref(),
                    Some(f[2])
                );
            }

            "prefixes" => {
                let actual = [
                    compat::NO_PREFIX,
                    compat::KHTML_PREFIX,
                    compat::MOZ_PREFIX,
                    compat::MS_PREFIX,
                    compat::O_PREFIX,
                    compat::WEBKIT_PREFIX,
                ]
                .map(|prefix| prefix.0.to_string());
                assert_eq!(actual.to_vec(), f[1..7].to_vec(), "{context}");
            }

            "symbolfeature" => {
                let kind = SYMBOL_KINDS[f[1].parse::<usize>().unwrap()];
                assert_eq!(compat::symbol_feature(kind).0.to_string(), f[2], "{context}: {kind:?}");
            }

            "semver" => {
                let (a, b) = (semver(f[1]), semver(f[2]));
                assert_eq!(a.string(), f[3], "{context}");
                assert_eq!(compat::compare_semver(&a, &b).to_string(), f[4], "{context}: {a:?} ? {b:?}");

                let [features, overrides, mask] = [f[5], f[6], f[7]].map(|text| text.parse::<u64>().unwrap());
                assert_eq!(
                    compat::JSFeature(features)
                        .apply_overrides(compat::JSFeature(overrides), compat::JSFeature(mask))
                        .0
                        .to_string(),
                    f[8],
                    "{context}"
                );
                assert_eq!(
                    compat::CSSFeature(features as u16)
                        .apply_overrides(compat::CSSFeature(overrides as u16), compat::CSSFeature(mask as u16))
                        .0
                        .to_string(),
                    f[9],
                    "{context}"
                );
            }

            "declaration" => {
                assert_eq!(
                    css_ast::known_declaration(f[1]).map(|d| (d as u16).to_string()).as_deref(),
                    Some(f[2]),
                    "{context}"
                );
            }

            "typo" => {
                let corrected = css_ast::maybe_correct_declaration_typo(f[1]);
                assert_eq!(corrected.is_some().to_string(), f[2], "{context}: {:?}", f[1]);
                assert_eq!(corrected.unwrap_or(""), f[3], "{context}: {:?}", f[1]);
            }

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    for (kind, minimum) in [
        ("engine", 12),
        ("unsupported", 4000),
        ("jsfeature", 61),
        ("cssfeature", 13),
        ("symbolfeature", 28),
        ("semver", 3000),
        ("declaration", 328),
        ("typo", 16),
    ] {
        assert!(counts.get(kind).copied().unwrap_or(0) >= minimum, "not enough {kind:?} cases");
    }

    // Names that aren't in the tables
    assert_eq!(compat::string_to_js_feature("nesting"), None);
    assert_eq!(compat::string_to_css_feature("arrow"), None);
    assert_eq!(css_ast::KNOWN_DECLARATIONS.len(), counts["declaration"]);
}
