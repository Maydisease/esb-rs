use super::*;

fn code_point(c: u16, c2: u16) -> u32 {
    ((u32::from(c - FIRST_HIGH_SURROGATE)) << 10) + u32::from(c2 - FIRST_LOW_SURROGATE) + 0x10000
}

impl Printer<'_> {
    pub(super) fn print_unquoted_utf16(&mut self, text: &[u16], quote: u8, flags: PrintQuotedFlags) {
        let mut temp = [0; 4];
        let mut i = 0;
        let n = text.len();

        // Only compute the line length if necessary
        let mut start_line_length = 0;
        let mut wrap_long_lines = false;
        if self.options.line_limit > 0 && !flags.has(PRINT_QUOTED_NO_WRAP) {
            start_line_length = self.current_line_length().min(self.options.line_limit);
            wrap_long_lines = true;
        }
        let js = &mut self.js;
        while i < n {
            // Wrap long lines that are over the limit using escaped newlines
            if wrap_long_lines && start_line_length + i as isize >= self.options.line_limit {
                js.extend_from_slice(b"\\\n");
                start_line_length -= self.options.line_limit;
            }
            let c = text[i];
            i += 1;
            match c {
                // Special-case the null character since it may mess with code written in C
                // that treats null characters as the end of the string.
                0 => {
                    // We don't want "\x001" to be written as "\01"
                    if i < n && (u16::from(b'0')..=u16::from(b'9')).contains(&text[i]) {
                        js.extend_from_slice(b"\\x00");
                    } else {
                        js.extend_from_slice(b"\\0");
                    }
                }
                // Special-case the bell character since it may cause dumping this file to
                // the terminal to make a sound, which is undesirable. Note that we can't
                // use an octal literal to print this shorter since octal literals are not
                // allowed in strict mode (or in template strings).
                7 => js.extend_from_slice(b"\\x07"),
                8 => js.extend_from_slice(b"\\b"),
                12 => js.extend_from_slice(b"\\f"),
                10 if quote == b'`' => {
                    start_line_length = -(i as isize); // Printing a real newline resets the line length
                    js.push(b'\n');
                }
                10 => js.extend_from_slice(b"\\n"),
                13 => js.extend_from_slice(b"\\r"),
                11 => js.extend_from_slice(b"\\v"),
                27 => js.extend_from_slice(b"\\x1B"),
                92 => js.extend_from_slice(b"\\\\"),
                47 => {
                    // Avoid generating the sequence "</script" in JS code
                    if !self.options.unsupported_features.has(compat::INLINE_SCRIPT)
                        && i >= 2
                        && text[i - 2] == u16::from(b'<')
                        && i + 6 <= n
                    {
                        let mut matches = true;
                        for (j, &b) in b"script".iter().enumerate() {
                            let mut a = text[i + j];
                            if (u16::from(b'A')..=u16::from(b'Z')).contains(&a) {
                                a += 0x20;
                            }
                            if a != u16::from(b) {
                                matches = false;
                                break;
                            }
                        }
                        if matches {
                            js.push(b'\\');
                        }
                    }
                    js.push(b'/');
                }
                39 | 34 | 96 => {
                    if quote == c as u8 {
                        js.push(b'\\');
                    }
                    js.push(c as u8);
                }
                36 => {
                    if quote == b'`' && i < n && text[i] == u16::from(b'{') {
                        js.push(b'\\');
                    }
                    js.push(b'$');
                }
                0x2028 | 0x2029 | 0xFEFF => escape_bmp(js, c),
                // Common case: just append a single byte
                _ if u32::from(c) <= LAST_ASCII => js.push(c as u8),
                // Is this a high surrogate?
                FIRST_HIGH_SURROGATE..=LAST_HIGH_SURROGATE => {
                    // Is there a next character?
                    if i < n {
                        let c2 = text[i];
                        // Is it a low surrogate?
                        if (FIRST_LOW_SURROGATE..=LAST_LOW_SURROGATE).contains(&c2) {
                            let r = code_point(c, c2);
                            i += 1;
                            // Escape this character if UTF-8 isn't allowed
                            if self.options.ascii_only {
                                if !self.options.unsupported_features.has(compat::UNICODE_ESCAPES) {
                                    write!(js, "\\u{{{r:X}}}").unwrap();
                                } else {
                                    escape_bmp(js, c);
                                    escape_bmp(js, c2);
                                }
                                continue;
                            }
                            // Otherwise, encode to UTF-8
                            js.extend_from_slice(char::from_u32(r).unwrap().encode_utf8(&mut temp).as_bytes());
                            continue;
                        }
                    }
                    // Write an unpaired high surrogate
                    escape_bmp(js, c);
                }
                // Is this an unpaired low surrogate or four-digit hex escape?
                FIRST_LOW_SURROGATE..=LAST_LOW_SURROGATE => escape_bmp(js, c),
                _ if self.options.ascii_only && c > 0xFF => escape_bmp(js, c),
                // Can this be a two-digit hex escape?
                _ if self.options.ascii_only => {
                    js.extend_from_slice(&[b'\\', b'x', HEX_CHARS[(c >> 4) as usize], HEX_CHARS[(c & 15) as usize]])
                }
                // Otherwise, just encode to UTF-8
                _ => js.extend_from_slice(char::from_u32(c.into()).unwrap().encode_utf8(&mut temp).as_bytes()),
            }
        }
    }

    pub(super) fn print_quoted_utf8(&mut self, text: impl AsRef<[u8]>, flags: PrintQuotedFlags) {
        self.print_quoted_utf16(&helpers::string_to_utf16(text.as_ref()), flags);
    }

    pub(super) fn print_clause_alias(&mut self, loc: Loc, alias: &str) {
        if is_identifier(alias) {
            self.print_space_before_identifier();
            self.add_source_mapping(loc);
            self.print_identifier(alias);
        } else {
            self.add_source_mapping(loc);
            self.print_quoted_utf8(alias, Default::default());
        }
    }

    pub(super) fn can_print_identifier(&self, name: impl AsRef<[u8]>) -> bool {
        can_escape_identifier(name, self.options.unsupported_features, self.options.ascii_only)
    }

    pub(super) fn can_print_identifier_utf16(&self, name: &[u16]) -> bool {
        is_identifier_es5_and_es_next_utf16(name)
            && (!self.options.ascii_only
                || !self.options.unsupported_features.has(compat::UNICODE_ESCAPES)
                || !helpers::contains_non_bmp_code_point_utf16(name))
    }

    pub(super) fn print_identifier(&mut self, name: impl AsRef<[u8]>) {
        if self.options.ascii_only {
            quote_identifier(&mut self.js, name, self.options.unsupported_features);
        } else {
            self.print(name);
        }
    }

    // This is the same as "printIdentifier(StringToUTF16(bytes))" without any
    // unnecessary temporary allocations
    pub(super) fn print_identifier_utf16(&mut self, name: &[u16]) {
        let mut temp = [0; 4];
        let n = name.len();
        let mut i = 0;
        while i < n {
            let mut c = u32::from(name[i]);
            if (FIRST_HIGH_SURROGATE..=LAST_HIGH_SURROGATE).contains(&name[i]) && i + 1 < n {
                let c2 = name[i + 1];
                if (FIRST_LOW_SURROGATE..=LAST_LOW_SURROGATE).contains(&c2) {
                    c = code_point(name[i], c2);
                    i += 1;
                }
            }
            i += 1;
            if self.options.ascii_only && c > LAST_ASCII {
                escape_identifier_char(&mut self.js, c, self.options.unsupported_features);
                continue;
            }
            self.print(char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER).encode_utf8(&mut temp));
        }
    }

    pub(super) fn print_quoted_utf16(&mut self, data: &[u16], mut flags: PrintQuotedFlags) {
        if self.options.unsupported_features.has(compat::TEMPLATE_LITERAL) {
            flags &= !PRINT_QUOTED_ALLOW_BACKTICK;
        }
        let mut single_cost = 0;
        let mut double_cost = 0;
        let mut backtick_cost = 0;
        for (i, &c) in data.iter().enumerate() {
            match c {
                10 if self.options.minify_syntax => {
                    // The backslash for the newline costs an extra character for old-style
                    // string literals when compared to a template literal
                    backtick_cost -= 1;
                }
                39 => single_cost += 1,
                34 => double_cost += 1,
                96 => backtick_cost += 1,
                // "${" sequences need to be escaped in template literals
                36 if i + 1 < data.len() && data[i + 1] == u16::from(b'{') => backtick_cost += 1,
                _ => {}
            }
        }
        let mut c = b'"';
        if double_cost > single_cost {
            c = b'\'';
            if single_cost > backtick_cost && flags.has(PRINT_QUOTED_ALLOW_BACKTICK) {
                c = b'`';
            }
        } else if double_cost > backtick_cost && flags.has(PRINT_QUOTED_ALLOW_BACKTICK) {
            c = b'`';
        }
        self.js.push(c);
        self.print_unquoted_utf16(data, c, flags);
        self.js.push(c);
    }
}
