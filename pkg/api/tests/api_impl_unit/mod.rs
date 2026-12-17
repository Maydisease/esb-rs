use std::collections::HashMap;
use std::sync::Arc;

use super::*;

const GOLDEN: &str = include_str!("../golden/api.tsv");

fn unhex(text: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "odd hex length: {text:?}");
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

fn hex_bytes(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

fn hex_str(s: &str) -> String {
    hex_bytes(s.as_bytes())
}

fn encode_msg_location(loc: Option<&logger::MsgLocation>) -> String {
    let Some(loc) = loc else {
        return String::new();
    };
    [
        hex_str(&loc.file.abs),
        hex_str(&loc.file.rel),
        hex_str(&loc.namespace),
        loc.line.to_string(),
        loc.column.to_string(),
        loc.length.to_string(),
        hex_bytes(loc.line_text.as_bytes()),
        hex_str(&loc.suggestion),
    ]
    .join("/")
}

fn encode_msg_data(d: &logger::MsgData) -> String {
    format!("{}:{}", hex_str(&d.text), encode_msg_location(d.location.as_deref()))
}

fn encode_log_msgs(msgs: &[logger::Msg]) -> String {
    msgs.iter()
        .map(|m| {
            let notes: Vec<String> = m.notes.iter().map(encode_msg_data).collect();
            format!(
                "{},{},{},{},{}",
                m.kind as u8,
                m.id.0,
                hex_str(&m.plugin_name),
                encode_msg_data(&m.data),
                notes.join("|")
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn encode_log_msgs_sorted(msgs: &[logger::Msg]) -> String {
    let mut parts: Vec<String> = msgs
        .iter()
        .map(|m| {
            let notes: Vec<String> = m.notes.iter().map(encode_msg_data).collect();
            format!(
                "{},{},{},{},{}",
                m.kind as u8,
                m.id.0,
                hex_str(&m.plugin_name),
                encode_msg_data(&m.data),
                notes.join("|")
            )
        })
        .collect();
    parts.sort();
    parts.join(";")
}

fn platform_from_u8(v: u8) -> Platform {
    match v {
        0 => PlatformDefault,
        1 => PlatformBrowser,
        2 => PlatformNode,
        3 => PlatformNeutral,
        _ => panic!("unknown platform {v}"),
    }
}

fn format_from_u8(v: u8) -> Format {
    match v {
        0 => FormatDefault,
        1 => FormatIIFE,
        2 => FormatCommonJS,
        3 => FormatESModule,
        _ => panic!("unknown format {v}"),
    }
}

fn sourcemap_from_u8(v: u8) -> SourceMap {
    match v {
        0 => SourceMapNone,
        1 => SourceMapInline,
        2 => SourceMapLinked,
        3 => SourceMapExternal,
        4 => SourceMapInlineAndExternal,
        _ => panic!("unknown sourcemap {v}"),
    }
}

fn legal_from_u8(v: u8) -> LegalComments {
    match v {
        0 => LegalCommentsDefault,
        1 => LegalCommentsNone,
        2 => LegalCommentsInline,
        3 => LegalCommentsEndOfFile,
        4 => LegalCommentsLinked,
        5 => LegalCommentsExternal,
        _ => panic!("unknown legal comments {v}"),
    }
}

fn color_from_u8(v: u8) -> StderrColor {
    match v {
        0 => ColorIfTerminal,
        1 => ColorNever,
        2 => ColorAlways,
        _ => panic!("unknown color {v}"),
    }
}

fn log_level_from_u8(v: u8) -> LogLevel {
    match v {
        0 => LogLevelSilent,
        1 => LogLevelVerbose,
        2 => LogLevelDebug,
        3 => LogLevelInfo,
        4 => LogLevelWarning,
        5 => LogLevelError,
        _ => panic!("unknown log level {v}"),
    }
}

fn log_style_from_u8(v: u8) -> LogStyle {
    match v {
        0 => LogStyleDefault,
        1 => LogStyleClang,
        2 => LogStyleVisualStudio,
        _ => panic!("unknown log style {v}"),
    }
}

fn charset_from_u8(v: u8) -> Charset {
    match v {
        0 => CharsetDefault,
        1 => CharsetASCII,
        2 => CharsetUTF8,
        _ => panic!("unknown charset {v}"),
    }
}

fn packages_from_u8(v: u8) -> Packages {
    match v {
        0 => PackagesDefault,
        1 => PackagesBundle,
        2 => PackagesExternal,
        _ => panic!("unknown packages {v}"),
    }
}

fn treeshake_from_u8(v: u8) -> TreeShaking {
    match v {
        0 => TreeShakingDefault,
        1 => TreeShakingFalse,
        2 => TreeShakingTrue,
        _ => panic!("unknown treeshaking {v}"),
    }
}

fn loader_from_u16(v: u16) -> Loader {
    match v {
        0 => LoaderNone,
        1 => LoaderBase64,
        2 => LoaderBinary,
        3 => LoaderCopy,
        4 => LoaderCSS,
        5 => LoaderDataURL,
        6 => LoaderDefault,
        7 => LoaderEmpty,
        8 => LoaderFile,
        9 => LoaderGlobalCSS,
        10 => LoaderJS,
        11 => LoaderJSON,
        12 => LoaderJSX,
        13 => LoaderLocalCSS,
        14 => LoaderText,
        15 => LoaderTS,
        16 => LoaderTSX,
        _ => panic!("unknown loader {v}"),
    }
}

fn target_from_u8(v: u8) -> Target {
    match v {
        0 => DefaultTarget,
        1 => ESNext,
        2 => ES5,
        3 => ES2015,
        4 => ES2016,
        5 => ES2017,
        6 => ES2018,
        7 => ES2019,
        8 => ES2020,
        9 => ES2021,
        10 => ES2022,
        11 => ES2023,
        12 => ES2024,
        13 => ES2025,
        14 => ES2026,
        _ => panic!("unknown target {v}"),
    }
}

fn engine_name_from_u8(v: u8) -> EngineName {
    match v {
        0 => EngineChrome,
        1 => EngineDeno,
        2 => EngineEdge,
        3 => EngineFirefox,
        4 => EngineHermes,
        5 => EngineIE,
        6 => EngineIOS,
        7 => EngineNode,
        8 => EngineOpera,
        9 => EngineRhino,
        10 => EngineSafari,
        _ => panic!("unknown engine {v}"),
    }
}

#[test]
fn golden_validate_path_template() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "path_template" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let tmpl = unhex_str(f[1]);
        let parts = validate_path_template(&tmpl);
        let actual =
            parts.iter().map(|p| format!("{}:{}", p.placeholder as u8, hex_str(&p.data))).collect::<Vec<_>>().join(";");
        assert_eq!(actual, f[2], "{ctx}: template={tmpl:?}");
        count += 1;
    }
    assert!(count >= 70, "expected >= 70 path_template cases, got {count}");
}

#[test]
fn golden_validate_enums() {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        let ctx = format!("golden line {}", i + 1);
        match f[0] {
            "val_platform" => {
                let got = validate_platform(platform_from_u8(f[1].parse().unwrap())) as u8;
                assert_eq!(got, f[2].parse::<u8>().unwrap(), "{ctx}");
            }
            "val_format" => {
                let got = validate_format(format_from_u8(f[1].parse().unwrap())) as u8;
                assert_eq!(got, f[2].parse::<u8>().unwrap(), "{ctx}");
            }
            "val_sourcemap" => {
                let got = validate_source_map(sourcemap_from_u8(f[1].parse().unwrap())) as u8;
                assert_eq!(got, f[2].parse::<u8>().unwrap(), "{ctx}");
            }
            "val_legal" => {
                let got = validate_legal_comments(legal_from_u8(f[1].parse().unwrap()), f[2] == "1") as u8;
                assert_eq!(got, f[3].parse::<u8>().unwrap(), "{ctx}");
            }
            "val_color" => {
                let got = validate_color(color_from_u8(f[1].parse().unwrap())) as u8;
                assert_eq!(got, f[2].parse::<u8>().unwrap(), "{ctx}");
            }
            "val_loglevel" => {
                let got = validate_log_level(log_level_from_u8(f[1].parse().unwrap())) as i8;
                assert_eq!(got, f[2].parse::<i8>().unwrap(), "{ctx}");
            }
            "val_logstyle" => {
                let got = validate_log_style(log_style_from_u8(f[1].parse().unwrap())) as u8;
                assert_eq!(got, f[2].parse::<u8>().unwrap(), "{ctx}");
            }
            "val_ascii" => {
                let got = validate_ascii_only(charset_from_u8(f[1].parse().unwrap()));
                assert_eq!(got, f[2] == "1", "{ctx}");
            }
            "val_extpkg" => {
                let got = validate_external_packages(packages_from_u8(f[1].parse().unwrap()));
                assert_eq!(got, f[2] == "1", "{ctx}");
            }
            "val_treeshake" => {
                let got = validate_tree_shaking(
                    treeshake_from_u8(f[1].parse().unwrap()),
                    f[2] == "1",
                    format_from_u8(f[3].parse().unwrap()),
                );
                assert_eq!(got, f[4] == "1", "{ctx}");
            }
            "val_loader" => {
                let got = validate_loader(loader_from_u16(f[1].parse().unwrap())) as u8;
                assert_eq!(got, f[2].parse::<u8>().unwrap(), "{ctx}");
            }
            "val_pathstyle" => {
                let got = extract_path_style(AbsPaths(f[1].parse().unwrap()), AbsPaths(f[2].parse().unwrap())) as u8;
                assert_eq!(got, f[3].parse::<u8>().unwrap(), "{ctx}");
            }
            _ => continue,
        }
        *counts.entry(f[0]).or_default() += 1;
    }
    assert_eq!(counts["val_platform"], 4);
    assert_eq!(counts["val_format"], 4);
    assert_eq!(counts["val_sourcemap"], 5);
    assert_eq!(counts["val_legal"], 12);
    assert_eq!(counts["val_color"], 3);
    assert_eq!(counts["val_loglevel"], 6);
    assert_eq!(counts["val_logstyle"], 3);
    assert_eq!(counts["val_ascii"], 3);
    assert_eq!(counts["val_extpkg"], 3);
    assert_eq!(counts["val_treeshake"], 24);
    assert_eq!(counts["val_loader"], 17);
    assert_eq!(counts["val_pathstyle"], 40);
}

#[test]
fn golden_validate_features() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "features" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let target = target_from_u8(f[1].parse().unwrap());
        let engines: Vec<Engine> = if f[2].is_empty() {
            Vec::new()
        } else {
            f[2].split(';')
                .map(|item| {
                    let (n, v) = item.split_once(':').unwrap();
                    Engine { name: engine_name_from_u8(n.parse().unwrap()), version: unhex_str(v) }
                })
                .collect()
        };
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let (jsf, cssf, prefixes, env) = validate_features(&log, target, &engines);
        assert_eq!(jsf.0, f[3].parse::<u64>().unwrap(), "{ctx}: js features");
        assert_eq!(cssf.0, f[4].parse::<u16>().unwrap(), "{ctx}: css features");
        let mut pref_items: Vec<(u16, u8)> = prefixes.into_iter().map(|(d, p)| (d as u16, p.0)).collect();
        pref_items.sort_by_key(|&(d, _)| d);
        let pref_enc = pref_items.into_iter().map(|(d, p)| format!("{d}:{p}")).collect::<Vec<_>>().join(",");
        assert_eq!(pref_enc, f[5], "{ctx}: css prefixes");
        assert_eq!(env, unhex_str(f[6]), "{ctx}: target env");
        assert_eq!(encode_log_msgs(&log.done()), f[7], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 150, "expected >= 150 features cases, got {count}");
}

#[test]
fn golden_validate_supported() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "supported" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let mut map = HashMap::new();
        if !f[1].is_empty() {
            for item in f[1].split(';') {
                let (k, v) = item.split_once(':').unwrap();
                map.insert(unhex_str(k), v == "1");
            }
        }
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let (jsf, jsm, cssf, cssm) = validate_supported(&log, &map);
        assert_eq!(jsf.0, f[2].parse::<u64>().unwrap(), "{ctx}: jsFeature");
        assert_eq!(jsm.0, f[3].parse::<u64>().unwrap(), "{ctx}: jsMask");
        assert_eq!(cssf.0, f[4].parse::<u16>().unwrap(), "{ctx}: cssFeature");
        assert_eq!(cssm.0, f[5].parse::<u16>().unwrap(), "{ctx}: cssMask");
        assert_eq!(encode_log_msgs_sorted(&log.done()), f[6], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 150, "expected >= 150 supported cases, got {count}");
}

#[test]
fn golden_validate_global_name() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "global_name" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let text = unhex(f[1]);
        let path = unhex_str(f[2]);
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let res = validate_global_name(&log, &text, &path);
        assert_eq!(res.is_some(), f[3] == "1", "{ctx}: ok");
        let enc = res.unwrap_or_default().iter().map(|s| hex_str(s)).collect::<Vec<_>>().join(";");
        assert_eq!(enc, f[4], "{ctx}: parts");
        assert_eq!(encode_log_msgs(&log.done()), f[5], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 25, "expected >= 25 global_name cases, got {count}");
}

#[test]
fn golden_validate_regex() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "regex" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let what = unhex_str(f[1]);
        let value = unhex_str(f[2]);
        let expected_ok = f[3] == "1";
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let mut called = false;
        let re = validate_regex(&log, &what, &value, |pattern| {
            called = true;
            assert_eq!(pattern, value);
            if expected_ok {
                Some(config::Regexp(Arc::new(|s| s == "match")))
            } else {
                None
            }
        });
        assert_eq!(called, !value.is_empty(), "{ctx}: compiler invoked iff non-empty");
        assert_eq!(re.is_some(), expected_ok, "{ctx}: ok");
        if let Some(re) = re {
            assert!(re.match_string("match"));
            assert!(!re.match_string("other"));
        }
        assert_eq!(encode_log_msgs(&log.done()), f[4], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 10, "expected >= 10 regex cases, got {count}");
}

struct FailingAbsFS(Arc<dyn fs::FS>);

impl fs::FS for FailingAbsFS {
    fn read_directory(&self, path: &str) -> Result<fs::DirEntries, fs::ReadError> {
        self.0.read_directory(path)
    }
    fn read_file(&self, path: &str) -> Result<SharedBytes, fs::ReadError> {
        self.0.read_file(path)
    }
    fn open_file(&self, path: &str) -> Result<Box<dyn fs::OpenedFile>, fs::ReadError> {
        self.0.open_file(path)
    }
    fn mod_key(&self, path: &str) -> Result<fs::ModKey, fs::Error> {
        self.0.mod_key(path)
    }
    fn is_abs(&self, path: &str) -> bool {
        self.0.is_abs(path)
    }
    fn abs(&self, path: &str) -> Option<String> {
        if path.contains("FAIL_ABS") {
            return None;
        }
        self.0.abs(path)
    }
    fn dir(&self, path: &str) -> String {
        self.0.dir(path)
    }
    fn base(&self, path: &str) -> String {
        self.0.base(path)
    }
    fn ext(&self, path: &str) -> String {
        self.0.ext(path)
    }
    fn join(&self, parts: &[&str]) -> String {
        self.0.join(parts)
    }
    fn cwd(&self) -> &str {
        self.0.cwd()
    }
    fn rel(&self, base: &str, target: &str) -> Option<String> {
        self.0.rel(base, target)
    }
    fn eval_symlinks(&self, path: &str) -> Option<String> {
        self.0.eval_symlinks(path)
    }
    fn kind(&self, dir: &str, base: &str) -> (String, fs::EntryKind) {
        self.0.kind(dir, base)
    }
    fn watch_data(&self) -> fs::WatchData {
        self.0.watch_data()
    }
}

fn make_test_fs(kind: &str) -> FailingAbsFS {
    let empty: [(String, SharedBytes); 0] = [];
    let inner = match kind {
        "unix" => fs::mock_fs(empty, fs::MockUnix, "/project"),
        "win" => fs::mock_fs(empty, fs::MockWindows, r"C:\project"),
        "star_cwd" => fs::mock_fs(empty, fs::MockUnix, "/proj*dir"),
        other => panic!("unknown fs kind: {other}"),
    };
    FailingAbsFS(inner)
}

fn encode_external_matchers(m: &config::ExternalMatchers) -> String {
    let mut exact: Vec<String> = m.exact.iter().filter(|&(_, &v)| v).map(|(k, _)| hex_str(k)).collect();
    exact.sort();
    let pats: Vec<String> =
        m.patterns.iter().map(|p| format!("{}:{}", hex_str(&p.prefix), hex_str(&p.suffix))).collect();
    format!("{}|{}", exact.join(","), pats.join(","))
}

#[test]
fn golden_validate_externals() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "externals" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let test_fs = make_test_fs(f[1]);
        let n: usize = f[2].parse().unwrap();
        let paths: Vec<String> = if n == 0 { Vec::new() } else { f[3].split(';').map(unhex_str).collect() };
        assert_eq!(paths.len(), n, "{ctx}");
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let res = validate_externals(&log, &test_fs, &paths);
        assert_eq!(encode_external_matchers(&res.pre_resolve), f[4], "{ctx}: pre_resolve");
        assert_eq!(encode_external_matchers(&res.post_resolve), f[5], "{ctx}: post_resolve");
        assert_eq!(encode_log_msgs(&log.done()), f[6], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 60, "expected >= 60 externals cases, got {count}");
}

#[test]
fn golden_validate_alias() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "alias" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let test_fs = make_test_fs(f[1]);
        let mut input = HashMap::new();
        if !f[2].is_empty() {
            for item in f[2].split(';') {
                let (k, v) = item.split_once(':').unwrap();
                input.insert(unhex_str(k), unhex_str(v));
            }
        }
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let valid = validate_alias(&log, &test_fs, &input);
        let mut out_keys: Vec<&String> = valid.keys().collect();
        out_keys.sort();
        let out_enc: Vec<String> = out_keys.iter().map(|k| format!("{}:{}", hex_str(k), hex_str(&valid[*k]))).collect();
        assert_eq!(out_enc.join(";"), f[3], "{ctx}: valid aliases");
        assert_eq!(encode_log_msgs_sorted(&log.done()), f[4], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 80, "expected >= 80 alias cases, got {count}");
}

#[test]
fn golden_extensions() {
    let mut valid_count = 0usize;
    let mut order_count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        let ctx = format!("golden line {}", i + 1);
        match f[0] {
            "is_valid_ext" => {
                let ext = unhex_str(f[1]);
                assert_eq!(is_valid_extension(&ext), f[2] == "1", "{ctx}: ext={ext:?}");
                valid_count += 1;
            }
            "resolve_exts" => {
                let is_nil = f[1] == "1";
                let n: usize = f[2].parse().unwrap();
                let order: Option<Vec<String>> = if is_nil {
                    None
                } else if n == 0 {
                    Some(Vec::new())
                } else {
                    Some(f[3].split(';').map(unhex_str).collect())
                };
                if let Some(ref o) = order {
                    assert_eq!(o.len(), n, "{ctx}");
                }
                let log = logger::new_defer_log(logger::DeferLogAll, None);
                let res = validate_resolve_extensions(&log, order.as_deref());
                let out_enc: Vec<String> = res.iter().map(|s| hex_str(s)).collect();
                assert_eq!(out_enc.join(";"), f[4], "{ctx}: result");
                assert_eq!(encode_log_msgs(&log.done()), f[5], "{ctx}: log msgs");
                order_count += 1;
            }
            _ => {}
        }
    }
    assert!(valid_count >= 15, "expected >= 15 is_valid_ext cases, got {valid_count}");
    assert!(order_count >= 20, "expected >= 20 resolve_exts cases, got {order_count}");
}

#[test]
fn golden_validate_loaders() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "loaders" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let mut input = HashMap::new();
        if !f[1].is_empty() {
            for item in f[1].split(';') {
                let (k, v) = item.split_once(':').unwrap();
                input.insert(unhex_str(k), loader_from_u16(v.parse().unwrap()));
            }
        }
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let res = validate_loaders(&log, &input);
        let mut out_keys: Vec<&String> = res.keys().collect();
        out_keys.sort();
        let out_enc: Vec<String> = out_keys.iter().map(|k| format!("{}:{}", hex_str(k), res[*k] as u8)).collect();
        assert_eq!(out_enc.join(";"), f[2], "{ctx}: loaders map");
        assert_eq!(encode_log_msgs_sorted(&log.done()), f[3], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 50, "expected >= 50 loaders cases, got {count}");
}

fn encode_define_constant(c: Option<&config::DefineConstant<'_>>) -> String {
    match c {
        None => "none".to_owned(),
        Some(config::DefineConstant::EUndefined(_)) => "undef".to_owned(),
        Some(config::DefineConstant::ENull(_)) => "null".to_owned(),
        Some(config::DefineConstant::EBoolean(b)) => format!("bool:{}", if b.value { "1" } else { "0" }),
        Some(config::DefineConstant::ENumber(n)) => format!("num:{:016x}", n.value.to_bits()),
        Some(config::DefineConstant::EString(s)) => format!("str:{}", hex_bytes(&helpers::utf16_to_string(s.value))),
        Some(config::DefineConstant::EBigInt(b)) => format!("bigint:{}", hex_str(b.value)),
    }
}

fn encode_define_expr(expr: Option<&config::DefineExpr<'_>>) -> String {
    let Some(expr) = expr else {
        return "nil".to_owned();
    };
    let parts: Vec<String> = expr.parts.iter().map(|p| hex_str(p)).collect();
    let idx = if expr.injected_define_index.is_valid() {
        expr.injected_define_index.get_index().to_string()
    } else {
        "none".to_owned()
    };
    format!("{}/{}/{}", encode_define_constant(expr.constant.as_ref()), parts.join(","), idx)
}

fn encode_define_data(d: &config::DefineData<'_>) -> String {
    let parts: Vec<String> = d.key_parts.iter().map(|p| hex_str(p)).collect();
    format!("{}#{}#{}", parts.join("."), d.flags.0, encode_define_expr(d.define_expr.as_deref()))
}

#[test]
fn golden_validate_jsx_expr() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "jsx_expr" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let text = unhex_str(f[1]);
        let name = unhex_str(f[2]);
        let arena = arena::Arena::new();
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let expr = validate_jsx_expr(arena.alloc(), &log, &text, &name);
        assert_eq!(encode_define_expr(Some(&expr)), f[3], "{ctx}: expr");
        assert_eq!(encode_log_msgs(&log.done()), f[4], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 50, "expected >= 50 jsx_expr cases, got {count}");
}

#[test]
fn golden_validate_defines() {
    let base = config::process_defines(&[]);
    let mut count = 0usize;
    let prev_api = logger::api();
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "defines" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let api_kind = match f[1].parse::<u8>().unwrap() {
            0 => logger::GoAPI,
            1 => logger::CLIAPI,
            2 => logger::JSAPI,
            v => panic!("unknown APIKind {v}"),
        };
        logger::set_api(api_kind);

        let mut defines = HashMap::new();
        if !f[2].is_empty() {
            for item in f[2].split(';') {
                let (k, v) = item.split_once(':').unwrap();
                defines.insert(unhex_str(k), unhex_str(v));
            }
        }
        let pure_fns: Vec<String> = if f[3].is_empty() { Vec::new() } else { f[3].split(';').map(unhex_str).collect() };
        let platform = match f[4].parse::<u8>().unwrap() {
            0 => config::PlatformBrowser,
            1 => config::PlatformNode,
            2 => config::PlatformNeutral,
            v => panic!("unknown config::Platform {v}"),
        };
        let is_build_api = f[5] == "1";
        let minify = f[6] == "1";
        let drop = Drop(f[7].parse().unwrap());

        let arena = arena::Arena::new();
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let (processed, injected) =
            validate_defines(arena.alloc(), &log, &defines, &pure_fns, platform, is_build_api, minify, drop);

        let mut diff_idents: Vec<String> = Vec::new();
        for (k, v) in &processed.identifier_defines {
            let enc = encode_define_data(v);
            if base.identifier_defines.get(k).map(encode_define_data).as_deref() != Some(enc.as_str()) {
                diff_idents.push(format!("{}={enc}", hex_str(k)));
            }
        }
        diff_idents.sort();
        assert_eq!(diff_idents.join(";"), f[8], "{ctx}: identifier_defines");

        let mut diff_dots: Vec<String> = Vec::new();
        for (k, list) in &processed.dot_defines {
            let mut cur: Vec<String> = list.iter().map(encode_define_data).collect();
            cur.sort();
            let mut base_cur: Vec<String> =
                base.dot_defines.get(k).map(|l| l.iter().map(encode_define_data).collect()).unwrap_or_default();
            base_cur.sort();
            let cur_s = cur.join("|");
            if cur_s != base_cur.join("|") {
                diff_dots.push(format!("{}={cur_s}", hex_str(k)));
            }
        }
        diff_dots.sort();
        assert_eq!(diff_dots.join(";"), f[9], "{ctx}: dot_defines");

        let inj_enc: Vec<String> = injected
            .iter()
            .map(|inj| {
                let kind = match inj.data {
                    js_ast::E::EObject(_) => "obj",
                    js_ast::E::EArray(_) => "arr",
                    _ => "other",
                };
                format!("{}:{}:{kind}", hex_str(&inj.name), hex_bytes(inj.source.contents.as_bytes()))
            })
            .collect();
        assert_eq!(inj_enc.join(";"), f[10], "{ctx}: injected_defines");
        assert_eq!(encode_log_msgs(&log.done()), f[11], "{ctx}: log msgs");
        count += 1;
    }
    logger::set_api(prev_api);
    assert!(count >= 90, "expected >= 90 defines cases, got {count}");
}

#[test]
fn golden_validate_log_overrides() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "log_overrides" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let mut input = HashMap::new();
        if !f[1].is_empty() {
            for item in f[1].split(';') {
                let (k, v) = item.split_once(':').unwrap();
                input.insert(unhex_str(k), log_level_from_u8(v.parse().unwrap()));
            }
        }
        let out = validate_log_overrides(&input);
        let mut keys: Vec<logger::MsgID> = out.keys().copied().collect();
        keys.sort();
        let out_enc: Vec<String> = keys.iter().map(|k| format!("{}:{}", k.0, out[k] as i8)).collect();
        assert_eq!(out_enc.join(";"), f[2], "{ctx}");
        count += 1;
    }
    assert!(count >= 7, "expected >= 7 log_overrides cases, got {count}");
}

#[test]
fn golden_validate_path() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "path" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let test_fs = make_test_fs(f[1]);
        let rel = unhex_str(f[2]);
        let kind = unhex_str(f[3]);
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let abs = validate_path(&log, &test_fs, &rel, &kind);
        assert_eq!(abs, unhex_str(f[4]), "{ctx}: abs");
        assert_eq!(encode_log_msgs(&log.done()), f[5], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 12, "expected >= 12 path cases, got {count}");
}

#[test]
fn golden_validate_output_extensions() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "out_exts" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let mut input = HashMap::new();
        if !f[1].is_empty() {
            for item in f[1].split(';') {
                let (k, v) = item.split_once(':').unwrap();
                input.insert(unhex_str(k), unhex_str(v));
            }
        }
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let (js, css) = validate_output_extensions(&log, &input);
        assert_eq!(js, unhex_str(f[2]), "{ctx}: js");
        assert_eq!(css, unhex_str(f[3]), "{ctx}: css");
        assert_eq!(encode_log_msgs_sorted(&log.done()), f[4], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 12, "expected >= 12 out_exts cases, got {count}");
}

#[test]
fn golden_validate_banner_or_footer() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "banner_footer" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let name = unhex_str(f[1]);
        let mut input = HashMap::new();
        if !f[2].is_empty() {
            for item in f[2].split(';') {
                let (k, v) = item.split_once(':').unwrap();
                input.insert(unhex_str(k), SharedBytes::from(unhex(v)));
            }
        }
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let (js, css) = validate_banner_or_footer(&log, &name, &input);
        assert_eq!(js.as_bytes(), unhex(f[3]).as_slice(), "{ctx}: js");
        assert_eq!(css.as_bytes(), unhex(f[4]).as_slice(), "{ctx}: css");
        assert_eq!(encode_log_msgs_sorted(&log.done()), f[5], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 12, "expected >= 12 banner_footer cases, got {count}");
}

#[test]
fn golden_validate_keep_names() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "keep_names" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let opts = config::Options {
            keep_names: f[1] == "1",
            unsupported_js_features: compat::JSFeature(f[2].parse().unwrap()),
            original_target_env: unhex_str(f[3]),
            unsupported_js_feature_overrides_mask: compat::JSFeature(f[4].parse().unwrap()),
            ..Default::default()
        };
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        validate_keep_names(&log, &opts);
        assert_eq!(encode_log_msgs(&log.done()), f[5], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 90, "expected >= 90 keep_names cases, got {count}");
}

fn encode_public_location(loc: Option<&Location>) -> String {
    let Some(loc) = loc else {
        return String::new();
    };
    [
        hex_str(&loc.file),
        hex_str(&loc.namespace),
        loc.line.to_string(),
        loc.column.to_string(),
        loc.length.to_string(),
        hex_bytes(loc.line_text.as_bytes()),
        hex_str(&loc.suggestion),
    ]
    .join("/")
}

fn encode_public_messages(msgs: &[Message]) -> String {
    msgs.iter()
        .map(|m| {
            let notes: Vec<String> = m
                .notes
                .iter()
                .map(|n| format!("{}:{}", hex_str(&n.text), encode_public_location(n.location.as_deref())))
                .collect();
            format!(
                "{},{},{},{},{}",
                hex_str(&m.id),
                hex_str(&m.plugin_name),
                hex_str(&m.text),
                encode_public_location(m.location.as_deref()),
                notes.join("|")
            )
        })
        .collect::<Vec<_>>()
        .join(";")
}

#[test]
fn golden_convert_messages_and_locations() {
    let detail_token: UserDetail = Arc::new(99u32);
    let internal_msgs = vec![
        logger::Msg {
            id: logger::MSG_ID_NONE,
            plugin_name: String::new(),
            kind: logger::Error,
            data: logger::MsgData {
                text: "no loc error".into(),
                user_detail: Some(detail_token.clone()),
                ..Default::default()
            },
            notes: Vec::new(),
        },
        logger::Msg {
            id: logger::MSG_ID_JS_DIRECT_EVAL,
            plugin_name: "my-plugin".into(),
            kind: logger::Warning,
            data: logger::MsgData {
                text: "direct eval".into(),
                location: Some(Box::new(logger::MsgLocation {
                    file: logger::PrettyPaths { abs: "/abs/foo.js".into(), rel: "foo.js".into() },
                    namespace: "file".into(),
                    line: 10,
                    column: 4,
                    length: 6,
                    line_text: SharedBytes::from(&b"eval(x)\xff"[..]),
                    suggestion: "indirect".into(),
                })),
                ..Default::default()
            },
            notes: vec![
                logger::MsgData { text: "note without loc".into(), ..Default::default() },
                logger::MsgData {
                    text: "note with loc".into(),
                    location: Some(Box::new(logger::MsgLocation {
                        file: logger::PrettyPaths { abs: "/abs/bar.js".into(), rel: "bar.js".into() },
                        namespace: "virtual".into(),
                        line: 2,
                        column: 0,
                        length: 3,
                        line_text: SharedBytes::from("bar"),
                        suggestion: String::new(),
                    })),
                    ..Default::default()
                },
            ],
        },
        logger::Msg {
            id: logger::MSG_ID_PACKAGE_JSON_INVALID_SIDE_EFFECTS,
            kind: logger::Warning,
            data: logger::MsgData { text: "pkg warn".into(), ..Default::default() },
            ..Default::default()
        },
        logger::Msg {
            id: logger::MSG_ID_TS_CONFIG_JSON_CYCLE,
            kind: logger::Error,
            data: logger::MsgData { text: "tsconfig err".into(), ..Default::default() },
            ..Default::default()
        },
        logger::Msg {
            id: logger::MSG_ID_NONE,
            kind: logger::Info,
            data: logger::MsgData { text: "info msg".into(), ..Default::default() },
            ..Default::default()
        },
    ];

    let errs = vec![
        Message {
            id: "direct-eval".into(),
            plugin_name: "p1".into(),
            text: "err b".into(),
            location: Some(Box::new(Location {
                file: "b.js".into(),
                namespace: String::new(),
                line: 5,
                column: 2,
                length: 1,
                line_text: SharedBytes::from(&b"x\xff"[..]),
                suggestion: "y".into(),
            })),
            detail: Some(detail_token.clone()),
            ..Default::default()
        },
        Message { id: "package.json".into(), text: "err no loc 1".into(), ..Default::default() },
        Message {
            id: "tsconfig.json".into(),
            text: "err a".into(),
            location: Some(Box::new(Location {
                file: "a.js".into(),
                namespace: "ns".into(),
                line: 10,
                column: 1,
                length: 2,
                line_text: SharedBytes::from("ab"),
                ..Default::default()
            })),
            notes: vec![
                Note { text: "n1".into(), location: None },
                Note {
                    text: "n2".into(),
                    location: Some(Box::new(Location { file: "n.js".into(), line: 1, ..Default::default() })),
                },
            ],
            ..Default::default()
        },
        Message {
            id: "unknown-id".into(),
            text: "err a early".into(),
            location: Some(Box::new(Location { file: "a.js".into(), line: 1, column: 0, ..Default::default() })),
            ..Default::default()
        },
        Message {
            id: String::new(),
            text: "same loc err".into(),
            location: Some(Box::new(Location { file: "c.js".into(), line: 3, column: 3, ..Default::default() })),
            ..Default::default()
        },
    ];
    let warns = vec![
        Message { id: "suspicious-define".into(), text: "warn no loc 1".into(), ..Default::default() },
        Message {
            id: String::new(),
            text: "same loc warn".into(),
            location: Some(Box::new(Location { file: "c.js".into(), line: 3, column: 3, ..Default::default() })),
            ..Default::default()
        },
        Message {
            id: "css-syntax-error".into(),
            text: "warn a".into(),
            location: Some(Box::new(Location { file: "a.js".into(), line: 1, column: 0, ..Default::default() })),
            ..Default::default()
        },
        Message { id: String::new(), text: "err no loc 0".into(), ..Default::default() },
    ];

    let mut pub_count = 0usize;
    let mut int_count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        let ctx = format!("golden line {}", i + 1);
        match f[0] {
            "conv_to_pub" => {
                let kind = match f[1].parse::<u8>().unwrap() {
                    0 => logger::Error,
                    1 => logger::Warning,
                    2 => logger::Info,
                    v => panic!("unknown kind {v}"),
                };
                let style = match f[2].parse::<u8>().unwrap() {
                    0 => logger::RelPath,
                    1 => logger::AbsPath,
                    v => panic!("unknown path style {v}"),
                };
                let pub_msgs = convert_messages_to_public(kind, &internal_msgs, style);
                assert_eq!(encode_public_messages(&pub_msgs), f[3], "{ctx}");
                if kind == logger::Error {
                    assert_eq!(pub_msgs[0].detail.as_ref().unwrap().downcast_ref::<u32>(), Some(&99));
                }
                pub_count += 1;
            }
            "conv_to_int" => {
                let res = match f[1] {
                    "both" => convert_errors_and_warnings_to_internal(&errs, &warns),
                    "empty" => convert_errors_and_warnings_to_internal(&[], &[]),
                    "errs_only" => convert_errors_and_warnings_to_internal(&errs, &[]),
                    "warns_only" => convert_errors_and_warnings_to_internal(&[], &warns),
                    other => panic!("unknown case {other}"),
                };
                assert_eq!(encode_log_msgs(&res), f[2], "{ctx}");
                int_count += 1;
            }
            _ => {}
        }
    }
    assert_eq!(pub_count, 6);
    assert_eq!(int_count, 4);
}

#[test]
fn golden_clone_mangle_cache() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "mangle_cache" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let is_nil = f[1] == "1";
        let input: Option<MangleCache> = if is_nil {
            None
        } else {
            let mut m = HashMap::new();
            if !f[2].is_empty() {
                for item in f[2].split(';') {
                    let mut it = item.splitn(3, ':');
                    let k = unhex_str(it.next().unwrap());
                    let tag = it.next().unwrap();
                    let val = it.next().unwrap();
                    m.insert(k, if tag == "s" { Some(unhex_str(val)) } else { None });
                }
            }
            Some(m)
        };
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let cloned = clone_mangle_cache(&log, input.as_ref());
        assert_eq!(cloned.is_none(), f[3] == "1", "{ctx}: is_none");
        let out_enc = if let Some(ref cloned) = cloned {
            let mut keys: Vec<&String> = cloned.keys().collect();
            keys.sort();
            keys.iter()
                .map(|k| match &cloned[*k] {
                    Some(s) => format!("{}:s:{}", hex_str(k), hex_str(s)),
                    None => format!("{}:f:", hex_str(k)),
                })
                .collect::<Vec<_>>()
                .join(";")
        } else {
            String::new()
        };
        assert_eq!(out_enc, f[4], "{ctx}: cloned");
        assert_eq!(encode_log_msgs_sorted(&log.done()), f[5], "{ctx}: log msgs");
        count += 1;
    }
    assert!(count >= 6, "expected >= 6 mangle_cache cases, got {count}");
}

#[test]
fn golden_pretty_print_byte_count() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "pretty_bytes" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let n: isize = f[1].parse().unwrap();
        let expected = unhex_str(f[2]);
        assert_eq!(pretty_print_byte_count(n), expected, "{ctx}: n={n}");
        count += 1;
    }
    assert!(count >= 140, "expected >= 140 pretty_bytes cases, got {count}");
}

#[test]
fn golden_format_msgs() {
    let msgs = vec![
        Message { text: "simple error".into(), ..Default::default() },
        Message {
            id: "direct-eval".into(),
            plugin_name: "my-plugin".into(),
            text: "plugin warning".into(),
            location: Some(Box::new(Location {
                file: "src/app.js".into(),
                namespace: "file".into(),
                line: 42,
                column: 5,
                length: 7,
                line_text: SharedBytes::from("eval('x');"),
                suggestion: "(0, eval)".into(),
            })),
            ..Default::default()
        },
        Message {
            id: "package.json".into(),
            text: "unicode & tabs".into(),
            location: Some(Box::new(Location {
                file: "日本語/file.ts".into(),
                namespace: "custom".into(),
                line: 100,
                column: 6,
                length: 4,
                line_text: SharedBytes::from("0\t1\t23\t45\t678"),
                suggestion: "𝒷𝒶𝓇".into(),
            })),
            notes: vec![
                Note { text: "note without loc".into(), location: None },
                Note {
                    text: "note with loc".into(),
                    location: Some(Box::new(Location {
                        file: "other.js".into(),
                        line: 1,
                        column: 2,
                        length: 3,
                        line_text: SharedBytes::from("let x = 1;"),
                        suggestion: "const".into(),
                        ..Default::default()
                    })),
                },
            ],
            ..Default::default()
        },
        Message {
            text: "long line".into(),
            location: Some(Box::new(Location {
                file: "long.js".into(),
                line: 9,
                column: 30,
                length: 15,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
    ];

    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "format_msgs" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let kind = match f[1].parse::<u8>().unwrap() {
            0 => ErrorMessage,
            1 => WarningMessage,
            v => panic!("unknown MessageKind {v}"),
        };
        let log_style = log_style_from_u8(f[2].parse().unwrap());
        let color = f[3] == "1";
        let terminal_width: isize = f[4].parse().unwrap();
        let opts = FormatMessagesOptions { terminal_width, kind, color, log_style };
        let formatted = format_msgs_impl(&msgs, opts);
        let enc: Vec<String> = formatted.iter().map(|s| hex_str(s)).collect();
        assert_eq!(enc.join(";"), f[5], "{ctx}");
        count += 1;
    }
    assert_eq!(count, 36);
}

#[test]
fn golden_analyze_metafile() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "metafile" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let opts = AnalyzeMetafileOptions { color: f[1] == "1", verbose: f[2] == "1" };
        let meta = unhex(f[3]);
        let expected = unhex_str(f[4]);
        let actual = analyze_metafile_impl(meta, opts);
        assert_eq!(actual, expected, "{ctx}: opts={opts:?}");
        count += 1;
    }
    assert!(count >= 100, "expected >= 100 metafile cases, got {count}");
}

#[test]
fn golden_strip_dir_prefix() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "strip_dir" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let path = unhex_str(f[1]);
        let prefix = unhex_str(f[2]);
        let allowed = unhex_str(f[3]);
        let expected_ok = f[4] == "1";
        let expected = unhex_str(f[5]);
        let got = strip_dir_prefix(&path, &prefix, &allowed);
        assert_eq!(got.is_some(), expected_ok, "{ctx}: path={path:?} prefix={prefix:?} allowed={allowed:?}");
        if let Some(got) = got {
            assert_eq!(got, expected, "{ctx}: path={path:?} prefix={prefix:?} allowed={allowed:?}");
        }
        count += 1;
    }
    assert!(count >= 30, "expected >= 30 strip_dir cases, got {count}");
}

// Port of "TestStripDirPrefix" from "pkg/api/api_impl_test.go"
#[test]
fn test_strip_dir_prefix() {
    let expect_success = |path: &str, prefix: &str, allowed_slashes: &str, expected: &str| {
        let observed = strip_dir_prefix(path, prefix, allowed_slashes).unwrap_or_else(|| {
            panic!("Unexpected failure for path={path:?} prefix={prefix:?} slashes={allowed_slashes:?}")
        });
        assert_eq!(observed, expected, "path={path:?} prefix={prefix:?} slashes={allowed_slashes:?}");
    };

    let expect_failure = |path: &str, prefix: &str, allowed_slashes: &str| {
        if let Some(got) = strip_dir_prefix(path, prefix, allowed_slashes) {
            panic!("Unexpected success ({got:?}) for path={path:?} prefix={prefix:?} slashes={allowed_slashes:?}");
        }
    };

    // Note: People sometimes set "outdir" to "/" and expect that to work:
    // https://github.com/evanw/esbuild/issues/3027
    expect_success("/foo/bar/baz", "", "/", "/foo/bar/baz");
    expect_success("/foo/bar/baz", "/", "/", "foo/bar/baz");
    expect_success("/foo/bar/baz", "/foo", "/", "bar/baz");
    expect_success("/foo/bar/baz", "/foo/bar", "/", "baz");
    expect_success("/foo/bar/baz", "/foo/bar/baz", "/", "");
    expect_success("/foo/bar//baz", "/foo/bar", "/", "/baz");
    expect_success(r"C:\foo\bar\baz", "", r"\/", r"C:\foo\bar\baz");
    expect_success(r"C:\foo\bar\baz", "C:", r"\/", r"foo\bar\baz");
    expect_success(r"C:\foo\bar\baz", r"C:\", r"\/", r"foo\bar\baz");
    expect_success(r"C:\foo\bar\baz", r"C:\foo", r"\/", r"bar\baz");
    expect_success(r"C:\foo\bar\baz", r"C:\foo\bar", r"\/", "baz");
    expect_success(r"C:\foo\bar\baz", r"C:\foo\bar\baz", r"\/", "");
    expect_success(r"C:\foo\bar\\baz", r"C:\foo\bar", r"\/", r"\baz");
    expect_success(r"C:\foo\bar/baz", r"C:\foo\bar", r"\/", "baz");

    expect_failure("/foo/bar", "/foo/ba", "/");
    expect_failure("/foo/bar", "/fo", "/");
    expect_failure(r"C:\foo\bar", r"C:\foo\ba", r"\/");
    expect_failure(r"C:\foo\bar", r"C:\fo", r"\/");
    expect_failure("C:/foo/bar", r"C:\foo", r"\/");
}

// Port of "TestFormatMessages" from "pkg/api/api_test.go"
#[test]
fn test_format_messages() {
    let check = |name: &str, opts: FormatMessagesOptions, msg: Message, expected: &str| {
        let actual = format_msgs_impl(&[msg], opts);
        assert_eq!(actual[0], expected, "{name}");
    };

    check(
        "Error",
        FormatMessagesOptions { kind: ErrorMessage, ..Default::default() },
        Message { text: "This is a test".into(), ..Default::default() },
        "✘ [ERROR] This is a test\n\n",
    );
    check(
        "Warning",
        FormatMessagesOptions { kind: WarningMessage, ..Default::default() },
        Message { text: "This is a test".into(), ..Default::default() },
        "▲ [WARNING] This is a test\n\n",
    );

    check(
        "Basic location",
        FormatMessagesOptions::default(),
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 5, // 0-based
                length: 3,
                line_text: SharedBytes::from("this.foo();"),
                suggestion: "bar".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:5:\n      100 │ this.foo();\n          │      ~~~\n          ╵      bar\n\n",
    );

    check(
        "Unicode location",
        FormatMessagesOptions { kind: WarningMessage, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 17, // In UTF-8 bytes
                length: 10, // In UTF-8 bytes
                line_text: SharedBytes::from("𝓉𝒽𝒾𝓈.𝒻ℴℴ();"),
                suggestion: "𝒷𝒶𝓇".into(),
                ..Default::default()
            })),
            ..Default::default()
        },
        "▲ [WARNING] This is a test\n\n    some file.js:100:17:\n      100 │ 𝓉𝒽𝒾𝓈.𝒻ℴℴ();\n          │      ~~~\n          ╵      𝒷𝒶𝓇\n\n",
    );

    check(
        "Tab stop rendering",
        FormatMessagesOptions { kind: WarningMessage, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 6,
                length: 4,
                line_text: SharedBytes::from("0\t1\t23\t45\t678"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "▲ [WARNING] This is a test\n\n    some file.js:100:6:\n      100 │ 0 1 23  45  678\n          ╵       ~~~~~~\n\n",
    );

    check(
        "Truncated location tail, zero length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 3,
                length: 0,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:3:\n      100 │ 012345678 abcdefg...\n          ╵    ^\n\n",
    );

    check(
        "Truncated location tail, nonzero length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 3,
                length: 6,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:3:\n      100 │ 012345678 abcdefg...\n          ╵    ~~~~~~\n\n",
    );

    check(
        "Truncated location tail, truncated length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 3,
                length: 100,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:3:\n      100 │ 012345678 abcdefg...\n          ╵    ~~~~~~~~~~~~~~\n\n",
    );

    check(
        "Truncated location head, zero length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 200,
                length: 0,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:200:\n      100 │ ...defghi ABCDEFGHI\n          ╵                    ^\n\n",
    );

    check(
        "Truncated location head, nonzero length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 50,
                length: 200,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:50:\n      100 │ ...cdefghi ABCDEFGHI\n          ╵            ~~~~~~~~~\n\n",
    );

    check(
        "Truncated location head and tail, truncated length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 30,
                length: 30,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:30:\n      100 │ ... 012345678 abc...\n          ╵     ~~~~~~~~~~~~~\n\n",
    );

    check(
        "Truncated location head and tail, non-truncated length",
        FormatMessagesOptions { terminal_width: 32, ..Default::default() },
        Message {
            text: "This is a test".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 30,
                length: 9,
                line_text: SharedBytes::from("012345678 abcdefghi ABCDEFGHI 012345678 abcdefghi ABCDEFGHI"),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] This is a test\n\n    some file.js:100:30:\n      100 │ ...HI 012345678 a...\n          ╵       ~~~~~~~~~\n\n",
    );

    check(
        "Multi-line line text",
        FormatMessagesOptions::default(),
        Message {
            text: "ReferenceError: Cannot access 'foo' before initialization".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 100,
                column: 2,
                line_text: SharedBytes::from(
                    "  foo();\n    at ModuleJob.run (node:internal/modules/esm/module_job:185:25)\n    at async Promise.all (index 0)\n    at async ESMLoader.import (node:internal/modules/esm/loader:281:24)\n    at async loadESM (node:internal/process/esm_loader:88:5)\n    at async handleMainPromise (node:internal/modules/run_main:65:12)",
                ),
                ..Default::default()
            })),
            ..Default::default()
        },
        "✘ [ERROR] ReferenceError: Cannot access 'foo' before initialization\n\n    some file.js:100:2:\n      100 │   foo();\n          ╵   ^\n\n    at ModuleJob.run (node:internal/modules/esm/module_job:185:25)\n    at async Promise.all (index 0)\n    at async ESMLoader.import (node:internal/modules/esm/loader:281:24)\n    at async loadESM (node:internal/process/esm_loader:88:5)\n    at async handleMainPromise (node:internal/modules/run_main:65:12)\n\n",
    );

    check(
        "Note formatting",
        FormatMessagesOptions { terminal_width: 40, ..Default::default() },
        Message {
            text: "Why would you do this?".into(),
            location: Some(Box::new(Location {
                file: "some file.js".into(),
                line: 1,
                column: 10,
                length: 16,
                line_text: SharedBytes::from("let ten = +([+!+[]]+[+[]]);"),
                ..Default::default()
            })),
            notes: vec![
                Note {
                    text: "This is 1:".into(),
                    location: Some(Box::new(Location {
                        file: "some file.js".into(),
                        line: 1,
                        column: 12,
                        length: 7,
                        line_text: SharedBytes::from("let ten = +([+!+[]]+[+[]]);"),
                        suggestion: "'1'".into(),
                        ..Default::default()
                    })),
                },
                Note {
                    text: "This is 0:".into(),
                    location: Some(Box::new(Location {
                        file: "some file.js".into(),
                        line: 1,
                        column: 20,
                        length: 5,
                        line_text: SharedBytes::from("let ten = +([+!+[]]+[+[]]);"),
                        suggestion: "'0'".into(),
                        ..Default::default()
                    })),
                },
                Note {
                    text: "The number 0 is created by +[], where [] is the empty array and + is the unary plus, \
                        used to convert the right side to a numeric value. The number 1 is formed as +!+[], where \
                        the boolean value true is converted into the numeric value 1 by the prepended plus sign."
                        .into(),
                    location: None,
                },
            ],
            ..Default::default()
        },
        "✘ [ERROR] Why would you do this?\n\n    some file.js:1:10:\n      1 │ let ten = +([+!+[]]+[+[]]);\n        ╵           ~~~~~~~~~~~~~~~~\n\n  This is 1:\n\n    some file.js:1:12:\n      1 │ let ten = +([+!+[]]+[+[]]);\n        │             ~~~~~~~\n        ╵             '1'\n\n  This is 0:\n\n    some file.js:1:20:\n      1 │ let ten = +([+!+[]]+[+[]]);\n        │                     ~~~~~\n        ╵                     '0'\n\n  The number 0 is created by +[], where\n  [] is the empty array and + is the\n  unary plus, used to convert the right\n  side to a numeric value. The number 1\n  is formed as +!+[], where the boolean\n  value true is converted into the\n  numeric value 1 by the prepended plus\n  sign.\n\n",
    );
}

#[test]
fn print_summary_empty_is_noop() {
    print_summary(logger::ColorNever, &[], Instant::now());
}

#[test]
fn invalid_utf8_in_metafile_and_format_msgs() {
    // Invalid UTF-8 bytes in JSON metafile don't panic and return empty on syntax error
    assert_eq!(analyze_metafile_impl(&b"\xff\xfe"[..], AnalyzeMetafileOptions::default()), "");
    // Lone surrogate in JSON string becomes U+FFFD in output
    let meta = r#"{"outputs":{"\uD800.js":{"bytes":10,"inputs":{"a.js":{"bytesInOutput":10}}}}}"#;
    let out = analyze_metafile_impl(meta, AnalyzeMetafileOptions::default());
    assert!(out.contains("\u{FFFD}.js"));
    // Invalid UTF-8 in Location.line_text doesn't panic in format_msgs_impl
    let formatted = format_msgs_impl(
        &[Message {
            text: "bad utf8".into(),
            location: Some(Box::new(Location {
                file: "a.js".into(),
                line: 1,
                column: 1,
                length: 1,
                line_text: SharedBytes::from(&b"a\xffb"[..]),
                ..Default::default()
            })),
            ..Default::default()
        }],
        FormatMessagesOptions::default(),
    );
    assert_eq!(formatted.len(), 1);
    assert!(formatted[0].contains("bad utf8"));
}

// Added by the lead: the cases of Go's own test of "path.Clean" (path_test.go), because the
// golden data only gets to this function through "validateAlias", which never passes a rooted path
#[test]
fn go_path_clean_matches_the_go_tests() {
    let cases = [
        // Already clean
        ("", "."),
        ("abc", "abc"),
        ("abc/def", "abc/def"),
        ("a/b/c", "a/b/c"),
        (".", "."),
        ("..", ".."),
        ("../..", "../.."),
        ("../../abc", "../../abc"),
        ("/abc", "/abc"),
        ("/", "/"),
        // Remove trailing slash
        ("abc/", "abc"),
        ("abc/def/", "abc/def"),
        ("a/b/c/", "a/b/c"),
        ("./", "."),
        ("../", ".."),
        ("../../", "../.."),
        ("/abc/", "/abc"),
        // Remove doubled slash
        ("abc//def//ghi", "abc/def/ghi"),
        ("//abc", "/abc"),
        ("///abc", "/abc"),
        ("//abc//", "/abc"),
        ("abc//", "abc"),
        // Remove . elements
        ("abc/./def", "abc/def"),
        ("/./abc/def", "/abc/def"),
        ("abc/.", "abc"),
        // Remove .. elements
        ("abc/def/ghi/../jkl", "abc/def/jkl"),
        ("abc/def/../ghi/../jkl", "abc/jkl"),
        ("abc/def/..", "abc"),
        ("abc/def/../..", "."),
        ("/abc/def/../..", "/"),
        ("abc/def/../../..", ".."),
        ("/abc/def/../../..", "/"),
        ("abc/def/../../../ghi/jkl/../../../mno", "../../mno"),
        // Combinations
        ("abc/./../def", "def"),
        ("abc//./../def", "def"),
        ("abc/../../././../def", "../../def"),
    ];
    for (path, expected) in cases {
        assert_eq!(super::go_path_clean(path), expected, "path.Clean({path:?})");
    }
}
