// Byte comparisons against the pinned Go service. These commands require no
// callbacks, so send a batch, close stdin and check all frames (including
// lengths, IDs and wire types). Only the order of concurrent responses can vary.
mod common;

use esbuild_cmd::{
    decode_packet, encode_packet, read_length_prefixed_slice, Packet, PacketValue as V, ESBUILD_VERSION,
};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const RUST: &str = env!("CARGO_BIN_EXE_esbuild");

fn text(s: impl AsRef<[u8]>) -> V {
    V::String(s.as_ref().to_vec())
}

fn strings(strings: &[&str]) -> V {
    V::Array(strings.iter().map(text).collect())
}

fn object<const N: usize>(fields: [(&str, V); N]) -> V {
    V::Map(fields.into_iter().map(|(name, value)| (name.as_bytes().to_vec(), value)).collect())
}

fn with(mut obj: V, key: &str, value: V) -> V {
    let V::Map(fields) = &mut obj else { unreachable!() };
    fields.insert(key.as_bytes().to_vec(), value);
    obj
}

#[derive(Debug, PartialEq)]
struct Output {
    responses: Vec<Vec<u8>>,
    stderr: Vec<u8>,
}

fn run(exe: &Path, requests: &[V]) -> Output {
    let mut child = Command::new(exe)
        .arg(format!("--service={ESBUILD_VERSION}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let output = std::thread::scope(|scope| {
        scope.spawn(move || {
            for (id, value) in requests.iter().cloned().enumerate() {
                let packet = Packet { id: id as u32, is_request: true, value };
                input.write_all(&encode_packet(&packet)).unwrap();
            }
        });
        child.wait_with_output().unwrap()
    });
    assert!(output.status.success(), "{exe:?} failed: {}", String::from_utf8_lossy(&output.stderr));

    let (version, mut bytes) = read_length_prefixed_slice(&output.stdout).unwrap();
    assert_eq!(version, ESBUILD_VERSION.as_bytes());
    let mut responses = vec![vec![]; requests.len()];
    while !bytes.is_empty() {
        let (frame, rest) = read_length_prefixed_slice(bytes).unwrap();
        let packet = decode_packet(frame).unwrap();
        assert!(!packet.is_request);
        let entry = &mut responses[packet.id as usize];
        assert!(entry.is_empty(), "duplicate response {packet:?}");
        entry.extend_from_slice(&bytes[..bytes.len() - rest.len()]);
        bytes = rest;
    }
    assert!(responses.iter().all(|bytes| !bytes.is_empty()), "missing response from {exe:?}");
    Output { responses, stderr: output.stderr }
}

fn compare(requests: &[V]) {
    let go = run(common::go_binary(), requests);
    let rust = run(Path::new(RUST), requests);
    for (id, (expected, actual)) in go.responses.iter().zip(&rust.responses).enumerate() {
        if actual != expected {
            let offset =
                actual.iter().zip(expected).position(|(a, b)| a != b).unwrap_or(actual.len().min(expected.len()));
            panic!(
                "packet {id} differs at byte {offset}\nGo   {:?}\nRust {:?}",
                decode_packet(&expected[4..]),
                decode_packet(&actual[4..]),
            );
        }
    }
    assert_eq!(
        rust.stderr,
        go.stderr,
        "Go stderr: {}\nRust stderr: {}",
        String::from_utf8_lossy(&go.stderr),
        String::from_utf8_lossy(&rust.stderr)
    );
}

fn transform(input: &[u8], flags: &[&str]) -> V {
    object([
        ("command", text("transform")),
        ("inputFS", V::Bool(false)),
        ("input", V::Bytes(input.to_vec())),
        ("flags", strings(flags)),
    ])
}

fn caches() -> Vec<V> {
    vec![
        V::Null,
        V::Int(0),
        object([]),
        object([("fixed_", text("z")), ("keep_", V::Bool(false))]),
        V::Map([(b"\xed\xa0\x80".to_vec(), text(b"\xff"))].into()),
        object([("bad", text("__proto__"))]),
        object([("wrong", V::Bool(true))]),
        object([("wrong", V::Int(1))]),
    ]
}

#[test]
fn transform_requests() {
    let mut requests = vec![
        transform(b"", &[]),
        transform(b"1", &["--minify"]),
        transform(b"let x: number = 1", &["--loader=ts", "--sourcefile=input.ts", "--sourcemap=external"]),
        transform(b"export default <h1>Hi</h1>", &["--loader=jsx", "--minify", "--sourcemap=inline"]),
        transform(b"/*! top */ foo()", &["--legal-comments=external"]),
        transform(b"foo()", &["--legal-comments=external"]),
        transform(b"/*! css */ div { color: #ffffff }", &["--loader=css", "--minify", "--legal-comments=external"]),
        transform(b"\xff\x80\0", &["--loader=binary"]),
        transform(b"let a = '\xff'; let a = 1", &[]),
        transform(b"const a = { foo: 0, foo: 1 }", &[]),
        transform(b"let x =", &["--sourcefile=source.js"]),
        transform(b"0", &["--legal-comments=linked"]),
        transform(b"0", &["--not-an-option"]),
        transform(b"0", &["--sourcemap=linked"]),
    ];
    for cache in caches() {
        requests.push(with(
            transform(b"obj.fixed_ + obj.keep_ + obj.new_", &["--mangle-props=_$"]),
            "mangleCache",
            cache,
        ));
    }
    compare(&requests);
}

fn location(namespace: &str) -> V {
    object([
        ("file", text("src/file.js")),
        ("namespace", text(namespace)),
        ("line", V::Int(27)),
        ("column", V::Int(5)),
        ("length", V::Int(4)),
        ("lineText", text("\tlet name = '色'; // comment")),
        ("suggestion", text("other")),
    ])
}

fn message() -> V {
    object([
        ("id", text("duplicate-object-key")),
        ("pluginName", text("example")),
        ("text", text("Check this name")),
        ("location", location("")),
        ("detail", V::Int(-1)),
        (
            "notes",
            V::Array(vec![
                object([("text", text("First declaration")), ("location", location("custom"))]),
                object([("text", text("Context")), ("location", V::Null)]),
            ]),
        ),
    ])
}

#[test]
fn format_and_print_messages() {
    let empty =
        object([("command", text("format-msgs")), ("isWarning", V::Bool(false)), ("messages", V::Array(vec![]))]);
    let invalid_line = with(location("file"), "lineText", text(b"var x=\xff;"));
    let template = with(
        empty.clone(),
        "messages",
        V::Array(vec![message(), with(message(), "location", V::Null), with(message(), "location", invalid_line)]),
    );
    let mut requests = vec![
        empty,
        template.clone(),
        with(template.clone(), "logStyle", text(b"bad\nstyle\xff")),
        with(template.clone(), "logStyle", V::Bool(true)),
    ];
    for (style, warning, color) in [("default", false, true), ("clang", true, false), ("visualstudio", true, true)] {
        for width in [0, 1, 39, 40, 41, 80] {
            let request = with(template.clone(), "logStyle", text(style));
            let request = with(request, "isWarning", V::Bool(warning));
            let request = with(request, "color", V::Bool(color));
            requests.push(with(request, "terminalWidth", V::Int(width)));
        }
    }
    compare(&requests);
    for flags in [&["--color=false"][..], &["--color=true", "--log-style=clang"], &["--log-level=silent"]] {
        compare(&[object([("command", text("error")), ("flags", strings(flags)), ("error", message())])]);
    }
}

#[test]
fn analyze_metafile() {
    let metafile = r#"{"inputs":{"main.js":{"bytes":45,"imports":[{"path":"lib.js","kind":"import-statement"}]},"lib.js":{"bytes":11,"imports":[]}},"outputs":{"out.js":{"bytes":47,"entryPoint":"main.js","inputs":{"main.js":{"bytesInOutput":30},"lib.js":{"bytesInOutput":11}}},"out.js.map":{"bytes":124,"inputs":{}}}}"#;
    let analyze = |value: V| object([("command", text("analyze-metafile")), ("metafile", value)]);
    let mut requests = vec![analyze(text("")), analyze(text("{}")), analyze(text(b"{\xff"))];
    for verbose in [false, true] {
        for color in [false, true] {
            let request = with(analyze(text(metafile)), "verbose", V::Bool(verbose));
            requests.push(with(request, "color", V::Bool(color)));
        }
    }
    compare(&requests);
}

struct ScratchDir(PathBuf);

impl ScratchDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("esbuild-service-{name}-{}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn transform_files() {
    let dir = ScratchDir::new("transform");
    let path = |file: &str| fs::os_bytes(dir.0.join(file).into_os_string());
    let request = |path: &[u8], flags: &[&str]| with(transform(path, flags), "inputFS", V::Bool(true));
    let missing = [path("missing"), vec![0xff]].concat();
    compare(&[
        request(&missing, &[]),
        request(&path("missing"), &[]),
        request(&path(""), &[]),
        request(b"", &[]),
        request(b"invalid\0path", &[]),
    ]);

    // Use the same paths twice so that packet bytes, the choice between
    // inline/file output and the exact bytes in both output files are checked.
    let check = |exe: &Path| {
        let mut requests = Vec::new();
        let mut paths = Vec::new();
        for (name, source, flags) in [
            ("empty", b"".as_slice(), &[][..]),
            ("error", b"const x =", &[]),
            ("invalid-flag", b"a", &["--bogus"]),
            ("code-only", b"x", &["--minify"]),
            ("map-only", b"", &["--sourcemap=external"]),
            ("both", b"x", &["--sourcemap=external"]),
            ("no-code", b"x", &["--sourcemap=external"]),
            ("no-map", b"x", &["--sourcemap=external"]),
        ] {
            let file = path(name);
            std::fs::write(fs::os_path(&file), source).unwrap();
            requests.push(request(&file, flags));
            paths.push(file);
            for ext in [".code", ".map"] {
                let file = path(&format!("{name}{ext}"));
                if matches!((name, ext), ("no-code", ".code") | ("no-map", ".map")) {
                    // Failing to create one file must leave the other unaffected.
                    std::fs::create_dir(fs::os_path(&file)).unwrap();
                } else {
                    paths.push(file);
                }
            }
        }
        let output = run(exe, &requests);
        let files = paths
            .iter()
            .map(|path| {
                let path = fs::os_path(path);
                if path.exists() {
                    let data = std::fs::read(&path).unwrap();
                    std::fs::remove_file(&path).unwrap();
                    Some(data)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        for name in ["no-code.code", "no-map.map"] {
            std::fs::remove_dir(dir.0.join(name)).unwrap();
        }
        (output, files)
    };
    assert_eq!(check(common::go_binary()), check(Path::new(RUST)));
}

fn build(key: isize, source: &[u8], write: bool, flags: &[&str]) -> V {
    object([
        ("command", text("build")),
        ("key", V::Int(key)),
        ("context", V::Bool(false)),
        ("write", V::Bool(write)),
        ("entries", V::Array(vec![])),
        ("flags", strings(flags)),
        ("nodePaths", V::Array(vec![])),
        ("absWorkingDir", text(fs::os_bytes(std::env::current_dir().unwrap().into_os_string()))),
        ("stdinContents", V::Bytes(source.to_vec())),
    ])
}

#[test]
fn build_requests() {
    let mut requests = vec![
        build(0, b"", false, &[]),
        build(1, b"", true, &[]),
        build(2, b"console.log('hi')", true, &["--bundle", "--metafile"]),
        build(3, b"const a: string = 'ok'", false, &["--loader=ts", "--minify"]),
        build(
            4,
            b"/*! copyright */ console.log(1)",
            false,
            &["--outfile=result.js", "--legal-comments=external", "--sourcemap", "--metafile"],
        ),
        build(5, b"function f() {", true, &[]),
        build(6, b"foo", false, &["--external:abc"]),
        build(7, b"\x80\xff", false, &["--loader=base64"]),
        build(8, b"", false, &["--invalid"]),
        build(9, b"let x = 0; let x = 1", false, &["--metafile"]),
        build(10, b"a { color: blue; }", true, &["--loader=css", "--minify"]),
        with(build(11, b"const =", false, &[]), "mangleCache", object([])),
    ];
    for (i, cache) in caches().into_iter().enumerate() {
        requests.push(with(
            build(12 + i as isize, b"foo.fixed_ + foo.keep_ + foo.new_", false, &["--mangle-props=_$"]),
            "mangleCache",
            cache,
        ));
    }
    compare(&requests);
}

#[test]
fn build_files() {
    let dir = ScratchDir::new("build");
    std::fs::write(dir.0.join("app.js"), b"import './lib'; console.log('app')").unwrap();
    std::fs::write(dir.0.join("lib.js"), b"console.log('lib')").unwrap();
    let cwd = text(fs::os_bytes(dir.0.clone().into_os_string()));
    let request = |write| {
        object([
            ("command", text("build")),
            ("context", V::Bool(false)),
            ("write", V::Bool(write)),
            ("key", V::Int(0)),
            ("entries", V::Array(vec![strings(&["nested/entry", "app.js"])])),
            ("flags", strings(&["--bundle", "--outdir=out", "--metafile", "--sourcemap"])),
            ("absWorkingDir", cwd.clone()),
            ("nodePaths", strings(&["missing", "other"])),
        ])
    };
    compare(&[
        request(false),
        with(
            with(build(1, b"import './lib'", false, &["--bundle"]), "absWorkingDir", cwd.clone()),
            "stdinResolveDir",
            cwd.clone(),
        ),
    ]);
    let check = |exe: &Path| {
        let response = run(exe, &[request(true)]);
        let code = std::fs::read(dir.0.join("out/nested/entry.js")).unwrap();
        let map = std::fs::read(dir.0.join("out/nested/entry.js.map")).unwrap();
        std::fs::remove_dir_all(dir.0.join("out")).unwrap();
        (response, code, map)
    };
    assert_eq!(check(common::go_binary()), check(Path::new(RUST)));
}

// Check the two early returns in service_test.go against the live service as
// well as checking the onLoad filter and Go's distinct empty-filter error.
#[test]
fn plugin_and_context_errors() {
    let invalid_plugin = |key: isize, kind: &str, filter: &str| {
        let callback = object([("id", V::Int(0)), ("filter", text(filter)), ("namespace", text(""))]);
        let plugin = object([
            ("name", text("test")),
            ("onEnd", V::Bool(false)),
            ("onResolve", V::Array(vec![])),
            ("onLoad", V::Array(vec![])),
        ]);
        with(build(key, b"", false, &[]), "plugins", V::Array(vec![with(plugin, kind, V::Array(vec![callback]))]))
    };
    compare(&[
        invalid_plugin(0, "onResolve", "x(?=y)"),
        invalid_plugin(1, "onLoad", "["),
        invalid_plugin(2, "onLoad", ""),
        with(build(3, b"", false, &["--external:test"]), "context", V::Bool(true)),
    ]);
}

#[test]
fn malformed_mangle_cache_diagnostics() {
    let flags = ["--log-level=error", "--log-style=clang", "--color=true"];
    let cache = object([("invalid", V::Int(1))]);
    compare(&[with(transform(b"x", &flags), "mangleCache", cache.clone())]);
    compare(&[with(build(0, b"x", false, &flags), "mangleCache", cache.clone())]);

    // A transform checks the cache before parsing, but a build only checks
    // it after a successful scan. Flag parsing takes precedence in both.
    compare(&[
        with(transform(b"let =", &["--legal-comments=linked"]), "mangleCache", cache.clone()),
        with(transform(b"let =", &["--mangle-props=["]), "mangleCache", cache.clone()),
        with(transform(b"let =", &["--define:invalid.name=a+b"]), "mangleCache", cache.clone()),
    ]);
    let silent = ["--log-level=silent"];
    let invalid = ["--log-level=silent", "--invalid-flag"];
    compare(&[
        with(transform(b"let =", &silent), "mangleCache", cache.clone()),
        with(transform(b"let =", &invalid), "mangleCache", cache.clone()),
        with(build(1, b"let =", false, &silent), "mangleCache", cache.clone()),
        with(build(2, b"let =", false, &invalid), "mangleCache", cache.clone()),
        with(build(3, b"x", false, &["--log-level=silent", "--external:x"]), "mangleCache", cache),
    ]);
}
