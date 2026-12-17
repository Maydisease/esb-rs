# Task "go_std_bundler_helpers": `http.DetectContentType` and `base32.StdEncoding` in `internal/go_std`

`internal/bundler/bundler.go` uses two Go standard library functions that aren't in `internal/go_std` yet:
1. `net/http.DetectContentType([]byte)` (`bundler.go:896`, Go 1.26.1 `$(go env GOROOT)/src/net/http/sniff.go`, 304 lines)
2. `encoding/base32.StdEncoding.EncodeToString([]byte)` (`bundler.go:1321`, RFC 4648 standard base32 with `=` padding)

## What to port

1. Add `internal/go_std/src/http.rs` (exported as `pub mod http;` from `src/lib.rs`):
   - Port Go 1.26.1's `net/http/sniff.go` (`detect_content_type(data: &[u8]) -> &'static str`) faithfully:
     - `SNIFF_LEN = 512`, `is_ws`, `is_tt`, `exact_sig`, `masked_sig`, `html_sig`, `mp4_sig`, `text_sig`,
       and the exact ordered `sniff_signatures` table (HTML/XML/PDF/PostScript/UTF-16/UTF-8 BOMs,
       images: GIF/PNG/JPEG/WebP/ICO/BMP, audio/video: AIFF/BASIC/MIDI/MP3/MP4/OGG/WAVE/WebM/AVI,
       archives: GZIP/ZIP/RAR, fonts: EOT/TTF/OTF/TTC/WOFF/WOFF2, WASM, UTF-8 text vs
       `application/octet-stream`).
     - Match Go 1.26.1 byte-for-byte on every edge case (including leading whitespace, case
       insensitivity for HTML tags, tag-terminating bytes, truncated buffers < 512 bytes, > 512 bytes,
       invalid UTF-8, NUL/control bytes in `text_sig`, MP4 `ftyp` box sizes and brands).
2. Add `internal/go_std/src/base32.rs` (exported as `pub mod base32;` from `src/lib.rs`):
   - `pub fn std_encode_to_string(src: &[u8]) -> String` matching Go's
     `encoding/base32.StdEncoding.EncodeToString` (alphabet `ABCDEFGHIJKLMNOPQRSTUVWXYZ234567`,
     `=` padding, all lengths `0..=64` including empty input and arbitrary binary bytes).

## Testing against Go

Extend `tools/oracle/go_std/main.go` (and `internal/go_std/tests/golden.rs`) so `tools/run_oracle.sh go_std`
regenerates `internal/go_std/tests/golden/go_std.tsv` with >= 1,000 additional cases covering:
- Every signature in `net/http/sniff.go` (exact matches, masked matches, HTML tag boundaries &
  case folding & leading whitespace, MP4 `ftyp` valid/invalid box sizes, major & minor brands,
  all control byte boundaries in `text_sig` `0x00..=0xFF`, 511/512/513 byte cutoffs, random/fuzzed
  buffers);
- `base32.StdEncoding.EncodeToString` across lengths 0..=40, all byte values `0x00..=0xFF`, and
  8-byte xxhash digests (`HashForFileName` inputs).
- Keep the golden file under 3 MB, reproducible, and verified by `tools/accept.sh go_std`.
- Run boundary mutation checks (e.g. `512` cutoff, `text_sig` control byte boundaries, MP4 box size
  boundaries, base32 padding boundaries) and verify tests fail.

Files you may touch: `internal/go_std/src/**`, `internal/go_std/tests/**`, `tools/oracle/go_std/**`.
Do NOT touch `Cargo.toml`, `AGENTS.md`, `tools/progress.py`, or any other crate.
Build directory name: `agent-go_std_bundler_helpers`. Accept with `tools/accept.sh go_std`.
