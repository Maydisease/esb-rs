// Port of cmd/esbuild/service.go, handleTransformRequest through decodeMessageToPrivate.
use super::*;
use std::io::{Read, Write};
use std::sync::Arc;

pub(super) fn handle_transform_request(id: u32, request: &Object) -> Vec<u8> {
    let input_fs = field(request, "inputFS").boolean();
    let input = field(request, "input").raw();
    let flags = decode_string_array(field(request, "flags").array());

    let mut options = match cli::parse_transform_options(&flags) {
        Ok(options) => options,
        Err(err) => return encode_error_packet(id, err),
    };
    let (cache, cache_errors) = decode_mangle_cache(
        field(request, "mangleCache"),
        &mut options.log_level,
        options.log_style,
        options.log_limit,
        options.color,
    );
    options.mangle_cache = cache;

    let transform_input = if input_fs {
        fs::before_file_open();
        // Note: separate open/read to preserve Go's *os.PathError operation.
        let path = fs::os_path(input);
        let bytes = std::fs::File::open(&path).map_err(|err| fs::Error::path_error("open", input, &err)).and_then(
            |mut file| {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).map_err(|err| fs::Error::path_error("read", input, &err))?;
                Ok(bytes)
            },
        );
        fs::after_file_close();
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(err) => return encode_error_packet(id, err.to_bytes()),
        };
        if let Err(err) = std::fs::remove_file(&path) {
            return encode_error_packet(id, fs::Error::path_error("remove", input, &err).to_bytes());
        }
        bytes
    } else {
        input.to_vec()
    };

    let mut result = api::transform(transform_input, options);
    cache_errors.restore(&mut result.errors, &result.warnings);

    let code_fs = input_fs && !result.code.is_empty() && write_transform_output(input, b".code", &mut result.code);
    let map_fs = input_fs && !result.map.is_empty() && write_transform_output(input, b".map", &mut result.map);

    let mut fields = obj([
        ("errors", encode_messages(&result.errors)),
        ("warnings", encode_messages(&result.warnings)),
        ("codeFS", Value::Bool(code_fs)),
        ("code", Value::String(result.code)),
        ("mapFS", Value::Bool(map_fs)),
        ("map", Value::String(result.map)),
    ]);
    if !result.legal_comments.is_empty() {
        fields.insert(b"legalComments".to_vec(), Value::String(result.legal_comments));
    }
    if let Some(cache) = result.mangle_cache {
        fields.insert(b"mangleCache".to_vec(), encode_mangle_cache(&cache));
    }
    response(id, fields)
}

fn write_transform_output(input: &[u8], suffix: &[u8], contents: &mut Vec<u8>) -> bool {
    let path = [input, suffix].concat();
    fs::before_file_open();
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    let written = options.open(fs::os_path(&path)).and_then(|mut file| file.write_all(contents));
    fs::after_file_close();
    if written.is_ok() {
        *contents = path;
        true
    } else {
        false
    }
}

pub(super) fn handle_format_messages_request(id: u32, request: &Object) -> Vec<u8> {
    // Note: Inline api.FormatMessages (pkg/api/api_impl.go:formatMsgsImpl)
    // here to use logger's byte-preserving formatter. The public Rust API
    // returns String and would replace invalid bytes in a source line.
    let msgs = field(request, "messages").array();
    let kind = if field(request, "isWarning").boolean() { logger::Warning } else { logger::Error };
    let mut terminal = logger::TerminalInfo::default();
    if let Value::Bool(value) = field(request, "color") {
        terminal.use_color_escapes = *value;
    }
    if let Value::Int(value) = field(request, "terminalWidth") {
        terminal.width = *value;
    }
    let mut options = logger::OutputOptions { include_source: true, ..Default::default() };
    if let Value::String(log_style) = field(request, "logStyle") {
        options.log_style = match log_style.as_slice() {
            b"default" => logger::StyleDefault,
            b"clang" => logger::StyleClang,
            b"visualstudio" => logger::StyleVisualStudio,
            _ => return encode_error_packet(id, format!("Invalid log style: {}", go_std::strconv::quote(log_style))),
        };
    }

    let mut result = Vec::with_capacity(msgs.len());
    for value in msgs {
        let mut msg = decode_message_to_private(value.object());
        msg.kind = kind;
        result.push(Value::String(msg.to_bytes(&options, terminal)));
    }
    response(id, obj([("messages", Value::Array(result))]))
}

pub(super) fn handle_analyze_metafile_request(id: u32, request: &Object) -> Vec<u8> {
    let metafile = field(request, "metafile").text();
    let mut options = api::AnalyzeMetafileOptions::default();
    if let Value::Bool(value) = field(request, "color") {
        options.color = *value;
    }
    if let Value::Bool(value) = field(request, "verbose") {
        options.verbose = *value;
    }

    let result = api::analyze_metafile(&metafile, options);
    response(id, obj([("result", Value::String(result.into_bytes()))]))
}

pub(super) fn encode_string_array(strings: &[String]) -> Value {
    Value::Array(strings.iter().map(string).collect())
}

pub(super) fn decode_string_array(values: &[Value]) -> Vec<String> {
    values.iter().map(Value::text).collect()
}

pub(super) fn encode_output_files(output_files: &[api::OutputFile]) -> Value {
    let mut values = Vec::with_capacity(output_files.len());
    for output_file in output_files {
        values.push(Value::Map(obj([
            ("path", string(&output_file.path)),
            ("contents", Value::Bytes(output_file.contents.clone())),
            ("hash", string(&output_file.hash)),
        ])));
    }
    Value::Array(values)
}

fn encode_location(loc: Option<&api::Location>) -> Value {
    let Some(loc) = loc else { return Value::Null };
    Value::Map(obj([
        ("file", string(&loc.file)),
        ("namespace", string(&loc.namespace)),
        ("line", Value::Int(loc.line)),
        ("column", Value::Int(loc.column)),
        ("length", Value::Int(loc.length)),
        ("lineText", string(&loc.line_text)),
        ("suggestion", string(&loc.suggestion)),
    ]))
}

pub(super) fn encode_messages(msgs: &[api::Message]) -> Value {
    let mut values = Vec::with_capacity(msgs.len());
    for msg in msgs {
        let mut notes = Vec::with_capacity(msg.notes.len());
        for note in &msg.notes {
            notes.push(Value::Map(obj([
                ("text", string(&note.text)),
                ("location", encode_location(note.location.as_deref())),
            ])));
        }

        // Send "-1" to mean "undefined"
        let detail = msg.detail.as_ref().and_then(|value| value.downcast_ref::<isize>()).copied().unwrap_or(-1);
        values.push(Value::Map(obj([
            ("id", string(&msg.id)),
            ("pluginName", string(&msg.plugin_name)),
            ("text", string(&msg.text)),
            ("location", encode_location(msg.location.as_deref())),
            ("notes", Value::Array(notes)),
            ("detail", Value::Int(detail)),
        ])));
    }
    Value::Array(values)
}

fn decode_location(value: &Value) -> Option<Box<api::Location>> {
    if matches!(value, Value::Null) {
        return None;
    }
    let loc = value.object();
    let mut namespace = field(loc, "namespace").text();
    if namespace.is_empty() {
        namespace = "file".into();
    }
    Some(Box::new(api::Location {
        file: field(loc, "file").text(),
        namespace,
        line: field(loc, "line").int(),
        column: field(loc, "column").int(),
        length: field(loc, "length").int(),
        line_text: field(loc, "lineText").raw().into(),
        suggestion: field(loc, "suggestion").text(),
    }))
}

pub(super) fn decode_messages(values: &[Value]) -> Vec<api::Message> {
    let mut msgs = Vec::with_capacity(values.len());
    for value in values {
        let obj = value.object();
        let mut msg = api::Message {
            id: field(obj, "id").text(),
            plugin_name: field(obj, "pluginName").text(),
            text: field(obj, "text").text(),
            location: decode_location(field(obj, "location")),
            detail: Some(Arc::new(field(obj, "detail").int())),
            notes: Vec::new(),
        };
        for note in field(obj, "notes").array() {
            let note_obj = note.object();
            msg.notes.push(api::Note {
                text: field(note_obj, "text").text(),
                location: decode_location(field(note_obj, "location")),
            });
        }
        msgs.push(msg);
    }
    msgs
}

fn decode_location_to_private(value: &Value) -> Option<Box<logger::MsgLocation>> {
    let loc = decode_location(value)?;
    Some(Box::new(logger::MsgLocation {
        file: logger::PrettyPaths { abs: loc.file.clone(), rel: loc.file },
        namespace: loc.namespace,
        line: loc.line,
        column: loc.column,
        length: loc.length,
        line_text: loc.line_text,
        suggestion: loc.suggestion,
    }))
}

pub(super) fn decode_message_to_private(obj: &Object) -> logger::Msg {
    let mut msg = logger::Msg {
        id: logger::string_to_maximum_msg_id(&field(obj, "id").text()),
        plugin_name: field(obj, "pluginName").text(),
        data: logger::MsgData {
            text: field(obj, "text").text(),
            location: decode_location_to_private(field(obj, "location")),
            user_detail: Some(Arc::new(field(obj, "detail").int())),
            ..Default::default()
        },
        ..Default::default()
    };
    for note in field(obj, "notes").array() {
        let note_obj = note.object();
        msg.notes.push(logger::MsgData {
            text: field(note_obj, "text").text(),
            location: decode_location_to_private(field(note_obj, "location")),
            ..Default::default()
        });
    }
    msg
}

// Note: Go passes untyped maps through to cloneMangleCache. The Rust API
// only represents strings and false. Encode an invalid type as the reserved
// (also invalid) name "__proto__" so validation still runs at precisely the
// same point, alongside other option errors in Transform and only after a
// successful scan in Build. Restore the type-specific diagnostic before
// passing it on to the host or printing it.
#[derive(Clone, Default)]
pub(super) struct CacheErrors {
    replacements: HashMap<String, String>,
    log: logger::OutputOptions,
}

impl CacheErrors {
    pub(super) fn restore(&self, errors: &mut [api::Message], warnings: &[api::Message]) {
        if self.replacements.is_empty() {
            return;
        }
        for error in errors.iter_mut() {
            if let Some(text) = self.replacements.get(&error.text) {
                error.text.clone_from(text);
            }
        }
        if self.log.log_level != logger::LevelSilent {
            let log = logger::new_stderr_log(self.log.clone());
            for (kind, messages) in [(logger::Error, &*errors), (logger::Warning, warnings)] {
                for value in encode_messages(messages).array() {
                    let mut msg = decode_message_to_private(value.object());
                    msg.kind = kind;
                    log.add_msg(msg);
                }
            }
            log.done();
        }
    }
}

pub(super) fn decode_mangle_cache(
    value: &Value,
    level: &mut api::LogLevel,
    style: api::LogStyle,
    limit: isize,
    color: api::StderrColor,
) -> (Option<api::MangleCache>, CacheErrors) {
    let mut errors = CacheErrors::default();
    let Value::Map(cache) = value else { return (None, errors) };
    let mut decoded = api::MangleCache::with_capacity(cache.len());
    for (k, v) in cache {
        let name = match v {
            Value::String(name) => Some(name.clone()),
            Value::Bool(false) => None,
            _ => {
                let key = go_std::strconv::quote(k);
                errors.replacements.insert(
                    format!("Invalid identifier name {key} in mangle cache"),
                    format!("Expected {key} in mangle cache to map to either a string or false"),
                );
                Some(b"__proto__".to_vec())
            }
        };
        decoded.insert(k.clone(), name);
    }
    if !errors.replacements.is_empty() {
        errors.log = logger::OutputOptions {
            include_source: true,
            message_limit: limit.max(0) as usize,
            log_level: match *level {
                api::LogLevelSilent => logger::LevelSilent,
                api::LogLevelVerbose => logger::LevelVerbose,
                api::LogLevelDebug => logger::LevelDebug,
                api::LogLevelInfo => logger::LevelInfo,
                api::LogLevelWarning => logger::LevelWarning,
                api::LogLevelError => logger::LevelError,
            },
            log_style: match style {
                api::LogStyleDefault => logger::StyleDefault,
                api::LogStyleClang => logger::StyleClang,
                api::LogStyleVisualStudio => logger::StyleVisualStudio,
            },
            color: match color {
                api::ColorIfTerminal => logger::ColorIfTerminal,
                api::ColorNever => logger::ColorNever,
                api::ColorAlways => logger::ColorAlways,
            },
            ..Default::default()
        };
        *level = api::LogLevelSilent;
    }
    (Some(decoded), errors)
}

pub(super) fn encode_mangle_cache(cache: &api::MangleCache) -> Value {
    Value::Map(cache.iter().map(|(k, v)| (k.clone(), v.as_ref().map_or(Value::Bool(false), string))).collect())
}
