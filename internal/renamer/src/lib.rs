//! Port of esbuild's Go package "internal/renamer".

use std::cmp::Reverse;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;

use ast::{Ref, SlotCounts, SymbolMap};
use go_std::FxHashMap as HashMap;
use js_ast::{ScopeId, ScopeTree, SymbolUse};

pub fn compute_reserved_names(module_scopes: &[(&ScopeTree, ScopeId)], symbols: &SymbolMap) -> HashMap<Vec<u8>, u32> {
    // All keywords and strict mode reserved words are reserved names
    // Note: The lexer exposes lookup functions instead of iterable maps.
    #[rustfmt::skip]
    const WORDS: &[&str] = &[
        "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else",
        "enum", "export", "extends", "false", "finally", "for", "function", "if", "import", "in", "instanceof",
        "new", "null", "return", "super", "switch", "this", "throw", "true", "try", "typeof", "var", "void", "while",
        "with", "implements", "interface", "let", "package", "private", "protected", "public", "static", "yield",
    ];
    let mut names = HashMap::with_capacity_and_hasher(WORDS.len(), Default::default());
    for &word in WORDS {
        debug_assert!(js_lexer::keywords(word.as_bytes()).is_some() || js_lexer::strict_mode_reserved_words(word));
        names.insert(word.as_bytes().to_vec(), 1);
    }

    // All unbound symbols must be reserved names
    for &(tree, scope) in module_scopes {
        compute_reserved_names_for_scope(tree, scope, symbols, &mut names);
    }
    names
}

fn compute_reserved_names_for_scope(
    tree: &ScopeTree,
    root: ScopeId,
    symbols: &SymbolMap,
    names: &mut HashMap<Vec<u8>, u32>,
) {
    // Note: Use a work list instead of relying on a growing Go stack for deeply nested scopes.
    let mut pending = Vec::new();
    let mut id = root;
    loop {
        let scope = &tree[id];
        for r in scope.members.values().map(|m| m.r#ref).chain(scope.generated.iter().copied()) {
            let symbol = symbols.get(r);
            if symbol.kind == ast::SymbolUnbound || symbol.flags.has(ast::MUST_NOT_BE_RENAMED) {
                names.insert(symbol.original_name.to_owned(), 1);
            }
        }

        // If there's a direct "eval" somewhere inside the current scope, continue
        // traversing down the scope tree until we find it to get all reserved names
        if scope.contains_direct_eval {
            pending.extend(scope.children.iter().copied().filter(|&child| tree[child].contains_direct_eval));
        }
        let Some(child) = pending.pop() else { break };
        id = child;
    }
}

// Note: Renamers borrow the symbol map and return borrowed names. A caller
// that needs to share one can use Arc<dyn Renamer + 'a> after assignment.
pub trait Renamer: Send + Sync {
    // Note: A name is bytes and not a string because the original name of a symbol can come
    // from a string literal with a lone surrogate, which Go writes as bytes that aren't UTF-8
    fn name_for_symbol(&self, r: Ref) -> &[u8];
}

////////////////////////////////////////////////////////////////////////////////
// noOpRenamer

pub struct NoOpRenamer<'a> {
    symbols: &'a SymbolMap<'a>,
}

pub fn new_no_op_renamer<'a>(symbols: &'a SymbolMap) -> NoOpRenamer<'a> {
    NoOpRenamer { symbols }
}

impl Renamer for NoOpRenamer<'_> {
    fn name_for_symbol(&self, r: Ref) -> &[u8] {
        let r = ast::follow_symbols(self.symbols, r);
        self.symbols.get(r).original_name
    }
}

////////////////////////////////////////////////////////////////////////////////
// MinifyRenamer

#[derive(Default)]
struct SymbolSlot {
    name: String,
    count: AtomicU32,
    needs_capital_for_jsx: AtomicBool, // This is really a bool but needs to be atomic
}

pub struct MinifyRenamer<'a> {
    reserved_names: HashMap<Vec<u8>, u32>,
    slots: [Vec<SymbolSlot>; 4],
    top_level_symbol_to_slot: HashMap<Ref, u32>,
    symbols: &'a SymbolMap<'a>,
}

pub fn new_minify_renamer<'a>(
    symbols: &'a SymbolMap,
    first_top_level_slots: SlotCounts,
    reserved_names: HashMap<Vec<u8>, u32>,
) -> MinifyRenamer<'a> {
    MinifyRenamer {
        symbols,
        reserved_names,
        slots: first_top_level_slots.0.map(|n| (0..n).map(|_| SymbolSlot::default()).collect()),
        top_level_symbol_to_slot: HashMap::default(),
    }
}

impl Renamer for MinifyRenamer<'_> {
    fn name_for_symbol(&self, r: Ref) -> &[u8] {
        // Follow links to get to the underlying symbol
        let r = ast::follow_symbols(self.symbols, r);
        let symbol = self.symbols.get(r);

        // Skip this symbol if the name is pinned
        let ns = symbol.slot_namespace();
        if ns == ast::SlotMustNotBeRenamed {
            return symbol.original_name;
        }

        // Check if it's a nested scope symbol
        let i = symbol.nested_scope_slot;
        let index = if i.is_valid() {
            i.get_index()
        } else if let Some(&index) = self.top_level_symbol_to_slot.get(&r) {
            // If it's not (i.e. it's in a top-level scope), look up the slot
            index
        } else {
            // If we get here, then we're printing a symbol that never had any
            // recorded uses. This is odd but can happen in certain scenarios.
            // For example, code in a branch with dead control flow won't mark
            // any uses but may still be printed. In that case it doesn't matter
            // what name we use since it's dead code.
            return symbol.original_name;
        };
        self.slots[ns as usize][index as usize].name.as_bytes()
    }
}

// The InnerIndex should be stable because the parser for a single file is
// single-threaded and deterministically assigns out InnerIndex values
// sequentially. But the SourceIndex should be unstable because the main thread
// assigns out source index values sequentially to newly-discovered dependencies
// in a multi-threaded producer/consumer relationship. So instead we use the
// index of the source in the DFS order over all entry points for stability.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StableSymbolCount {
    pub stable_source_index: u32,
    pub r#ref: Ref,
    pub count: u32,
}

// This type is just so we can use Go's native sort function
pub type StableSymbolCountArray = Vec<StableSymbolCount>;

impl StableSymbolCount {
    // Note: Use sort_by_key(StableSymbolCount::sort_key) in place of sort.Sort.
    pub fn sort_key(&self) -> (Reverse<u32>, u32, u32) {
        (Reverse(self.count), self.stable_source_index, self.r#ref.inner_index)
    }
}

impl MinifyRenamer<'_> {
    pub fn accumulate_symbol_use_counts(
        &self,
        top_level_symbols: &mut StableSymbolCountArray,
        symbol_uses: &HashMap<Ref, SymbolUse>,
        stable_source_indices: &[u32],
    ) {
        // NOTE: This function is run in parallel. Make sure to avoid data races.
        // Batch counts for the first 64 nested-scope slots on the stack to avoid
        // per-symbol atomic contention and cross-core cache-line bouncing.
        let mut local_counts = [[0u32; 64]; 4];
        let mut has_local = false;
        for (&r, usage) in symbol_uses {
            let mut r = ast::follow_symbols(self.symbols, r);
            let mut symbol = self.symbols.get(r);
            while let Some(alias) = &symbol.namespace_alias {
                r = ast::follow_symbols(self.symbols, alias.namespace_ref);
                symbol = self.symbols.get(r);
            }
            let ns = symbol.slot_namespace();
            if ns == ast::SlotMustNotBeRenamed {
                continue;
            }
            let i = symbol.nested_scope_slot;
            if i.is_valid() {
                let ns_idx = ns as usize;
                let slot_idx = i.get_index() as usize;
                if slot_idx < 64 {
                    local_counts[ns_idx][slot_idx] = local_counts[ns_idx][slot_idx].wrapping_add(usage.count_estimate);
                    has_local = true;
                } else {
                    self.slots[ns_idx][slot_idx].count.fetch_add(usage.count_estimate, Ordering::Relaxed);
                }
                if symbol.flags.has(ast::MUST_START_WITH_CAPITAL_LETTER_FOR_JSX) {
                    self.slots[ns_idx][slot_idx].needs_capital_for_jsx.store(true, Ordering::Relaxed);
                }
                continue;
            }
            top_level_symbols.push(StableSymbolCount {
                stable_source_index: stable_source_indices[r.source_index as usize],
                r#ref: r,
                count: usage.count_estimate,
            });
        }
        if has_local {
            for (ns_idx, counts) in local_counts.iter().enumerate() {
                let slots = &self.slots[ns_idx];
                for (slot_idx, &c) in counts.iter().enumerate() {
                    if c != 0 {
                        slots[slot_idx].count.fetch_add(c, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    pub fn accumulate_symbol_count(
        &self,
        top_level_symbols: &mut StableSymbolCountArray,
        r: Ref,
        count: u32,
        stable_source_indices: &[u32],
    ) {
        // NOTE: This function is run in parallel. Make sure to avoid data races.

        // Follow links to get to the underlying symbol
        let mut r = ast::follow_symbols(self.symbols, r);
        let mut symbol = self.symbols.get(r);
        while let Some(alias) = &symbol.namespace_alias {
            r = ast::follow_symbols(self.symbols, alias.namespace_ref);
            symbol = self.symbols.get(r);
        }

        // Skip this symbol if the name is pinned
        let ns = symbol.slot_namespace();
        if ns == ast::SlotMustNotBeRenamed {
            return;
        }

        // Check if it's a nested scope symbol
        let i = symbol.nested_scope_slot;
        if i.is_valid() {
            // If it is, accumulate the count using a parallel-safe atomic increment
            // Note: The serial phase requires exclusive access after the workers join.
            let slot = &self.slots[ns as usize][i.get_index() as usize];
            slot.count.fetch_add(count, Ordering::Relaxed);
            if symbol.flags.has(ast::MUST_START_WITH_CAPITAL_LETTER_FOR_JSX) {
                slot.needs_capital_for_jsx.store(true, Ordering::Relaxed);
            }
            return;
        }

        // If it's a top-level symbol, defer it to later since we have
        // to allocate slots for these in serial instead of in parallel
        top_level_symbols.push(StableSymbolCount {
            stable_source_index: stable_source_indices[r.source_index as usize],
            r#ref: r,
            count,
        });
    }

    // The parallel part of the symbol count accumulation algorithm above processes
    // nested symbols and generates an array of top-level symbols to process later.
    // After the parallel part has finished, that array of top-level symbols is passed
    // to this function which processes them in serial.
    pub fn allocate_top_level_symbol_slots(&mut self, top_level_symbols: &[StableSymbolCount]) {
        for stable in top_level_symbols {
            let symbol = self.symbols.get(stable.r#ref);
            let slots = &mut self.slots[symbol.slot_namespace() as usize];
            let i = self.top_level_symbol_to_slot.entry(stable.r#ref).or_insert_with(|| {
                let i = slots.len() as u32;
                slots.push(SymbolSlot::default());
                i
            });
            let slot = &mut slots[*i as usize];
            let count = slot.count.get_mut();
            *count = count.wrapping_add(stable.count);
            if symbol.flags.has(ast::MUST_START_WITH_CAPITAL_LETTER_FOR_JSX) {
                *slot.needs_capital_for_jsx.get_mut() = true;
            }
        }
    }

    pub fn assign_names_by_frequency(&mut self, minifier: &ast::NameMinifier) {
        for (ns, slots) in self.slots.iter_mut().enumerate() {
            // Sort symbols by count
            // Note: (Reverse(count), slot) replaces slotAndCountArray and its Go sort methods.
            let mut sorted: Vec<_> =
                slots.iter_mut().enumerate().map(|(i, item)| (Reverse(*item.count.get_mut()), i)).collect();
            sorted.sort();

            // Assign names to symbols
            let mut next_name = 0;
            let mut next = || {
                let name = minifier.number_to_minified_name(next_name);
                next_name += 1;
                name
            };
            for (_, i) in sorted {
                let slot = &mut slots[i];
                let mut name = next();

                // Make sure we never generate a reserved name. We only have to worry
                // about collisions with reserved identifiers for normal symbols, and we
                // only have to worry about collisions with keywords for labels. We do
                // not have to worry about either for private names because they start
                // with a "#" character.
                if ns == ast::SlotDefault as usize {
                    while self.reserved_names.get(name.as_bytes()).copied().unwrap_or_default() != 0 {
                        name = next();
                    }

                    // Make sure names of symbols used in JSX elements start with a capital letter
                    if *slot.needs_capital_for_jsx.get_mut() {
                        while name.as_bytes()[0].is_ascii_lowercase() {
                            name = next();
                        }
                    }
                } else if ns == ast::SlotLabel as usize {
                    while js_lexer::keywords(name.as_bytes()).is_some() {
                        name = next();
                    }
                }

                // Private names must be prefixed with "#"
                if ns == ast::SlotPrivateName as usize {
                    name.insert(0, '#');
                }
                slot.name = name;
            }
        }
    }
}

// Returns the number of nested slots
pub fn assign_nested_scope_slots(tree: &ScopeTree, module_scope: ScopeId, symbols: &mut [ast::Symbol]) -> SlotCounts {
    let module_scope = &tree[module_scope];
    let top_level = || module_scope.members.values().map(|m| m.r#ref).chain(module_scope.generated.iter().copied());

    // Temporarily set the nested scope slots of top-level symbols to valid so
    // they aren't renamed in nested scopes. This prevents us from accidentally
    // assigning nested scope slots to variables declared using "var" in a nested
    // scope that are actually hoisted up to the module scope to become a top-
    // level symbol.
    let valid_slot = ast::make_index32(1);
    for r in top_level() {
        symbols[r.inner_index as usize].nested_scope_slot = valid_slot;
    }

    // Assign nested scope slots independently for each nested scope
    let mut slot_counts = SlotCounts::default();
    let mut pending = Vec::new();
    let mut sorted_members = Vec::new();
    for &child in &module_scope.children {
        pending.push((child, SlotCounts::default()));
        // Note: Fold the recursive UnionMax into a running maximum. Each child
        // inherits its parent's counts, never the counts of a preceding sibling.
        while let Some((id, mut slot)) = pending.pop() {
            let scope = &tree[id];
            assign_nested_scope_slots_helper(scope, symbols, &mut slot, &mut sorted_members);
            slot_counts.union_max(slot);

            // Assign slots for the symbols of child scopes
            pending.extend(scope.children.iter().rev().map(|&id| (id, slot)));
        }
    }

    // Then set the nested scope slots of top-level symbols back to zero. Top-
    // level symbols are not supposed to have nested scope slots.
    for r in top_level() {
        symbols[r.inner_index as usize].nested_scope_slot = ast::Index32::default();
    }
    slot_counts
}

fn assign_nested_scope_slots_helper(
    scope: &js_ast::Scope,
    symbols: &mut [ast::Symbol],
    slot: &mut SlotCounts,
    sorted_members: &mut Vec<u32>,
) {
    // Sort member map keys for determinism
    sorted_members.clear();
    sorted_members.extend(scope.members.values().map(|member| member.r#ref.inner_index));
    sorted_members.sort();

    // Assign slots for this scope's symbols. Only do this if the slot is
    // not already assigned. Nested scopes have copies of symbols from parent
    // scopes and we want to use the slot from the parent scope, not child scopes.
    for inner_index in sorted_members.iter().copied().chain(scope.generated.iter().map(|r| r.inner_index)) {
        let symbol = &mut symbols[inner_index as usize];
        let ns = symbol.slot_namespace();
        if ns != ast::SlotMustNotBeRenamed && !symbol.nested_scope_slot.is_valid() {
            let next = &mut slot.0[ns as usize];
            symbol.nested_scope_slot = ast::make_index32(*next);
            *next += 1;
        }
    }

    // Labels are always declared in a nested scope, so we don't need to check.
    if scope.label.r#ref != ast::INVALID_REF {
        let symbol = &mut symbols[scope.label.r#ref.inner_index as usize];
        let next = &mut slot.0[ast::SlotLabel as usize];
        symbol.nested_scope_slot = ast::make_index32(*next);
        *next += 1;
    }
}

////////////////////////////////////////////////////////////////////////////////
// NumberRenamer

// Note: OnceLock makes both levels of lazy initialization safe even when a
// link crosses a file boundary. Unused files need no per-symbol storage.
type SourceNames = OnceLock<Box<[OnceLock<Box<[u8]>>]>>;

pub struct NumberRenamer<'a> {
    symbols: &'a SymbolMap<'a>,
    root: NumberScope,
    names: Vec<SourceNames>,
}

// Note: The root takes ownership of the reserved map. As in the linker,
// top-level naming mutates it and nested scopes then only read it.
pub fn new_number_renamer<'a>(symbols: &'a SymbolMap, reserved_names: HashMap<Vec<u8>, u32>) -> NumberRenamer<'a> {
    NumberRenamer {
        symbols,
        names: symbols.symbols_for_source.iter().map(|_| OnceLock::new()).collect(),
        root: NumberScope { name_counts: reserved_names },
    }
}

impl Renamer for NumberRenamer<'_> {
    fn name_for_symbol(&self, r: Ref) -> &[u8] {
        let r = ast::follow_symbols(self.symbols, r);
        if let Some(inner) = self.names[r.source_index as usize].get() {
            if let Some(name) = inner[r.inner_index as usize].get() {
                return name;
            }
        }
        self.symbols.get(r).original_name
    }
}

impl NumberRenamer<'_> {
    pub fn add_top_level_symbol(&mut self, r: Ref) {
        self.root.assign_name(self.symbols, &self.names, r, &|_| false);
    }
}

impl NumberScope {
    fn assign_name(
        &mut self,
        symbols: &SymbolMap,
        names: &[SourceNames],
        r: Ref,
        used_by_parent: &impl Fn(&[u8]) -> bool,
    ) {
        let r = ast::follow_symbols(symbols, r);
        let source = r.source_index as usize;
        let inner = r.inner_index as usize;

        // Don't rename the same symbol more than once
        if names[source].get().is_some_and(|row| row[inner].get().is_some()) {
            return;
        }

        // Don't rename unbound symbols, symbols marked as reserved names, labels, or private names
        // Note: Despite the comment above, Go does rename private names.
        let symbol = symbols.get(r);
        let ns = symbol.slot_namespace();
        if ns != ast::SlotDefault && ns != ast::SlotPrivateName {
            return;
        }

        // Store the new name
        let row = names[source].get_or_init(|| {
            // Note: This should not be a data race even though this method is run from
            // multiple threads. The parallel part only looks at symbols defined in
            // nested scopes, and those can only ever be accessed from within the file.
            // References to those symbols should never spread across files.
            //
            // While we could avoid the data race by densely preallocating the entire
            // "names" array ahead of time, that will waste a lot more memory for
            // builds that make heavy use of code splitting and have many chunks. Doing
            // things lazily like this means we use less memory but still stay safe.
            symbols.symbols_for_source[source].iter().map(|_| OnceLock::new()).collect()
        });
        row[inner].get_or_init(|| {
            // Make sure names of symbols used in JSX elements start with a capital letter
            let mut original_name = symbol.original_name.to_owned();
            if symbol.flags.has(ast::MUST_START_WITH_CAPITAL_LETTER_FOR_JSX) && original_name[0].is_ascii_lowercase() {
                original_name[..1].make_ascii_uppercase();
            }

            // Compute a new name
            self.find_unused_name(original_name, ns, used_by_parent).into_boxed_slice()
        });
    }
}

impl NumberRenamer<'_> {
    fn assign_names_in_scope(
        &self,
        scope: &js_ast::Scope,
        source_index: u32,
        parents: &[NumberScope],
        sorted: &mut Vec<u32>,
    ) -> NumberScope {
        let mut s = NumberScope::default();
        let used_by_parent = |name: &[u8]| {
            parents.iter().rev().any(|p| p.name_counts.contains_key(name)) || self.root.name_counts.contains_key(name)
        };
        if !scope.members.is_empty() {
            // Sort member map keys for determinism, reusing a shared memory buffer
            sorted.clear();
            sorted.extend(scope.members.values().map(|member| member.r#ref.inner_index));
            sorted.sort();

            // Rename all user-defined symbols in this scope
            for &inner_index in sorted.iter() {
                s.assign_name(self.symbols, &self.names, Ref { source_index, inner_index }, &used_by_parent);
            }
        }

        // Also rename all generated symbols in this scope
        for &r in &scope.generated {
            s.assign_name(self.symbols, &self.names, r, &used_by_parent);
        }
        s
    }

    fn assign_names_recursive(&self, tree: &ScopeTree, roots: &[ScopeId], source_index: u32) {
        let mut sorted = Vec::new();
        // Note: A stack of name maps replaces the parent pointers. Record a
        // depth for each pending sibling so even branching trees are stack-safe.
        let mut parents = Vec::new();
        let mut pending = Vec::new();
        for &root in roots {
            pending.push((root, 0));
            while let Some((mut id, depth)) = pending.pop() {
                parents.truncate(depth);

                // For performance in extreme cases (e.g. 10,000 nested scopes), traversing
                // through singly-nested scopes uses iteration instead of recursion
                loop {
                    let scope = &tree[id];
                    if !scope.members.is_empty() || !scope.generated.is_empty() {
                        // For performance in extreme cases (e.g. 10,000 nested scopes), only
                        // allocate a scope when it's necessary. I'm not quite sure why allocating
                        // one scope per level is so much overhead. It's not that many objects.
                        // Or at least there are already that many objects for the AST that we're
                        // traversing, so I don't know why 80% of the time in these extreme cases
                        // is taken by this function (if we don't avoid this allocation).
                        parents.push(self.assign_names_in_scope(scope, source_index, &parents, &mut sorted));
                    }
                    if let [child] = scope.children.as_slice() {
                        id = *child;
                    } else {
                        // Symbols in child scopes may also have to be renamed to avoid conflicts
                        pending.extend(scope.children.iter().rev().map(|&child| (child, parents.len())));
                        break;
                    }
                }
            }
        }
    }

    pub fn assign_names_by_scope(&mut self, nested_scopes: &HashMap<u32, (&ScopeTree, &[ScopeId])>) {
        // Rename nested scopes from separate files in parallel
        // Note: Bound the number of native threads instead of spawning a
        // goroutine per file. WebAssembly runs this pass on the calling thread.
        let jobs: Vec<_> = nested_scopes
            .iter()
            .filter(|(_, (_, roots))| !roots.is_empty())
            .map(|(&source, &(tree, roots))| (source, tree, roots))
            .collect();
        if jobs.is_empty() {
            return;
        }
        let workers = if jobs.len() == 1 || cfg!(target_family = "wasm") {
            1
        } else {
            std::thread::available_parallelism().map_or(1, usize::from)
        };
        let run = |chunk: &[(u32, &ScopeTree, &[ScopeId])]| {
            for &(source, tree, scopes) in chunk {
                self.assign_names_recursive(tree, scopes, source);
            }
        };
        if workers == 1 {
            run(&jobs);
        } else {
            std::thread::scope(|threads| {
                let mut chunks = jobs.chunks(jobs.len().div_ceil(workers));
                let first = chunks.next().unwrap();
                for chunk in chunks {
                    threads.spawn(move || run(chunk));
                }
                run(first);
            });
        }
    }
}

#[derive(Default)]
struct NumberScope {
    // This is used as a set of used names in this scope. This also maps the name
    // to the number of times the name has experienced a collision. When a name
    // collides with an already-used name, we need to rename it. This is done by
    // incrementing a number at the end until the name is unused. We save the
    // count here so that subsequent collisions can start counting from where the
    // previous collision ended instead of having to start counting from 1.
    name_counts: HashMap<Vec<u8>, u32>,
}

#[derive(PartialEq, Eq)]
enum NameUse {
    Unused,
    Used,
    UsedInSameScope,
}

impl NumberScope {
    fn find_name_use(&self, name: &[u8], used_by_parent: &impl Fn(&[u8]) -> bool) -> NameUse {
        if self.name_counts.contains_key(name) {
            NameUse::UsedInSameScope
        } else if used_by_parent(name) {
            NameUse::Used
        } else {
            NameUse::Unused
        }
    }

    fn find_unused_name(
        &mut self,
        mut name: Vec<u8>,
        ns: ast::SlotNamespace,
        used_by_parent: &impl Fn(&[u8]) -> bool,
    ) -> Vec<u8> {
        // We may not have a valid identifier if this is an internally-constructed name
        if ns == ast::SlotPrivateName {
            let id = &name[1..];
            if !js_ast::is_identifier(id) {
                name = js_ast::force_valid_identifier("#", id).into_bytes();
            }
        } else if !js_ast::is_identifier(&name) {
            name = js_ast::force_valid_identifier("", &name).into_bytes();
        }

        let usage = self.find_name_use(&name, used_by_parent);
        if usage != NameUse::Unused {
            // If the name is already in use, generate a new name by appending a number
            let mut tries = 1;
            if usage == NameUse::UsedInSameScope {
                // To avoid O(n^2) behavior, the number must start off being the number
                // that we used last time there was a collision with this name. Otherwise
                // if there are many collisions with the same name, each name collision
                // would have to increment the counter past all previous name collisions
                // which is a O(n^2) time algorithm. Only do this if this symbol comes
                // from the same scope as the previous one since sibling scopes can reuse
                // the same name without problems.
                tries = self.name_counts[&name];
            }
            let prefix = name;

            // Keep incrementing the number until the name is unused
            loop {
                tries = tries.wrapping_add(1);
                name = prefix.clone();
                name.extend_from_slice((tries as isize).to_string().as_bytes());

                // Make sure this new name is unused
                if self.find_name_use(&name, used_by_parent) == NameUse::Unused {
                    // Store the count so we can start here next time instead of starting
                    // from 1. This means we avoid O(n^2) behavior.
                    if usage == NameUse::UsedInSameScope {
                        self.name_counts.insert(prefix, tries);
                    }
                    break;
                }
            }
        }

        // Each name starts off with a count of 1 so that the first collision with
        // "name" is called "name2"
        self.name_counts.insert(name.clone(), 1);
        name
    }
}

////////////////////////////////////////////////////////////////////////////////
// ExportRenamer

#[derive(Default)]
pub struct ExportRenamer {
    used: HashMap<Vec<u8>, u32>,
    count: usize,
}

impl ExportRenamer {
    pub fn next_renamed_name(&mut self, name: &[u8]) -> Vec<u8> {
        let mut tries = 1;
        let mut result;
        if let Some(&count) = self.used.get(name) {
            tries = count;
            loop {
                tries = tries.wrapping_add(1);
                result = name.to_vec();
                result.extend_from_slice((tries as isize).to_string().as_bytes());
                if !self.used.contains_key(&result) {
                    break;
                }
            }
        } else {
            result = name.to_owned();
        }
        self.used.insert(result.clone(), tries);
        result
    }

    pub fn next_minified_name(&mut self) -> String {
        static MINIFIER: std::sync::LazyLock<ast::NameMinifier> =
            std::sync::LazyLock::new(ast::default_name_minifier_js);
        let name = MINIFIER.number_to_minified_name(self.count);
        self.count += 1;
        name
    }
}
