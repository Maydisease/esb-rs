//! This API exposes the command-line interface for esbuild. It can be used to
//! run esbuild from Rust without the overhead of creating a child process.
//!
//! Example usage (Go):
//!
//! ```go
//! package main
//!
//! import (
//!     "os"
//!
//!     "github.com/evanw/esbuild/pkg/cli"
//! )
//!
//! func main() {
//!     os.Exit(cli.Run(os.Args[1:]))
//! }
//! ```

#![forbid(unsafe_code)]

mod cli;
mod cli_impl;
mod cli_js_table;
mod mangle_cache;

#[cfg(test)]
mod golden_tests;

pub use cli::*;
