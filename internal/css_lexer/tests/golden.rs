//! Compares this crate against output captured from the real Go
//! implementation. Regenerate the data with "tools/run_oracle.sh css_lexer".

use std::collections::HashMap;

use esbuild_css_lexer as css_lexer;
use logger::{Loc, PrettyPaths, SharedBytes, Source};

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/css_lexer.tsv");
    let mut counts: HashMap<&str, usize> = HashMap::new();

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        *counts.entry(f[0]).or_default() += 1;

        match f[0] {
            "tokenize" => {
                let contents = unhex(f[1]);
                let options = css_lexer::Options { record_all_comments: f[2] == "1" };
                let log = logger::new_defer_log(logger::DeferLogAll, None);
                let source = Source {
                    contents: SharedBytes::from(&contents[..]),
                    pretty_paths: PrettyPaths { abs: "/a.css".to_string(), rel: "a.css".to_string() },
                    ..Default::default()
                };
                let result = css_lexer::tokenize(&log, &source, options);
                let context = format!("{context}: {:?}", String::from_utf8_lossy(&contents));

                let tokens: Vec<String> = result
                    .tokens
                    .iter()
                    .map(|t| {
                        format!(
                            "{}:{}:{}:{}:{}:{}:{}",
                            t.kind as u8,
                            t.range.loc.start,
                            t.range.len,
                            t.unit_offset,
                            t.flags.0,
                            hex(&t.decoded_text(&contents)),
                            hex(t.kind.string().as_bytes())
                        )
                    })
                    .collect();
                assert_eq!(tokens.join(","), f[3], "{context}");

                let comments: Vec<String> =
                    result.all_comments.iter().map(|c| format!("{}:{}", c.loc.start, c.len)).collect();
                assert_eq!(comments.join(","), f[4], "{context}");

                let legal: Vec<String> = result
                    .legal_comments
                    .iter()
                    .map(|c| format!("{}:{}:{}", c.loc.start, c.token_index_after, hex(&c.text)))
                    .collect();
                assert_eq!(legal.join(","), f[5], "{context}");

                // The source map URL is a string here, so invalid UTF-8 in it is replaced
                let expected: Vec<&str> = f[6].split(':').collect();
                let expected_text = String::from_utf8_lossy(&unhex(expected[2])).into_owned();
                let comment = &result.source_map_comment;
                assert_eq!(
                    (comment.range.loc.start.to_string(), comment.range.len.to_string(), comment.text.clone()),
                    (expected[0].to_string(), expected[1].to_string(), expected_text),
                    "{context}"
                );

                assert_eq!(result.approximate_line_count.to_string(), f[7], "{context}");

                let mut msgs: Vec<u8> = Vec::new();
                for msg in log.done() {
                    msgs.extend_from_slice(format!("[{}:{}]", msg.kind as u8, msg.id.0).as_bytes());
                    msgs.extend_from_slice(&msg.to_bytes(
                        &logger::OutputOptions { include_source: true, ..Default::default() },
                        logger::TerminalInfo::default(),
                    ));
                }
                let expected = unhex(f[8]);
                assert!(
                    msgs == expected,
                    "{context}\n--- expected ---\n{}\n--- actual ---\n{}",
                    String::from_utf8_lossy(&expected),
                    String::from_utf8_lossy(&msgs)
                );
            }

            "ident" => {
                let contents = unhex(f[1]);
                let loc = Loc { start: f[2].parse().unwrap() };
                let source = Source { contents: SharedBytes::from(&contents[..]), ..Default::default() };
                assert_eq!(css_lexer::range_of_identifier(&source, loc).len.to_string(), f[3], "{context}");
                assert_eq!(
                    css_lexer::would_start_identifier_without_escapes(&contents[loc.start as usize..]),
                    f[4] == "1",
                    "{context}"
                );
            }

            "name" => {
                let c = char::from_u32(f[1].parse().unwrap()).unwrap();
                assert_eq!(css_lexer::is_name_start(c).to_string(), f[2], "{context}");
                assert_eq!(css_lexer::is_name_continue(c).to_string(), f[3], "{context}");
            }

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    for (kind, minimum) in [("tokenize", 6000), ("ident", 2000), ("name", 256)] {
        assert!(counts.get(kind).copied().unwrap_or(0) >= minimum, "not enough {kind:?} cases");
    }
}

#[test]
fn range_of_identifier_at_end_of_file_terminates() {
    // The Go code loops forever on these. That's the one deliberate difference.
    for (contents, expected) in [("abc", 3), ("a\\", 1), ("a\\41", 4), ("", 0)] {
        let source = Source { contents: SharedBytes::from(contents), ..Default::default() };
        assert_eq!(css_lexer::range_of_identifier(&source, Loc { start: 0 }).len, expected, "{contents:?}");
    }
}
