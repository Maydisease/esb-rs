//! Directory cache and tsconfig inheritance from internal/resolver/resolver.go.

use super::*;

impl Query<'_, '_> {
    pub(super) fn ts_config_for_dir<'a>(&'a self, dir_info: &'a DirInfo) -> Option<&'a TSConfigJSON> {
        if dir_info.is_inside_node_modules {
            return None;
        }
        if let Some(ts_config_override) = &self.resolver.ts_config_override {
            return Some(ts_config_override);
        }
        dir_info.enclosing_ts_config_json.as_deref()
    }

    pub(super) fn dir_info_cached(&self, path: &[u8]) -> Option<Arc<DirInfo>> {
        // First, check the cache
        let cached = self.state.borrow().dir_cache.get(path).cloned();

        // Cache hit: stop now
        let cached = match cached {
            Some(cached) => cached,
            None => {
                // Update the cache to indicate failure. Even if the read failed, we don't
                // want to retry again later. The directory is inaccessible so trying again
                // is wasted. Doing this before calling "dirInfoUncached" prevents stack
                // overflow in case this directory is recursively encountered again.
                self.state.borrow_mut().dir_cache.insert(path.to_vec(), None);

                // Cache miss: read the info
                let cached = self.dir_info_uncached(path);

                // Only update the cache again on success
                if let Some(info) = &cached {
                    *self.state.borrow_mut().dir_cache.get_mut(path).unwrap() = Some(info.clone());
                }
                cached
            }
        };

        if let Some(logs) = self.debug_logs {
            if let Some(dir) = &cached {
                let count = dir.entries.peek_entry_count();
                let entries = if count == 1 { "entry" } else { "entries" };
                logs.add_note(format!("Read {count} {entries} for directory {}", quote(path)));
            } else {
                logs.add_note(format!("Failed to read directory {}", quote(path)));
            }
        }
        cached
    }
}

#[derive(Debug)]
pub(super) enum ParseError {
    ImportCycle,
    AlreadyLogged,
    Read(fs::Error),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ImportCycle => f.write_str("(import cycle)"),
            Self::AlreadyLogged => f.write_str("(error already logged)"),
            Self::Read(err) => err.fmt(f),
        }
    }
}

impl Query<'_, '_> {
    // This may return "parseErrorAlreadyLogged" in which case there was a syntax
    // error, but it's already been reported. No further errors should be logged.
    //
    // Nested calls may also return "parseErrorImportCycle". In that case the
    // caller is responsible for logging an appropriate error message.
    pub(super) fn parse_ts_config(
        &self,
        file: &[u8],
        mut visited: Option<&mut HashMap<Vec<u8>, bool>>,
        config_dir: &[u8],
    ) -> Result<TSConfigJSON, ParseError> {
        // Resolve any symlinks first before parsing the file
        let real = if self.options.preserve_symlinks { None } else { self.fs.eval_symlinks(file) };
        let file = real.as_deref().unwrap_or(file);

        // Don't infinite loop if a series of "extends" links forms a cycle
        if visited.as_ref().is_some_and(|map| map.get(file) == Some(&true)) {
            return Err(ParseError::ImportCycle);
        }

        let contents = self.caches.fs_cache.read_file(self.fs, file).map_err(|err| {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("Failed to read file {}: {}", quote(file), err.original_error));
            }
            ParseError::Read(err.canonical_error)
        })?;
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("The file {} exists", quote(file)));
        }

        let key_path = file_path(file);
        let source =
            Source { pretty_paths: make_pretty_paths(self.fs, &key_path), key_path, contents, ..Default::default() };
        if let Some(visited) = visited.as_mut() {
            // This is only non-nil for "build" API calls. This is nil for "transform"
            // API calls, which tells us to not process "extends" fields.
            visited.insert(file.to_vec(), true);
        }
        let result = self.parse_ts_config_from_source(&source, visited.as_deref_mut(), config_dir);
        if let Some(visited) = visited {
            // Reset this to back false in case something uses TypeScript 5.0's multiple
            // inheritance feature for "tsconfig.json" files. It should be valid to visit
            // the same base "tsconfig.json" file multiple times from different multiple
            // inheritance subtrees.
            *visited.get_mut(file).unwrap() = false;
        }
        result
    }

    pub(super) fn parse_ts_config_from_source(
        &self,
        source: &Source,
        mut visited: Option<&mut HashMap<Vec<u8>, bool>>,
        config_dir: &[u8],
    ) -> Result<TSConfigJSON, ParseError> {
        let mut tracker = logger::make_line_column_tracker(Some(source));
        let file_dir = self.fs.dir(&source.key_path.text);
        let is_extends = visited.as_ref().is_some_and(|map| map.len() > 1);

        let mut parse_extends = |extends: &[u8], extends_range: Range| {
            // If this is nil, then we're in a "transform" API call. In that case we
            // deliberately skip processing "extends" fields. This is because the
            // "transform" API is supposed to be without a file system.
            let visited = visited.as_deref_mut()?;

            // Note: This doesn't use the normal node module resolution algorithm
            // both because it's different (e.g. we don't want to match a directory)
            // and because it would deadlock since we're currently in the middle of
            // populating the directory info cache.

            let mut maybe_finish_our_search =
                |base: Result<TSConfigJSON, ParseError>, extends_file: &[u8], extends: &[u8]| {
                    match base {
                        Ok(base) => return Some(Some(base)),
                        // Return false to indicate that we should continue searching
                        Err(ParseError::Read(fs::ENOENT)) => return None,
                        Err(ParseError::ImportCycle) => self.log.add_id(
                            logger::MSG_ID_TS_CONFIG_JSON_CYCLE,
                            logger::Warning,
                            Some(&mut tracker),
                            extends_range,
                            format!("Base config file {} forms cycle", quote(extends)),
                        ),
                        Err(ParseError::Read(err)) => self.log.add_error(
                            Some(&mut tracker),
                            extends_range,
                            format!("Cannot read file {}: {err}", self.quote_file_path(extends_file)),
                        ),
                        Err(ParseError::AlreadyLogged) => (),
                    }
                    Some(None)
                };

            let mut extends = extends.to_vec();
            'pnp_error: {
                // Check for a Yarn PnP manifest and use that to rewrite the path
                if is_package_path(&extends) {
                    let mut pnp_data = self.state.borrow().pnp_manifest.clone();

                    // If we haven't loaded the Yarn PnP manifest yet, try to find one
                    if pnp_data.is_none() {
                        let mut current = file_dir.clone();
                        'find_pnp: loop {
                            if fs::parse_yarn_pnp_virtual_path(&current).is_none() {
                                for name in [b".pnp.data.json" as &[u8], b".pnp.cjs", b".pnp.js"] {
                                    let abs_path = self.fs.join(&[&current, name]);
                                    let extracted = if name == b".pnp.data.json" {
                                        self.extract_yarn_pnp_data_from_json(
                                            &abs_path,
                                            PnpIgnoreErrorsAboutMissingFiles,
                                        )
                                    } else {
                                        self.try_to_extract_yarn_pnp_data_from_js(
                                            &abs_path,
                                            PnpIgnoreErrorsAboutMissingFiles,
                                        )
                                    };
                                    if let Some((json, source)) = extracted {
                                        if !matches!(json.get().data, js_ast::E::EMissing(_)) {
                                            pnp_data = Some(Arc::new(compile_yarn_pnp_data(
                                                &abs_path,
                                                &current,
                                                json.get(),
                                                &source,
                                            )));
                                            break 'find_pnp;
                                        }
                                    }
                                }
                            }

                            // Go to the parent directory, stopping at the file system root
                            let next = self.fs.dir(&current);
                            if current == next {
                                break;
                            }
                            current = next;
                        }
                    }

                    if let Some(pnp_data) = pnp_data {
                        let result = self.resolve_to_unqualified(&extends, &file_dir, &pnp_data);
                        if result.status == PnpErrorGeneric {
                            if let Some(logs) = self.debug_logs {
                                logs.add_note("The Yarn PnP path resolution algorithm returned an error");
                            }
                            break 'pnp_error;
                        } else if result.status == PnpSuccess {
                            // If Yarn PnP path resolution succeeded, run a custom abbreviated
                            // version of node's module resolution algorithm. The Yarn PnP
                            // specification says to use node's module resolution algorithm verbatim
                            // but that isn't what Yarn actually does. See this for more info:
                            // https://github.com/evanw/esbuild/issues/2473#issuecomment-1216774461
                            if let Ok(entries) = self.fs.read_directory(&result.pkg_dir_path) {
                                if entries
                                    .get(b"package.json")
                                    .0
                                    .is_some_and(|entry| entry.kind(self.fs) == fs::FileEntry)
                                {
                                    // Check the "exports" map
                                    if let Some(pkg) = self
                                        .parse_package_json(&result.pkg_dir_path)
                                        .filter(|pkg| pkg.exports_map.is_some())
                                    {
                                        if let Some((absolute, _)) = self.esm_resolve_algorithm(
                                            FinalizeImportsExportsKind::YarnPnPTSConfigExtends,
                                            &result.pkg_ident,
                                            &[b"." as &[u8], &result.pkg_subpath].concat(),
                                            &pkg,
                                            &result.pkg_dir_path,
                                            &source.key_path.text,
                                        ) {
                                            let base =
                                                self.parse_ts_config(&absolute.primary.text, Some(visited), config_dir);
                                            if let Some(result) =
                                                maybe_finish_our_search(base, &absolute.primary.text, &extends)
                                            {
                                                return result;
                                            }
                                        }
                                        break 'pnp_error;
                                    }
                                }
                            }

                            // Continue with the module resolution algorithm from node.js
                            extends = self.fs.join(&[&result.pkg_dir_path, &result.pkg_subpath]);
                        }
                    }
                }

                if is_package_path(&extends) && !self.fs.is_abs(&extends) {
                    let (esm_package_name, esm_package_subpath, esm_ok) = esm_parse_package_name(&extends);
                    if let Some(logs) = self.debug_logs.filter(|_| esm_ok) {
                        logs.add_note(format!(
                            "Parsed tsconfig package name {} and package subpath {}",
                            quote(&esm_package_name),
                            quote(&esm_package_subpath)
                        ));
                    }

                    // If this is still a package path, try to resolve it to a "node_modules" directory
                    let mut current = file_dir.clone();
                    // Note: Go's defer keeps the indentation until the callback returns, including retries.
                    let mut indents = Vec::new();
                    loop {
                        // Skip "node_modules" folders
                        if self.fs.base(&current) != b"node_modules" {
                            let mut join = self.fs.join(&[&current, b"node_modules", &extends]);

                            // Check to see if "package.json" exists
                            let pkg_dir = self.fs.join(&[&current, b"node_modules", &esm_package_name]);
                            let pj_file = self.fs.join(&[&pkg_dir, b"package.json"]);
                            match self.fs.read_file(&pj_file) {
                                Ok(_) => {
                                    if let Some(pkg) = self.parse_package_json(&pkg_dir) {
                                        // Try checking the "tsconfig" field of "package.json". The ability to use "extends" like this was added in TypeScript 3.2:
                                        // https://www.typescriptlang.org/docs/handbook/release-notes/typescript-3-2.html#tsconfigjson-inheritance-via-nodejs-packages
                                        if !pkg.tsconfig.is_empty() {
                                            join = pkg.tsconfig;
                                            if !self.fs.is_abs(&join) {
                                                join = self.fs.join(&[&pkg_dir, &join]);
                                            }
                                        }

                                        // Try checking the "exports" map. The ability to use "extends" like this was added in TypeScript 5.0:
                                        // https://devblogs.microsoft.com/typescript/announcing-typescript-5-0/
                                        if let Some(exports) = &pkg.exports_map {
                                            if let Some(logs) = self.debug_logs {
                                                logs.add_note(format!(
                                                    "Looking for {} in \"exports\" map in {}",
                                                    quote(&esm_package_subpath),
                                                    quote(&pkg.source.key_path.text)
                                                ));
                                                indents.push(logs.indent());
                                            }

                                            // Note: TypeScript appears to always treat this as a "require" import
                                            let conditions = &self.resolver.esm_conditions_require;
                                            let (resolved, status, debug) = self.esm_package_exports_resolve(
                                                b"/",
                                                &esm_package_subpath,
                                                &exports.root,
                                                conditions,
                                            );
                                            let (resolved, status, _) =
                                                self.esm_handle_post_conditions(resolved, status, debug);

                                            // This is a very abbreviated version of our ESM resolution
                                            if matches!(status, PjStatusExact | PjStatusExactEndsWithStar) {
                                                let file_to_check = self.fs.join(&[&pkg_dir, &resolved]);
                                                let base =
                                                    self.parse_ts_config(&file_to_check, Some(visited), config_dir);
                                                if let Some(result) =
                                                    maybe_finish_our_search(base, &file_to_check, &extends)
                                                {
                                                    return result;
                                                }
                                            }
                                        }
                                    }
                                }
                                Err(err) => {
                                    if let Some(logs) = self.debug_logs {
                                        logs.add_note(format!(
                                            "Failed to read file {}: {}",
                                            quote(&pj_file),
                                            err.original_error
                                        ));
                                    }
                                }
                            }

                            let files_to_check = [
                                self.fs.join(&[&join, b"tsconfig.json"]),
                                join.clone(),
                                [join.as_slice(), b".json"].concat(),
                            ];
                            for file_to_check in files_to_check {
                                let base = self.parse_ts_config(&file_to_check, Some(visited), config_dir);

                                // Explicitly ignore matches if they are directories instead of files
                                if base.as_ref().is_err_and(|err| !matches!(err, ParseError::Read(fs::ENOENT))) {
                                    if let Ok(entries) = self.fs.read_directory(&self.fs.dir(&file_to_check)) {
                                        if entries
                                            .get(&self.fs.base(&file_to_check))
                                            .0
                                            .is_some_and(|entry| entry.kind(self.fs) == fs::DirEntry)
                                        {
                                            continue;
                                        }
                                    }
                                }

                                if let Some(result) = maybe_finish_our_search(base, &file_to_check, &extends) {
                                    return result;
                                }
                            }
                        }

                        // Go to the parent directory, stopping at the file system root
                        let next = self.fs.dir(&current);
                        if current == next {
                            break;
                        }
                        current = next;
                    }
                } else {
                    let mut extends_file = extends.clone();

                    // The TypeScript compiler has a strange behavior that seems like a bug
                    // where "." and ".." behave differently than other forms such as "./."
                    // or "../." and are interpreted as having an implicit "tsconfig.json"
                    // suffix.
                    //
                    // I believe their bug is caused by some parts of their code checking for
                    // relative paths using the literal "./" and "../" prefixes (requiring
                    // the slash) and other parts checking using the regular expression
                    // /^\.\.?($|[\\/])/ (with the slash optional).
                    //
                    // In any case, people are now relying on this behavior. One example is
                    // this: https://github.com/esbuild-kit/tsx/pull/158. So we replicate this
                    // bug in esbuild as well.
                    if extends_file == b"." || extends_file == b".." {
                        extends_file.extend_from_slice(b"/tsconfig.json");
                    }

                    // If this is a regular path, search relative to the enclosing directory
                    if !self.fs.is_abs(&extends_file) {
                        extends_file = self.fs.join(&[&file_dir, &extends_file]);
                    }
                    let mut base = self.parse_ts_config(&extends_file, Some(visited), config_dir);

                    // TypeScript's handling of "extends" has some specific edge cases. We
                    // must only try adding ".json" if it's not already present, which is
                    // unlike how node path resolution works. We also need to explicitly
                    // ignore matches if they are directories instead of files. Some users
                    // name directories the same name as their config files.
                    if base.is_err() && !extends_file.ends_with(b".json") {
                        if let Ok(entries) = self.fs.read_directory(&self.fs.dir(&extends_file)) {
                            let mut extends_base = self.fs.base(&extends_file);
                            if entries.get(&extends_base).0.is_none_or(|entry| entry.kind(self.fs) != fs::FileEntry) {
                                extends_base.extend_from_slice(b".json");
                                if entries
                                    .get(&extends_base)
                                    .0
                                    .is_some_and(|entry| entry.kind(self.fs) == fs::FileEntry)
                                {
                                    base = self.parse_ts_config(
                                        &[extends_file.as_slice(), b".json"].concat(),
                                        Some(visited),
                                        config_dir,
                                    );
                                }
                            }
                        }
                    }

                    if let Some(result) = maybe_finish_our_search(base, &extends_file, &extends) {
                        return result;
                    }
                }
            }

            // Suppress warnings about missing base config files inside "node_modules"
            if !helpers::is_inside_node_modules(&source.key_path.text) {
                let notes = self.debug_logs.map(|logs| logs.notes.borrow().clone()).unwrap_or_default();
                self.log.add_id_with_notes(
                    logger::MSG_ID_TS_CONFIG_JSON_MISSING,
                    logger::Warning,
                    Some(&mut tracker),
                    extends_range,
                    format!("Cannot find base config file {}", quote(&extends)),
                    notes,
                );
            }

            None
        };

        let mut result = parse_ts_config_json(
            self.log,
            source,
            &self.caches.json_cache,
            self.fs,
            &file_dir,
            config_dir,
            Some(&mut parse_extends),
        )
        .ok_or(ParseError::AlreadyLogged)?;

        // Now that we have parsed the entire "tsconfig.json" file, filter out any
        // paths that are invalid due to being a package-style path without a base
        // URL specified. This must be done here instead of when we're parsing the
        // original file because TypeScript allows one "tsconfig.json" file to
        // specify "baseUrl" and inherit a "paths" from another file via "extends".
        if !is_extends && result.base_url.is_none() {
            if let Some(paths) = &mut result.paths {
                let mut tracker = None;
                for list in paths.map.values_mut() {
                    list.retain(|path| {
                        is_valid_ts_config_path_no_base_url_pattern(
                            &path.text,
                            self.log,
                            &paths.source,
                            &mut tracker,
                            path.loc,
                        )
                    });
                }
            }
        }
        Ok(result)
    }

    fn dir_info_uncached(&self, path: &[u8]) -> Option<Arc<DirInfo>> {
        // Get the info for the parent directory
        let parent_dir = self.fs.dir(path);
        let parent = if parent_dir != path {
            // Stop now if the parent directory doesn't exist
            Some(self.dir_info_cached(&parent_dir)?)
        } else {
            None
        };

        // List the directories
        let entries = directory_entries(self, path, self.fs.read_directory(path))?;
        let mut info = DirInfo { abs_path: path.to_vec(), parent, entries, ..Default::default() };

        // A "node_modules" directory isn't allowed to directly contain another "node_modules" directory
        let base = self.fs.base(path);
        if base == b"node_modules" {
            info.is_node_modules = true;
            info.is_inside_node_modules = true;
        } else if let Some(entry) = info.entries.get(b"node_modules").0 {
            info.has_node_modules = entry.kind(self.fs) == fs::DirEntry;
        }

        // Propagate the browser scope into child directories
        if let Some(parent) = &info.parent {
            info.enclosing_package_json = parent.enclosing_package_json.clone();
            // Note: The parent's own browser scope is represented implicitly to avoid an Arc cycle.
            info.enclosing_browser_scope = if parent.package_json.as_ref().is_some_and(|pkg| pkg.browser_map.is_some())
            {
                Some(parent.clone())
            } else {
                parent.enclosing_browser_scope.clone()
            };
            info.enclosing_ts_config_json = parent.enclosing_ts_config_json.clone();
            if parent.is_inside_node_modules {
                info.is_inside_node_modules = true;
            }

            // Make sure "absRealPath" is the real path of the directory (resolving any symlinks)
            if !self.options.preserve_symlinks {
                if let Some(entry) = parent.entries.get(&base).0 {
                    let symlink = entry.symlink(self.fs);
                    if !symlink.is_empty() {
                        info.abs_real_path = symlink.to_vec();
                    } else if !parent.abs_real_path.is_empty() {
                        info.abs_real_path = self.fs.join(&[&parent.abs_real_path, &base]);
                    }
                    if let Some(logs) = self.debug_logs.filter(|_| !info.abs_real_path.is_empty()) {
                        logs.add_note(format!("Resolved symlink {} to {}", quote(path), quote(&info.abs_real_path)));
                    }
                }
            }
        }

        // Record if this directory has a package.json file
        let is_file = |name: &[u8]| info.entries.get(name).0.is_some_and(|entry| entry.kind(self.fs) == fs::FileEntry);
        if is_file(b"package.json") {
            info.package_json = self.parse_package_json(path).map(Arc::new);

            // Propagate this "package.json" file into child directories
            if let Some(pkg) = &info.package_json {
                info.enclosing_package_json = info.package_json.clone();
                if pkg.browser_map.is_some() {
                    // Note: enclosing_browser_scope() returns this directory instead of a cyclic pointer.
                    info.enclosing_browser_scope = None;
                }
            }
        }

        // Record if this directory has a tsconfig.json or jsconfig.json file
        if self.resolver.ts_config_override.is_none() {
            let mut ts_config_path = Vec::new();
            if is_file(b"tsconfig.json") {
                ts_config_path = self.fs.join(&[path, b"tsconfig.json"]);
            } else if is_file(b"jsconfig.json") {
                ts_config_path = self.fs.join(&[path, b"jsconfig.json"]);
            }

            // Except don't do this if we're inside a "node_modules" directory. Package
            // authors often publish their "tsconfig.json" files to npm because of
            // npm's default-include publishing model and because these authors
            // probably don't know about ".npmignore" files.
            //
            // People trying to use these packages with esbuild have historically
            // complained that esbuild is respecting "tsconfig.json" in these cases.
            // The assumption is that the package author published these files by
            // accident.
            //
            // Ignoring "tsconfig.json" files inside "node_modules" directories breaks
            // the use case of publishing TypeScript code and having it be transpiled
            // for you, but that's the uncommon case and likely doesn't work with
            // many other tools anyway. So now these files are ignored.
            if !ts_config_path.is_empty() && !info.is_inside_node_modules {
                let parsed =
                    self.parse_ts_config(&ts_config_path, Some(&mut HashMap::new()), &self.fs.dir(&ts_config_path));
                info.enclosing_ts_config_json = match parsed {
                    Ok(ts_config) => Some(Arc::new(ts_config)),
                    Err(err) => {
                        match err {
                            ParseError::Read(fs::ENOENT) => self.log.add_error(
                                None,
                                Range::default(),
                                format!("Cannot find tsconfig file {}", self.quote_file_path(&ts_config_path)),
                            ),
                            ParseError::AlreadyLogged => (),
                            _ => self.log.add_id(
                                logger::MSG_ID_TS_CONFIG_JSON_MISSING,
                                logger::Debug,
                                None,
                                Range::default(),
                                format!("Cannot read file {}: {err}", self.quote_file_path(&ts_config_path)),
                            ),
                        }
                        None
                    }
                };
            }
        }

        // Record if this directory has a Yarn PnP manifest. This must not be done
        // for Yarn virtual paths because that will result in duplicate copies of
        // the same manifest which will result in multiple copies of the same virtual
        // directory in the same path, which we don't handle (and which also doesn't
        // match Yarn's behavior).
        //
        // For example, imagine a project with a manifest here:
        //
        //   /project/.pnp.cjs
        //
        // and a source file with an import of "bar" here:
        //
        //   /project/.yarn/__virtual__/pkg/1/foo.js
        //
        // If we didn't ignore Yarn PnP manifests in virtual folders, then we would
        // pick up on the one here:
        //
        //   /project/.yarn/__virtual__/pkg/1/.pnp.cjs
        //
        // which means we would potentially resolve the import to something like this:
        //
        //   /project/.yarn/__virtual__/pkg/1/.yarn/__virtual__/pkg/1/bar
        //
        if self.state.borrow().pnp_manifest.is_none() && fs::parse_yarn_pnp_virtual_path(path).is_none() {
            for name in [b".pnp.data.json" as &[u8], b".pnp.cjs", b".pnp.js"] {
                if is_file(name) {
                    info.pnp_manifest_abs_path = self.fs.join(&[path, name]);
                    break;
                }
            }
        }

        Some(Arc::new(info))
    }
}

// Note: Keep the error handling separate so it can be tested without relying on OS permissions.
fn directory_entries(
    query: &ResolverQuery<'_, '_>,
    path: &[u8],
    read: Result<fs::DirEntries, fs::ReadError>,
) -> Option<fs::DirEntries> {
    let err = match read {
        Ok(entries) => return Some(entries),
        Err(err) => err,
    };
    if let Some(logs) = query.debug_logs {
        logs.add_note(format!("Failed to read directory {}: {}", quote(path), err.original_error));
    }
    // Note: These are syscall.EACCES and syscall.EPERM on Unix. On Windows
    // those two Go constants are synthetic and aren't returned by the OS.
    if cfg!(unix) && matches!(err.canonical_error, fs::Error::Errno(fs::Errno(13 | 1))) {
        // Just pretend this directory is empty if we can't access it. This is the
        // case on Unix for directories that only have the execute permission bit
        // set. It means we will just pass through the empty directory and
        // continue to check the directories above it, which is now node behaves.
        return Some(fs::make_empty_dir_entries(path));
    }

    // Ignore "ENOTDIR" here so that calling "ReadDirectory" on a file behaves
    // as if there is nothing there at all instead of causing an error due to
    // the directory actually being a file. This is a workaround for situations
    // where people try to import from a path containing a file as a parent
    // directory. The "pnpm" package manager generates a faulty "NODE_PATH"
    // list which contains such paths and treating them as missing means we just
    // ignore them during path resolution.
    if !matches!(err.canonical_error, fs::ENOENT | fs::ENOTDIR) {
        query.log.add_error(
            None,
            Range::default(),
            format!("Cannot read directory {}: {}", query.quote_file_path(path), err.canonical_error),
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_read_errors() {
        let fs = fs::mock_fs(Vec::<(Vec<u8>, Vec<u8>)>::new(), fs::MockUnix, b"/");
        let caches = cache::make_cache_set();
        let options = config::Options { log_path_style: logger::AbsPath, ..Default::default() };
        let log = logger::new_defer_log(logger::DeferLogAll, Default::default());
        let logs = DebugLogs::default();
        let query =
            ResolverQuery { fs: fs.as_ref(), log: &log, caches: &caches, options: &options, debug_logs: Some(&logs) };
        let read = |canonical_error| {
            let original_error = fs::Error::Other(b"original error".to_vec());
            directory_entries(&query, b"/project", Err(fs::ReadError { canonical_error, original_error }))
        };
        #[cfg(unix)]
        for code in [1, 13] {
            assert_eq!(read(fs::Error::Errno(fs::Errno(code))).unwrap().peek_entry_count(), 0);
        }
        assert!(read(fs::ENOENT).is_none());
        assert!(read(fs::ENOTDIR).is_none());
        assert!(read(fs::Error::Other(b"read error".to_vec())).is_none());
        let msgs = log.done();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].data.text, "Cannot read directory \"/project\": read error");
        assert_eq!(
            logs.notes(),
            vec!["Failed to read directory \"/project\": original error"; if cfg!(unix) { 5 } else { 3 }]
        );
    }
}
