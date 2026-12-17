//! Integration checks for the linker golden fixture and end-to-end bundler + linker pipeline.

use std::sync::Arc;

const GOLDEN: &str = include_str!("golden/linker.tsv");

#[test]
fn graph_pass_fixture_complete() {
    assert!(GOLDEN.lines().count() >= 2_900);
    assert!(GOLDEN.len() < 3_000_000);
}

#[test]
fn end_to_end_bundle_js_and_css() {
    let mock = fs::mock_fs(
        [
            (
                &b"/src/entry.ts"[..],
                &b"import { add } from './math';\nimport './style.css';\nexport const result: number = add(20, 22);\nconsole.log(result);\n"[..],
            ),
            (
                &b"/src/math.ts"[..],
                &b"export function add(a: number, b: number): number { return a + b; }\nexport function unused(): number { return 999; }\n"[..],
            ),
            (&b"/src/style.css"[..], &b"body { color: #ff0000; }\n"[..]),
        ],
        fs::MockUnix,
        b"/",
    );
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let caches = Arc::new(cache::make_cache_set());
    let mut timer = helpers::Timer::default();
    let options = config::Options {
        mode: config::ModeBundle,
        output_format: config::FormatESModule,
        tree_shaking: true,
        abs_output_dir: "/out".into(),
        extension_order: vec![".ts".into(), ".js".into(), ".css".into()],
        ..Default::default()
    };
    let entry_points = [bundler::EntryPoint {
        input_path: b"/src/entry.ts".to_vec(),
        output_path: Vec::new(),
        input_path_in_file_namespace: true,
    }];
    let bundle = bundler::scan_bundle(config::BuildCall, log.clone(), mock, caches, &entry_points, options, &mut timer);
    let (outputs, _metafile) = bundle.compile(log.clone(), &mut timer, None, &mut esbuild_linker::link_bundle);
    let msgs = log.done();
    assert!(msgs.is_empty(), "unexpected diagnostics: {msgs:?}");
    assert_eq!(
        outputs.len(),
        2,
        "expected JS + CSS outputs, got {:?}",
        outputs.iter().map(|o| String::from_utf8_lossy(&o.abs_path).into_owned()).collect::<Vec<_>>()
    );
    let js = outputs.iter().find(|o| o.abs_path == b"/out/entry.js").expect("entry.js");
    let css = outputs.iter().find(|o| o.abs_path == b"/out/entry.css").expect("entry.css");
    let js_text = std::str::from_utf8(&js.contents).unwrap();
    let css_text = std::str::from_utf8(&css.contents).unwrap();
    assert!(js_text.contains("function add(a, b)"), "got:\n{js_text}");
    assert!(!js_text.contains("unused"), "tree shaking should drop unused:\n{js_text}");
    assert!(js_text.contains("console.log(result)"), "got:\n{js_text}");
    assert!(css_text.contains("color: #ff0000"), "got:\n{css_text}");
}
