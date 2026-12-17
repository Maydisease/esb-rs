//! Port of esbuild's "internal/resolver/tsconfig_json.go".

use std::collections::HashMap;
use std::sync::Arc;

use go_std::{strconv::quote, strings::to_lower, utf8::to_string_like_go};
use js_ast::E;
use logger::{LineColumnTracker, Loc, Log, Range, Source, Warning};

use crate::seam_resolver::{get_bool, get_property, get_string};

#[derive(Clone, Debug, Default)]
pub struct TSConfigJSON {
    pub abs_path: Vec<u8>,

    // The absolute path of "compilerOptions.baseUrl"
    pub base_url: Option<Vec<u8>>,

    // This is used if "Paths" is non-nil. It's equal to "BaseURL" except if
    // "BaseURL" is missing, in which case it is as if "BaseURL" was ".". This
    // is to implement the "paths without baseUrl" feature from TypeScript 4.1.
    // More info: https://github.com/microsoft/TypeScript/issues/31869
    pub base_url_for_paths: Vec<u8>,

    // The verbatim values of "compilerOptions.paths". The keys are patterns to
    // match and the values are arrays of fallback paths to search. Each key and
    // each fallback path can optionally have a single "*" wildcard character.
    // If both the key and the value have a wildcard, the substring matched by
    // the wildcard is substituted into the fallback path. The keys represent
    // module-style path names and the fallback paths are relative to the
    // "baseUrl" value in the "tsconfig.json" file.
    pub paths: Option<TSConfigPaths>,

    pub ts_target_key: TSTargetKey,
    pub ts_strict: Option<Arc<config::TSAlwaysStrict>>,
    pub ts_always_strict: Option<Arc<config::TSAlwaysStrict>>,
    pub jsx_settings: config::TSConfigJSX,
    pub settings: config::TSConfig,

    // Note: TSConfigJSX uses String. Keep the original bytes here if a lone
    // surrogate in the module specifier couldn't be represented by that field.
    pub non_utf8_jsx_import_source: Option<Vec<u8>>,
}

impl TSConfigJSON {
    pub fn apply_extended_config(&mut self, base: TSConfigJSON) {
        if base.ts_target_key.range.len > 0 {
            self.ts_target_key = base.ts_target_key;
        }
        if base.ts_strict.is_some() {
            self.ts_strict = base.ts_strict;
        }
        if base.ts_always_strict.is_some() {
            self.ts_always_strict = base.ts_always_strict;
        }
        if base.base_url.is_some() {
            self.base_url = base.base_url;
        }
        if base.paths.is_some() {
            self.paths = base.paths;
            self.base_url_for_paths = base.base_url_for_paths;
        }
        if base.jsx_settings.jsx_import_source.is_some() {
            self.non_utf8_jsx_import_source = base.non_utf8_jsx_import_source;
        }
        self.jsx_settings.apply_extended_config(&base.jsx_settings);
        self.settings.apply_extended_config(base.settings);
    }

    pub fn ts_always_strict_or_strict(&self) -> Option<Arc<config::TSAlwaysStrict>> {
        if self.ts_always_strict.is_some() {
            return self.ts_always_strict.clone();
        }

        // If "alwaysStrict" is absent, it defaults to "strict" instead
        self.ts_strict.clone()
    }

    pub fn jsx_import_source(&self) -> Option<&[u8]> {
        self.non_utf8_jsx_import_source
            .as_deref()
            .or_else(|| self.jsx_settings.jsx_import_source.as_deref().map(str::as_bytes))
    }
}

// This information is only used for error messages
#[derive(Clone, Debug, Default)]
pub struct TSTargetKey {
    pub lower_value: String,
    pub source: Source,
    pub range: Range,
}

#[derive(Clone, Debug, Default)]
pub struct TSConfigPath {
    pub text: Vec<u8>,
    pub loc: Loc,
}

#[derive(Clone, Debug, Default)]
pub struct TSConfigPaths {
    pub map: HashMap<Vec<u8>, Vec<TSConfigPath>>,

    // This may be different from the original "tsconfig.json" source if the
    // "paths" value is from another file via an "extends" clause.
    pub source: Source,
}

pub type TSConfigExtends<'a> = dyn FnMut(&[u8], Range) -> Option<TSConfigJSON> + 'a;

pub fn parse_ts_config_json(
    log: &Log,
    source: &Source,
    json_cache: &cache::JSONCache,
    fs: &dyn fs::FS,
    file_dir: &[u8],
    config_dir: &[u8],
    extends: Option<&mut TSConfigExtends<'_>>,
) -> Option<TSConfigJSON> {
    // Unfortunately "tsconfig.json" isn't actually JSON. It's some other
    // format that appears to be defined by the implementation details of the
    // TypeScript compiler.
    //
    // Attempt to parse it anyway by modifying the JSON parser, but just for
    // these particular files. This is likely not a completely accurate
    // emulation of what the TypeScript compiler does (e.g. string escape
    // behavior may also be different).
    let (frozen, ok) =
        json_cache.parse(log, source, js_parser::JSONOptions { flavor: js_lexer::TSConfigJSON, ..Default::default() });
    if !ok {
        return None;
    }
    let json = frozen.get();

    let mut result = TSConfigJSON { abs_path: source.key_path.text.clone(), ..Default::default() };
    let mut tracker = logger::make_line_column_tracker(Some(source));

    // Parse "extends"
    if let Some(extends) = extends {
        if let Some((value_json, _)) = get_property(json, "extends") {
            if let Some(value) = get_string(value_json) {
                if let Some(base) = extends(&value, source.range_of_string(value_json.loc)) {
                    result.apply_extended_config(base);
                }
            } else if let E::EArray(array) = &value_json.data {
                for item in &array.items {
                    if let Some(value) = get_string(item) {
                        if let Some(base) = extends(&value, source.range_of_string(item.loc)) {
                            result.apply_extended_config(base);
                        }
                    }
                }
            }
        }
    }

    // Parse "compilerOptions"
    if let Some((compiler_options_json, _)) = get_property(json, "compilerOptions") {
        // Parse "baseUrl"
        if let Some((value_json, _)) = get_property(compiler_options_json, "baseUrl") {
            if let Some(value) = get_string(value_json) {
                let mut value = get_substituted_path_with_config_dir_template(fs, value, config_dir);
                if !fs.is_abs(&value) {
                    value = fs.join(&[file_dir, &value]);
                }
                result.base_url = Some(value);
            }
        }

        // Parse "jsx"
        if let Some((value_json, _)) = get_property(compiler_options_json, "jsx") {
            if let Some(value) = get_string(value_json) {
                match to_lower(&to_string_like_go(&value)).as_str() {
                    "preserve" => result.jsx_settings.jsx = config::TSJSXPreserve,
                    "react-native" => result.jsx_settings.jsx = config::TSJSXReactNative,
                    "react" => result.jsx_settings.jsx = config::TSJSXReact,
                    "react-jsx" => result.jsx_settings.jsx = config::TSJSXReactJSX,
                    "react-jsxdev" => result.jsx_settings.jsx = config::TSJSXReactJSXDev,
                    _ => {}
                }
            }
        }

        // Parse "jsxFactory"
        if let Some((value_json, _)) = get_property(compiler_options_json, "jsxFactory") {
            if let Some(value) = get_string(value_json) {
                result.jsx_settings.jsx_factory =
                    parse_member_expression_for_jsx(log, source, &mut tracker, value_json.loc, &value);
            }
        }

        // Parse "jsxFragmentFactory"
        if let Some((value_json, _)) = get_property(compiler_options_json, "jsxFragmentFactory") {
            if let Some(value) = get_string(value_json) {
                result.jsx_settings.jsx_fragment_factory =
                    parse_member_expression_for_jsx(log, source, &mut tracker, value_json.loc, &value);
            }
        }

        // Parse "jsxImportSource"
        if let Some((value_json, _)) = get_property(compiler_options_json, "jsxImportSource") {
            if let Some(value) = get_string(value_json) {
                result.non_utf8_jsx_import_source = None;
                result.jsx_settings.jsx_import_source = Some(String::from_utf8(value).unwrap_or_else(|err| {
                    let raw = err.into_bytes();
                    let text = to_string_like_go(&raw).into_owned();
                    result.non_utf8_jsx_import_source = Some(raw);
                    text
                }));
            }
        }

        // Parse "experimentalDecorators"
        if let Some((value_json, _)) = get_property(compiler_options_json, "experimentalDecorators") {
            if let Some(value) = get_bool(value_json) {
                result.settings.experimental_decorators = if value { config::True } else { config::False };
            }
        }

        // Parse "useDefineForClassFields"
        if let Some((value_json, _)) = get_property(compiler_options_json, "useDefineForClassFields") {
            if let Some(value) = get_bool(value_json) {
                result.settings.use_define_for_class_fields = if value { config::True } else { config::False };
            }
        }

        // Parse "target"
        if let Some((value_json, key_loc)) = get_property(compiler_options_json, "target") {
            if let Some(value) = get_string(value_json) {
                let lower_value = to_lower(&to_string_like_go(&value));
                let mut ok = true;

                // See https://www.typescriptlang.org/tsconfig#target
                match lower_value.as_str() {
                    "es3" | "es5" | "es6" | "es2015" | "es2016" | "es2017" | "es2018" | "es2019" | "es2020"
                    | "es2021" => {
                        result.settings.target = config::TSTargetBelowES2022;
                    }
                    "es2022" | "es2023" | "es2024" | "es2025" | "es2026" | "esnext" => {
                        result.settings.target = config::TSTargetAtOrAboveES2022;
                    }
                    _ => {
                        ok = false;
                        if !helpers::is_inside_node_modules(&source.key_path.text) {
                            log.add_id(
                                logger::MSG_ID_TS_CONFIG_JSON_INVALID_TARGET,
                                Warning,
                                Some(&mut tracker),
                                source.range_of_string(value_json.loc),
                                format!("Unrecognized target environment {}", quote(&value)),
                            );
                        }
                    }
                }

                if ok {
                    result.ts_target_key =
                        TSTargetKey { source: source.clone(), range: source.range_of_string(key_loc), lower_value };
                }
            }
        }

        // Parse "strict"
        if let Some((value_json, key_loc)) = get_property(compiler_options_json, "strict") {
            if let Some(value) = get_bool(value_json) {
                let value_range = js_lexer::range_of_identifier(source, value_json.loc);
                result.ts_strict = Some(Arc::new(config::TSAlwaysStrict {
                    name: "strict".into(),
                    value,
                    source: source.clone(),
                    range: Range { loc: key_loc, len: value_range.end() - key_loc.start },
                }));
            }
        }

        // Parse "alwaysStrict"
        if let Some((value_json, key_loc)) = get_property(compiler_options_json, "alwaysStrict") {
            if let Some(value) = get_bool(value_json) {
                let value_range = js_lexer::range_of_identifier(source, value_json.loc);
                result.ts_always_strict = Some(Arc::new(config::TSAlwaysStrict {
                    name: "alwaysStrict".into(),
                    value,
                    source: source.clone(),
                    range: Range { loc: key_loc, len: value_range.end() - key_loc.start },
                }));
            }
        }

        // Parse "importsNotUsedAsValues"
        if let Some((value_json, _)) = get_property(compiler_options_json, "importsNotUsedAsValues") {
            if let Some(value) = get_string(value_json) {
                match value.as_slice() {
                    b"remove" => result.settings.imports_not_used_as_values = config::TSImportsNotUsedAsValues_Remove,
                    b"preserve" => {
                        result.settings.imports_not_used_as_values = config::TSImportsNotUsedAsValues_Preserve
                    }
                    b"error" => result.settings.imports_not_used_as_values = config::TSImportsNotUsedAsValues_Error,
                    _ => log.add_id(
                        logger::MSG_ID_TS_CONFIG_JSON_INVALID_IMPORTS_NOT_USED_AS_VALUES,
                        Warning,
                        Some(&mut tracker),
                        source.range_of_string(value_json.loc),
                        format!("Invalid value {} for \"importsNotUsedAsValues\"", quote(&value)),
                    ),
                }
            }
        }

        // Parse "preserveValueImports"
        if let Some((value_json, _)) = get_property(compiler_options_json, "preserveValueImports") {
            if let Some(value) = get_bool(value_json) {
                result.settings.preserve_value_imports = if value { config::True } else { config::False };
            }
        }

        // Parse "verbatimModuleSyntax"
        if let Some((value_json, _)) = get_property(compiler_options_json, "verbatimModuleSyntax") {
            if let Some(value) = get_bool(value_json) {
                result.settings.verbatim_module_syntax = if value { config::True } else { config::False };
            }
        }

        // Parse "paths"
        if let Some((value_json, _)) = get_property(compiler_options_json, "paths") {
            if let E::EObject(paths) = &value_json.data {
                result.base_url_for_paths = file_dir.to_vec();
                let result_paths = result.paths.insert(TSConfigPaths { source: source.clone(), map: HashMap::new() });
                for prop in &paths.properties {
                    if let Some(key) = get_string(&prop.key) {
                        if !is_valid_ts_config_path_pattern(&key, log, source, &mut tracker, prop.key.loc) {
                            continue;
                        }

                        // The "paths" field is an object which maps a pattern to an
                        // array of remapping patterns to try, in priority order. See
                        // the documentation for examples of how this is used:
                        // https://www.typescriptlang.org/docs/handbook/module-resolution.html#path-mapping.
                        //
                        // One particular example:
                        //
                        //   {
                        //     "compilerOptions": {
                        //       "baseUrl": "projectRoot",
                        //       "paths": {
                        //         "*": [
                        //           "*",
                        //           "generated/*"
                        //         ]
                        //       }
                        //     }
                        //   }
                        //
                        // Matching "folder1/file2" should first check "projectRoot/folder1/file2"
                        // and then, if that didn't work, also check "projectRoot/generated/folder1/file2".
                        let value = prop.value_or_nil.as_ref().expect("JSON property value");
                        if let E::EArray(array) = &value.data {
                            for item in &array.items {
                                if let Some(text) = get_string(item) {
                                    if is_valid_ts_config_path_pattern(&text, log, source, &mut tracker, item.loc) {
                                        let text = get_substituted_path_with_config_dir_template(fs, text, config_dir);
                                        result_paths
                                            .map
                                            .entry(key.clone())
                                            .or_default()
                                            .push(TSConfigPath { text, loc: item.loc });
                                    }
                                }
                            }
                        } else {
                            log.add_id(
                                logger::MSG_ID_TS_CONFIG_JSON_INVALID_PATHS,
                                Warning,
                                Some(&mut tracker),
                                source.range_of_string(value.loc),
                                format!("Substitutions for pattern {} should be an array", quote(&key)),
                            );
                        }
                    }
                }
            }
        }
    }

    // Warn about compiler options not wrapped in "compilerOptions".
    // For example: https://github.com/evanw/esbuild/issues/3301
    if let E::EObject(obj) = &json.data {
        for prop in &obj.properties {
            if let Some(key) = get_string(&prop.key) {
                match key.as_slice() {
                    b"alwaysStrict"
                    | b"baseUrl"
                    | b"experimentalDecorators"
                    | b"importsNotUsedAsValues"
                    | b"jsx"
                    | b"jsxFactory"
                    | b"jsxFragmentFactory"
                    | b"jsxImportSource"
                    | b"paths"
                    | b"preserveValueImports"
                    | b"strict"
                    | b"target"
                    | b"useDefineForClassFields"
                    | b"verbatimModuleSyntax" => {
                        log.add_id_with_notes(
                            logger::MSG_ID_TS_CONFIG_JSON_INVALID_TOP_LEVEL_OPTION,
                            Warning,
                            Some(&mut tracker),
                            source.range_of_string(prop.key.loc),
                            format!(
                                "Expected the {} option to be nested inside a \"compilerOptions\" object",
                                quote(&key)
                            ),
                            Vec::new(),
                        );
                        break;
                    }
                    _ => {}
                }
            }
        }
    }

    Some(result)
}

// See: https://github.com/microsoft/TypeScript/pull/58042
fn get_substituted_path_with_config_dir_template(fs: &dyn fs::FS, value: Vec<u8>, base_path: &[u8]) -> Vec<u8> {
    if let Some(rest) = value.strip_prefix(b"${configDir}") {
        return fs.join(&[base_path, &[b"./".as_slice(), rest].concat()]);
    }
    value
}

fn parse_member_expression_for_jsx(
    log: &Log,
    source: &Source,
    tracker: &mut LineColumnTracker,
    loc: Loc,
    text: &[u8],
) -> Option<Vec<String>> {
    if text.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    for part in text.split(|&c| c == b'.') {
        if !js_ast::is_identifier(part) {
            let warn_range = source.range_of_string(loc);
            log.add_id(
                logger::MSG_ID_TS_CONFIG_JSON_INVALID_JSX,
                Warning,
                Some(tracker),
                warn_range,
                format!("Invalid JSX member expression: {}", quote(text)),
            );
            return None;
        }
        parts.push(std::str::from_utf8(part).expect("valid identifier").to_string());
    }
    Some(parts)
}

fn is_valid_ts_config_path_pattern(
    text: &[u8],
    log: &Log,
    source: &Source,
    tracker: &mut LineColumnTracker,
    loc: Loc,
) -> bool {
    let mut found_asterisk = false;
    for &byte in text {
        if byte == b'*' {
            if found_asterisk {
                let r = source.range_of_string(loc);
                log.add_id(
                    logger::MSG_ID_TS_CONFIG_JSON_INVALID_PATHS,
                    Warning,
                    Some(tracker),
                    r,
                    format!("Invalid pattern {}, must have at most one \"*\" character", quote(text)),
                );
                return false;
            }
            found_asterisk = true;
        }
    }
    true
}

fn is_slash(c: u8) -> bool {
    c == b'/' || c == b'\\'
}

pub fn is_valid_ts_config_path_no_base_url_pattern(
    text: &[u8],
    log: &Log,
    source: &Source,
    tracker: &mut Option<LineColumnTracker>,
    loc: Loc,
) -> bool {
    let mut c0 = 0;
    let mut c1 = 0;
    let mut c2 = 0;
    let n = text.len();

    if n > 0 {
        c0 = text[0];
        if n > 1 {
            c1 = text[1];
            if n > 2 {
                c2 = text[2];
            }
        }
    }

    // Relative "." or ".."
    if c0 == b'.' && (n == 1 || (n == 2 && c1 == b'.')) {
        return true;
    }

    // Relative "./" or "../" or ".\\" or "..\\"
    if c0 == b'.' && (is_slash(c1) || (c1 == b'.' && is_slash(c2))) {
        return true;
    }

    // Absolute POSIX "/" or UNC "\\"
    if is_slash(c0) {
        return true;
    }

    // Absolute DOS "c:/" or "c:\\"
    if c0.is_ascii_alphabetic() && c1 == b':' && is_slash(c2) {
        return true;
    }

    let r = source.range_of_string(loc);
    let tracker = tracker.get_or_insert_with(|| logger::make_line_column_tracker(Some(source)));
    log.add_id(
        logger::MSG_ID_TS_CONFIG_JSON_INVALID_PATHS,
        Warning,
        Some(tracker),
        r,
        format!(
            "Non-relative path {} is not allowed when \"baseUrl\" is not set (did you forget a leading \"./\"?)",
            quote(text)
        ),
    );
    false
}
