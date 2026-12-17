//! Package resolution and diagnostics from "internal/resolver/resolver.go".

use super::*;
use go_std::path;
use std::collections::HashMap;

impl Query<'_, '_> {
    fn load_package_imports(&self, import_path: &[u8], dir_info_package_json: &DirInfo) -> PackageResult {
        let package_json = dir_info_package_json.package_json.as_ref()?;
        let imports_map = package_json.imports_map.as_ref()?;

        let _indent = self.debug_logs.map(|logs| {
            logs.add_note(format!(
                "Looking for {} in \"imports\" map in {}",
                quote(import_path),
                quote(&package_json.source.key_path.text)
            ));
            logs.indent()
        });

        // Filter out invalid module specifiers now where we have more information for
        // a better error message instead of later when we're inside the algorithm.
        if import_path == b"#" {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("The path {} must not equal \"#\".", quote(import_path)));
            }
            let mut tracker = logger::make_line_column_tracker(Some(&package_json.source));
            self.debug_meta.borrow_mut().notes.push(tracker.msg_data(
                imports_map.root.first_token,
                format!(
                    "This \"imports\" map was ignored because the module specifier {} is invalid:",
                    quote(import_path)
                ),
            ));
            return None;
        }

        // The condition set is determined by the kind of import
        let conditions = match self.kind {
            ast::ImportStmt | ast::ImportDynamic => &self.resolver.esm_conditions_import,
            ast::ImportRequire | ast::ImportRequireResolve => &self.resolver.esm_conditions_require,
            _ => &self.resolver.esm_conditions_default,
        };

        let (resolved_path, status, debug) =
            self.esm_package_imports_resolve(import_path, &imports_map.root, conditions);
        let (resolved_path, status, debug) = self.esm_handle_post_conditions(resolved_path, status, debug);

        if status == PjStatusPackageResolve {
            if let Some((path_pair, side_effects)) = self.check_for_built_in_node_modules(&resolved_path) {
                return Some((path_pair, None, side_effects));
            }

            // The import path was remapped via "imports" to another import path
            // that now needs to be resolved too. Set "forbidImports" to true
            // so we don't try to resolve "imports" again and end up in a loop.
            let result = self.load_node_modules(&resolved_path, dir_info_package_json, true);
            if result.is_none() {
                let mut tracker = logger::make_line_column_tracker(Some(&package_json.source));
                self.debug_meta.borrow_mut().notes.insert(
                    0,
                    tracker.msg_data(
                        debug.token,
                        format!("The remapped path {} could not be resolved:", quote(&resolved_path)),
                    ),
                );
            }
            return result;
        }

        let (absolute, diff_case) = self.finalize_imports_exports_result(
            FinalizeImportsExportsKind::Normal,
            &dir_info_package_json.abs_path,
            conditions,
            imports_map,
            package_json,
            resolved_path,
            status,
            debug,
            b"",
            b"",
            b"",
        )?;
        Some((absolute, diff_case, None))
    }

    pub(super) fn esm_resolve_algorithm(
        &self,
        kind: FinalizeImportsExportsKind,
        esm_package_name: &[u8],
        esm_package_subpath: &[u8],
        package_json: &PackageJSON,
        abs_pkg_path: &[u8],
        abs_path: &[u8],
    ) -> FileResult {
        let _indent = self.debug_logs.map(|logs| {
            logs.add_note(format!(
                "Looking for {} in \"exports\" map in {}",
                quote(esm_package_subpath),
                quote(&package_json.source.key_path.text)
            ));
            logs.indent()
        });

        // The condition set is determined by the kind of import
        let conditions = match self.kind {
            ast::ImportStmt | ast::ImportDynamic => &self.resolver.esm_conditions_import,
            ast::ImportRequire | ast::ImportRequireResolve => &self.resolver.esm_conditions_require,
            // Treat entry points as imports instead of requires for consistency with
            // Webpack and Rollup. More information:
            //
            // * https://github.com/evanw/esbuild/issues/1956
            // * https://github.com/nodejs/node/issues/41686
            // * https://github.com/evanw/entry-point-resolve-test
            //
            ast::ImportEntryPoint => &self.resolver.esm_conditions_import,
            _ => &self.resolver.esm_conditions_default,
        };

        // Resolve against the path "/", then join it with the absolute
        // directory path. This is done because ESM package resolution uses
        // URLs while our path resolution uses file system paths. We don't
        // want problems due to Windows paths, which are very unlike URL
        // paths. We also want to avoid any "%" characters in the absolute
        // directory path accidentally being interpreted as URL escapes.
        let exports_map = package_json.exports_map.as_ref()?;
        let (resolved_path, status, debug) =
            self.esm_package_exports_resolve(b"/", esm_package_subpath, &exports_map.root, conditions);
        let (resolved_path, status, debug) = self.esm_handle_post_conditions(resolved_path, status, debug);
        self.finalize_imports_exports_result(
            kind,
            abs_pkg_path,
            conditions,
            exports_map,
            package_json,
            resolved_path,
            status,
            debug,
            esm_package_name,
            esm_package_subpath,
            abs_path,
        )
    }

    pub(super) fn load_node_modules(
        &self,
        import_path: &[u8],
        mut dir_info: &DirInfo,
        forbid_imports: bool,
    ) -> PackageResult {
        let _indent = self.debug_logs.map(|logs| {
            logs.add_note(format!(
                "Searching for {} in \"node_modules\" directories starting from {}",
                quote(import_path),
                quote(&dir_info.abs_path)
            ));
            logs.indent()
        });

        // First, check path overrides from the nearest enclosing TypeScript "tsconfig.json" file
        if let Some(ts_config_json) = self.ts_config_for_dir(dir_info) {
            // Try path substitutions first
            if ts_config_json.paths.is_some() {
                if let Some((absolute, diff_case)) = self.match_ts_config_paths(ts_config_json, import_path) {
                    return Some((absolute, diff_case, None));
                }
            }

            // Try looking up the path relative to the base URL
            if let Some(base_url) = &ts_config_json.base_url {
                let base_path = self.fs.join(&[base_url, import_path]);
                if let Some((absolute, diff_case)) = self.load_as_file_or_directory(&base_path) {
                    return Some((absolute, diff_case, None));
                }
            }
        }

        // Find the parent directory with the "package.json" file
        let mut dir_info_package_json = Some(dir_info);
        while let Some(info) = dir_info_package_json {
            if info.package_json.is_some() {
                break;
            }
            dir_info_package_json = info.parent.as_deref();
        }

        // Check for subpath imports: https://nodejs.org/api/packages.html#subpath-imports
        if let Some(info) = dir_info_package_json {
            if import_path.starts_with(b"#") && !forbid_imports && info.package_json.as_ref()?.imports_map.is_some() {
                return self.load_package_imports(import_path, info);
            }
        }

        // "import 'pkg'" when all packages are external (vs. "import './pkg'")
        if self.options.external_packages && is_package_path(import_path) {
            if let Some(logs) = self.debug_logs {
                logs.add_note("Marking this path as external because it's a package path");
            }
            return Some((
                PathPair {
                    primary: Path { text: import_path.to_vec(), ..Default::default() },
                    is_external: true,
                    ..Default::default()
                },
                None,
                None,
            ));
        }

        // If Yarn PnP is active, use it to find the package
        // Note: Don't hold the cache borrow across recursive resolution.
        let manifest = self.state.borrow().pnp_manifest.clone();
        if let Some(manifest) = manifest {
            let result = self.resolve_to_unqualified(import_path, &dir_info.abs_path, &manifest);
            if result.status.is_error() {
                if let Some(logs) = self.debug_logs {
                    logs.add_note("The Yarn PnP path resolution algorithm returned an error");
                }

                // Try to provide more information about this error if it's available
                // Note: The tracker caches its last position, so use a local copy to keep the manifest immutable.
                let mut tracker = manifest.tracker.clone();
                match result.status {
                    PnpErrorDependencyNotFound => {
                        self.debug_meta.borrow_mut().notes = vec![tracker.msg_data(result.error_range,
                            format!("The Yarn Plug'n'Play manifest forbids importing {} here because it's not listed as a dependency of this package:", quote(&result.error_ident)))];
                    }
                    PnpErrorUnfulfilledPeerDependency => {
                        self.debug_meta.borrow_mut().notes = vec![tracker.msg_data(result.error_range,
                            format!("The Yarn Plug'n'Play manifest says this package has a peer dependency on {0}, but the package {0} has not been installed:", quote(&result.error_ident)))];
                    }
                    _ => {}
                }
                return None;
            } else if result.status == PnpSuccess {
                let abs_path = self.fs.join(&[&result.pkg_dir_path, &result.pkg_subpath]);

                // If Yarn PnP path resolution succeeded, run a custom abbreviated
                // version of node's module resolution algorithm. The Yarn PnP
                // specification says to use node's module resolution algorithm verbatim
                // but that isn't what Yarn actually does. See this for more info:
                // https://github.com/evanw/esbuild/issues/2473#issuecomment-1216774461
                if let Some(pkg_dir_info) = self.dir_info_cached(&result.pkg_dir_path) {
                    // Check the "exports" map
                    if let Some(package_json) = pkg_dir_info.package_json.as_ref().filter(|p| p.exports_map.is_some()) {
                        let (absolute, diff_case) = self.esm_resolve_algorithm(
                            FinalizeImportsExportsKind::Normal,
                            &result.pkg_ident,
                            &[b".".as_slice(), &result.pkg_subpath].concat(),
                            package_json,
                            &pkg_dir_info.abs_path,
                            &abs_path,
                        )?;
                        return Some((absolute, diff_case, None));
                    }

                    // Check the "browser" map
                    if let Some(remapped) = self.check_browser_map(&pkg_dir_info, &abs_path, AbsolutePathKind) {
                        let Some(remapped) = remapped else {
                            let primary = Path { flags: logger::PATH_DISABLED, ..file_path(&abs_path) };
                            return Some((PathPair { primary, ..Default::default() }, None, None));
                        };
                        if let Some(result) =
                            self.resolve_without_remapping(pkg_dir_info.enclosing_browser_scope()?, remapped)
                        {
                            return Some(result);
                        }
                    }

                    if let Some((absolute, diff_case)) = self.load_as_file_or_directory(&abs_path) {
                        return Some((absolute, diff_case, None));
                    }
                }
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Failed to resolve {} to a file", quote(&abs_path)));
                }
                return None;
            }
        }

        // Try to parse the package name using node's ESM-specific rules
        let (esm_package_name, esm_package_subpath, esm_ok) = esm_parse_package_name(import_path);
        if let Some(logs) = self.debug_logs.filter(|_| esm_ok) {
            logs.add_note(format!(
                "Parsed package name {} and package subpath {}",
                quote(&esm_package_name),
                quote(&esm_package_subpath)
            ));
        }

        // Check for self-references
        if let Some(info) = dir_info_package_json {
            let package_json = info.package_json.as_ref()?;
            if package_json.name == esm_package_name && package_json.exports_map.is_some() {
                let (absolute, diff_case) = self.esm_resolve_algorithm(
                    FinalizeImportsExportsKind::Normal,
                    &esm_package_name,
                    &esm_package_subpath,
                    package_json,
                    &info.abs_path,
                    &self.fs.join(&[&info.abs_path, &esm_package_subpath]),
                )?;
                return Some((absolute, diff_case, None));
            }
        }

        // Common package resolution logic shared between "node_modules" and "NODE_PATHS"
        // Note: Some(None) means the exports map rejected the path. Stop searching.
        let try_to_resolve_package = |abs_dir: &[u8]| -> Option<PackageResult> {
            let abs_path = self.fs.join(&[abs_dir, import_path]);
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("Checking for a package in the directory {}", quote(&abs_path)));
            }

            // Try node's new package resolution rules
            if esm_ok {
                let abs_pkg_path = self.fs.join(&[abs_dir, &esm_package_name]);
                if let Some(pkg_dir_info) = self.dir_info_cached(&abs_pkg_path) {
                    // Check the "exports" map
                    if let Some(package_json) = pkg_dir_info.package_json.as_ref().filter(|p| p.exports_map.is_some()) {
                        return Some(
                            self.esm_resolve_algorithm(
                                FinalizeImportsExportsKind::Normal,
                                &esm_package_name,
                                &esm_package_subpath,
                                package_json,
                                &abs_pkg_path,
                                &abs_path,
                            )
                            .map(|(absolute, diff_case)| (absolute, diff_case, None)),
                        );
                    }

                    // Check the "browser" map
                    if let Some(remapped) = self.check_browser_map(&pkg_dir_info, &abs_path, AbsolutePathKind) {
                        let Some(remapped) = remapped else {
                            let primary = Path { flags: logger::PATH_DISABLED, ..file_path(&abs_path) };
                            return Some(Some((PathPair { primary, ..Default::default() }, None, None)));
                        };
                        if let Some(result) =
                            self.resolve_without_remapping(pkg_dir_info.enclosing_browser_scope()?, remapped)
                        {
                            return Some(Some(result));
                        }
                    }
                }
            }

            // Try node's old package resolution rules
            if let Some((absolute, diff_case)) = self.load_as_file_or_directory(&abs_path) {
                return Some(Some((absolute, diff_case, None)));
            }
            None
        };

        // Then check for the package in any enclosing "node_modules" directories
        loop {
            // Skip directories that are themselves called "node_modules", since we
            // don't ever want to search for "node_modules/node_modules"
            if dir_info.has_node_modules {
                if let Some(result) = try_to_resolve_package(&self.fs.join(&[&dir_info.abs_path, b"node_modules"])) {
                    return result;
                }
            }

            // Go to the parent directory, stopping at the file system root
            let Some(parent) = dir_info.parent.as_deref() else {
                break;
            };
            dir_info = parent;
        }

        // Then check the global "NODE_PATH" environment variable. It has been
        // clarified that this step comes last after searching for "node_modules"
        // directories: https://github.com/nodejs/node/issues/38128.
        for abs_dir in &self.options.abs_node_paths {
            if let Some(result) = try_to_resolve_package(abs_dir.as_bytes()) {
                return result;
            }
        }
        None
    }
}

impl Query<'_, '_> {
    pub(super) fn check_for_built_in_node_modules(
        &self,
        mut import_path: &[u8],
    ) -> Option<(PathPair, Option<SideEffectsData>)> {
        // "import fs from 'fs'"
        if self.options.platform == config::PlatformNode && BUILT_IN_NODE_MODULES.binary_search(&import_path).is_ok() {
            if let Some(logs) = self.debug_logs {
                logs.add_note("Marking this path as implicitly external due to it being a node built-in");
            }

            self.flush_debug_logs(FlushMode::Success);
            return Some((
                PathPair {
                    primary: Path { text: import_path.to_vec(), ..Default::default() },
                    is_external: true,
                    ..Default::default()
                },
                Some(SideEffectsData::default()),
            )); // Mark this with "sideEffects: false"
        }

        // "import fs from 'node:fs'"
        // "require('node:fs')"
        if self.options.platform == config::PlatformNode && import_path.starts_with(b"node:") {
            if let Some(logs) = self.debug_logs {
                logs.add_note("Marking this path as implicitly external due to the \"node:\" prefix");
            }

            // If this is a known node built-in module, mark it with "sideEffects: false"
            let without_prefix = &import_path[b"node:".len()..];
            let side_effects =
                BUILT_IN_NODE_MODULES.binary_search(&without_prefix).is_ok().then(SideEffectsData::default);

            // Check whether the path will end up as "import" or "require"
            let convert_import_to_require = !self.options.output_format.keep_esm_import_export_syntax();
            let is_import = !convert_import_to_require && matches!(self.kind, ast::ImportStmt | ast::ImportDynamic);
            let is_require = matches!(self.kind, ast::ImportRequire | ast::ImportRequireResolve)
                || (convert_import_to_require && matches!(self.kind, ast::ImportStmt | ast::ImportDynamic));

            // Check for support with "import"
            if is_import && self.options.unsupported_js_features.has(compat::NODE_COLON_PREFIX_IMPORT) {
                if let Some(logs) = self.debug_logs {
                    logs.add_note("Removing the \"node:\" prefix because the target environment doesn't support it with \"import\" statements");
                }

                // Automatically strip the prefix if it's not supported
                import_path = without_prefix;
            }

            // Check for support with "require"
            if is_require && self.options.unsupported_js_features.has(compat::NODE_COLON_PREFIX_REQUIRE) {
                if let Some(logs) = self.debug_logs {
                    logs.add_note("Removing the \"node:\" prefix because the target environment doesn't support it with \"require\" calls");
                }

                // Automatically strip the prefix if it's not supported
                import_path = without_prefix;
            }

            self.flush_debug_logs(FlushMode::Success);
            return Some((
                PathPair {
                    primary: Path { text: import_path.to_vec(), ..Default::default() },
                    is_external: true,
                    ..Default::default()
                },
                side_effects,
            ));
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FinalizeImportsExportsKind {
    Normal,
    YarnPnPTSConfigExtends,
}

impl Query<'_, '_> {
    #[allow(clippy::too_many_arguments)]
    fn finalize_imports_exports_result(
        &self,
        kind: FinalizeImportsExportsKind,
        abs_dir_path: &[u8],
        conditions: &HashMap<Vec<u8>, bool>,
        import_export_map: &PjMap,
        package_json: &PackageJSON,

        // Resolution results
        mut resolved_path: Vec<u8>,
        mut status: PjStatus,
        debug: PjDebug,

        // Only for exports
        esm_package_name: &[u8],
        esm_package_subpath: &[u8],
        abs_import_path: &[u8],
    ) -> FileResult {
        let mut missing_suffix = String::new();

        if matches!(status, PjStatusExact | PjStatusExactEndsWithStar | PjStatusInexact)
            && resolved_path.starts_with(b"/")
        {
            let mut abs_resolved_path = self.fs.join(&[abs_dir_path, &resolved_path]);

            match status {
                PjStatusExact | PjStatusExactEndsWithStar => {
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!("The resolved path {} is exact", quote(&abs_resolved_path)));
                    }

                    // Avoid calling "dirInfoCached" recursively for "tsconfig.json" extends with Yarn PnP
                    if kind == FinalizeImportsExportsKind::YarnPnPTSConfigExtends {
                        if let Some(logs) = self.debug_logs {
                            logs.add_note(format!("Resolved to {}", quote(&abs_resolved_path)));
                        }
                        return Some((PathPair { primary: file_path(&abs_resolved_path), ..Default::default() }, None));
                    }

                    let resolved_dir_info = self.dir_info_cached(&self.fs.dir(&abs_resolved_path));
                    let base = self.fs.base(&abs_resolved_path);
                    let extension_order = if self.kind.must_resolve_to_css() {
                        &self.resolver.css_extension_order
                    } else {
                        &self.options.extension_order
                    };

                    if let Some(info) = resolved_dir_info {
                        let (mut entry, mut diff_case) = info.entries.get(&base);

                        // TypeScript-specific behavior: try rewriting ".js" to ".ts"
                        if entry.is_none() {
                            for &(old, exts) in super::files::REWRITTEN_FILE_EXTENSIONS {
                                let Some(stem) = base.strip_suffix(old) else {
                                    continue;
                                };
                                for &ext in exts {
                                    let base_with_ext = [stem, ext].concat();
                                    (entry, diff_case) = info.entries.get(&base_with_ext);
                                    if entry.is_some() {
                                        abs_resolved_path = self.fs.join(&[&info.abs_path, &base_with_ext]);
                                        break;
                                    }
                                }
                                break;
                            }
                        }

                        match entry.map(|entry| entry.kind(self.fs)) {
                            None => {
                                let ends_with_star = status == PjStatusExactEndsWithStar;
                                status = PjStatusModuleNotFound;

                                // Try to have a friendly error message if people forget the extension
                                if ends_with_star {
                                    for ext in extension_order {
                                        if info.entries.get(&[base.as_slice(), ext.as_bytes()].concat()).0.is_some() {
                                            if let Some(logs) = self.debug_logs {
                                                logs.add_note(format!(
                                                    "The import {} is missing the extension {}",
                                                    quote(&path::join(&[esm_package_name, esm_package_subpath])),
                                                    quote(ext.as_bytes())
                                                ));
                                            }
                                            status = PjStatusModuleNotFoundMissingExtension;
                                            missing_suffix = ext.clone();
                                            break;
                                        }
                                    }
                                }
                            }
                            Some(fs::DirEntry) => {
                                if let Some(logs) = self.debug_logs {
                                    logs.add_note(format!(
                                        "The path {} is a directory, which is not allowed",
                                        quote(&abs_resolved_path)
                                    ));
                                }
                                let ends_with_star = status == PjStatusExactEndsWithStar;
                                status = PjStatusUnsupportedDirectoryImport;

                                // Try to have a friendly error message if people forget the "/index.js" suffix
                                if ends_with_star {
                                    if let Some(info) = self.dir_info_cached(&abs_resolved_path) {
                                        for ext in extension_order {
                                            let base = format!("index{ext}");
                                            if info
                                                .entries
                                                .get(base.as_bytes())
                                                .0
                                                .is_some_and(|entry| entry.kind(self.fs) == fs::FileEntry)
                                            {
                                                status = PjStatusUnsupportedDirectoryImportMissingIndex;
                                                missing_suffix = format!("/{base}");
                                                if let Some(logs) = self.debug_logs {
                                                    logs.add_note(format!(
                                                        "The import {} is missing the suffix {}",
                                                        quote(&path::join(&[esm_package_name, esm_package_subpath])),
                                                        quote(missing_suffix.as_bytes())
                                                    ));
                                                }
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                            Some(fs::NoEntry) => status = PjStatusModuleNotFound,
                            Some(fs::FileEntry) => {
                                if let Some(logs) = self.debug_logs {
                                    logs.add_note(format!("Resolved to {}", quote(&abs_resolved_path)));
                                }
                                return Some((
                                    PathPair { primary: file_path(&abs_resolved_path), ..Default::default() },
                                    diff_case,
                                ));
                            }
                        }
                    } else {
                        status = PjStatusModuleNotFound;
                    }
                }

                PjStatusInexact => {
                    // If this was resolved against an expansion key ending in a "/"
                    // instead of a "*", we need to try CommonJS-style implicit
                    // extension and/or directory detection.
                    if let Some(logs) = self.debug_logs {
                        logs.add_note(format!("The resolved path {} is inexact", quote(&abs_resolved_path)));
                    }
                    if let Some(result) = self.load_as_file_or_directory(&abs_resolved_path) {
                        return Some(result);
                    }
                    status = PjStatusModuleNotFound;
                }
                _ => {}
            }
        }

        if resolved_path.starts_with(b"/") {
            resolved_path.insert(0, b'.');
        }

        // Provide additional details about the failure to help with debugging
        let mut tracker = logger::make_line_column_tracker(Some(&package_json.source));
        match status {
            PjStatusInvalidModuleSpecifier => {
                self.debug_meta.borrow_mut().notes = vec![tracker.msg_data(
                    debug.token,
                    format!("The module specifier {} is invalid{}:", quote(&resolved_path), debug.invalid_because),
                )];
            }
            PjStatusInvalidPackageConfiguration => {
                self.debug_meta.borrow_mut().notes =
                    vec![tracker.msg_data(debug.token, "The package configuration has an invalid value here:")];
            }
            PjStatusInvalidPackageTarget => {
                let why = if resolved_path.is_empty() {
                    // "PACKAGE_TARGET_RESOLVE" is specified to throw an "Invalid
                    // Package Target" error for what is actually an invalid package
                    // configuration error
                    "The package configuration has an invalid value here:".to_owned()
                } else {
                    format!("The package target {} is invalid{}:", quote(&resolved_path), debug.invalid_because)
                };
                self.debug_meta.borrow_mut().notes = vec![tracker.msg_data(debug.token, why)];
            }
            PjStatusPackagePathNotExported => {
                if debug.is_because_of_null_literal {
                    self.debug_meta.borrow_mut().notes = vec![tracker.msg_data(debug.token,
                        format!("The path {} cannot be imported from package {} because it was explicitly disabled by the package author here:", quote(esm_package_subpath), quote(esm_package_name)))];
                    return None;
                }

                self.debug_meta.borrow_mut().notes = vec![tracker.msg_data(
                    debug.token,
                    format!(
                        "The path {} is not exported by package {}:",
                        quote(esm_package_subpath),
                        quote(esm_package_name)
                    ),
                )];

                // If this fails, try to resolve it using the old algorithm
                if let Some((absolute, _)) =
                    self.load_as_file_or_directory(abs_import_path).filter(|(pair, _)| pair.primary.namespace == "file")
                {
                    if let Some(mut rel_path) = self.fs.rel(abs_dir_path, &absolute.primary.text) {
                        for byte in &mut rel_path {
                            if *byte == b'\\' {
                                *byte = b'/';
                            }
                        }
                        let mut query = path::join(&[b"/".as_slice(), &rel_path]);
                        query.insert(0, b'.');

                        // If that succeeds, try to do a reverse lookup using the
                        // "exports" map for the currently-active set of conditions
                        if let Some((subpath, token)) =
                            self.esm_package_exports_reverse_resolve(&query, &import_export_map.root, conditions)
                        {
                            let mut meta = self.debug_meta.borrow_mut();
                            meta.notes.push(tracker.msg_data(
                                token,
                                format!("The file {} is exported at path {}:", quote(&query), quote(&subpath)),
                            ));

                            // Provide an inline suggestion message with the correct import path
                            let actual_import_path = path::join(&[esm_package_name, &subpath]);
                            // Note: Logger suggestions are UTF-8 strings. Keep non-UTF-8
                            // package names as bytes until the final diagnostic.
                            meta.suggestion_text =
                                go_std::utf8::to_string_like_go(&helpers::quote_for_json(&actual_import_path, false))
                                    .into_owned();
                            let pretty = if absolute.primary.is_disabled() {
                                let paths = make_pretty_paths(self.fs, &absolute.primary);
                                quote(paths.select(self.options.log_path_style).as_bytes())
                            } else {
                                self.quote_file_path(&absolute.primary.text)
                            };
                            meta.suggestion_message =
                                format!("Import from {} to get the file {}:", quote(&actual_import_path), pretty);
                        }
                    }
                }
            }
            PjStatusPackageImportNotDefined => {
                self.debug_meta.borrow_mut().notes = vec![tracker.msg_data(
                    debug.token,
                    format!("The package import {} is not defined in this \"imports\" map:", quote(&resolved_path)),
                )];
            }
            PjStatusModuleNotFound | PjStatusModuleNotFoundMissingExtension => {
                self.debug_meta.borrow_mut().notes = vec![tracker.msg_data(
                    debug.token,
                    format!("The module {} was not found on the file system:", quote(&resolved_path)),
                )];

                // Provide an inline suggestion message with the correct import path
                if status == PjStatusModuleNotFoundMissingExtension {
                    let file =
                        self.fs.join(&[abs_dir_path, &[resolved_path.as_slice(), missing_suffix.as_bytes()].concat()]);
                    let actual_import_path =
                        path::join(&[esm_package_name, &[esm_package_subpath, missing_suffix.as_bytes()].concat()]);
                    let mut meta = self.debug_meta.borrow_mut();
                    meta.suggestion_range = SuggestionRange::End;
                    meta.suggestion_text = missing_suffix;
                    meta.suggestion_message = format!(
                        "Import from {} to get the file {}:",
                        quote(&actual_import_path),
                        self.quote_file_path(&file)
                    );
                }
            }
            PjStatusUnsupportedDirectoryImport | PjStatusUnsupportedDirectoryImportMissingIndex => {
                self.debug_meta.borrow_mut().notes = vec![
                    tracker.msg_data(
                        debug.token,
                        format!("Importing the directory {} is forbidden by this package:", quote(&resolved_path)),
                    ),
                    tracker.msg_data(
                        package_json.source.range_of_string(import_export_map.property_key_loc),
                        format!(
                            "The presence of {} here makes importing a directory forbidden:",
                            quote(import_export_map.property_key.as_bytes())
                        ),
                    ),
                ];

                // Provide an inline suggestion message with the correct import path
                if status == PjStatusUnsupportedDirectoryImportMissingIndex {
                    let file =
                        self.fs.join(&[abs_dir_path, &[resolved_path.as_slice(), missing_suffix.as_bytes()].concat()]);
                    let actual_import_path =
                        path::join(&[esm_package_name, &[esm_package_subpath, missing_suffix.as_bytes()].concat()]);
                    let mut meta = self.debug_meta.borrow_mut();
                    meta.suggestion_range = SuggestionRange::End;
                    meta.suggestion_text = missing_suffix;
                    meta.suggestion_message = format!(
                        "Import from {} to get the file {}:",
                        quote(&actual_import_path),
                        self.quote_file_path(&file)
                    );
                }
            }
            PjStatusUndefinedNoConditionsMatch => {
                let mut keys: Vec<_> = conditions.keys().collect();
                keys.sort();

                // Note: Quote the original condition bytes, including any lone surrogates.
                let unmatched_conditions: Vec<_> =
                    debug.unmatched_conditions.iter().map(|key| quote(&key.text)).collect();
                let mut meta = self.debug_meta.borrow_mut();
                meta.notes = vec![
                    tracker.msg_data(import_export_map.root.first_token,
                        format!("The path {} is not currently exported by package {}:", quote(esm_package_subpath), quote(esm_package_name))),
                    tracker.msg_data(debug.token,
                        format!("None of the conditions in the package definition ({}) match any of the currently active conditions ({}):",
                            unmatched_conditions.join(", "),
                            keys.into_iter().map(|key| quote(key)).collect::<Vec<_>>().join(", "))),
                ];

                let mut did_suggest_enabling_condition = false;
                for key in &debug.unmatched_conditions {
                    match key.text.as_slice() {
                        b"import" => {
                            if matches!(self.kind, ast::ImportRequire | ast::ImportRequireResolve) {
                                meta.suggestion_message =
                                    "Consider using an \"import\" statement to import this file, \
                                    which will work because the \"import\" condition is supported by this package:"
                                        .into();
                            }
                        }
                        b"require" => {
                            if matches!(self.kind, ast::ImportStmt | ast::ImportDynamic) {
                                meta.suggestion_message = "Consider using a \"require()\" call to import this file, \
                                    which will work because the \"require\" condition is supported by this package:"
                                    .into();
                            }
                        }
                        _ => {
                            // Note: Don't suggest the adding the "types" condition because
                            // TypeScript uses that for type definitions, which are not
                            // intended to be included in a bundle as executable code
                            if !did_suggest_enabling_condition && key.text != b"types" {
                                let how = match logger::api() {
                                    logger::CLIAPI => {
                                        format!("\"--conditions={}\"", go_std::utf8::to_string_like_go(&key.text))
                                    }
                                    logger::JSAPI => {
                                        format!("\"conditions: ['{}']\"", go_std::utf8::to_string_like_go(&key.text))
                                    }
                                    logger::GoAPI => format!("'Conditions: []string{{{}}}'", quote(&key.text)),
                                };
                                meta.notes.push(tracker.msg_data(
                                    key.range,
                                    format!(
                                        "Consider enabling the {} condition if this package expects it to be enabled. \
                                        You can use {} to do that:",
                                        quote(&key.text),
                                        how
                                    ),
                                ));
                                did_suggest_enabling_condition = true;
                            }
                        }
                    }
                }
            }
            _ => {}
        }

        None
    }
}

// This list can be obtained with the following command:
//
//	node --experimental-wasi-unstable-preview1 -p "[...require('module').builtinModules].join('\n')"
//
// Be sure to use the *LATEST* version of node when updating this list!
// Note: This table is sorted, so lookups use binary search without a heap allocation.
pub const BUILT_IN_NODE_MODULES: &[&[u8]] = &[
    b"_http_agent",
    b"_http_client",
    b"_http_common",
    b"_http_incoming",
    b"_http_outgoing",
    b"_http_server",
    b"_stream_duplex",
    b"_stream_passthrough",
    b"_stream_readable",
    b"_stream_transform",
    b"_stream_wrap",
    b"_stream_writable",
    b"_tls_common",
    b"_tls_wrap",
    b"assert",
    b"assert/strict",
    b"async_hooks",
    b"buffer",
    b"child_process",
    b"cluster",
    b"console",
    b"constants",
    b"crypto",
    b"dgram",
    b"diagnostics_channel",
    b"dns",
    b"dns/promises",
    b"domain",
    b"events",
    b"fs",
    b"fs/promises",
    b"http",
    b"http2",
    b"https",
    b"inspector",
    b"module",
    b"net",
    b"os",
    b"path",
    b"path/posix",
    b"path/win32",
    b"perf_hooks",
    b"process",
    b"punycode",
    b"querystring",
    b"readline",
    b"repl",
    b"stream",
    b"stream/consumers",
    b"stream/promises",
    b"stream/web",
    b"string_decoder",
    b"sys",
    b"timers",
    b"timers/promises",
    b"tls",
    b"trace_events",
    b"tty",
    b"url",
    b"util",
    b"util/types",
    b"v8",
    b"vm",
    b"wasi",
    b"worker_threads",
    b"zlib",
];
