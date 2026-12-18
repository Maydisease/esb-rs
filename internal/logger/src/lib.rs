//! Port of esbuild's Go package "internal/logger".
//!
//! Logging is either done to stderr (via "new_stderr_log") or to an in-memory
//! array (via "new_defer_log"). In-memory arrays are used to capture messages
//! from parsing individual files because during incremental builds, log
//! messages for a given file can be replayed from memory if the file ends up
//! not being reparsed.
//!
//! Errors are streamed asynchronously as they happen, each error contains the
//! contents of the line with the error, and the error count is limited by
//! default.

use std::any::Any;
use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::Write;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use go_std::utf8;
pub use go_std::SharedBytes;

mod msg_ids;
mod style;
mod style_clang;
mod style_default;
mod style_visualstudio;
mod vs_ids;

// Go has separate "logger_darwin.go" and "logger_linux.go" files that only
// differ in the name of an ioctl constant. Every other Unix uses "other".
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[path = "logger_unix.rs"]
mod platform;
#[cfg(windows)]
#[path = "logger_windows.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
#[path = "logger_other.rs"]
mod platform;

pub use msg_ids::*;
use platform::write_string_with_color;
pub use platform::{get_terminal_info, SUPPORTS_COLOR_ESCAPES};
pub use style::LogStyle;

// Go constants are package-level names (e.g. "logger.LevelInfo"). Enum
// variants keep their Go names and are re-exported here so that they can be
// referred to the same way (e.g. "logger::LevelInfo").
pub use APIKind::*;
pub use DeferLogKind::*;
pub use LogLevel::*;
pub use LogStyle::*;
pub use MsgKind::*;
pub use PathStyle::*;
pub use UseColor::*;

const DEFAULT_TERMINAL_WIDTH: isize = 80;

/// The equivalent of Go's "map[MsgID]LogLevel", where "None" is a nil map.
pub type Overrides = Option<Arc<HashMap<MsgID, LogLevel>>>;

/// Like the Go version, this is a bundle of closures that can be cheaply
/// copied around and that all refer to the same underlying log.
#[derive(Clone)]
pub struct Log {
    pub add_msg: Arc<dyn Fn(Msg) + Send + Sync>,
    pub has_errors: Arc<dyn Fn() -> bool + Send + Sync>,
    pub peek: Arc<dyn Fn() -> Vec<Msg> + Send + Sync>,

    pub done: Arc<dyn Fn() -> Vec<Msg> + Send + Sync>,

    pub level: LogLevel,
    pub overrides: Overrides,
}

#[repr(i8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub enum LogLevel {
    #[default]
    LevelNone,
    LevelVerbose,
    LevelDebug,
    LevelInfo,
    LevelWarning,
    LevelError,
    LevelSilent,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub enum MsgKind {
    #[default]
    Error,
    Warning,
    Info,
    Note,
    Debug,
    Verbose,
}

impl MsgKind {
    pub fn string(self) -> &'static str {
        match self {
            MsgKind::Error => "ERROR",
            MsgKind::Warning => "WARNING",
            MsgKind::Info => "INFO",
            MsgKind::Note => "NOTE",
            MsgKind::Debug => "DEBUG",
            MsgKind::Verbose => "VERBOSE",
        }
    }

    pub fn icon(self) -> &'static str {
        // Special-case Windows command prompt, which only supports a few characters
        if is_probably_windows_command_prompt() {
            return match self {
                MsgKind::Error => "X",
                MsgKind::Warning => "▲",
                MsgKind::Info => "►",
                MsgKind::Note => "→",
                MsgKind::Debug => "●",
                MsgKind::Verbose => "♦",
            };
        }

        match self {
            MsgKind::Error => "✘",
            MsgKind::Warning => "▲",
            MsgKind::Info => "▶",
            MsgKind::Note => "→",
            MsgKind::Debug => "●",
            MsgKind::Verbose => "⬥",
        }
    }
}

fn is_probably_windows_command_prompt() -> bool {
    static IS_PROBABLY_CMD: OnceLock<bool> = OnceLock::new();

    // Assume we are running in Windows Command Prompt if we're on Windows. If
    // so, we can't use emoji because it won't be supported. Except we can
    // still use emoji if the WT_SESSION environment variable is present
    // because that means we're running in the new Windows Terminal instead.
    *IS_PROBABLY_CMD.get_or_init(|| cfg!(windows) && std::env::var_os("WT_SESSION").is_none())
}

#[derive(Clone, Default, Debug)]
pub struct Msg {
    pub notes: Vec<MsgData>,
    pub plugin_name: String,
    pub data: MsgData,
    pub kind: MsgKind,
    pub id: MsgID,
}

#[derive(Clone, Default)]
pub struct MsgData {
    /// Optional user-specified data that is passed through unmodified
    pub user_detail: Option<Arc<dyn Any + Send + Sync>>,

    pub location: Option<Box<MsgLocation>>,
    pub text: String,

    pub disable_maximum_width: bool,
}

impl fmt::Debug for MsgData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MsgData")
            .field("user_detail", &self.user_detail.as_ref().map(|_| "..."))
            .field("location", &self.location)
            .field("text", &self.text)
            .field("disable_maximum_width", &self.disable_maximum_width)
            .finish()
    }
}

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct MsgLocation {
    pub file: PrettyPaths,
    pub namespace: String,

    /// This is a substring of the source file, so like the source file it's
    /// a sequence of bytes and not necessarily valid UTF-8. "column" and
    /// "length" are byte offsets into it.
    pub line_text: SharedBytes,

    pub suggestion: String,
    pub line: isize,   // 1-based
    pub column: isize, // 0-based, in bytes
    pub length: isize, // in bytes
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct Loc {
    /// This is the 0-based index of this location from the start of the file, in bytes
    pub start: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct Range {
    pub loc: Loc,
    pub len: i32,
}

impl Range {
    #[inline]
    pub fn end(self) -> i32 {
        self.loc.start + self.len
    }

    pub fn expand_by(&mut self, b: Range) {
        if self.len == 0 {
            *self = b;
        } else {
            let mut end = self.end();
            let n = b.end();
            if n > end {
                end = n;
            }
            if b.loc.start < self.loc.start {
                self.loc.start = b.loc.start;
            }
            self.len = end - self.loc.start;
        }
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct Span {
    pub text: String,
    pub range: Range,
}

// This is the ordering used by Go's "SortableMsgs" type
fn msg_less(ai: &Msg, aj: &Msg) -> bool {
    let (ai_loc, aj_loc) = match (&ai.data.location, &aj.data.location) {
        (Some(ai_loc), Some(aj_loc)) => (ai_loc, aj_loc),
        (ai_loc, aj_loc) => return ai_loc.is_none() && aj_loc.is_some(),
    };
    if ai_loc.file != aj_loc.file {
        return ai_loc.file.abs < aj_loc.file.abs
            || (ai_loc.file.abs == aj_loc.file.abs && ai_loc.file.rel < aj_loc.file.rel);
    }
    if ai_loc.line != aj_loc.line {
        return ai_loc.line < aj_loc.line;
    }
    if ai_loc.column != aj_loc.column {
        return ai_loc.column < aj_loc.column;
    }
    if ai.kind != aj.kind {
        return ai.kind < aj.kind;
    }
    ai.data.text < aj.data.text
}

/// Go's "sort.Stable(SortableMsgs(msgs))"
pub fn sort_msgs_stable(msgs: &mut [Msg]) {
    msgs.sort_by(|a, b| {
        if msg_less(a, b) {
            std::cmp::Ordering::Less
        } else if msg_less(b, a) {
            std::cmp::Ordering::Greater
        } else {
            std::cmp::Ordering::Equal
        }
    });
}

/// This is used to represent both file system paths (Namespace == "file") and
/// abstract module paths (Namespace != "file"). Abstract module paths represent
/// "virtual modules" when used for an input file and "package paths" when used
/// to represent an external module.
#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct Path {
    pub text: Vec<u8>,
    pub namespace: String,

    /// This feature was added to support ancient CSS libraries that append things
    /// like "?#iefix" and "#icons" to some of their import paths as a hack for IE6.
    /// The intent is for these suffix parts to be ignored but passed through to
    /// the output. This is supported by other bundlers, so we also support this.
    pub ignored_suffix: String,

    /// Import attributes (the "with" keyword after an import) can affect path
    /// resolution. In other words, two paths in the same file that are otherwise
    /// equal but that have different import attributes may resolve to different
    /// paths.
    pub import_attributes: ImportAttributes,

    pub flags: PathFlags,
}

/// We rely on paths as map keys. The Go version packs these import attributes
/// into a string because Go only implements hash codes for certain types. The
/// packed form is kept here so that paths hash and compare the same way.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct ImportAttributes {
    packed_data: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct ImportAttribute {
    pub key: String,
    pub value: String,
}

impl ImportAttributes {
    /// This returns a sorted array instead of a map to make determinism easier
    pub fn decode_into_array(&self) -> Vec<ImportAttribute> {
        let mut result = Vec::new();
        let mut bytes = &self.packed_data[..];
        while !bytes.is_empty() {
            let kn = 4 + u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            let k = String::from_utf8_lossy(&bytes[4..kn]).into_owned();
            bytes = &bytes[kn..];
            let vn = 4 + u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
            let v = String::from_utf8_lossy(&bytes[4..vn]).into_owned();
            bytes = &bytes[vn..];
            result.push(ImportAttribute { key: k, value: v });
        }
        result
    }

    pub fn decode_into_map(&self) -> HashMap<String, String> {
        self.decode_into_array().into_iter().map(|attr| (attr.key, attr.value)).collect()
    }
}

pub fn encode_import_attributes(value: &HashMap<String, String>) -> ImportAttributes {
    if value.is_empty() {
        return ImportAttributes::default();
    }
    let mut keys: Vec<&String> = value.keys().collect();
    keys.sort();
    let mut sb = Vec::new();
    for k in keys {
        let v = &value[k];
        sb.extend_from_slice(&(k.len() as u32).to_le_bytes());
        sb.extend_from_slice(k.as_bytes());
        sb.extend_from_slice(&(v.len() as u32).to_le_bytes());
        sb.extend_from_slice(v.as_bytes());
    }
    ImportAttributes { packed_data: sb }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct PathFlags(pub u8);

/// This corresponds to a value of "false' in the "browser" package.json field
pub const PATH_DISABLED: PathFlags = PathFlags(1 << 0);

impl Path {
    pub fn is_disabled(&self) -> bool {
        (self.flags.0 & PATH_DISABLED.0) != 0
    }
}

#[cfg_attr(not(any(target_os = "macos", target_os = "linux", windows)), allow(dead_code))]
fn has_no_color_environment_variable() -> bool {
    static NO_COLOR_RESULT: OnceLock<bool> = OnceLock::new();

    // Read "NO_COLOR" from the environment. This is a convention that some
    // software follows. See https://no-color.org/ for more information.
    *NO_COLOR_RESULT.get_or_init(|| std::env::var_os("NO_COLOR").is_some())
}

/// This has a custom implementation instead of using the platform's path
/// functions because it should work the same on Unix and Windows. These names
/// end up in the generated output and the generated output should not depend
/// on the OS.
#[allow(clippy::almost_complete_range)] // The Go code excludes "z", see below
pub fn platform_independent_path_dir_base_ext(path: &str) -> (&str, &str, &str) {
    let mut path = path;
    let mut dir = "";
    let mut base;
    let mut ext = "";
    let mut abs_root_slash = usize::MAX;

    // Make sure we don't strip off the slash for the root of the file system
    let bytes = path.as_bytes();
    if !bytes.is_empty() && (bytes[0] == b'/' || bytes[0] == b'\\') {
        abs_root_slash = 0; // Unix
    } else if bytes.len() > 2 && bytes[1] == b':' && (bytes[2] == b'/' || bytes[2] == b'\\') {
        // Note: The upper bound for lowercase letters excludes "z". That's
        // what the Go code does, so it's preserved here.
        let c = bytes[0];
        if (b'a'..b'z').contains(&c) || c.is_ascii_uppercase() {
            abs_root_slash = 2; // Windows
        }
    }

    loop {
        // Stop if there are no more slashes
        let Some(i) = path.rfind(['/', '\\']) else {
            base = path;
            break;
        };

        // Stop if we found a non-trailing slash
        if i == abs_root_slash {
            (dir, base) = (&path[..i + 1], &path[i + 1..]);
            break;
        }
        if i + 1 != path.len() {
            (dir, base) = (&path[..i], &path[i + 1..]);
            break;
        }

        // Ignore trailing slashes
        path = &path[..i];
    }

    // Strip off the extension
    if let Some(mut dot) = base.rfind('.') {
        ext = &base[dot..];

        // We default to the "local-css" loader for ".module.css" files. Make sure
        // the string names generated by this don't all have "_module_" in them.
        if ext == ".css" {
            if let Some(dot2) = base[..dot].rfind('.') {
                if &base[dot2..] == ".module.css" {
                    dot = dot2;
                    ext = &base[dot..];
                }
            }
        }

        base = &base[..dot];
    }
    (dir, base, ext)
}

#[derive(Clone, PartialEq, Eq, Hash, Default, Debug)]
pub struct PrettyPaths {
    /// This option exists to help people that run esbuild in many different
    /// directories and want a unified way of reporting file paths. It avoids
    /// needing to code to convert from relative paths back to absolute paths
    /// to find the original file. It means builds are not reproducible across
    /// machines, however.
    pub abs: String,

    /// This is a mostly platform-independent path. It's relative to the current
    /// working directory and always uses standard path separators. This is the
    /// default behavior since it leads to reproducible builds across machines.
    ///
    /// Note that these paths still use the original case of the path, so they may
    /// still work differently on file systems that are case-insensitive vs.
    /// case-sensitive.
    pub rel: String,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum PathStyle {
    #[default]
    RelPath,
    AbsPath,
}

impl PrettyPaths {
    pub fn select(&self, style: PathStyle) -> &str {
        if style == PathStyle::AbsPath {
            return &self.abs;
        }
        &self.rel
    }
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct Source {
    /// This is used for error messages and the metadata JSON file.
    pub pretty_paths: PrettyPaths,

    /// An identifier that is mixed in to automatically-generated symbol names to
    /// improve readability. For example, if the identifier is "util" then the
    /// symbol for an "export default" statement will be called "util_default".
    pub identifier_name: String,

    /// Like a Go string, this is a sequence of bytes that isn't necessarily
    /// valid UTF-8 (e.g. for files loaded with the "binary" loader).
    pub contents: SharedBytes,

    /// This is used as a unique key to identify this source file. It should never
    /// be shown to the user (e.g. never print this to the terminal).
    ///
    /// If it's marked as an absolute path, it's a platform-dependent path that
    /// includes environment-specific things such as Windows backslash path
    /// separators and potentially the user's home directory. Only use this for
    /// passing to syscalls for reading and writing to the file system. Do not
    /// include this in any output data.
    ///
    /// If it's marked as not an absolute path, it's an opaque string that is used
    /// to refer to an automatically-generated module.
    pub key_path: Path,

    pub index: u32,
}

impl Source {
    pub fn text_for_range(&self, r: Range) -> &[u8] {
        &self.contents[r.loc.start as usize..(r.loc.start + r.len) as usize]
    }

    pub fn loc_before_whitespace(&self, mut loc: Loc) -> Loc {
        while loc.start > 0 {
            let (c, width) = utf8::decode_last_rune(&self.contents[..loc.start as usize]);
            if c != ' ' && c != '\t' && c != '\r' && c != '\n' {
                break;
            }
            loc.start -= width as i32;
        }
        loc
    }

    pub fn range_of_operator_before(&self, loc: Loc, op: &str) -> Range {
        let text = &self.contents[..loc.start as usize];
        let needle = op.as_bytes();
        #[cfg(not(feature = "wasm-slim"))]
        let found = memchr::memmem::rfind(text, needle);
        #[cfg(feature = "wasm-slim")]
        let found =
            if needle.is_empty() { Some(text.len()) } else { text.windows(needle.len()).rposition(|w| w == needle) };
        if let Some(index) = found {
            return Range { loc: Loc { start: index as i32 }, len: op.len() as i32 };
        }
        Range { loc, len: 0 }
    }

    pub fn range_of_operator_after(&self, loc: Loc, op: &str) -> Range {
        let text = &self.contents[loc.start as usize..];
        let needle = op.as_bytes();
        #[cfg(not(feature = "wasm-slim"))]
        let found = memchr::memmem::find(text, needle);
        #[cfg(feature = "wasm-slim")]
        let found = if needle.is_empty() { Some(0) } else { text.windows(needle.len()).position(|w| w == needle) };
        if let Some(index) = found {
            return Range { loc: Loc { start: loc.start + index as i32 }, len: op.len() as i32 };
        }
        Range { loc, len: 0 }
    }

    pub fn range_of_string(&self, loc: Loc) -> Range {
        let text = &self.contents[loc.start as usize..];
        if text.is_empty() {
            return Range { loc, len: 0 };
        }

        let quote = text[0];
        if quote == b'"' || quote == b'\'' {
            // Search for the matching quote character
            let mut i = 1;
            while i < text.len() {
                let c = text[i];
                if c == quote {
                    return Range { loc, len: (i + 1) as i32 };
                } else if c == b'\\' {
                    i += 1;
                }
                i += 1;
            }
        }

        if quote == b'`' {
            // Search for the matching quote character
            let mut i = 1;
            while i < text.len() {
                let c = text[i];
                if c == quote {
                    return Range { loc, len: (i + 1) as i32 };
                } else if c == b'\\' {
                    i += 1;
                } else if c == b'$' && i + 1 < text.len() && text[i + 1] == b'{' {
                    break; // Only return the range for no-substitution template literals
                }
                i += 1;
            }
        }

        Range { loc, len: 0 }
    }

    pub fn range_of_number(&self, loc: Loc) -> Range {
        let text = &self.contents[loc.start as usize..];
        let mut r = Range { loc, len: 0 };

        if !text.is_empty() && text[0].is_ascii_digit() {
            r.len = 1;
            while (r.len as usize) < text.len() {
                let c = text[r.len as usize];
                if !c.is_ascii_alphanumeric() && c != b'.' && c != b'_' {
                    break;
                }
                r.len += 1;
            }
        }
        r
    }

    pub fn range_of_legacy_octal_escape(&self, loc: Loc) -> Range {
        let text = &self.contents[loc.start as usize..];
        let mut r = Range { loc, len: 0 };

        if text.len() >= 2 && text[0] == b'\\' {
            r.len = 2;
            while r.len < 4 && (r.len as usize) < text.len() {
                let c = text[r.len as usize];
                if !c.is_ascii_digit() {
                    break;
                }
                r.len += 1;
            }
        }
        r
    }

    pub fn comment_text_without_indent(&self, r: Range) -> Cow<'_, [u8]> {
        let text = &self.contents[r.loc.start as usize..r.end() as usize];
        if text.len() < 2 || !text.starts_with(b"/*") {
            return Cow::Borrowed(text);
        }
        let mut prefix = &self.contents[..r.loc.start as usize];

        // Figure out the initial indent
        let mut indent = 0;
        while !prefix.is_empty() {
            let (c, size) = utf8::decode_last_rune(prefix);
            if matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}') {
                break;
            }
            prefix = &prefix[..prefix.len() - size];
            indent += 1;
        }

        // Split the comment into lines
        let mut lines: Vec<&[u8]> = Vec::new();
        let mut start = 0;
        for (i, c) in utf8::runes(text) {
            match c {
                '\r' | '\n' => {
                    // Don't double-append for Windows style "\r\n" newlines
                    if start <= i {
                        lines.push(&text[start..i]);
                    }

                    start = i + 1;

                    // Ignore the second part of Windows style "\r\n" newlines
                    if c == '\r' && start < text.len() && text[start] == b'\n' {
                        start += 1;
                    }
                }

                '\u{2028}' | '\u{2029}' => {
                    lines.push(&text[start..i]);
                    start = i + 3;
                }

                _ => {}
            }
        }
        lines.push(&text[start..]);

        // Find the minimum indent over all lines after the first line
        for line in &lines[1..] {
            let mut line_indent = 0;
            for &c in line.iter() {
                if c != b' ' && c != b'\t' {
                    break;
                }
                line_indent += 1;
            }
            if indent > line_indent {
                indent = line_indent;
            }
        }

        // Trim the indent off of all lines after the first line
        for (i, line) in lines.iter_mut().enumerate() {
            if i > 0 {
                *line = &line[indent..];
            }
        }
        Cow::Owned(lines.join(&b'\n'))
    }
}

fn plural(prefix: &str, count: usize, shown: usize, some_are_missing: bool) -> String {
    let mut text = if count == 1 { format!("{count} {prefix}") } else { format!("{count} {prefix}s") };
    if shown < count {
        text = format!("{shown} of {text}");
    } else if some_are_missing && count > 1 {
        text = format!("all {text}");
    }
    text
}

fn error_and_warning_summary(errors: usize, warnings: usize, shown_errors: usize, shown_warnings: usize) -> String {
    let some_are_missing = shown_warnings < warnings || shown_errors < errors;
    if errors == 0 {
        plural("warning", warnings, shown_warnings, some_are_missing)
    } else if warnings == 0 {
        plural("error", errors, shown_errors, some_are_missing)
    } else {
        format!(
            "{} and {}",
            plural("warning", warnings, shown_warnings, some_are_missing),
            plural("error", errors, shown_errors, some_are_missing)
        )
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum APIKind {
    #[default]
    GoAPI,
    CLIAPI,
    JSAPI,
}

// This can be used to customize error messages for the current API kind
static API: AtomicU8 = AtomicU8::new(APIKind::GoAPI as u8);

pub fn api() -> APIKind {
    match API.load(Ordering::Relaxed) {
        1 => APIKind::CLIAPI,
        2 => APIKind::JSAPI,
        _ => APIKind::GoAPI,
    }
}

pub fn set_api(kind: APIKind) {
    API.store(kind as u8, Ordering::Relaxed);
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct TerminalInfo {
    pub is_tty: bool,
    pub use_color_escapes: bool,
    pub width: isize,
    pub height: isize,
}

/// The standard streams, which are the only files the Go code ever passes to
/// this package (as "os.Stdin", "os.Stdout", and "os.Stderr").
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum OsFile {
    Stdin,
    Stdout,
    Stderr,
}

impl OsFile {
    // Go's standard streams are unbuffered, so flush after every write
    pub(crate) fn write_string(self, text: &[u8]) {
        match self {
            OsFile::Stdin => {}
            OsFile::Stdout => {
                let mut stdout = std::io::stdout().lock();
                let _ = stdout.write_all(text);
                let _ = stdout.flush();
            }
            OsFile::Stderr => {
                let mut stderr = std::io::stderr().lock();
                let _ = stderr.write_all(text);
                let _ = stderr.flush();
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct StderrLogState {
    msgs: Vec<Msg>,
    errors: usize,
    warnings: usize,
    shown_errors: usize,
    shown_warnings: usize,
    has_errors: bool,
    remaining_messages_before_limit: usize,
    deferred_warnings: VecDeque<Msg>,
}

impl StderrLogState {
    fn finalize_log(&mut self, options: &OutputOptions, terminal_info: TerminalInfo) {
        // Print the deferred warning now if there was no error after all
        while self.remaining_messages_before_limit > 0 {
            let Some(warning) = self.deferred_warnings.pop_front() else { break };
            self.shown_warnings += 1;
            write_string_with_color(OsFile::Stderr, &warning.to_bytes(options, terminal_info));
            self.remaining_messages_before_limit -= 1;
        }

        // Print out a summary
        if options.message_limit > 0 && self.errors + self.warnings > options.message_limit {
            write_string_with_color(
                OsFile::Stderr,
                format!(
                    "{} shown (disable the message limit with --log-limit=0)\n",
                    error_and_warning_summary(self.errors, self.warnings, self.shown_errors, self.shown_warnings)
                )
                .as_bytes(),
            );
        } else if options.log_level <= LogLevel::LevelInfo && (self.warnings != 0 || self.errors != 0) {
            write_string_with_color(
                OsFile::Stderr,
                format!(
                    "{}\n",
                    error_and_warning_summary(self.errors, self.warnings, self.shown_errors, self.shown_warnings)
                )
                .as_bytes(),
            );
        }
    }
}

pub fn new_stderr_log(options: OutputOptions) -> Log {
    let mut terminal_info = get_terminal_info(OsFile::Stderr);
    let mut remaining_messages_before_limit = options.message_limit;
    if remaining_messages_before_limit == 0 {
        remaining_messages_before_limit = 0x7FFFFFFF;
    }

    match options.color {
        UseColor::ColorNever => terminal_info.use_color_escapes = false,
        UseColor::ColorAlways => terminal_info.use_color_escapes = SUPPORTS_COLOR_ESCAPES,
        UseColor::ColorIfTerminal => {}
    }

    let state = Arc::new(Mutex::new(StderrLogState {
        msgs: Vec::new(),
        errors: 0,
        warnings: 0,
        shown_errors: 0,
        shown_warnings: 0,
        has_errors: false,
        remaining_messages_before_limit,
        deferred_warnings: VecDeque::new(),
    }));
    let options = Arc::new(options);

    Log {
        level: options.log_level,
        overrides: options.overrides.clone(),

        add_msg: {
            let state = state.clone();
            let options = options.clone();
            Arc::new(move |msg: Msg| {
                let mut state = lock(&state);
                let state = &mut *state;

                match msg.kind {
                    MsgKind::Verbose => {
                        if options.log_level <= LogLevel::LevelVerbose {
                            write_string_with_color(OsFile::Stderr, &msg.to_bytes(&options, terminal_info));
                        }
                    }

                    MsgKind::Debug => {
                        if options.log_level <= LogLevel::LevelDebug {
                            write_string_with_color(OsFile::Stderr, &msg.to_bytes(&options, terminal_info));
                        }
                    }

                    MsgKind::Info => {
                        if options.log_level <= LogLevel::LevelInfo {
                            write_string_with_color(OsFile::Stderr, &msg.to_bytes(&options, terminal_info));
                        }
                    }

                    MsgKind::Error => {
                        state.has_errors = true;
                        if options.log_level <= LogLevel::LevelError {
                            state.errors += 1;
                        }
                    }

                    MsgKind::Warning => {
                        if options.log_level <= LogLevel::LevelWarning {
                            state.warnings += 1;
                        }
                    }

                    MsgKind::Note => {}
                }

                // Be silent if we're past the limit so we don't flood the terminal
                if state.remaining_messages_before_limit == 0 {
                    state.msgs.push(msg);
                    return;
                }

                match msg.kind {
                    MsgKind::Error => {
                        if options.log_level <= LogLevel::LevelError {
                            state.shown_errors += 1;
                            write_string_with_color(OsFile::Stderr, &msg.to_bytes(&options, terminal_info));
                            state.remaining_messages_before_limit -= 1;
                        }
                    }

                    MsgKind::Warning => {
                        if options.log_level <= LogLevel::LevelWarning {
                            if state.remaining_messages_before_limit > options.message_limit.div_ceil(2) {
                                state.shown_warnings += 1;
                                write_string_with_color(OsFile::Stderr, &msg.to_bytes(&options, terminal_info));
                                state.remaining_messages_before_limit -= 1;
                            } else {
                                // If we have less than half of the slots left, wait for potential
                                // future errors instead of using up all of the slots with warnings.
                                // We want the log for a failed build to always have at least one
                                // error in it.
                                state.deferred_warnings.push_back(msg.clone());
                            }
                        }
                    }

                    _ => {}
                }

                state.msgs.push(msg);
            })
        },

        has_errors: {
            let state = state.clone();
            Arc::new(move || lock(&state).has_errors)
        },

        peek: {
            let state = state.clone();
            Arc::new(move || {
                let mut state = lock(&state);
                sort_msgs_stable(&mut state.msgs);
                state.msgs.clone()
            })
        },

        done: Arc::new(move || {
            let mut state = lock(&state);
            state.finalize_log(&options, terminal_info);
            sort_msgs_stable(&mut state.msgs);
            state.msgs.clone()
        }),
    }
}

pub fn print_error_to_stderr(os_args: &[String], text: &str) {
    print_message_to_stderr(
        os_args,
        Msg {
            kind: MsgKind::Error,
            data: MsgData { text: text.to_string(), ..Default::default() },
            ..Default::default()
        },
    );
}

pub fn print_error_with_note_to_stderr(os_args: &[String], text: &str, note: &str) {
    let mut msg = Msg {
        kind: MsgKind::Error,
        data: MsgData { text: text.to_string(), ..Default::default() },
        ..Default::default()
    };
    if !note.is_empty() {
        msg.notes = vec![MsgData { text: note.to_string(), ..Default::default() }];
    }
    print_message_to_stderr(os_args, msg);
}

pub fn output_options_for_args(os_args: &[String]) -> OutputOptions {
    let mut options = OutputOptions { include_source: true, ..Default::default() };

    // Implement a mini argument parser so these options always work even if we
    // haven't yet gotten to the general-purpose argument parsing code
    for arg in os_args {
        match arg.as_str() {
            "--color=false" => options.color = UseColor::ColorNever,
            "--color=true" | "--color" => options.color = UseColor::ColorAlways,

            "--log-level=info" => options.log_level = LogLevel::LevelInfo,
            "--log-level=warning" => options.log_level = LogLevel::LevelWarning,
            "--log-level=error" => options.log_level = LogLevel::LevelError,
            "--log-level=silent" => options.log_level = LogLevel::LevelSilent,

            // Note: The Go code really does match "--log-level=" instead of
            // "--log-style=" for these two, so that's preserved here.
            "--log-style=default" => options.log_style = LogStyle::StyleDefault,
            "--log-level=clang" => options.log_style = LogStyle::StyleClang,
            "--log-level=visualstudio" => options.log_style = LogStyle::StyleVisualStudio,

            _ => {}
        }
    }

    options
}

pub fn print_message_to_stderr(os_args: &[String], msg: Msg) {
    let log = new_stderr_log(output_options_for_args(os_args));
    log.add_msg(msg);
    log.done();
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Colors {
    pub reset: &'static str,
    pub bold: &'static str,
    pub dim: &'static str,
    pub underline: &'static str,

    pub red: &'static str,
    pub green: &'static str,
    pub blue: &'static str,

    pub cyan: &'static str,
    pub magenta: &'static str,
    pub yellow: &'static str,

    pub red_bg_red: &'static str,
    pub red_bg_white: &'static str,
    pub green_bg_green: &'static str,
    pub green_bg_white: &'static str,
    pub blue_bg_blue: &'static str,
    pub blue_bg_white: &'static str,

    pub cyan_bg_cyan: &'static str,
    pub cyan_bg_black: &'static str,
    pub magenta_bg_magenta: &'static str,
    pub magenta_bg_black: &'static str,
    pub yellow_bg_yellow: &'static str,
    pub yellow_bg_black: &'static str,
}

pub const TERMINAL_COLORS: Colors = Colors {
    reset: "\x1b[0m",
    bold: "\x1b[1m",
    dim: "\x1b[37m",
    underline: "\x1b[4m",

    red: "\x1b[31m",
    green: "\x1b[32m",
    blue: "\x1b[34m",

    cyan: "\x1b[36m",
    magenta: "\x1b[35m",
    yellow: "\x1b[33m",

    red_bg_red: "\x1b[41;31m",
    red_bg_white: "\x1b[41;97m",
    green_bg_green: "\x1b[42;32m",
    green_bg_white: "\x1b[42;97m",
    blue_bg_blue: "\x1b[44;34m",
    blue_bg_white: "\x1b[44;97m",

    cyan_bg_cyan: "\x1b[46;36m",
    cyan_bg_black: "\x1b[46;30m",
    magenta_bg_magenta: "\x1b[45;35m",
    magenta_bg_black: "\x1b[45;30m",
    yellow_bg_yellow: "\x1b[43;33m",
    yellow_bg_black: "\x1b[43;30m",
};

pub fn print_text(file: OsFile, level: LogLevel, os_args: &[String], callback: impl FnOnce(Colors) -> String) {
    let options = output_options_for_args(os_args);

    // Skip logging these if these logs are disabled
    if options.log_level > level {
        return;
    }

    print_text_with_color(file, options.color, callback);
}

pub fn print_text_with_color(file: OsFile, use_color: UseColor, callback: impl FnOnce(Colors) -> String) {
    print_bytes_with_color(file, use_color, |colors| callback(colors).into_bytes());
}

// This is "print_text_with_color" for text that may not be valid UTF-8
fn print_bytes_with_color(file: OsFile, use_color: UseColor, callback: impl FnOnce(Colors) -> Vec<u8>) {
    let use_color_escapes = match use_color {
        UseColor::ColorNever => false,
        UseColor::ColorAlways => SUPPORTS_COLOR_ESCAPES,
        UseColor::ColorIfTerminal => get_terminal_info(file).use_color_escapes,
    };

    let colors = if use_color_escapes { TERMINAL_COLORS } else { Colors::default() };
    write_string_with_color(file, &callback(colors));
}

#[derive(Clone, Default, Debug)]
pub struct SummaryTableEntry {
    pub dir: String,
    pub base: String,
    pub size: String,
    pub bytes: usize,
    pub is_source_map: bool,
}

pub type SummaryTable = Vec<SummaryTableEntry>;

// This is the ordering used by Go's "SummaryTable" type
fn summary_table_less(ti: &SummaryTableEntry, tj: &SummaryTableEntry) -> bool {
    // Sort source maps last
    if !ti.is_source_map && tj.is_source_map {
        return true;
    }
    if ti.is_source_map && !tj.is_source_map {
        return false;
    }

    // Sort by size first
    if ti.bytes > tj.bytes {
        return true;
    }
    if ti.bytes < tj.bytes {
        return false;
    }

    // Sort alphabetically by directory first
    if ti.dir < tj.dir {
        return true;
    }
    if ti.dir > tj.dir {
        return false;
    }

    // Then sort alphabetically by file name
    ti.base < tj.base
}

// Show a warning icon next to output files that are 1mb or larger
const SIZE_WARNING_THRESHOLD: usize = 1024 * 1024;

pub fn print_summary(use_color: UseColor, table: SummaryTable, start: Option<Instant>) {
    // Paths are truncated at byte offsets, which can split a multi-byte
    // character in half. Go writes those bytes out as-is, so this does too.
    print_bytes_with_color(OsFile::Stderr, use_color, |colors| {
        let info = get_terminal_info(OsFile::Stderr);
        summary_text(colors, table, start, info, is_probably_windows_command_prompt())
    });
}

fn summary_text(
    colors: Colors,
    mut table: SummaryTable,
    start: Option<Instant>,
    info: TerminalInfo,
    is_probably_windows_command_prompt: bool,
) -> Vec<u8> {
    let mut sb: Vec<u8> = Vec::new();

    if !table.is_empty() {
        // Truncate the table in case it's really long
        let mut max_length = info.height / 2;
        if info.height == 0 {
            max_length = 20;
        } else if max_length < 5 {
            max_length = 5;
        }
        let max_length = max_length as usize;
        let length = table.len();
        table.sort_by(|a, b| {
            if summary_table_less(a, b) {
                std::cmp::Ordering::Less
            } else if summary_table_less(b, a) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        if length > max_length {
            table.truncate(max_length);
        }

        // Compute the maximum width of the size column
        let spacing_between_columns = 2;
        let mut has_size_warning = false;
        let mut max_path: isize = 0;
        let mut max_size: isize = 0;
        for entry in &table {
            let path = (entry.dir.len() + entry.base.len()) as isize;
            let size = (entry.size.len() + spacing_between_columns) as isize;
            if path > max_path {
                max_path = path;
            }
            if size > max_size {
                max_size = size;
            }
            if !entry.is_source_map && entry.bytes >= SIZE_WARNING_THRESHOLD {
                has_size_warning = true;
            }
        }

        let margin = "  ";
        let mut layout_width = info.width;
        if layout_width < 1 {
            layout_width = DEFAULT_TERMINAL_WIDTH;
        }
        layout_width -= 2 * margin.len() as isize;
        if has_size_warning {
            // Add space for the warning icon
            layout_width -= 2;
        }
        if layout_width > max_path + max_size {
            layout_width = max_path + max_size;
        }
        sb.push(b'\n');

        for entry in &table {
            let mut dir: Cow<[u8]> = Cow::Borrowed(entry.dir.as_bytes());
            let mut base: Cow<[u8]> = Cow::Borrowed(entry.base.as_bytes());
            let path_width = layout_width - max_size;

            // Truncate the path with "..." to fit on one line
            if (dir.len() + base.len()) as isize > path_width {
                // Trim the directory from the front, leaving the trailing slash
                if !dir.is_empty() {
                    let mut n = path_width - base.len() as isize - 3;
                    if n < 1 {
                        n = 1;
                    }
                    let mut trimmed = b"...".to_vec();
                    trimmed.extend_from_slice(&dir[dir.len() - n as usize..]);
                    dir = Cow::Owned(trimmed);
                }

                // Trim the file name from the back
                if (dir.len() + base.len()) as isize > path_width {
                    let mut n = path_width - dir.len() as isize - 3;
                    if n < 0 {
                        n = 0;
                    }
                    let mut trimmed = base[..n as usize].to_vec();
                    trimmed.extend_from_slice(b"...");
                    base = Cow::Owned(trimmed);
                }
            }

            let mut spacer = layout_width - entry.size.len() as isize - dir.len() as isize - base.len() as isize;
            if spacer < 0 {
                spacer = 0;
            }

            // Put a warning next to the size if it's above a certain threshold
            let mut size_color = colors.cyan;
            let mut size_warning = "";
            if !entry.is_source_map && entry.bytes >= SIZE_WARNING_THRESHOLD {
                size_color = colors.yellow;

                // Emoji don't work in Windows Command Prompt
                if !is_probably_windows_command_prompt {
                    size_warning = " ⚠️";
                }
            }

            sb.extend_from_slice(margin.as_bytes());
            sb.extend_from_slice(colors.dim.as_bytes());
            sb.extend_from_slice(&dir);
            sb.extend_from_slice(colors.reset.as_bytes());
            sb.extend_from_slice(colors.bold.as_bytes());
            sb.extend_from_slice(&base);
            sb.extend_from_slice(colors.reset.as_bytes());
            sb.extend_from_slice(" ".repeat(spacer as usize).as_bytes());
            sb.extend_from_slice(size_color.as_bytes());
            sb.extend_from_slice(entry.size.as_bytes());
            sb.extend_from_slice(size_warning.as_bytes());
            sb.extend_from_slice(colors.reset.as_bytes());
            sb.push(b'\n');
        }

        // Say how many remaining files are not shown
        if length > max_length {
            let plural = if length == max_length + 1 { "" } else { "s" };
            sb.extend_from_slice(
                format!(
                    "{}{}...and {} more output file{}...{}\n",
                    margin,
                    colors.dim,
                    length - max_length,
                    plural,
                    colors.reset
                )
                .as_bytes(),
            );
        }
    }
    sb.push(b'\n');

    // Emoji don't work in Windows Command Prompt
    let lightning_symbol = if is_probably_windows_command_prompt { "" } else { "⚡ " };

    // Printing the time taken is optional
    if let Some(start) = start {
        sb.extend_from_slice(
            format!("{}{}Done in {}ms{}\n", lightning_symbol, colors.green, start.elapsed().as_millis(), colors.reset)
                .as_bytes(),
        );
    }

    sb
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum DeferLogKind {
    #[default]
    DeferLogAll,
    DeferLogNoVerboseOrDebug,
}

pub fn new_defer_log(kind: DeferLogKind, overrides: Overrides) -> Log {
    struct DeferLogState {
        msgs: Vec<Msg>,
        has_errors: bool,
    }

    let state = Arc::new(Mutex::new(DeferLogState { msgs: Vec::new(), has_errors: false }));

    Log {
        level: LogLevel::LevelInfo,
        overrides,

        add_msg: {
            let state = state.clone();
            Arc::new(move |msg: Msg| {
                if kind == DeferLogKind::DeferLogNoVerboseOrDebug
                    && (msg.kind == MsgKind::Verbose || msg.kind == MsgKind::Debug)
                {
                    return;
                }
                let mut state = lock(&state);
                if msg.kind == MsgKind::Error {
                    state.has_errors = true;
                }
                state.msgs.push(msg);
            })
        },

        has_errors: {
            let state = state.clone();
            Arc::new(move || lock(&state).has_errors)
        },

        peek: {
            let state = state.clone();
            Arc::new(move || lock(&state).msgs.clone())
        },

        done: Arc::new(move || {
            let mut state = lock(&state);
            sort_msgs_stable(&mut state.msgs);
            state.msgs.clone()
        }),
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum UseColor {
    #[default]
    ColorIfTerminal,
    ColorNever,
    ColorAlways,
}

#[derive(Clone, Default, Debug)]
pub struct OutputOptions {
    pub message_limit: usize,
    pub include_source: bool,
    pub color: UseColor,
    pub log_level: LogLevel,
    pub log_style: LogStyle,
    pub path_style: PathStyle,
    pub overrides: Overrides,
}

impl Msg {
    /// The formatted message as the exact bytes that Go's "Msg.String" would
    /// return. This can contain invalid UTF-8 because it includes text from
    /// the source file, which may be truncated in the middle of a character.
    pub fn to_bytes(&self, options: &OutputOptions, terminal_info: TerminalInfo) -> Vec<u8> {
        match options.log_style {
            LogStyle::StyleClang => style_clang::msg_to_string_clang(self, options, terminal_info),
            LogStyle::StyleVisualStudio => {
                style_visualstudio::msg_to_string_visual_studio(self, options, terminal_info)
            }
            LogStyle::StyleDefault => style_default::msg_to_string_default(self, options, terminal_info),
        }
    }

    /// Go's "Msg.String", with any invalid UTF-8 replaced by U+FFFD.
    pub fn string(&self, options: &OutputOptions, terminal_info: TerminalInfo) -> String {
        let bytes = self.to_bytes(options, terminal_info);
        String::from_utf8(bytes).unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned())
    }
}

// The number of margin characters in addition to the line number
const EXTRA_MARGIN_CHARS: isize = 9;

/// It's not common for large files to have many warnings. But when it happens,
/// we want to make sure that it's not too slow. Source code locations are
/// represented as byte offsets for compactness but transforming these to
/// line/column locations for warning messages requires scanning through the
/// file. A naive approach for this would cause O(n^2) scanning time for n
/// warnings distributed throughout the file.
///
/// Warnings are typically generated sequentially as the file is scanned. So
/// one way of optimizing this is to just start scanning from where we left
/// off last time instead of always starting from the beginning of the file.
/// That's what this object does.
///
/// Another option could be to eagerly populate an array of line/column offsets
/// and then use binary search for each query. This might slow down the common
/// case of a file with only at most a few warnings though, so think before
/// optimizing too much. Performance in the zero or one warning case is by far
/// the most important.
#[derive(Clone, Default, Debug)]
pub struct LineColumnTracker {
    contents: SharedBytes,
    pretty_paths: PrettyPaths,
    offset: i32,
    line: i32,
    line_start: i32,
    line_end: i32,
    has_line_start: bool,
    has_line_end: bool,
    has_source: bool,
}

pub fn make_line_column_tracker(source: Option<&Source>) -> LineColumnTracker {
    let Some(source) = source else {
        return LineColumnTracker { has_source: false, ..Default::default() };
    };

    LineColumnTracker {
        contents: source.contents.clone(),
        pretty_paths: source.pretty_paths.clone(),
        has_line_start: true,
        has_source: true,
        ..Default::default()
    }
}

impl LineColumnTracker {
    pub fn msg_data(&mut self, r: Range, text: impl Into<String>) -> MsgData {
        MsgData { text: text.into(), location: self.msg_location_or_nil(r), ..Default::default() }
    }

    fn scan_to(&mut self, offset: i32) {
        let contents = &self.contents[..];
        let mut i = self.offset;

        // Scan forward
        if i < offset {
            let n = contents.len() as i32;
            let limit = offset.min(n);
            // Fast SIMD scan over bytes before the final UTF-8 character boundary.
            // Only '\n', '\r', and 0xE2 (lead byte of U+2028/U+2029) can end a line.
            let mut fast_end = limit as usize;
            if fast_end > i as usize && fast_end < contents.len() && (contents[fast_end] & 0xC0) == 0x80 {
                // Step back to the start of the multi-byte UTF-8 sequence straddling `limit`
                let min_pos = (i as usize).max(fast_end.saturating_sub(3));
                while fast_end > min_pos && (contents[fast_end] & 0xC0) == 0x80 {
                    fast_end -= 1;
                }
            }
            while (i as usize) < fast_end {
                let slice = &contents[i as usize..fast_end];
                let Some(rel) = go_std::memchr::memchr3(b'\n', b'\r', 0xE2, slice) else {
                    i = fast_end as i32;
                    break;
                };
                i += rel as i32;
                let b = contents[i as usize];
                if b == b'\n' {
                    i += 1;
                    self.has_line_start = true;
                    self.has_line_end = false;
                    self.line_start = i;
                    if i == 1 || contents[(i - 2) as usize] != b'\r' {
                        self.line += 1;
                    }
                } else if b == b'\r' {
                    i += 1;
                    self.has_line_start = true;
                    self.has_line_end = false;
                    self.line_start = i;
                    self.line += 1;
                } else {
                    let (r, size) = utf8::decode_rune(&contents[i as usize..]);
                    i += size as i32;
                    if matches!(r, '\u{2028}' | '\u{2029}') {
                        self.has_line_start = true;
                        self.has_line_end = false;
                        self.line_start = i;
                        self.line += 1;
                    }
                }
            }
            while i < offset {
                let (r, size) = utf8::decode_rune(&contents[i as usize..]);
                let size = size as i32;
                i += size;

                match r {
                    '\n' => {
                        self.has_line_start = true;
                        self.has_line_end = false;
                        self.line_start = i;
                        if i == size || contents[(i - size - 1) as usize] != b'\r' {
                            self.line += 1;
                        }
                    }

                    '\r' | '\u{2028}' | '\u{2029}' => {
                        self.has_line_start = true;
                        self.has_line_end = false;
                        self.line_start = i;
                        self.line += 1;
                    }

                    _ => {}
                }

                // Note: The Go code loops forever if the offset is past the end
                // of the file. Stopping at the end of the file is the only
                // deliberate difference here.
                if size == 0 {
                    break;
                }
            }
            self.offset = i;
            return;
        }

        // Scan backward
        if i > offset {
            loop {
                let (r, size) = utf8::decode_last_rune(&contents[..i as usize]);
                let size = size as i32;
                i -= size;

                match r {
                    '\n' => {
                        self.has_line_start = false;
                        self.has_line_end = true;
                        self.line_end = i;
                        if i == 0 || contents[(i - 1) as usize] != b'\r' {
                            self.line -= 1;
                        }
                    }

                    '\r' | '\u{2028}' | '\u{2029}' => {
                        self.has_line_start = false;
                        self.has_line_end = true;
                        self.line_end = i;
                        self.line -= 1;
                    }

                    _ => {}
                }

                if i <= offset || size == 0 {
                    self.offset = i;
                    return;
                }
            }
        }
    }

    /// Returns "(line_count, column_count, line_start, line_end)"
    fn compute_line_and_column(&mut self, offset: i32) -> (isize, isize, usize, usize) {
        self.scan_to(offset);

        // Scan for the start of the line
        if !self.has_line_start {
            let contents = &self.contents[..];
            let mut i = self.offset;
            while i > 0 {
                let (r, size) = utf8::decode_last_rune(&contents[..i as usize]);
                if matches!(r, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    break;
                }
                i -= size as i32;
            }
            self.has_line_start = true;
            self.line_start = i;
        }

        // Scan for the end of the line
        if !self.has_line_end {
            let contents = &self.contents[..];
            let mut i = self.offset;
            let n = contents.len() as i32;
            while i < n {
                let (r, size) = utf8::decode_rune(&contents[i as usize..]);
                if matches!(r, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                    break;
                }
                i += size as i32;
            }
            self.has_line_end = true;
            self.line_end = i;
        }

        (
            self.line as isize,
            offset as isize - self.line_start as isize,
            self.line_start as usize,
            self.line_end as usize,
        )
    }

    /// In Go this can also be called on a nil tracker. Use "Option::and_then"
    /// for that case.
    pub fn msg_location_or_nil(&mut self, r: Range) -> Option<Box<MsgLocation>> {
        if !self.has_source {
            return None;
        }

        // Convert the index into a line and column number
        let (line_count, column_count, line_start, line_end) = self.compute_line_and_column(r.loc.start);

        Some(Box::new(MsgLocation {
            file: self.pretty_paths.clone(),
            line: line_count + 1, // 0-based to 1-based
            column: column_count,
            length: r.len as isize,
            line_text: self.contents.slice(line_start..line_end),
            ..Default::default()
        }))
    }
}

// The Go code calls this method on a tracker that may be nil
fn msg_data_for_tracker(tracker: Option<&mut LineColumnTracker>, r: Range, text: String) -> MsgData {
    MsgData { text, location: tracker.and_then(|tracker| tracker.msg_location_or_nil(r)), ..Default::default() }
}

impl Log {
    #[inline]
    pub fn add_msg(&self, msg: Msg) {
        (self.add_msg)(msg)
    }

    #[inline]
    pub fn has_errors(&self) -> bool {
        (self.has_errors)()
    }

    #[inline]
    pub fn peek(&self) -> Vec<Msg> {
        (self.peek)()
    }

    #[inline]
    pub fn done(&self) -> Vec<Msg> {
        (self.done)()
    }

    pub fn add_error(&self, tracker: Option<&mut LineColumnTracker>, r: Range, text: impl Into<String>) {
        self.add_msg(Msg {
            kind: MsgKind::Error,
            data: msg_data_for_tracker(tracker, r, text.into()),
            ..Default::default()
        });
    }

    #[cfg_attr(feature = "wasm-slim", inline(always))]
    pub fn add_id(
        &self,
        id: MsgID,
        kind: MsgKind,
        tracker: Option<&mut LineColumnTracker>,
        r: Range,
        text: impl Into<String>,
    ) {
        #[cfg(feature = "wasm-slim")]
        if kind != MsgKind::Error {
            return;
        }
        if let Some(kind) = allow_override(&self.overrides, id, kind) {
            self.add_msg(Msg { id, kind, data: msg_data_for_tracker(tracker, r, text.into()), ..Default::default() });
        }
    }

    pub fn add_error_with_notes(
        &self,
        tracker: Option<&mut LineColumnTracker>,
        r: Range,
        text: impl Into<String>,
        notes: Vec<MsgData>,
    ) {
        self.add_msg(Msg {
            kind: MsgKind::Error,
            data: msg_data_for_tracker(tracker, r, text.into()),
            notes,
            ..Default::default()
        });
    }

    #[cfg_attr(feature = "wasm-slim", inline(always))]
    pub fn add_id_with_notes(
        &self,
        id: MsgID,
        kind: MsgKind,
        tracker: Option<&mut LineColumnTracker>,
        r: Range,
        text: impl Into<String>,
        notes: Vec<MsgData>,
    ) {
        #[cfg(feature = "wasm-slim")]
        if kind != MsgKind::Error {
            return;
        }
        if let Some(kind) = allow_override(&self.overrides, id, kind) {
            self.add_msg(Msg {
                id,
                kind,
                data: msg_data_for_tracker(tracker, r, text.into()),
                notes,
                ..Default::default()
            });
        }
    }

    #[cfg_attr(feature = "wasm-slim", inline(always))]
    pub fn add_msg_id(&self, id: MsgID, mut msg: Msg) {
        #[cfg(feature = "wasm-slim")]
        if msg.kind != MsgKind::Error {
            return;
        }
        if let Some(kind) = allow_override(&self.overrides, id, msg.kind) {
            msg.id = id;
            msg.kind = kind;
            self.add_msg(msg);
        }
    }
}

fn allow_override(overrides: &Overrides, id: MsgID, kind: MsgKind) -> Option<MsgKind> {
    if let Some(&log_level) = overrides.as_ref().and_then(|overrides| overrides.get(&id)) {
        return match log_level {
            LogLevel::LevelVerbose => Some(MsgKind::Verbose),
            LogLevel::LevelDebug => Some(MsgKind::Debug),
            LogLevel::LevelInfo => Some(MsgKind::Info),
            LogLevel::LevelWarning => Some(MsgKind::Warning),
            LogLevel::LevelError => Some(MsgKind::Error),

            // Setting the log level to "silent" silences this log message
            _ => None,
        };
    }
    Some(kind)
}

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct StringInJSTableEntry {
    inner_line: i32,
    inner_column: i32,
    inner_loc: Loc,
    outer_loc: Loc,
}

/// For Yarn PnP we sometimes parse JSON embedded in a JS string. This generates
/// a table that remaps locations inside the embedded JSON string literal into
/// locations in the actual JS file, which makes them easier to understand.
pub fn generate_string_in_js_table(
    outer_contents: &[u8],
    outer_string_literal_loc: Loc,
    inner_contents: &[u8],
) -> Vec<StringInJSTableEntry> {
    let mut table: Vec<StringInJSTableEntry> = Vec::new();
    let mut i: i32 = 0;
    let n = inner_contents.len() as i32;
    let mut line: i32 = 1;
    let mut column: i32 = 0;
    let mut loc = Loc { start: outer_string_literal_loc.start + 1 };

    while i < n {
        // Ignore line continuations. A line continuation is not an escaped newline.
        loop {
            let (c, _) = utf8::decode_rune(&outer_contents[loc.start as usize..]);
            if c != '\\' {
                break;
            }
            let (c, width) = utf8::decode_rune(&outer_contents[(loc.start + 1) as usize..]);
            if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                loc.start += 1 + width as i32;
                if c == '\r' && outer_contents[loc.start as usize] == b'\n' {
                    // Make sure Windows CRLF counts as a single newline
                    loc.start += 1;
                }
                continue;
            }
            break;
        }

        let (c, width) = utf8::decode_rune(&inner_contents[i as usize..]);

        // Compress the table using run-length encoding
        table.push(StringInJSTableEntry {
            inner_line: line,
            inner_column: column,
            inner_loc: Loc { start: i },
            outer_loc: loc,
        });
        if table.len() > 1 {
            let last = table[table.len() - 2];
            if line == last.inner_line && loc.start - column == last.outer_loc.start - last.inner_column {
                table.pop();
            }
        }

        // Advance the inner line/column
        match c {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => {
                line += 1;
                column = 0;

                // Handle newlines on Windows
                if c == '\r' && i + 1 < n && inner_contents[(i + 1) as usize] == b'\n' {
                    i += 1;
                }
            }

            _ => column += width as i32,
        }
        i += width as i32;

        // Advance the outer loc, assuming the string syntax is already valid
        let (c, width) = utf8::decode_rune(&outer_contents[loc.start as usize..]);
        if c == '\r' && outer_contents[(loc.start + 1) as usize] == b'\n' {
            // Handle newlines on Windows in template literal strings
            loc.start += 2;
        } else if c != '\\' {
            loc.start += width as i32;
        } else {
            // Handle an escape sequence
            let (c, width) = utf8::decode_rune(&outer_contents[(loc.start + 1) as usize..]);
            match c {
                'x' => {
                    // 2-digit hexadecimal
                    loc.start += 1 + 2;
                }

                'u' => {
                    loc.start += 1;
                    if outer_contents[loc.start as usize] == b'{' {
                        // Variable-length
                        while outer_contents[loc.start as usize] != b'}' {
                            loc.start += 1;
                        }
                        loc.start += 1;
                    } else {
                        // Fixed-length
                        loc.start += 4;
                    }
                }

                '\n' | '\r' | '\u{2028}' | '\u{2029}' => {
                    // This will be handled by the next iteration
                }

                _ => loc.start += 1 + width as i32,
            }
        }
    }

    table
}

pub fn remap_string_in_js_loc(table: &[StringInJSTableEntry], inner_loc: Loc) -> Loc {
    let mut count = table.len();
    let mut index = 0;

    // Binary search to find the previous entry
    while count > 0 {
        let step = count / 2;
        let i = index + step;
        if i + 1 < table.len() {
            let entry = table[i + 1];
            if entry.inner_loc.start < inner_loc.start {
                index = i + 1;
                count -= step + 1;
                continue;
            }
        }
        count = step;
    }

    let mut entry = table[index];
    entry.outer_loc.start += inner_loc.start - entry.inner_loc.start; // Undo run-length compression
    entry.outer_loc
}

/// The Go version captures a pointer to the outer tracker. Trackers are only
/// a cache of where the last lookup ended up, so this takes one by value
/// (usually a clone) and keeps it behind a lock instead.
pub fn new_string_in_js_log(mut log: Log, outer_tracker: LineColumnTracker, table: Vec<StringInJSTableEntry>) -> Log {
    let old_add_msg = log.add_msg.clone();
    let outer_tracker = Mutex::new(outer_tracker);

    fn remap_line_and_column_to_loc(table: &[StringInJSTableEntry], line: i32, column: i32) -> Loc {
        let mut count = table.len();
        let mut index = 0;

        // Binary search to find the previous entry
        while count > 0 {
            let step = count / 2;
            let i = index + step;
            if i + 1 < table.len() {
                let entry = table[i + 1];
                if entry.inner_line < line || (entry.inner_line == line && entry.inner_column < column) {
                    index = i + 1;
                    count -= step + 1;
                    continue;
                }
            }
            count = step;
        }

        let mut entry = table[index];
        entry.outer_loc.start += column - entry.inner_column; // Undo run-length compression
        entry.outer_loc
    }

    let remap_data = move |mut data: MsgData| -> MsgData {
        let Some(location) = &data.location else {
            return data;
        };

        // Generate a range in the outer source using the line/column/length in the inner source
        let mut r =
            Range { loc: remap_line_and_column_to_loc(&table, location.line as i32, location.column as i32), len: 0 };
        if location.length != 0 {
            r.len =
                remap_line_and_column_to_loc(&table, location.line as i32, (location.column + location.length) as i32)
                    .start
                    - r.loc.start;
        }

        // Use that range to look up the line in the outer source
        let mut new_location = lock(&outer_tracker).msg_location_or_nil(r);
        if let Some(new_location) = &mut new_location {
            new_location.suggestion = location.suggestion.clone();
        }
        data.location = new_location;
        data
    };

    log.add_msg = Arc::new(move |mut msg: Msg| {
        msg.data = remap_data(std::mem::take(&mut msg.data));
        for note in msg.notes.iter_mut() {
            *note = remap_data(std::mem::take(note));
        }
        old_add_msg(msg);
    });

    log
}
