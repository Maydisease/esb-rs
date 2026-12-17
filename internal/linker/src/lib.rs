//! Port of esbuild's "internal/linker" package.

mod debug;
#[cfg(test)]
mod graph_pass_tests;
mod linker_codegen;
mod linker_codegen_chunkjs;
mod linker_codegen_chunks;
mod linker_codegen_css;
mod linker_codegen_js;
mod linker_codegen_sourcemap;
#[cfg(test)]
mod linker_codegen_tests;
pub(crate) mod linker_graph;
pub(crate) mod linker_graph_css;
pub(crate) mod linker_graph_match;
pub(crate) mod linker_graph_scan;
pub(crate) mod types;

pub use linker_graph::{link, link_bundle};
pub use linker_graph_scan::ScanStorage;
