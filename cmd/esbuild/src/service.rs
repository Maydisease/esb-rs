// This implements a simple long-running service over stdin/stdout. Each
// incoming request is an array of strings, and each outgoing response is a map
// of strings to byte slices. All values are length-prefixed using 32-bit
// little endian integers.

use crate::{
    decode_packet, encode_packet, read_length_prefixed_slice, write_uint32, Packet, PacketValue as Value,
    ESBUILD_VERSION,
};
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::Duration;

mod build;
mod codec;
mod plugins;
use codec::*;

type Object = HashMap<Vec<u8>, Value>;

fn obj<const N: usize>(fields: [(&str, Value); N]) -> Object {
    fields.into_iter().map(|(k, v)| (k.as_bytes().to_vec(), v)).collect()
}

fn field<'a>(map: &'a Object, key: &str) -> &'a Value {
    map.get(key.as_bytes()).unwrap_or(&Value::Null)
}

fn string(s: impl AsRef<[u8]>) -> Value {
    Value::String(s.as_ref().to_vec())
}

impl Value {
    fn raw(&self) -> &[u8] {
        match self {
            Self::String(s) | Self::Bytes(s) => s,
            _ => &[],
        }
    }

    // Note: Convert only fields for which the public API requires UTF-8.
    fn text(&self) -> String {
        String::from_utf8_lossy(self.raw()).into_owned()
    }

    fn array(&self) -> &[Value] {
        if let Self::Array(values) = self {
            values
        } else {
            &[]
        }
    }

    fn object(&self) -> &Object {
        let Self::Map(map) = self else { panic!("Expected an object") };
        map
    }

    fn int(&self) -> isize {
        if let Self::Int(n) = self {
            *n
        } else {
            0
        }
    }

    fn boolean(&self) -> bool {
        matches!(self, Self::Bool(true))
    }
}

fn response(id: u32, value: Object) -> Vec<u8> {
    encode_packet(&Packet { id, is_request: false, value: Value::Map(value) })
}

fn encode_error_packet(id: u32, err: impl AsRef<[u8]>) -> Vec<u8> {
    response(id, obj([("error", string(err))]))
}

// Note: Unlike the service keep-alive counter, these groups can have
// multiple simultaneous waiters (e.g. two concurrent calls to cancel).
#[derive(Default)]
struct WaitGroup {
    count: Mutex<usize>,
    ready: Condvar,
}

impl WaitGroup {
    fn add(&self) {
        *self.count.lock().unwrap() += 1;
    }

    fn done(&self) {
        let mut count = self.count.lock().unwrap();
        *count -= 1;
        if *count == 0 {
            self.ready.notify_all();
        }
    }

    fn wait(&self) {
        drop(self.ready.wait_while(self.count.lock().unwrap(), |count| *count != 0).unwrap());
    }
}

#[derive(Default)]
struct ActiveBuild {
    state: Mutex<BuildState>,
    dispose_wait_group: WaitGroup, // Allows "dispose" to wait for all active tasks
}

// These are guarded by the mutex
#[derive(Default)]
struct BuildState {
    ctx: Option<Arc<dyn api::BuildContext>>,
    plugin_resolve: Option<api::ResolveCallback>,
    rebuild_wait_group: Option<Arc<WaitGroup>>, // Allows "cancel" to wait for all active rebuilds
    within_rebuild_count: usize,
    did_get_cancel: bool,
}

#[derive(Default)]
struct ServiceState {
    active_builds: HashMap<isize, Arc<ActiveBuild>>,
    callbacks: HashMap<u32, mpsc::Sender<Value>>,
    next_request_id: u32,
    closed: bool,
}

struct ServiceType {
    state: Mutex<ServiceState>,
    outgoing_packets: mpsc::SyncSender<Option<Vec<u8>>>, // Always use "send_packet" instead of sending on this channel
    keep_alive_wait_group: helpers::ThreadSafeWaitGroup,
}

impl ServiceType {
    fn new(outgoing_packets: mpsc::SyncSender<Option<Vec<u8>>>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::default(),
            outgoing_packets,
            keep_alive_wait_group: helpers::make_thread_safe_wait_group(),
        })
    }

    fn get_active_build(&self, key: isize) -> Option<Arc<ActiveBuild>> {
        self.state.lock().unwrap().active_builds.get(&key).cloned()
    }

    fn create_active_build(&self, key: isize) -> Arc<ActiveBuild> {
        let mut state = self.state.lock().unwrap();
        assert!(!state.active_builds.contains_key(&key), "Internal error");
        let active_build = Arc::new(ActiveBuild::default());
        state.active_builds.insert(key, active_build.clone());

        // This pairs with "Done()" in "destroyActiveBuild"
        self.keep_alive_wait_group.add(1);
        active_build
    }

    fn destroy_active_build(&self, key: isize) {
        let build = self.state.lock().unwrap().active_builds.remove(&key);
        assert!(build.is_some(), "Internal error");

        // This pairs with "Add()" in "createActiveBuild"
        self.keep_alive_wait_group.done();
    }

    fn close(&self) {
        let mut state = self.state.lock().unwrap();
        state.closed = true;
        state.callbacks.clear();
    }
}

pub fn run_service(send_pings: bool) {
    if run_service_impl(send_pings, io::stdin().lock(), io::stdout(), true).is_err() {
        std::process::exit(1);
    }
}

/// Run the same packet loop on borrowed streams without terminating the process on I/O errors.
pub fn run_service_with_io(send_pings: bool, reader: impl Read, writer: impl Write + Send) -> io::Result<()> {
    run_service_impl(send_pings, reader, writer, false)
}

fn run_service_impl(
    send_pings: bool,
    mut reader: impl Read,
    mut writer: impl Write + Send,
    exit_on_write_error: bool,
) -> io::Result<()> {
    logger::set_api(logger::JSAPI);
    let (outgoing, packets) = mpsc::sync_channel(0);
    let service = ServiceType::new(outgoing);
    let mut buffer = [0; 16 * 1024];
    let mut stream = Vec::new();

    // The protocol always starts with the version
    let mut version = Vec::new();
    write_uint32(&mut version, ESBUILD_VERSION.len() as u32);
    version.extend_from_slice(ESBUILD_VERSION.as_bytes());
    writer.write_all(&version)?;
    writer.flush()?;

    thread::scope(|scope| {
        // Write packets on a single goroutine so they aren't interleaved
        let output_service = &service;
        let output = scope.spawn(move || -> io::Result<()> {
            let service = output_service;
            while let Ok(Some(packet)) = packets.recv() {
                let result = writer.write_all(&packet).and_then(|()| writer.flush());
                service.keep_alive_wait_group.done(); // Pairs with "Add()" in send_packet
                if let Err(err) = result {
                    if exit_on_write_error {
                        std::process::exit(1); // I/O error, stdin may still be blocked
                    }
                    service.close();
                    return Err(err);
                }
            }
            Ok(())
        });

        // Wait for the last response to be written to stdout before returning from
        // the enclosing function, which will return from "main()" and exit.
        service.keep_alive_wait_group.add(1);

        // Periodically ping the host even when we're idle. This will catch cases
        // where the host has disappeared and will never send us anything else but
        // we incorrectly think we are still needed. In that case we will now try
        // to write to stdout and fail, and then know that we should exit.
        let (stop, stopped) = mpsc::channel::<()>();
        let ping = send_pings.then(|| {
            let service = &service;
            scope.spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = stopped.recv_timeout(Duration::from_secs(1)) {
                    if service.send_request(obj([("command", string("ping"))])).is_none() {
                        break;
                    }
                }
            })
        });

        // Note: A decoder panic must not leave scoped threads blocked on
        // a channel while unwinding. Close them before propagating the panic.
        let input = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loop {
            // Read more data from stdin
            match reader.read(&mut buffer) {
                Ok(0) => break Ok(()), // End of stdin
                Ok(n) => stream.extend_from_slice(&buffer[..n]),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Err(err) => break Err(err),
            }

            // Process all complete (i.e. not partial) packets
            let mut bytes = stream.as_slice();
            while let Some((packet, after_packet)) = read_length_prefixed_slice(bytes) {
                bytes = after_packet;
                // Note: decode_packet already copies data used on another goroutine.
                service.handle_incoming_packet(packet);
            }

            // Move the remaining partial packet to the end to avoid reallocating
            stream.drain(..stream.len() - bytes.len());
        }));

        // Note: This service can be embedded. Wake outstanding callbacks and stop
        // the ping thread on EOF instead of relying on process exit for cleanup.
        drop(stop);
        service.close();
        // Note: A disconnected host cannot send dispose. Also release contexts
        // that are still open to avoid leaking watchers or an embedded session.
        let keys: Vec<_> = service.state.lock().unwrap().active_builds.keys().copied().collect();
        for key in keys {
            if let Some(build) = service.get_active_build(key) {
                let ctx = build.state.lock().unwrap().ctx.take();
                if let Some(ctx) = ctx {
                    service.dispose(key, &build, ctx);
                }
            }
        }
        if let Some(ping) = ping {
            ping.join().unwrap();
        }
        service.keep_alive_wait_group.done();
        service.keep_alive_wait_group.wait();
        let _ = service.outgoing_packets.send(None);
        output.join().unwrap()?;
        match input {
            Ok(result) => result,
            Err(payload) => std::panic::resume_unwind(payload),
        }
    })
}

impl ServiceType {
    // Each packet added to "outgoingPackets" must also add to the wait group
    fn send_packet(&self, packet: Vec<u8>) {
        self.keep_alive_wait_group.add(1); // The writer thread will call "Done()"
        if self.outgoing_packets.send(Some(packet)).is_err() {
            self.keep_alive_wait_group.done();
        }
    }

    // This will either block until the request has been sent and a response has
    // been received, or it will return nil to indicate failure to send due to
    // stdin being closed.
    fn send_request(&self, request: Object) -> Option<Value> {
        let (callback, result) = mpsc::channel();
        let id = {
            let mut state = self.state.lock().unwrap();
            if state.closed {
                return None;
            }
            let id = state.next_request_id;
            state.next_request_id = id.wrapping_add(1);
            state.callbacks.insert(id, callback);
            id
        };
        self.send_packet(encode_packet(&Packet { id, is_request: true, value: Value::Map(request) }));
        result.recv().ok()
    }

    fn respond_async(self: &Arc<Self>, callback: impl FnOnce(&Arc<Self>) -> Vec<u8> + Send + 'static) {
        self.spawn_task(move |service| service.send_packet(callback(service)));
    }

    fn spawn_task(self: &Arc<Self>, callback: impl FnOnce(&Arc<Self>) + Send + 'static) {
        self.keep_alive_wait_group.add(1);
        let service = self.clone();
        thread::spawn(move || {
            struct Done<'a>(&'a helpers::ThreadSafeWaitGroup);
            impl Drop for Done<'_> {
                fn drop(&mut self) {
                    self.0.done();
                }
            }
            let _done = Done(&service.keep_alive_wait_group);
            callback(&service);
        });
    }

    // This function deliberately processes incoming packets sequentially on the
    // same goroutine as the caller. We want calling "dispose" on a context to take
    // effect immediately and to fail all future calls on that context. We don't
    // want "dispose" to accidentally be reordered after any future calls on that
    // context, since those future calls are supposed to fail.
    //
    // If processing a packet could potentially take a while, then the remainder of
    // the work should be run on another goroutine after decoding the command.
    fn handle_incoming_packet(self: &Arc<Self>, bytes: &[u8]) {
        let Some(Packet { id, is_request, value }) = decode_packet(bytes) else { return };
        if !is_request {
            let callback = self.state.lock().unwrap().callbacks.remove(&id);
            // Note: Sending to the one-shot channel never blocks, so no goroutine is needed.
            if let Some(callback) = callback {
                let _ = callback.send(value);
            } else {
                panic!("callback nil for id {id}, value {value:?}");
            }
            return;
        }

        // Handle the request
        let Value::Map(request) = value else { panic!("Expected a request") };
        let command = field(&request, "command").raw();
        let key = field(&request, "key").int();
        match command {
            b"build" => self.respond_async(move |service| service.handle_build_request(id, &request)),
            b"transform" => self.respond_async(move |_| handle_transform_request(id, &request)),
            b"resolve" => {
                if let Some(build) = self.get_active_build(key) {
                    let state = build.state.lock().unwrap();
                    if let Some(resolve) = state.plugin_resolve.clone() {
                        let has_context = state.ctx.is_some();
                        if has_context {
                            build.dispose_wait_group.add();
                        }
                        drop(state);
                        self.spawn_task(move |service| {
                            service.send_packet(plugins::plugin_resolve(resolve, id, &request));
                            if has_context {
                                build.dispose_wait_group.done();
                            }
                        });
                        return;
                    }
                }
                self.send_packet(encode_error_packet(id, r#"Cannot call "resolve" on an inactive build"#));
            }
            b"rebuild" | b"watch" | b"serve" => {
                if let Some(build) = self.get_active_build(key) {
                    let mut state = build.state.lock().unwrap();
                    if let Some(ctx) = state.ctx.clone() {
                        if command == b"rebuild" {
                            state.within_rebuild_count += 1;
                            state.rebuild_wait_group.get_or_insert_with(Arc::default).add();
                        }
                        build.dispose_wait_group.add();
                        drop(state);
                        self.spawn_task(move |service| {
                            let packet = match field(&request, "command").raw() {
                                b"rebuild" => {
                                    let result = ctx.rebuild();
                                    let mut state = build.state.lock().unwrap();
                                    state.within_rebuild_count -= 1;
                                    state.rebuild_wait_group.as_ref().unwrap().done();
                                    if state.within_rebuild_count == 0 {
                                        // Clear the cancel flag now that the last rebuild has finished
                                        state.did_get_cancel = false;

                                        // Clear this to avoid confusion with the next group of rebuilds
                                        state.rebuild_wait_group = None;
                                    }
                                    drop(state);
                                    response(id, diagnostics(&result.errors, &result.warnings))
                                }
                                b"watch" => {
                                    let options = api::WatchOptions { delay: field(&request, "delay").int() };
                                    match ctx.watch(options) {
                                        Err(err) => encode_error_packet(id, err.to_string()),
                                        Ok(()) => response(id, Object::new()),
                                    }
                                }
                                _ => {
                                    let options = service.serve_options(key, &request, &build);
                                    match ctx.serve(options) {
                                        Err(err) => encode_error_packet(id, err.to_string()),
                                        Ok(result) => response(
                                            id,
                                            obj([
                                                ("port", Value::Int(result.port as isize)),
                                                ("hosts", encode_string_array(&result.hosts)),
                                            ]),
                                        ),
                                    }
                                }
                            };
                            service.send_packet(packet);
                            build.dispose_wait_group.done();
                        });
                        return;
                    }
                }
                self.send_packet(encode_error_packet(id, [b"Cannot ".as_slice(), command].concat()));
            }
            b"cancel" => {
                if let Some(build) = self.get_active_build(key) {
                    let mut state = build.state.lock().unwrap();
                    let ctx = state.ctx.clone();
                    let rebuild_wait_group = state.rebuild_wait_group.clone();
                    if state.within_rebuild_count > 0 {
                        // If Go got a "rebuild" message from JS before this, there's a chance
                        // that Go hasn't run "ctx.Rebuild()" by the time our "ctx.Cancel()"
                        // runs below because both of them are on separate goroutines. To
                        // handle this, we set this flag to tell our "OnStart" plugin to cancel
                        // the build in case things happen in that order.
                        state.did_get_cancel = true;
                    }
                    drop(state);
                    if let Some(ctx) = ctx {
                        self.respond_async(move |_| {
                            ctx.cancel();
                            // Block until all manual rebuilds that were active at the time the
                            // "cancel" packet was originally processed have finished. That way
                            // JS can wait for "cancel" to end and be assured that it can call
                            // "rebuild" and have it not merge with any other ongoing rebuilds.
                            if let Some(group) = rebuild_wait_group {
                                group.wait();
                            }
                            // Only return control to JavaScript once the cancel operation has succeeded
                            response(id, Object::new())
                        });
                        return;
                    }
                }
                self.send_packet(response(id, Object::new()));
            }
            b"dispose" => {
                if let Some(build) = self.get_active_build(key) {
                    let ctx = build.state.lock().unwrap().ctx.take();
                    // Release this ref count if it was held
                    if let Some(ctx) = ctx {
                        self.respond_async(move |service| {
                            service.dispose(key, &build, ctx);
                            // Only return control to JavaScript once everything relating to this
                            // build has gracefully ended. Otherwise JavaScript will unregister
                            // everything related to this build and any calls an ongoing build
                            // makes into JavaScript will cause errors, which may be observable.
                            response(id, Object::new())
                        });
                        return;
                    }
                }
                self.send_packet(response(id, Object::new()));
            }
            b"error" => self.respond_async(move |_| {
                // This just exists so that errors during JavaScript API setup get printed
                // nicely to the console. This matters if the JavaScript API setup code
                // swallows thrown errors. We still want to be able to see the error.
                let flags = decode_string_array(field(&request, "flags").array());
                let msg = decode_message_to_private(field(&request, "error").object());
                logger::print_message_to_stderr(&flags, msg);
                response(id, Object::new())
            }),
            b"format-msgs" => self.respond_async(move |_| handle_format_messages_request(id, &request)),
            b"analyze-metafile" => self.respond_async(move |_| handle_analyze_metafile_request(id, &request)),
            // As in Go, "ping" is outbound only and "serve-stop" isn't a command.
            _ => self.send_packet(encode_error_packet(id, [b"Invalid command: ".as_slice(), command].concat())),
        }
    }

    fn serve_options(self: &Arc<Self>, key: isize, request: &Object, build: &Arc<ActiveBuild>) -> api::ServeOptions {
        let mut options = api::ServeOptions {
            host: field(request, "host").text(),
            servedir: field(request, "servedir").text(),
            keyfile: field(request, "keyfile").text(),
            certfile: field(request, "certfile").text(),
            fallback: field(request, "fallback").text(),
            cors: api::CORSOptions { origin: decode_string_array(field(request, "corsOrigin").array()) },
            ..Default::default()
        };
        if let Value::Int(port) = field(request, "port") {
            // 0 is the default value in Go, which we interpret as "try to
            // pick port 8000". So Go uses -1 as the sentinel value instead.
            options.port = if *port == 0 { -1 } else { *port };
        }
        if field(request, "onRequest").boolean() {
            let service = self.clone();
            let build = Arc::downgrade(build);
            options.on_request = Some(Arc::new(move |args| {
                // This could potentially be called after we return from
                // "Dispose()". If it does, then make sure we don't call into
                // JavaScript because we'll get an error. Also make sure that
                // if we do call into JavaScript, we wait to call "Dispose()"
                // until JavaScript has returned back to us.
                let Some(build) = build.upgrade() else { return };
                let state = build.state.lock().unwrap();
                if state.ctx.is_none() {
                    return;
                }
                build.dispose_wait_group.add();
                drop(state);
                service.send_request(obj([
                    ("command", string("serve-request")),
                    ("key", Value::Int(key)),
                    (
                        "args",
                        Value::Map(obj([
                            ("remoteAddress", string(args.remote_address)),
                            ("method", string(args.method)),
                            ("path", string(args.path)),
                            ("status", Value::Int(args.status)),
                            ("timeInMS", Value::Int(args.time_in_ms)),
                        ])),
                    ),
                ]));
                build.dispose_wait_group.done();
            }));
        }
        options
    }

    fn dispose(&self, key: isize, build: &ActiveBuild, ctx: Arc<dyn api::BuildContext>) {
        // While "Dispose()" will wait for any existing operations on the
        // context to finish, we also don't want to start any new operations.
        // That can happen because operations (e.g. "Rebuild()") are started
        // from a separate goroutine without locking the build mutex. This
        // uses a WaitGroup to handle this case. If that happened, then we'll
        // wait for it here before disposing. Once the wait is over, no more
        // operations can happen on the context because we have already
        // zeroed out the shared context pointer above.
        build.dispose_wait_group.done();
        build.dispose_wait_group.wait();
        ctx.dispose();
        self.destroy_active_build(key);
    }
}

fn service_stopped() -> api::Error {
    Arc::new(io::Error::other("The service was stopped"))
}

fn diagnostics(errors: &[api::Message], warnings: &[api::Message]) -> Object {
    obj([("errors", encode_messages(errors)), ("warnings", encode_messages(warnings))])
}

#[cfg(test)]
#[path = "../tests/service_unit/mod.rs"]
mod tests;
