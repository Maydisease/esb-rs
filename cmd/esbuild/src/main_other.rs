//! Port of "cmd/esbuild/main_other.go".

use std::fs::File;

// Note: Rust does not have Go's runtime/trace or runtime/pprof payloads.
// Create and truncate the files as in Go, and let their handles close in
// reverse order when the CLI returns, just like the deferred callbacks.
fn create_profile_file(os_args: &[String], path: &[u8], kind: &str) -> Result<File, ()> {
    File::create(fs::os_path(path)).map_err(|err| {
        let err = fs::Error::path_error("open", path, &err);
        #[cfg(unix)]
        if std::str::from_utf8(path).is_err() {
            return print_raw_path_error(os_args, kind, &err);
        }
        logger::print_error_to_stderr(os_args, &format!("Failed to create {kind} file: {err}"));
    })
}

// Note: MsgData.text is UTF-8, but file names in a Unix os.PathError are raw
// bytes. Format the diagnostic with a NUL (impossible in an argument), then
// insert the original error in its place before writing to stderr.
#[cfg(unix)]
fn print_raw_path_error(os_args: &[String], kind: &str, err: &fs::Error) {
    use std::io::Write;
    let options = logger::output_options_for_args(os_args);
    if options.log_level > logger::LevelError {
        return;
    }
    let mut terminal = logger::get_terminal_info(logger::OsFile::Stderr);
    match options.color {
        logger::ColorNever => terminal.use_color_escapes = false,
        logger::ColorAlways => terminal.use_color_escapes = logger::SUPPORTS_COLOR_ESCAPES,
        logger::ColorIfTerminal => {}
    }
    let msg = logger::Msg {
        kind: logger::Error,
        data: logger::MsgData { text: format!("Failed to create {kind} file: \0"), ..Default::default() },
        ..Default::default()
    };
    let mut bytes = msg.to_bytes(&options, terminal);
    let index = bytes.iter().position(|&b| b == 0).unwrap();
    bytes.splice(index..=index, err.to_bytes());
    if options.log_level <= logger::LevelInfo {
        bytes.extend_from_slice(b"1 error\n");
    }
    let _ = std::io::stderr().write_all(&bytes);
}

pub(super) fn create_trace_file(os_args: &[String], trace_file: &[u8]) -> Result<File, ()> {
    create_profile_file(os_args, trace_file, "trace")
}

pub(super) fn create_heap_file(os_args: &[String], heap_file: &[u8]) -> Result<File, ()> {
    create_profile_file(os_args, heap_file, "heap")
}

pub(super) fn create_cpuprofile_file(os_args: &[String], cpuprofile_file: &[u8]) -> Result<File, ()> {
    create_profile_file(os_args, cpuprofile_file, "cpuprofile")
}

pub(super) fn is_serve_unsupported() -> bool {
    false
}
