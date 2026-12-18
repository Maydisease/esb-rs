//! Port of esbuild's "internal/graph/graph.go".

// This graph represents the set of files that the linker operates on. Each
// linker has a separate one of these graphs (there is one linker when code
// splitting is on, but one linker per entry point when code splitting is off).
//
// The input data to the linker constructor must be considered immutable because
// it's shared between linker invocations and is also stored in the cache for
// incremental builds.
//
// The linker constructor makes a shallow clone of the input data and is careful
// to pre-clone ahead of time the AST fields that it may modify. The Go language
// doesn't have any type system features for immutability so this has to be
// manually enforced. Please be careful.

use go_std::FxHashMap as HashMap;
use std::sync::LazyLock;

use crate::{
    ExportData, ImportData, InputFile, InputFileRepr, JSReprMeta, LinkerCSSRepr, LinkerJSRepr, LinkerPart, LinkerRepr,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum EntryPointKind {
    None,
    UserSpecified,
    DynamicImport,
}

#[derive(Debug)]
pub struct LinkerFile<'g> {
    // This holds all entry points that can reach this file. It will be used to
    // assign the parts in this file to a chunk.
    pub entry_bits: helpers::BitSet,

    // This is lazily-allocated because it's only needed if there are warnings
    // logged, which should be relatively rare.
    lazy_line_column_tracker: Option<Box<logger::LineColumnTracker>>,

    pub input_file: &'g InputFile,
    pub repr: LinkerRepr<'g>,

    // The minimum number of links in the module graph to get from an entry point
    // to this file
    pub distance_from_entry_point: u32,

    // If "entryPointKind" is not "entryPointNone", this is the index of the
    // corresponding entry point chunk.
    pub entry_point_chunk_index: u32,

    // This file is an entry point if and only if this is not "entryPointNone".
    // Note that dynamically-imported files are allowed to also be specified by
    // the user as top-level entry points, so some dynamically-imported files
    // may be "entryPointUserSpecified" instead of "entryPointDynamicImport".
    entry_point_kind: EntryPointKind,

    // This is true if this file has been marked as live by the tree shaking
    // algorithm.
    pub is_live: bool,
}

impl Default for LinkerFile<'_> {
    fn default() -> Self {
        // Note: Unreachable slots retain Go's zero InputFile, even when
        // there is a cached file at that index from an earlier build.
        static EMPTY: LazyLock<InputFile> = LazyLock::new(InputFile::default);
        Self {
            entry_bits: Default::default(),
            lazy_line_column_tracker: None,
            input_file: &EMPTY,
            repr: LinkerRepr::None,
            distance_from_entry_point: 0,
            entry_point_chunk_index: 0,
            entry_point_kind: EntryPointKind::None,
            is_live: false,
        }
    }
}

impl LinkerFile<'_> {
    pub fn is_entry_point(&self) -> bool {
        self.entry_point_kind != EntryPointKind::None
    }

    pub fn is_user_specified_entry_point(&self) -> bool {
        self.entry_point_kind == EntryPointKind::UserSpecified
    }

    // Note: This is not guarded by a mutex. Make sure this isn't called from a
    // parallel part of the code.
    pub fn line_column_tracker(&mut self) -> &mut logger::LineColumnTracker {
        self.lazy_line_column_tracker
            .get_or_insert_with(|| Box::new(logger::make_line_column_tracker(Some(&self.input_file.source))))
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct EntryPoint {
    // This may be an absolute path or a relative path. If absolute, it will
    // eventually be turned into a relative path by computing the path relative
    // to the "outbase" directory. Then this relative path will be joined onto
    // the "outdir" directory to form the final output path for this entry point.
    pub output_path: Vec<u8>,

    // This is the source index of the entry point. This file must have a valid
    // entry point kind (i.e. not "none").
    pub source_index: u32,

    // Manually specified output paths are ignored when computing the default
    // "outbase" directory, which is computed as the lowest common ancestor of
    // all automatically generated output paths.
    pub output_path_was_auto_generated: bool,
}

#[derive(Debug)]
pub struct LinkerGraph<'g> {
    pub files: Vec<LinkerFile<'g>>,
    entry_points: Vec<EntryPoint>,
    pub symbols: ast::SymbolMap<'g>,

    // This is for cross-module inlining of TypeScript enum constants
    pub ts_enums: HashMap<ast::Ref, &'g HashMap<&'g [u8], js_ast::TSEnumValue<'g>>>,

    // This is for cross-module inlining of detected inlinable constants
    pub const_values: HashMap<ast::Ref, js_ast::ConstValue<'g>>,

    // We should avoid traversing all files in the bundle, because the linker
    // should be able to run a linking operation on a large bundle where only
    // a few files are needed (e.g. an incremental compilation scenario). This
    // holds all files that could possibly be reached through the entry points.
    // If you need to iterate over all files in the linking operation, iterate
    // over this array. This array is also sorted in a deterministic ordering
    // to help ensure deterministic builds (source indices are random).
    pub reachable_files: Vec<u32>,

    // This maps from unstable source index to stable reachable file index. This
    // is useful as a deterministic key for sorting if you need to sort something
    // containing a source index (such as "ast.Ref" symbol references).
    pub stable_source_indices: Vec<u32>,
}

pub fn clone_linker_graph<'g>(
    input_files: &'g [InputFile],
    reachable_files: Vec<u32>,
    original_entry_points: &[EntryPoint],
    code_splitting: bool,
) -> LinkerGraph<'g> {
    let mut entry_points = original_entry_points.to_vec();
    let mut symbols = ast::new_symbol_map(input_files.len());
    let mut files: Vec<_> = (0..input_files.len()).map(|_| LinkerFile::default()).collect();

    // Mark all entry points so we don't add them again for import() expressions
    for entry_point in &entry_points {
        files[entry_point.source_index as usize].entry_point_kind = EntryPointKind::UserSpecified;
    }

    // Clone various things since we may mutate them later. Do this in parallel
    // for a speedup (around ~2x faster for this function in the three.js
    // benchmark on a 6-core laptop).
    // Note: Visit in reachable order here. Independent links can run in
    // parallel without spawning a native thread for every file.
    let mut dynamic_import_entry_points = Vec::new();
    let mut stable_source_indices = vec![0; input_files.len()];
    for (stable_index, &source_index) in reachable_files.iter().enumerate() {
        // Create a way to convert source indices to a stable ordering
        let i = source_index as usize;
        stable_source_indices[i] = stable_index as u32;
        let file = &mut files[i];
        file.input_file = &input_files[i];

        file.repr = match &file.input_file.repr {
            InputFileRepr::JS(repr) => {
                // Clone the representation
                let ast = repr.ast.get();

                // Clone the symbol map
                symbols.symbols_for_source[i] = ast.symbols.clone();

                // Clone the parts
                // Note: Borrow statements and copy each part's mutable metadata.
                let parts = ast
                    .parts
                    .iter()
                    .map(|part| LinkerPart {
                        stmts: &part.stmts,
                        scopes: part.scopes.clone(),
                        import_record_indices: part.import_record_indices.clone(),
                        declared_symbols: part.declared_symbols.clone(),
                        symbol_uses: part.symbol_uses.clone(),
                        symbol_call_uses: part.symbol_call_uses.clone(),
                        import_symbol_property_uses: part.import_symbol_property_uses.clone(),
                        dependencies: part.dependencies.clone(),
                        can_be_removed_if_unused: part.can_be_removed_if_unused,
                        force_tree_shaking: part.force_tree_shaking,
                        is_live: part.is_live,
                    })
                    .collect();

                // Clone the import records
                let mut import_records = repr.import_records().to_vec();

                // Add dynamic imports as additional entry points if code splitting is active
                if code_splitting {
                    for record in &mut import_records {
                        if record.source_index.is_valid() && record.kind == ast::ImportDynamic {
                            dynamic_import_entry_points.push(record.source_index.get_index());

                            // Remove import assertions for dynamic imports of additional
                            // entry points so that they don't mess with the run-time behavior.
                            // For example, "import('./foo.json', { assert: { type: 'json' } })"
                            // will likely be converted into an import of a JavaScript file and
                            // leaving the import assertion there will prevent it from working.
                            record.assert_or_with = None;
                        }
                    }
                }

                // Clone the import map
                let named_imports = ast.named_imports.clone();

                // Clone the export map
                let mut resolved_exports =
                    HashMap::with_capacity_and_hasher(ast.named_exports.len(), Default::default());
                for (&alias, name) in &ast.named_exports {
                    resolved_exports.insert(
                        alias,
                        ExportData { r#ref: name.r#ref, source_index, name_loc: name.alias_loc, ..Default::default() },
                    );
                }

                // Clone the top-level scope so we can generate more variables
                let module_scope_generated = ast.scopes[ast.module_scope].generated.clone();

                // Also associate some default metadata with the file
                LinkerRepr::JS(Box::new(LinkerJSRepr {
                    meta: JSReprMeta { resolved_exports, ..Default::default() },
                    ast,
                    css_source_index: repr.css_source_index,
                    parts,
                    import_records,
                    named_imports,
                    module_scope_generated,
                    exports_kind: ast.exports_kind,
                    uses_exports_ref: ast.uses_exports_ref,
                    uses_module_ref: ast.uses_module_ref,
                }))
            }
            InputFileRepr::CSS(repr) => {
                // Clone the representation
                let ast = repr.ast.get();

                // Clone the symbol map
                symbols.symbols_for_source[i] = ast.symbols.clone();

                // Clone the import records
                LinkerRepr::CSS(Box::new(LinkerCSSRepr {
                    ast,
                    js_source_index: repr.js_source_index,
                    import_records: repr.import_records().to_vec(),
                }))
            }
            InputFileRepr::Copy(repr) => LinkerRepr::Copy(repr.clone()),
            InputFileRepr::None => LinkerRepr::None,
        };

        // All files start off as far as possible from an entry point
        file.distance_from_entry_point = u32::MAX;
    }

    // Process dynamic entry points after merging control flow again
    let mut stable_entry_points = Vec::with_capacity(dynamic_import_entry_points.len());
    for source_index in dynamic_import_entry_points {
        let other_file = &mut files[source_index as usize];
        if other_file.entry_point_kind == EntryPointKind::None {
            stable_entry_points.push(stable_source_indices[source_index as usize]);
            other_file.entry_point_kind = EntryPointKind::DynamicImport;
        }
    }

    // Make sure to add dynamic entry points in a deterministic order
    stable_entry_points.sort();
    for stable_index in stable_entry_points {
        entry_points.push(EntryPoint { source_index: reachable_files[stable_index as usize], ..Default::default() });
    }

    // Do a final quick pass over all files
    let mut ts_enums = HashMap::default();
    let mut const_values = HashMap::default();
    let bit_count = entry_points.len();
    for &source_index in &reachable_files {
        let file = &mut files[source_index as usize];

        // Allocate the entry bit set now that the number of entry points is known
        file.entry_bits = helpers::new_bit_set(bit_count);

        // Merge TypeScript enums together into one big map. There likely aren't
        // too many enum definitions relative to the overall size of the code so
        // it should be fine to just merge them together in serial.
        if let LinkerRepr::JS(repr) = &file.repr {
            for (&r, enum_values) in &repr.ast.ts_enums {
                ts_enums.insert(r, enum_values);
            }

            // Also merge const values into one big map as well
            for (&r, &value) in &repr.ast.const_values {
                const_values.insert(r, value);
            }
        }
    }

    LinkerGraph { symbols, ts_enums, const_values, entry_points, files, reachable_files, stable_source_indices }
}

impl<'g> LinkerGraph<'g> {
    // Prevent packages that depend on us from adding or removing entry points
    pub fn entry_points(&self) -> &[EntryPoint] {
        &self.entry_points
    }

    pub fn add_part_to_file(&mut self, source_index: u32, part: LinkerPart<'g>) -> u32 {
        // Invariant: this map is never null
        // Note: Even the default LinkerPart has a usable symbol_uses map.
        let repr = self.files[source_index as usize].js_mut();
        let part_index = repr.parts.len() as u32;
        repr.parts.push(part);

        // Invariant: the parts for all top-level symbols can be found in the file-level map
        for declared_symbol in &repr.parts[part_index as usize].declared_symbols {
            if declared_symbol.is_top_level {
                // Check for an existing overlay
                let r = declared_symbol.r#ref;
                let part_indices = repr
                    .meta
                    .top_level_symbol_to_parts_overlay
                    .entry(r)
                    // If missing, initialize using the original values from the parser
                    .or_insert_with(|| {
                        repr.ast.top_level_symbol_to_parts_from_parser.get(&r).cloned().unwrap_or_default()
                    });

                // Add this part to the overlay
                part_indices.push(part_index);
            }
        }

        part_index
    }

    pub fn generate_new_symbol(
        &mut self,
        source_index: u32,
        kind: ast::SymbolKind,
        original_name: &'g [u8],
    ) -> ast::Ref {
        let source_symbols = &mut self.symbols.symbols_for_source[source_index as usize];

        let r = ast::Ref { source_index, inner_index: source_symbols.len() as u32 };

        source_symbols.push(ast::Symbol {
            kind,
            original_name,
            link: ast::AtomicRef::new(ast::INVALID_REF),
            ..Default::default()
        });

        let generated = &mut self.files[source_index as usize].js_mut().module_scope_generated;
        generated.push(r);
        r
    }

    pub fn generate_symbol_import_and_use(
        &mut self,
        source_index: u32,
        part_index: u32,
        r: ast::Ref,
        use_count: u32,
        source_index_to_import_from: u32,
    ) {
        if use_count == 0 {
            return;
        }

        let repr = self.files[source_index as usize].js_mut();
        let part = &mut repr.parts[part_index as usize];

        // Mark this symbol as used by this part
        let usage = part.symbol_uses.entry(r).or_default();
        usage.count_estimate = usage.count_estimate.wrapping_add(use_count);

        // Uphold invariants about the CommonJS "exports" and "module" symbols
        if r == repr.ast.exports_ref {
            repr.uses_exports_ref = true;
        }
        if r == repr.ast.module_ref {
            repr.uses_module_ref = true;
        }

        // Track that this specific symbol was imported
        if source_index_to_import_from != source_index {
            repr.meta
                .imports_to_bind
                .insert(r, ImportData { source_index: source_index_to_import_from, r#ref: r, ..Default::default() });
        }

        // Pull in all parts that declare this symbol
        // Note: The target may be this same file. Move the list out while
        // borrowing the target so we can append without copying either list.
        let mut dependencies = std::mem::take(&mut part.dependencies);
        let target_repr = self.files[source_index_to_import_from as usize].js();
        for &part_index in target_repr.top_level_symbol_to_parts(r) {
            dependencies.push(js_ast::Dependency { source_index: source_index_to_import_from, part_index });
        }
        self.files[source_index as usize].js_mut().parts[part_index as usize].dependencies = dependencies;
    }

    pub fn generate_runtime_symbol_import_and_use(
        &mut self,
        source_index: u32,
        part_index: u32,
        name: &str,
        use_count: u32,
    ) {
        if use_count == 0 {
            return;
        }

        let runtime_repr = self.files[runtime::SOURCE_INDEX as usize].js();
        // Note: A missing key in Go yields a zero NamedExport, including a zero Ref.
        let r = runtime_repr.ast.named_exports.get(name).copied().unwrap_or_default().r#ref;
        self.generate_symbol_import_and_use(source_index, part_index, r, use_count, runtime::SOURCE_INDEX);
    }
}

// Note: These are the Go type assertions to *JSRepr.
impl<'g> LinkerFile<'g> {
    fn js(&self) -> &LinkerJSRepr<'g> {
        let LinkerRepr::JS(repr) = &self.repr else { panic!("expected a JavaScript file") };
        repr
    }

    fn js_mut(&mut self) -> &mut LinkerJSRepr<'g> {
        let LinkerRepr::JS(repr) = &mut self.repr else { panic!("expected a JavaScript file") };
        repr
    }
}
