//! Port of "cmd/esbuild/main_wasm.go".

use std::fs::File;

// Remove this code from the WebAssembly binary to reduce size. This only removes 0.4mb of stuff.

pub(super) fn create_trace_file(os_args: &[String], _trace_file: &[u8]) -> Result<File, ()> {
    logger::print_error_to_stderr(os_args, "The \"--trace\" flag is not supported when using WebAssembly");
    Err(())
}

pub(super) fn create_heap_file(os_args: &[String], _heap_file: &[u8]) -> Result<File, ()> {
    logger::print_error_to_stderr(os_args, "The \"--heap\" flag is not supported when using WebAssembly");
    Err(())
}

pub(super) fn create_cpuprofile_file(os_args: &[String], _cpuprofile_file: &[u8]) -> Result<File, ()> {
    logger::print_error_to_stderr(os_args, "The \"--cpuprofile\" flag is not supported when using WebAssembly");
    Err(())
}

pub(super) fn is_serve_unsupported() -> bool {
    true
}
