// Copyright 2011 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Port of Go 1.26.1's encoding/base32.StdEncoding.EncodeToString.

// The standard base32 encoding, as defined in RFC 4648.
const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const STD_PADDING: u8 = b'=';

// Encode writes the base32 encoding of src into dst. The encoding pads the
// output to a multiple of 8 bytes, so it is not appropriate for use on
// individual blocks of a large data stream.
fn encode(dst: &mut [u8], src: &[u8]) {
    if src.is_empty() {
        return;
    }
    // Note: The alphabet is constant here, so Go's nil check isn't needed.
    let (mut di, mut si) = (0, 0);
    let n = (src.len() / 5) * 5;
    while si < n {
        // Combining two 32 bit loads allows the same code to be used
        // for 32 and 64 bit platforms.
        let hi = u32::from_be_bytes([src[si], src[si + 1], src[si + 2], src[si + 3]]);
        let lo = (hi << 8) | u32::from(src[si + 4]);

        dst[di] = ALPHABET[((hi >> 27) & 0x1F) as usize];
        dst[di + 1] = ALPHABET[((hi >> 22) & 0x1F) as usize];
        dst[di + 2] = ALPHABET[((hi >> 17) & 0x1F) as usize];
        dst[di + 3] = ALPHABET[((hi >> 12) & 0x1F) as usize];
        dst[di + 4] = ALPHABET[((hi >> 7) & 0x1F) as usize];
        dst[di + 5] = ALPHABET[((hi >> 2) & 0x1F) as usize];
        dst[di + 6] = ALPHABET[((lo >> 5) & 0x1F) as usize];
        dst[di + 7] = ALPHABET[(lo & 0x1F) as usize];

        si += 5;
        di += 8;
    }

    // Add the remaining small block.
    let remain = src.len() - si;
    if remain == 0 {
        return;
    }

    // Encode the remaining bytes in reverse order.
    // Note: The consecutive conditions implement Go's switch with fallthrough.
    let mut val = 0_u32;
    if remain == 4 {
        val |= u32::from(src[si + 3]);
        dst[di + 6] = ALPHABET[((val << 3) & 0x1F) as usize];
        dst[di + 5] = ALPHABET[((val >> 2) & 0x1F) as usize];
    }
    if remain >= 3 {
        val |= u32::from(src[si + 2]) << 8;
        dst[di + 4] = ALPHABET[((val >> 7) & 0x1F) as usize];
    }
    if remain >= 2 {
        val |= u32::from(src[si + 1]) << 16;
        dst[di + 3] = ALPHABET[((val >> 12) & 0x1F) as usize];
        dst[di + 2] = ALPHABET[((val >> 17) & 0x1F) as usize];
    }
    val |= u32::from(src[si]) << 24;
    dst[di + 1] = ALPHABET[((val >> 22) & 0x1F) as usize];
    dst[di] = ALPHABET[((val >> 27) & 0x1F) as usize];

    // Pad the final quantum.
    let n_pad = (remain * 8 / 5) + 1;
    dst[di + n_pad..di + 8].fill(STD_PADDING);
}

/// Returns the standard base32 encoding of src with "=" padding.
pub fn std_encode_to_string(src: &[u8]) -> String {
    let mut buf = vec![0; src.len().div_ceil(5) * 8];
    encode(&mut buf, src);
    String::from_utf8(buf).expect("base32 output is ASCII")
}
