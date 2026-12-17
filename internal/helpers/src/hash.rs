use go_std::utf8;

/// From: http://boost.sourceforge.net/doc/html/boost/hash_combine.html
#[inline]
pub fn hash_combine(seed: u32, hash: u32) -> u32 {
    seed ^ (hash.wrapping_add(0x9e3779b9).wrapping_add(seed << 6).wrapping_add(seed >> 2))
}

/// This hashes code points the way Go's "for range" over a string does, so
/// it accepts text that isn't valid UTF-8.
pub fn hash_combine_string(seed: u32, text: impl AsRef<[u8]>) -> u32 {
    let text = text.as_ref();
    let mut seed = hash_combine(seed, text.len() as u32);
    for (_, c) in utf8::runes(text) {
        seed = hash_combine(seed, c as u32);
    }
    seed
}
