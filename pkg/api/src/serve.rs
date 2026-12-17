// Port of pkg/api/serve_other.go and pkg/api/serve_wasm.go.
//
// This file implements the "Serve()" function in esbuild's public API. It
// provides a basic web server that can serve a directory tree over HTTP. When
// a directory is visited the "index.html" will be served if present, otherwise
// esbuild will automatically generate a directory listing page with links for
// each file in the directory. If there is a build configured that generates
// output files, those output files are not written to disk but are instead
// "overlaid" virtually on top of the real file system. The server responds to
// HTTP requests for output files from the build with the latest in-memory
// build results.

#![allow(dead_code)] // TODO: Connect to internalContext when api_impl.go is ported.

use std::collections::HashMap;
use std::sync::Arc;

use crate::{BuildResult, Error, ServeOptions, ServeResult};

// Note: The context owns the handler slot and holds its mutex during serve_impl().
// Pass just the fields used here and the activeBuildOrRecentBuildOrRebuild
// callback so the server doesn't need to own a reference to the entire context.
pub(crate) struct ServeContext<'a> {
    pub did_dispose: bool,
    pub handler: &'a mut Option<Arc<ApiHandler>>,
    pub real_fs: Arc<dyn fs::FS>,
    pub entry_points: usize,
    pub write_to_stdout: bool,
    pub abs_output_dir: Vec<u8>,
    pub public_path: String,
    pub log_options: logger::OutputOptions,
    pub rebuild: Arc<dyn Fn() -> BuildResult + Send + Sync>,
}

pub(crate) type Hashes = HashMap<Vec<u8>, String>;

// Remove the serve API in the WebAssembly build. This removes 2.7mb of stuff.
#[cfg(target_arch = "wasm32")]
pub(crate) fn serve_impl(_: ServeContext<'_>, _: ServeOptions) -> Result<ServeResult, Error> {
    // Note: Use the requested wording here. The pinned Go file says "when using WebAssembly".
    Err(Arc::new(std::io::Error::other("The \"serve\" API is not supported in WebAssembly")))
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct ApiHandler;

#[cfg(target_arch = "wasm32")]
impl ApiHandler {
    pub(crate) fn broadcast_build_result(&self, _: &BuildResult, _: &Hashes) {}
    pub(crate) fn stop(&self) {}
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "serve_other.rs"]
mod native;
#[cfg(not(target_arch = "wasm32"))]
#[allow(unused_imports)]
pub(crate) use native::*;
