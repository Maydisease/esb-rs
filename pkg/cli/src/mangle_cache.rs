// Port of "pkg/cli/mangle_cache.go"
//
// The mangle cache is a JSON file that remembers esbuild's property renaming
// decisions. It's a flat map where the keys are strings and the values are
// either strings or the boolean value "false". This is the case both in JSON
// and in Go (so the "interface{}" values are also either strings or "false").

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use go_std::strconv;
use js_ast::E;

use crate::seam;

// Note: api::MangleCache and config::MangleCache store keys and values as UTF-8
// Strings (Go strings can hold WTF-8 from lone UTF-16 surrogates). Valid UTF-8
// is moved without copying; lone surrogates fall back to U+FFFD replacement.
fn wtf8_bytes_to_string(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    }
}

#[allow(dead_code)] // TODO: Called by runImpl once ported
pub(crate) fn parse_mangle_cache(
    os_args: &[String],
    fs: &dyn fs::FS,
    abs_path: &str,
) -> Option<(api::MangleCache, Vec<String>)> {
    // Log problems with the mangle cache to stderr
    let log = logger::new_stderr_log(logger::output_options_for_args(os_args));
    let result = parse_mangle_cache_with_log(log.clone(), fs, abs_path);
    log.done();
    result
}

pub(crate) fn parse_mangle_cache_with_log(
    log: logger::Log,
    fs: &dyn fs::FS,
    abs_path: &str,
) -> Option<(api::MangleCache, Vec<String>)> {
    // Try to read the existing file
    let mut pretty_path = abs_path.to_string();
    if let Some(rel) = fs.rel(fs.cwd(), abs_path) {
        pretty_path = rel;
    }
    pretty_path = pretty_path.replace('\\', "/");
    let bytes = match fs.read_file(abs_path) {
        Ok(bytes) => bytes,
        Err(err) => {
            // It's ok if it's just missing
            if err.canonical_error == fs::ENOENT {
                return Some((HashMap::new(), Vec::new()));
            }

            // Otherwise, report the error
            log.add_error(
                None,
                logger::Range::default(),
                format!(
                    "Failed to read from mangle cache file {}: {}",
                    strconv::quote_str(&pretty_path),
                    err.original_error,
                ),
            );
            return None;
        }
    };

    // Use our JSON parser so we get pretty-printed error messages
    let key_path = logger::Path { text: abs_path.to_string(), namespace: "file".to_string(), ..Default::default() };
    let pretty_paths = seam::resolver_make_pretty_paths(fs, &key_path);
    let source = logger::Source { key_path, pretty_paths, contents: bytes, ..Default::default() };
    let arena = arena::Arena::new();
    let alloc = arena.alloc();
    let (result, ok) = js_parser::parse_json(alloc, log.clone(), &source, js_parser::JSONOptions::default());
    if !ok || log.has_errors() {
        // Stop if there were any errors so we don't continue and then overwrite this file
        return None;
    }
    let mut tracker = logger::make_line_column_tracker(Some(&source));

    // Validate the top-level object
    let E::EObject(root) = &result.data else {
        log.add_error(
            Some(&mut tracker),
            logger::Range { loc: result.loc, len: 0 },
            "Expected a top-level object in mangle cache file",
        );
        return None;
    };

    let mut mangle_cache = HashMap::with_capacity(root.properties.len());
    let mut order = Vec::with_capacity(root.properties.len());

    for property in &root.properties {
        let E::EString(key_str) = &property.key.data else {
            unreachable!("JSON object property keys are always strings");
        };
        let key_bytes = helpers::utf16_to_string(key_str.value);
        let value_expr = property.value_or_nil.as_ref().expect("JSON object property always has a value");

        match &value_expr.data {
            E::EBoolean(v) => {
                if v.value {
                    log.add_error(
                        Some(&mut tracker),
                        js_lexer::range_of_identifier(&source, value_expr.loc),
                        format!(
                            "Expected {} in mangle cache file to map to either a string or false",
                            strconv::quote(&key_bytes),
                        ),
                    );
                    order.push(wtf8_bytes_to_string(key_bytes));
                } else {
                    let key = wtf8_bytes_to_string(key_bytes);
                    order.push(key.clone());
                    mangle_cache.insert(key, None);
                }
            }

            E::EString(v) => {
                let key = wtf8_bytes_to_string(key_bytes);
                let val = wtf8_bytes_to_string(helpers::utf16_to_string(v.value));
                order.push(key.clone());
                mangle_cache.insert(key, Some(val));
            }

            _ => {
                log.add_error(
                    Some(&mut tracker),
                    logger::Range { loc: value_expr.loc, len: 0 },
                    format!(
                        "Expected {} in mangle cache file to map to either a string or false",
                        strconv::quote(&key_bytes),
                    ),
                );
                order.push(wtf8_bytes_to_string(key_bytes));
            }
        }
    }

    if log.has_errors() {
        return None;
    }
    Some((mangle_cache, order))
}

#[allow(dead_code)] // TODO: Called by runImpl once ported
pub(crate) fn print_mangle_cache(
    mangle_cache: &api::MangleCache,
    original_order: &[String],
    ascii_only: bool,
) -> Vec<u8> {
    let mut j = helpers::Joiner::default();
    j.add_string("{");

    // Determine the order to print the keys in
    let order: Cow<'_, [String]> = if mangle_cache.len() > original_order.len() {
        let mut order = Vec::with_capacity(mangle_cache.len());
        if original_order.is_sorted() {
            // If they came sorted, keep them sorted
            for key in mangle_cache.keys() {
                order.push(key.clone());
            }
            order.sort();
        } else {
            // Otherwise add all new keys to the end, and only sort the new keys
            let mut original_keys = HashSet::with_capacity(original_order.len());
            for key in original_order {
                original_keys.insert(key.as_str());
            }
            order.extend_from_slice(original_order);
            for key in mangle_cache.keys() {
                if !original_keys.contains(key.as_str()) {
                    order.push(key.clone());
                }
            }
            order[original_order.len()..].sort();
        }
        Cow::Owned(order)
    } else {
        Cow::Borrowed(original_order)
    };

    // Print the JSON while preserving the existing order of the keys
    for (i, key) in order.iter().enumerate() {
        // Print the key
        if i > 0 {
            j.add_string(",\n  ");
        } else {
            j.add_string("\n  ");
        }
        j.add_bytes(helpers::quote_for_json(key.as_bytes(), ascii_only));

        // Print the value
        match mangle_cache.get(key) {
            Some(Some(value)) => {
                j.add_string(": ");
                j.add_bytes(helpers::quote_for_json(value.as_bytes(), ascii_only));
            }
            Some(None) => {
                j.add_string(": false");
            }
            None => panic!("missing key in mangle cache: {key:?}"),
        }
    }

    if !order.is_empty() {
        j.add_string("\n");
    }
    j.add_string("}\n");
    j.done()
}
