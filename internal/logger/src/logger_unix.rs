//! Port of esbuild's "internal/logger/logger_darwin.go" and "logger_linux.go".

use std::mem::MaybeUninit;

use crate::{has_no_color_environment_variable, OsFile, TerminalInfo};

pub const SUPPORTS_COLOR_ESCAPES: bool = true;

impl OsFile {
    fn fd(self) -> libc::c_int {
        match self {
            OsFile::Stdin => libc::STDIN_FILENO,
            OsFile::Stdout => libc::STDOUT_FILENO,
            OsFile::Stderr => libc::STDERR_FILENO,
        }
    }
}

pub fn get_terminal_info(file: OsFile) -> TerminalInfo {
    let fd = file.fd();
    let mut info = TerminalInfo::default();

    // Is this file descriptor a terminal?
    let mut termios = MaybeUninit::<libc::termios>::uninit();
    // SAFETY: "tcgetattr" only writes to the provided struct, which is the
    // right size, and "fd" is one of the standard file descriptors.
    if unsafe { libc::tcgetattr(fd, termios.as_mut_ptr()) } == 0 {
        info.is_tty = true;
        info.use_color_escapes = !has_no_color_environment_variable();

        // Get the width of the window
        let mut w = MaybeUninit::<libc::winsize>::zeroed();
        // SAFETY: "TIOCGWINSZ" only writes a "winsize" struct to the provided
        // pointer, which is valid for writes. All-zero bits are a valid
        // "winsize", so reading it afterward is fine even on failure.
        if unsafe { libc::ioctl(fd, libc::TIOCGWINSZ, w.as_mut_ptr()) } == 0 {
            let w = unsafe { w.assume_init() };
            info.width = w.ws_col as isize;
            info.height = w.ws_row as isize;
        }
    }

    info
}

pub(crate) fn write_string_with_color(file: OsFile, text: &[u8]) {
    file.write_string(text);
}
