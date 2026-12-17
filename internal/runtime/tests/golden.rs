//! Compare every combination used by runtime.Source and every pair of named features.
mod common;

use std::collections::HashSet;

use compat::{JSFeature, CONST_AND_LET, FOR_OF, OBJECT_ACCESSORS, OBJECT_EXTENSIONS};

#[test]
fn matches_go() {
    let sources = common::sources();
    let mut masks = HashSet::new();
    for line in common::GOLDEN.lines().filter(|s| s.starts_with("mask\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let mask = JSFeature(u64::from_str_radix(f[1], 16).unwrap());
        common::check_source(mask, &sources[f[2].parse::<usize>().unwrap()], line);
        masks.insert(mask);
    }
    let flags = [FOR_OF, CONST_AND_LET, OBJECT_EXTENSIONS, OBJECT_ACCESSORS];
    for bits in 0..1 << flags.len() {
        let mut mask = JSFeature(0);
        for (i, flag) in flags.iter().enumerate() {
            if bits & (1 << i) != 0 {
                mask |= *flag;
            }
        }
        assert!(masks.contains(&mask), "missing combination {mask:?}");
    }
    assert!(masks.len() >= 1830);
}
