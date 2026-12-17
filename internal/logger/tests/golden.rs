//! Compares this crate against output captured from the real Go
//! implementation. Regenerate the data with "tools/run_oracle.sh logger".

use std::collections::HashMap;
use std::sync::Arc;

use esbuild_logger as logger;
use logger::{Loc, Msg, MsgData, MsgLocation, PrettyPaths, Range, SharedBytes, Source};

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Fields<'a> {
    fields: std::str::Split<'a, char>,
}

impl<'a> Fields<'a> {
    fn str(&mut self) -> &'a str {
        self.fields.next().expect("missing field")
    }

    fn int(&mut self) -> i64 {
        self.str().parse().unwrap()
    }

    fn flag(&mut self) -> bool {
        self.str() == "1"
    }

    fn bytes(&mut self) -> Vec<u8> {
        unhex(self.str())
    }

    fn text(&mut self) -> String {
        unhex_str(self.str())
    }

    fn end(mut self) {
        assert!(self.fields.next().is_none(), "unexpected extra field");
    }
}

fn msg_kind(value: i64) -> logger::MsgKind {
    match value {
        0 => logger::MsgKind::Error,
        1 => logger::MsgKind::Warning,
        2 => logger::MsgKind::Info,
        3 => logger::MsgKind::Note,
        4 => logger::MsgKind::Debug,
        5 => logger::MsgKind::Verbose,
        _ => panic!("invalid kind"),
    }
}

fn read_data(f: &mut Fields) -> MsgData {
    let mut data = MsgData { text: f.text(), disable_maximum_width: f.flag(), ..Default::default() };
    if f.flag() {
        data.location = Some(Box::new(MsgLocation {
            file: PrettyPaths { abs: f.text(), rel: f.text() },
            line: f.int() as isize,
            column: f.int() as isize,
            length: f.int() as isize,
            line_text: SharedBytes::from(f.bytes()),
            suggestion: f.text(),
            ..Default::default()
        }));
    }
    data
}

fn source(contents: Vec<u8>, abs: &str, rel: &str) -> Source {
    Source {
        contents: SharedBytes::from(contents),
        pretty_paths: PrettyPaths { abs: abs.to_string(), rel: rel.to_string() },
        ..Default::default()
    }
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/logger.tsv");
    let mut counts: HashMap<&str, usize> = HashMap::new();

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let mut f = Fields { fields: line.split('\t') };
        let kind = f.str();
        *counts.entry(kind).or_default() += 1;

        match kind {
            "dirbaseext" => {
                let path = f.text();
                let expected = (f.text(), f.text(), f.text());
                let (dir, base, ext) = logger::platform_independent_path_dir_base_ext(&path);
                assert_eq!(
                    (dir, base, ext),
                    (&expected.0[..], &expected.1[..], &expected.2[..]),
                    "{context}: {path:?}"
                );
            }

            "format" => {
                let log_style = match f.int() {
                    0 => logger::LogStyle::StyleDefault,
                    1 => logger::LogStyle::StyleClang,
                    _ => logger::LogStyle::StyleVisualStudio,
                };
                let info =
                    logger::TerminalInfo { use_color_escapes: f.flag(), width: f.int() as isize, ..Default::default() };
                let options = logger::OutputOptions {
                    log_style,
                    include_source: f.flag(),
                    path_style: if f.int() == 0 { logger::PathStyle::RelPath } else { logger::PathStyle::AbsPath },
                    ..Default::default()
                };
                let mut msg = Msg {
                    kind: msg_kind(f.int()),
                    id: logger::MsgID(f.int() as u8),
                    plugin_name: f.text(),
                    ..Default::default()
                };
                msg.data = read_data(&mut f);
                for _ in 0..f.int() {
                    msg.notes.push(read_data(&mut f));
                }
                let expected = f.bytes();
                let actual = msg.to_bytes(&options, info);
                assert!(
                    actual == expected,
                    "{context}: {msg:#?}\n{options:?}\n{info:?}\n--- expected ---\n{}\n--- actual ---\n{}",
                    String::from_utf8_lossy(&expected),
                    String::from_utf8_lossy(&actual),
                );
            }

            "tracker" => {
                let source = source(f.bytes(), "/a.js", "a.js");
                let mut tracker = logger::make_line_column_tracker(Some(&source));
                let count = f.int();
                let ranges: Vec<Range> =
                    (0..count).map(|_| Range { loc: Loc { start: f.int() as i32 }, len: f.int() as i32 }).collect();
                for r in ranges {
                    let loc = tracker.msg_location_or_nil(r).unwrap();
                    let expected = (f.int() as isize, f.int() as isize, f.int() as isize, f.bytes());
                    assert_eq!(
                        (loc.line, loc.column, loc.length, loc.line_text.to_vec()),
                        expected,
                        "{context}: {:?} at {r:?}",
                        source.contents
                    );
                    assert_eq!(loc.file, source.pretty_paths);
                }
            }

            "srcrange" => {
                let source = source(f.bytes(), "", "");
                let loc = Loc { start: f.int() as i32 };
                let context = format!("{context}: {:?} at {loc:?}", source.contents);
                assert_eq!(source.range_of_string(loc), Range { loc, len: f.int() as i32 }, "{context}");
                assert_eq!(source.range_of_number(loc), Range { loc, len: f.int() as i32 }, "{context}");
                assert_eq!(source.range_of_legacy_octal_escape(loc), Range { loc, len: f.int() as i32 }, "{context}");
                assert_eq!(source.loc_before_whitespace(loc), Loc { start: f.int() as i32 }, "{context}");
                assert_eq!(
                    source.range_of_operator_before(loc, "="),
                    Range { loc: Loc { start: f.int() as i32 }, len: f.int() as i32 },
                    "{context}"
                );
                assert_eq!(
                    source.range_of_operator_after(loc, "=>"),
                    Range { loc: Loc { start: f.int() as i32 }, len: f.int() as i32 },
                    "{context}"
                );
            }

            "comment" => {
                let source = source(f.bytes(), "", "");
                let r = Range { loc: Loc { start: f.int() as i32 }, len: f.int() as i32 };
                let expected = f.bytes();
                assert_eq!(
                    hex(&source.comment_text_without_indent(r)),
                    hex(&expected),
                    "{context}: {:?} at {r:?}",
                    source.contents
                );
            }

            "stringinjs" => {
                let outer = f.bytes();
                let loc = Loc { start: f.int() as i32 };
                let inner = f.bytes();
                let table = logger::generate_string_in_js_table(&outer, loc, &inner);
                let remapped: Vec<String> = (0..=inner.len())
                    .map(|i| logger::remap_string_in_js_loc(&table, Loc { start: i as i32 }).start.to_string())
                    .collect();
                assert_eq!(remapped.join(","), f.str(), "{context}");
            }

            "stringinjslog" => {
                let outer = f.bytes();
                let loc = Loc { start: f.int() as i32 };
                let inner = f.bytes();
                let table = logger::generate_string_in_js_table(&outer, loc, &inner);
                let outer_source = source(outer, "/outer.js", "outer.js");
                let inner_source = source(inner.clone(), "/inner.json", "inner.json");
                let outer_tracker = logger::make_line_column_tracker(Some(&outer_source));
                let mut inner_tracker = logger::make_line_column_tracker(Some(&inner_source));
                let defer_log = logger::new_defer_log(logger::DeferLogKind::DeferLogAll, None);
                let log = logger::new_string_in_js_log(defer_log.clone(), outer_tracker, table);

                // The lengths were random in the oracle, so recover them from the expected output
                let expected = f.str();
                let lengths: Vec<i32> = expected
                    .split(',')
                    .filter(|part| !part.is_empty())
                    .map(|part| part.split(':').nth(3).unwrap().parse().unwrap())
                    .collect();
                assert_eq!(lengths.len(), inner.len(), "{context}");
                for (i, &len) in lengths.iter().enumerate() {
                    // A remapped length of zero can only have come from a length of zero
                    let len = if len == 0 { 0 } else { 1 };
                    log.add_error(Some(&mut inner_tracker), Range { loc: Loc { start: i as i32 }, len }, "x");
                }
                let locs: Vec<String> = defer_log
                    .peek()
                    .iter()
                    .map(|msg| {
                        let loc = msg.data.location.as_ref().unwrap();
                        format!("{}:{}:{}:{}:{}", loc.file.rel, loc.line, loc.column, loc.length, hex(&loc.line_text))
                    })
                    .collect();
                assert_eq!(locs.join(","), expected, "{context}");
            }

            "sort" => {
                let log = logger::new_defer_log(logger::DeferLogKind::DeferLogAll, None);
                for j in 0..f.int() {
                    let mut msg = Msg {
                        kind: msg_kind(f.int()),
                        data: MsgData { text: f.text(), user_detail: Some(Arc::new(j)), ..Default::default() },
                        ..Default::default()
                    };
                    if f.flag() {
                        msg.data.location = Some(Box::new(MsgLocation {
                            file: PrettyPaths { abs: f.text(), rel: f.text() },
                            line: f.int() as isize,
                            column: f.int() as isize,
                            ..Default::default()
                        }));
                    }
                    log.add_msg(msg);
                }
                let order: Vec<String> = log
                    .done()
                    .iter()
                    .map(|msg| msg.data.user_detail.as_ref().unwrap().downcast_ref::<i64>().unwrap().to_string())
                    .collect();
                assert_eq!(order.join(","), f.str(), "{context}");
            }

            "msgid" => {
                let id = logger::MsgID(f.int() as u8);
                let name = f.text();
                assert_eq!(logger::msg_id_to_string(id), name, "{context}");
                assert_eq!(logger::string_to_maximum_msg_id(&name).0 as i64, f.int(), "{context}");
            }

            "args" => {
                let joined = f.text();
                let args: Vec<String> =
                    if joined.is_empty() { Vec::new() } else { joined.split('\0').map(String::from).collect() };
                let options = logger::output_options_for_args(&args);
                assert_eq!(options.include_source, f.flag(), "{context}");
                assert_eq!(options.color as i64, f.int(), "{context}: {args:?}");
                assert_eq!(options.log_level as i64, f.int(), "{context}: {args:?}");
                assert_eq!(options.log_style as i64, f.int(), "{context}: {args:?}");
            }

            "attrs" => {
                let mut attrs = HashMap::new();
                for _ in 0..f.int() {
                    attrs.insert(f.text(), f.text());
                }
                let decoded: Vec<String> = logger::encode_import_attributes(&attrs)
                    .decode_into_array()
                    .iter()
                    .map(|attr| format!("{}={}", hex(attr.key.as_bytes()), hex(attr.value.as_bytes())))
                    .collect();
                assert_eq!(decoded.join(","), f.str(), "{context}");
                assert_eq!(logger::encode_import_attributes(&attrs).decode_into_map(), attrs, "{context}");
            }

            // These write to stderr and are checked by "tests/stderr.rs" instead
            "stderrlog" | "summary" => continue,

            _ => panic!("{context}: unknown kind {kind:?}"),
        }

        f.end();
    }

    // Make sure the data wasn't accidentally truncated
    for (kind, minimum) in [
        ("dirbaseext", 400),
        ("format", 2500),
        ("tracker", 600),
        ("srcrange", 1500),
        ("comment", 1000),
        ("stringinjs", 8),
        ("stringinjslog", 8),
        ("sort", 300),
        ("msgid", 72),
        ("args", 14),
        ("attrs", 50),
    ] {
        assert!(counts.get(kind).copied().unwrap_or(0) >= minimum, "not enough {kind:?} cases");
    }
}
