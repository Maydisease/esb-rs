//! The error values that the Go code passes around. Go compares errors
//! directly against values such as "syscall.ENOENT" and shows the text of
//! "err.Error()" to the user, so both the identity and the text of these
//! errors are part of esbuild's behavior.

use std::fmt;
use std::io;

/// Go's "syscall.Errno"
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Errno(pub i32);

#[cfg(unix)]
mod codes {
    // These are the same on every Unix that Rust supports
    pub const ENOENT: i32 = 2;
    pub const ENOTDIR: i32 = 20;
    pub const EISDIR: i32 = 21;
    pub const EINVAL: i32 = 22;
}

#[cfg(not(unix))]
mod codes {
    // Go's names for Windows errors (from "syscall/zerrors_windows.go")
    pub const ENOENT: i32 = 2; // ERROR_FILE_NOT_FOUND
    pub const ENOTDIR: i32 = 3; // ERROR_PATH_NOT_FOUND

    // Go invents values for the errors that Windows doesn't have. Nothing
    // depends on the exact numbers, only on them being distinct.
    const APPLICATION_ERROR: i32 = 1 << 29;
    pub const EINVAL: i32 = APPLICATION_ERROR + 1;
    pub const EISDIR: i32 = APPLICATION_ERROR + 2;
}

impl Errno {
    pub const ENOENT: Errno = Errno(codes::ENOENT);
    pub const ENOTDIR: Errno = Errno(codes::ENOTDIR);
    pub const EINVAL: Errno = Errno(codes::EINVAL);
    pub const EISDIR: Errno = Errno(codes::EISDIR);
}

impl fmt::Display for Errno {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Go has its own table of messages for each platform. They are the
        // messages from the C library with the first letter in lowercase,
        // so the common ones are listed here and the rest are derived.
        #[cfg(unix)]
        {
            let known = match self.0 {
                1 => "operation not permitted",
                2 => "no such file or directory",
                5 => "input/output error",
                13 => "permission denied",
                17 => "file exists",
                20 => "not a directory",
                21 => "is a directory",
                22 => "invalid argument",
                23 => "too many open files in system",
                24 => "too many open files",
                28 => "no space left on device",
                30 => "read-only file system",
                _ => "",
            };
            if !known.is_empty() {
                return f.write_str(known);
            }
        }

        // The standard library formats this as "Message (os error 123)"
        let text = io::Error::from_raw_os_error(self.0).to_string();
        let text = match text.rfind(" (os error ") {
            Some(i) => &text[..i],
            None => &text[..],
        };
        if cfg!(unix) {
            let mut chars = text.chars();
            if let Some(first) = chars.next() {
                return write!(f, "{}{}", first.to_lowercase(), chars.as_str());
            }
        }
        f.write_str(text)
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Error {
    /// Go's "syscall.Errno"
    Errno(Errno),

    /// Go's "*os.PathError"
    PathError { op: &'static str, path: String, err: Box<Error> },

    /// Go's "*os.SyscallError"
    SyscallError { syscall: &'static str, err: Box<Error> },

    /// The Go code has a single "modKeyUnusable" error value that is compared by identity
    ModKeyUnusable,

    /// Any other error, such as one made with "errors.New"
    Other(String),
}

// The Go code compares errors against "syscall.ENOENT" and so on
pub const ENOENT: Error = Error::Errno(Errno::ENOENT);
pub const ENOTDIR: Error = Error::Errno(Errno::ENOTDIR);
pub const EINVAL: Error = Error::Errno(Errno::EINVAL);

impl Error {
    /// Converts an error from the standard library into what Go would have
    /// returned for the same failed system call
    pub fn from_io(err: &io::Error) -> Error {
        match err.raw_os_error() {
            Some(code) => Error::Errno(Errno(code)),
            None => Error::Other(err.to_string()),
        }
    }

    /// The equivalent of "&os.PathError{Op: op, Path: path, Err: err}"
    pub fn path_error(op: &'static str, path: &str, err: &io::Error) -> Error {
        Error::PathError { op, path: path.to_string(), err: Box::new(Error::from_io(err)) }
    }

    /// The equivalent of this Go code, which unwraps a "*os.PathError":
    ///
    ///   if pathErr, ok := err.(*os.PathError); ok {
    ///     err = pathErr.Unwrap()
    ///   }
    pub fn unwrap_path_error(self) -> Error {
        match self {
            Error::PathError { err, .. } => *err,
            other => other,
        }
    }

    /// The same thing for a "*os.SyscallError"
    pub fn unwrap_syscall_error(self) -> Error {
        match self {
            Error::SyscallError { err, .. } => *err,
            other => other,
        }
    }
}

/// This is the text that Go's "err.Error()" returns
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Errno(errno) => errno.fmt(f),
            Error::PathError { op, path, err } => write!(f, "{op} {path}: {err}"),
            Error::SyscallError { syscall, err } => write!(f, "{syscall}: {err}"),
            Error::ModKeyUnusable => f.write_str("The modification key is unusable"),
            Error::Other(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for Error {}

/// Most file system operations in the Go code return two errors. The
/// canonical error is the one to compare against (it has been unwrapped and
/// normalized across platforms) and the original error is the one to show
/// to the user.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ReadError {
    pub canonical_error: Error,
    pub original_error: Error,
}

impl ReadError {
    /// For the places where the Go code returns the same error twice
    pub fn both(err: Error) -> ReadError {
        ReadError { canonical_error: err.clone(), original_error: err }
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.original_error.fmt(f)
    }
}

impl std::error::Error for ReadError {}
