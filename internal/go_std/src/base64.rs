//! Port of Go's "base64.StdEncoding.EncodeToString".

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 with "=" padding.
pub fn std_encode_to_string(src: &[u8]) -> String {
    let mut dst = Vec::with_capacity(src.len().div_ceil(3) * 4);
    let mut chunks = src.chunks_exact(3);
    for chunk in &mut chunks {
        let val = (chunk[0] as u32) << 16 | (chunk[1] as u32) << 8 | chunk[2] as u32;
        dst.extend_from_slice(&[
            ALPHABET[(val >> 18 & 0x3F) as usize],
            ALPHABET[(val >> 12 & 0x3F) as usize],
            ALPHABET[(val >> 6 & 0x3F) as usize],
            ALPHABET[(val & 0x3F) as usize],
        ]);
    }
    match *chunks.remainder() {
        [a] => {
            let val = (a as u32) << 16;
            dst.extend_from_slice(&[
                ALPHABET[(val >> 18 & 0x3F) as usize],
                ALPHABET[(val >> 12 & 0x3F) as usize],
                b'=',
                b'=',
            ]);
        }
        [a, b] => {
            let val = (a as u32) << 16 | (b as u32) << 8;
            dst.extend_from_slice(&[
                ALPHABET[(val >> 18 & 0x3F) as usize],
                ALPHABET[(val >> 12 & 0x3F) as usize],
                ALPHABET[(val >> 6 & 0x3F) as usize],
                b'=',
            ]);
        }
        _ => {}
    }
    // The alphabet and padding are ASCII.
    String::from_utf8(dst).expect("base64 output is ASCII")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4648_vectors() {
        let cases = [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ];
        for (input, expected) in cases {
            assert_eq!(std_encode_to_string(input.as_bytes()), expected);
        }
        assert_eq!(std_encode_to_string(&[0xFB, 0xFF, 0xFE]), "+//+");
    }
}
