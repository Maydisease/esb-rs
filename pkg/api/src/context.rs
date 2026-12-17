// Port of the Build API in "pkg/api/api_impl.go".

use std::sync::{Arc, Condvar, Mutex, Weak};

use crate::api_impl::*;
use crate::build::{rebuild_impl, validate_build_options, RebuildArgs, RebuildState};
use crate::plugins::load_plugins;
use crate::serve::{serve_impl, ApiHandler, Hashes, ServeContext};
use crate::watcher::{new_watcher, Watcher};
use crate::*;

#[cfg(not(target_arch = "wasm32"))]
const RECENT_BUILD_TTL: std::time::Duration = std::time::Duration::from_millis(250);

// Avoid allocating a second logger or querying the terminal in silent mode.
fn validation_stderr(log_options: logger::OutputOptions, limit: isize) -> Option<logger::Log> {
    (log_options.log_level < logger::LevelSilent).then(|| stderr_log(log_options, limit))
}

pub(crate) fn context_impl<'a>(
    alloc: arena::Alloc<'a>,
    mut build_opts: BuildOptions,
) -> Result<(Arc<InternalContext>, config::Options<'a>), Vec<Message>> {
    let log_limit = build_opts.log_limit;
    let log_options = logger::OutputOptions {
        include_source: true,
        message_limit: build_opts.log_limit.max(0) as usize,
        color: validate_color(build_opts.color),
        log_level: validate_log_level(build_opts.log_level),
        log_style: validate_log_style(build_opts.log_style),
        path_style: extract_path_style(build_opts.abs_paths, LOG_ABS_PATH),
        overrides: Some(Arc::new(validate_log_overrides(&build_opts.log_override))),
    };

    // Validate that the current working directory is an absolute path
    let abs_working_dir = build_opts.abs_working_dir.clone();
    let real_fs = match fs::real_fs(fs::RealFSOptions {
        abs_working_dir: abs_working_dir.as_bytes().to_vec(),

        // This is a long-lived file system object so do not cache calls to
        // ReadDirectory() (they are normally cached for the duration of a build
        // for performance).
        do_not_cache: true,
        ..Default::default()
    }) {
        Ok(fs) => fs,
        Err(err) => {
            let path_style = log_options.path_style;
            let log = stderr_log(log_options, log_limit);
            log.add_error(None, logger::Range::default(), err.to_string());
            return Err(convert_messages_to_public(logger::Error, &log.done(), path_style));
        }
    };

    // Do not re-evaluate plugins when rebuilding. Also make sure the working
    // directory doesn't change, since breaking that invariant would break the
    // validation that we just did above.
    let caches = Arc::new(cache::make_cache_set());
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, log_options.overrides.clone());
    let plugins = Arc::new(load_plugins(&mut build_opts, real_fs.clone(), log.clone(), caches.clone()));
    let (mut options, entry_points) = validate_build_options(alloc, &build_opts, &log, real_fs.as_ref());
    plugins.finalize_build_options(&mut options, &build_opts);
    if build_opts.abs_working_dir != abs_working_dir {
        panic!("Mutating \"AbsWorkingDir\" is not allowed");
    }

    // If we have errors already, then refuse to build any further. This only
    // happens when the build options themselves contain validation errors.
    let msgs = log.done();
    if log.has_errors() {
        if let Some(stderr) = validation_stderr(log_options, log_limit) {
            // Print all deferred validation log messages to stderr. We defer all log
            // messages that are generated above because warnings are re-printed for
            // every rebuild and we don't want to double-print these warnings for the
            // first build.
            for msg in &msgs {
                stderr.add_msg(msg.clone());
            }
            stderr.done();
        }
        return Err(convert_messages_to_public(logger::Error, &msgs, options.log_path_style));
    }

    build_opts.plugins.clear();
    let args = RebuildArgs {
        caches,
        plugins,
        log_options,
        log_limit,
        log_warnings: msgs,
        entry_points,
        build_opts,
        write_to_stdout: options.write_to_stdout,
        abs_output_dir: options.abs_output_dir.as_bytes().to_vec(),
    };
    Ok((
        Arc::new_cyclic(|weak| InternalContext { weak: weak.clone(), args, real_fs, state: Mutex::default() }),
        options,
    ))
}

#[derive(Default)]
struct BuildInProgress {
    state: Mutex<Option<Arc<RebuildState>>>,
    wait_group: Condvar,
    cancel: Arc<config::CancelFlag>,
}

impl BuildInProgress {
    fn wait(&self) -> Arc<RebuildState> {
        let state = self.state.lock().unwrap();
        self.wait_group.wait_while(state, |s| s.is_none()).unwrap().as_ref().unwrap().clone()
    }
}

pub(crate) struct InternalContext {
    // Note: Watch and serve callbacks must not keep their own context alive.
    weak: Weak<InternalContext>,
    pub args: RebuildArgs,
    real_fs: Arc<dyn fs::FS>,
    state: Mutex<ContextState>,
}

#[derive(Default)]
struct ContextState {
    active_build: Option<Arc<BuildInProgress>>,
    recent_build: Option<Arc<RebuildState>>,
    watcher: Option<Arc<Watcher>>,
    handler: Option<Arc<ApiHandler>>,
    did_dispose: bool,

    // This saves just enough information to be able to compute a useful diff
    // between two sets of output files. That way we don't need to hold both
    // sets of output files in memory at once to compute a diff.
    latest_hashes: Hashes,
}

impl InternalContext {
    pub(crate) fn rebuild_state(&self, initial: Option<config::Options<'_>>) -> Arc<RebuildState> {
        let mut ctx = self.state.lock().unwrap();

        // Ignore disposed contexts
        if ctx.did_dispose {
            return Arc::default();
        }

        // If there's already an active build, just return that build's result
        if let Some(build) = ctx.active_build.clone() {
            drop(ctx);
            return build.wait();
        }

        // Otherwise, start a new build
        let build = Arc::new(BuildInProgress::default());
        ctx.active_build = Some(build.clone());
        let watcher = ctx.watcher.clone();
        let handler = ctx.handler.clone();
        let old_hashes = std::mem::take(&mut ctx.latest_hashes);
        drop(ctx);

        // Do the build without holding the mutex
        let one_shot = initial.is_some();
        let run = |mut options: config::Options<'_>| {
            options.cancel_flag = Some(build.cancel.clone());
            options.watch_mode = watcher.is_some();
            rebuild_impl(&self.args, options, &old_hashes)
        };
        let (state, new_hashes) = if let Some(options) = initial {
            run(options)
        } else {
            // Note: Options contains arena-backed JSX and injected define nodes
            // consumed by scan_bundle. Recreate them from the immutable options
            // after setup, using the original working directory. Only the original
            // validation diagnostics are replayed, and caches survive rebuilds.
            let arena = arena::Arena::new();
            let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
            let (mut options, _) =
                validate_build_options(arena.alloc(), &self.args.build_opts, &log, self.real_fs.as_ref());
            options.plugins.clone_from(&self.args.plugins.plugins);
            run(options)
        };
        if let Some(handler) = handler {
            handler.broadcast_build_result(&state.result, &new_hashes);
        }
        if let Some(watcher) = watcher {
            watcher.set_watch_data(state.watch_data.clone());
        }

        // Store the recent build for the dev server
        let state = Arc::new(state);
        let mut ctx = self.state.lock().unwrap();
        ctx.active_build = None;
        ctx.latest_hashes = new_hashes;
        // Note: A one-shot build is immediately disposed. WebAssembly has no server.
        if !one_shot && !ctx.did_dispose && !cfg!(target_arch = "wasm32") {
            ctx.recent_build = Some(state.clone());
            // Clear the recent build after it goes stale
            #[cfg(not(target_arch = "wasm32"))]
            {
                let weak = self.weak.clone();
                let recent = Arc::downgrade(&state);
                std::thread::spawn(move || {
                    std::thread::sleep(RECENT_BUILD_TTL);
                    if let Some(ctx) = weak.upgrade() {
                        let mut ctx = ctx.state.lock().unwrap();
                        if ctx.recent_build.as_ref().is_some_and(|s| std::ptr::eq(Arc::as_ptr(s), recent.as_ptr())) {
                            ctx.recent_build = None;
                        }
                    }
                });
            }
        }
        drop(ctx);
        *build.state.lock().unwrap() = Some(state.clone());
        build.wait_group.notify_all();
        state
    }

    // This is used by the dev server. The dev server does a rebuild on each
    // incoming request since a) we want incoming requests to always be up to
    // date and b) we don't necessarily know what output paths to even serve
    // without running another build (e.g. the hashes may have changed).
    //
    // However, there is a small period of time where we reuse old build results
    // instead of generating new ones. This is because page loads likely involve
    // multiple requests, and don't want to rebuild separately for each of those
    // requests.
    fn active_build_or_recent_build_or_rebuild(&self) -> BuildResult {
        let ctx = self.state.lock().unwrap();

        // If there's already an active build, wait for it and return that
        if let Some(build) = ctx.active_build.clone() {
            drop(ctx);
            return build.wait().result.clone();
        }

        // Then try to return a recently already-completed build
        if let Some(build) = ctx.recent_build.clone() {
            drop(ctx);
            return build.result.clone();
        }

        // Otherwise, fall back to rebuilding
        drop(ctx);
        self.rebuild()
    }
}

impl BuildContext for InternalContext {
    fn rebuild(&self) -> BuildResult {
        let state = self.rebuild_state(None);
        Arc::try_unwrap(state).map_or_else(|s| s.result.clone(), |s| s.result)
    }

    fn watch(&self, options: WatchOptions) -> Result<(), Error> {
        let mut ctx = self.state.lock().unwrap();

        // Ignore disposed contexts
        if ctx.did_dispose {
            return Err(Arc::new(std::io::Error::other("Cannot watch a disposed context")));
        }
        // Don't allow starting watch mode multiple times
        if ctx.watcher.is_some() {
            return Err(Arc::new(std::io::Error::other("Watch mode has already been enabled")));
        }

        let log = &self.args.log_options;
        let weak = self.weak.clone();
        let watcher = new_watcher(
            self.real_fs.clone(),
            move || weak.upgrade().map(|ctx| ctx.rebuild_state(None).watch_data.clone()).unwrap_or_default(),
            options.delay,
            matches!(log.log_level, logger::LevelInfo | logger::LevelDebug | logger::LevelVerbose),
            log.color,
            log.path_style,
        );

        // Start the file watcher goroutine
        watcher.start()?;
        // All subsequent builds will be watch mode builds
        ctx.watcher = Some(watcher);
        let active = ctx.active_build.clone();
        drop(ctx);

        // Do the first watch mode build on another goroutine
        let weak = self.weak.clone();
        spawn(move || {
            // If there's an active build, then it's not a watch build. Wait for it to
            // finish first so we don't just get this build when we call "Rebuild()".
            if let Some(build) = active {
                build.wait();
            }
            // Trigger a rebuild now that we know all future builds will pick up on
            // our watcher. This build will populate the initial watch data, which is
            // necessary to be able to know what file system changes are relevant.
            if let Some(ctx) = weak.upgrade() {
                ctx.rebuild_state(None);
            }
        });
        Ok(())
    }

    fn serve(&self, options: ServeOptions) -> Result<ServeResult, Error> {
        let mut ctx = self.state.lock().unwrap();
        let weak = self.weak.clone();
        serve_impl(
            ServeContext {
                did_dispose: ctx.did_dispose,
                handler: &mut ctx.handler,
                real_fs: self.real_fs.clone(),
                entry_points: self.args.entry_points.len(),
                write_to_stdout: self.args.write_to_stdout,
                abs_output_dir: self.args.abs_output_dir.clone(),
                public_path: self.args.build_opts.public_path.clone(),
                log_options: self.args.log_options.clone(),
                rebuild: Arc::new(move || {
                    weak.upgrade().map(|ctx| ctx.active_build_or_recent_build_or_rebuild()).unwrap_or_default()
                }),
            },
            options,
        )
    }

    fn cancel(&self) {
        let ctx = self.state.lock().unwrap();
        // Ignore disposed contexts
        if ctx.did_dispose {
            return;
        }

        let build = ctx.active_build.clone();
        drop(ctx);
        if let Some(build) = build {
            // Tell observers to cut this build short
            build.cancel.cancel();
            // Wait for the build to finish before returning
            build.wait();
        }
    }

    fn dispose(&self) {
        // Only dispose once
        let mut ctx = self.state.lock().unwrap();
        if ctx.did_dispose {
            return;
        }
        ctx.did_dispose = true;
        ctx.recent_build = None;
        let build = ctx.active_build.clone();
        let watcher = ctx.watcher.take();
        let handler = ctx.handler.take();
        drop(ctx);

        if let Some(watcher) = watcher {
            watcher.stop();
        }
        if let Some(handler) = handler {
            handler.stop();
        }

        // It's important to wait for the build to finish before returning. The JS
        // API will unregister its callbacks when it returns. If that happens while
        // the build is still in progress, that might cause the JS API to generate
        // errors when we send it events (e.g. when it runs "onEnd" callbacks) that
        // we then print to the terminal, which would be confusing.
        if let Some(build) = build {
            build.wait();
        }

        // Run each "OnDispose" callback on its own goroutine
        for i in 0..self.args.plugins.on_dispose_callbacks.len() {
            let plugins = self.args.plugins.clone();
            spawn(move || (plugins.on_dispose_callbacks[i])());
        }
    }
}

// Note: The single-threaded WebAssembly target must run these callbacks inline.
fn spawn(callback: impl FnOnce() + Send + 'static) {
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(callback);
    #[cfg(target_arch = "wasm32")]
    callback();
}

#[cfg(test)]
#[path = "../tests/context_unit/mod.rs"]
mod tests;
