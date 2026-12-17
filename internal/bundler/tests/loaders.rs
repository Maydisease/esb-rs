//! Public helper results from tools/oracle/bundler/loaders_test.go.
//! parse_file.rs also replays the private parseFile calls in the same table.
use esbuild_bundler::{guess_mime_type, is_ascii_only, resolve_failure_error_text_suggestion_notes};
use std::sync::Arc;

const GOLDEN: &str = include_str!("golden/bundler.tsv");

fn bytes(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn loader_helpers_against_go() {
    let mut count = 0;
    for line in GOLDEN.lines().filter(|line| line.starts_with("loader-")) {
        let p: Vec<_> = line.split('\t').collect();
        match p[0] {
            "loader-ascii" => assert_eq!(is_ascii_only(&bytes(p[1])), p[2] == "true", "{line}"),
            "loader-mime" => assert_eq!(guess_mime_type(p[1], &bytes(p[2])), p[3], "{line}"),
            "loader-file" | "loader-resolve" | "loader-canonical" => continue,
            _ => panic!("unknown loader row: {line}"),
        }
        count += 1;
    }
    assert!(count >= 374);
}

#[test]
fn resolve_failures_against_go() {
    let mock = fs::mock_fs([("/p/local.js", "")], fs::MockKind::MockUnix, b"/p");
    let mut opts = config::Options { extension_order: vec![".js".into()], ..Default::default() };
    let res = resolver::new_resolver(
        config::BuildCall,
        mock.clone(),
        logger::new_defer_log(logger::DeferLogAll, None),
        Arc::new(cache::make_cache_set()),
        &mut opts,
    );
    let mut count = 0;
    for line in GOLDEN.lines().filter(|line| line.starts_with("loader-resolve\t")) {
        let p: Vec<_> = line.split('\t').collect();
        let kind = match p[2] {
            "1" => ast::ImportStmt,
            "2" => ast::ImportRequire,
            "3" => ast::ImportDynamic,
            _ => panic!("{line}"),
        };
        let mut platform = config::PlatformBrowser;
        let mut dir = b"/p".as_slice();
        let mut alias = b"".as_slice();
        let mut plugin = "";
        let mut origin = logger::PrettyPaths { abs: "/p/in.js".into(), rel: "in.js".into() };
        match p[3] {
            "node" => platform = config::PlatformNode,
            "alias" => alias = b"local",
            "plugin" | "plugin-rel" | "plugin-no-file" => {
                plugin = "test";
                if p[3] != "plugin-rel" {
                    dir = b"";
                }
                if p[3] == "plugin-no-file" {
                    origin = Default::default();
                }
            }
            "normal" => {}
            _ => panic!("{line}"),
        }
        let (text, suggestion, notes) = resolve_failure_error_text_suggestion_notes(
            &res,
            &bytes(p[1]),
            kind,
            plugin,
            mock.as_ref(),
            dir,
            platform,
            &origin,
            alias,
            logger::RelPath,
        );
        assert_eq!(text.as_bytes(), bytes(p[4]), "{line}");
        assert_eq!(suggestion.as_bytes(), bytes(p[5]), "{line}");
        assert_eq!(notes.len(), p.len() - 6, "{line}");
        for (note, expected) in notes.iter().zip(&p[6..]) {
            assert_eq!(note.text.as_bytes(), bytes(expected), "{line}");
        }
        count += 1;
    }
    assert!(count >= 180);
}
