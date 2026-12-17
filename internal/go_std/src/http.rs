// Copyright 2011 The Go Authors. All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Port of Go 1.26.1's net/http/sniff.go.

// The algorithm uses at most SNIFF_LEN bytes to make its decision.
const SNIFF_LEN: usize = 512;

/// Implements the algorithm described at <https://mimesniff.spec.whatwg.org/>
/// to determine the Content-Type of the given data. It considers at most the
/// first 512 bytes of data. This always returns a valid MIME type. If it cannot
/// determine a more specific one, it returns "application/octet-stream".
pub fn detect_content_type(data: &[u8]) -> &'static str {
    let data = &data[..data.len().min(SNIFF_LEN)];

    // Index of the first non-whitespace byte in data.
    let mut first_non_ws = 0;
    while first_non_ws < data.len() && is_ws(data[first_non_ws]) {
        first_non_ws += 1;
    }

    for sig in SNIFF_SIGNATURES {
        let ct = sig.matches(data, first_non_ws);
        if !ct.is_empty() {
            return ct;
        }
    }

    "application/octet-stream" // fallback
}

// Reports whether the provided byte is a whitespace byte (0xWS)
// as defined in https://mimesniff.spec.whatwg.org/#terminology.
fn is_ws(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')
}

// Reports whether the provided byte is a tag-terminating byte (0xTT)
// as defined in https://mimesniff.spec.whatwg.org/#terminology.
fn is_tt(b: u8) -> bool {
    matches!(b, b' ' | b'>')
}

// Note: Go's sniffSig interface has a closed set of implementations.
enum SniffSig {
    Exact(&'static [u8], &'static str),
    Masked { mask: &'static [u8], pat: &'static [u8], skip_ws: bool, ct: &'static str },
    Html(&'static [u8]),
    Mp4,
    Text,
}

use SniffSig::*;

impl SniffSig {
    // Returns the MIME type of the data, or "" if unknown.
    fn matches(&self, data: &[u8], first_non_ws: usize) -> &'static str {
        match *self {
            Exact(sig, ct) => exact_sig(data, sig, ct),
            Masked { mask, pat, skip_ws, ct } => {
                let data = if skip_ws { &data[first_non_ws..] } else { data };
                masked_sig(data, mask, pat, ct)
            }
            Html(h) => html_sig(&data[first_non_ws..], h),
            Mp4 => mp4_sig(data),
            Text => text_sig(&data[first_non_ws..]),
        }
    }
}

// Data matching the table in section 6.
static SNIFF_SIGNATURES: &[SniffSig] = &[
    Html(b"<!DOCTYPE HTML"),
    Html(b"<HTML"),
    Html(b"<HEAD"),
    Html(b"<SCRIPT"),
    Html(b"<IFRAME"),
    Html(b"<H1"),
    Html(b"<DIV"),
    Html(b"<FONT"),
    Html(b"<TABLE"),
    Html(b"<A"),
    Html(b"<STYLE"),
    Html(b"<TITLE"),
    Html(b"<B"),
    Html(b"<BODY"),
    Html(b"<BR"),
    Html(b"<P"),
    Html(b"<!--"),
    Masked { mask: b"\xFF\xFF\xFF\xFF\xFF", pat: b"<?xml", skip_ws: true, ct: "text/xml; charset=utf-8" },
    Exact(b"%PDF-", "application/pdf"),
    Exact(b"%!PS-Adobe-", "application/postscript"),
    // UTF BOMs.
    Masked { mask: b"\xFF\xFF\0\0", pat: b"\xFE\xFF\0\0", skip_ws: false, ct: "text/plain; charset=utf-16be" },
    Masked { mask: b"\xFF\xFF\0\0", pat: b"\xFF\xFE\0\0", skip_ws: false, ct: "text/plain; charset=utf-16le" },
    Masked { mask: b"\xFF\xFF\xFF\0", pat: b"\xEF\xBB\xBF\0", skip_ws: false, ct: "text/plain; charset=utf-8" },
    // Image types
    // For posterity, we originally returned "image/vnd.microsoft.icon" from
    // https://tools.ietf.org/html/draft-ietf-websec-mime-sniff-03#section-7
    // https://codereview.appspot.com/4746042
    // but that has since been replaced with "image/x-icon" in Section 6.2
    // of https://mimesniff.spec.whatwg.org/#matching-an-image-type-pattern
    Exact(b"\x00\x00\x01\x00", "image/x-icon"),
    Exact(b"\x00\x00\x02\x00", "image/x-icon"),
    Exact(b"BM", "image/bmp"),
    Exact(b"GIF87a", "image/gif"),
    Exact(b"GIF89a", "image/gif"),
    Masked {
        mask: b"\xFF\xFF\xFF\xFF\0\0\0\0\xFF\xFF\xFF\xFF\xFF\xFF",
        pat: b"RIFF\0\0\0\0WEBPVP",
        skip_ws: false,
        ct: "image/webp",
    },
    Exact(b"\x89PNG\x0D\x0A\x1A\x0A", "image/png"),
    Exact(b"\xFF\xD8\xFF", "image/jpeg"),
    // Audio and Video types
    // Enforce the pattern match ordering as prescribed in
    // https://mimesniff.spec.whatwg.org/#matching-an-audio-or-video-type-pattern
    Masked {
        mask: b"\xFF\xFF\xFF\xFF\0\0\0\0\xFF\xFF\xFF\xFF",
        pat: b"FORM\0\0\0\0AIFF",
        skip_ws: false,
        ct: "audio/aiff",
    },
    Masked { mask: b"\xFF\xFF\xFF", pat: b"ID3", skip_ws: false, ct: "audio/mpeg" },
    Masked { mask: b"\xFF\xFF\xFF\xFF\xFF", pat: b"OggS\0", skip_ws: false, ct: "application/ogg" },
    Masked { mask: b"\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF", pat: b"MThd\0\0\0\x06", skip_ws: false, ct: "audio/midi" },
    Masked {
        mask: b"\xFF\xFF\xFF\xFF\0\0\0\0\xFF\xFF\xFF\xFF",
        pat: b"RIFF\0\0\0\0AVI ",
        skip_ws: false,
        ct: "video/avi",
    },
    Masked {
        mask: b"\xFF\xFF\xFF\xFF\0\0\0\0\xFF\xFF\xFF\xFF",
        pat: b"RIFF\0\0\0\0WAVE",
        skip_ws: false,
        ct: "audio/wave",
    },
    // 6.2.0.2. video/mp4
    Mp4,
    // 6.2.0.3. video/webm
    Exact(b"\x1A\x45\xDF\xA3", "video/webm"),
    // Font types
    Masked {
        // 34 NULL bytes followed by \xFF\xFF
        mask: b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\xFF\xFF",
        // 34 NULL bytes followed by LP
        pat: b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0LP",
        skip_ws: false,
        ct: "application/vnd.ms-fontobject",
    },
    Exact(b"\x00\x01\x00\x00", "font/ttf"),
    Exact(b"OTTO", "font/otf"),
    Exact(b"ttcf", "font/collection"),
    Exact(b"wOFF", "font/woff"),
    Exact(b"wOF2", "font/woff2"),
    // Archive types
    Exact(b"\x1F\x8B\x08", "application/x-gzip"),
    Exact(b"PK\x03\x04", "application/zip"),
    // RAR's signatures are incorrectly defined by the MIME spec as per
    //    https://github.com/whatwg/mimesniff/issues/63
    // However, RAR Labs correctly defines it at:
    //    https://www.rarlab.com/technote.htm#rarsign
    // so we use the definition from RAR Labs.
    // TODO: do whatever the spec ends up doing.
    Exact(b"Rar!\x1A\x07\x00", "application/x-rar-compressed"), // RAR v1.5-v4.0
    Exact(b"Rar!\x1A\x07\x01\x00", "application/x-rar-compressed"), // RAR v5+
    Exact(b"\x00\x61\x73\x6D", "application/wasm"),
    Text, // should be last
];

fn exact_sig(data: &[u8], sig: &[u8], ct: &'static str) -> &'static str {
    if data.starts_with(sig) {
        return ct;
    }
    ""
}

fn masked_sig(data: &[u8], mask: &[u8], pat: &[u8], ct: &'static str) -> &'static str {
    // Pattern matching algorithm section 6
    // https://mimesniff.spec.whatwg.org/#pattern-matching-algorithm
    if pat.len() != mask.len() {
        return "";
    }
    if data.len() < pat.len() {
        return "";
    }
    for (i, &pb) in pat.iter().enumerate() {
        let masked_data = data[i] & mask[i];
        if masked_data != pb {
            return "";
        }
    }
    ct
}

fn html_sig(data: &[u8], h: &[u8]) -> &'static str {
    if data.len() <= h.len() {
        return "";
    }
    for (i, &b) in h.iter().enumerate() {
        let mut db = data[i];
        if b.is_ascii_uppercase() {
            db &= 0xDF;
        }
        if b != db {
            return "";
        }
    }
    // Next byte must be a tag-terminating byte (0xTT).
    if !is_tt(data[h.len()]) {
        return "";
    }
    "text/html; charset=utf-8"
}

const MP4_FTYPE: &[u8] = b"ftyp";
const MP4: &[u8] = b"mp4";

fn mp4_sig(data: &[u8]) -> &'static str {
    // https://mimesniff.spec.whatwg.org/#signature-for-mp4
    // c.f. section 6.2.1
    if data.len() < 12 {
        return "";
    }
    let box_size = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
    if data.len() < box_size || box_size % 4 != 0 {
        return "";
    }
    if &data[4..8] != MP4_FTYPE {
        return "";
    }
    for st in (8..box_size).step_by(4) {
        if st == 12 {
            // Ignores the four bytes that correspond to the version number of the "major brand".
            continue;
        }
        if &data[st..st + 3] == MP4 {
            return "video/mp4";
        }
    }
    ""
}

fn text_sig(data: &[u8]) -> &'static str {
    // c.f. section 5, step 4.
    for &b in data {
        if matches!(b, 0x00..=0x08 | 0x0B | 0x0E..=0x1A | 0x1C..=0x1F) {
            return "";
        }
    }
    "text/plain; charset=utf-8"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatched_mask_length() {
        // The table itself only contains patterns with matching masks.
        assert_eq!(masked_sig(b"a", b"", b"a", "match"), "");
        assert_eq!(masked_sig(b"a", b"\xFF\xFF", b"a", "match"), "");
    }
}
