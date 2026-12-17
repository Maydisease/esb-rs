//! Port of esbuild's "internal/cache/cache_ast.go".

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use arena::{ArenaValue, Frozen};
use logger::{new_defer_log, DeferLogAll, Log, Msg, Path, Source};

// This cache intends to avoid unnecessarily re-parsing files in subsequent
// builds. For a given path, parsing can be avoided if the contents of the file
// and the options for the parser are the same as last time. Even if the
// contents of the file are the same, the options for the parser may have
// changed if they depend on some other file ("package.json" for example).
//
// This cache checks if the file contents have changed even though we have
// the ability to detect if a file has changed on the file system by reading
// its metadata. First of all, if the file contents are cached then they should
// be the same pointer, which makes the comparison trivial. Also we want to
// cache the AST for plugins in the common case that the plugin output stays
// the same.

////////////////////////////////////////////////////////////////////////////////
// CSS

/// Type marker for a frozen [`css_ast::AST`] stored in [`CSSCache`].
pub struct CachedCSS;

// SAFETY: `css_ast::AST<'a>` has uniform layout across lifetimes and contains
// no interior mutability.
unsafe impl ArenaValue for CachedCSS {
    type Value<'a> = css_ast::AST<'a>;
}

#[derive(Default, Debug)]
pub struct CSSCache {
    entries: Mutex<HashMap<Path, Arc<CssCacheEntry>>>,
}

#[derive(Debug)]
struct CssCacheEntry {
    source: Source,
    msgs: Vec<Msg>,
    ast: Arc<Frozen<CachedCSS>>,
    options: css_parser::Options,
}

impl CSSCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn parse(&self, log: &Log, source: &Source, options: css_parser::Options) -> Arc<Frozen<CachedCSS>> {
        // Check the cache
        let entry = {
            let entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
            entries.get(&source.key_path).cloned()
        };

        // Cache hit
        if let Some(entry) = entry {
            if entry.source == *source && entry.options == options {
                for msg in &entry.msgs {
                    log.add_msg(msg.clone());
                }
                return Arc::clone(&entry.ast);
            }
        }

        // Cache miss
        let temp_log = new_defer_log(DeferLogAll, log.overrides.clone());
        let opts_for_parse = options.clone();
        let ast =
            Arc::new(Frozen::<CachedCSS>::new(|alloc| css_parser::parse(alloc, &temp_log, source, opts_for_parse)));
        let msgs = temp_log.done();
        for msg in &msgs {
            log.add_msg(msg.clone());
        }

        // Create the cache entry
        let entry = Arc::new(CssCacheEntry { source: source.clone(), options, ast: Arc::clone(&ast), msgs });

        // Save for next time
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        entries.insert(source.key_path.clone(), entry);
        ast
    }
}

////////////////////////////////////////////////////////////////////////////////
// JSON

/// Type marker for a frozen [`js_ast::Expr`] stored in [`JSONCache`].
pub struct CachedJSON;

// SAFETY: `js_ast::Expr<'a>` has uniform layout across lifetimes and contains
// no interior mutability.
unsafe impl ArenaValue for CachedJSON {
    type Value<'a> = js_ast::Expr<'a>;
}

#[derive(Default, Debug)]
pub struct JSONCache {
    entries: Mutex<HashMap<Path, Arc<JsonCacheEntry>>>,
}

#[derive(Debug)]
struct JsonCacheEntry {
    expr: Arc<Frozen<CachedJSON>>,
    msgs: Vec<Msg>,
    source: Source,
    options: js_parser::JSONOptions,
    ok: bool,
}

impl JSONCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn parse(
        &self,
        log: &Log,
        source: &Source,
        options: js_parser::JSONOptions,
    ) -> (Arc<Frozen<CachedJSON>>, bool) {
        // Check the cache
        let entry = {
            let entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
            entries.get(&source.key_path).cloned()
        };

        // Cache hit
        if let Some(entry) = entry {
            if entry.source == *source && entry.options == options {
                for msg in &entry.msgs {
                    log.add_msg(msg.clone());
                }
                return (Arc::clone(&entry.expr), entry.ok);
            }
        }

        // Cache miss
        let temp_log = new_defer_log(DeferLogAll, log.overrides.clone());
        let opts_for_parse = options.clone();
        let mut ok = false;
        let expr = Arc::new(Frozen::<CachedJSON>::new(|alloc| {
            let (e, parsed_ok) = js_parser::parse_json(alloc, temp_log.clone(), source, opts_for_parse);
            ok = parsed_ok;
            e
        }));
        let msgs = temp_log.done();
        for msg in &msgs {
            log.add_msg(msg.clone());
        }

        // Create the cache entry
        let entry = Arc::new(JsonCacheEntry { source: source.clone(), options, expr: Arc::clone(&expr), ok, msgs });

        // Save for next time
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        entries.insert(source.key_path.clone(), entry);
        (expr, ok)
    }
}

////////////////////////////////////////////////////////////////////////////////
// JS

/// Type marker for a frozen [`js_ast::AST`] stored in [`JSCache`].
pub struct CachedJS;

// SAFETY: `js_ast::AST<'a>` has uniform layout across lifetimes and contains
// no interior mutability.
unsafe impl ArenaValue for CachedJS {
    type Value<'a> = js_ast::AST<'a>;
}

#[derive(Default, Debug)]
pub struct JSCache {
    entries: Mutex<HashMap<Path, Arc<JsCacheEntry>>>,
}

struct JsCacheEntry {
    source: Source,
    msgs: Vec<Msg>,
    options: Frozen<js_parser::CachedOptions>,
    ast: Arc<Frozen<CachedJS>>,
    ok: bool,
}

impl std::fmt::Debug for JsCacheEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsCacheEntry")
            .field("source", &self.source)
            .field("msgs", &self.msgs)
            .field("ok", &self.ok)
            .finish_non_exhaustive()
    }
}

impl JSCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn parse(&self, log: &Log, source: &Source, options: &js_parser::Options<'_>) -> (Arc<Frozen<CachedJS>>, bool) {
        // Check the cache
        let entry = {
            let entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
            entries.get(&source.key_path).cloned()
        };

        // Cache hit
        if let Some(entry) = entry {
            if entry.source == *source && entry.options.get().equal(options) {
                for msg in &entry.msgs {
                    log.add_msg(msg.clone());
                }
                return (Arc::clone(&entry.ast), entry.ok);
            }
        }

        // Cache miss
        let temp_log = new_defer_log(DeferLogAll, log.overrides.clone());
        let mut ok = false;
        let ast = Arc::new(Frozen::<CachedJS>::new_with(
            (source.clone(), options.injected_files().to_vec(), options.drop_labels().to_vec()),
            |alloc, (src, injected_files, drop_labels)| {
                let opts = options.clone_in_with(alloc, injected_files, drop_labels);
                let (tree, parsed_ok) = js_parser::parse(alloc, temp_log.clone(), src, opts);
                ok = parsed_ok;
                tree
            },
        ));
        let msgs = temp_log.done();
        for msg in &msgs {
            log.add_msg(msg.clone());
        }

        // Create the cache entry
        let entry = Arc::new(JsCacheEntry {
            source: source.clone(),
            options: options.to_frozen(),
            ast: Arc::clone(&ast),
            ok,
            msgs,
        });

        // Save for next time
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        entries.insert(source.key_path.clone(), entry);
        (ast, ok)
    }
}
