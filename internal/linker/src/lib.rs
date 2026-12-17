//! Port of esbuild's "internal/linker" package.

pub(crate) mod linker_graph;
#[allow(dead_code)] // Called by computeChunks.
pub(crate) mod linker_graph_css;
pub(crate) mod linker_graph_match;
pub(crate) mod linker_graph_scan;
pub(crate) mod seam_codegen;
pub(crate) mod types;

pub use linker_graph::link;
pub use linker_graph_scan::ScanStorage;
