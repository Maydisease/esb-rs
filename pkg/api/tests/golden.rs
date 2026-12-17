//! Compares `esbuild_api` constants, bit flags, methods, and concurrency bounds
//! against the real Go `pkg/api` package.
//! Regenerate the golden data with: `tools/run_oracle.sh api pkg/api`

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use esbuild_api::*;

const GOLDEN: &str = include_str!("golden/api.tsv");

fn unhex(text: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "odd hex length: {text:?}");
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

fn rust_const_value(type_name: &str, const_name: &str) -> u64 {
    match (type_name, const_name) {
        // SourceMap
        ("SourceMap", "SourceMapNone") => SourceMapNone as u64,
        ("SourceMap", "SourceMapInline") => SourceMapInline as u64,
        ("SourceMap", "SourceMapLinked") => SourceMapLinked as u64,
        ("SourceMap", "SourceMapExternal") => SourceMapExternal as u64,
        ("SourceMap", "SourceMapInlineAndExternal") => SourceMapInlineAndExternal as u64,

        // SourcesContent
        ("SourcesContent", "SourcesContentInclude") => SourcesContentInclude as u64,
        ("SourcesContent", "SourcesContentExclude") => SourcesContentExclude as u64,

        // LegalComments
        ("LegalComments", "LegalCommentsDefault") => LegalCommentsDefault as u64,
        ("LegalComments", "LegalCommentsNone") => LegalCommentsNone as u64,
        ("LegalComments", "LegalCommentsInline") => LegalCommentsInline as u64,
        ("LegalComments", "LegalCommentsEndOfFile") => LegalCommentsEndOfFile as u64,
        ("LegalComments", "LegalCommentsLinked") => LegalCommentsLinked as u64,
        ("LegalComments", "LegalCommentsExternal") => LegalCommentsExternal as u64,

        // JSX
        ("JSX", "JSXTransform") => JSXTransform as u64,
        ("JSX", "JSXPreserve") => JSXPreserve as u64,
        ("JSX", "JSXAutomatic") => JSXAutomatic as u64,

        // Target
        ("Target", "DefaultTarget") => DefaultTarget as u64,
        ("Target", "ESNext") => ESNext as u64,
        ("Target", "ES5") => ES5 as u64,
        ("Target", "ES2015") => ES2015 as u64,
        ("Target", "ES2016") => ES2016 as u64,
        ("Target", "ES2017") => ES2017 as u64,
        ("Target", "ES2018") => ES2018 as u64,
        ("Target", "ES2019") => ES2019 as u64,
        ("Target", "ES2020") => ES2020 as u64,
        ("Target", "ES2021") => ES2021 as u64,
        ("Target", "ES2022") => ES2022 as u64,
        ("Target", "ES2023") => ES2023 as u64,
        ("Target", "ES2024") => ES2024 as u64,
        ("Target", "ES2025") => ES2025 as u64,
        ("Target", "ES2026") => ES2026 as u64,

        // Loader
        ("Loader", "LoaderNone") => LoaderNone as u64,
        ("Loader", "LoaderBase64") => LoaderBase64 as u64,
        ("Loader", "LoaderBinary") => LoaderBinary as u64,
        ("Loader", "LoaderCopy") => LoaderCopy as u64,
        ("Loader", "LoaderCSS") => LoaderCSS as u64,
        ("Loader", "LoaderDataURL") => LoaderDataURL as u64,
        ("Loader", "LoaderDefault") => LoaderDefault as u64,
        ("Loader", "LoaderEmpty") => LoaderEmpty as u64,
        ("Loader", "LoaderFile") => LoaderFile as u64,
        ("Loader", "LoaderGlobalCSS") => LoaderGlobalCSS as u64,
        ("Loader", "LoaderJS") => LoaderJS as u64,
        ("Loader", "LoaderJSON") => LoaderJSON as u64,
        ("Loader", "LoaderJSX") => LoaderJSX as u64,
        ("Loader", "LoaderLocalCSS") => LoaderLocalCSS as u64,
        ("Loader", "LoaderText") => LoaderText as u64,
        ("Loader", "LoaderTS") => LoaderTS as u64,
        ("Loader", "LoaderTSX") => LoaderTSX as u64,

        // Platform
        ("Platform", "PlatformDefault") => PlatformDefault as u64,
        ("Platform", "PlatformBrowser") => PlatformBrowser as u64,
        ("Platform", "PlatformNode") => PlatformNode as u64,
        ("Platform", "PlatformNeutral") => PlatformNeutral as u64,

        // Format
        ("Format", "FormatDefault") => FormatDefault as u64,
        ("Format", "FormatIIFE") => FormatIIFE as u64,
        ("Format", "FormatCommonJS") => FormatCommonJS as u64,
        ("Format", "FormatESModule") => FormatESModule as u64,

        // Packages
        ("Packages", "PackagesDefault") => PackagesDefault as u64,
        ("Packages", "PackagesBundle") => PackagesBundle as u64,
        ("Packages", "PackagesExternal") => PackagesExternal as u64,

        // StderrColor
        ("StderrColor", "ColorIfTerminal") => ColorIfTerminal as u64,
        ("StderrColor", "ColorNever") => ColorNever as u64,
        ("StderrColor", "ColorAlways") => ColorAlways as u64,

        // LogLevel
        ("LogLevel", "LogLevelSilent") => LogLevelSilent as u64,
        ("LogLevel", "LogLevelVerbose") => LogLevelVerbose as u64,
        ("LogLevel", "LogLevelDebug") => LogLevelDebug as u64,
        ("LogLevel", "LogLevelInfo") => LogLevelInfo as u64,
        ("LogLevel", "LogLevelWarning") => LogLevelWarning as u64,
        ("LogLevel", "LogLevelError") => LogLevelError as u64,

        // LogStyle
        ("LogStyle", "LogStyleDefault") => LogStyleDefault as u64,
        ("LogStyle", "LogStyleClang") => LogStyleClang as u64,
        ("LogStyle", "LogStyleVisualStudio") => LogStyleVisualStudio as u64,

        // Charset
        ("Charset", "CharsetDefault") => CharsetDefault as u64,
        ("Charset", "CharsetASCII") => CharsetASCII as u64,
        ("Charset", "CharsetUTF8") => CharsetUTF8 as u64,

        // TreeShaking
        ("TreeShaking", "TreeShakingDefault") => TreeShakingDefault as u64,
        ("TreeShaking", "TreeShakingFalse") => TreeShakingFalse as u64,
        ("TreeShaking", "TreeShakingTrue") => TreeShakingTrue as u64,

        // Drop
        ("Drop", "DropNone") => Drop::default().0 as u64,
        ("Drop", "DropConsole") => DROP_CONSOLE.0 as u64,
        ("Drop", "DropDebugger") => DROP_DEBUGGER.0 as u64,

        // MangleQuoted
        ("MangleQuoted", "MangleQuotedFalse") => MangleQuotedFalse as u64,
        ("MangleQuoted", "MangleQuotedTrue") => MangleQuotedTrue as u64,

        // AbsPaths
        ("AbsPaths", "AbsPathsNone") => AbsPaths::default().0 as u64,
        ("AbsPaths", "CodeAbsPath") => CODE_ABS_PATH.0 as u64,
        ("AbsPaths", "LogAbsPath") => LOG_ABS_PATH.0 as u64,
        ("AbsPaths", "MetafileAbsPath") => METAFILE_ABS_PATH.0 as u64,

        // SideEffects
        ("SideEffects", "SideEffectsTrue") => SideEffectsTrue as u64,
        ("SideEffects", "SideEffectsFalse") => SideEffectsFalse as u64,

        // ResolveKind
        ("ResolveKind", "ResolveNone") => ResolveNone as u64,
        ("ResolveKind", "ResolveEntryPoint") => ResolveEntryPoint as u64,
        ("ResolveKind", "ResolveJSImportStatement") => ResolveJSImportStatement as u64,
        ("ResolveKind", "ResolveJSRequireCall") => ResolveJSRequireCall as u64,
        ("ResolveKind", "ResolveJSDynamicImport") => ResolveJSDynamicImport as u64,
        ("ResolveKind", "ResolveJSRequireResolve") => ResolveJSRequireResolve as u64,
        ("ResolveKind", "ResolveCSSImportRule") => ResolveCSSImportRule as u64,
        ("ResolveKind", "ResolveCSSComposesFrom") => ResolveCSSComposesFrom as u64,
        ("ResolveKind", "ResolveCSSURLToken") => ResolveCSSURLToken as u64,

        // MessageKind
        ("MessageKind", "ErrorMessage") => ErrorMessage as u64,
        ("MessageKind", "WarningMessage") => WarningMessage as u64,

        // EngineName
        ("EngineName", "EngineChrome") => EngineChrome as u64,
        ("EngineName", "EngineDeno") => EngineDeno as u64,
        ("EngineName", "EngineEdge") => EngineEdge as u64,
        ("EngineName", "EngineFirefox") => EngineFirefox as u64,
        ("EngineName", "EngineHermes") => EngineHermes as u64,
        ("EngineName", "EngineIE") => EngineIE as u64,
        ("EngineName", "EngineIOS") => EngineIOS as u64,
        ("EngineName", "EngineNode") => EngineNode as u64,
        ("EngineName", "EngineOpera") => EngineOpera as u64,
        ("EngineName", "EngineRhino") => EngineRhino as u64,
        ("EngineName", "EngineSafari") => EngineSafari as u64,

        _ => panic!("unknown constant {type_name}.{const_name}"),
    }
}

#[test]
fn golden_constants_and_defaults() {
    let mut const_count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "const" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let expected: u64 = f[3].parse().unwrap();
        let actual = rust_const_value(f[1], f[2]);
        assert_eq!(actual, expected, "{ctx}: {}.{}", f[1], f[2]);
        const_count += 1;
    }
    assert_eq!(const_count, 110);

    // Every enum's Default must equal Go's zero value (0)
    assert_eq!(SourceMap::default() as u8, 0);
    assert_eq!(SourcesContent::default() as u8, 0);
    assert_eq!(LegalComments::default() as u8, 0);
    assert_eq!(JSX::default() as u8, 0);
    assert_eq!(Target::default() as u8, 0);
    assert_eq!(Loader::default() as u16, 0);
    assert_eq!(Platform::default() as u8, 0);
    assert_eq!(Format::default() as u8, 0);
    assert_eq!(Packages::default() as u8, 0);
    assert_eq!(StderrColor::default() as u8, 0);
    assert_eq!(LogLevel::default() as u8, 0);
    assert_eq!(LogStyle::default() as u8, 0);
    assert_eq!(Charset::default() as u8, 0);
    assert_eq!(TreeShaking::default() as u8, 0);
    assert_eq!(Drop::default().0, 0);
    assert_eq!(MangleQuoted::default() as u8, 0);
    assert_eq!(AbsPaths::default().0, 0);
    assert_eq!(SideEffects::default() as u8, 0);
    assert_eq!(ResolveKind::default() as u8, 0);
    assert_eq!(MessageKind::default() as u8, 0);
    assert_eq!(EngineName::default() as u8, 0);
}

#[test]
fn golden_bit_flags() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "flags" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let av: u8 = f[2].parse().unwrap();
        let bv: u8 = f[3].parse().unwrap();
        let exp_or: u8 = f[4].parse().unwrap();
        let exp_and: u8 = f[5].parse().unwrap();
        let exp_andnot: u8 = f[6].parse().unwrap();

        match f[1] {
            "Drop" => {
                let a = Drop(av);
                let b = Drop(bv);
                assert_eq!((a | b).0, exp_or, "{ctx}: or");
                assert_eq!((a & b).0, exp_and, "{ctx}: and");
                assert_eq!((a & !b).0, exp_andnot, "{ctx}: andnot");
                assert_eq!(a.has(DROP_CONSOLE), f[7] == "1", "{ctx}: has console");
                assert_eq!(a.has(DROP_DEBUGGER), f[8] == "1", "{ctx}: has debugger");

                let mut m = a;
                m |= b;
                assert_eq!(m.0, exp_or, "{ctx}: or_assign");
                let mut m = a;
                m &= b;
                assert_eq!(m.0, exp_and, "{ctx}: and_assign");
            }
            "AbsPaths" => {
                let a = AbsPaths(av);
                let b = AbsPaths(bv);
                assert_eq!((a | b).0, exp_or, "{ctx}: or");
                assert_eq!((a & b).0, exp_and, "{ctx}: and");
                assert_eq!((a & !b).0, exp_andnot, "{ctx}: andnot");
                assert_eq!(a.has(CODE_ABS_PATH), f[7] == "1", "{ctx}: has code");
                assert_eq!(a.has(LOG_ABS_PATH), f[8] == "1", "{ctx}: has log");
                assert_eq!(a.has(METAFILE_ABS_PATH), f[9] == "1", "{ctx}: has metafile");

                let mut m = a;
                m |= b;
                assert_eq!(m.0, exp_or, "{ctx}: or_assign");
                let mut m = a;
                m &= b;
                assert_eq!(m.0, exp_and, "{ctx}: and_assign");
            }
            other => panic!("unknown flag type: {other}"),
        }
        count += 1;
    }
    assert_eq!(count, 512);
}

#[test]
fn golden_context_error() {
    let mut count = 0usize;
    for (i, line) in GOLDEN.lines().enumerate() {
        let f: Vec<&str> = line.split('\t').collect();
        if f[0] != "context_error" {
            continue;
        }
        let ctx = format!("golden line {}", i + 1);
        let n: usize = f[1].parse().unwrap();
        let errors: Vec<Message> = if n == 0 {
            Vec::new()
        } else {
            f[2].split(',').map(|hex_text| Message { text: unhex_str(hex_text), ..Default::default() }).collect()
        };
        assert_eq!(errors.len(), n, "{ctx}");

        let expected = unhex_str(f[3]);
        let err = ContextError { errors };
        assert_eq!(err.error(), expected, "{ctx}: error()");
        assert_eq!(err.to_string(), expected, "{ctx}: Display");

        let dyn_err: &dyn std::error::Error = &err;
        assert_eq!(dyn_err.to_string(), expected, "{ctx}: std::error::Error");
        count += 1;
    }
    assert!(count >= 500, "expected >= 500 context_error cases, got {count}");
}

#[test]
fn loader_matches_cli_helpers() {
    let pairs: &[(Loader, cli_helpers::Loader)] = &[
        (LoaderNone, cli_helpers::LoaderNone),
        (LoaderBase64, cli_helpers::LoaderBase64),
        (LoaderBinary, cli_helpers::LoaderBinary),
        (LoaderCopy, cli_helpers::LoaderCopy),
        (LoaderCSS, cli_helpers::LoaderCSS),
        (LoaderDataURL, cli_helpers::LoaderDataURL),
        (LoaderDefault, cli_helpers::LoaderDefault),
        (LoaderEmpty, cli_helpers::LoaderEmpty),
        (LoaderFile, cli_helpers::LoaderFile),
        (LoaderGlobalCSS, cli_helpers::LoaderGlobalCSS),
        (LoaderJS, cli_helpers::LoaderJS),
        (LoaderJSON, cli_helpers::LoaderJSON),
        (LoaderJSX, cli_helpers::LoaderJSX),
        (LoaderLocalCSS, cli_helpers::LoaderLocalCSS),
        (LoaderText, cli_helpers::LoaderText),
        (LoaderTS, cli_helpers::LoaderTS),
        (LoaderTSX, cli_helpers::LoaderTSX),
    ];
    assert_eq!(pairs.len(), 17);
    for &(api_loader, cli_loader) in pairs {
        assert_eq!(api_loader as u16, cli_loader as u16, "{api_loader:?} vs {cli_loader:?}");
    }
}

#[test]
fn send_and_sync_bounds() {
    fn assert_send_sync<T: Send + Sync + ?Sized>() {}
    fn assert_send_sync_static<T: Send + Sync + 'static + ?Sized>() {}

    // Enums and bit flags
    assert_send_sync_static::<SourceMap>();
    assert_send_sync_static::<SourcesContent>();
    assert_send_sync_static::<LegalComments>();
    assert_send_sync_static::<JSX>();
    assert_send_sync_static::<Target>();
    assert_send_sync_static::<Loader>();
    assert_send_sync_static::<Platform>();
    assert_send_sync_static::<Format>();
    assert_send_sync_static::<Packages>();
    assert_send_sync_static::<StderrColor>();
    assert_send_sync_static::<LogLevel>();
    assert_send_sync_static::<LogStyle>();
    assert_send_sync_static::<Charset>();
    assert_send_sync_static::<TreeShaking>();
    assert_send_sync_static::<Drop>();
    assert_send_sync_static::<MangleQuoted>();
    assert_send_sync_static::<AbsPaths>();
    assert_send_sync_static::<SideEffects>();
    assert_send_sync_static::<ResolveKind>();
    assert_send_sync_static::<MessageKind>();
    assert_send_sync_static::<EngineName>();

    // Core structs & results handed across threads / goroutines
    assert_send_sync_static::<Engine>();
    assert_send_sync_static::<Location>();
    assert_send_sync_static::<Message>();
    assert_send_sync_static::<Note>();
    assert_send_sync_static::<BuildOptions>();
    assert_send_sync_static::<EntryPoint>();
    assert_send_sync_static::<StdinOptions>();
    assert_send_sync_static::<BuildResult>();
    assert_send_sync_static::<OutputFile>();
    assert_send_sync_static::<TransformOptions>();
    assert_send_sync_static::<TransformResult>();
    assert_send_sync_static::<ServeOptions>();
    assert_send_sync_static::<CORSOptions>();
    assert_send_sync_static::<ServeOnRequestArgs>();
    assert_send_sync_static::<ServeResult>();
    assert_send_sync_static::<WatchOptions>();
    assert_send_sync_static::<dyn BuildContext>();
    assert_send_sync_static::<Arc<dyn BuildContext>>();
    assert_send_sync_static::<ContextError>();

    // Plugin API types
    assert_send_sync_static::<Plugin>();
    assert_send_sync::<PluginBuild<'_>>();
    assert_send_sync_static::<ResolveOptions>();
    assert_send_sync_static::<ResolveResult>();
    assert_send_sync_static::<OnStartResult>();
    assert_send_sync_static::<OnEndResult>();
    assert_send_sync_static::<OnResolveOptions>();
    assert_send_sync_static::<OnResolveArgs>();
    assert_send_sync_static::<OnResolveResult>();
    assert_send_sync_static::<OnLoadOptions>();
    assert_send_sync_static::<OnLoadArgs>();
    assert_send_sync_static::<OnLoadResult>();

    // FormatMessages & AnalyzeMetafile options
    assert_send_sync_static::<FormatMessagesOptions>();
    assert_send_sync_static::<AnalyzeMetafileOptions>();

    // Helper & callback aliases
    assert_send_sync_static::<UserDetail>();
    assert_send_sync_static::<PluginData>();
    assert_send_sync_static::<Error>();
    assert_send_sync_static::<MangleCache>();
    assert_send_sync_static::<SharedBytes>();
    assert_send_sync_static::<OnRequestCallback>();
    assert_send_sync_static::<PluginSetupCallback>();
    assert_send_sync_static::<ResolveCallback>();
    assert_send_sync_static::<OnStartCallback>();
    assert_send_sync_static::<OnEndCallback>();
    assert_send_sync_static::<OnResolveCallback>();
    assert_send_sync_static::<OnLoadCallback>();
    assert_send_sync_static::<OnDisposeCallback>();
}

#[test]
fn callbacks_bytes_and_debug_ergonomics() {
    // Non-UTF-8 bytes are preserved in byte-bearing fields
    let raw = SharedBytes::from(&[0xffu8, 0xfe, b'x', 0x00][..]);
    let loc = Location { line_text: raw.clone(), ..Default::default() };
    assert_eq!(loc.line_text.as_bytes(), &[0xff, 0xfe, b'x', 0x00]);

    let stdin = StdinOptions { contents: raw.clone(), ..Default::default() };
    assert_eq!(stdin.contents.as_bytes(), &[0xff, 0xfe, b'x', 0x00]);

    let load_res = OnLoadResult { contents: Some(raw.clone()), ..Default::default() };
    assert_eq!(load_res.contents.as_ref().unwrap().as_bytes(), &[0xff, 0xfe, b'x', 0x00]);

    let mut build_opts = BuildOptions {
        tsconfig_raw: raw.clone(),
        banner: HashMap::from([("js".into(), raw.clone())]),
        footer: HashMap::from([("css".into(), raw.clone())]),
        ..Default::default()
    };
    assert_eq!(build_opts.tsconfig_raw.as_bytes(), &[0xff, 0xfe, b'x', 0x00]);
    assert_eq!(build_opts.banner["js"].as_bytes(), &[0xff, 0xfe, b'x', 0x00]);
    assert_eq!(build_opts.footer["css"].as_bytes(), &[0xff, 0xfe, b'x', 0x00]);
    assert!(build_opts.mangle_cache.is_none());
    assert!(build_opts.main_fields.is_none());
    assert!(build_opts.conditions.is_none());
    assert!(build_opts.resolve_extensions.is_none());
    assert!(build_opts.stdin.is_none());

    // PluginBuild setup, mutation of initial_options, and cross-thread resolve callback
    let on_start_cbs: Arc<Mutex<Vec<OnStartCallback>>> = Arc::default();
    let on_end_cbs: Arc<Mutex<Vec<OnEndCallback>>> = Arc::default();
    let on_resolve_cbs: Arc<Mutex<Vec<(OnResolveOptions, OnResolveCallback)>>> = Arc::default();
    let on_load_cbs: Arc<Mutex<Vec<(OnLoadOptions, OnLoadCallback)>>> = Arc::default();
    let on_dispose_cbs: Arc<Mutex<Vec<OnDisposeCallback>>> = Arc::default();

    let plugin = Plugin {
        name: "test-plugin".into(),
        setup: Arc::new(|build: &mut PluginBuild<'_>| {
            assert_eq!(build.esbuild_version(), include_str!("../../../reference/esbuild/version.txt").trim());
            build.initial_options.bundle = true;
            let resolve = build.resolve.clone();
            build.on_start(|| (OnStartResult::default(), None));
            build.on_end(|res| {
                res.metafile.push_str("{}");
                (OnEndResult::default(), None)
            });
            build.on_resolve(OnResolveOptions { filter: ".*".into(), namespace: String::new() }, move |args| {
                let inner = resolve(&args.path, ResolveOptions { kind: args.kind, ..Default::default() });
                (OnResolveResult { path: inner.path, ..Default::default() }, None)
            });
            build.on_load(OnLoadOptions { filter: ".*".into(), namespace: String::new() }, |args| {
                (OnLoadResult { contents: Some(SharedBytes::from(args.path)), ..Default::default() }, None)
            });
            build.on_dispose(|| {});
        }),
    };

    let s = on_start_cbs.clone();
    let e = on_end_cbs.clone();
    let r = on_resolve_cbs.clone();
    let l = on_load_cbs.clone();
    let d = on_dispose_cbs.clone();
    {
        let mut pb = PluginBuild {
            initial_options: &mut build_opts,
            resolve: Arc::new(|path, _| ResolveResult { path: format!("resolved:{path}"), ..Default::default() }),
            on_start: Arc::new(move |cb| s.lock().unwrap().push(cb)),
            on_end: Arc::new(move |cb| e.lock().unwrap().push(cb)),
            on_resolve: Arc::new(move |opts, cb| r.lock().unwrap().push((opts, cb))),
            on_load: Arc::new(move |opts, cb| l.lock().unwrap().push((opts, cb))),
            on_dispose: Arc::new(move |cb| d.lock().unwrap().push(cb)),
        };
        let _ = format!("{pb:?}");
        (plugin.setup)(&mut pb);
        assert_eq!(pb.resolve("x", ResolveOptions::default()).path, "resolved:x");
    }
    assert!(build_opts.bundle);

    // Invoke registered callbacks from another thread to prove Send + Sync in practice
    let handle = std::thread::spawn(move || {
        let _ = (on_start_cbs.lock().unwrap()[0])();
        let mut br = BuildResult::default();
        let _ = (on_end_cbs.lock().unwrap()[0])(&mut br);
        assert_eq!(br.metafile, "{}");

        let (res, err) =
            (on_resolve_cbs.lock().unwrap()[0].1)(OnResolveArgs { path: "mod".into(), ..Default::default() });
        assert!(err.is_none());
        assert_eq!(res.path, "resolved:mod");

        let (load, err) = (on_load_cbs.lock().unwrap()[0].1)(OnLoadArgs { path: "mod".into(), ..Default::default() });
        assert!(err.is_none());
        assert_eq!(load.contents.unwrap().as_bytes(), b"mod");

        (on_dispose_cbs.lock().unwrap()[0])();
    });
    handle.join().unwrap();

    // UserDetail & PluginData downcasting + Debug formatting
    let msg = Message { text: "boom".into(), detail: Some(Arc::new(42u32)), ..Default::default() };
    assert_eq!(msg.detail.as_ref().unwrap().downcast_ref::<u32>(), Some(&42));
    assert!(format!("{msg:?}").contains("boom"));

    let serve_opts = ServeOptions { on_request: Some(Arc::new(|_| {})), ..Default::default() };
    assert!(format!("{serve_opts:?}").contains("on_request"));
    assert!(format!("{plugin:?}").contains("test-plugin"));
    assert!(format!("{:?}", ResolveOptions::default()).contains("ResolveOptions"));
    assert!(format!("{:?}", ResolveResult::default()).contains("ResolveResult"));
    assert!(format!("{:?}", OnResolveArgs::default()).contains("OnResolveArgs"));
    assert!(format!("{:?}", OnResolveResult::default()).contains("OnResolveResult"));
    assert!(format!("{:?}", OnLoadArgs::default()).contains("OnLoadArgs"));
    assert!(format!("{:?}", OnLoadResult::default()).contains("OnLoadResult"));
}
