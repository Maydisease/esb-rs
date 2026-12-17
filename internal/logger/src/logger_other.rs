//! Port of esbuild's "internal/logger/logger_other.go".

use crate::{OsFile, TerminalInfo};

pub const SUPPORTS_COLOR_ESCAPES: bool = false;

pub fn get_terminal_info(_file: OsFile) -> TerminalInfo {
    TerminalInfo::default()
}

pub(crate) fn write_string_with_color(file: OsFile, text: &[u8]) {
    file.write_string(text);
}
