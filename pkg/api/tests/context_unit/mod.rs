// Exercise active-build coordination with blocked hooks, so cancellation and
// disposal are tested while a build is actually running.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn wait_until(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for context state");
        std::thread::yield_now();
    }
}

fn test_context(plugin: Plugin) -> Arc<InternalContext> {
    let arena = arena::Arena::new();
    context_impl(
        arena.alloc(),
        BuildOptions {
            stdin: Some(StdinOptions { contents: "console.log(OBJ)".into(), ..Default::default() }),
            define: [("OBJ".into(), r#"{"ok":true}"#.into())].into(),
            mangle_cache: Some(Default::default()),
            plugins: vec![plugin],
            ..Default::default()
        },
    )
    .unwrap()
    .0
}

#[test]
fn concurrent_build_cancel_and_recovery() {
    let (entered, started) = mpsc::channel();
    let (release, go) = mpsc::channel();
    let go = Arc::new(Mutex::new(go));
    let calls = Arc::new(AtomicUsize::new(0));
    let starts = calls.clone();
    let (send, ends) = mpsc::channel();
    let ctx = test_context(Plugin {
        name: "gate".into(),
        setup: Arc::new(move |b| {
            let (entered, go, starts, send) = (entered.clone(), go.clone(), starts.clone(), send.clone());
            b.on_start(move || {
                if starts.fetch_add(1, Ordering::SeqCst) == 0 {
                    entered.send(()).unwrap();
                    go.lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
                }
                (Default::default(), None)
            });
            b.on_end(move |r| {
                send.send(r.errors.len()).unwrap();
                (Default::default(), None)
            });
        }),
    });
    ctx.cancel();
    std::thread::scope(|s| {
        let first = s.spawn(|| ctx.rebuild());
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        let active = ctx.state.lock().unwrap().active_build.clone().unwrap();
        let owners = Arc::strong_count(&active);
        let second = s.spawn(|| ctx.rebuild());
        let via_server = s.spawn(|| ctx.active_build_or_recent_build_or_rebuild());
        wait_until(|| Arc::strong_count(&active) == owners + 2);
        let cancel = s.spawn(|| ctx.cancel());
        wait_until(|| config::CancelFlag::did_cancel(Some(&active.cancel)));
        assert!(!cancel.is_finished());
        release.send(()).unwrap();
        cancel.join().unwrap();
        assert_eq!(ends.try_recv(), Ok(1));
        for h in [first, second, via_server] {
            let result = h.join().unwrap();
            assert_eq!(result.errors.len(), 1);
            assert_eq!(result.errors[0].text, "The build was canceled");
            assert!(result.output_files.is_empty());
            assert!(result.mangle_cache.is_none());
        }
    });
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let next = ctx.rebuild();
    assert!(next.errors.is_empty(), "{:?}", next.errors);
    assert!(next.mangle_cache.is_some());
    assert_eq!(ends.try_recv(), Ok(0));
    assert_eq!(ctx.active_build_or_recent_build_or_rebuild().output_files, next.output_files);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(RECENT_BUILD_TTL, Duration::from_millis(250));
    wait_until(|| ctx.state.lock().unwrap().recent_build.is_none());
    assert_eq!(ctx.active_build_or_recent_build_or_rebuild().output_files, next.output_files);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    ctx.dispose();
    ctx.cancel();
    assert!(ctx.rebuild().output_files.is_empty());
}

#[test]
fn dispose_waits_for_on_end_and_runs_once() {
    let (entered, started) = mpsc::channel();
    let (release, go) = mpsc::channel();
    let go = Arc::new(Mutex::new(go));
    let (tx, rx) = mpsc::channel();
    let ctx = test_context(Plugin {
        name: "dispose".into(),
        setup: Arc::new(move |b| {
            let (entered, go, tx) = (entered.clone(), go.clone(), tx.clone());
            b.on_end(move |_| {
                entered.send(()).unwrap();
                go.lock().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
                (Default::default(), None)
            });
            b.on_dispose(move || tx.send(()).unwrap());
        }),
    });
    std::thread::scope(|s| {
        let build = s.spawn(|| ctx.rebuild());
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        let dispose = s.spawn(|| ctx.dispose());
        wait_until(|| ctx.state.lock().unwrap().did_dispose);
        assert!(!dispose.is_finished());
        assert!(rx.try_recv().is_err());
        ctx.dispose();
        ctx.cancel();
        assert!(ctx.rebuild().output_files.is_empty());
        release.send(()).unwrap();
        dispose.join().unwrap();
        assert_eq!(build.join().unwrap().output_files.len(), 1);
    });
    rx.recv_timeout(Duration::from_secs(10)).unwrap();
    ctx.dispose();
    assert!(ctx.state.lock().unwrap().recent_build.is_none());
    assert_eq!(ctx.watch(Default::default()).unwrap_err().to_string(), "Cannot watch a disposed context");
    assert_eq!(ctx.serve(Default::default()).unwrap_err().to_string(), "Cannot serve a disposed context");
    assert!(rx.try_recv().is_err());
}

#[test]
#[should_panic(expected = "Mutating \"AbsWorkingDir\" is not allowed")]
fn plugins_cannot_change_working_directory() {
    test_context(Plugin {
        name: "cwd".into(),
        setup: Arc::new(|b| b.initial_options.abs_working_dir = "other".into()),
    });
}

#[test]
fn silent_validation_skips_stderr() {
    let make = |log_level| validation_stderr(logger::OutputOptions { log_level, ..Default::default() }, 0);
    assert!(make(logger::LevelWarning).is_some());
    assert!(make(logger::LevelError).is_some());
    assert!(make(logger::LevelSilent).is_none());
}
