//! CSS import order from "internal/linker/linker.go".
use go_std::{FxHashMap as HashMap, FxHashSet as HashSet};

use css_ast::{media_queries_equal_ignoring_whitespace, tokens_equal_ignoring_whitespace, ImportConditions};
use graph::LinkerRepr;

use crate::types::{CSSImportKind::*, CSSImportOrder, LinkerContext};

impl<'g> LinkerContext<'g, '_> {
    // JavaScript modules are traversed in depth-first postorder. This is the
    // order that JavaScript modules were evaluated in before the top-level await
    // feature was introduced.
    //
    //      A
    //     / \
    //    B   C
    //     \ /
    //      D
    //
    // If A imports B and then C, B imports D, and C imports D, then the JavaScript
    // traversal order is D B C A.
    //
    // This function may deviate from ESM import order for dynamic imports (both
    // "require()" and "import()"). This is because the import order is impossible
    // to determine since the imports happen at run-time instead of compile-time.
    // In this case we just pick an arbitrary but consistent order.
    pub(crate) fn find_imported_css_files_in_js_order(&self, entry_point: u32) -> Vec<u32> {
        // Include this file and all files it imports
        fn visit(graph: &graph::LinkerGraph<'_>, source_index: u32, visited: &mut HashSet<u32>, order: &mut Vec<u32>) {
            if !visited.insert(source_index) {
                return;
            }
            let LinkerRepr::JS(repr) = &graph.files[source_index as usize].repr else {
                panic!("Internal error");
            };

            // Iterate over each part in the file in order
            for part in &repr.parts {
                // Traverse any files imported by this part. Note that CommonJS calls
                // to "require()" count as imports too, sort of as if the part has an
                // ESM "import" statement in it. This may seem weird because ESM imports
                // are a compile-time concept while CommonJS imports are a run-time
                // concept. But we don't want to manipulate <style> tags at run-time so
                // this is the only way to do it.
                for &import_record_index in &part.import_record_indices {
                    let record = &repr.import_records[import_record_index as usize];
                    if record.source_index.is_valid() {
                        visit(graph, record.source_index.get_index(), visited, order);
                    }
                }
            }

            // Iterate over the associated CSS imports in postorder
            if repr.css_source_index.is_valid() {
                order.push(repr.css_source_index.get_index());
            }
        }

        // Include all files reachable from the entry point
        let mut order = Vec::new();
        visit(&self.graph, entry_point, &mut HashSet::default(), &mut order);
        order
    }

    // CSS files are traversed in depth-first postorder just like JavaScript. But
    // unlike JavaScript import statements, CSS "@import" rules are evaluated every
    // time instead of just the first time.
    //
    //      A
    //     / \
    //    B   C
    //     \ /
    //      D
    //
    // If A imports B and then C, B imports D, and C imports D, then the CSS
    // traversal order is D B D C A.
    //
    // However, evaluating a CSS file multiple times is sort of equivalent to
    // evaluating it once at the last location. So we basically drop all but the
    // last evaluation in the order.
    //
    // The only exception to this is "@layer". Evaluating a CSS file multiple
    // times is sort of equivalent to evaluating it once at the first location
    // as far as "@layer" is concerned. So we may in some cases keep both the
    // first and last locations and only write out the "@layer" information
    // for the first location.
    pub(crate) fn find_imported_files_in_css_order(&self, entry_points: &[u32]) -> Vec<CSSImportOrder<'g>> {
        struct Traversal<'a, 'g> {
            alloc: arena::Alloc<'g>,
            graph: &'a graph::LinkerGraph<'g>,
            visited: Vec<u32>,
            wrapping: Vec<(&'a ImportConditions<'g>, &'a [ast::ImportRecord])>,
            order: Vec<CSSImportOrder<'g>>,
            has_external_import: bool,
        }

        impl<'a, 'g> Traversal<'a, 'g> {
            // Note: Go shares nested slices. Keep references on the recursion stack
            // and clone conditions with their remapped URLs into each owned entry.
            fn append(&mut self, mut entry: CSSImportOrder<'g>) {
                // Clone these import conditions and append them to the state
                for (conditions, records) in &self.wrapping {
                    entry.conditions.push(conditions.clone_with_import_records(
                        self.alloc,
                        records,
                        &mut entry.condition_import_records,
                    ));
                }
                self.order.push(entry);
            }

            // Include this file and all files it imports
            fn visit(&mut self, source_index: u32) {
                // The CSS specification strangely does not describe what to do when there
                // is a cycle. So we are left with reverse-engineering the behavior from a
                // real browser. Here's what the WebKit code base has to say about this:
                //
                //   "Check for a cycle in our import chain. If we encounter a stylesheet
                //   in our parent chain with the same URL, then just bail."
                //
                // So that's what we do here. See "StyleRuleImport::requestStyleSheet()" in
                // WebKit for more information.
                if self.visited.contains(&source_index) {
                    return;
                }
                self.visited.push(source_index);

                let LinkerRepr::CSS(repr) = &self.graph.files[source_index as usize].repr else {
                    panic!("Internal error");
                };

                // Any pre-import layers come first
                if !repr.ast.layers_pre_import.is_empty() {
                    self.append(CSSImportOrder {
                        kind: CSSImportLayers,
                        layers: repr.ast.layers_pre_import.clone(),
                        ..Default::default()
                    });
                }

                // Iterate over the top-level "@import" rules
                for rule in &repr.ast.rules {
                    let css_ast::R::RAtImport(at_import) = &rule.data else { continue };
                    let record = &repr.import_records[at_import.import_record_index as usize];

                    // Follow internal dependencies
                    if record.source_index.is_valid() {
                        // If this import has conditions, fork our state so that the entire
                        // imported stylesheet subtree is wrapped in all of the conditions
                        if let Some(conditions) = &at_import.import_conditions {
                            // Fork our state
                            self.wrapping.push((conditions, &repr.import_records));
                        }
                        self.visit(record.source_index.get_index());
                        if at_import.import_conditions.is_some() {
                            self.wrapping.pop();
                        }
                        continue;
                    }

                    // Record external dependencies
                    if !record.flags.has(ast::WAS_LOADED_WITH_EMPTY_LOADER) {
                        // If this import has conditions, append it to the list of overall
                        // conditions for this external import. Note that an external import
                        // may actually have multiple sets of conditions that can't be
                        // merged. When this happens we need to generate a nested imported
                        // CSS file using a data URL.
                        if let Some(conditions) = &at_import.import_conditions {
                            self.wrapping.push((conditions, &repr.import_records));
                        }
                        self.append(CSSImportOrder {
                            kind: CSSImportExternalPath,
                            external_path: record.path.clone(),
                            ..Default::default()
                        });
                        if at_import.import_conditions.is_some() {
                            self.wrapping.pop();
                        }
                        self.has_external_import = true;
                    }
                }

                // Iterate over the "composes" directives. Note that the order doesn't
                // matter for these because the output order is explicitly undefined
                // in the specification.
                for record in &repr.import_records {
                    if record.kind == ast::ImportComposesFrom && record.source_index.is_valid() {
                        self.visit(record.source_index.get_index());
                    }
                }

                // Accumulate imports in depth-first postorder
                self.append(CSSImportOrder { kind: CSSImportSourceIndex, source_index, ..Default::default() });
                self.visited.pop();
            }
        }

        // Include all files reachable from any entry point
        let mut traversal = Traversal {
            alloc: self.alloc,
            graph: &self.graph,
            // Note: Go passes visited[:] instead of visited[:0]. Its initial
            // sixteen zeroes also prevent the runtime source index from recursing.
            visited: vec![0; 16],
            wrapping: Vec::new(),
            order: Vec::new(),
            has_external_import: false,
        };
        for &source_index in entry_points {
            traversal.visit(source_index);
        }

        // Create a temporary array that we can use for filtering
        let mut order = traversal.order;
        let mut wip_order = Vec::with_capacity(order.len());

        // CSS syntax unfortunately only allows "@import" rules at the top of the
        // file. This means we must hoist all external "@import" rules to the top of
        // the file when bundling, even though doing so will change the order of CSS
        // evaluation.
        if traversal.has_external_import {
            // Pass 1: Pull out leading "@layer" and external "@import" rules
            let mut is_at_layer_prefix = true;
            for entry in &mut order {
                let is_layer = entry.kind == CSSImportLayers;
                if (is_layer && is_at_layer_prefix) || entry.kind == CSSImportExternalPath {
                    wip_order.push(std::mem::take(entry));
                }
                if !is_layer {
                    is_at_layer_prefix = false;
                }
            }

            // Pass 2: Append everything that we didn't pull out in pass 1
            // Note: Moved entries now have kind CSSImportNone.
            wip_order.extend(order.drain(..).filter(|entry| entry.kind != CSSImportNone));
            std::mem::swap(&mut order, &mut wip_order);
        }

        // Next, optimize import order. If there are duplicate copies of an imported
        // file, replace all but the last copy with just the layers that are in that
        // file. This works because in CSS, the last instance of a declaration
        // overrides all previous instances of that declaration.
        {
            let mut source_index_duplicates: HashMap<u32, Vec<usize>> = HashMap::default();
            let mut external_path_duplicates: HashMap<logger::Path, Vec<usize>> = HashMap::default();

            'next_backward: for i in (0..order.len()).rev() {
                let entry = &order[i];
                match entry.kind {
                    CSSImportSourceIndex => {
                        let duplicates = source_index_duplicates.entry(entry.source_index).or_default();
                        for &j in duplicates.iter() {
                            if is_conditional_import_redundant(&entry.conditions, &order[j].conditions) {
                                let LinkerRepr::CSS(repr) = &self.graph.files[entry.source_index as usize].repr else {
                                    panic!("Internal error");
                                };
                                order[i].kind = CSSImportLayers;
                                order[i].layers = repr.ast.layers_post_import.clone();
                                continue 'next_backward;
                            }
                        }
                        duplicates.push(i);
                    }
                    CSSImportExternalPath => {
                        let duplicates = external_path_duplicates.entry(entry.external_path.clone()).or_default();
                        for &j in duplicates.iter() {
                            if is_conditional_import_redundant(&entry.conditions, &order[j].conditions) {
                                // Don't remove duplicates entirely. The import conditions may
                                // still introduce layers to the layer order. Represent this as a
                                // file with an empty layer list.
                                order[i].kind = CSSImportLayers;
                                continue 'next_backward;
                            }
                        }
                        duplicates.push(i);
                    }
                    _ => {}
                }
            }
        }

        // Then optimize "@layer" rules by removing redundant ones. This loop goes
        // forward instead of backward because "@layer" takes effect at the first
        // copy instead of the last copy like other things in CSS.
        {
            struct DuplicateEntry<'g> {
                layers: Vec<Vec<&'g [u8]>>,
                indices: Vec<usize>,
            }
            let mut layer_duplicates: Vec<DuplicateEntry<'g>> = Vec::new();

            'next_forward: for mut entry in order.drain(..) {
                // Simplify the conditions since we know they only wrap "@layer"
                if entry.kind == CSSImportLayers {
                    // Truncate the conditions at the first anonymous layer
                    for (i, conditions) in entry.conditions.iter().enumerate() {
                        // The layer is anonymous if it's a "layer" token without any
                        // children instead of a "layer(...)" token with children:
                        //
                        //   /* entry.css */
                        //   @import "foo.css" layer;
                        //
                        //   /* foo.css */
                        //   @layer foo;
                        //
                        // We don't need to generate this (as far as I can tell):
                        //
                        //   @layer {
                        //     @layer foo;
                        //   }
                        //
                        if conditions.layers.len() == 1 && conditions.layers[0].children.is_none() {
                            entry.conditions.truncate(i);
                            entry.layers.clear();
                            break;
                        }
                    }

                    // If there are no layer names for this file, trim all conditions
                    // without layers because we know they have no effect.
                    //
                    //   /* entry.css */
                    //   @import "foo.css" layer(foo) supports(display: flex);
                    //
                    //   /* foo.css */
                    //   @import "empty.css" supports(display: grid);
                    //
                    // That would result in this:
                    //
                    //   @supports (display: flex) {
                    //     @layer foo {
                    //       @supports (display: grid) {}
                    //     }
                    //   }
                    //
                    // Here we can trim "supports(display: grid)" to generate this:
                    //
                    //   @supports (display: flex) {
                    //     @layer foo;
                    //   }
                    //
                    if entry.layers.is_empty() {
                        while entry.conditions.last().is_some_and(|c| c.layers.is_empty()) {
                            entry.conditions.pop();
                        }
                    }

                    // Remove unnecessary entries entirely
                    if entry.conditions.is_empty() && entry.layers.is_empty() {
                        continue;
                    }
                }

                // Omit redundant "@layer" rules with the same set of layer names. Note
                // that this tests all import order entries (not just layer ones) because
                // sometimes non-layer ones can make following layer ones redundant.
                let mut layers_key = &entry.layers;
                if entry.kind == CSSImportSourceIndex {
                    let LinkerRepr::CSS(repr) = &self.graph.files[entry.source_index as usize].repr else {
                        panic!("Internal error");
                    };
                    layers_key = &repr.ast.layers_post_import;
                }
                let mut index = 0;
                while index < layer_duplicates.len() {
                    if *layers_key == layer_duplicates[index].layers {
                        break;
                    }
                    index += 1;
                }
                if index == layer_duplicates.len() {
                    // This is the first time we've seen this combination of layer names.
                    // Allocate a new set of duplicate indices to track this combination.
                    layer_duplicates.push(DuplicateEntry { layers: layers_key.clone(), indices: Vec::new() });
                }
                let duplicates = &mut layer_duplicates[index].indices;
                for j in (0..duplicates.len()).rev() {
                    let index = duplicates[j];
                    if is_conditional_import_redundant(&entry.conditions, &wip_order[index].conditions) {
                        if entry.kind != CSSImportLayers {
                            // If an empty layer is followed immediately by a full layer and
                            // everything else is identical, then we don't need to emit the
                            // empty layer. For example:
                            //
                            //   @media screen {
                            //     @supports (display: grid) {
                            //       @layer foo;
                            //     }
                            //   }
                            //   @media screen {
                            //     @supports (display: grid) {
                            //       @layer foo {
                            //         div {
                            //           color: red;
                            //         }
                            //       }
                            //     }
                            //   }
                            //
                            // This can be improved by dropping the empty layer. But we can
                            // only do this if there's nothing in between these two rules.
                            if j == duplicates.len() - 1 && index == wip_order.len() - 1 {
                                let other = &wip_order[index];
                                if other.kind == CSSImportLayers
                                    && import_conditions_are_equal(&entry.conditions, &other.conditions)
                                {
                                    // Remove the previous entry and then overwrite it below
                                    duplicates.truncate(j);
                                    wip_order.truncate(index);
                                    break;
                                }
                            }

                            // Non-layer entries still need to be present because they have
                            // other side effects beside inserting things in the layer order
                            wip_order.push(entry);
                        }

                        // Don't add this to the duplicate list below because it's redundant
                        continue 'next_forward;
                    }
                }
                duplicates.push(wip_order.len());
                wip_order.push(entry);
            }
            std::mem::swap(&mut order, &mut wip_order);
        }

        // Finally, merge adjacent "@layer" rules with identical conditions together.
        for entry in order {
            if entry.kind == CSSImportLayers {
                if let Some(prev) = wip_order.last_mut() {
                    if prev.kind == CSSImportLayers && import_conditions_are_equal(&prev.conditions, &entry.conditions)
                    {
                        // Note: The layer lists are already owned, so no copy-on-write is needed.
                        prev.layers.extend(entry.layers);
                        continue;
                    }
                }
            }
            wip_order.push(entry);
        }
        wip_order
    }
}

fn import_conditions_are_equal(a: &[ImportConditions<'_>], b: &[ImportConditions<'_>]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    for (ai, bi) in a.iter().zip(b) {
        if !tokens_equal_ignoring_whitespace(&ai.layers, &bi.layers)
            || !tokens_equal_ignoring_whitespace(&ai.supports, &bi.supports)
            || !media_queries_equal_ignoring_whitespace(&ai.queries, &bi.queries)
        {
            return false;
        }
    }
    true
}

// Given two "@import" rules for the same source index (an earlier one and a
// later one), the earlier one is masked by the later one if the later one's
// condition list is a prefix of the earlier one's condition list.
//
// For example:
//
//    // entry.css
//    @import "foo.css" supports(display: flex);
//    @import "bar.css" supports(display: flex);
//
//    // foo.css
//    @import "lib.css" screen;
//
//    // bar.css
//    @import "lib.css";
//
// When we bundle this code we'll get an import order as follows:
//
//  1. lib.css [supports(display: flex), screen]
//  2. foo.css [supports(display: flex)]
//  3. lib.css [supports(display: flex)]
//  4. bar.css [supports(display: flex)]
//  5. entry.css []
//
// For "lib.css", the entry with the conditions [supports(display: flex)] should
// make the entry with the conditions [supports(display: flex), screen] redundant.
//
// Note that all of this deliberately ignores the existence of "@layer" because
// that is handled separately. All of this is only for handling unlayered styles.
fn is_conditional_import_redundant(earlier: &[ImportConditions<'_>], later: &[ImportConditions<'_>]) -> bool {
    if later.len() > earlier.len() {
        return false;
    }

    for (a, b) in earlier.iter().zip(later) {
        // Only compare "@supports" and "@media" if "@layers" is equal
        if tokens_equal_ignoring_whitespace(&a.layers, &b.layers) {
            let same_supports = tokens_equal_ignoring_whitespace(&a.supports, &b.supports);
            let same_media = media_queries_equal_ignoring_whitespace(&a.queries, &b.queries);

            // If the import conditions are exactly equal, then only keep
            // the later one. The earlier one is redundant. Example:
            //
            //   @import "foo.css" layer(abc) supports(display: flex) screen;
            //   @import "foo.css" layer(abc) supports(display: flex) screen;
            //
            // The later one makes the earlier one redundant.
            if same_supports && same_media {
                continue;
            }

            // If the media conditions are exactly equal and the later one
            // doesn't have any supports conditions, then the later one will
            // apply in all cases where the earlier one applies. Example:
            //
            //   @import "foo.css" layer(abc) supports(display: flex) screen;
            //   @import "foo.css" layer(abc) screen;
            //
            // The later one makes the earlier one redundant.
            if same_media && b.supports.is_empty() {
                continue;
            }

            // If the supports conditions are exactly equal and the later one
            // doesn't have any media conditions, then the later one will
            // apply in all cases where the earlier one applies. Example:
            //
            //   @import "foo.css" layer(abc) supports(display: flex) screen;
            //   @import "foo.css" layer(abc) supports(display: flex);
            //
            // The later one makes the earlier one redundant.
            if same_supports && b.queries.is_empty() {
                continue;
            }
        }

        return false;
    }

    true
}
