//! Public Build calls and real filesystem checks for Context/Rebuild.
use esbuild_api::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
mod common;
use common::*;

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("api-build-{}-{id}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn options(&self) -> BuildOptions {
        BuildOptions { abs_working_dir: self.0.to_str().unwrap().into(), ..Default::default() }
    }
}
impl std::ops::Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn build_options(dir: &Directory, f: &[&str]) -> BuildOptions {
    let mut opts = dir.options();
    opts.platform = [PlatformDefault, PlatformBrowser, PlatformNode, PlatformNeutral][f[2].parse::<usize>().unwrap()];
    opts.bundle = f[3] == "true";
    opts.format = [FormatDefault, FormatIIFE, FormatCommonJS, FormatESModule][f[4].parse::<usize>().unwrap()];
    let mut stdin = StdinOptions { contents: unhex(f[5]).into(), ..Default::default() };
    match f[1] {
        "base" | "minify" | "css" => {
            opts.metafile = true;
            stdin.loader = LoaderTS;
            stdin.sourcefile = "src/in.ts".into();
            if f[1] == "css" {
                stdin.loader = LoaderCSS;
                stdin.sourcefile = "src/style.css".into();
                opts.banner.insert("css".into(), "/* start */".into());
                opts.footer.insert("css".into(), "/* end */".into());
            }
            if f[1] == "minify" {
                opts.minify_syntax = true;
                opts.minify_whitespace = true;
                opts.minify_identifiers = true;
                opts.sourcemap = SourceMapExternal;
                opts.legal_comments = LegalCommentsExternal;
                opts.outfile = "dist/out.js".into();
                opts.banner.insert("js".into(), "/* start */".into());
                opts.footer.insert("js".into(), "/* end */".into());
            }
        }
        "no-input" => return opts,
        "relative" => {
            opts.abs_working_dir = "relative".into();
            return opts;
        }
        "invalid" => {
            opts.entry_points = vec!["x".into(), "y".into()];
            opts.external.push("x".into());
            opts.splitting = true;
            return opts;
        }
        "empty" => {}
        "binary" => stdin.loader = LoaderBase64,
        "bad-input" => opts.mangle_cache = Some(MangleCache::new()),
        "mangle" => {
            opts.mangle_props = "_$".into();
            opts.mangle_quoted = MangleQuotedTrue;
            opts.mangle_cache = Some([(b"reserved_".to_vec(), None), (b"used_".to_vec(), Some(b"z".to_vec()))].into());
        }
        "cache-error" => opts.mangle_cache = Some([(b"bad".to_vec(), Some(b"__proto__".to_vec()))].into()),
        "defines" => {
            opts.define = [
                ("OBJ".into(), r#"{"x":42}"#.into()),
                ("X".into(), "true".into()),
                ("process.env.NODE_ENV".into(), "production".into()),
            ]
            .into()
        }
        "split" => {
            opts.entry_points.push("a.ts".into());
            opts.entry_points_advanced.push(EntryPoint { input_path: "b.ts".into(), output_path: "deep/b".into() });
            opts.outdir = "dist".into();
            opts.splitting = true;
            opts.metafile = true;
            return opts;
        }
        "missing" => {
            opts.entry_points.push("missing.js".into());
            return opts;
        }
        "overwrite" => {
            opts.entry_points.push("lib.ts".into());
            opts.outfile = "lib.ts".into();
            opts.write = true;
            return opts;
        }
        "blocked/out.js" | "folder.js" | "dist/sub/out.js" => {
            opts.write = true;
            opts.outfile = f[1].into();
            opts.mangle_cache = Some(MangleCache::new());
        }
        _ => panic!("unknown profile {}", f[1]),
    }
    opts.stdin = Some(stdin);
    opts
}

#[test]
fn build_against_go() {
    let dir = Directory::new();
    for (name, text) in [
        ("lib.ts", "export const x = 123"),
        ("a.ts", "import {x} from './lib'; console.log('a', x)"),
        ("b.ts", "import {x} from './lib'; console.log('b', x)"),
        ("blocked", "not a folder"),
    ] {
        std::fs::write(dir.0.join(name), text).unwrap();
    }
    std::fs::create_dir(dir.0.join("folder.js")).unwrap();
    let mut count = 0;
    for (i, line) in include_str!("golden/api.tsv").lines().enumerate() {
        if !line.starts_with("buildCore\t") {
            continue;
        }
        count += 1;
        let f = line.split('\t').collect::<Vec<_>>();
        let case = format!("line {} {:?}", i + 1, &f[1..5]);
        let opts = build_options(&dir, &f);
        let mut r = build(opts);
        for msg in r.errors.iter_mut().chain(&mut r.warnings) {
            msg.text = msg.text.replace(dir.0.to_str().unwrap(), "<root>");
        }
        assert_eq!(messages(&r.errors), f[6], "{case} errors: {:?}", r.errors);
        assert_eq!(messages(&r.warnings), f[7], "{case} warnings: {:?}", r.warnings);
        let files = r
            .output_files
            .iter()
            .map(|file| {
                let path = Path::new(&file.path);
                let name = path.strip_prefix(&dir.0).unwrap_or(path).to_str().unwrap().replace('\\', "/");
                format!("{}:{}:{}", hex(name), file.hash, hex(&file.contents))
            })
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(files, f[8], "{case} files: {:?}", r.output_files);
        assert_eq!(r.metafile.as_bytes(), unhex(f[9]), "{case} metafile: {}", r.metafile);
        assert_eq!(format!("cache={}", cache(r.mangle_cache.as_ref())), f[10], "{case} cache");
        if f[1] == "dist/sub/out.js" {
            assert_eq!(std::fs::read(dir.0.join(f[1])).unwrap(), r.output_files[0].contents);
        }
    }
    assert_eq!(count, 111);
    assert_eq!(std::fs::read_to_string(dir.0.join("lib.ts")).unwrap(), "export const x = 123");
}

#[test]
fn rebuild_writes_before_on_end_and_removes_stale_files() {
    let dir = Directory::new();
    let input = dir.0.join("in.js");
    std::fs::write(&input, "#!/usr/bin/env node\nconsole.log(1)").unwrap();
    let mut opts = dir.options();
    opts.entry_points.push("in.js".into());
    opts.write = true;
    opts.outdir = "nested/out".into();
    opts.entry_names = "[name]-[hash]".into();
    opts.sourcemap = SourceMapExternal;
    opts.plugins.push(Plugin {
        name: "disk".into(),
        setup: Arc::new(|b| {
            b.on_end(|r| {
                for file in &r.output_files {
                    assert_eq!(std::fs::read(&file.path).unwrap(), file.contents);
                }
                (Default::default(), None)
            });
        }),
    });
    let (ctx, errors) = context(opts);
    assert!(errors.is_empty(), "{errors:?}");
    let ctx = ctx.unwrap();
    let a = ctx.rebuild();
    assert!(a.errors.is_empty(), "{:?}", a.errors);
    assert_eq!(a.output_files.len(), 2);
    let js = a.output_files.iter().find(|f| f.path.ends_with(".js")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_ne!(std::fs::metadata(&js.path).unwrap().permissions().mode() & 0o111, 0);
    }
    let file = std::fs::File::options().write(true).open(&js.path).unwrap();
    let old_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
    file.set_modified(old_time).unwrap();
    drop(file);
    assert_eq!(ctx.rebuild().output_files, a.output_files);
    assert_eq!(std::fs::metadata(&js.path).unwrap().modified().unwrap(), old_time);
    std::fs::write(&js.path, b"externally changed").unwrap();
    assert_eq!(ctx.rebuild().output_files, a.output_files);
    std::fs::write(&input, "console.log(20)").unwrap();
    let b = ctx.rebuild();
    assert!(b.errors.is_empty(), "{:?}", b.errors);
    assert_ne!(a.output_files, b.output_files);
    for f in &a.output_files {
        assert!(!Path::new(&f.path).exists());
    }
    std::fs::write(&input, "let =").unwrap();
    let failed = ctx.rebuild();
    assert!(!failed.errors.is_empty());
    for f in &b.output_files {
        assert!(!Path::new(&f.path).exists());
    }
    ctx.dispose();
}

// Capture stdout and stderr in a subprocess without replacing process-wide
// file descriptors in the test runner.
#[test]
fn build_streams_against_go() {
    if let Ok(case) = std::env::var("ESBUILD_API_STREAM_CASE") {
        use std::io::Write;
        let (mode, level) = case.split_once('/').unwrap();
        let mut opts = BuildOptions {
            log_level: [LogLevelSilent, LogLevelVerbose, LogLevelDebug, LogLevelInfo, LogLevelWarning, LogLevelError]
                [level.parse::<usize>().unwrap()],
            color: ColorNever,
            stdin: Some(StdinOptions { contents: "console.log(123)".into(), ..Default::default() }),
            ..Default::default()
        };
        match mode {
            "negative" | "unlimited" | "limited" | "mixed" | "transform" => {
                opts.log_limit = match mode {
                    "unlimited" => 0,
                    "limited" => 1,
                    "mixed" => -2,
                    _ => -1,
                };
                opts.stdin.as_mut().unwrap().contents = "let x = {a:1,a:2,b:3,b:4}".into();
                if mode == "mixed" {
                    opts.define.insert("process.env.NODE_ENV".into(), "production".into());
                    opts.outfile = "out.js".into();
                    opts.outdir = "out".into();
                    opts.external.push("pkg".into());
                }
            }
            "summary" => opts.outfile = "dist/out.js".into(),
            "stdout" => opts.write = true,
            "zero" => {
                opts.write = true;
                opts.stdin = None;
            }
            "failure" => {
                opts.write = true;
                opts.stdin.as_mut().unwrap().contents = "const =".into();
            }
            "validation" => {
                opts.outfile = "out.js".into();
                opts.outdir = "dist".into();
            }
            _ => panic!("bad mode {mode}"),
        }
        std::io::stdout().write_all(b"<start>").unwrap();
        let errors = if mode == "transform" {
            transform(
                opts.stdin.unwrap().contents.as_bytes(),
                TransformOptions {
                    log_level: opts.log_level,
                    log_limit: opts.log_limit,
                    color: ColorNever,
                    ..Default::default()
                },
            )
            .errors
        } else {
            build(opts).errors
        };
        print!("<end>{}!", errors.len());
        return;
    }
    let mut count = 0;
    for line in include_str!("golden/api.tsv").lines().filter(|l| l.starts_with("streams\t")) {
        let f = line.split('\t').collect::<Vec<_>>();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "build_streams_against_go", "--nocapture"])
            .env("ESBUILD_API_STREAM_CASE", format!("{}/{}", f[1], f[2]))
            .env("npm_config_user_agent", "yarn/1.2")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        let observed = stdout.split_once("<start>").unwrap().1.split_once('!').unwrap().0;
        assert_eq!(observed, format!("{}<end>{}", String::from_utf8(unhex(f[3])).unwrap(), f[5]), "{line}");
        assert_eq!(output.stderr, unhex(f[4]), "{line} stderr: {}", String::from_utf8_lossy(&output.stderr));
        count += 1;
    }
    assert_eq!(count, 50);
}
