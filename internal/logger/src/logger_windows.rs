//! Port of esbuild's "internal/logger/logger_windows.go".

use std::ffi::c_void;

use crate::{has_no_color_environment_variable, OsFile, TerminalInfo, TERMINAL_COLORS};

pub const SUPPORTS_COLOR_ESCAPES: bool = true;

type Handle = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(std_handle: u32) -> Handle;
    fn GetConsoleMode(console_handle: Handle, mode: *mut u32) -> i32;
    fn SetConsoleTextAttribute(console_output: Handle, attributes: u16) -> i32;
    fn GetConsoleScreenBufferInfo(console_output: Handle, info: *mut ConsoleScreenBufferInfo) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct ConsoleScreenBufferInfo {
    dw_size_x: i16,
    dw_size_y: i16,
    dw_cursor_position_x: i16,
    dw_cursor_position_y: i16,
    w_attributes: u16,
    sr_window_left: i16,
    sr_window_top: i16,
    sr_window_right: i16,
    sr_window_bottom: i16,
    dw_maximum_window_size_x: i16,
    dw_maximum_window_size_y: i16,
}

impl OsFile {
    fn handle(self) -> Handle {
        const STD_INPUT_HANDLE: u32 = -10i32 as u32;
        const STD_OUTPUT_HANDLE: u32 = -11i32 as u32;
        const STD_ERROR_HANDLE: u32 = -12i32 as u32;

        // SAFETY: "GetStdHandle" has no preconditions.
        unsafe {
            GetStdHandle(match self {
                OsFile::Stdin => STD_INPUT_HANDLE,
                OsFile::Stdout => STD_OUTPUT_HANDLE,
                OsFile::Stderr => STD_ERROR_HANDLE,
            })
        }
    }
}

pub fn get_terminal_info(file: OsFile) -> TerminalInfo {
    let fd = file.handle();

    // Is this file descriptor a terminal?
    let mut unused: u32 = 0;
    // SAFETY: The pointer is valid for writes of a "u32". An invalid handle
    // makes the call fail, which is reported as "not a terminal".
    let is_tty = unsafe { GetConsoleMode(fd, &mut unused) };

    // Get the width of the window
    let mut info = ConsoleScreenBufferInfo::default();
    // SAFETY: The pointer is valid for writes of the struct, which has the
    // layout of "CONSOLE_SCREEN_BUFFER_INFO".
    unsafe { GetConsoleScreenBufferInfo(fd, &mut info) };

    TerminalInfo {
        is_tty: is_tty != 0,
        width: info.dw_size_x as isize - 1,
        height: info.dw_size_y as isize - 1,
        use_color_escapes: !has_no_color_environment_variable(),
    }
}

const FOREGROUND_BLUE: u8 = 1 << 0;
const FOREGROUND_GREEN: u8 = 1 << 1;
const FOREGROUND_RED: u8 = 1 << 2;
const FOREGROUND_INTENSITY: u8 = 1 << 3;
const BACKGROUND_BLUE: u8 = 1 << 4;
const BACKGROUND_GREEN: u8 = 1 << 5;
const BACKGROUND_RED: u8 = 1 << 6;

static WINDOWS_ESCAPE_SEQUENCE_MAP: &[(&str, u8)] = &[
    (TERMINAL_COLORS.reset, FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE),
    (TERMINAL_COLORS.dim, FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE),
    (TERMINAL_COLORS.bold, FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE | FOREGROUND_INTENSITY),
    // Apparently underlines only work with the CJK locale on Windows :(
    (TERMINAL_COLORS.underline, FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE),
    (TERMINAL_COLORS.red, FOREGROUND_RED),
    (TERMINAL_COLORS.green, FOREGROUND_GREEN),
    (TERMINAL_COLORS.blue, FOREGROUND_BLUE),
    (TERMINAL_COLORS.cyan, FOREGROUND_GREEN | FOREGROUND_BLUE),
    (TERMINAL_COLORS.magenta, FOREGROUND_RED | FOREGROUND_BLUE),
    (TERMINAL_COLORS.yellow, FOREGROUND_RED | FOREGROUND_GREEN),
    (TERMINAL_COLORS.red_bg_red, FOREGROUND_RED | BACKGROUND_RED),
    (TERMINAL_COLORS.red_bg_white, FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE | BACKGROUND_RED),
    (TERMINAL_COLORS.green_bg_green, FOREGROUND_GREEN | BACKGROUND_GREEN),
    (TERMINAL_COLORS.green_bg_white, FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE | BACKGROUND_GREEN),
    (TERMINAL_COLORS.blue_bg_blue, FOREGROUND_BLUE | BACKGROUND_BLUE),
    (TERMINAL_COLORS.blue_bg_white, FOREGROUND_RED | FOREGROUND_GREEN | FOREGROUND_BLUE | BACKGROUND_BLUE),
    (TERMINAL_COLORS.cyan_bg_cyan, FOREGROUND_GREEN | FOREGROUND_BLUE | BACKGROUND_GREEN | BACKGROUND_BLUE),
    (TERMINAL_COLORS.cyan_bg_black, BACKGROUND_GREEN | BACKGROUND_BLUE),
    (TERMINAL_COLORS.magenta_bg_magenta, FOREGROUND_RED | FOREGROUND_BLUE | BACKGROUND_RED | BACKGROUND_BLUE),
    (TERMINAL_COLORS.magenta_bg_black, BACKGROUND_RED | BACKGROUND_BLUE),
    (TERMINAL_COLORS.yellow_bg_yellow, FOREGROUND_RED | FOREGROUND_GREEN | BACKGROUND_RED | BACKGROUND_GREEN),
    (TERMINAL_COLORS.yellow_bg_black, BACKGROUND_RED | BACKGROUND_GREEN),
];

pub(crate) fn write_string_with_color(file: OsFile, text: &[u8]) {
    let fd = file.handle();
    let mut text = text;
    let mut i = 0;

    while i < text.len() {
        // Find the escape
        if text[i] != 0o33 {
            i += 1;
            continue;
        }

        // Find the 'm'
        let mut window = &text[i..];
        if window.len() > 8 {
            window = &window[..8];
        }
        let Some(m) = window.iter().position(|&c| c == b'm') else {
            i += 1;
            continue;
        };
        let m = m + i + 1;

        // Find the escape sequence
        let sequence = &text[i..m];
        let Some(&(_, attributes)) =
            WINDOWS_ESCAPE_SEQUENCE_MAP.iter().find(|(escape, _)| escape.as_bytes() == sequence)
        else {
            i += 1;
            continue;
        };

        // Write out the text before the escape sequence
        file.write_string(&text[..i]);

        // Apply the escape sequence
        text = &text[m..];
        i = 0;
        // SAFETY: An invalid handle makes the call fail, which is ignored.
        unsafe { SetConsoleTextAttribute(fd, attributes as u16) };
    }

    // Write out the remaining text
    file.write_string(text);
}
