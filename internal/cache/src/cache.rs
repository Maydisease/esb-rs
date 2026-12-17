//! Port of esbuild's "internal/cache/cache.go".

use std::collections::HashMap;
use std::sync::Mutex;

use logger::Path;

use crate::{CSSCache, FSCache, JSCache, JSONCache};

// This is a cache of the parsed contents of a set of files. The idea is to be
// able to reuse the results of parsing between builds and make subsequent
// builds faster by avoiding redundant parsing work. This only works if:
//
//   - The AST information in the cache must be considered immutable. There is
//     no way to enforce this in Go, but please be disciplined about this. The
//     ASTs are shared in between builds. Any information that must be mutated
//     in the AST during a build must be done on a shallow clone of the data if
//     the mutation happens after parsing (i.e. a clone that clones everything
//     that will be mutated and shares only the parts that won't be mutated).
//
//   - The information in the cache must not depend at all on the contents of
//     any file other than the file being cached. Invalidating an entry in the
//     cache does not also invalidate any entries that depend on that file, so
//     caching information that depends on other files can result in incorrect
//     results due to reusing stale data. For example, do not "bake in" some
//     value imported from another file.
//
//   - Cached ASTs must only be reused if the parsing options are identical
//     between builds. For example, it would be bad if the AST parser depended
//     on options inherited from a nearby "package.json" file but those options
//     were not part of the cache key. Then the cached AST could incorrectly be
//     reused even if the contents of that "package.json" file have changed.
#[derive(Debug)]
pub struct CacheSet {
    pub fs_cache: FSCache,
    pub css_cache: CSSCache,
    pub json_cache: JSONCache,
    pub js_cache: JSCache,
    pub source_index_cache: SourceIndexCache,
}

pub fn make_cache_set() -> CacheSet {
    CacheSet {
        fs_cache: FSCache::new(),
        css_cache: CSSCache::new(),
        json_cache: JSONCache::new(),
        js_cache: JSCache::new(),
        source_index_cache: SourceIndexCache::new(),
    }
}

#[derive(Debug)]
pub struct SourceIndexCache {
    state: Mutex<SourceIndexCacheState>,
}

#[derive(Debug)]
struct SourceIndexCacheState {
    glob_entries: HashMap<u64, u32>,
    entries: HashMap<SourceIndexKey, u32>,
    next_source_index: u32,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SourceIndexKind {
    SourceIndexNormal = 0,
    SourceIndexJSStubForCSS = 1,
}

pub use SourceIndexKind::*;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct SourceIndexKey {
    path: Path,
    kind: SourceIndexKind,
}

impl Default for SourceIndexCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceIndexCache {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(SourceIndexCacheState {
                glob_entries: HashMap::new(),
                entries: HashMap::new(),
                next_source_index: runtime::SOURCE_INDEX + 1,
            }),
        }
    }

    pub fn len_hint(&self) -> u32 {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());

        // Add some extra room at the end for a new file or two without reallocating
        const SOME_EXTRA_ROOM: u32 = 16;
        state.next_source_index + SOME_EXTRA_ROOM
    }

    pub fn get(&self, path: Path, kind: SourceIndexKind) -> u32 {
        let key = SourceIndexKey { path, kind };
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(&source_index) = state.entries.get(&key) {
            return source_index;
        }
        let source_index = state.next_source_index;
        state.next_source_index += 1;
        state.entries.insert(key, source_index);
        source_index
    }

    pub fn get_glob(&self, parent_source_index: u32, glob_index: u32) -> u32 {
        let key = ((parent_source_index as u64) << 32) | (glob_index as u64);
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(&source_index) = state.glob_entries.get(&key) {
            return source_index;
        }
        let source_index = state.next_source_index;
        state.next_source_index += 1;
        state.glob_entries.insert(key, source_index);
        source_index
    }
}

// TODO: Wire JSCache::parse in cache_ast.rs once js_parser::parse (visit + lowering pass) is ported.
