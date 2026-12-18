//! Port of esbuild's Go package "internal/sourcemap".

use go_std::{utf8, FxHashMap as HashMap};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mapping {
    pub generated_line: i32,   // 0-based
    pub generated_column: i32, // 0-based count of UTF-16 code units

    pub source_index: i32,           // 0-based
    pub original_line: i32,          // 0-based
    pub original_column: i32,        // 0-based count of UTF-16 code units
    pub original_name: ast::Index32, // 0-based, optional
}

#[derive(Debug, Default)]
pub struct SourceMap {
    pub sources: Vec<String>,
    pub sources_content: Vec<SourceContent>,
    pub mappings: Vec<Mapping>,
    // Note: Names parsed from a source map can contain unpaired surrogates
    // from helpers::utf16_to_string. Keep their WTF-8 bytes for re-quoting.
    pub names: Vec<Vec<u8>>,
}

#[derive(Debug, Default)]
pub struct SourceContent {
    // This stores both the unquoted and the quoted values. We try to use the
    // already-quoted value if possible so we don't need to re-quote it
    // unnecessarily for maximum performance.
    pub quoted: Vec<u8>,

    // But sometimes we need to re-quote the value, such as when it contains
    // non-ASCII characters and we are in ASCII-only mode. In that case we quote
    // this parsed UTF-16 value.
    // Note: The bundler distinguishes missing content from an empty string.
    pub value: Option<Vec<u16>>,
}

impl SourceMap {
    pub fn find(&self, line: i32, column: i32) -> Option<&Mapping> {
        let mappings = &self.mappings;

        // Binary search
        let index = mappings.partition_point(|mapping| {
            mapping.generated_line < line || (mapping.generated_line == line && mapping.generated_column <= column)
        });

        // Handle search failure
        if index > 0 {
            let mapping = &mappings[index - 1];

            // Match the behavior of the popular "source-map" library from Mozilla
            if mapping.generated_line == line {
                return Some(mapping);
            }
        }
        None
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

// Advance `i` past contiguous ASCII bytes excluding '\r' and '\n'.
#[inline]
fn skip_ascii_no_newline(bytes: &[u8], mut i: usize) -> usize {
    let n = bytes.len();
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        use core::arch::wasm32::*;
        let zero = i8x16_splat(0);
        let cr = u8x16_splat(b'\r');
        let lf = u8x16_splat(b'\n');
        while i + 16 <= n {
            // SAFETY: `i + 16 <= n` guarantees 16 readable bytes at `bytes.as_ptr().add(i)`.
            let v = unsafe { v128_load(bytes.as_ptr().add(i) as *const v128) };
            let bad = v128_or(i8x16_lt(v, zero), v128_or(u8x16_eq(v, cr), u8x16_eq(v, lf)));
            let mask = u8x16_bitmask(bad);
            if mask != 0 {
                return i + mask.trailing_zeros() as usize;
            }
            i += 16;
        }
    }
    while i < n {
        let b = bytes[i];
        if b >= 0x80 || b == b'\r' || b == b'\n' {
            break;
        }
        i += 1;
    }
    i
}

// A single base 64 digit can contain 6 bits of data. For the base 64 variable
// length quantities we use in the source map spec, the first bit is the sign,
// the next four bits are the actual value, and the 6th bit is the continuation
// bit. The continuation bit tells us whether there are more digits in this
// value following this digit.
//
//   Continuation
//   |    Sign
//   |    |
//   V    V
//   101011
#[inline]
fn encode_vlq_to_buf(buf: &mut [u8; 64], len: &mut usize, value: isize) {
    // Note: Use an unsigned shift so that when the sign bit is set by
    // doubling the magnitude, the loop terminates. Go loops forever then.
    let mut vlq = (value.unsigned_abs() << 1) | usize::from(value < 0);

    // Handle the common case
    if (vlq >> 5) == 0 {
        buf[*len] = BASE64[vlq];
        *len += 1;
        return;
    }

    loop {
        let mut digit = vlq & 31;
        vlq >>= 5;

        // If there are still more digits in this value, we must make sure the
        // continuation bit is marked
        if vlq != 0 {
            digit |= 32;
        }
        buf[*len] = BASE64[digit];
        *len += 1;

        if vlq == 0 {
            break;
        }
    }
}

fn encode_vlq(encoded: &mut Vec<u8>, value: isize) {
    let mut buf = [0u8; 64];
    let mut len = 0;
    encode_vlq_to_buf(&mut buf, &mut len, value);
    encoded.extend_from_slice(&buf[..len]);
}

#[inline]
fn base64_index(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn decode_vlq(encoded: &[u8], mut start: usize) -> (isize, usize) {
    let mut shift = 0;
    let mut vlq = 0isize;

    // Scan over the input
    while let Some(index) = base64_index(encoded[start]) {
        // Decode a single byte
        if shift < isize::BITS {
            vlq |= ((index & 31) as isize) << shift;
            shift += 5;
        }
        start += 1;

        // Stop if there's no continuation bit
        if (index & 32) == 0 {
            break;
        }
    }

    // Recover the value
    let value = vlq >> 1;
    (if (vlq & 1) != 0 { -value } else { value }, start)
}

// Note: None represents Go's (0, 0, false) for invalid or truncated input.
pub fn decode_vlq_utf16(encoded: &[u16]) -> Option<(i32, usize)> {
    let mut shift = 0;
    let mut vlq = 0i32;

    // Scan over the input
    for (current, &unit) in encoded.iter().enumerate() {
        let index = base64_index(unit as u8)?;

        // Decode a single byte
        if shift < i32::BITS {
            vlq |= ((index & 31) as i32) << shift;
            shift += 5;
        }

        // Stop if there's no continuation bit
        if (index & 32) == 0 {
            // Recover the value
            let value = vlq >> 1;
            return Some((if (vlq & 1) != 0 { -value } else { value }, current + 1));
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LineColumnOffset {
    pub lines: isize,
    pub columns: isize,
}

impl LineColumnOffset {
    pub fn comes_before(self, b: Self) -> bool {
        self.lines < b.lines || (self.lines == b.lines && self.columns < b.columns)
    }

    pub fn add(&mut self, b: Self) {
        if b.lines == 0 {
            self.columns = self.columns.wrapping_add(b.columns);
        } else {
            self.lines = self.lines.wrapping_add(b.lines);
            self.columns = b.columns;
        }
    }

    pub fn advance_bytes(&mut self, bytes: &[u8]) {
        let mut columns = self.columns;
        let mut i = 0;
        let n = bytes.len();
        while i < n {
            let b = bytes[i];
            if b < 0x80 {
                if b != b'\n' && b != b'\r' {
                    let start = i;
                    i = skip_ascii_no_newline(bytes, i + 1);
                    columns = columns.wrapping_add((i - start) as isize);
                    continue;
                }
                if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
                    columns = columns.wrapping_add(1);
                    i += 1;
                    continue;
                }
                self.lines = self.lines.wrapping_add(1);
                columns = 0;
                i += 1;
            } else {
                let (c, width) = utf8::decode_rune(&bytes[i..]);
                i += width;
                if matches!(c, '\u{2028}' | '\u{2029}') {
                    self.lines = self.lines.wrapping_add(1);
                    columns = 0;
                } else {
                    // Mozilla's "source-map" library counts columns using UTF-16 code units
                    columns = columns.wrapping_add(c.len_utf16() as isize);
                }
            }
        }
        self.columns = columns;
    }

    pub fn advance_string(&mut self, text: impl AsRef<[u8]>) {
        // Note: Go's string range and DecodeRune over bytes have identical
        // semantics, including the width of a malformed UTF-8 sequence.
        self.advance_bytes(text.as_ref());
    }
}

#[derive(Debug, Default)]
pub struct SourceMapPieces {
    pub prefix: Vec<u8>,
    pub mappings: Vec<u8>,
    pub suffix: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceMapShift {
    pub before: LineColumnOffset,
    pub after: LineColumnOffset,
}

impl SourceMapPieces {
    pub fn has_content(&self) -> bool {
        !self.prefix.is_empty() || !self.mappings.is_empty() || !self.suffix.is_empty()
    }

    // Note: Take ownership so the unshifted result can reuse the prefix buffer.
    pub fn finalize(self, mut shifts: &[SourceMapShift]) -> Vec<u8> {
        // An optimized path for when there are no shifts
        if shifts.len() == 1 {
            let mut bytes = self.prefix;
            bytes.reserve_exact(self.mappings.len() + self.suffix.len());
            bytes.extend_from_slice(&self.mappings);
            bytes.extend_from_slice(&self.suffix);
            return bytes;
        }

        let mut start_of_run = 0;
        let mut current = 0;
        let mut generated = LineColumnOffset::default();
        let mut prev_shift_column_delta = 0;
        let mut j = helpers::Joiner::default();

        // Start the source map
        j.add_bytes(self.prefix);

        // This assumes that a) all mappings are valid and b) all mappings are ordered
        // by increasing generated position. This should be the case for all mappings
        // generated by esbuild, which should be the only mappings we process here.
        let mappings = &self.mappings;
        while current < mappings.len() {
            // Handle a line break
            if mappings[current] == b';' {
                generated.lines += 1;
                generated.columns = 0;
                prev_shift_column_delta = 0;
                current += 1;
                continue;
            }

            let potential_end_of_run = current;

            // Read the generated column
            let (generated_column_delta, next) = decode_vlq(mappings, current);
            generated.columns = generated.columns.wrapping_add(generated_column_delta);
            current = next;

            let potential_start_of_run = current;

            // Skip over the original position information if present
            if current < mappings.len() {
                (_, current) = decode_vlq(mappings, current); // The original source
                (_, current) = decode_vlq(mappings, current); // The original line
                (_, current) = decode_vlq(mappings, current); // The original column

                // Skip over the original name if present
                if current < mappings.len() {
                    (_, current) = decode_vlq(mappings, current);
                }
            }

            // Skip a trailing comma
            if mappings.get(current) == Some(&b',') {
                current += 1;
            }

            // Note: An invalid byte other than a separator would leave Go
            // stuck at the same offset forever. Reject malformed internal data.
            assert!(current > potential_end_of_run, "Invalid source map mapping");

            // Detect crossing shift boundaries
            let mut did_cross_boundary = false;
            while shifts.len() > 1 && shifts[1].before.comes_before(generated) {
                shifts = &shifts[1..];
                did_cross_boundary = true;
            }
            if !did_cross_boundary {
                continue;
            }

            // This shift isn't relevant if the next mapping after this shift is on a
            // following line. In that case, don't split and keep scanning instead.
            let shift = shifts[0];
            if shift.after.lines != generated.lines {
                continue;
            }

            // Add all previous mappings in a single run for efficiency. Since source
            // mappings are relative, no data needs to be modified inside this run.
            j.add_bytes(&mappings[start_of_run..potential_end_of_run]);

            // Then modify the first mapping across the shift boundary with the updated
            // generated column value. It's simplest to only support column shifts. This
            // is reasonable because import paths should not contain newlines.
            assert!(shift.before.lines == shift.after.lines, "Unexpected line change when shifting source maps");
            let shift_column_delta = shift.after.columns.wrapping_sub(shift.before.columns);
            let mut encoded = Vec::new();
            encode_vlq(
                &mut encoded,
                generated_column_delta.wrapping_add(shift_column_delta).wrapping_sub(prev_shift_column_delta),
            );
            j.add_bytes(encoded);
            prev_shift_column_delta = shift_column_delta;

            // Finally, start the next run after the end of this generated column offset
            start_of_run = potential_start_of_run;
        }

        // Finish the source map
        j.add_bytes(&mappings[start_of_run..]);
        j.add_bytes(self.suffix);
        j.done()
    }
}

// Coordinates in source maps are stored using relative offsets for size
// reasons. When joining together chunks of a source map that were emitted
// in parallel for different parts of a file, we need to fix up the first
// segment of each chunk to be relative to the end of the previous chunk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceMapState {
    // This isn't stored in the source map. It's only used by the bundler to join
    // source map chunks together correctly.
    pub generated_line: isize,

    // These are stored in the source map in VLQ format.
    pub generated_column: isize,
    pub source_index: isize,
    pub original_line: isize,
    pub original_column: isize,
    pub original_name: isize,
    pub has_original_name: bool,
}

// Source map chunks are computed in parallel for speed. Each chunk is relative
// to the zero state instead of being relative to the end state of the previous
// chunk, since it's impossible to know the end state of the previous chunk in
// a parallel computation.
//
// After all chunks are computed, they are joined together in a second pass.
// This rewrites the first mapping in each chunk to be relative to the end
// state of the previous chunk.
pub fn append_source_map_chunk<'a>(
    j: &mut helpers::Joiner<'a>,
    mut prev_end_state: SourceMapState,
    mut start_state: SourceMapState,
    buffer: &'a MappingsBuffer,
) {
    // Handle line breaks in between this mapping and the previous one
    if start_state.generated_line != 0 {
        assert!(start_state.generated_line > 0, "bytes: negative Repeat count");
        j.add_bytes(vec![b';'; start_state.generated_line as usize]);
        prev_end_state.generated_column = 0;
    }

    // Skip past any leading semicolons, which indicate line breaks
    let data = &buffer.data;
    let mut semicolons = 0;
    while data[semicolons] == b';' {
        semicolons += 1;
    }
    if semicolons > 0 {
        j.add_bytes(&data[..semicolons]);
        prev_end_state.generated_column = 0;
        start_state.generated_column = 0;
    }

    // Strip off the first mapping from the buffer. The first mapping should be
    // for the start of the original file (the printer always generates one for
    // the start of the file).
    //
    // Note that we do not want to strip off the original name, even though it
    // could be a part of the first mapping. This will be handled using a special
    // case below instead. Original names are optional and are often omitted, so
    // we handle it uniformly by saving an index to the first original name,
    // which may or may not be a part of the first mapping.
    let (generated_column, mut i) = decode_vlq(data, semicolons);
    let omit_source = i == data.len() || matches!(data[i], b',' | b';');
    if !omit_source {
        let (source_index, next) = decode_vlq(data, i);
        let (original_line, next) = decode_vlq(data, next);
        let (original_column, next) = decode_vlq(data, next);
        i = next;
        start_state.source_index = start_state.source_index.wrapping_add(source_index);
        start_state.original_line = start_state.original_line.wrapping_add(original_line);
        start_state.original_column = start_state.original_column.wrapping_add(original_column);
    }

    // Rewrite the first mapping to be relative to the end state of the previous
    // chunk. We now know what the end state is because we're in the second pass
    // where all chunks have already been generated.
    start_state.generated_column = start_state.generated_column.wrapping_add(generated_column);
    prev_end_state.has_original_name = false; // This is handled separately below
    let mut rewritten = Vec::new();
    append_mapping_to_buffer(&mut rewritten, j.last_byte(), prev_end_state, start_state, omit_source);
    j.add_bytes(rewritten);

    // Next, if there's an original name, we need to rewrite that as well to be
    // relative to that of the previous chunk.
    if buffer.first_name_offset.is_valid() {
        let before = buffer.first_name_offset.get_index() as usize;
        let (original_name, after) = decode_vlq(data, before);
        let original_name =
            original_name.wrapping_add(start_state.original_name.wrapping_sub(prev_end_state.original_name));
        j.add_bytes(&data[i..before]);
        let mut encoded = Vec::new();
        encode_vlq(&mut encoded, original_name);
        j.add_bytes(encoded);
        j.add_bytes(&data[after..]);
        return;
    }

    // Otherwise, just append everything after that without modification
    j.add_bytes(&data[i..]);
}

fn append_mapping_to_buffer(
    buffer: &mut Vec<u8>,
    last_byte: u8,
    prev_state: SourceMapState,
    current_state: SourceMapState,
    omit_source: bool,
) -> ast::Index32 {
    // Note: Stage one mapping into a small stack buffer to avoid per-byte Vec growth checks.
    let mut tmp = [0u8; 64];
    let mut len = 0;

    // Put commas in between mappings
    if !matches!(last_byte, 0 | b';' | b'"') {
        tmp[len] = b',';
        len += 1;
    }

    // Record the mapping (note that the generated line is recorded using ';' elsewhere)
    encode_vlq_to_buf(&mut tmp, &mut len, current_state.generated_column.wrapping_sub(prev_state.generated_column));
    if !omit_source {
        encode_vlq_to_buf(&mut tmp, &mut len, current_state.source_index.wrapping_sub(prev_state.source_index));
        encode_vlq_to_buf(&mut tmp, &mut len, current_state.original_line.wrapping_sub(prev_state.original_line));
        encode_vlq_to_buf(&mut tmp, &mut len, current_state.original_column.wrapping_sub(prev_state.original_column));
    }

    // Record the optional original name
    let mut name_offset = ast::Index32::default();
    if current_state.has_original_name {
        name_offset = ast::make_index32((buffer.len() + len) as u32);
        encode_vlq_to_buf(&mut tmp, &mut len, current_state.original_name.wrapping_sub(prev_state.original_name));
    }

    buffer.extend_from_slice(&tmp[..len]);
    name_offset
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct LineOffsetTable {
    // The source map specification is very loose and does not specify what
    // column numbers actually mean. The popular "source-map" library from Mozilla
    // appears to interpret them as counts of UTF-16 code units, so we generate
    // those too for compatibility.
    //
    // We keep mapping tables around to accelerate conversion from byte offsets
    // to UTF-16 code unit counts. However, this mapping takes up a lot of memory
    // and generates a lot of garbage. Since most JavaScript is ASCII and the
    // mapping for ASCII is 1:1, we avoid creating a table for ASCII-only lines
    // as an optimization.
    columns_for_non_ascii: Option<Vec<i32>>,
    byte_offset_to_first_non_ascii: i32,

    byte_offset_to_start_of_line: i32,
}

pub fn generate_line_offset_tables(contents: &[u8], approximate_line_count: i32) -> Vec<LineOffsetTable> {
    let mut columns_for_non_ascii = None;
    let mut byte_offset_to_first_non_ascii = 0;
    let mut line_byte_offset = 0;
    let mut column_byte_offset = 0;
    let mut column = 0i32;

    // Preallocate the top-level table using the approximate line count from the lexer
    let mut line_offset_tables = Vec::with_capacity(approximate_line_count as usize);

    let mut i = 0;
    let n = contents.len();
    while i < n {
        // Mark the start of the next line
        if column == 0 {
            line_byte_offset = i;
        }

        // Fast path for ASCII bytes on lines that haven't seen non-ASCII yet
        let b = contents[i];
        if b < 0x80 && columns_for_non_ascii.is_none() {
            if b != b'\r' && b != b'\n' {
                let start = i;
                i = skip_ascii_no_newline(contents, i + 1);
                column = column.wrapping_add((i - start) as i32);
                continue;
            }
            if b == b'\r' && contents.get(i + 1) == Some(&b'\n') {
                column = column.wrapping_add(1);
                i += 1;
                continue;
            }
            line_offset_tables.push(LineOffsetTable {
                byte_offset_to_start_of_line: line_byte_offset as i32,
                byte_offset_to_first_non_ascii: 0,
                columns_for_non_ascii: None,
            });
            column = 0;
            i += 1;
            continue;
        }

        let (c, width) = utf8::decode_rune(&contents[i..]);

        // Start the mapping if this character is non-ASCII
        if !c.is_ascii() && columns_for_non_ascii.is_none() {
            column_byte_offset = i - line_byte_offset;
            byte_offset_to_first_non_ascii = column_byte_offset as i32;
            columns_for_non_ascii = Some(Vec::new());
        }

        // Update the per-byte column offsets
        if let Some(columns) = &mut columns_for_non_ascii {
            while column_byte_offset <= i - line_byte_offset {
                columns.push(column);
                column_byte_offset += 1;
            }
        }

        match c {
            '\r' | '\n' | '\u{2028}' | '\u{2029}' => {
                // Handle Windows-specific "\r\n" newlines
                if c == '\r' && contents.get(i + 1) == Some(&b'\n') {
                    column = column.wrapping_add(1);
                    i += width;
                    continue;
                }

                line_offset_tables.push(LineOffsetTable {
                    byte_offset_to_start_of_line: line_byte_offset as i32,
                    byte_offset_to_first_non_ascii,
                    columns_for_non_ascii,
                });
                column_byte_offset = 0;
                byte_offset_to_first_non_ascii = 0;
                columns_for_non_ascii = None;
                column = 0;
            }
            _ => {
                // Mozilla's "source-map" library counts columns using UTF-16 code units
                column = column.wrapping_add(c.len_utf16() as i32);
            }
        }
        i += width;
    }

    // Mark the start of the next line
    if column == 0 {
        line_byte_offset = contents.len();
    }

    // Do one last update for the column at the end of the file
    if let Some(columns) = &mut columns_for_non_ascii {
        while column_byte_offset <= contents.len() - line_byte_offset {
            columns.push(column);
            column_byte_offset += 1;
        }
    }

    line_offset_tables.push(LineOffsetTable {
        byte_offset_to_start_of_line: line_byte_offset as i32,
        byte_offset_to_first_non_ascii,
        columns_for_non_ascii,
    });
    line_offset_tables
}

#[derive(Debug, Default)]
pub struct MappingsBuffer {
    pub data: Vec<u8>,
    pub first_name_offset: ast::Index32,
}

#[derive(Debug, Default)]
pub struct Chunk {
    pub buffer: MappingsBuffer,
    pub quoted_names: Vec<Vec<u8>>,

    // This end state will be used to rewrite the start of the following source
    // map chunk so that the delta-encoded VLQ numbers are preserved.
    pub end_state: SourceMapState,

    // There probably isn't a source mapping at the end of the file (nor should
    // there be) but if we're appending another source map chunk after this one,
    // we'll need to know how many characters were in the last line we generated.
    pub final_generated_column: isize,

    pub should_ignore: bool,
}

#[derive(Default)]
pub struct ChunkBuilder<'a> {
    #[cfg_attr(feature = "wasm-slim", allow(dead_code))]
    input_source_map: Option<&'a SourceMap>,
    source_map: Vec<u8>,
    quoted_names: Vec<Vec<u8>>,
    names_map: HashMap<Vec<u8>, u32>,
    line_offset_tables: &'a [LineOffsetTable],
    prev_original_name: Vec<u8>,
    prev_state: SourceMapState,
    last_generated_update: usize,
    generated_column: isize,
    prev_generated_len: usize,
    prev_original_loc: logger::Loc,
    last_line_index: usize,
    first_name_offset: ast::Index32,
    has_prev_state: bool,
    ascii_only: bool,

    // This is a workaround for a bug in the popular "source-map" library:
    // https://github.com/mozilla/source-map/issues/261. The library will
    // sometimes return null when querying a source map unless every line
    // starts with a mapping at column zero.
    //
    // The workaround is to replicate the previous mapping if a line ends
    // up not starting with a mapping. This is done lazily because we want
    // to avoid replicating the previous mapping if we don't need to.
    line_starts_with_mapping: bool,
    cover_lines_without_mappings: bool,
}

pub fn make_chunk_builder<'a>(
    #[cfg_attr(feature = "wasm-slim", allow(dead_code))] input_source_map: Option<&'a SourceMap>,
    line_offset_tables: &'a [LineOffsetTable],
    ascii_only: bool,
) -> ChunkBuilder<'a> {
    ChunkBuilder {
        input_source_map,
        prev_original_loc: logger::Loc { start: -1 },
        line_offset_tables,
        ascii_only,

        // We automatically repeat the previous source mapping if we ever generate
        // a line that doesn't start with a mapping. This helps give files more
        // complete mapping coverage without gaps.
        //
        // However, we probably shouldn't do this if the input file has a nested
        // source map that we will be remapping through. We have no idea what state
        // that source map is in and it could be pretty scrambled.
        //
        // I've seen cases where blindly repeating the last mapping for subsequent
        // lines gives very strange and unhelpful results with source maps from
        // other tools.
        cover_lines_without_mappings: input_source_map.is_none(),
        ..Default::default()
    }
}

impl ChunkBuilder<'_> {
    pub fn add_source_mapping(&mut self, original_loc: logger::Loc, original_name: impl AsRef<[u8]>, output: &[u8]) {
        let original_name = original_name.as_ref();
        // Avoid generating duplicate mappings
        if original_loc == self.prev_original_loc
            && (self.prev_generated_len == output.len() || self.prev_original_name == original_name)
        {
            return;
        }

        self.prev_original_loc = original_loc;
        self.prev_generated_len = output.len();
        self.prev_original_name.clear();
        self.prev_original_name.extend_from_slice(original_name);

        // Check the last line and the following line before binary searching the whole table
        let tables = self.line_offset_tables;
        let loc_start = original_loc.start;
        let hint = self.last_line_index;
        let original_line = if hint < tables.len() && tables[hint].byte_offset_to_start_of_line <= loc_start {
            if hint + 1 == tables.len() || loc_start < tables[hint + 1].byte_offset_to_start_of_line {
                hint
            } else if hint + 2 == tables.len() || loc_start < tables[hint + 2].byte_offset_to_start_of_line {
                hint + 1
            } else {
                tables.partition_point(|line| line.byte_offset_to_start_of_line <= loc_start) - 1
            }
        } else {
            tables.partition_point(|line| line.byte_offset_to_start_of_line <= loc_start) - 1
        };
        self.last_line_index = original_line;

        // Use the line to compute the column
        let line = &self.line_offset_tables[original_line];
        let mut original_column = original_loc.start.wrapping_sub(line.byte_offset_to_start_of_line) as isize;
        if let Some(columns) = &line.columns_for_non_ascii {
            let first = line.byte_offset_to_first_non_ascii as isize;
            if original_column >= first {
                original_column = columns[(original_column - first) as usize] as isize;
            }
        }

        self.update_generated_line_and_column(output);

        // If this line doesn't start with a mapping and we're about to add a mapping
        // that's not at the start, insert a mapping first so the line starts with one.
        if self.cover_lines_without_mappings
            && !self.line_starts_with_mapping
            && self.generated_column > 0
            && self.has_prev_state
        {
            self.repeat_previous_mapping();
        }

        self.append_mapping(
            original_name,
            SourceMapState {
                generated_line: self.prev_state.generated_line,
                generated_column: self.generated_column,
                original_line: original_line as isize,
                original_column,
                ..Default::default()
            },
        );

        // This line now has a mapping on it, so don't insert another one
        self.line_starts_with_mapping = true;
    }

    // Note: The printers finish a builder once. Move its buffers into the
    // chunk instead of copying them or sharing mutable slices.
    pub fn generate_chunk(mut self, output: &[u8]) -> Chunk {
        self.update_generated_line_and_column(output);
        let should_ignore = self.source_map.iter().all(|&c| c == b';');
        Chunk {
            buffer: MappingsBuffer { data: self.source_map, first_name_offset: self.first_name_offset },
            quoted_names: self.quoted_names,
            end_state: self.prev_state,
            final_generated_column: self.generated_column,
            should_ignore,
        }
    }

    // Scan over the printed text since the last source mapping and update the
    // generated line and column numbers
    fn update_generated_line_and_column(&mut self, output: &[u8]) {
        let slice = &output[self.last_generated_update..];
        let mut i = 0;
        let n = slice.len();
        while i < n {
            let b = slice[i];
            if b < 0x80 {
                if b != b'\r' && b != b'\n' {
                    let start = i;
                    i = skip_ascii_no_newline(slice, i + 1);
                    self.generated_column += (i - start) as isize;
                    continue;
                }
                if b == b'\r' && slice.get(i + 1) == Some(&b'\n') {
                    i += 1;
                    continue;
                }
                i += 1;
                // If we're about to move to the next line and the previous line didn't have
                // any mappings, add a mapping at the start of the previous line.
                if self.cover_lines_without_mappings && !self.line_starts_with_mapping && self.has_prev_state {
                    self.repeat_previous_mapping();
                }

                self.prev_state.generated_line += 1;
                self.prev_state.generated_column = 0;
                self.generated_column = 0;
                self.source_map.push(b';');

                // This new line doesn't have a mapping yet
                self.line_starts_with_mapping = false;
            } else {
                let (c, width) = utf8::decode_rune(&slice[i..]);
                i += width;
                if matches!(c, '\u{2028}' | '\u{2029}') {
                    // If we're about to move to the next line and the previous line didn't have
                    // any mappings, add a mapping at the start of the previous line.
                    if self.cover_lines_without_mappings && !self.line_starts_with_mapping && self.has_prev_state {
                        self.repeat_previous_mapping();
                    }

                    self.prev_state.generated_line += 1;
                    self.prev_state.generated_column = 0;
                    self.generated_column = 0;
                    self.source_map.push(b';');

                    // This new line doesn't have a mapping yet
                    self.line_starts_with_mapping = false;
                } else {
                    // Mozilla's "source-map" library counts columns using UTF-16 code units
                    self.generated_column += c.len_utf16() as isize;
                }
            }
        }

        self.last_generated_update = output.len();
    }

    fn repeat_previous_mapping(&mut self) {
        self.append_mapping_without_remapping(SourceMapState {
            generated_line: self.prev_state.generated_line,
            generated_column: 0,
            source_index: self.prev_state.source_index,
            original_line: self.prev_state.original_line,
            original_column: self.prev_state.original_column,
            ..Default::default()
        });
    }

    fn append_mapping(&mut self, original_name: &[u8], mut current_state: SourceMapState) {
        #[cfg_attr(feature = "wasm-slim", allow(unused_mut))]
        let mut original_name = original_name;
        // If the input file had a source map, map all the way back to the original
        #[cfg(not(feature = "wasm-slim"))]
        if let Some(input) = self.input_source_map {
            // Some locations won't have a mapping
            let Some(mapping) = input.find(current_state.original_line as i32, current_state.original_column as i32)
            else {
                return;
            };

            current_state.source_index = mapping.source_index as isize;
            current_state.original_line = mapping.original_line as isize;
            current_state.original_column = mapping.original_column as isize;

            // Map all the way back to the original name if present. Otherwise, keep
            // the original name from esbuild, which corresponds to the name in the
            // intermediate source code. This is important for tools that only emit
            // a name mapping when the name is different than the original name.
            if mapping.original_name.is_valid() {
                original_name = &input.names[mapping.original_name.get_index() as usize];
            }
        }

        // Optionally reference the original name
        if !original_name.is_empty() {
            let i = if let Some(&i) = self.names_map.get(original_name) {
                i
            } else {
                let i = self.quoted_names.len() as u32;
                self.quoted_names.push(helpers::quote_for_json(original_name, self.ascii_only));
                self.names_map.insert(original_name.to_vec(), i);
                i
            };
            current_state.original_name = i as isize;
            current_state.has_original_name = true;
        }

        self.append_mapping_without_remapping(current_state);
    }

    fn append_mapping_without_remapping(&mut self, current_state: SourceMapState) {
        let last_byte = self.source_map.last().copied().unwrap_or_default();
        let name_offset =
            append_mapping_to_buffer(&mut self.source_map, last_byte, self.prev_state, current_state, false);
        let prev_original_name = self.prev_state.original_name;
        self.prev_state = current_state;
        if !current_state.has_original_name {
            // Revert the original name change if it's invalid
            self.prev_state.original_name = prev_original_name;
        } else if !self.first_name_offset.is_valid() {
            // Keep track of the first name offset so we can jump right to it later
            self.first_name_offset = name_offset;
        }
        self.has_prev_state = true;
    }
}

#[cfg(test)]
mod tests;
