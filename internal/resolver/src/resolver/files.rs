//! File and directory lookup from internal/resolver/resolver.go.

use super::*;

// TypeScript-specific behavior: if the extension is ".js" or ".jsx", try
// replacing it with ".ts" or ".tsx". At the time of writing this specific
// behavior comes from the function "loadModuleFromFile()" in the file
// "moduleNameResolver.ts" in the TypeScript compiler source code. It
// contains this comment:
//
//	If that didn't work, try stripping a ".js" or ".jsx" extension and
//	replacing it with a TypeScript one; e.g. "./foo.js" can be matched
//	by "./foo.ts" or "./foo.d.ts"
//
// We don't care about ".d.ts" files because we can't do anything with
// those, so we ignore that part of the behavior.
//
// See the discussion here for more historical context:
// https://github.com/microsoft/TypeScript/issues/4595
pub(super) const REWRITTEN_FILE_EXTENSIONS: &[(&[u8], &[&[u8]])] = &[
    // Note that the official compiler code always tries ".ts" before
    // ".tsx" even if the original extension was ".jsx".
    (b".js", &[b".ts", b".tsx"]),
    (b".jsx", &[b".ts", b".tsx"]),
    (b".mjs", &[b".mts"]),
    (b".cjs", &[b".cts"]),
];

fn file_pair(text: Vec<u8>) -> PathPair {
    PathPair { primary: Path { text, namespace: "file".into(), ..Default::default() }, ..Default::default() }
}

impl Query<'_, '_> {
    pub(super) fn load_as_file(
        &self,
        path: &[u8],
        extension_order: &[String],
    ) -> Option<(Vec<u8>, Option<fs::DifferentCase>)> {
        let _indent = self.debug_logs.map(|logs| {
            logs.add_note(format!("Attempting to load {} as a file", quote(path)));
            logs.indent()
        });

        // Read the directory entries once to minimize locking
        let dir_path = self.fs.dir(path);
        let entries = match self.fs.read_directory(&dir_path) {
            Ok(entries) => entries,
            Err(err) => {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Failed to read directory {}: {}", quote(&dir_path), err.original_error));
                }
                if err.canonical_error != fs::ENOENT {
                    self.log.add_error(
                        None,
                        Range::default(),
                        format!("Cannot read directory {}: {}", self.quote_file_path(&dir_path), err.canonical_error),
                    );
                }
                return None;
            }
        };

        let try_file = |base: &[u8]| {
            let base_with_suffix = base;
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("Checking for file {}", quote(base_with_suffix)));
            }
            let (entry, diff_case) = entries.get(base_with_suffix);
            if entry.is_some_and(|entry| entry.kind(self.fs) == fs::FileEntry) {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Found file {}", quote(base_with_suffix)));
                }
                return Some((self.fs.join(&[&dir_path, base_with_suffix]), diff_case));
            }
            None
        };

        let base = self.fs.base(path);

        // Given "./x.js", node's algorithm tries things in the following order:
        //
        //   ./x.js
        //   ./x.js.js
        //   ./x.js.json
        //   ./x.js.node
        //   ./x.js/index.js
        //   ./x.js/index.json
        //   ./x.js/index.node
        //
        // Given "./x.js", TypeScript's algorithm tries things in the following order:
        //
        //   ./x.js.ts
        //   ./x.js.tsx
        //   ./x.js.d.ts
        //   ./x.ts
        //   ./x.tsx
        //   ./x.d.ts
        //   ./x.js/index.ts
        //   ./x.js/index.tsx
        //   ./x.js/index.d.ts
        //   ./x.js.js
        //   ./x.js.jsx
        //   ./x.js
        //   ./x.jsx
        //   ./x.js/index.js
        //   ./x.js/index.jsx
        //
        // Our order below is a blend of both. We try to follow node's algorithm but
        // with the features of TypeScript's algorithm (omitting ".d.ts" files, which
        // don't contain code). This means we should end up checking the same files
        // as TypeScript, but in a different order.
        //
        // One reason we use a different order is because we support a customizable
        // extension resolution order, which doesn't fit well into TypeScript's
        // algorithm. For example, you can configure esbuild to check for extensions
        // in the order ".js,.ts,.jsx,.tsx" but TypeScript always checks TypeScript
        // extensions before JavaScript extensions, so we can't obey the user's
        // intent if we follow TypeScript's algorithm exactly.
        //
        // Another reason we deviate from TypeScript's order is because our code is
        // structured to handle node's algorithm and TypeScript's algorithm has a
        // different structure. It intermixes multiple calls to LOAD_AS_FILE and
        // LOAD_INDEX together while node always does one LOAD_AS_FILE before one
        // LOAD_INDEX.

        // Try the plain path without any extensions
        if let Some(result) = try_file(&base) {
            return Some(result);
        }

        // Try the path with extensions
        for ext in extension_order {
            if let Some(result) = try_file(&[base.as_slice(), ext.as_bytes()].concat()) {
                return Some(result);
            }
        }

        // TypeScript-specific behavior: try rewriting ".js" to ".ts"
        for &(old, exts) in REWRITTEN_FILE_EXTENSIONS {
            let Some(stem) = base.strip_suffix(old) else {
                continue;
            };
            for &ext in exts {
                if let Some(result) = try_file(&[stem, ext].concat()) {
                    return Some(result);
                }
            }
            break;
        }

        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("Failed to find file {}", quote(&base)));
        }
        None
    }

    pub(super) fn load_as_index(&self, dir_info: &DirInfo, extension_order: &[String]) -> FileResult {
        // Try the "index" file with extensions
        for ext in extension_order {
            let base = [b"index", ext.as_bytes()].concat();
            let (entry, diff_case) = dir_info.entries.get(&base);
            if entry.is_some_and(|entry| entry.kind(self.fs) == fs::FileEntry) {
                let absolute = self.fs.join(&[&dir_info.abs_path, &base]);
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Found file {}", quote(&absolute)));
                }
                return Some((file_pair(absolute), diff_case));
            }
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("Failed to find file {}", quote(&self.fs.join(&[&dir_info.abs_path, &base]))));
            }
        }

        None
    }

    fn load_as_index_with_browser_remapping(
        &self,
        dir_info: &DirInfo,
        path: &[u8],
        extension_order: &[String],
    ) -> FileResult {
        // Potentially remap using the "browser" field
        let abs_path = self.fs.join(&[path, b"index"]);
        if let Some(remapped) = self.check_browser_map(dir_info, &abs_path, AbsolutePathKind) {
            let Some(remapped) = remapped else {
                let mut pair = file_pair(abs_path);
                pair.primary.flags = logger::PATH_DISABLED;
                return Some((pair, None));
            };
            let remapped_abs = self.fs.join(&[path, remapped]);

            // Is this a file?
            if let Some((absolute, diff_case)) = self.load_as_file(&remapped_abs, extension_order) {
                return Some((file_pair(absolute), diff_case));
            }

            // Is it a directory with an index?
            if let Some(field_dir_info) = self.dir_info_cached(&remapped_abs) {
                if let Some((absolute, _)) = self.load_as_index(&field_dir_info, extension_order) {
                    return Some((absolute, None));
                }
            }

            return None;
        }

        self.load_as_index(dir_info, extension_order)
    }
}

impl Query<'_, '_> {
    pub(super) fn load_as_file_or_directory(&self, path: &[u8]) -> FileResult {
        let extension_order = if self.kind.must_resolve_to_css() {
            // Use a special import order for CSS "@import" imports
            &self.resolver.css_extension_order
        } else if helpers::is_inside_node_modules(path) {
            // Use a special import order for imports inside "node_modules"
            &self.resolver.node_modules_extension_order
        } else {
            &self.options.extension_order
        };

        // Is this a file?
        if let Some((absolute, diff_case)) = self.load_as_file(path, extension_order) {
            return Some((file_pair(absolute), diff_case));
        }

        self.load_as_directory(path)
    }

    pub(super) fn load_as_directory(&self, path: &[u8]) -> FileResult {
        let extension_order = if self.kind.must_resolve_to_css() {
            // Use a special import order for CSS "@import" imports
            &self.resolver.css_extension_order
        } else if helpers::is_inside_node_modules(path) {
            // Use a special import order for imports inside "node_modules"
            &self.resolver.node_modules_extension_order
        } else {
            &self.options.extension_order
        };

        // Is this a directory?
        let _indent = self.debug_logs.map(|logs| {
            logs.add_note(format!("Attempting to load {} as a directory", quote(path)));
            logs.indent()
        });
        let dir_info = self.dir_info_cached(path)?;

        // Try using the main field(s) from "package.json"
        if let Some(result) = self.load_as_main_field(&dir_info, path, extension_order) {
            return Some(result);
        }

        // Look for an "index" file with known extensions
        self.load_as_index_with_browser_remapping(&dir_info, path, extension_order)
    }

    fn load_as_main_field(&self, dir_info: &DirInfo, path: &[u8], extension_order: &[String]) -> FileResult {
        let package_json = dir_info.package_json.as_ref()?;
        let main_field_values = &package_json.main_fields;

        // If the user has not explicitly specified a "main" field order,
        // use a default one determined by the current platform target
        let auto_main = !self.resolver.main_fields_explicit;
        let configured;
        let main_field_keys = if auto_main {
            default_main_fields(self.options.platform)
        } else {
            configured = self.options.main_fields.iter().map(String::as_str).collect::<Vec<_>>();
            &configured
        };

        let load_main_field = |field_rel_path: &[u8], field: &str| -> FileResult {
            let _indent = self.debug_logs.map(|logs| {
                logs.add_note(format!(
                    "Found main field {} with path {}",
                    quote(field.as_bytes()),
                    quote(field_rel_path)
                ));
                logs.indent()
            });

            // Potentially remap using the "browser" field
            let mut field_abs_path = self.fs.join(&[path, field_rel_path]);
            if let Some(remapped) = self.check_browser_map(dir_info, &field_abs_path, AbsolutePathKind) {
                let Some(remapped) = remapped else {
                    let mut pair = file_pair(field_abs_path);
                    pair.primary.flags = logger::PATH_DISABLED;
                    return Some((pair, None));
                };
                field_abs_path = self.fs.join(&[path, remapped]);
            }

            // Is this a file?
            if let Some((absolute, diff_case)) = self.load_as_file(&field_abs_path, extension_order) {
                return Some((file_pair(absolute), diff_case));
            }

            // Is it a directory with an index?
            if let Some(field_dir_info) = self.dir_info_cached(&field_abs_path) {
                if let Some((absolute, _)) =
                    self.load_as_index_with_browser_remapping(&field_dir_info, &field_abs_path, extension_order)
                {
                    return Some((absolute, None));
                }
            }

            None
        };

        let _indent = self.debug_logs.map(|logs| {
            logs.add_note(format!("Searching for main fields in {}", quote(&package_json.source.key_path.text)));
            logs.indent()
        });

        let mut found_something = false;

        for &key in main_field_keys {
            let Some(value) = main_field_values.get(key) else {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Did not find main field {}", quote(key.as_bytes())));
                }
                continue;
            };
            found_something = true;

            let Some((absolute, diff_case)) = load_main_field(&value.rel_path, key) else {
                continue;
            };

            // If the user did not manually configure a "main" field order, then
            // use a special per-module automatic algorithm to decide whether to
            // use "module" or "main" based on whether the package is imported
            // using "import" or "require".
            if auto_main && key == "module" {
                let main = if let Some(main) = main_field_values.get("main") {
                    load_main_field(&main.rel_path, "main")
                } else {
                    // Some packages have a "module" field without a "main" field but
                    // still have an implicit "index.js" file. In that case, treat that
                    // as the value for "main".
                    self.load_as_index_with_browser_remapping(dir_info, path, extension_order)
                };

                if let Some((absolute_main, diff_case_main)) = main {
                    // If both the "main" and "module" fields exist, use "main" if the
                    // path is for "require" and "module" if the path is for "import".
                    // If we're using "module", return enough information to be able to
                    // fall back to "main" later if something ended up using "require()"
                    // with this same path. The goal of this code is to avoid having
                    // both the "module" file and the "main" file in the bundle at the
                    // same time.
                    if self.kind != ast::ImportRequire {
                        if let Some(logs) = self.debug_logs {
                            logs.add_note(format!(
                                "Resolved to {} using the \"module\" field in {}",
                                quote(&absolute.primary.text),
                                quote(&package_json.source.key_path.text),
                            ));
                            logs.add_note(format!(
                                "The fallback path in case of \"require\" is {}",
                                quote(&absolute_main.primary.text)
                            ));
                        }
                        return Some((
                            PathPair {
                                // This is the whole point of the path pair
                                primary: absolute.primary,
                                secondary: absolute_main.primary,
                                ..Default::default()
                            },
                            diff_case,
                        ));
                    } else {
                        if let Some(logs) = self.debug_logs {
                            logs.add_note(format!(
                                "Resolved to {} because of \"require\"",
                                quote(&absolute_main.primary.text)
                            ));
                        }
                        return Some((absolute_main, diff_case_main));
                    }
                }
            }

            if let Some(logs) = self.debug_logs {
                logs.add_note(format!(
                    "Resolved to {} using the {} field in {}",
                    quote(&absolute.primary.text),
                    quote(key.as_bytes()),
                    quote(&package_json.source.key_path.text),
                ));
            }
            return Some((absolute, diff_case));
        }

        // Let the user know if "main" exists but was skipped due to mis-configuration
        if !found_something {
            for &field in MAIN_FIELDS_FOR_FAILURE {
                if let Some(main) = main_field_values.get(field) {
                    let mut tracker = logger::make_line_column_tracker(Some(&package_json.source));
                    let key_range = package_json.source.range_of_string(main.key_loc);
                    let message = if main_field_keys.is_empty() && self.options.platform == config::PlatformNeutral {
                        format!(
                            "The {} field here was ignored. Main fields must be configured explicitly when using the \"neutral\" platform.",
                            quote(field.as_bytes()),
                        )
                    } else {
                        format!(
                            "The {} field here was ignored because the list of main fields to use is currently set to [{}].",
                            quote(field.as_bytes()), helpers::string_array_to_quoted_comma_separated_string(&self.options.main_fields),
                        )
                    };
                    self.debug_meta.borrow_mut().notes.push(tracker.msg_data(key_range, message));
                    break;
                }
            }
        }

        None
    }
}

fn has_case_insensitive_suffix(s: &[u8], suffix: &[u8]) -> bool {
    // Note: the suffix is always ASCII. Go's EqualFold is applied to exactly
    // suffix.len() bytes, so non-ASCII runes cannot match this many characters.
    s.len() >= suffix.len() && s[s.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

impl Query<'_, '_> {
    // This closely follows the behavior of "tryLoadModuleUsingPaths()" in the
    // official TypeScript compiler
    pub(super) fn match_ts_config_paths(&self, ts_config_json: &TSConfigJSON, path: &[u8]) -> FileResult {
        let _indent = self.debug_logs.map(|logs| {
            logs.add_note(
                format!("Matching {} against \"paths\" in {}", quote(path), quote(&ts_config_json.abs_path),),
            );
            logs.indent()
        });

        // The explicit base URL should take precedence over the implicit base URL
        // if present. This matters when a tsconfig.json file overrides "baseUrl"
        // from another extended tsconfig.json file but doesn't override "paths".
        let abs_base_url = ts_config_json.base_url.as_deref().unwrap_or(&ts_config_json.base_url_for_paths);
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("Using {} as \"baseUrl\"", quote(abs_base_url)));
        }

        // Check for exact matches first
        let paths = &ts_config_json.paths.as_ref()?.map;
        if let Some(original_paths) = paths.get(path) {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("Found an exact match for {} in \"paths\"", quote(path)));
            }
            for original_path in original_paths {
                // Ignore ".d.ts" files because this rule is obviously only here for type checking
                if has_case_insensitive_suffix(&original_path.text, b".d.ts") {
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!(
                            "Ignoring substitution {} because it ends in \".d.ts\"",
                            quote(&original_path.text),
                        ));
                    }
                    continue;
                }

                // Load the original path relative to the "baseUrl" from tsconfig.json
                let mut absolute_original_path = &original_path.text;
                let joined;
                if !self.fs.is_abs(absolute_original_path) {
                    joined = self.fs.join(&[abs_base_url, absolute_original_path]);
                    absolute_original_path = &joined;
                }
                if let Some(result) = self.load_as_file_or_directory(absolute_original_path) {
                    return Some(result);
                }
            }
            return None;
        }

        struct Match<'a> {
            prefix: &'a [u8],
            suffix: &'a [u8],
            original_paths: &'a [TSConfigPath],
        }

        // Check for pattern matches next
        let mut longest_match: Option<Match<'_>> = None;
        for (key, original_paths) in paths {
            if let Some(star_index) = key.iter().position(|&c| c == b'*') {
                let (prefix, suffix) = (&key[..star_index], &key[star_index + 1..]);

                // Find the match with the longest prefix. If two matches have the same
                // prefix length, pick the one with the longest suffix. This second edge
                // case isn't handled by the TypeScript compiler, but we handle it
                // because we want the output to always be deterministic and Go map
                // iteration order is deliberately non-deterministic.
                if path.starts_with(prefix)
                    && path.ends_with(suffix)
                    && longest_match
                        .as_ref()
                        .is_none_or(|m| (prefix.len(), suffix.len()) > (m.prefix.len(), m.suffix.len()))
                {
                    longest_match = Some(Match { prefix, suffix, original_paths });
                }
            }
        }

        // If there is at least one match, only consider the one with the longest
        // prefix. This matches the behavior of the TypeScript compiler.
        if let Some(longest_match) = longest_match {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!(
                    "Found a fuzzy match for {} in \"paths\"",
                    quote(&[longest_match.prefix, b"*", longest_match.suffix].concat()),
                ));
            }
            for original_path in longest_match.original_paths {
                // Swap out the "*" in the original path for whatever the "*" matched
                // Note: Go panics if the prefix and suffix overlap (e.g. "ab*bc"
                // with "abc"). Treat this as a failed substitution instead.
                let matched_text = path.get(longest_match.prefix.len()..path.len() - longest_match.suffix.len())?;
                let substituted;
                let mut original_path = original_path.text.as_slice();
                if let Some(star) = original_path.iter().position(|&c| c == b'*') {
                    substituted = [&original_path[..star], matched_text, &original_path[star + 1..]].concat();
                    original_path = &substituted;
                }

                // Ignore ".d.ts" files because this rule is obviously only here for type checking
                if has_case_insensitive_suffix(original_path, b".d.ts") {
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!(
                            "Ignoring substitution {} because it ends in \".d.ts\"",
                            quote(original_path),
                        ));
                    }
                    continue;
                }

                // Load the original path relative to the "baseUrl" from tsconfig.json
                let mut absolute_original_path = original_path;
                let joined;
                if !self.fs.is_abs(original_path) {
                    joined = self.fs.join(&[abs_base_url, original_path]);
                    absolute_original_path = &joined;
                }
                if let Some(result) = self.load_as_file_or_directory(absolute_original_path) {
                    return Some(result);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ts_config_wildcard_overlap() {
        let fs = fs::mock_fs(
            [
                ("/tsconfig.json", r#"{"compilerOptions":{"paths":{"ab*bc":["./file*.js"]}}}"#),
                ("/file.js", ""),
                ("/filex.js", ""),
            ],
            fs::MockUnix,
            b"/",
        );
        let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        let resolver = new_resolver(
            config::BuildCall,
            fs,
            log,
            Arc::new(cache::make_cache_set()),
            &mut config::Options::default(),
        );
        let resolve = |path: &[u8]| resolver.resolve(b"/", path, ast::ImportStmt).0.map(|r| r.path_pair.primary.text);
        assert_eq!(resolve(b"abc"), None);
        assert_eq!(resolve(b"abbc").as_deref(), Some(b"/file.js".as_slice()));
        assert_eq!(resolve(b"abxbc").as_deref(), Some(b"/filex.js".as_slice()));
    }

    #[test]
    fn ts_declaration_suffix() {
        for (text, expected) in [
            (b"d.ts".as_slice(), false),
            (b".d.ts", true),
            (b"x.D.TS", true),
            (b"\xff.d.ts", true),
            (b"\xffd.ts", false),
            (b".d.tsx", false),
        ] {
            assert_eq!(has_case_insensitive_suffix(text, b".d.ts"), expected);
        }
    }
}
