//! Exercise directory caching, extends chains and TS override side effects through the public resolver.
mod common;

use common::{hex, messages, unhex};
use esbuild_resolver::new_resolver;
use std::fmt::Write;
use std::sync::Arc;

const DATA: &str = include_str!("golden/resolver.tsv");

fn directory_config(config: Option<&config::TSConfig>, strict: Option<&config::TSAlwaysStrict>) -> String {
    let Some(c) = config else { return "-".to_owned() };
    let mut text = format!(
        "{},{},{},{},{},{}",
        c.experimental_decorators as u8,
        c.imports_not_used_as_values as u8,
        c.preserve_value_imports as u8,
        c.target as u8,
        c.use_define_for_class_fields as u8,
        c.verbatim_module_syntax as u8,
    );
    if let Some(strict) = strict {
        write!(
            text,
            ":{}:{}:{}:{}:{}",
            strict.name,
            strict.value,
            hex(&strict.source.key_path.text),
            strict.range.loc.start,
            strict.range.len,
        )
        .unwrap();
    }
    text
}

#[test]
fn directories_and_tsconfig() {
    let mut count = 0;
    for line in DATA.lines().filter(|line| line.starts_with("directories\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let name = f[1];
        let cwd = unhex(f[2]);
        let kind = if cwd.starts_with(b"C:") { fs::MockWindows } else { fs::MockUnix };
        let files = f[6].split(',').map(|item| {
            let (path, contents) = item.split_once(':').unwrap();
            (unhex(path), unhex(contents))
        });
        let fs = fs::mock_fs(files, kind, &cwd);
        let mut log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        log.level = logger::LevelVerbose;
        let call = if f[3] == "transform" { config::TransformCall } else { config::BuildCall };
        let mut options = config::Options {
            extension_order: vec![".ts".into(), ".js".into()],
            ts_config_raw: unhex(f[4]).into(),
            ts_config_path: String::from_utf8(unhex(f[5])).unwrap(),
            ..Default::default()
        };
        let resolver = new_resolver(call, fs, log.clone(), Arc::new(cache::make_cache_set()), &mut options);

        let j = &options.jsx;
        let mut status = format!(
            "{},{},{},{},{},{}",
            directory_config(Some(&options.ts.config), options.ts_always_strict.as_deref()),
            j.automatic_runtime,
            j.development,
            hex(&j.import_source),
            hex(j.factory.parts.join(".")),
            hex(j.fragment.parts.join(".")),
        );

        for path in f[7].split(',') {
            let (result, _) = resolver.resolve(&cwd, &unhex(path), ast::ImportStmt);
            let Some(result) = result else {
                status.push_str("|-");
                continue;
            };
            let jsx = result.ts_config_jsx;
            let factory = |parts: Option<Vec<String>>| hex(parts.unwrap_or_default().join("."));
            write!(
                status,
                "|{},{},{},{},{},{}",
                hex(&result.path_pair.primary.text),
                directory_config(result.ts_config.as_ref(), result.ts_always_strict.as_deref()),
                jsx.jsx as u8,
                jsx.jsx_import_source.as_deref().map(hex).unwrap_or_else(|| "-".to_owned()),
                factory(jsx.jsx_factory),
                factory(jsx.jsx_fragment_factory),
            )
            .unwrap();
        }
        assert_eq!(status, f[8], "configuration in {name}");
        let transcript = messages(&log.done());
        if f[9].starts_with('#') {
            let hash =
                transcript.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
            assert_eq!(format!("#{hash:016x}"), f[9], "ORACLE_TRANSCRIPT=dirs:{name}\n{transcript}");
        } else {
            assert_eq!(transcript, f[9], "messages in {name}");
        }
        count += 1;
    }
    assert_eq!(count, 102);
}
