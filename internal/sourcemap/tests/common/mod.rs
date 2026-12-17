// Shared between private implementation tests and public API tests.
pub fn cases(kind: &str) -> impl Iterator<Item = (usize, Vec<&'static str>)> + '_ {
    let mut rows = include_str!("../golden/sourcemap.tsv")
        .lines()
        .enumerate()
        .filter_map(move |(i, line)| {
            let (tag, data) = line.split_once('\t').unwrap();
            (tag == kind).then(|| (i + 1, data.split('\t').collect()))
        })
        .peekable();
    assert!(rows.peek().is_some(), "no Go cases for {kind}");
    rows
}

pub fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}
