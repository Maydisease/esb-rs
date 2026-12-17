// Compare both directions of the stdio protocol with the pinned Go service.
// The host must keep reading (and answering callbacks) during each command.
mod common;

use esbuild_cmd::{decode_packet, encode_packet, Packet, PacketValue as V, ESBUILD_VERSION};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);
const KEY: V = V::Int(42);

fn text(value: &str) -> V {
    V::String(value.as_bytes().to_vec())
}

fn strings(values: &[&str]) -> V {
    V::Array(values.iter().map(|s| text(s)).collect())
}

fn object<const N: usize>(fields: [(&str, V); N]) -> V {
    V::Map(fields.into_iter().map(|(key, value)| (key.as_bytes().to_vec(), value)).collect())
}

fn fields(value: &mut V) -> &mut HashMap<Vec<u8>, V> {
    let V::Map(map) = value else { panic!("expected map, got {value:?}") };
    map
}

fn field<'a>(value: &'a V, key: &str) -> &'a V {
    let V::Map(map) = value else { panic!("expected map, got {value:?}") };
    map.get(key.as_bytes()).unwrap_or_else(|| panic!("missing {key} in {value:?}"))
}

fn success() -> V {
    object([("errors", strings(&[])), ("warnings", strings(&[]))])
}

fn message(text_value: &str) -> V {
    object([
        ("id", text("")),
        ("pluginName", text("host")),
        ("text", text(text_value)),
        ("detail", V::Int(123)),
        ("location", V::Null),
        ("notes", V::Array(vec![object([("text", text("associated note")), ("location", V::Null)])])),
    ])
}

struct Session {
    child: Child,
    incoming: Receiver<Vec<u8>>,
    reader: Option<thread::JoinHandle<()>>,
    next_id: u32,
    transcript: Vec<Packet>,
}

impl Drop for Session {
    fn drop(&mut self) {
        // In particular, a failed assertion can leave a child waiting for the
        // host's response to a callback. Closing stdin alone won't unblock it.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Session {
    fn start(binary: &Path, ping: bool) -> Self {
        let mut cmd = Command::new(binary);
        cmd.arg(format!("--service={ESBUILD_VERSION}"));
        if ping {
            cmd.arg("--ping");
        }
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, incoming) = mpsc::channel();
        let reader = thread::spawn(move || loop {
            let mut len = [0; 4];
            if stdout.read(&mut len[..1]).unwrap() == 0 {
                return;
            }
            stdout.read_exact(&mut len[1..]).unwrap();
            let size = u32::from_le_bytes(len) as usize;
            assert!(size < 1 << 24, "bad service frame size {size}");
            let mut frame = len.to_vec();
            frame.resize(size + 4, 0);
            stdout.read_exact(&mut frame[4..]).unwrap();
            if tx.send(frame).is_err() {
                return;
            }
        });
        let s = Self { child, incoming, reader: Some(reader), next_id: 100, transcript: vec![] };
        let version = s.incoming.recv_timeout(TIMEOUT).unwrap();
        assert_eq!(&version[4..], ESBUILD_VERSION.as_bytes(), "handshake from {binary:?}");
        s
    }

    fn finish(mut self) -> Vec<Packet> {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + TIMEOUT;
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "service did not exit after EOF");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(self.child.wait().unwrap().success());
        self.reader.take().unwrap().join().unwrap();
        assert_eq!(self.incoming.try_recv(), Err(mpsc::TryRecvError::Disconnected), "unexpected trailing frame");
        std::mem::take(&mut self.transcript)
    }

    fn send(&mut self, packet: Packet) {
        self.child.stdin.as_mut().unwrap().write_all(&encode_packet(&packet)).unwrap();
    }

    fn request(&mut self, command: &str, mut args: V) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        fields(&mut args).insert(b"command".to_vec(), text(command));
        fields(&mut args).insert(b"key".to_vec(), KEY);
        self.send(Packet { id, is_request: true, value: args });
        id
    }

    fn reply(&mut self, id: u32, value: V) {
        self.send(Packet { id, is_request: false, value });
    }

    fn receive(&mut self) -> Packet {
        let frame = self.incoming.recv_timeout(TIMEOUT).expect("awaiting service packet");
        let packet = decode_packet(&frame[4..]).expect("invalid service packet");
        // Check the entire wire representation, including map key ordering,
        // before normalizing any dynamic fields or concurrent response order.
        assert_eq!(encode_packet(&packet), frame);
        self.transcript.push(packet.clone());
        packet
    }

    fn response(&mut self, id: u32) -> V {
        let p = self.receive();
        assert_eq!((p.is_request, p.id), (false, id), "unexpected packet: {p:?}");
        p.value
    }

    fn call(&mut self, command: &str, args: V) -> V {
        let id = self.request(command, args);
        self.response(id)
    }

    fn callback(&mut self, command: &str) -> Packet {
        let p = self.receive();
        assert!(p.is_request, "expected {command}, got {p:?}");
        assert_eq!(field(&p.value, "command"), &text(command));
        p
    }

    // Watch acknowledgement and the initial build callback can race. So
    // can the rebuild and cancel acknowledgements once the build is done.
    fn unordered_pair(&mut self) -> [Packet; 2] {
        self.receive();
        self.receive();
        let n = self.transcript.len();
        let pair = &mut self.transcript[n - 2..];
        pair.sort_by_key(|p| (p.is_request, p.id));
        [pair[0].clone(), pair[1].clone()]
    }

    fn context(&mut self, stdin: &[u8], flags: &[&str], plugins: Option<V>) {
        assert_eq!(self.call("build", build_args(stdin, flags, plugins)), success());
    }
}

fn build_args(stdin: &[u8], flags: &[&str], plugins: Option<V>) -> V {
    let mut args = object([
        ("context", V::Bool(true)),
        ("write", V::Bool(false)),
        ("entries", strings(&[])),
        ("flags", strings(flags)),
        ("absWorkingDir", text(env!("CARGO_MANIFEST_DIR"))),
        ("nodePaths", strings(&[])),
        ("stdinContents", V::Bytes(stdin.to_vec())),
    ]);
    if let Some(plugins) = plugins {
        fields(&mut args).insert(b"plugins".to_vec(), plugins);
    }
    args
}

fn compare(ping: bool, script: impl Fn(&mut Session) + Sync) {
    let run = |binary: &Path| {
        let mut service = Session::start(binary, ping);
        script(&mut service);
        service.finish()
    };
    let go = common::go_binary();
    let (actual, expected) = thread::scope(|scope| {
        let expected = scope.spawn(|| run(go));
        let actual = run(Path::new(env!("CARGO_BIN_EXE_esbuild")));
        (actual, expected.join().unwrap())
    });
    assert_eq!(actual.len(), expected.len());
    for (index, (rust, go)) in actual.iter().zip(&expected).enumerate() {
        assert_eq!(encode_packet(rust), encode_packet(go), "service frame {index}: Rust {rust:?}, Go {go:?}");
    }
}

#[test]
fn dispose_takes_effect_before_waiting_for_rebuild() {
    compare(false, |s| {
        s.context(b"let answer = 42", &["--log-level=silent", "--metafile"], None);
        assert_eq!(s.call("cancel", object([])), object([]));
        let rebuild = s.request("rebuild", object([]));
        let end = s.callback("on-end");
        assert_eq!(field(&end.value, "errors"), &strings(&[]));
        let dispose = s.request("dispose", object([]));

        // Keep on-end pending. Subsequent commands must see the disposed
        // context immediately, even though dispose can't respond yet.
        for (command, error) in [("rebuild", "Cannot rebuild"), ("watch", "Cannot watch"), ("serve", "Cannot serve")] {
            assert_eq!(s.call(command, object([])), object([("error", text(error))]));
        }
        assert_eq!(s.call("dispose", object([])), object([]));
        assert_eq!(s.call("cancel", object([])), object([]));
        s.reply(
            end.id,
            object([
                ("errors", V::Array(vec![message("end error")])),
                ("warnings", V::Array(vec![message("end warning")])),
            ]),
        );
        let result = s.response(rebuild);
        assert_ne!(field(&result, "errors"), &strings(&[]));
        assert_ne!(field(&result, "warnings"), &strings(&[]));
        assert_eq!(s.response(dispose), object([]));
        assert_eq!(
            s.call("resolve", object([])),
            object([("error", text("Cannot call \"resolve\" on an inactive build"))])
        );
        // Reusing the key catches stale entries in the active build table.
        s.context(b"", &[], None);
        assert_eq!(s.call("dispose", object([])), object([]));
    });
}

fn filter(id: isize, pattern: &str, namespace: &str) -> V {
    object([("id", V::Int(id)), ("filter", text(pattern)), ("namespace", text(namespace))])
}

fn plugin(on_end: bool) -> V {
    V::Array(vec![object([
        ("name", text("virtual")),
        ("onEnd", V::Bool(on_end)),
        (
            "onResolve",
            V::Array(vec![filter(10, "^virtual:", ""), filter(11, "nested$", "in"), filter(12, ".*", "wrong")]),
        ),
        ("onLoad", V::Array(vec![filter(20, "^resolved$", "out"), filter(21, "^resolved$", "wrong")])),
    ])])
}

#[test]
fn plugin_callbacks_and_nested_resolve() {
    compare(false, |s| {
        s.context(
            b"import answer from 'virtual:entry'; console.log(answer)",
            &["--log-level=silent", "--bundle", "--format=esm"],
            Some(plugin(true)),
        );
        let rebuild = s.request("rebuild", object([]));
        let start = s.callback("on-start");
        // build.resolve() must work while the service is waiting for onStart.
        let path = text("virtual:nested");
        let missing = s.call("resolve", object([("path", path.clone())]));
        assert_ne!(field(&missing, "errors"), &strings(&[]));
        for (kind, error) in [
            (text(""), "Invalid kind: \"\""),
            (text("other"), "Invalid kind: \"other\""),
            (V::String(vec![0xff]), "Invalid kind: \"\\xff\""),
        ] {
            let invalid = s.call("resolve", object([("path", path.clone()), ("kind", kind)]));
            assert_eq!(invalid, object([("error", text(error))]));
        }
        for kind in [
            "entry-point",
            "import-statement",
            "require-call",
            "dynamic-import",
            "require-resolve",
            "import-rule",
            "composes-from",
            "url-token",
        ] {
            let resolve = s.request(
                "resolve",
                object([
                    ("path", path.clone()),
                    ("pluginName", text("proxy")),
                    ("kind", text(kind)),
                    ("namespace", text("in")),
                    ("importer", text("parent")),
                    ("resolveDir", text(env!("CARGO_MANIFEST_DIR"))),
                    ("with", object([("type", text("json"))])),
                    ("pluginData", V::Int(111)),
                ]),
            );
            let callback = s.callback("on-resolve");
            assert_eq!(field(&callback.value, "kind"), &text(kind));
            assert_eq!(field(&callback.value, "ids"), &V::Array(vec![V::Int(10), V::Int(11)]));
            s.reply(
                callback.id,
                object([
                    ("id", V::Int(11)),
                    ("path", text("redirected")),
                    ("namespace", text("out")),
                    ("suffix", text("?test")),
                    ("sideEffects", V::Bool(false)),
                    ("pluginData", V::Int(222)),
                ]),
            );
            let result = s.response(resolve);
            assert_eq!(field(&result, "path"), &text("redirected"));
            assert_eq!(field(&result, "pluginData"), &V::Int(222));
        }
        s.reply(start.id, success());
        let resolve = s.callback("on-resolve");
        assert_eq!(field(&resolve.value, "ids"), &V::Array(vec![V::Int(10)]));
        s.reply(
            resolve.id,
            object([
                ("id", V::Int(10)),
                ("path", text("resolved")),
                ("namespace", text("out")),
                ("suffix", text("#fragment")),
                ("pluginData", V::Int(333)),
                ("sideEffects", V::Bool(true)),
            ]),
        );
        let load = s.callback("on-load");
        assert_eq!(field(&load.value, "pluginData"), &V::Int(333));
        s.reply(
            load.id,
            object([
                ("id", V::Int(20)),
                ("loader", text("ts")),
                ("contents", V::Bytes(b"const n: number = 42; export default n".to_vec())),
                ("pluginData", V::Int(444)),
                ("warnings", V::Array(vec![message("from load")])),
            ]),
        );
        let end = s.callback("on-end");
        assert_eq!(field(&end.value, "errors"), &strings(&[]));
        assert_ne!(field(&end.value, "outputFiles"), &strings(&[]));
        s.reply(end.id, object([]));
        assert_ne!(field(&s.response(rebuild), "warnings"), &strings(&[]));
        assert_eq!(s.call("dispose", object([])), object([]));
    });
}

#[test]
fn cancel_waits_for_pending_rebuild_and_resets() {
    compare(false, |s| {
        s.context(b"export default 42", &["--log-level=silent"], Some(plugin(false)));
        let rebuild = s.request("rebuild", object([]));
        let start = s.callback("on-start");
        let cancel = s.request("cancel", object([]));
        // Hold the build in onStart while the cancellation takes effect.
        // A reply here would let JS start its next build too early.
        assert_eq!(s.incoming.recv_timeout(Duration::from_millis(100)), Err(mpsc::RecvTimeoutError::Timeout));
        s.reply(start.id, success());
        let end = s.callback("on-end");
        assert_ne!(field(&end.value, "errors"), &strings(&[]));
        s.reply(end.id, object([]));
        let [result, done] = s.unordered_pair();
        assert_eq!((result.id, result.is_request), (rebuild, false));
        assert_eq!(field(&result.value, "errors"), field(&end.value, "errors"));
        assert_eq!(done, Packet { id: cancel, is_request: false, value: object([]) });

        // A later rebuild must not inherit cancellation from the first one.
        let rebuild = s.request("rebuild", object([]));
        let start = s.callback("on-start");
        s.reply(start.id, success());
        let end = s.callback("on-end");
        assert_eq!(field(&end.value, "errors"), &strings(&[]));
        s.reply(end.id, object([]));
        assert_eq!(s.response(rebuild), success());
        assert_eq!(s.call("dispose", object([])), object([]));
    });
}

#[test]
fn watch_build_and_duplicate_watch() {
    compare(false, |s| {
        // Automatic watch rebuilds only proxy on-end if a host callback
        // needs it or stdout would otherwise corrupt the protocol.
        for (on_end, write) in [(true, false), (false, false), (false, true)] {
            let mut args = build_args(b"console.log(123)", &["--log-level=silent"], Some(plugin(on_end)));
            fields(&mut args).insert(b"write".to_vec(), V::Bool(write));
            assert_eq!(s.call("build", args), success());
            let watch = s.request("watch", object([("delay", V::Int(23))]));
            let [ack, start] = s.unordered_pair();
            assert_eq!(ack, Packet { id: watch, is_request: false, value: object([]) });
            assert!(start.is_request);
            assert_eq!(field(&start.value, "command"), &text("on-start"));
            s.reply(start.id, success());
            if on_end || write {
                let end = s.callback("on-end");
                assert_eq!(field(&end.value, "errors"), &strings(&[]));
                if write {
                    assert_eq!(field(&end.value, "writeToStdout"), &V::Bytes(b"console.log(123);\n".to_vec()));
                } else {
                    assert_ne!(field(&end.value, "outputFiles"), &strings(&[]));
                }
                s.reply(end.id, object([]));
            }
            assert_eq!(s.call("watch", object([])), object([("error", text("Watch mode has already been enabled"))]));
            assert_eq!(s.call("dispose", object([])), object([]));
        }
    });
}

#[test]
fn serve_and_wait_for_request_callback_before_disposing() {
    compare(false, |s| {
        s.context(b"console.log(42)", &["--log-level=silent", "--outfile=out.js"], None);
        let serve = |origin: &str| {
            object([
                ("host", text("127.0.0.1")),
                ("port", V::Int(0)),
                ("onRequest", V::Bool(true)),
                ("corsOrigin", strings(&[origin])),
            ])
        };
        assert_eq!(s.call("serve", serve("a*b*c")), object([("error", text("Invalid origin: a*b*c"))]));
        let mut result = s.call("serve", serve("https://example.test"));
        if let Some(error) = fields(&mut result).get(b"error".as_slice()) {
            // In a sandbox denying loopback listeners, still compare the
            // actual bind failure returned by both service processes.
            assert!(
                error == &text("listen tcp4 127.0.0.1:0: bind: operation not permitted")
                    || error == &text("listen tcp4 127.0.0.1:0: bind: permission denied"),
                "unexpected serve failure: {error:?}"
            );
            assert_eq!(s.call("dispose", object([])), object([]));
            return;
        }
        let V::Int(port) = field(&result, "port") else { panic!("missing port: {result:?}") };
        let port = u16::try_from(*port).unwrap();
        assert_ne!(port, 0);
        fields(&mut s.transcript.last_mut().unwrap().value).insert(b"port".to_vec(), V::Int(0));
        assert_eq!(s.call("serve", serve("*")), object([("error", text("Serve mode has already been enabled"))]));
        let mut client = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), TIMEOUT).unwrap();
        client.set_read_timeout(Some(TIMEOUT)).unwrap();
        client.set_write_timeout(Some(TIMEOUT)).unwrap();
        client
            .write_all(
                b"GET /out.js?q=1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\
            Origin: https://example.test\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(headers.starts_with("HTTP/1.1 200 "), "{response}");
        assert!(headers.lines().any(|h| h.eq_ignore_ascii_case("access-control-allow-origin: https://example.test")));
        assert_eq!(body, "console.log(42);\n");
        let request = s.callback("serve-request");
        let args = field(&request.value, "args");
        assert_eq!(field(args, "remoteAddress"), &text(&client.local_addr().unwrap().to_string()));
        assert_eq!(field(args, "method"), &text("GET"));
        assert_eq!(field(args, "path"), &text("/out.js"));
        assert_eq!(field(args, "status"), &V::Int(200));
        assert!(matches!(field(args, "timeInMS"), V::Int(0..)));
        let args = fields(&mut s.transcript.last_mut().unwrap().value).get_mut(b"args".as_slice()).unwrap();
        fields(args).insert(b"remoteAddress".to_vec(), text("127.0.0.1:0"));
        fields(args).insert(b"timeInMS".to_vec(), V::Int(0));

        let dispose = s.request("dispose", object([]));
        assert_eq!(s.call("rebuild", object([])), object([("error", text("Cannot rebuild"))]));
        s.reply(request.id, object([]));
        assert_eq!(s.response(dispose), object([]));
    });
}

#[test]
fn ping_is_a_callback_and_serve_stop_is_not_a_command() {
    compare(true, |s| {
        let ping = s.callback("ping");
        for command in ["ping", "serve-stop"] {
            assert_eq!(s.call(command, object([])), object([("error", text(&format!("Invalid command: {command}")))]));
        }
        s.reply(ping.id, object([]));
        let next = s.callback("ping");
        assert_eq!(next.id, ping.id + 1);
        s.reply(next.id, object([]));
    });
}

#[test]
fn plugin_errors_and_invalid_loader() {
    compare(false, |s| {
        s.context(b"import 'virtual:entry'", &["--log-level=silent", "--bundle"], Some(plugin(false)));
        for failure in ["on-resolve", "on-load", "loader"] {
            let rebuild = s.request("rebuild", object([]));
            let start = s.callback("on-start");
            s.reply(start.id, success());
            let resolve = s.callback("on-resolve");
            if failure == "on-resolve" {
                s.reply(resolve.id, object([("id", V::Int(10)), ("error", text("resolve failed"))]));
            } else {
                s.reply(
                    resolve.id,
                    object([("id", V::Int(10)), ("path", text("resolved")), ("namespace", text("out"))]),
                );
                let load = s.callback("on-load");
                let error =
                    if failure == "loader" { ("loader", text("invalid")) } else { ("error", text("load failed")) };
                s.reply(load.id, object([("id", V::Int(20)), error]));
            }
            let end = s.callback("on-end");
            assert_ne!(field(&end.value, "errors"), &strings(&[]), "missing {failure} error");
            s.reply(end.id, object([]));
            assert_eq!(field(&s.response(rebuild), "errors"), field(&end.value, "errors"));
        }
        assert_eq!(s.call("dispose", object([])), object([]));
    });
}

#[test]
fn dispose_waits_for_an_outstanding_resolve() {
    compare(false, |s| {
        s.context(b"", &["--log-level=silent", "--bundle"], Some(plugin(false)));
        let resolve = s.request("resolve", object([("path", text("virtual:pending")), ("kind", text("require-call"))]));
        let callback = s.callback("on-resolve");
        let dispose = s.request("dispose", object([]));
        assert_eq!(s.call("rebuild", object([])), object([("error", text("Cannot rebuild"))]));
        s.reply(callback.id, object([("path", text("some-package")), ("external", V::Bool(true))]));
        assert_eq!(field(&s.response(resolve), "external"), &V::Bool(true));
        assert_eq!(s.response(dispose), object([]));
    });
}

#[test]
fn one_shot_build_can_resolve_until_the_build_returns() {
    compare(false, |s| {
        let mut args = build_args(
            b"export { default } from 'virtual:entry'",
            &["--log-level=silent", "--bundle", "--format=esm"],
            Some(plugin(true)),
        );
        fields(&mut args).insert(b"context".to_vec(), V::Bool(false));
        let build = s.request("build", args);
        let start = s.callback("on-start");
        let nested = object([("path", text("virtual:other")), ("kind", text("import-statement"))]);
        let resolve = s.request("resolve", nested.clone());
        let callback = s.callback("on-resolve");
        s.reply(callback.id, object([("external", V::Bool(true))]));
        assert_eq!(field(&s.response(resolve), "external"), &V::Bool(true));

        s.reply(start.id, success());
        let resolve = s.callback("on-resolve");
        s.reply(resolve.id, object([("path", text("resolved")), ("namespace", text("out"))]));
        let load = s.callback("on-load");
        s.reply(load.id, object([("loader", text("binary")), ("contents", V::Bytes(vec![0, 128, 255]))]));
        // With context=false the host runs onEnd itself from the build result.
        let result = s.response(build);
        assert_eq!(field(&result, "errors"), &strings(&[]));
        assert_ne!(field(&result, "outputFiles"), &strings(&[]));
        assert_eq!(
            s.call("resolve", nested),
            object([("error", text("Cannot call \"resolve\" on an inactive build"))])
        );
    });
}

// Note: The embedded Rust loop also releases contexts if its host disappears
// mid-callback. In Go the process can wait indefinitely for a dispose packet.
#[test]
fn disconnect_during_on_end_releases_the_context() {
    let mut s = Session::start(Path::new(env!("CARGO_BIN_EXE_esbuild")), false);
    s.context(b"export default 1", &["--log-level=silent"], None);
    let rebuild = s.request("rebuild", object([]));
    s.callback("on-end");
    drop(s.child.stdin.take());
    let result = s.response(rebuild);
    let V::Array(errors) = field(&result, "errors") else { panic!("missing errors") };
    assert_eq!(errors.len(), 1);
    assert_eq!(field(&errors[0], "text"), &text("The service was stopped"));
    s.finish();
}
