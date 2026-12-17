// TODO: Replace these bindings with crate::serve and crate::watcher after
// api_serve_watch merges the ports of serve_other.go, serve_wasm.go and watcher.go.
use crate::{BuildResult, Error, ServeOptions, ServeResult};
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) type Hashes = HashMap<Vec<u8>, String>;
pub(crate) struct ApiHandler;
impl ApiHandler {
    pub(crate) fn broadcast_build_result(&self, _: &BuildResult, _: &Hashes) {}
    pub(crate) fn stop(&self) {}
}

#[allow(dead_code)]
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

pub(crate) fn serve_impl(ctx: ServeContext<'_>, _: ServeOptions) -> Result<ServeResult, Error> {
    let message = if cfg!(target_arch = "wasm32") {
        "The \"serve\" API is not supported when using WebAssembly"
    } else if ctx.did_dispose {
        "Cannot serve a disposed context"
    } else {
        "Serve mode is unavailable until api_serve_watch is merged"
    };
    Err(Arc::new(std::io::Error::other(message)))
}

pub(crate) struct Watcher;

pub(crate) fn new_watcher(
    _: Arc<dyn fs::FS>,
    _: impl Fn() -> Arc<fs::WatchData> + Send + Sync + 'static,
    _: isize,
    _: bool,
    _: logger::UseColor,
    _: logger::PathStyle,
) -> Arc<Watcher> {
    Arc::new(Watcher)
}

impl Watcher {
    pub(crate) fn start(self: &Arc<Self>) -> Result<(), Error> {
        Err(Arc::new(std::io::Error::other("Watch mode is unavailable until api_serve_watch is merged")))
    }
    pub(crate) fn stop(&self) {}
    pub(crate) fn set_watch_data(&self, _: Arc<fs::WatchData>) {}
}
