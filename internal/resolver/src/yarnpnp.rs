//! This file implements the Yarn PnP specification: https://yarnpkg.com/advanced/pnp-spec/

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use go_std::{path, strconv::quote};
use js_ast::{Expr, E};
use logger::{Range, Source};

use crate::resolver::{get_bool, get_property, get_string, make_pretty_paths, ResolverQuery};

#[derive(Default)]
pub struct PnpData {
    // Keys are the package idents, values are sets of references. Combining the
    // ident with each individual reference yields the set of affected locators.
    pub fallback_exclusion_list: HashMap<Vec<u8>, HashSet<Vec<u8>>>,

    // A map of locators that all packages are allowed to access, regardless
    // whether they list them in their dependencies or not.
    pub fallback_pool: HashMap<Vec<u8>, PnpIdentAndReference>,

    // A nullable regexp. If set, all project-relative importer paths should be
    // matched against it. If the match succeeds, the resolution should follow
    // the classic Node.js resolution algorithm rather than the Plug'n'Play one.
    // Note that unlike other paths in the manifest, the one checked against this
    // regexp won't begin by `./`.
    pub ignore_pattern_data: Option<config::Regexp>,
    pub invalid_ignore_pattern_data: Vec<u8>,

    // This is the main part of the PnP data file. This table contains the list
    // of all packages, first keyed by package ident then by package reference.
    // One entry will have `null` in both fields and represents the absolute
    // top-level package.
    pub package_registry_data: HashMap<Vec<u8>, HashMap<Vec<u8>, PnpPackage>>,
    pub package_locators_by_locations: HashMap<Vec<u8>, PnpPackageLocatorByLocation>,

    // If true, should a dependency resolution fail for an importer that isn't
    // explicitly listed in `fallbackExclusionList`, the runtime must first check
    // whether the resolution would succeed for any of the packages in
    // `fallbackPool`; if it would, transparently return this resolution. Note
    // that all dependencies from the top-level package are implicitly part of
    // the fallback pool, even if not listed here.
    pub enable_top_level_fallback: bool,

    pub tracker: logger::LineColumnTracker,
    pub abs_path: Vec<u8>,
    pub abs_dir_path: Vec<u8>,
}

// This is called both a "locator" and a "dependency target" in the specification.
// When it's used as a dependency target, it can only be in one of three states:
//
//  1. A reference, to link with the dependency name
//     In this case ident is "".
//
//  2. An aliased package
//     In this case neither ident nor reference are "".
//
//  3. A missing peer dependency
//     In this case ident and reference are "".
#[derive(Default)]
pub struct PnpIdentAndReference {
    pub ident: Vec<u8>,     // Empty if null
    pub reference: Vec<u8>, // Empty if null
    pub span: Range,
}

pub struct PnpPackage {
    pub package_dependencies: HashMap<Vec<u8>, PnpIdentAndReference>,
    pub package_location: Vec<u8>,
    pub package_dependencies_range: Range,
    pub discard_from_lookup: bool,
}

pub struct PnpPackageLocatorByLocation {
    pub locator: PnpIdentAndReference,
    pub discard_from_lookup: bool,
}

pub fn parse_bare_identifier(specifier: &[u8]) -> Option<(&[u8], &[u8])> {
    let slash = specifier.iter().position(|&b| b == b'/');

    // If specifier starts with "@", then
    let ident = if specifier.starts_with(b"@") {
        // If specifier doesn't contain a "/" separator, then
        // Throw an error
        let slash = slash?;

        // Otherwise,
        // Set ident to the substring of specifier until the second "/" separator or the end of string, whatever happens first
        if let Some(slash2) = specifier[slash + 1..].iter().position(|&b| b == b'/') {
            &specifier[..slash + 1 + slash2]
        } else {
            specifier
        }
    } else {
        // Otherwise,
        // Set ident to the substring of specifier until the first "/" separator or the end of string, whatever happens first
        if let Some(slash) = slash {
            &specifier[..slash]
        } else {
            specifier
        }
    };

    // Set modulePath to the substring of specifier starting from ident.length
    let module_path = &specifier[ident.len()..];

    // Return {ident, modulePath}
    Some((ident, module_path))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum PnpStatus {
    #[default]
    PnpErrorGeneric,
    PnpErrorDependencyNotFound,
    PnpErrorUnfulfilledPeerDependency,
    PnpSuccess,
    PnpSkipped,
}
pub use PnpStatus::*;

impl PnpStatus {
    pub fn is_error(self) -> bool {
        self < PnpSuccess
    }
}

#[derive(Default, Debug)]
pub struct PnpResult {
    pub status: PnpStatus,
    pub pkg_dir_path: Vec<u8>,
    pub pkg_ident: Vec<u8>,
    pub pkg_subpath: Vec<u8>,

    // This is for error messages
    pub error_ident: Vec<u8>,
    pub error_range: Range,
}

impl ResolverQuery<'_, '_> {
    // Note: If this returns successfully then the node module resolution algorithm
    // (i.e. NM_RESOLVE in the Yarn PnP specification) is always run afterward
    pub fn resolve_to_unqualified(&self, specifier: &[u8], parent_url: &[u8], manifest: &PnpData) -> PnpResult {
        // Let resolved be undefined

        // Let manifest be FIND_PNP_MANIFEST(parentURL)
        // (this is already done by the time we get here)
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("Using Yarn PnP manifest from {}", quote(&manifest.abs_path)));
            logs.add_note(format!("  Resolving {} in {}", quote(specifier), quote(parent_url)));
        }

        // Let ident and modulePath be the result of PARSE_BARE_IDENTIFIER(specifier)
        let Some((ident, module_path)) = parse_bare_identifier(specifier) else {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("  Failed to parse specifier {} into a bare identifier", quote(specifier)));
            }
            return PnpResult { status: PnpErrorGeneric, ..Default::default() };
        };
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("  Parsed bare identifier {} and module path {}", quote(ident), quote(module_path)));
        }

        // Let parentLocator be FIND_LOCATOR(manifest, parentURL)
        let Some(parent_locator) = self.find_locator(manifest, parent_url) else {
            // If parentLocator is null, then
            // Set resolved to NM_RESOLVE(specifier, parentURL) and return it
            return PnpResult { status: PnpSkipped, ..Default::default() };
        };
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!(
                "  Found parent locator: [{}, {}]",
                quote_or_null_if_empty(&parent_locator.ident),
                quote_or_null_if_empty(&parent_locator.reference)
            ));
        }

        // Let parentPkg be GET_PACKAGE(manifest, parentLocator)
        let Some(parent_pkg) = self.get_package(manifest, &parent_locator.ident, &parent_locator.reference) else {
            // We aren't supposed to get here according to the Yarn PnP specification
            return PnpResult { status: PnpErrorGeneric, ..Default::default() };
        };
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("  Found parent package at {}", quote(&parent_pkg.package_location)));
        }

        // Let referenceOrAlias be the entry from parentPkg.packageDependencies referenced by ident
        let mut reference_or_alias = parent_pkg.package_dependencies.get(ident);

        // If referenceOrAlias is null or undefined, then
        if reference_or_alias.is_none_or(|target| target.reference.is_empty()) {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!(
                    "  Failed to find {} in \"packageDependencies\" of parent package",
                    quote(ident)
                ));
            }

            // If manifest.enableTopLevelFallback is true, then
            if manifest.enable_top_level_fallback {
                if let Some(logs) = self.debug_logs {
                    logs.add_note("  Searching for a fallback because \"enableTopLevelFallback\" is true");
                }

                // If parentLocator isn't in manifest.fallbackExclusionList, then
                if !manifest
                    .fallback_exclusion_list
                    .get(&parent_locator.ident)
                    .is_some_and(|set| set.contains(&parent_locator.reference))
                {
                    // Let fallback be RESOLVE_VIA_FALLBACK(manifest, ident)
                    let fallback = self.resolve_via_fallback(manifest, ident);

                    // If fallback is neither null nor undefined
                    if fallback.is_some_and(|target| !target.reference.is_empty()) {
                        // Set referenceOrAlias to fallback
                        reference_or_alias = fallback;
                    }
                } else if let Some(logs) = self.debug_logs {
                    logs.add_note(format!(
                        "    Stopping because [{}, {}] is in \"fallbackExclusionList\"",
                        quote_or_null_if_empty(&parent_locator.ident),
                        quote_or_null_if_empty(&parent_locator.reference)
                    ));
                }
            }
        }

        // If referenceOrAlias is still undefined, then
        let Some(reference_or_alias) = reference_or_alias else {
            // Throw a resolution error
            return PnpResult {
                status: PnpErrorDependencyNotFound,
                error_ident: ident.to_vec(),
                error_range: parent_pkg.package_dependencies_range,
                ..Default::default()
            };
        };

        // If referenceOrAlias is still null, then
        if reference_or_alias.reference.is_empty() {
            // Note: It means that parentPkg has an unfulfilled peer dependency on ident
            // Throw a resolution error
            return PnpResult {
                status: PnpErrorUnfulfilledPeerDependency,
                error_ident: ident.to_vec(),
                error_range: reference_or_alias.span,
                ..Default::default()
            };
        }
        if let Some(logs) = self.debug_logs {
            let reference_or_alias_str = if !reference_or_alias.ident.is_empty() {
                format!("[{}, {}]", quote(&reference_or_alias.ident), quote(&reference_or_alias.reference))
            } else {
                quote_or_null_if_empty(&reference_or_alias.reference)
            };
            logs.add_note(format!(
                "  Found dependency locator: [{}, {}]",
                quote_or_null_if_empty(ident),
                reference_or_alias_str
            ));
        }

        // Otherwise, if referenceOrAlias is an array, then
        let dependency_pkg = if !reference_or_alias.ident.is_empty() {
            // Let alias be referenceOrAlias
            let alias = reference_or_alias;

            // Let dependencyPkg be GET_PACKAGE(manifest, alias)
            self.get_package(manifest, &alias.ident, &alias.reference)
        } else {
            // Otherwise,
            // Let dependencyPkg be GET_PACKAGE(manifest, {ident, reference})
            self.get_package(manifest, ident, &reference_or_alias.reference)
        };
        let Some(dependency_pkg) = dependency_pkg else {
            // We aren't supposed to get here according to the Yarn PnP specification
            return PnpResult { status: PnpErrorGeneric, ..Default::default() };
        };
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("  Found package {} at {}", quote(ident), quote(&dependency_pkg.package_location)));
        }

        // Return path.resolve(manifest.dirPath, dependencyPkg.packageLocation, modulePath)
        let mut abs_dir_path = manifest.abs_dir_path.as_slice();
        let is_windows = !abs_dir_path.starts_with(b"/");
        let mut unix_path;
        if is_windows {
            // Yarn converts Windows-style paths with volume labels into Unix-style
            // paths with a "/" prefix for the purpose of joining them together here.
            // So "C:\foo\bar.txt" becomes "/C:/foo/bar.txt". This is very important
            // because Yarn also stores a single global cache on the "C:" drive, many
            // developers do their work on the "D:" drive, and Yarn uses "../C:" to
            // traverse between the "D:" drive and the "C:" drive. Windows doesn't
            // allow you to do that ("D:\.." is just "D:\") so without temporarily
            // swapping to Unix-style paths here, esbuild would otherwise fail in this
            // case while Yarn itself would succeed.
            unix_path = Vec::with_capacity(1 + abs_dir_path.len());
            unix_path.push(b'/');
            unix_path.extend(abs_dir_path.iter().map(|&c| if c == b'\\' { b'/' } else { c }));
            abs_dir_path = &unix_path;
        }
        let mut pkg_dir_path = path::join(&[abs_dir_path, &dependency_pkg.package_location]);
        if is_windows && pkg_dir_path.starts_with(b"/") {
            // Convert the Unix-style path back into a Windows-style path afterwards
            pkg_dir_path = pkg_dir_path[1..].split(|&c| c == b'\\').collect::<Vec<_>>().join(&b"//"[..]);
        }
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!(
                "  Resolved {} via Yarn PnP to {} with subpath {}",
                quote(specifier),
                quote(&pkg_dir_path),
                quote(module_path)
            ));
        }
        PnpResult {
            status: PnpSuccess,
            pkg_dir_path,
            pkg_ident: ident.to_vec(),
            pkg_subpath: module_path.to_vec(),
            ..Default::default()
        }
    }

    fn find_locator<'m>(&self, manifest: &'m PnpData, module_url: &[u8]) -> Option<&'m PnpIdentAndReference> {
        // Let relativeUrl be the relative path between manifest and moduleUrl
        let mut relative_url = self.fs.rel(&manifest.abs_dir_path, module_url)?;

        // Relative URLs on Windows will use \ instead of /, which will break
        // everything we do below. Use normal slashes to keep things working.
        for byte in &mut relative_url {
            if *byte == b'\\' {
                *byte = b'/';
            }
        }

        // The relative path must not start with ./; trim it if needed
        if relative_url.starts_with(b"./") {
            relative_url.drain(..b"./".len());
        }

        // If relativeUrl matches manifest.ignorePatternData, then
        if manifest.ignore_pattern_data.as_ref().is_some_and(|pattern| pattern.match_bytes(&relative_url)) {
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!("  Ignoring {} because it matches \"ignorePatternData\"", quote(&relative_url)));
            }

            // Return null
            return None;
        }

        // Note: Make sure relativeUrl always starts with a ./ or ../
        if !relative_url.ends_with(b"/") {
            relative_url.push(b'/');
        }
        if !relative_url.starts_with(b"./") && !relative_url.starts_with(b"../") {
            relative_url.splice(..0, *b"./");
        }

        // This is the inner loop from Yarn's PnP resolver implementation. This is
        // different from the specification, which contains a hypothetical slow
        // algorithm instead. The algorithm from the specification can sometimes
        // produce different results from the one used by the implementation, so
        // we follow the implementation.
        loop {
            if let Some(entry) = manifest.package_locators_by_locations.get(&relative_url) {
                if !entry.discard_from_lookup {
                    return Some(&entry.locator);
                }
            }
            // Remove the last path component and try again
            let slash = relative_url[..relative_url.len() - 1].iter().rposition(|&c| c == b'/')?;
            relative_url.truncate(slash + 1);
        }
    }

    fn resolve_via_fallback<'m>(&self, manifest: &'m PnpData, ident: &[u8]) -> Option<&'m PnpIdentAndReference> {
        // Let topLevelPkg be GET_PACKAGE(manifest, {null, null})
        // We aren't supposed to get here according to the Yarn PnP specification
        // if the top-level package is missing.
        let top_level_pkg = self.get_package(manifest, b"", b"")?;

        // Let referenceOrAlias be the entry from topLevelPkg.packageDependencies referenced by ident
        let reference_or_alias = top_level_pkg.package_dependencies.get(ident);

        // If referenceOrAlias is defined, then
        if let Some(reference_or_alias) = reference_or_alias {
            // Return it immediately
            if let Some(logs) = self.debug_logs {
                logs.add_note(format!(
                    "    Found fallback for {} in \"packageDependencies\" of top-level package: [{}, {}]",
                    quote(ident),
                    quote_or_null_if_empty(&reference_or_alias.ident),
                    quote_or_null_if_empty(&reference_or_alias.reference)
                ));
            }
            return Some(reference_or_alias);
        }

        // Otherwise,
        // Let referenceOrAlias be the entry from manifest.fallbackPool referenced by ident
        let reference_or_alias = manifest.fallback_pool.get(ident);

        // Return it immediately, whether it's defined or not
        if let Some(logs) = self.debug_logs {
            if let Some(reference_or_alias) = reference_or_alias {
                logs.add_note(format!(
                    "    Found fallback for {} in \"fallbackPool\": [{}, {}]",
                    quote(ident),
                    quote_or_null_if_empty(&reference_or_alias.ident),
                    quote_or_null_if_empty(&reference_or_alias.reference)
                ));
            } else {
                logs.add_note(format!("    Failed to find fallback for {} in \"fallbackPool\"", quote(ident)));
            }
        }
        reference_or_alias
    }

    fn get_package<'m>(&self, manifest: &'m PnpData, ident: &[u8], reference: &[u8]) -> Option<&'m PnpPackage> {
        if let Some(inner) = manifest.package_registry_data.get(ident) {
            if let Some(pkg) = inner.get(reference) {
                return Some(pkg);
            }
        }

        if let Some(logs) = self.debug_logs {
            // We aren't supposed to get here according to the Yarn PnP specification:
            // "Note: pkg cannot be undefined here; all packages referenced in any of the
            // Plug'n'Play data tables MUST have a corresponding entry inside packageRegistryData."
            logs.add_note(format!(
                "  Yarn PnP invariant violation: GET_PACKAGE failed to find a package: [{}, {}]",
                quote_or_null_if_empty(ident),
                quote_or_null_if_empty(reference)
            ));
        }
        None
    }
}

fn quote_or_null_if_empty(s: &[u8]) -> String {
    if !s.is_empty() {
        return quote(s);
    }
    "null".to_string()
}

pub fn compile_yarn_pnp_data(abs_path: &[u8], abs_dir_path: &[u8], json: &Expr<'_>, source: &Source) -> PnpData {
    let mut data = PnpData {
        abs_path: abs_path.to_vec(),
        abs_dir_path: abs_dir_path.to_vec(),
        tracker: logger::make_line_column_tracker(Some(source)),
        ..Default::default()
    };

    if let Some((value, _)) = get_property(json, "enableTopLevelFallback") {
        if let Some(enable_top_level_fallback) = get_bool(value) {
            data.enable_top_level_fallback = enable_top_level_fallback;
        }
    }

    if let Some((value, _)) = get_property(json, "fallbackExclusionList") {
        if let E::EArray(array) = &value.data {
            data.fallback_exclusion_list = HashMap::with_capacity(array.items.len());

            for item in &array.items {
                let E::EArray(tuple) = &item.data else { continue };
                if tuple.items.len() != 2 {
                    continue;
                }
                let Some(ident) = get_string_or_null(&tuple.items[0]) else { continue };
                if let E::EArray(array2) = &tuple.items[1].data {
                    let mut references = HashSet::with_capacity(array2.items.len());
                    for item2 in &array2.items {
                        if let Some(reference) = get_string(item2) {
                            references.insert(reference);
                        }
                    }
                    data.fallback_exclusion_list.insert(ident, references);
                }
            }
        }
    }

    if let Some((value, _)) = get_property(json, "fallbackPool") {
        if let E::EArray(array) = &value.data {
            data.fallback_pool = HashMap::with_capacity(array.items.len());
            for item in &array.items {
                let E::EArray(array2) = &item.data else { continue };
                if array2.items.len() != 2 {
                    continue;
                }
                if let Some(ident) = get_string(&array2.items[0]) {
                    if let Some(dependency_target) = get_dependency_target(&array2.items[1]) {
                        data.fallback_pool.insert(ident, dependency_target);
                    }
                }
            }
        }
    }

    if let Some((value, _)) = get_property(json, "ignorePatternData") {
        if let Some(mut ignore_pattern_data) = get_string(value) {
            // The Go regular expression engine doesn't support some of the features
            // that JavaScript regular expressions support, including "(?!" negative
            // lookaheads which Yarn uses. This is deliberate on Go's part. See this:
            // https://github.com/golang/go/issues/18868.
            //
            // Yarn uses this feature to exclude the "." and ".." path segments in
            // the middle of a relative path. However, we shouldn't ever generate
            // such path segments in the first place. So as a hack, we just remove
            // the specific character sequences used by Yarn for this so that the
            // regular expression is more likely to be able to be compiled.
            for pattern in
                [br"(?!\.)".as_slice(), br"(?!(?:^|\/)\.)", br"(?!\.{1,2}(?:\/|$))", br"(?!(?:^|\/)\.{1,2}(?:\/|$))"]
            {
                // Note: Remove non-overlapping matches in place, in linear time
                // even for repeated lookaheads. The pattern may contain non-UTF-8 bytes.
                let mut read = 0;
                let mut write = 0;
                while let Some(offset) = ignore_pattern_data[read..].windows(pattern.len()).position(|s| s == pattern) {
                    ignore_pattern_data.copy_within(read..read + offset, write);
                    write += offset;
                    read += offset + pattern.len();
                }
                if read != 0 {
                    ignore_pattern_data.copy_within(read.., write);
                    ignore_pattern_data.truncate(write + (ignore_pattern_data.len() - read));
                }
            }
            // Note: regexp.Compile rejects invalid UTF-8, e.g. a lone surrogate.
            // Keep the original bytes for the diagnostic instead of replacing them.
            if let Some(reg) =
                std::str::from_utf8(&ignore_pattern_data).ok().and_then(|s| config::Regexp::compile(s).ok())
            {
                data.ignore_pattern_data = Some(reg);
            } else {
                data.invalid_ignore_pattern_data = ignore_pattern_data;
            }
        }
    }

    if let Some((value, _)) = get_property(json, "packageRegistryData") {
        if let E::EArray(array) = &value.data {
            data.package_registry_data = HashMap::with_capacity(array.items.len());
            data.package_locators_by_locations = HashMap::new();

            for item in &array.items {
                let E::EArray(tuple) = &item.data else { continue };
                if tuple.items.len() != 2 {
                    continue;
                }
                let Some(package_ident) = get_string_or_null(&tuple.items[0]) else { continue };
                let E::EArray(array2) = &tuple.items[1].data else { continue };
                let mut references = HashMap::with_capacity(array2.items.len());

                for item2 in &array2.items {
                    let E::EArray(tuple2) = &item2.data else { continue };
                    if tuple2.items.len() != 2 {
                        continue;
                    }
                    let Some(package_reference) = get_string_or_null(&tuple2.items[0]) else { continue };
                    let pkg = &tuple2.items[1];

                    let Some((package_location, _)) = get_property(pkg, "packageLocation") else { continue };
                    let Some((package_dependencies, _)) = get_property(pkg, "packageDependencies") else { continue };
                    let Some(package_location) = get_string(package_location) else { continue };
                    let E::EArray(array3) = &package_dependencies.data else { continue };
                    let mut deps = HashMap::with_capacity(array3.items.len());
                    let mut discard_from_lookup = false;
                    for dep in &array3.items {
                        let E::EArray(array4) = &dep.data else { continue };
                        if array4.items.len() != 2 {
                            continue;
                        }
                        if let Some(ident) = get_string(&array4.items[0]) {
                            if let Some(dependency_target) = get_dependency_target(&array4.items[1]) {
                                deps.insert(ident, dependency_target);
                            }
                        }
                    }

                    if let Some((value, _)) = get_property(pkg, "discardFromLookup") {
                        if let Some(value) = get_bool(value) {
                            discard_from_lookup = value;
                        }
                    }

                    references.insert(
                        package_reference.clone(),
                        PnpPackage {
                            package_location: package_location.clone(),
                            package_dependencies: deps,
                            package_dependencies_range: Range {
                                loc: package_dependencies.loc,
                                len: array3.close_bracket_loc.start + 1 - package_dependencies.loc.start,
                            },
                            discard_from_lookup,
                        },
                    );

                    // This is what Yarn's PnP implementation does (specifically in
                    // "hydrateRuntimeState"), so we replicate that behavior here:
                    let locator = || PnpIdentAndReference {
                        ident: package_ident.clone(),
                        reference: package_reference,
                        ..Default::default()
                    };
                    if let Some(entry) = data.package_locators_by_locations.get_mut(&package_location) {
                        entry.discard_from_lookup = entry.discard_from_lookup && discard_from_lookup;
                        if !discard_from_lookup {
                            entry.locator = locator();
                        }
                    } else {
                        data.package_locators_by_locations.insert(
                            package_location,
                            PnpPackageLocatorByLocation { locator: locator(), discard_from_lookup },
                        );
                    }
                }
                data.package_registry_data.insert(package_ident, references);
            }
        }
    }

    data
}

fn get_string_or_null(json: &Expr<'_>) -> Option<Vec<u8>> {
    match &json.data {
        E::EString(value) => Some(helpers::utf16_to_string(value.value)),
        E::ENull(_) => Some(Vec::new()),
        _ => None,
    }
}

fn get_dependency_target(json: &Expr<'_>) -> Option<PnpIdentAndReference> {
    match &json.data {
        E::ENull(_) => Some(PnpIdentAndReference { span: Range { loc: json.loc, len: 4 }, ..Default::default() }),
        E::EString(d) => Some(PnpIdentAndReference {
            reference: helpers::utf16_to_string(d.value),
            span: Range { loc: json.loc, len: 0 },
            ..Default::default()
        }),
        E::EArray(d) if d.items.len() == 2 => {
            let name = get_string(&d.items[0])?;
            let reference = get_string(&d.items[1])?;
            Some(PnpIdentAndReference {
                ident: name,
                reference,
                span: Range { loc: json.loc, len: d.close_bracket_loc.start + 1 - json.loc.start },
            })
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum PnpDataMode {
    #[default]
    PnpIgnoreErrorsAboutMissingFiles,
    PnpReportErrorsAboutMissingFiles,
}
pub use PnpDataMode::*;

impl ResolverQuery<'_, '_> {
    // Note: A failed read returns None. A parse error still returns the cached
    // expression and source so the caller can tell these two cases apart.
    pub fn extract_yarn_pnp_data_from_json(
        &self,
        pnp_data_path: &[u8],
        mode: PnpDataMode,
    ) -> Option<(Arc<arena::Frozen<cache::CachedJSON>>, Source)> {
        let source = self.read_yarn_pnp_source(pnp_data_path, mode)?;
        let (result, _) = self.caches.json_cache.parse(self.log, &source, js_parser::JSONOptions::default());
        Some((result, source))
    }

    // Note: Both Yarn manifest formats have the same read path and diagnostics.
    pub(crate) fn read_yarn_pnp_source(&self, pnp_data_path: &[u8], mode: PnpDataMode) -> Option<Source> {
        let contents = match self.caches.fs_cache.read_file(self.fs, pnp_data_path) {
            Ok(contents) => contents,
            Err(err) => {
                if let Some(logs) = self.debug_logs {
                    logs.add_note(format!("Failed to read file {}: {}", quote(pnp_data_path), err.original_error));
                }
                if mode == PnpReportErrorsAboutMissingFiles || err.canonical_error != fs::ENOENT {
                    self.log.add_error(
                        None,
                        Range::default(),
                        format!("Cannot read file {}: {}", self.quote_file_path(pnp_data_path), err.canonical_error),
                    );
                }
                return None;
            }
        };
        if let Some(logs) = self.debug_logs {
            logs.add_note(format!("The file {} exists", quote(pnp_data_path)));
        }
        let key_path = logger::Path { text: pnp_data_path.to_vec(), namespace: "file".into(), ..Default::default() };
        Some(Source { pretty_paths: make_pretty_paths(self.fs, &key_path), key_path, contents, ..Default::default() })
    }
}

impl ResolverQuery<'_, '_> {
    pub fn try_to_extract_yarn_pnp_data_from_js(
        &self,
        pnp_data_path: &[u8],
        mode: crate::PnpDataMode,
    ) -> Option<(Arc<arena::Frozen<cache::CachedJSON>>, Source)> {
        use arena::CloneIn;
        let source = self.read_yarn_pnp_source(pnp_data_path, mode)?;
        let (ast, _) = self.caches.js_cache.parse(self.log, &source, &js_parser::options_for_yarn_pnp());

        if let Some(logs) = self.debug_logs {
            if ast.get().manifest_for_yarn_pnp.is_some() {
                logs.add_note(format!("  Extracted JSON data from {}", go_std::strconv::quote(pnp_data_path)));
            }
        }
        let expr = Arc::new(arena::Frozen::<cache::CachedJSON>::new_with(ast, |alloc, ast| {
            ast.get().manifest_for_yarn_pnp.as_ref().map(|e| e.clone_in(alloc)).unwrap_or_default()
        }));
        Some((expr, source))
    }
}
