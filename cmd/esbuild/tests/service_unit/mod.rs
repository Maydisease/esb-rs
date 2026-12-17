use super::*;

fn packet(bytes: &[u8]) -> Packet {
    let (body, tail) = read_length_prefixed_slice(bytes).unwrap();
    assert!(tail.is_empty());
    decode_packet(body).unwrap()
}

#[test]
fn serve_request_holds_the_context_until_the_host_replies() {
    let (sender, packets) = mpsc::sync_channel(0);
    let service = ServiceType::new(sender);
    let build = service.create_active_build(7);
    let (ctx, errors) = api::context(api::BuildOptions::default());
    assert!(errors.is_empty());
    build.state.lock().unwrap().ctx = Some(ctx.unwrap());
    build.dispose_wait_group.add();

    for (port, expected) in [(Value::Null, 0), (Value::Int(-1), -1), (Value::Int(0), -1), (Value::Int(1), 1)] {
        let options = service.serve_options(7, &obj([("port", port)]), &build);
        assert_eq!(options.port, expected);
        assert!(options.on_request.is_none());
    }
    let request = obj([
        ("onRequest", Value::Bool(true)),
        ("host", string("localhost")),
        ("servedir", string("public")),
        ("keyfile", string("k")),
        ("certfile", string("c")),
        ("fallback", string("404")),
        ("corsOrigin", Value::Array(vec![string("*")])),
    ]);
    let options = service.serve_options(7, &request, &build);
    assert_eq!(options.host, "localhost");
    assert_eq!(options.servedir, "public");
    assert_eq!(options.keyfile, "k");
    assert_eq!(options.certfile, "c");
    assert_eq!(options.fallback, "404");
    assert_eq!(options.cors.origin, ["*"]);
    let on_request = options.on_request.unwrap();
    let callback = on_request.clone();
    let handle = thread::spawn(move || {
        callback(api::ServeOnRequestArgs {
            remote_address: "127.0.0.1:4040".into(),
            method: "GET".into(),
            path: "/foo".into(),
            status: 404,
            time_in_ms: 42,
        })
    });
    let outgoing = packet(&packets.recv_timeout(Duration::from_secs(2)).unwrap().unwrap());
    service.keep_alive_wait_group.done();
    assert!(outgoing.is_request);
    assert_eq!(outgoing.id, 0);
    assert_eq!(
        outgoing.value,
        Value::Map(obj([
            ("command", string("serve-request")),
            ("key", Value::Int(7)),
            (
                "args",
                Value::Map(obj([
                    ("remoteAddress", string("127.0.0.1:4040")),
                    ("method", string("GET")),
                    ("path", string("/foo")),
                    ("status", Value::Int(404)),
                    ("timeInMS", Value::Int(42)),
                ]))
            ),
        ]))
    );
    let dispose = encode_packet(&Packet {
        id: 9,
        is_request: true,
        value: Value::Map(obj([("command", string("dispose")), ("key", Value::Int(7))])),
    });
    service.handle_incoming_packet(&dispose[4..]);
    assert!(build.state.lock().unwrap().ctx.is_none());
    assert!(matches!(packets.recv_timeout(Duration::from_millis(25)), Err(mpsc::RecvTimeoutError::Timeout)));
    service.handle_incoming_packet(&response(0, Object::new())[4..]);
    handle.join().unwrap();
    assert_eq!(packets.recv_timeout(Duration::from_secs(2)).unwrap().unwrap(), response(9, Object::new()));
    service.keep_alive_wait_group.done();
    service.keep_alive_wait_group.wait();
    assert!(service.get_active_build(7).is_none());
    on_request(api::ServeOnRequestArgs::default());
    assert!(packets.try_recv().is_err());
}

// Port of cmd/esbuild/service_test.go.
#[test]
fn test_handle_build_request_releases_active_build_after_error() {
    let abs_working_dir = fs::os_bytes(std::env::current_dir().unwrap().into_os_string());
    for name in ["InvalidPluginRegExp", "InvalidContextOptions"] {
        let (sender, _packets) = mpsc::sync_channel(0);
        let service = ServiceType::new(sender);
        let mut request = obj([
            ("context", Value::Bool(false)),
            ("key", Value::Int(0)),
            ("write", Value::Bool(false)),
            ("entries", Value::Array(vec![])),
            ("flags", Value::Array(vec![])),
            ("absWorkingDir", string(&abs_working_dir)),
            ("nodePaths", Value::Array(vec![])),
        ]);
        if name == "InvalidPluginRegExp" {
            let on_resolve = obj([("id", Value::Int(0)), ("filter", string("x(?=y)")), ("namespace", string(""))]);
            let plugin = obj([
                ("name", string("test")),
                ("onEnd", Value::Bool(false)),
                ("onResolve", Value::Array(vec![Value::Map(on_resolve)])),
                ("onLoad", Value::Array(vec![])),
            ]);
            request.insert(b"plugins".to_vec(), Value::Array(vec![Value::Map(plugin)]));
        } else {
            request.insert(b"context".to_vec(), Value::Bool(true));
            request.insert(b"flags".to_vec(), Value::Array(vec![string("--external:test")]));
        }

        let encoded = service.handle_build_request(0, &request);
        let response = packet(&encoded);
        let value = response.value.object();
        if name == "InvalidPluginRegExp" {
            assert_eq!(
                field(value, "error"),
                &string(r#"[test] "onResolve" filter is not a valid Go regular expression: "x(?=y)""#)
            );
        } else {
            let errors = field(value, "errors").array();
            assert_eq!(errors.len(), 1);
            assert_eq!(field(errors[0].object(), "text"), &string(r#"Cannot use "external" without "bundle""#));
        }

        assert!(service.get_active_build(0).is_none(), "{name}: Active build was not released");
        let (done, wait) = mpsc::channel();
        thread::spawn(move || {
            service.keep_alive_wait_group.wait();
            done.send(()).unwrap();
        });
        assert_eq!(
            wait.recv_timeout(Duration::from_secs(1)),
            Ok(()),
            "{name}: Keep-alive wait group did not reach zero"
        );
    }
}

#[test]
fn cancel_only_marks_active_rebuilds() {
    for count in 0..=2 {
        let (sender, packets) = mpsc::sync_channel(1);
        let service = ServiceType::new(sender);
        let build = service.create_active_build(99);
        build.state.lock().unwrap().within_rebuild_count = count;
        let cancel = encode_packet(&Packet {
            id: 8,
            is_request: true,
            value: Value::Map(obj([("command", string("cancel")), ("key", Value::Int(99))])),
        });
        service.handle_incoming_packet(&cancel[4..]);
        assert_eq!(build.state.lock().unwrap().did_get_cancel, count != 0);
        assert_eq!(packets.try_recv().unwrap().unwrap(), response(8, Object::new()));
        service.keep_alive_wait_group.done();
        service.destroy_active_build(99);
        service.keep_alive_wait_group.wait();
    }
}
