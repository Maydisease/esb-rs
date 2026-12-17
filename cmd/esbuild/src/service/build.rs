// Port of handleBuildRequest in cmd/esbuild/service.go.
use super::*;

impl ServiceType {
    pub(super) fn handle_build_request(self: &Arc<Self>, id: u32, request: &Object) -> Vec<u8> {
        let is_context = field(request, "context").boolean();
        let key = field(request, "key").int();
        let write = field(request, "write").boolean();
        let entries = field(request, "entries").array();
        let flags = decode_string_array(field(request, "flags").array());

        let mut options = match cli::parse_build_options(&flags) {
            Ok(options) => options,
            Err(err) => return encode_error_packet(id, err),
        };
        options.abs_working_dir = field(request, "absWorkingDir").text();
        options.node_paths = decode_string_array(field(request, "nodePaths").array());
        let (cache, cache_errors) = decode_mangle_cache(
            field(request, "mangleCache"),
            &mut options.log_level,
            options.log_style,
            options.log_limit,
            options.color,
        );
        options.mangle_cache = cache;
        for entry in entries {
            let entry = entry.array();
            options
                .entry_points_advanced
                .push(api::EntryPoint { output_path: entry[0].text(), input_path: entry[1].text() });
        }

        // Normally when "write" is true and there is no output file/directory then
        // the output is written to stdout instead. However, we're currently using
        // stdout as a communication channel and writing the build output to stdout
        // would corrupt our protocol. Special-case this to channel this back to the
        // host process and write it to stdout there.
        let write_to_stdout = write && options.outfile.is_empty() && options.outdir.is_empty();

        // Optionally allow input from the stdin channel
        if let Value::Bytes(input) = field(request, "stdinContents") {
            let stdin = options.stdin.get_or_insert_with(Default::default);
            stdin.contents = input.as_slice().into();
            if let Value::String(_) = field(request, "stdinResolveDir") {
                stdin.resolve_dir = field(request, "stdinResolveDir").text();
            }
        }

        let active_build = self.create_active_build(key);
        // Note: A drop guard handles every early return, including plugin
        // conversion errors and invalid context options.
        struct Release<'a> {
            service: &'a ServiceType,
            key: isize,
            should_destroy: bool,
        }
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                if self.should_destroy {
                    self.service.destroy_active_build(self.key);
                }
            }
        }
        let mut release = Release { service: self, key, should_destroy: true };

        let mut has_on_end_callbacks = false;
        if let Value::Array(plugins) = field(request, "plugins") {
            match self.convert_plugins(key, plugins, &active_build) {
                Err(err) => return encode_error_packet(id, err),
                Ok((plugins, has_on_end)) => {
                    options.plugins = plugins;
                    has_on_end_callbacks = has_on_end;
                }
            }
        }

        let metafile = options.metafile;
        let mangle_cache = options.mangle_cache.is_some();
        let result_to_response = move |result: &api::BuildResult| {
            let mut fields = diagnostics(&result.errors, &result.warnings);
            if !write {
                // Pass the output files back to the caller
                fields.insert(b"outputFiles".to_vec(), encode_output_files(&result.output_files));
            }
            if metafile {
                fields.insert(b"metafile".to_vec(), Value::Bytes(result.metafile.as_bytes().to_vec()));
            }
            if mangle_cache {
                // Note: A typed nil Go map is encoded as an empty map.
                let cache = result.mangle_cache.as_ref().map_or_else(|| Value::Map(Object::new()), encode_mangle_cache);
                fields.insert(b"mangleCache".to_vec(), cache);
            }
            if write_to_stdout && result.output_files.len() == 1 {
                fields.insert(b"writeToStdout".to_vec(), Value::Bytes(result.output_files[0].contents.clone()));
            }
            fields
        };

        if !write_to_stdout {
            options.write = write;
        }

        if is_context {
            let service = self.clone();
            let on_end_errors = cache_errors.clone();
            let weak = Arc::downgrade(&active_build);
            options.plugins.push(api::Plugin {
                name: "onEnd".into(),
                setup: Arc::new(move |build| {
                    let active_build = weak.clone();
                    build.on_start(move || {
                        let Some(active_build) = active_build.upgrade() else { return Default::default() };
                        let state = active_build.state.lock().unwrap();
                        if let (Some(group), true, Some(ctx)) =
                            (&state.rebuild_wait_group, state.did_get_cancel, &state.ctx)
                        {
                            // Cancel the current build now that the current build is active.
                            // This catches the case where JS does "rebuild()" then "cancel()"
                            // but Go's scheduler runs the original "ctx.Cancel()" goroutine
                            // before it runs the "ctx.Rebuild()" goroutine.
                            //
                            // This adds to the rebuild wait group that other cancel operations
                            // are waiting on because we also want those other cancel operations
                            // to wait on this cancel operation. Go might schedule this new
                            // goroutine after all currently-active rebuilds end. We don't want
                            // the user's cancel operation to return to the user and for them
                            // to start another rebuild before our "ctx.Cancel" below runs
                            // because our cancel is supposed to cancel the current build, not
                            // some independent future build.
                            group.add();
                            let group = group.clone();
                            let ctx = ctx.clone();
                            thread::spawn(move || {
                                ctx.cancel();
                                // Use the wait group that was active at the time the
                                // "OnStart" callback ran instead of the latest one on the
                                // active build in case this goroutine is delayed.
                                // Note: WaitGroup above is itself thread-safe.
                                group.done();
                            });
                        }
                        Default::default()
                    });

                    let service = service.clone();
                    let active_build = weak.clone();
                    let cache_errors = on_end_errors.clone();
                    build.on_end(move |result| {
                        cache_errors.restore(&mut result.errors, &result.warnings);
                        // For performance, we only send JavaScript an "onEnd" message if
                        // it's needed. It's only needed if one of the following is true:
                        //
                        // - There are any "onEnd" callbacks registered
                        // - JavaScript has called our "rebuild()" function
                        // - We are writing build output to JavaScript's stdout
                        //
                        // This is especially important if "write" is false since otherwise
                        // we'd unnecessarily send the entire contents of all output files!
                        //
                        //          "If a tree falls in a forest and no one is
                        //           around to hear it, does it make a sound?"
                        //
                        let Some(active_build) = active_build.upgrade() else { return Default::default() };
                        let is_within_rebuild = active_build.state.lock().unwrap().within_rebuild_count > 0;
                        if !has_on_end_callbacks && !is_within_rebuild && !write_to_stdout {
                            return Default::default();
                        }
                        let mut request = result_to_response(result);
                        request.insert(b"command".to_vec(), string("on-end"));
                        request.insert(b"key".to_vec(), Value::Int(key));
                        let Some(Value::Map(reply)) = service.send_request(request) else {
                            return (api::OnEndResult::default(), Some(service_stopped()));
                        };
                        (
                            api::OnEndResult {
                                errors: decode_messages(field(&reply, "errors").array()),
                                warnings: decode_messages(field(&reply, "warnings").array()),
                            },
                            None,
                        )
                    });
                }),
            });

            let (ctx, mut errors) = api::context(options);
            let Some(ctx) = ctx else {
                cache_errors.restore(&mut errors, &[]);
                return response(id, diagnostics(&errors, &[]));
            };

            // Keep the build alive until "dispose" has been called
            let state = self.state.lock().unwrap();
            if state.closed {
                // Note: The embedded host may close stdin during context creation.
                drop(state);
                ctx.dispose();
            } else {
                active_build.dispose_wait_group.add();
                active_build.state.lock().unwrap().ctx = Some(ctx);
                release.should_destroy = false;
            }
            return response(id, diagnostics(&[], &[]));
        }

        let mut result = api::build(options);
        cache_errors.restore(&mut result.errors, &result.warnings);
        response(id, result_to_response(&result))
    }
}
