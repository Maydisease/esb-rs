//! Port of esbuild's "internal/linker" package.

pub(crate) mod types;

mod debug;
mod linker_codegen;
mod linker_codegen_chunkjs;
mod linker_codegen_chunks;
mod linker_codegen_css;
mod linker_codegen_js;
mod linker_codegen_sourcemap;
#[cfg(test)]
mod linker_codegen_tests;
mod seam_graph_pass;
