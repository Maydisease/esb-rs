//! Compare with the Go implementation. Regenerate with tools/run_oracle.sh xxhash.

use esbuild_xxhash as xxhash;

const GOLDEN: &str = include_str!("golden/xxhash.tsv");

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn hash(text: &str) -> u64 {
    u64::from_str_radix(text, 16).unwrap()
}

fn xorshift32(x: &mut u32) -> u32 {
    *x ^= *x << 13;
    *x ^= *x >> 17;
    *x ^= *x << 5;
    *x
}

#[test]
fn hash_and_reset() {
    let d = xxhash::new();
    assert_eq!(GOLDEN.lines().next().unwrap(), format!("size\t{}\t{}", d.size(), d.block_size()));
    let mut lengths = [false; 301];
    let mut large = 0;
    for line in GOLDEN.lines().filter(|s| s.starts_with("hash\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let n: usize = f[1].parse().unwrap();
        let mut r = f[2].parse().unwrap();
        let context = format!("length {n}, seed {r}");
        if n < lengths.len() {
            lengths[n] = true;
        } else if n >= 1 << 20 {
            large += 1;
        }
        let b: Vec<_> = (0..n).map(|_| xorshift32(&mut r) as u8).collect();
        assert_eq!(xxhash::sum64(&b), hash(f[3]), "one shot: {context}");
        let mut d = xxhash::new();
        assert_eq!(d.write(&b), n);
        assert_eq!(d.sum64(), hash(f[4]), "one write: {context}");
        assert_eq!(d.marshal_binary(), unhex(f[8]), "state: {context}");

        d.reset();
        assert_eq!(d.sum64(), hash(f[5]), "reset: {context}");
        assert_eq!(d.write(&[]), 0);
        let mut rest = &b[..];
        while !rest.is_empty() {
            let size = (xorshift32(&mut r) as usize % 47 + 1).min(rest.len());
            assert_eq!(d.write(&rest[..size]), size);
            rest = &rest[size..];
        }
        assert_eq!(d.write(&[]), 0);
        assert_eq!(d.sum64(), hash(f[6]), "chunked: {context}");
        assert_eq!(d.sum(vec![0xff, 0, 1]), unhex(f[7]), "append: {context}");
        assert_eq!(d.marshal_binary(), unhex(f[8]), "chunked state: {context}");

        let mut zero = xxhash::Digest::default();
        assert_eq!(zero.write(&b), n);
        assert_eq!(zero.sum64(), hash(f[9]), "zero value: {context}");
    }
    assert!(lengths.iter().all(|seen| *seen) && large >= 2);
}

#[test]
fn restore_and_continue() {
    let mut counts = [0; 2];
    for line in GOLDEN.lines().filter(|s| s.starts_with("restore\t")) {
        let f: Vec<_> = line.split('\t').collect();
        let mut d = xxhash::new();
        d.write(b"existing digest");
        let result = d.unmarshal_binary(&unhex(f[1]));
        counts[result.is_ok() as usize] += 1;
        assert_eq!(result, if f[2].is_empty() { Ok(()) } else { Err(f[2]) }, "{line}");
        assert_eq!(d.sum64(), hash(f[3]), "{line}");
        assert_eq!(d.marshal_binary(), unhex(f[4]), "{line}");
        d.write(b"a suffix long enough to cross a block boundary");
        assert_eq!(d.sum64(), hash(f[5]), "{line}");
        assert_eq!(d.marshal_binary(), unhex(f[6]), "{line}");
    }
    assert!(counts[0] >= 81 && counts[1] >= 128);
}
