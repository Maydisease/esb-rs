//! Port of esbuild's Go package "cmd/esbuild".
#![forbid(unsafe_code)]

mod main_impl;
pub use main_impl::{help_text, main_entry};
pub mod service;
pub mod stdio_protocol;
pub mod version;

pub use service::{run_service, run_service_with_io};
pub use stdio_protocol::*;
pub use version::ESBUILD_VERSION;
