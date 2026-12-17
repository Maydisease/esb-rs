//! Port of esbuild's "internal/logger/style.go".

use std::borrow::Cow;

use go_std::utf8;

#[repr(i8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum LogStyle {
    #[default]
    StyleDefault,
    StyleClang,
    StyleVisualStudio,
}

pub(crate) fn linkify_text<'a>(text: &'a str, underline: &str, reset: &str) -> Cow<'a, str> {
    if underline.is_empty() {
        return Cow::Borrowed(text);
    }

    if !text.contains("https://") {
        return Cow::Borrowed(text);
    }

    let mut text = text;
    let mut sb = String::new();
    while let Some(https) = text.find("https://") {
        let mut end = match text[https..].find(' ') {
            None => text.len(),
            Some(end) => end + https,
        };

        // Remove trailing punctuation
        if end > https && matches!(text.as_bytes()[end - 1], b'.' | b',' | b'?' | b'!' | b')' | b']' | b'}') {
            end -= 1;
        }

        sb.push_str(&text[..https]);
        sb.push_str(underline);
        sb.push_str(&text[https..end]);
        sb.push_str(reset);
        text = &text[end..];
    }

    sb.push_str(text);
    Cow::Owned(sb)
}

pub(crate) fn wrap_words_in_string(text: &str, width: isize) -> Vec<&str> {
    let mut text = text;
    let mut runs = Vec::new();

    'outer: while !text.is_empty() {
        let bytes = text.as_bytes();
        let mut i = 0;
        let mut x: isize = 0;
        let mut word_end_i = 0;

        // Skip over any leading spaces
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
            x += 1;
        }

        // Find out how many words will fit in this run
        while i < bytes.len() {
            let old_word_end_i = word_end_i;
            let word_start_i = i;

            // Find the end of the word
            while i < bytes.len() {
                let (c, width) = utf8::decode_rune(&bytes[i..]);
                if c == ' ' {
                    break;
                }
                i += width;
                x += 1; // Naively assume that each unicode code point is a single column
            }
            word_end_i = i;

            // Split into a new run if this isn't the first word in the run and the end is past the width
            if word_start_i > 0 && x > width {
                runs.push(&text[..old_word_end_i]);
                text = &text[word_start_i..];
                continue 'outer;
            }

            // Skip over any spaces after the word
            while i < bytes.len() && bytes[i] == b' ' {
                i += 1;
                x += 1;
            }
        }

        // If we get here, this is the last run (i.e. everything fits)
        break;
    }

    // Remove any trailing spaces on the last run
    runs.push(text.trim_end_matches(' '));
    runs
}

pub(crate) struct FormattedLineSpan {
    pub(crate) first_line_before: Vec<u8>,
    pub(crate) first_line_marked: Vec<u8>,
    pub(crate) first_line_after: Vec<u8>,
    pub(crate) after_first_line: Vec<u8>,
    pub(crate) marker: String,
    pub(crate) indent: String,
}

pub(crate) fn format_line_span(
    line_text: &[u8],
    _line: isize,
    column: isize,
    length: isize,
    width_limit: isize,
) -> FormattedLineSpan {
    let mut end_of_first_line = line_text.len();

    // Note: This uses "memchr" because it's implemented with SIMD, which
    // can matter a lot for really long lines. Some people pass huge >100mb
    // minified files as line text for the log message.
    if let Some(i) = memchr::memchr(b'\n', line_text) {
        end_of_first_line = i;
    }

    let first_line = &line_text[..end_of_first_line];
    let mut after_first_line = line_text[end_of_first_line..].to_vec();
    if !after_first_line.is_empty() && !after_first_line.ends_with(b"\n") {
        after_first_line.push(b'\n');
    }

    // Clamp values in range
    let mut column = column.max(0) as usize;
    let mut length = length.max(0) as usize;
    if column > end_of_first_line {
        column = end_of_first_line;
    }
    if length > end_of_first_line - column {
        length = end_of_first_line - column;
    }

    let spaces_per_tab = 2;
    let mut line_text: Cow<[u8]> = render_tab_stops(first_line, spaces_per_tab);
    let text_up_to_loc = render_tab_stops(&first_line[..column], spaces_per_tab);
    let mut marker_start = text_up_to_loc.len() as isize;
    let mut marker_end = marker_start;
    let mut indent = " ".repeat(estimate_width_in_terminal(&text_up_to_loc));
    let mut marker = "^".to_string();

    // Extend markers to cover the full range of the error
    if length > 0 {
        marker_end = render_tab_stops(&first_line[..column + length], spaces_per_tab).len() as isize;
    }

    // Clip the marker to the bounds of the line
    let line_len = line_text.len() as isize;
    if marker_start > line_len {
        marker_start = line_len;
    }
    if marker_end > line_len {
        marker_end = line_len;
    }
    if marker_end < marker_start {
        marker_end = marker_start;
    }

    // Trim the line to fit the terminal width
    let mut width = width_limit;
    if width < 1 {
        width = 1;
    }
    if column == end_of_first_line {
        // If the marker is at the very end of the line, the marker will be a "^"
        // character that extends one column past the end of the line. In this case
        // we should reserve a column at the end so the marker doesn't wrap.
        width -= 1;
    }
    if line_len > width {
        // Try to center the error
        let mut slice_start = (marker_start + marker_end - width) / 2;
        if slice_start > marker_start - width / 5 {
            slice_start = marker_start - width / 5;
        }
        if slice_start < 0 {
            slice_start = 0;
        }
        if slice_start > line_len - width {
            slice_start = line_len - width;
        }
        let slice_end = slice_start + width;

        // Slice the line
        let mut sliced_line = line_text[slice_start as usize..slice_end as usize].to_vec();
        marker_start -= slice_start;
        marker_end -= slice_start;
        if marker_start < 0 {
            marker_start = 0;
        }
        if marker_end > sliced_line.len() as isize {
            marker_end = sliced_line.len() as isize;
        }

        // Truncate the ends with "..."
        if sliced_line.len() > 3 && slice_start > 0 {
            sliced_line[..3].copy_from_slice(b"...");
            if marker_start < 3 {
                marker_start = 3;
            }
        }
        if sliced_line.len() > 3 && slice_end < line_len {
            let n = sliced_line.len();
            sliced_line[n - 3..].copy_from_slice(b"...");
            if marker_end > n as isize - 3 {
                marker_end = n as isize - 3;
            }
            if marker_end < marker_start {
                marker_end = marker_start;
            }
        }

        // Now we can compute the indent
        indent = " ".repeat(estimate_width_in_terminal(&sliced_line[..marker_start as usize]));
        line_text = Cow::Owned(sliced_line);
    }

    // If marker is still multi-character after clipping, make the marker wider
    if marker_end - marker_start > 1 {
        marker = "~".repeat(estimate_width_in_terminal(&line_text[marker_start as usize..marker_end as usize]));
    }

    FormattedLineSpan {
        first_line_before: line_text[..marker_start as usize].to_vec(),
        first_line_marked: line_text[marker_start as usize..marker_end as usize].to_vec(),
        first_line_after: line_text[marker_end as usize..].to_vec(),
        after_first_line,
        marker,
        indent,
    }
}

/// Estimate the number of columns this string will take when printed
pub(crate) fn estimate_width_in_terminal(text: &[u8]) -> usize {
    // For now just assume each code point is one column. This is wrong but is
    // less wrong than assuming each code unit is one column.
    let mut width = 0;
    for (_, c) in utf8::runes(text) {
        // Ignore the Zero Width No-Break Space character (UTF-8 BOM)
        if c != '\u{FEFF}' {
            width += 1;
        }
    }
    width
}

pub(crate) fn render_tab_stops(with_tabs: &[u8], spaces_per_tab: usize) -> Cow<'_, [u8]> {
    if memchr::memchr(b'\t', with_tabs).is_none() {
        return Cow::Borrowed(with_tabs);
    }

    let mut without_tabs = Vec::with_capacity(with_tabs.len());
    let mut count = 0;

    for (_, c) in utf8::runes(with_tabs) {
        if c == '\t' {
            let spaces = spaces_per_tab - count % spaces_per_tab;
            without_tabs.extend(std::iter::repeat_n(b' ', spaces));
            count += spaces;
        } else {
            // Note: Like Go's "WriteRune", this turns each invalid byte into
            // the three-byte encoding of U+FFFD.
            utf8::append_rune(&mut without_tabs, c);
            count += 1;
        }
    }

    Cow::Owned(without_tabs)
}
