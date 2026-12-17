//! Replay tsconfig_json.go results, including source locations in inherited fields.
mod common;

use std::collections::HashMap;
use std::fmt::Write;

use common::{hex, messages, unhex};
use esbuild_resolver::{parse_ts_config_json, TSConfigExtends, TSConfigJSON};
use logger::{Path, PrettyPaths, Range, Source};

const CASES: &str = include_str!("golden/resolver.tsv");

fn source(path: &[u8], contents: &[u8]) -> Source {
    Source {
        key_path: Path { text: path.to_vec(), namespace: "file".into(), ..Default::default() },
        pretty_paths: PrettyPaths { abs: String::from_utf8_lossy(path).into_owned(), rel: "tsconfig.json".into() },
        contents: contents.to_vec().into(),
        ..Default::default()
    }
}

fn dump(result: Option<&TSConfigJSON>) -> String {
    let Some(result) = result else { return "-".into() };
    let optional = |s: Option<&[u8]>| s.map(hex).unwrap_or_else(|| "-".into());
    let factory = |p: &Option<Vec<String>>| p.as_ref().map(|p| hex(p.join("."))).unwrap_or_else(|| "-".into());
    let strict = |s: Option<&config::TSAlwaysStrict>| match s {
        None => "-".into(),
        Some(s) => {
            format!("{}:{}:{}:{}:{}", s.name, s.value, hex(&s.source.key_path.text), s.range.loc.start, s.range.len)
        }
    };
    let mut out = format!(
        "{},{},{}",
        hex(&result.abs_path),
        optional(result.base_url.as_deref()),
        hex(&result.base_url_for_paths)
    );
    if let Some(paths) = &result.paths {
        write!(out, "@{}", hex(&paths.source.key_path.text)).unwrap();
        let mut entries: Vec<_> = paths.map.iter().collect();
        entries.sort_by_key(|(key, _)| *key);
        for (key, values) in entries {
            write!(out, ";{}", hex(key)).unwrap();
            for path in values {
                write!(out, "={}:{}", hex(&path.text), path.loc.start).unwrap();
            }
        }
    }
    let tk = &result.ts_target_key;
    write!(
        out,
        ",{}:{}:{}:{},{},{},{}",
        tk.lower_value,
        hex(&tk.source.key_path.text),
        tk.range.loc.start,
        tk.range.len,
        strict(result.ts_strict.as_deref()),
        strict(result.ts_always_strict.as_deref()),
        strict(result.ts_always_strict_or_strict().as_deref())
    )
    .unwrap();
    let j = &result.jsx_settings;
    write!(
        out,
        ",{},{},{},{}",
        j.jsx as u8,
        factory(&j.jsx_factory),
        factory(&j.jsx_fragment_factory),
        optional(result.jsx_import_source())
    )
    .unwrap();
    let s = result.settings;
    write!(
        out,
        ",{},{},{},{},{},{}",
        s.experimental_decorators as u8,
        s.imports_not_used_as_values as u8,
        s.preserve_value_imports as u8,
        s.target as u8,
        s.use_define_for_class_fields as u8,
        s.verbatim_module_syntax as u8
    )
    .unwrap();
    out
}

#[test]
fn parse_tsconfig() {
    let mut bases = HashMap::new();
    let mut count = 0;
    for (index, line) in CASES.lines().enumerate().filter(|(_, line)| line.starts_with("ts")) {
        let fields: Vec<_> = line.split('\t').collect();
        match fields[0] {
            "ts-base" => {
                bases.insert(fields[1].as_bytes(), unhex(fields[2]));
                continue;
            }
            "ts" => (),
            _ => continue,
        }
        let kind = match fields[1] {
            "0" => fs::MockUnix,
            "1" => fs::MockWindows,
            _ => panic!("{line}"),
        };
        let file_dir = unhex(fields[3]);
        let config_dir = unhex(fields[4]);
        let mock = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), kind, &file_dir);
        let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        let cache = cache::JSONCache::new();
        let mut calls = String::new();
        let mut extends = |name: &[u8], range: Range| {
            write!(calls, "{}:{}:{};", hex(name), range.loc.start, range.len).unwrap();
            let contents = bases.get(name)?;
            let path = [b"/base/".as_slice(), name, b".json"].concat();
            parse_ts_config_json(&log, &source(&path, contents), &cache, mock.as_ref(), b"/base/dir", &config_dir, None)
        };
        let callback: Option<&mut TSConfigExtends<'_>> = if fields[5] == "true" { Some(&mut extends) } else { None };
        let input = source(&unhex(fields[2]), &unhex(fields[6]));
        let result = parse_ts_config_json(&log, &input, &cache, mock.as_ref(), &file_dir, &config_dir, callback);
        let context = || format!("line {}: {}", index + 1, String::from_utf8_lossy(&input.contents));
        assert_eq!(calls, fields[7], "extends, {}", context());
        assert_eq!(dump(result.as_ref()), fields[8], "configuration, {}", context());
        assert_eq!(messages(&log.done()), fields[9], "messages, {}", context());
        count += 1;
    }
    assert_eq!(count, 337);
}

#[test]
fn apply_extended_config_target_range() {
    use esbuild_resolver::TSTargetKey;

    let mut count = 0;
    for line in CASES.lines().filter(|line| line.starts_with("ts-extend\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        let mut derived = TSConfigJSON {
            ts_target_key: TSTargetKey { lower_value: "before".into(), ..Default::default() },
            ..Default::default()
        };
        let base = TSConfigJSON {
            ts_target_key: TSTargetKey {
                lower_value: "after".into(),
                range: Range { len: fields[1].parse().unwrap(), ..Default::default() },
                ..Default::default()
            },
            ..Default::default()
        };
        derived.apply_extended_config(base);
        assert_eq!(dump(Some(&derived)), fields[2], "{line}");
        count += 1;
    }
    assert_eq!(count, 5);
}

#[test]
fn paths_without_base_url() {
    use esbuild_resolver::is_valid_ts_config_path_no_base_url_pattern;

    let mut count = 0;
    let source = source(b"/tsconfig.json", b"[\n   \"text\"\n]");
    for line in CASES.lines().filter(|line| line.starts_with("ts-path\t")) {
        let fields: Vec<_> = line.split('\t').collect();
        let text = unhex(fields[1]);
        let mut tracker = (fields[2] == "true").then(|| logger::make_line_column_tracker(Some(&source)));
        let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        let valid =
            is_valid_ts_config_path_no_base_url_pattern(&text, &log, &source, &mut tracker, logger::Loc { start: 5 });
        assert_eq!(valid, fields[3] == "true", "{line}");
        assert_eq!(tracker.is_some(), fields[4] == "true", "{line}");
        assert_eq!(messages(&log.done()), fields[5], "{line}");
        count += 1;
    }
    assert_eq!(count, 608);
}
