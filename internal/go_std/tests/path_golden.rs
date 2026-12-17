//! Compares go_std::path against Go's standard library "path" package.
//! Regenerate the data with:
//!
//!   tools/run_oracle.sh go_std

use esbuild_go_std::path;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn path_matches_go() {
    let golden = include_str!("golden/go_std.tsv");
    let mut single_cases = 0;
    let mut join_cases = 0;
    for line in golden.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[0] {
            "path" => {
                assert_eq!(fields.len(), 9);
                let input = unhex(fields[1]);
                let clean = unhex(fields[2]);
                let dir = unhex(fields[3]);
                let base = unhex(fields[4]);
                let ext = unhex(fields[5]);
                let split_dir = unhex(fields[6]);
                let split_file = unhex(fields[7]);
                let is_abs: bool = fields[8].parse().unwrap();

                assert_eq!(path::clean(&input).as_ref(), clean.as_slice(), "clean({input:x?})");
                assert_eq!(path::dir(&input).as_ref(), dir.as_slice(), "dir({input:x?})");
                assert_eq!(path::base(&input), base.as_slice(), "base({input:x?})");
                assert_eq!(path::ext(&input), ext.as_slice(), "ext({input:x?})");
                assert_eq!(path::split(&input), (split_dir.as_slice(), split_file.as_slice()), "split({input:x?})");
                assert_eq!(path::is_abs(&input), is_abs, "is_abs({input:x?})");

                if let Ok(s) = std::str::from_utf8(&input) {
                    assert_eq!(path::clean_str(s).as_bytes(), clean.as_slice(), "clean_str({s:?})");
                    assert_eq!(path::dir_str(s).as_bytes(), dir.as_slice(), "dir_str({s:?})");
                    assert_eq!(path::base_str(s).as_bytes(), base.as_slice(), "base_str({s:?})");
                    assert_eq!(path::ext_str(s).as_bytes(), ext.as_slice(), "ext_str({s:?})");
                    let (sd, sf) = path::split_str(s);
                    assert_eq!((sd.as_bytes(), sf.as_bytes()), (split_dir.as_slice(), split_file.as_slice()));
                    assert_eq!(path::is_abs_str(s), is_abs);
                }
                single_cases += 1;
            }
            "pathj" => {
                assert_eq!(fields.len(), 4);
                let count: usize = fields[1].parse().unwrap();
                let elems: Vec<Vec<u8>> =
                    if count == 0 { Vec::new() } else { fields[2].split(',').map(unhex).collect() };
                assert_eq!(elems.len(), count);
                let expected = unhex(fields[3]);
                assert_eq!(path::join(&elems), expected, "join({elems:x?})");
                if elems.iter().all(|e| std::str::from_utf8(e).is_ok()) {
                    let strs: Vec<&str> = elems.iter().map(|e| std::str::from_utf8(e).unwrap()).collect();
                    assert_eq!(path::join_str(&strs).as_bytes(), expected.as_slice(), "join_str({strs:?})");
                }
                join_cases += 1;
            }
            _ => {}
        }
    }
    assert!(single_cases >= 3000, "expected >= 3000 path cases, got {single_cases}");
    assert!(join_cases >= 1500, "expected >= 1500 join cases, got {join_cases}");
}
