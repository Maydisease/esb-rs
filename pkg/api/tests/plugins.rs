//! Replay the public plugin, resolve and context transcripts from plugins_test.go.

use std::fmt::Write;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use esbuild_api::*;

mod common;
use common::*;

fn message(text: &str) -> Message {
    Message { text: text.into(), ..Default::default() }
}

fn error(text: &'static str) -> Option<Error> {
    Some(Arc::new(std::io::Error::other(text)))
}

fn data(value: &Option<PluginData>) -> &str {
    value.as_ref().and_then(|v| v.downcast_ref::<&str>().copied()).unwrap_or("<nil>")
}

#[derive(Default, Clone)]
struct Trace(Arc<Mutex<String>>);

impl Trace {
    fn event(&self, text: impl AsRef<str>) {
        writeln!(self.0.lock().unwrap(), "{}", text.as_ref()).unwrap();
    }
}

fn probes(resolve: &ResolveCallback, trace: &Trace) {
    for kind in [
        ResolveNone,
        ResolveEntryPoint,
        ResolveJSImportStatement,
        ResolveJSRequireCall,
        ResolveJSDynamicImport,
        ResolveJSRequireResolve,
        ResolveCSSImportRule,
        ResolveCSSComposesFrom,
        ResolveCSSURLToken,
    ] {
        let r = resolve(
            "probe",
            ResolveOptions {
                kind,
                importer: "importer".into(),
                namespace: "probe".into(),
                with: [("key".into(), "attr".into())].into(),
                plugin_data: Some(Arc::new("data")),
                ..Default::default()
            },
        );
        trace.event(format!(
            "result {} {} {} {} {} {} {} {}",
            r.path,
            r.namespace,
            r.suffix,
            r.external,
            r.side_effects,
            data(&r.plugin_data),
            messages(&r.errors),
            messages(&r.warnings)
        ));
    }
    for path in ["missing", "external-package", "probe-error"] {
        let r = resolve(
            path,
            ResolveOptions { kind: ResolveJSRequireCall, plugin_name: "override".into(), ..Default::default() },
        );
        trace.event(format!("result {} {} {} {}", r.path, r.external, r.side_effects, messages(&r.errors)));
    }
}

fn setup(b: &mut PluginBuild<'_>, mode: &'static str, events: &Trace, disposed: mpsc::Sender<()>) {
    events.event(format!("setup {}", b.resolve("x", ResolveOptions::default()).errors[0].text));
    b.initial_options.bundle = true;
    b.initial_options.plugins.clear();
    b.initial_options.external = vec!["external-package".into()];
    if mode == "bad-config" {
        b.initial_options.tsconfig_raw = "{".into();
    }
    let trace = events.clone();
    let resolve = b.resolve.clone();
    b.on_start(move || {
        trace.event("start");
        if mode == "bad-config" {
            let r = resolve("probe", ResolveOptions { kind: ResolveEntryPoint, ..Default::default() });
            trace.event(format!("config {} {}", messages(&r.errors), messages(&r.warnings)));
        }
        if mode == "probes" {
            probes(&resolve, &trace)
        }
        let mut result = OnStartResult { warnings: vec![message("started")], ..Default::default() };
        match mode {
            "start-throw" => return (result, error("start failed")),
            "start-error" => result.errors.push(message("bad start")),
            _ => {}
        }
        (result, None)
    });
    let trace = events.clone();
    b.on_resolve(OnResolveOptions { filter: "^probe$".into(), namespace: "probe".into() }, move |a| {
        trace.event(format!(
            "probe {} {} {} {} {} {}",
            a.kind as u8,
            a.path,
            a.importer,
            a.namespace,
            a.with["key"],
            data(&a.plugin_data)
        ));
        (
            OnResolveResult {
                path: "found".into(),
                namespace: "inner".into(),
                suffix: "#suffix".into(),
                side_effects: SideEffectsFalse,
                plugin_data: Some(Arc::new("returned")),
                warnings: vec![message("resolved")],
                ..Default::default()
            },
            None,
        )
    });
    b.on_resolve(OnResolveOptions { filter: "^probe-error$".into(), ..Default::default() }, |_| {
        (OnResolveResult { plugin_name: "override-name".into(), ..Default::default() }, error("probe failed"))
    });
    let filter = match mode {
        "bad-resolve-filter" => "(",
        "no-resolve-filter" => "",
        _ => "^virtual$",
    };
    let trace = events.clone();
    b.on_resolve(OnResolveOptions { filter: filter.into(), ..Default::default() }, move |a| {
        trace.event(format!(
            "resolve {} {} {} {} {}",
            a.kind as u8,
            a.path,
            a.importer,
            a.namespace,
            a.with.get("key").map_or("", String::as_str)
        ));
        let mut result = OnResolveResult {
            path: "value".into(),
            namespace: "memory".into(),
            suffix: "?query".into(),
            plugin_data: Some(Arc::new("to-load")),
            watch_files: Some(vec!["".into(), "absent".into()]),
            watch_dirs: Some(vec!["absent-dir".into()]),
            ..Default::default()
        };
        match mode {
            "hash" => result.suffix = "#".into(),
            "bad-suffix" => result.suffix = "é\n".into(),
            "resolve-throw" => {
                return (
                    OnResolveResult { plugin_name: "override".into(), suffix: "bad".into(), ..Default::default() },
                    error("resolve failed"),
                )
            }
            "resolve-error" => result.errors.push(message("bad resolve")),
            "namespace" => {
                result = OnResolveResult { namespace: "ns".into(), suffix: "?also".into(), ..Default::default() }
            }
            "suffix" => result = OnResolveResult { suffix: "?".into(), ..Default::default() },
            "pluginData" => result = OnResolveResult { plugin_data: Some(Arc::new(false)), ..Default::default() },
            "fallthrough" => result = OnResolveResult::default(),
            "watchFiles" | "js-warning" => result = OnResolveResult { watch_files: Some(vec![]), ..Default::default() },
            "watchDirs" => result = OnResolveResult { watch_dirs: Some(vec![]), ..Default::default() },
            "external" => result = OnResolveResult { external: true, ..Default::default() },
            _ => {}
        }
        (result, None)
    });
    let filter = match mode {
        "bad-load-filter" => "[",
        "no-load-filter" => "",
        _ => "^value$",
    };
    let trace = events.clone();
    b.on_load(OnLoadOptions { filter: filter.into(), namespace: "memory".into() }, move |a| {
        trace.event(format!(
            "load {} {} {} {} {}",
            a.path,
            a.namespace,
            a.suffix,
            a.with.get("key").map_or("", String::as_str),
            data(&a.plugin_data)
        ));
        let mut result = OnLoadResult {
            contents: Some("const x: number = 123; export default x".into()),
            loader: LoaderTS,
            resolve_dir: ".".into(),
            watch_files: vec!["absent".into()],
            watch_dirs: vec!["absent-dir".into()],
            ..Default::default()
        };
        match mode {
            "load-throw" => {
                return (OnLoadResult { plugin_name: "override".into(), ..Default::default() }, error("load failed"))
            }
            "load-error" => result.errors.push(message("bad load")),
            "empty-load" => result.contents = Some("".into()),
            _ => {}
        }
        (result, None)
    });
    let trace = events.clone();
    b.on_end(move |r| {
        trace.event(format!("end {} {} {}", r.errors.len(), r.warnings.len(), r.output_files.len()));
        let mut result = OnEndResult { warnings: vec![message("ended")], ..Default::default() };
        match mode {
            "end-throw" => return (result, error("end failed")),
            "end-error" => result.errors.push(Message { plugin_name: "override".into(), ..message("bad end") }),
            _ => {}
        }
        (result, None)
    });
    let trace = events.clone();
    b.on_dispose(move || {
        trace.event("dispose");
        disposed.send(()).unwrap();
    });
}

fn transcript(mode: &'static str) -> String {
    let events = Trace::default();
    let (tx, rx) = mpsc::channel();
    let trace = events.clone();
    let plugin = Plugin {
        name: if mode == "bad-name" { String::new() } else { "test".into() },
        setup: Arc::new(move |b| setup(b, mode, &trace, tx.clone())),
    };
    let trace = events.clone();
    let second = Plugin {
        name: "second".into(),
        setup: Arc::new(move |b| {
            trace.event("second");
            let events = trace.clone();
            b.on_resolve(OnResolveOptions { filter: "^virtual$".into(), ..Default::default() }, move |_| {
                events.event("fallback");
                (OnResolveResult { path: "value".into(), namespace: "memory".into(), ..Default::default() }, None)
            });
            let events = trace.clone();
            b.on_end(move |r| {
                events.event(format!("second-end {} {}", r.errors.len(), r.warnings.len()));
                (OnEndResult::default(), None)
            });
        }),
    };
    let (ctx, errors) = context(BuildOptions {
        log_level: LogLevelSilent,
        format: FormatESModule,
        plugins: vec![plugin, second],
        stdin: Some(StdinOptions {
            contents: r#"import x from "virtual" with { key: "attr" }; console.log(x)"#.into(),
            ..Default::default()
        }),
        ..Default::default()
    });
    if let Some(ctx) = ctx {
        assert!(errors.is_empty());
        let one = || {
            let r = ctx.rebuild();
            events.event(format!("build {} {}", messages(&r.errors), messages(&r.warnings)));
            for f in r.output_files {
                events.event(format!("file {} {} {}", f.path, f.hash, hex(f.contents)));
            }
        };
        one();
        if mode == "ok" {
            one()
        }
        ctx.dispose();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
    } else {
        events.event(format!("context {}", messages(&errors)));
    }
    let out = events.0.lock().unwrap().clone();
    out
}

#[test]
fn plugin_callbacks_against_go() {
    let mut cases = 0;
    for line in include_str!("golden/api.tsv").lines().filter_map(|s| s.strip_prefix("pluginCore\t")) {
        let (mode, expected) = line.split_once('\t').unwrap();
        let expected = unhex(expected);
        let prev = logger::api();
        if mode == "js-warning" {
            logger::set_api(logger::JSAPI);
        }
        let actual = transcript(mode);
        logger::set_api(prev);
        assert_eq!(actual, String::from_utf8(expected).unwrap(), "{mode}");
        cases += 1;
    }
    assert_eq!(cases, 27);
}
