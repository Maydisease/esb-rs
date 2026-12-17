//! Port of esbuild's "internal/resolver/package_json.go".

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

use go_std::{path, strconv::quote};
use js_ast::{Expr, E};
use logger::{
    LineColumnTracker, Loc, Log, MsgData, Range, Source, Warning, MSG_ID_PACKAGE_JSON_INVALID_IMPORTS_OR_EXPORTS,
};

use crate::seam_resolver::{
    default_main_fields, get_bool, get_property, get_string, is_package_path, make_pretty_paths, DirInfo,
    ResolverQuery, SideEffectsData, MAIN_FIELDS_FOR_FAILURE,
};

#[derive(Default, Debug)]
pub struct PackageJSON {
    pub name: Vec<u8>,
    pub main_fields: HashMap<String, MainField>,
    pub module_type_data: js_ast::ModuleTypeData,

    // "TypeScript will first check whether package.json contains a "tsconfig"
    // field, and if it does, TypeScript will try to load a configuration file
    // from that field. If neither exists, TypeScript will try to read from a
    // tsconfig.json at the root."
    //
    // See: https://www.typescriptlang.org/docs/handbook/release-notes/typescript-3-2.html#tsconfigjson-inheritance-via-nodejs-packages
    pub tsconfig: Vec<u8>,

    // Present if the "browser" field is present. This field is intended to be
    // used by bundlers and lets you redirect the paths of certain 3rd-party
    // modules that don't work in the browser to other modules that shim that
    // functionality. That way you don't have to rewrite the code for those 3rd-
    // party modules. For example, you might remap the native "util" node module
    // to something like https://www.npmjs.com/package/util so it works in the
    // browser.
    //
    // This field contains the original mapping object in "package.json". Mapping
    // to a nil path indicates that the module is disabled. As far as I can
    // tell, the official spec is an abandoned GitHub repo hosted by a user account:
    // https://github.com/defunctzombie/package-browser-field-spec. The npm docs
    // say almost nothing: https://docs.npmjs.com/files/package.json.
    //
    // Note that the non-package "browser" map has to be checked twice to match
    // Webpack's behavior: once before resolution and once after resolution. It
    // leads to some unintuitive failure cases that we must emulate around missing
    // file extensions:
    //
    // * Given the mapping "./no-ext": "./no-ext-browser.js" the query "./no-ext"
    //   should match but the query "./no-ext.js" should NOT match.
    //
    // * Given the mapping "./ext.js": "./ext-browser.js" the query "./ext.js"
    //   should match and the query "./ext" should ALSO match.
    //
    pub browser_map: Option<HashMap<Vec<u8>, Option<Vec<u8>>>>,

    // If this is non-nil, each entry in this map is the absolute path of a file
    // with side effects. Any entry not in this map should be considered to have
    // no side effects, which means import statements for these files can be
    // removed if none of the imports are used. This is a convention from Webpack:
    // https://webpack.js.org/guides/tree-shaking/.
    //
    // Note that if a file is included, all statements that can't be proven to be
    // free of side effects must be included. This convention does not say
    // anything about whether any statements within the file have side effects or
    // not.
    pub side_effects_map: Option<HashMap<Vec<u8>, bool>>,
    pub side_effects_regexps: Vec<config::Regexp>,
    pub side_effects_data: Option<SideEffectsData>,

    // This represents the "imports" field in this package.json file.
    pub imports_map: Option<PjMap>,

    // This represents the "exports" field in this package.json file.
    pub exports_map: Option<PjMap>,

    pub source: Arc<Source>,
}

#[derive(Debug)]
pub struct MainField {
    pub rel_path: Vec<u8>,
    pub key_loc: Loc,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum BrowserPathKind {
    AbsolutePathKind,
    PackagePathKind,
}
pub use BrowserPathKind::*;

impl ResolverQuery<'_, '_> {
    // Note: Some(None) is a hit that disables the module. None is a miss.
    pub fn check_browser_map<'p>(
        &self,
        resolve_dir_info: &'p DirInfo,
        input_path: &[u8],
        kind: BrowserPathKind,
    ) -> Option<Option<&'p [u8]>> {
        // This only applies if the current platform is "browser"
        if self.options.platform != config::PlatformBrowser {
            return None;
        }

        // There must be an enclosing directory with a "package.json" file with a "browser" map
        let Some(scope) = resolve_dir_info.enclosing_browser_scope() else {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("No \"browser\" map found in directory {}", quote(&resolve_dir_info.abs_path)));
            }
            return None;
        };
        let package_json = scope.package_json.as_ref()?;
        let browser_map = package_json.browser_map.as_ref()?;

        let check_path = |path_to_check: &[u8], include_implicit_extensions: bool| {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!(
                    "Checking for {} in the \"browser\" map in {}",
                    quote(path_to_check),
                    quote(&package_json.source.key_path.text)
                ));
            }
            let check_file = |path: &[u8]| {
                // Check for equality
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("  Checking for {}", quote(path)));
                }
                if let Some((key, value)) = browser_map.get_key_value(path) {
                    return Some((key.as_slice(), value.as_deref()));
                }

                // If that failed, try adding implicit extensions
                if include_implicit_extensions {
                    for ext in &self.options.extension_order {
                        let ext_path = [path, ext.as_bytes()].concat();
                        if let Some(logs) = self.debug_logs {
                            logs.add_note(format!("  Checking for {}", quote(&ext_path)));
                        }
                        if let Some((key, value)) = browser_map.get_key_value(&ext_path) {
                            return Some((key.as_slice(), value.as_deref()));
                        }
                    }
                }
                None
            };
            if let Some(hit) = check_file(path_to_check) {
                return Some(hit);
            }

            // If that failed, try assuming this is a directory and looking for an "index" file
            let mut index_path = go_std::path::join(&[path_to_check, b"index"]);
            if is_package_path(&index_path) && !is_package_path(path_to_check) {
                index_path = [b"./", &index_path[..]].concat();
            }
            check_file(&index_path)
        };

        // Turn absolute paths into paths relative to the "browser" map location
        let mut rel_path;
        let input_path = if kind == AbsolutePathKind {
            rel_path = self.fs.rel(&scope.abs_path, input_path)?;
            to_forward_slashes(&mut rel_path);
            rel_path.as_slice()
        } else {
            input_path
        };
        if input_path == b"." {
            // No bundler supports remapping ".", so we don't either
            return None;
        }

        // First try the import path as a package path
        let mut hit = check_path(input_path, true);
        if hit.is_none() && is_package_path(input_path) {
            // If a package path didn't work, try the import path as a relative path
            match kind {
                AbsolutePathKind => hit = check_path(&[b"./", input_path].concat(), true),
                PackagePathKind => {
                    // Browserify allows a browser map entry of "./pkg" to override a package
                    // path of "require('pkg')". This is weird, and arguably a bug. But we
                    // replicate this bug for compatibility. However, Browserify only allows
                    // this within the same package. It does not allow such an entry in a
                    // parent package to override this in a child package. So this behavior
                    // is disallowed if there is a "node_modules" folder in between the child
                    // package and the parent package.
                    let mut is_in_same_package = true;
                    let mut info = Some(resolve_dir_info);
                    while let Some(dir) = info {
                        if std::ptr::eq(dir, scope) {
                            break;
                        }
                        if dir.is_node_modules {
                            is_in_same_package = false;
                            break;
                        }
                        info = dir.parent.as_deref();
                    }

                    if is_in_same_package {
                        let mut relative_path_prefix = b"./".to_vec();
                        // Use the relative path from the file containing the import path to the
                        // enclosing package.json file. This includes any subdirectories within the
                        // package if there are any.
                        if let Some(mut path) = self.fs.rel(&scope.abs_path, &resolve_dir_info.abs_path) {
                            if path != b"." {
                                to_forward_slashes(&mut path);
                                relative_path_prefix.extend_from_slice(&path);
                                relative_path_prefix.push(b'/');
                            }
                        }
                        // Browserify lets "require('pkg')" match "./pkg" but not "./pkg.js".
                        // So don't add implicit extensions specifically in this place so we
                        // match Browserify's behavior.
                        relative_path_prefix.extend_from_slice(input_path);
                        hit = check_path(&relative_path_prefix, false);
                    }
                }
            }
        }
        if let Some(logs) = self.debug_logs {
            logs.add_note(match hit {
                Some((key, None)) => format!("Found {} marked as disabled", quote(key)),
                Some((key, Some(remapped))) => format!("Found {} mapping to {}", quote(key), quote(remapped)),
                None => format!("Failed to find {}", quote(input_path)),
            });
        }
        hit.map(|(_, remapped)| remapped)
    }
}

fn to_forward_slashes(path: &mut [u8]) {
    for c in path {
        if *c == b'\\' {
            *c = b'/';
        }
    }
}

impl ResolverQuery<'_, '_> {
    pub fn parse_package_json(&self, input_path: &[u8]) -> Option<PackageJSON> {
        // Note: config::Options uses Vec for Go's nullable MainFields. Its
        // default is the empty vector. Call the method below with Some(&[])
        // when the caller knows the main field list was explicitly empty.
        let fields = &self.options.main_fields;
        self.parse_package_json_with_main_fields(input_path, (!fields.is_empty()).then_some(fields))
    }

    pub fn parse_package_json_with_main_fields(
        &self,
        input_path: &[u8],
        main_fields: Option<&[String]>,
    ) -> Option<PackageJSON> {
        let package_json_path = self.fs.join(&[input_path, b"package.json"]);
        let contents = match self.caches.fs_cache.read_file(self.fs, &package_json_path) {
            Ok(contents) => contents,
            Err(err) => {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Failed to read file {}: {}", quote(&package_json_path), err.original_error));
                }
                self.log.add_error(
                    None,
                    Range::default(),
                    format!("Cannot read file {}: {}", self.quote_file_path(&package_json_path), err.canonical_error),
                );
                return None;
            }
        };
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("The file {} exists", quote(&package_json_path)));
        }

        let key_path = logger::Path { text: package_json_path, namespace: "file".into(), ..Default::default() };
        let json_source = Arc::new(Source {
            pretty_paths: make_pretty_paths(self.fs, &key_path),
            key_path,
            contents,
            ..Default::default()
        });
        let mut tracker = logger::make_line_column_tracker(Some(&json_source));
        let (cached, ok) = self.caches.json_cache.parse(self.log, &json_source, js_parser::JSONOptions::default());
        if !ok {
            return None;
        }
        let json = cached.get();
        let mut package_json = PackageJSON { source: Arc::clone(&json_source), ..Default::default() };

        // Read the "name" field
        if let Some((name_json, _)) = get_property(json, "name") {
            if let Some(name_value) = get_string(name_json) {
                package_json.name = name_value;
            }
        }

        // Read the "type" field
        if let Some((type_json, type_key_loc)) = get_property(json, "type") {
            if let Some(type_value) = get_string(type_json) {
                match type_value.as_slice() {
                    b"commonjs" | b"module" => {
                        package_json.module_type_data = js_ast::ModuleTypeData {
                            r#type: if type_value == b"commonjs" {
                                js_ast::ModuleCommonJS_PackageJSON
                            } else {
                                js_ast::ModuleESM_PackageJSON
                            },
                            source: Some(Arc::clone(&package_json.source)),
                            range: json_source.range_of_string(type_json.loc),
                        };
                    }
                    _ => {
                        let mut note = MsgData {
                            text: "The \"type\" field must be set to either \"commonjs\" or \"module\".".into(),
                            ..Default::default()
                        };
                        let mut kind = Warning;
                        // If someone does something like "type": "./index.d.ts" then they
                        // likely meant "types" instead of "type". Customize the message
                        // for this and hide it if it's inside a published npm package.
                        if type_value.ends_with(b".d.ts") {
                            note = tracker.msg_data(
                                json_source.range_of_string(type_key_loc),
                                "TypeScript type declarations use the \"types\" field, not the \"type\" field:",
                            );
                            note.location.as_mut().unwrap().suggestion = "\"types\"".into();
                            if helpers::is_inside_node_modules(&json_source.key_path.text) {
                                kind = logger::Debug;
                            }
                        }
                        self.log.add_id_with_notes(
                            logger::MSG_ID_PACKAGE_JSON_INVALID_TYPE,
                            kind,
                            Some(&mut tracker),
                            json_source.range_of_string(type_json.loc),
                            format!("{} is not a valid value for the \"type\" field", quote(&type_value)),
                            vec![note],
                        );
                    }
                }
            } else {
                self.log.add_id(
                    logger::MSG_ID_PACKAGE_JSON_INVALID_TYPE,
                    Warning,
                    Some(&mut tracker),
                    Range { loc: type_json.loc, len: 0 },
                    "The value for \"type\" must be a string",
                );
            }
        }

        // Read the "tsconfig" field
        if let Some((tsconfig_json, _)) = get_property(json, "tsconfig") {
            if let Some(value) = get_string(tsconfig_json) {
                package_json.tsconfig = value;
            }
        }

        // Read the "main" fields
        let mut read_field = |field: &str| {
            if !package_json.main_fields.contains_key(field) {
                if let Some((main_json, main_loc)) = get_property(json, field) {
                    if let Some(main) = get_string(main_json).filter(|main| !main.is_empty()) {
                        package_json
                            .main_fields
                            .insert(field.to_owned(), MainField { key_loc: main_loc, rel_path: main });
                    }
                }
            }
        };
        if let Some(fields) = main_fields {
            for field in fields {
                read_field(field);
            }
        } else {
            for field in default_main_fields(self.options.platform) {
                read_field(field);
            }
        }
        for field in MAIN_FIELDS_FOR_FAILURE {
            read_field(field);
        }

        // Read the "browser" property, but only when targeting the browser
        if let Some((browser_json, _)) =
            get_property(json, "browser").filter(|_| self.options.platform == config::PlatformBrowser)
        {
            // We both want the ability to have the option of CJS vs. ESM and the
            // option of having node vs. browser. The way to do this is to use the
            // object literal form of the "browser" field like this:
            //
            //   "main": "dist/index.node.cjs.js",
            //   "module": "dist/index.node.esm.js",
            //   "browser": {
            //     "./dist/index.node.cjs.js": "./dist/index.browser.cjs.js",
            //     "./dist/index.node.esm.js": "./dist/index.browser.esm.js"
            //   },
            //
            if let E::EObject(browser) = &browser_json.data {
                // The value is an object
                let mut browser_map = HashMap::new();

                // Remap all files in the browser field
                for prop in &browser.properties {
                    if let (Some(key), Some(value_json)) = (get_string(&prop.key), prop.value_or_nil.as_ref()) {
                        if let Some(value) = get_string(value_json) {
                            // If this is a string, it's a replacement package
                            browser_map.insert(key, Some(value));
                        } else if let Some(value) = get_bool(value_json) {
                            // If this is false, it means the package is disabled
                            if !value {
                                browser_map.insert(key, None);
                            }
                        } else {
                            self.log.add_id(
                                logger::MSG_ID_PACKAGE_JSON_INVALID_BROWSER,
                                Warning,
                                Some(&mut tracker),
                                Range { loc: value_json.loc, len: 0 },
                                "Each \"browser\" mapping must be a string or a boolean",
                            );
                        }
                    }
                }
                package_json.browser_map = Some(browser_map);
            }
        }

        // Read the "sideEffects" property
        if let Some((side_effects_json, side_effects_loc)) = get_property(json, "sideEffects") {
            match &side_effects_json.data {
                E::EBoolean(data) => {
                    if !data.value {
                        // Make an empty map for "sideEffects: false", which indicates all
                        // files in this module can be considered to not have side effects.
                        package_json.side_effects_map = Some(HashMap::new());
                        package_json.side_effects_data = Some(SideEffectsData {
                            is_side_effects_array_in_json: false,
                            source: Some(Arc::clone(&json_source)),
                            range: json_source.range_of_string(side_effects_loc),
                            ..Default::default()
                        });
                    }
                }
                E::EArray(data) => {
                    // The "sideEffects: []" format means all files in this module but not in
                    // the array can be considered to not have side effects.
                    let side_effects_map = package_json.side_effects_map.insert(HashMap::new());
                    package_json.side_effects_data = Some(SideEffectsData {
                        is_side_effects_array_in_json: true,
                        source: Some(Arc::clone(&json_source)),
                        range: json_source.range_of_string(side_effects_loc),
                        ..Default::default()
                    });
                    for item_json in &data.items {
                        let Some(mut pattern) = get_string(item_json) else {
                            self.log.add_id(
                                logger::MSG_ID_PACKAGE_JSON_INVALID_SIDE_EFFECTS,
                                Warning,
                                Some(&mut tracker),
                                Range { loc: item_json.loc, len: 0 },
                                "Expected string in array for \"sideEffects\"",
                            );
                            continue;
                        };
                        // Reference: https://github.com/webpack/webpack/blob/ed175cd22f89eb9fecd0a70572a3fd0be028e77c/lib/optimize/SideEffectsFlagPlugin.js
                        if !pattern.contains(&b'/') {
                            pattern = [b"**/", &pattern[..]].concat();
                        }
                        let mut abs_pattern = self.fs.join(&[input_path, &pattern]);
                        to_forward_slashes(&mut abs_pattern); // Avoid problems with Windows-style slashes
                        let (re, had_wildcard) = globstar_to_escaped_regexp(&abs_pattern);

                        // Wildcard patterns require more expensive matching
                        if had_wildcard {
                            // Like regexp.MustCompile, the generated regexp must be valid UTF-8 and compile.
                            let re = std::str::from_utf8(&re).expect("invalid UTF-8 in sideEffects regexp");
                            package_json
                                .side_effects_regexps
                                .push(config::Regexp::compile(re).expect("invalid sideEffects regexp"));
                            continue;
                        }
                        // Normal strings can be matched with a map lookup
                        side_effects_map.insert(abs_pattern, true);
                    }
                }
                _ => self.log.add_id(
                    logger::MSG_ID_PACKAGE_JSON_INVALID_SIDE_EFFECTS,
                    Warning,
                    Some(&mut tracker),
                    Range { loc: side_effects_json.loc, len: 0 },
                    "The value for \"sideEffects\" must be a boolean or an array",
                ),
            }
        }

        // Read the "imports" map
        if let Some((imports_json, imports_loc)) = get_property(json, "imports") {
            if let Some(imports_map) =
                parse_imports_exports_map(&json_source, self.log, imports_json, "imports", imports_loc)
            {
                if imports_map.root.kind != PjObject {
                    self.log.add_id(
                        MSG_ID_PACKAGE_JSON_INVALID_IMPORTS_OR_EXPORTS,
                        Warning,
                        Some(&mut tracker),
                        imports_map.root.first_token,
                        "The value for \"imports\" must be an object",
                    );
                }
                package_json.imports_map = Some(imports_map);
            }
        }

        // Read the "exports" map
        if let Some((exports_json, exports_loc)) = get_property(json, "exports") {
            package_json.exports_map =
                parse_imports_exports_map(&json_source, self.log, exports_json, "exports", exports_loc);
        }

        Some(package_json)
    }
}

// Reference: https://github.com/fitzgen/glob-to-regexp/blob/2abf65a834259c6504ed3b80e85f893f8cd99127/index.js
pub fn globstar_to_escaped_regexp(glob: &[u8]) -> (Vec<u8>, bool) {
    let mut sb = vec![b'^'];
    let mut had_wildcard = false;
    let n = glob.len();
    let mut i = 0;
    while i < n {
        let c = glob[i];
        match c {
            b'\\' | b'^' | b'$' | b'.' | b'+' | b'|' | b'(' | b')' | b'[' | b']' | b'{' | b'}' => {
                sb.push(b'\\');
                sb.push(c);
            }
            b'?' => {
                sb.push(b'.');
                had_wildcard = true;
            }
            b'*' => {
                // Move over all consecutive "*"'s.
                // Also store the previous and next characters
                let prev_char = i.checked_sub(1).map(|prev| glob[prev]);
                let mut star_count = 1;
                while i + 1 < n && glob[i + 1] == b'*' {
                    star_count += 1;
                    i += 1;
                }
                let next_char = glob.get(i + 1).copied();

                // Determine if this is a globstar segment
                let is_globstar = star_count > 1 && // multiple "*"'s
                    matches!(prev_char, None | Some(b'/')) && // from the start of the segment
                    matches!(next_char, None | Some(b'/')); // to the end of the segment

                if is_globstar {
                    // It's a globstar, so match zero or more path segments
                    sb.extend_from_slice(b"(?:[^/]*(?:/|$))*");
                    i += 1; // Move over the "/"
                } else {
                    // It's not a globstar, so only match one path segment
                    sb.extend_from_slice(b"[^/]*");
                }
                had_wildcard = true;
            }
            _ => sb.push(c),
        }
        i += 1;
    }
    sb.push(b'$');
    (sb, had_wildcard)
}

// Reference: https://nodejs.org/api/esm.html#esm_resolver_algorithm_specification
#[derive(Debug)]
pub struct PjMap {
    pub root: PjEntry,
    pub property_key: String,
    pub property_key_loc: Loc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum PjKind {
    #[default]
    PjNull,
    PjString,
    PjArray,
    PjObject,
    PjInvalid,
}

pub use PjKind::*;

#[derive(Debug, Default)]
pub struct PjEntry {
    pub str_data: Vec<u8>,
    pub arr_data: Vec<PjEntry>,
    pub map_data: Vec<PjMapEntry>, // Can't be a "map" because order matters
    // Note: index map_data instead of copying entire subtrees for the expansion keys.
    pub expansion_keys: Vec<usize>,
    pub first_token: Range,
    pub kind: PjKind,
}

#[derive(Debug)]
pub struct PjMapEntry {
    pub key: Vec<u8>,
    pub value: PjEntry,
    pub key_range: Range,
}

// Note: Go's expansionKeysArray implements sort.Interface. Rust's stable
// sort takes a three-way comparison and operates on indices into map_data.
pub fn compare_expansion_keys(key_a: &[u8], key_b: &[u8]) -> Ordering {
    // Assert: keyA ends with "/" or contains only a single "*".
    // Assert: keyB ends with "/" or contains only a single "*".

    // Let baseLengthA be the index of "*" in keyA plus one, if keyA contains "*", or the length of keyA otherwise.
    // Let baseLengthB be the index of "*" in keyB plus one, if keyB contains "*", or the length of keyB otherwise.
    let star_a = key_a.iter().position(|&c| c == b'*');
    let star_b = key_b.iter().position(|&c| c == b'*');
    let base_length_a = star_a.unwrap_or(key_a.len());
    let base_length_b = star_b.unwrap_or(key_b.len());

    // If baseLengthA is greater than baseLengthB, return -1.
    // If baseLengthB is greater than baseLengthA, return 1.
    if base_length_a != base_length_b {
        return base_length_b.cmp(&base_length_a);
    }

    // If keyA does not contain "*", return 1.
    // If keyB does not contain "*", return -1.
    if star_a.is_none() || star_b.is_none() {
        return star_b.is_some().cmp(&star_a.is_some());
    }

    // If the length of keyA is greater than the length of keyB, return -1.
    // If the length of keyB is greater than the length of keyA, return 1.
    key_b.len().cmp(&key_a.len())
}

impl PjEntry {
    pub fn value_for_key(&self, key: &[u8]) -> Option<&Self> {
        for item in &self.map_data {
            if item.key == key {
                return Some(&item.value);
            }
        }
        None
    }
}

pub fn parse_imports_exports_map(
    source: &Source,
    log: &Log,
    json: &Expr<'_>,
    property_key: &str,
    property_key_loc: Loc,
) -> Option<PjMap> {
    let mut tracker = logger::make_line_column_tracker(Some(source));
    fn visit(source: &Source, log: &Log, tracker: &mut LineColumnTracker, expr: &Expr<'_>) -> PjEntry {
        let first_token = match &expr.data {
            E::ENull(_) => {
                return PjEntry {
                    kind: PjNull,
                    first_token: js_lexer::range_of_identifier(source, expr.loc),
                    ..Default::default()
                }
            }
            E::EString(e) => {
                return PjEntry {
                    kind: PjString,
                    first_token: source.range_of_string(expr.loc),
                    str_data: helpers::utf16_to_string(e.value),
                    ..Default::default()
                }
            }
            E::EArray(e) => {
                let mut arr_data = Vec::with_capacity(e.items.len());
                for item in &e.items {
                    arr_data.push(visit(source, log, tracker, item));
                }
                return PjEntry {
                    kind: PjArray,
                    first_token: Range { loc: expr.loc, len: 1 },
                    arr_data,
                    ..Default::default()
                };
            }
            E::EObject(e) => {
                let mut map_data: Vec<PjMapEntry> = Vec::with_capacity(e.properties.len());
                let mut expansion_keys = Vec::with_capacity(e.properties.len());
                let first_token = Range { loc: expr.loc, len: 1 };
                let mut is_conditional_sugar = false;

                #[derive(Default)]
                struct DeadCondition {
                    reason: &'static str,
                    ranges: Vec<Range>,
                    notes: Vec<MsgData>,
                }
                let mut found_default = Range::default();
                let mut found_import = Range::default();
                let mut found_require = Range::default();
                let mut dead_condition = DeadCondition::default();

                for (i, property) in e.properties.iter().enumerate() {
                    let key = get_string(&property.key).expect("JSON object key");
                    let key_range = source.range_of_string(property.key.loc);
                    // If exports is an Object with both a key starting with "." and a key
                    // not starting with ".", throw an Invalid Package Configuration error.
                    let cur_is_conditional_sugar = !key.starts_with(b".");
                    if i == 0 {
                        is_conditional_sugar = cur_is_conditional_sugar;
                    } else if is_conditional_sugar != cur_is_conditional_sugar {
                        let prev_entry = &map_data[i - 1];
                        let note = tracker.msg_data(
                            prev_entry.key_range,
                            format!(
                                "The key {} is incompatible with the previous key {}:",
                                quote(&key),
                                quote(&prev_entry.key)
                            ),
                        );
                        log.add_id_with_notes(
                            MSG_ID_PACKAGE_JSON_INVALID_IMPORTS_OR_EXPORTS,
                            Warning,
                            Some(tracker),
                            key_range,
                            "This object cannot contain keys that both start with \".\" and don't start with \".\"",
                            vec![note],
                        );
                        return PjEntry { kind: PjInvalid, first_token, ..Default::default() };
                    }

                    // Track "dead" conditional branches that can never be reached
                    if found_default.len != 0 || (found_import.len != 0 && found_require.len != 0) {
                        dead_condition.ranges.push(key_range);
                        // Note: Don't warn about the "default" condition as it's supposed to be a catch-all condition
                        if dead_condition.reason.is_empty() && key != b"default" {
                            if found_default.len != 0 {
                                dead_condition.reason = "\"default\"";
                                dead_condition.notes = vec![tracker.msg_data(
                                    found_default,
                                    "The \"default\" condition comes earlier and will always be chosen:",
                                )];
                            } else {
                                dead_condition.reason = "both \"import\" and \"require\"";
                                dead_condition.notes = vec![
                                    tracker.msg_data(found_import, "The \"import\" condition comes earlier and will be used for all \"import\" statements:"),
                                    tracker.msg_data(found_require, "The \"require\" condition comes earlier and will be used for all \"require\" calls:"),
                                ];
                            }
                        }
                    } else {
                        match key.as_slice() {
                            b"default" => found_default = key_range,
                            b"import" => found_import = key_range,
                            b"require" => found_require = key_range,
                            _ => {}
                        }
                    }

                    let entry = PjMapEntry {
                        key,
                        key_range,
                        value: visit(
                            source,
                            log,
                            tracker,
                            property.value_or_nil.as_ref().expect("JSON property value"),
                        ),
                    };
                    if entry.key.ends_with(b"/") || entry.key.contains(&b'*') {
                        expansion_keys.push(i);
                    }
                    map_data.push(entry);
                }

                // Let expansionKeys be the list of keys of matchObj either ending in "/"
                // or containing only a single "*", sorted by the sorting function
                // PATTERN_KEY_COMPARE which orders in descending order of specificity.
                expansion_keys.sort_by(|&a, &b| compare_expansion_keys(&map_data[a].key, &map_data[b].key));

                // Warn about "dead" conditional branches that can never be reached
                if !dead_condition.reason.is_empty() {
                    let kind =
                        if helpers::is_inside_node_modules(&source.key_path.text) { logger::Debug } else { Warning };
                    let (condition_word, it_comes_word) = if dead_condition.ranges.len() > 1 {
                        ("conditions", "they come")
                    } else {
                        ("condition", "it comes")
                    };
                    let mut conditions = String::new();
                    for &r in &dead_condition.ranges {
                        if !conditions.is_empty() {
                            conditions.push_str(" and ");
                        }
                        conditions.push_str(&go_std::utf8::to_string_like_go(source.text_for_range(r)));
                    }
                    log.add_id_with_notes(
                        logger::MSG_ID_PACKAGE_JSON_DEAD_CONDITION,
                        kind,
                        Some(tracker),
                        dead_condition.ranges[0],
                        format!(
                            "The {condition_word} {conditions} here will never be used as {it_comes_word} after {}",
                            dead_condition.reason
                        ),
                        dead_condition.notes,
                    );
                }
                return PjEntry { kind: PjObject, first_token, map_data, expansion_keys, ..Default::default() };
            }
            E::EBoolean(_) => js_lexer::range_of_identifier(source, expr.loc),
            E::ENumber(_) => source.range_of_number(expr.loc),
            _ => Range { loc: expr.loc, len: 0 },
        };
        log.add_id(
            MSG_ID_PACKAGE_JSON_INVALID_IMPORTS_OR_EXPORTS,
            Warning,
            Some(tracker),
            first_token,
            "This value must be a string, an object, an array, or null",
        );
        PjEntry { kind: PjInvalid, first_token, ..Default::default() }
    }

    let root = visit(source, log, &mut tracker, json);
    if root.kind == PjNull {
        return None;
    }
    Some(PjMap { root, property_key: property_key.to_owned(), property_key_loc })
}

impl PjEntry {
    pub fn keys_start_with_dot(&self) -> bool {
        self.map_data.first().is_some_and(|item| item.key.starts_with(b"."))
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum PjStatus {
    #[default]
    PjStatusUndefined,
    PjStatusUndefinedNoConditionsMatch, // A more friendly error message for when no conditions are matched
    PjStatusNull,
    PjStatusExact,
    PjStatusExactEndsWithStar,
    PjStatusInexact,        // This means we may need to try CommonJS-style extension suffixes
    PjStatusPackageResolve, // Need to re-run package resolution on the result

    // Module specifier is an invalid URL, package name or package subpath specifier.
    PjStatusInvalidModuleSpecifier,

    // package.json configuration is invalid or contains an invalid configuration.
    PjStatusInvalidPackageConfiguration,

    // Package exports or imports define a target module for the package that is an invalid type or string target.
    PjStatusInvalidPackageTarget,

    // Package exports do not define or permit a target subpath in the package for the given module.
    PjStatusPackagePathNotExported,

    // Package imports do not define the specifiespecifier
    PjStatusPackageImportNotDefined,

    // The package or module requested does not exist.
    PjStatusModuleNotFound,
    PjStatusModuleNotFoundMissingExtension, // The user just needs to add the missing extension

    // The resolved path corresponds to a directory, which is not a supported target for module imports.
    PjStatusUnsupportedDirectoryImport,
    PjStatusUnsupportedDirectoryImportMissingIndex, // The user just needs to add the missing "/index.js" suffix
}

pub use PjStatus::*;

impl PjStatus {
    pub fn is_undefined(self) -> bool {
        self == PjStatusUndefined || self == PjStatusUndefinedNoConditionsMatch
    }
}

// Note: Condition names can contain lone surrogates. Keep the same span fields
// as logger::Span, with bytes for the text so quoting it later is lossless.
#[derive(Debug)]
pub struct PjCondition {
    pub text: Vec<u8>,
    pub range: logger::Range,
}

#[derive(Default, Debug)]
pub struct PjDebug {
    // If the status is "pjStatusInvalidPackageTarget" or "pjStatusInvalidModuleSpecifier",
    // then this is the reason. It always starts with " because".
    pub invalid_because: String,

    // If the status is "pjStatusUndefinedNoConditionsMatch", this is the set of
    // conditions that didn't match, in the order that they were found in the file.
    // This information is used for error messages.
    pub unmatched_conditions: Vec<PjCondition>,

    // This is the range of the token to use for error messages
    pub token: logger::Range,

    // If true, the token is a "null" literal
    pub is_because_of_null_literal: bool,
}

impl ResolverQuery<'_, '_> {
    pub fn esm_handle_post_conditions(
        &self,
        resolved: Vec<u8>,
        status: PjStatus,
        debug: PjDebug,
    ) -> (Vec<u8>, PjStatus, PjDebug) {
        if !matches!(status, PjStatusExact | PjStatusExactEndsWithStar | PjStatusInexact) {
            return (resolved, status, debug);
        }

        // If resolved contains any percent encodings of "/" or "\" ("%2f" and "%5C"
        // respectively), then throw an Invalid Module Specifier error.
        let resolved_path = match go_url::path_unescape(&resolved) {
            Ok(path) => path,
            Err(err) => {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("The path {} contains invalid URL escapes: {err}", quote(&resolved)));
                }
                return (resolved, PjStatusInvalidModuleSpecifier, debug);
            }
        };
        for found in [b"%2f", b"%2F", b"%5c", b"%5C"] {
            if resolved.windows(found.len()).any(|window| window == found) {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("The path {} is not allowed to contain {}", quote(&resolved), quote(found)));
                }
                return (resolved, PjStatusInvalidModuleSpecifier, debug);
            }
        }

        // If the file at resolved is a directory, then throw an Unsupported Directory
        // Import error.
        if resolved_path.ends_with(b"/") || resolved_path.ends_with(b"\\") {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("The path {} is not allowed to end with a slash", quote(&resolved)));
            }
            return (resolved, PjStatusUnsupportedDirectoryImport, debug);
        }

        // Set resolved to the real path of resolved.
        (resolved_path, status, debug)
    }

    pub fn esm_package_imports_resolve(
        &self,
        specifier: &[u8],
        imports: &PjEntry,
        conditions: &HashMap<Vec<u8>, bool>,
    ) -> (Vec<u8>, PjStatus, PjDebug) {
        // ALGORITHM DEVIATION: Provide a friendly error message if "imports" is not an object
        if imports.kind != PjObject {
            return (
                vec![],
                PjStatusInvalidPackageConfiguration,
                PjDebug { token: imports.first_token, ..Default::default() },
            );
        }

        let (resolved, status, debug) =
            self.esm_package_imports_exports_resolve(specifier, imports, b"/", true, conditions);
        if status != PjStatusNull && status != PjStatusUndefined {
            return (resolved, status, debug);
        }

        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("The package import {} is not defined", quote(specifier)));
        }
        (
            specifier.to_vec(),
            PjStatusPackageImportNotDefined,
            PjDebug { token: imports.first_token, ..Default::default() },
        )
    }

    pub fn esm_package_exports_resolve(
        &self,
        package_url: &[u8],
        subpath: &[u8],
        exports: &PjEntry,
        conditions: &HashMap<Vec<u8>, bool>,
    ) -> (Vec<u8>, PjStatus, PjDebug) {
        if exports.kind == PjInvalid {
            if let Some(logs) = self.debug_logs {
                logs.add_note("Invalid package configuration");
            }
            return (
                vec![],
                PjStatusInvalidPackageConfiguration,
                PjDebug { token: exports.first_token, ..Default::default() },
            );
        }

        let mut debug_to_return = PjDebug { token: exports.first_token, ..Default::default() };
        if subpath == b"." {
            let mut main_export = None;
            if exports.kind == PjString
                || exports.kind == PjArray
                || (exports.kind == PjObject && !exports.keys_start_with_dot())
            {
                main_export = Some(exports);
            } else if exports.kind == PjObject {
                if let Some(dot) = exports.value_for_key(b".") {
                    if let Some(logs) = self.debug_logs {
                        logs.add_note("Using the entry for \".\"");
                    }
                    main_export = Some(dot);
                }
            }
            if let Some(main_export) = main_export.filter(|x| x.kind != PjNull) {
                let (resolved, status, debug) =
                    self.esm_package_target_resolve(package_url, main_export, b"", false, false, conditions);
                if status != PjStatusNull && status != PjStatusUndefined {
                    return (resolved, status, debug);
                }
                debug_to_return = debug;
            }
        } else if exports.kind == PjObject && exports.keys_start_with_dot() {
            let (resolved, status, debug) =
                self.esm_package_imports_exports_resolve(subpath, exports, package_url, false, conditions);
            if status != PjStatusNull && status != PjStatusUndefined {
                return (resolved, status, debug);
            }
            debug_to_return = debug;
        }

        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("The path {} is not exported", quote(subpath)));
        }
        (vec![], PjStatusPackagePathNotExported, debug_to_return)
    }

    pub fn esm_package_imports_exports_resolve(
        &self,
        match_key: &[u8],
        match_obj: &PjEntry,
        package_url: &[u8],
        is_imports: bool,
        conditions: &HashMap<Vec<u8>, bool>,
    ) -> (Vec<u8>, PjStatus, PjDebug) {
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("Checking object path map for {}", quote(match_key)));
        }

        // If matchKey is a key of matchObj and does not end in "/" or contain "*", then
        if !match_key.ends_with(b"/") && !match_key.contains(&b'*') {
            if let Some(target) = match_obj.value_for_key(match_key) {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Found exact match for {}", quote(match_key)));
                }
                return self.esm_package_target_resolve(package_url, target, b"", false, is_imports, conditions);
            }
        }

        for &index in &match_obj.expansion_keys {
            let expansion = &match_obj.map_data[index];
            // If expansionKey contains "*", set patternBase to the substring of
            // expansionKey up to but excluding the first "*" character
            if let Some(star) = expansion.key.iter().position(|&c| c == b'*') {
                let pattern_base = &expansion.key[..star];

                // If patternBase is not null and matchKey starts with but is not equal
                // to patternBase, then
                if match_key.starts_with(pattern_base) {
                    // Let patternTrailer be the substring of expansionKey from the index
                    // after the first "*" character.
                    let pattern_trailer = &expansion.key[star + 1..];

                    // If patternTrailer has zero length, or if matchKey ends with
                    // patternTrailer and the length of matchKey is greater than or
                    // equal to the length of expansionKey, then
                    if pattern_trailer.is_empty()
                        || (match_key.ends_with(pattern_trailer) && match_key.len() >= expansion.key.len())
                    {
                        let target = &expansion.value;
                        let subpath = &match_key[pattern_base.len()..match_key.len() - pattern_trailer.len()];
                        if let Some(logs) = self.debug_logs {
                            logs.add_note(format!(
                                "The key {} matched with {} left over",
                                quote(&expansion.key),
                                quote(subpath)
                            ));
                        }
                        return self.esm_package_target_resolve(
                            package_url,
                            target,
                            subpath,
                            true,
                            is_imports,
                            conditions,
                        );
                    }
                }
            } else if let Some(subpath) = match_key.strip_prefix(expansion.key.as_slice()) {
                // Otherwise if patternBase is null and matchKey starts with
                // expansionKey, then
                let target = &expansion.value;
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!(
                        "The key {} matched with {} left over",
                        quote(&expansion.key),
                        quote(subpath)
                    ));
                }
                let (result, mut status, debug) =
                    self.esm_package_target_resolve(package_url, target, subpath, false, is_imports, conditions);
                if status == PjStatusExact || status == PjStatusExactEndsWithStar {
                    // Return the object { resolved, exact: false }.
                    status = PjStatusInexact;
                }
                return (result, status, debug);
            }

            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("The key {} did not match", quote(&expansion.key)));
            }
        }

        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("No keys matched {}", quote(match_key)));
        }
        (vec![], PjStatusNull, PjDebug { token: match_obj.first_token, ..Default::default() })
    }
}

// If path split on "/" or "\" contains any ".", ".." or "node_modules"
// segments after the first segment, throw an Invalid Package Target error.
pub fn find_invalid_segment(path: &[u8]) -> &[u8] {
    for segment in path.split(|&c| c == b'/' || c == b'\\').skip(1) {
        if matches!(segment, b"." | b".." | b"node_modules") {
            return segment;
        }
    }
    b""
}

// Note: strings.ReplaceAll on a Go string works on arbitrary bytes.
fn replace_stars(text: &[u8], subpath: &[u8]) -> Vec<u8> {
    let mut parts = text.split(|&c| c == b'*');
    let mut result = parts.next().unwrap().to_vec();
    for part in parts {
        result.extend_from_slice(subpath);
        result.extend_from_slice(part);
    }
    result
}

impl ResolverQuery<'_, '_> {
    pub fn esm_package_target_resolve(
        &self,
        package_url: &[u8],
        target: &PjEntry,
        subpath: &[u8],
        pattern: bool,
        internal: bool,
        conditions: &HashMap<Vec<u8>, bool>,
    ) -> (Vec<u8>, PjStatus, PjDebug) {
        match target.kind {
            PjString => {
                let _indent = self.debug_logs.map(|logs| {
                    logs.add_note(format!(
                        "Checking path {} against target {}",
                        quote(subpath),
                        quote(&target.str_data)
                    ));
                    logs.indent()
                });

                // If pattern is false, subpath has non-zero length and target
                // does not end with "/", throw an Invalid Module Specifier error.
                if !pattern && !subpath.is_empty() && !target.str_data.ends_with(b"/") {
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!(
                            "The target {} is invalid because it doesn't end in \"/\"",
                            quote(&target.str_data)
                        ));
                    }
                    return (
                        target.str_data.clone(),
                        PjStatusInvalidModuleSpecifier,
                        PjDebug {
                            token: target.first_token,
                            invalid_because: " because it doesn't end in \"/\"".into(),
                            ..Default::default()
                        },
                    );
                }

                // If target does not start with "./", then...
                if !target.str_data.starts_with(b"./") {
                    if internal && !target.str_data.starts_with(b"../") && !target.str_data.starts_with(b"/") {
                        if pattern {
                            let result = replace_stars(&target.str_data, subpath);
                            if let Some(logs) = self.debug_logs {
                                logs.add_note(format!(
                                    "Substituted {} for \"*\" in {} to get {}",
                                    quote(subpath),
                                    quote(&target.str_data),
                                    quote(&result)
                                ));
                            }
                            return (
                                result,
                                PjStatusPackageResolve,
                                PjDebug { token: target.first_token, ..Default::default() },
                            );
                        }
                        let result = [target.str_data.as_slice(), subpath].concat();
                        if let Some(logs) = self.debug_logs {
                            logs.add_note(format!(
                                "Joined {} to {} to get {}",
                                quote(&target.str_data),
                                quote(subpath),
                                quote(&result)
                            ));
                        }
                        return (
                            result,
                            PjStatusPackageResolve,
                            PjDebug { token: target.first_token, ..Default::default() },
                        );
                    }
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!(
                            "The target {} is invalid because it doesn't start with \"./\"",
                            quote(&target.str_data)
                        ));
                    }
                    return (
                        target.str_data.clone(),
                        PjStatusInvalidPackageTarget,
                        PjDebug {
                            token: target.first_token,
                            invalid_because: " because it doesn't start with \"./\"".into(),
                            ..Default::default()
                        },
                    );
                }

                // If target split on "/" or "\" contains any ".", ".." or "node_modules"
                // segments after the first segment, throw an Invalid Package Target error.
                let invalid_segment = find_invalid_segment(&target.str_data);
                if !invalid_segment.is_empty() {
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!(
                            "The target {} is invalid because it contains invalid segment {}",
                            quote(&target.str_data),
                            quote(invalid_segment)
                        ));
                    }
                    return (
                        target.str_data.clone(),
                        PjStatusInvalidPackageTarget,
                        PjDebug {
                            token: target.first_token,
                            invalid_because: format!(" because it contains invalid segment {}", quote(invalid_segment)),
                            ..Default::default()
                        },
                    );
                }

                // Let resolvedTarget be the URL resolution of the concatenation of packageURL and target.
                let resolved_target = path::join(&[package_url, &target.str_data]);

                // If subpath split on "/" or "\" contains any ".", ".." or "node_modules"
                // segments, throw an Invalid Module Specifier error.
                let invalid_segment = find_invalid_segment(subpath);
                if !invalid_segment.is_empty() {
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!(
                            "The path {} is invalid because it contains invalid segment {}",
                            quote(subpath),
                            quote(invalid_segment)
                        ));
                    }
                    return (
                        subpath.to_vec(),
                        PjStatusInvalidModuleSpecifier,
                        PjDebug {
                            token: target.first_token,
                            invalid_because: format!(" because it contains invalid segment {}", quote(invalid_segment)),
                            ..Default::default()
                        },
                    );
                }

                if pattern {
                    // Return the URL resolution of resolvedTarget with every instance of "*" replaced with subpath.
                    let result = replace_stars(&resolved_target, subpath);
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!(
                            "Substituted {} for \"*\" in {} to get {}",
                            quote(subpath),
                            quote(&[b".".as_slice(), &resolved_target].concat()),
                            quote(&[b".".as_slice(), &result].concat())
                        ));
                    }
                    let mut status = PjStatusExact;
                    if resolved_target.ends_with(b"*")
                        && resolved_target.iter().position(|&c| c == b'*') == Some(resolved_target.len() - 1)
                    {
                        status = PjStatusExactEndsWithStar;
                    }
                    (result, status, PjDebug { token: target.first_token, ..Default::default() })
                } else {
                    // Return the URL resolution of the concatenation of subpath and resolvedTarget.
                    let result = path::join(&[resolved_target.as_slice(), subpath]);
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!(
                            "Joined {} to {} to get {}",
                            quote(subpath),
                            quote(&[b".".as_slice(), &resolved_target].concat()),
                            quote(&[b".".as_slice(), &result].concat())
                        ));
                    }
                    (result, PjStatusExact, PjDebug { token: target.first_token, ..Default::default() })
                }
            }

            PjObject => {
                let _indent = self.debug_logs.map(|logs| {
                    let mut keys: Vec<_> = conditions.keys().map(|key| quote(key)).collect();
                    keys.sort();
                    logs.add_note(format!("Checking condition map for one of [{}]", keys.join(", ")));
                    logs.indent()
                });
                let mut last_map_entry = None;

                for p in &target.map_data {
                    if p.key == b"default" || conditions.get(&p.key).copied().unwrap_or(false) {
                        if let Some(logs) = self.debug_logs {
                            logs.add_note(format!("The key {} applies", quote(&p.key)));
                        }
                        let (resolved, status, debug) = self.esm_package_target_resolve(
                            package_url,
                            &p.value,
                            subpath,
                            pattern,
                            internal,
                            conditions,
                        );
                        if status.is_undefined() {
                            last_map_entry = Some(p);
                            continue;
                        }
                        return (resolved, status, debug);
                    }
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!("The key {} does not apply", quote(&p.key)));
                    }
                }

                if let Some(logs) = self.debug_logs {
                    logs.add_note("No keys in the map were applicable");
                }

                // ALGORITHM DEVIATION: Provide a friendly error message if no conditions matched
                if !target.map_data.is_empty() && !target.keys_start_with_dot() {
                    let mut target = target;
                    if let Some(last_map_entry) = last_map_entry.filter(|p| {
                        p.value.kind == PjObject && !p.value.map_data.is_empty() && !p.value.keys_start_with_dot()
                    }) {
                        // If a top-level condition did match but no sub-condition matched,
                        // complain about the sub-condition instead of the top-level condition.
                        // This leads to a less confusing error message. For example:
                        //
                        //   "exports": {
                        //     "node": {
                        //       "require": "./dist/bwip-js-node.js"
                        //     }
                        //   },
                        //
                        // We want the warning to say this:
                        //
                        //   note: None of the conditions in the package definition ("require") match any of the
                        //         currently active conditions ("default", "import", "node")
                        //   14 |       "node": {
                        //      |               ^
                        //
                        // We don't want the warning to say this:
                        //
                        //   note: None of the conditions in the package definition ("browser", "electron", "node")
                        //         match any of the currently active conditions ("default", "import", "node")
                        //   7 |   "exports": {
                        //     |              ^
                        //
                        // More information: https://github.com/evanw/esbuild/issues/1484
                        target = &last_map_entry.value;
                    }
                    let keys = target
                        .map_data
                        .iter()
                        .map(|p| PjCondition { text: p.key.clone(), range: p.key_range })
                        .collect();
                    return (
                        vec![],
                        PjStatusUndefinedNoConditionsMatch,
                        PjDebug { token: target.first_token, unmatched_conditions: keys, ..Default::default() },
                    );
                }

                (vec![], PjStatusUndefined, PjDebug { token: target.first_token, ..Default::default() })
            }

            PjArray => {
                if target.arr_data.is_empty() {
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!("The path {} is set to an empty array", quote(subpath)));
                    }
                    return (vec![], PjStatusNull, PjDebug { token: target.first_token, ..Default::default() });
                }
                let _indent = self.debug_logs.map(|logs| {
                    logs.add_note(format!("Checking for {} in an array", quote(subpath)));
                    logs.indent()
                });
                let mut last_exception = PjStatusUndefined;
                let mut last_debug = PjDebug { token: target.first_token, ..Default::default() };
                for target_value in &target.arr_data {
                    // Let resolved be the result, continuing the loop on any Invalid Package Target error.
                    let (resolved, status, debug) = self.esm_package_target_resolve(
                        package_url,
                        target_value,
                        subpath,
                        pattern,
                        internal,
                        conditions,
                    );
                    if status == PjStatusInvalidPackageTarget || status == PjStatusNull {
                        last_exception = status;
                        last_debug = debug;
                        continue;
                    }
                    if status.is_undefined() {
                        continue;
                    }
                    return (resolved, status, debug);
                }

                // Return or throw the last fallback resolution null return or error.
                (vec![], last_exception, last_debug)
            }

            PjNull => {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("The path {} is set to null", quote(subpath)));
                }
                (
                    vec![],
                    PjStatusNull,
                    PjDebug { token: target.first_token, is_because_of_null_literal: true, ..Default::default() },
                )
            }

            PjInvalid => {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Invalid package target for path {}", quote(subpath)));
                }
                (vec![], PjStatusInvalidPackageTarget, PjDebug { token: target.first_token, ..Default::default() })
            }
        }
    }
}

pub fn esm_parse_package_name(package_specifier: &[u8]) -> (Vec<u8>, Vec<u8>, bool) {
    if package_specifier.is_empty() {
        return (vec![], vec![], false);
    }

    let slash = package_specifier.iter().position(|&c| c == b'/');
    let package_name = if !package_specifier.starts_with(b"@") {
        let slash = slash.unwrap_or(package_specifier.len());
        &package_specifier[..slash]
    } else {
        let Some(slash) = slash else { return (vec![], vec![], false) };
        let rest = &package_specifier[slash + 1..];
        let slash2 = rest.iter().position(|&c| c == b'/').unwrap_or(rest.len());
        &package_specifier[..slash + 1 + slash2]
    };

    if package_name.starts_with(b".") || package_name.contains(&b'\\') || package_name.contains(&b'%') {
        return (package_name.to_vec(), vec![], false);
    }

    let package_subpath = [b".".as_slice(), &package_specifier[package_name.len()..]].concat();
    (package_name.to_vec(), package_subpath, true)
}

impl ResolverQuery<'_, '_> {
    pub fn esm_package_exports_reverse_resolve(
        &self,
        query: &[u8],
        root: &PjEntry,
        conditions: &HashMap<Vec<u8>, bool>,
    ) -> Option<(Vec<u8>, logger::Range)> {
        if root.kind == PjObject && root.keys_start_with_dot() {
            if let Some(result) = self.esm_package_imports_exports_reverse_resolve(query, root, conditions) {
                return Some(result);
            }
        }

        None
    }

    pub fn esm_package_imports_exports_reverse_resolve(
        &self,
        query: &[u8],
        match_obj: &PjEntry,
        conditions: &HashMap<Vec<u8>, bool>,
    ) -> Option<(Vec<u8>, logger::Range)> {
        if !query.ends_with(b"*") {
            for entry in &match_obj.map_data {
                if let Some(result) = self.esm_package_target_reverse_resolve(
                    query,
                    &entry.key,
                    &entry.value,
                    EsmReverseExact,
                    conditions,
                ) {
                    return Some(result);
                }
            }
        }

        for &index in &match_obj.expansion_keys {
            let expansion = &match_obj.map_data[index];
            if expansion.key.ends_with(b"*") {
                if let Some(result) = self.esm_package_target_reverse_resolve(
                    query,
                    &expansion.key,
                    &expansion.value,
                    EsmReversePattern,
                    conditions,
                ) {
                    return Some(result);
                }
            }

            if let Some(result) = self.esm_package_target_reverse_resolve(
                query,
                &expansion.key,
                &expansion.value,
                EsmReversePrefix,
                conditions,
            ) {
                return Some(result);
            }
        }

        None
    }
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EsmReverseKind {
    EsmReverseExact,
    EsmReversePattern,
    EsmReversePrefix,
}

pub use EsmReverseKind::*;

impl ResolverQuery<'_, '_> {
    // Note: Keep the resolverQuery receiver from Go even though it is only
    // needed to recurse into condition maps and fallback arrays.
    #[allow(clippy::only_used_in_recursion)]
    pub fn esm_package_target_reverse_resolve(
        &self,
        query: &[u8],
        key: &[u8],
        target: &PjEntry,
        kind: EsmReverseKind,
        conditions: &HashMap<Vec<u8>, bool>,
    ) -> Option<(Vec<u8>, logger::Range)> {
        match target.kind {
            PjString => match kind {
                EsmReverseExact => {
                    if query == target.str_data {
                        return Some((key.to_vec(), target.first_token));
                    }
                }
                EsmReversePrefix => {
                    if let Some(rest) = query.strip_prefix(target.str_data.as_slice()) {
                        return Some(([key, rest].concat(), target.first_token));
                    }
                }
                EsmReversePattern => {
                    let star = target.str_data.iter().position(|&c| c == b'*');
                    let key_without_trailing_star = key.strip_suffix(b"*").unwrap_or(key);

                    // Handle the case of no "*"
                    let Some(star) = star else {
                        if query == target.str_data {
                            return Some((key_without_trailing_star.to_vec(), target.first_token));
                        }
                        return None;
                    };

                    // Only support tracing through a single "*"
                    let prefix = &target.str_data[..star];
                    let suffix = &target.str_data[star + 1..];
                    if !suffix.contains(&b'*') && query.starts_with(prefix) {
                        let after_prefix = &query[prefix.len()..];
                        if let Some(star_data) = after_prefix.strip_suffix(suffix) {
                            return Some(([key_without_trailing_star, star_data].concat(), target.first_token));
                        }
                    }
                }
            },
            PjObject => {
                for p in &target.map_data {
                    if p.key == b"default" || conditions.get(&p.key).copied().unwrap_or(false) {
                        if let Some(result) =
                            self.esm_package_target_reverse_resolve(query, key, &p.value, kind, conditions)
                        {
                            return Some(result);
                        }
                    }
                }
            }
            PjArray => {
                for target_value in &target.arr_data {
                    if let Some(result) =
                        self.esm_package_target_reverse_resolve(query, key, target_value, kind, conditions)
                    {
                        return Some(result);
                    }
                }
            }
            PjNull | PjInvalid => {}
        }

        None
    }
}
