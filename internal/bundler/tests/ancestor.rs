//! Replay byte paths and output path provenance from the Go mock file systems.
use esbuild_bundler::lowest_common_ancestor_directory;

fn decode(s: &str) -> Vec<u8> {
    assert_eq!(s.len() % 2, 0);
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn lowest_common_ancestor_directory_against_go() {
    let mocks = [fs::MockKind::MockUnix, fs::MockKind::MockWindows]
        .map(|kind| fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), kind, b""));
    let mut counts = [0; 2];
    for (index, line) in include_str!("golden/bundler.tsv").lines().enumerate() {
        let Some(data) = line.strip_prefix("ancestor\t") else { continue };
        let mut fields = data.split('\t');
        let kind = fields.next().unwrap().parse::<usize>().unwrap();
        let expected = decode(fields.next().unwrap());
        let entries = fields
            .map(|field| {
                let (generated, path) = field.split_once(':').unwrap();
                graph::EntryPoint {
                    output_path: decode(path),
                    output_path_was_auto_generated: generated.parse().unwrap(),
                    ..Default::default()
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(
            lowest_common_ancestor_directory(mocks[kind].as_ref(), &entries),
            expected,
            "line {} {line}",
            index + 1
        );
        counts[kind] += 1;
    }
    assert!(counts.iter().all(|&n| n >= 1000), "{counts:?}");
}

#[test]
fn data_url_display_paths_against_go() {
    use esbuild_bundler::{scan_bundle, EntryPoint};
    use std::sync::Arc;

    let mock = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockKind::MockUnix, b"/src");
    let mut count = 0;
    for (index, line) in include_str!("golden/bundler.tsv").lines().enumerate() {
        let Some(data) = line.strip_prefix("ancestor-dataurl\t") else { continue };
        let mut fields = data.split('\t');
        let input_path = decode(fields.next().unwrap());
        let log = logger::new_defer_log(logger::DeferLogAll, None);
        let bundle = scan_bundle(
            config::BuildCall,
            log.clone(),
            mock.clone(),
            Arc::new(cache::make_cache_set()),
            &[EntryPoint { input_path, ..Default::default() }],
            config::Options { mode: config::ModeBundle, abs_output_dir: "/out".into(), ..Default::default() },
            &mut helpers::Timer::default(),
        );
        assert!(!log.has_errors(), "line {} {:?}", index + 1, log.done());
        assert_eq!(bundle.entry_points.len(), 1);
        let meta = &bundle.entry_points[0];
        let source = &bundle.files[meta.source_index as usize].input_file.source;
        assert_eq!(meta.source_index, fields.next().unwrap().parse::<u32>().unwrap());
        assert_eq!(meta.output_path, decode(fields.next().unwrap()), "line {}", index + 1);
        assert_eq!(source.pretty_paths.abs.as_bytes(), decode(fields.next().unwrap()), "line {}", index + 1);
        assert_eq!(source.pretty_paths.rel.as_bytes(), decode(fields.next().unwrap()), "line {}", index + 1);
        count += 1;
    }
    assert_eq!(count, 35);
}
