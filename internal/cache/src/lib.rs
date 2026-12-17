//! Port of esbuild's Go package "internal/cache".

mod cache;
mod cache_fs;

pub use cache::*;
pub use cache_fs::*;
