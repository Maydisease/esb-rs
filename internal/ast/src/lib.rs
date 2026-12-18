//! Port of esbuild's Go package "internal/ast".
//!
//! This file contains data structures that are used with the AST packages for
//! both JavaScript and CSS. This helps the bundler treat both AST formats in
//! a somewhat format-agnostic manner.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use go_std::go_flags;

// Go constants are package-level names (e.g. "ast.ImportStmt"). Enum variants
// keep their Go names and are re-exported here so that they can be referred
// to the same way (e.g. "ast::ImportStmt").
pub use AssertOrWithKeyword::*;
pub use ImportItemStatus::*;
pub use ImportKind::*;
pub use ImportPhase::*;
pub use SlotNamespace::*;
pub use SymbolKind::*;

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum ImportKind {
    /// An entry point provided by the user
    #[default]
    ImportEntryPoint,

    /// An ES6 import or re-export statement
    ImportStmt,

    /// A call to "require()"
    ImportRequire,

    /// An "import()" expression with a string argument
    ImportDynamic,

    /// A call to "require.resolve()"
    ImportRequireResolve,

    /// A CSS "@import" rule
    ImportAt,

    /// A CSS "composes" declaration
    ImportComposesFrom,

    /// A CSS "url(...)" token
    ImportURL,
}

impl ImportKind {
    pub fn string_for_metafile(self) -> &'static str {
        match self {
            ImportStmt => "import-statement",
            ImportRequire => "require-call",
            ImportDynamic => "dynamic-import",
            ImportRequireResolve => "require-resolve",
            ImportAt => "import-rule",
            ImportComposesFrom => "composes-from",
            ImportURL => "url-token",
            ImportEntryPoint => "entry-point",
        }
    }

    pub fn is_from_css(self) -> bool {
        matches!(self, ImportAt | ImportComposesFrom | ImportURL)
    }

    pub fn must_resolve_to_css(self) -> bool {
        matches!(self, ImportAt | ImportComposesFrom)
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum ImportPhase {
    #[default]
    EvaluationPhase,

    /// See: https://github.com/tc39/proposal-defer-import-eval
    DeferPhase,

    /// See: https://github.com/tc39/proposal-source-phase-imports
    SourcePhase,
}

go_flags! {
    pub struct ImportRecordFlags(u16);

    /// Sometimes the parser creates an import record and decides it isn't needed.
    /// For example, TypeScript code may have import statements that later turn
    /// out to be type-only imports after analyzing the whole file.
    const IS_UNUSED = 1 << 0;

    /// If this is true, the import contains syntax like "* as ns". This is used
    /// to determine whether modules that have no exports need to be wrapped in a
    /// CommonJS wrapper or not.
    const CONTAINS_IMPORT_STAR = 1 << 1;

    /// If this is true, the import contains an import for the alias "default",
    /// either via the "import x from" or "import {default as x} from" syntax.
    const CONTAINS_DEFAULT_ALIAS = 1 << 2;

    /// If this is true, the import contains an import for the alias "__esModule",
    /// via the "import {__esModule} from" syntax.
    const CONTAINS_ES_MODULE_ALIAS = 1 << 3;

    /// If true, this "export * from 'path'" statement is evaluated at run-time by
    /// calling the "__reExport()" helper function
    const CALLS_RUN_TIME_RE_EXPORT_FN = 1 << 4;

    /// Tell the printer to wrap this call to "require()" in "__toESM(...)"
    const WRAP_WITH_TO_ESM = 1 << 5;

    /// Tell the printer to wrap this ESM exports object in "__toCJS(...)"
    const WRAP_WITH_TO_CJS = 1 << 6;

    /// Tell the printer to use the runtime "__require()" instead of "require()"
    const CALL_RUNTIME_REQUIRE = 1 << 7;

    /// True for the following cases:
    ///
    ///   try { require('x') } catch { handle }
    ///   try { await import('x') } catch { handle }
    ///   try { require.resolve('x') } catch { handle }
    ///   import('x').catch(handle)
    ///   import('x').then(_, handle)
    ///
    /// In these cases we shouldn't generate an error if the path could not be
    /// resolved.
    const HANDLES_IMPORT_ERRORS = 1 << 8;

    /// If true, this was originally written as a bare "import 'file'" statement
    const WAS_ORIGINALLY_BARE_IMPORT = 1 << 9;

    /// If true, this import can be removed if it's unused
    const IS_EXTERNAL_WITHOUT_SIDE_EFFECTS = 1 << 10;

    /// If true, "assert { type: 'json' }" was present
    const ASSERT_TYPE_JSON = 1 << 11;

    /// If true, do not generate "external": true in the metafile
    const SHOULD_NOT_BE_EXTERNAL_IN_METAFILE = 1 << 12;

    /// CSS "@import" of an empty file should be removed
    const WAS_LOADED_WITH_EMPTY_LOADER = 1 << 13;

    /// Unique keys are randomly-generated strings that are used to replace paths
    /// in the source code after it's printed. These must not ever be split apart.
    const CONTAINS_UNIQUE_KEY = 1 << 14;
}

#[derive(Clone, Default, Debug)]
pub struct ImportRecord {
    // These are pointers in Go, so copies of an import record share them
    pub assert_or_with: Option<Arc<ImportAssertOrWith>>,
    pub glob_pattern: Option<Arc<GlobPattern>>,
    pub path: logger::Path,
    pub range: logger::Range,

    /// If the "HandlesImportErrors" flag is present, then this is the location
    /// of the error handler. This is used for error reporting.
    pub error_handler_loc: logger::Loc,

    /// The resolved source index for an internal import (within the bundle) or
    /// invalid for an external import (not included in the bundle)
    pub source_index: Index32,

    /// Files imported via the "copy" loader use this instead of "SourceIndex"
    /// because they are sort of like external imports, and are not bundled.
    pub copy_source_index: Index32,

    pub flags: ImportRecordFlags,
    pub phase: ImportPhase,
    pub kind: ImportKind,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum AssertOrWithKeyword {
    #[default]
    AssertKeyword,
    WithKeyword,
}

impl AssertOrWithKeyword {
    pub fn string(self) -> &'static str {
        if self == AssertKeyword {
            return "assert";
        }
        "with"
    }
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct ImportAssertOrWith {
    pub entries: Vec<AssertOrWithEntry>,
    pub keyword_loc: logger::Loc,
    pub inner_open_brace_loc: logger::Loc,
    pub inner_close_brace_loc: logger::Loc,
    pub outer_open_brace_loc: logger::Loc,
    pub outer_close_brace_loc: logger::Loc,
    pub keyword: AssertOrWithKeyword,
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct AssertOrWithEntry {
    pub key: Vec<u16>,   // An identifier or a string
    pub value: Vec<u16>, // Always a string
    pub key_loc: logger::Loc,
    pub value_loc: logger::Loc,
    pub prefer_quoted_key: bool,
}

pub fn find_assert_or_with_entry<'a>(assertions: &'a [AssertOrWithEntry], name: &str) -> Option<&'a AssertOrWithEntry> {
    assertions.iter().find(|assertion| helpers::utf16_equals_string(&assertion.key, name))
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct GlobPattern {
    pub parts: Vec<helpers::GlobPart>,
    pub export_alias: String,
    pub kind: ImportKind,
}

/// This stores a 32-bit index where the zero value is an invalid index. This is
/// a better alternative to storing the index as a pointer since that has the
/// same properties but takes up more space and costs an extra pointer traversal.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Index32 {
    flipped_bits: u32,
}

#[inline]
pub const fn make_index32(index: u32) -> Index32 {
    Index32 { flipped_bits: !index }
}

impl Index32 {
    #[inline]
    pub const fn is_valid(self) -> bool {
        self.flipped_bits != 0
    }

    #[inline]
    pub const fn get_index(self) -> u32 {
        !self.flipped_bits
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum SymbolKind {
    /// An unbound symbol is one that isn't declared in the file it's referenced
    /// in. For example, using "window" without declaring it will be unbound.
    #[default]
    SymbolUnbound,

    /// This has special merging behavior. You're allowed to re-declare these
    /// symbols more than once in the same scope. These symbols are also hoisted
    /// out of the scope they are declared in to the closest containing function
    /// or module scope. These are the symbols with this kind:
    ///
    /// - Function arguments
    /// - Function statements
    /// - Variables declared using "var"
    ///
    SymbolHoisted,
    SymbolHoistedFunction,

    /// There's a weird special case where catch variables declared using a simple
    /// identifier (i.e. not a binding pattern) block hoisted variables instead of
    /// becoming an error:
    ///
    ///   var e = 0;
    ///   try { throw 1 } catch (e) {
    ///     print(e) // 1
    ///     var e = 2
    ///     print(e) // 2
    ///   }
    ///   print(e) // 0 (since the hoisting stops at the catch block boundary)
    ///
    /// However, other forms are still a syntax error:
    ///
    ///   try {} catch (e) { let e }
    ///   try {} catch ({e}) { var e }
    ///
    /// This symbol is for handling this weird special case.
    SymbolCatchIdentifier,

    /// Generator and async functions are not hoisted, but still have special
    /// properties such as being able to overwrite previous functions with the
    /// same name
    SymbolGeneratorOrAsyncFunction,

    /// This is the special "arguments" variable inside functions
    SymbolArguments,

    /// Classes can merge with TypeScript namespaces.
    SymbolClass,

    /// Class names are not allowed to be referenced by computed property keys
    SymbolClassInComputedPropertyKey,

    /// A class-private identifier (i.e. "#foo").
    SymbolPrivateField,
    SymbolPrivateMethod,
    SymbolPrivateGet,
    SymbolPrivateSet,
    SymbolPrivateGetSetPair,
    SymbolPrivateStaticField,
    SymbolPrivateStaticMethod,
    SymbolPrivateStaticGet,
    SymbolPrivateStaticSet,
    SymbolPrivateStaticGetSetPair,

    /// Labels are in their own namespace
    SymbolLabel,

    /// TypeScript enums can merge with TypeScript namespaces and other TypeScript
    /// enums.
    SymbolTSEnum,

    /// TypeScript namespaces can merge with classes, functions, TypeScript enums,
    /// and other TypeScript namespaces.
    SymbolTSNamespace,

    /// In TypeScript, imports are allowed to silently collide with symbols within
    /// the module. Presumably this is because the imports may be type-only.
    SymbolImport,

    /// Assigning to a "const" symbol will throw a TypeError at runtime
    SymbolConst,

    /// Injected symbols can be overridden by provided defines
    SymbolInjected,

    /// Properties can optionally be renamed to shorter names
    SymbolMangledProp,

    /// CSS identifiers that are never renamed
    SymbolGlobalCSS,

    /// CSS identifiers that are renamed to be unique to the file they are in
    SymbolLocalCSS,

    /// This annotates all other symbols that don't have special behavior
    SymbolOther,
}

impl SymbolKind {
    pub fn is_private(self) -> bool {
        self >= SymbolPrivateField && self <= SymbolPrivateStaticGetSetPair
    }

    pub fn is_hoisted(self) -> bool {
        self == SymbolHoisted || self == SymbolHoistedFunction
    }

    pub fn is_hoisted_or_function(self) -> bool {
        self.is_hoisted() || self == SymbolGeneratorOrAsyncFunction
    }

    pub fn is_function(self) -> bool {
        self == SymbolHoistedFunction || self == SymbolGeneratorOrAsyncFunction
    }

    pub fn is_unbound_or_injected(self) -> bool {
        self == SymbolUnbound || self == SymbolInjected
    }
}

pub const INVALID_REF: Ref = Ref { source_index: !0, inner_index: !0 };

/// Files are parsed in parallel for speed. We want to allow each parser to
/// generate symbol IDs that won't conflict with each other. We also want to be
/// able to quickly merge symbol tables from all files into one giant symbol
/// table.
///
/// We can accomplish both goals by giving each symbol ID two parts: a source
/// index that is unique to the parser goroutine, and an inner index that
/// increments as the parser generates new symbol IDs. Then a symbol map can
/// be an array of arrays indexed first by source index, then by inner index.
/// The maps can be merged quickly by creating a single outer array containing
/// all inner arrays from all parsed files.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct Ref {
    pub source_index: u32,
    pub inner_index: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct LocRef {
    pub loc: logger::Loc,
    pub r#ref: Ref,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum ImportItemStatus {
    #[default]
    ImportItemNone,

    /// The linker doesn't report import/export mismatch errors
    ImportItemGenerated,

    /// The printer will replace this import with "undefined"
    ImportItemMissing,
}

go_flags! {
    pub struct SymbolFlags(u16);

    /// Certain symbols must not be renamed or minified. For example, the
    /// "arguments" variable is declared by the runtime for every function.
    /// Renaming can also break any identifier used inside a "with" statement.
    const MUST_NOT_BE_RENAMED = 1 << 0;

    /// In React's version of JSX, lower-case names are strings while upper-case
    /// names are identifiers. If we are preserving JSX syntax (i.e. not
    /// transforming it), then we need to be careful to name the identifiers
    /// something with a capital letter so further JSX processing doesn't treat
    /// them as strings instead.
    const MUST_START_WITH_CAPITAL_LETTER_FOR_JSX = 1 << 1;

    /// If true, this symbol is the target of a "__name" helper function call.
    /// This call is special because it deliberately doesn't count as a use
    /// of the symbol (otherwise keeping names would disable tree shaking)
    /// so "UseCountEstimate" is not incremented. This flag helps us know to
    /// avoid optimizing this symbol when "UseCountEstimate" is 1 in this case.
    const DID_KEEP_NAME = 1 << 2;

    /// Sometimes we lower private symbols even if they are supported. For example,
    /// consider the following TypeScript code:
    ///
    ///   class Foo {
    ///     #foo = 123
    ///     bar = this.#foo
    ///   }
    ///
    /// If "useDefineForClassFields: false" is set in "tsconfig.json", then "bar"
    /// must use assignment semantics instead of define semantics. We can compile
    /// that to this code:
    ///
    ///   class Foo {
    ///     constructor() {
    ///       this.#foo = 123;
    ///       this.bar = this.#foo;
    ///     }
    ///     #foo;
    ///   }
    ///
    /// However, we can't do the same for static fields:
    ///
    ///   class Foo {
    ///     static #foo = 123
    ///     static bar = this.#foo
    ///   }
    ///
    /// Compiling these static fields to something like this would be invalid:
    ///
    ///   class Foo {
    ///     static #foo;
    ///   }
    ///   Foo.#foo = 123;
    ///   Foo.bar = Foo.#foo;
    ///
    /// Thus "#foo" must be lowered even though it's supported. Another case is
    /// when we're converting top-level class declarations to class expressions
    /// to avoid the TDZ and the class shadowing symbol is referenced within the
    /// class body:
    ///
    ///   class Foo {
    ///     static #foo = Foo
    ///   }
    ///
    /// This cannot be converted into something like this:
    ///
    ///   var Foo = class {
    ///     static #foo;
    ///   };
    ///   Foo.#foo = Foo;
    ///
    const PRIVATE_SYMBOL_MUST_BE_LOWERED = 1 << 3;

    /// This is used to remove the all but the last function re-declaration if a
    /// function is re-declared multiple times like this:
    ///
    ///   function foo() { console.log(1) }
    ///   function foo() { console.log(2) }
    ///
    const REMOVE_OVERWRITTEN_FUNCTION_DECLARATION = 1 << 4;

    /// This flag is to avoid warning about this symbol more than once. It only
    /// applies to the "module" and "exports" unbound symbols.
    const DID_WARN_ABOUT_COMMON_JS_IN_ESM = 1 << 5;

    /// If this is present, the symbol could potentially be overwritten. This means
    /// it's not safe to make assumptions about this symbol from the initializer.
    const COULD_POTENTIALLY_BE_MUTATED = 1 << 6;

    /// This flags all symbols that were exported from the module using the ES6
    /// "export" keyword, either directly on the declaration or using "export {}".
    const WAS_EXPORTED = 1 << 7;

    /// This means the symbol is a normal function that has no body statements.
    const IS_EMPTY_FUNCTION = 1 << 8;

    /// This means the symbol is a normal function that takes a single argument
    /// and returns that argument.
    const IS_IDENTITY_FUNCTION = 1 << 9;

    /// If true, calls to this symbol can be unwrapped (i.e. removed except for
    /// argument side effects) if the result is unused.
    const CALL_CAN_BE_UNWRAPPED_IF_UNUSED = 1 << 10;
}

// "Symbol.link" is written while resolving symbol links, which the Go code
// does from several threads at once after making sure every write stores the
// value that's already there. An atomic makes that safe to express, and with
// relaxed ordering it compiles down to a plain load or store.
pub struct AtomicRef(AtomicU64);

impl AtomicRef {
    #[inline]
    pub const fn new(r: Ref) -> AtomicRef {
        AtomicRef(AtomicU64::new((r.source_index as u64) << 32 | r.inner_index as u64))
    }

    #[inline]
    pub fn load(&self) -> Ref {
        let bits = self.0.load(Ordering::Relaxed);
        Ref { source_index: (bits >> 32) as u32, inner_index: bits as u32 }
    }

    #[inline]
    pub fn store(&self, r: Ref) {
        self.0.store((r.source_index as u64) << 32 | r.inner_index as u64, Ordering::Relaxed);
    }
}

/// Note: the order of values in this struct matters to reduce struct size.
///
/// The lifetime is that of the memory the parser allocates names in (and of
/// the source text itself, since most names are just slices of it).
pub struct Symbol<'a> {
    /// This is used for symbols that represent items in the import clause of an
    /// ES6 import statement. These should always be referenced by EImportIdentifier
    /// instead of an EIdentifier. When this is present, the expression should
    /// be printed as a property access off the namespace instead of as a bare
    /// identifier.
    ///
    /// For correctness, this must be stored on the symbol instead of indirectly
    /// associated with the Ref for the symbol somehow. In ES6 "flat bundling"
    /// mode, re-exported symbols are collapsed using MergeSymbols() and renamed
    /// symbols from other files that end up at this symbol must be able to tell
    /// if it has a namespace alias.
    ///
    /// This is boxed (like the pointer in Go) because it's rare and keeping
    /// it out of line keeps the symbol small.
    pub namespace_alias: Option<Box<NamespaceAlias<'a>>>,

    /// This is the name that came from the parser. Printed names may be renamed
    /// during minification or to avoid name collisions. Do not use the original
    /// name during printing.
    pub original_name: &'a [u8],

    /// Used by the parser for single pass parsing. Symbols that have been merged
    /// form a linked-list where the last link is the symbol to use. This link is
    /// an invalid ref if it's the last link. If this isn't invalid, you need to
    /// FollowSymbols to get the real one.
    ///
    /// Use "link()" and "set_link()" to read and write this.
    pub link: AtomicRef,

    /// An estimate of the number of uses of this symbol. This is used to detect
    /// whether a symbol is used or not. For example, TypeScript imports that are
    /// unused must be removed because they are probably type-only imports. This
    /// is an estimate and may not be completely accurate due to oversights in the
    /// code. But it should always be non-zero when the symbol is used.
    pub use_count_estimate: u32,

    /// This is for generating cross-chunk imports and exports for code splitting.
    pub chunk_index: Index32,

    /// This is used for minification. Symbols that are declared in sibling scopes
    /// can share a name. A good heuristic (from Google Closure Compiler) is to
    /// assign names to symbols from sibling scopes in declaration order. That way
    /// local variable names are reused in each global function like this, which
    /// improves gzip compression:
    ///
    ///   function x(a, b) { ... }
    ///   function y(a, b, c) { ... }
    ///
    /// The parser fills this in for symbols inside nested scopes. There are three
    /// slot namespaces: regular symbols, label symbols, and private symbols.
    pub nested_scope_slot: Index32,

    /// Boolean values should all be flags instead to save space
    pub flags: SymbolFlags,

    pub kind: SymbolKind,

    /// We automatically generate import items for property accesses off of
    /// namespace imports. This lets us remove the expensive namespace imports
    /// while bundling in many cases, replacing them with a cheap import item
    /// instead:
    ///
    ///   import * as ns from 'path'
    ///   ns.foo()
    ///
    /// That can often be replaced by this, which avoids needing the namespace:
    ///
    ///   import {foo} from 'path'
    ///   foo()
    ///
    /// However, if the import is actually missing then we don't want to report a
    /// compile-time error like we do for real import items. This status lets us
    /// avoid this. We also need to be able to replace such import items with
    /// undefined, which this status is also used for.
    pub import_item_status: ImportItemStatus,
}

impl Default for Symbol<'_> {
    /// Note: Like the zero value in Go, the link of a default symbol is the
    /// zero ref and not "INVALID_REF". Code that creates a symbol sets the
    /// link explicitly.
    fn default() -> Self {
        Symbol {
            namespace_alias: None,
            original_name: b"",
            link: AtomicRef::new(Ref { source_index: 0, inner_index: 0 }),
            use_count_estimate: 0,
            chunk_index: Index32::default(),
            nested_scope_slot: Index32::default(),
            flags: SymbolFlags::default(),
            kind: SymbolKind::default(),
            import_item_status: ImportItemStatus::default(),
        }
    }
}

impl Clone for Symbol<'_> {
    fn clone(&self) -> Self {
        Symbol {
            namespace_alias: self.namespace_alias.clone(),
            original_name: self.original_name,
            link: AtomicRef::new(self.link.load()),
            use_count_estimate: self.use_count_estimate,
            chunk_index: self.chunk_index,
            nested_scope_slot: self.nested_scope_slot,
            flags: self.flags,
            kind: self.kind,
            import_item_status: self.import_item_status,
        }
    }
}

impl std::fmt::Debug for Symbol<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Symbol")
            .field("namespace_alias", &self.namespace_alias)
            .field("original_name", &String::from_utf8_lossy(self.original_name))
            .field("link", &self.link.load())
            .field("use_count_estimate", &self.use_count_estimate)
            .field("chunk_index", &self.chunk_index)
            .field("nested_scope_slot", &self.nested_scope_slot)
            .field("flags", &self.flags)
            .field("kind", &self.kind)
            .field("import_item_status", &self.import_item_status)
            .finish()
    }
}

impl<'a> Symbol<'a> {
    #[inline]
    pub fn link(&self) -> Ref {
        self.link.load()
    }

    #[inline]
    pub fn set_link(&self, link: Ref) {
        self.link.store(link);
    }

    /// You should call "merge_symbols" instead of calling this directly
    pub fn merge_contents_with(&mut self, old_symbol: &Symbol<'a>) {
        self.use_count_estimate += old_symbol.use_count_estimate;
        if old_symbol.flags.has(MUST_NOT_BE_RENAMED) && !self.flags.has(MUST_NOT_BE_RENAMED) {
            self.original_name = old_symbol.original_name;
            self.flags |= MUST_NOT_BE_RENAMED;
        }
        if old_symbol.flags.has(MUST_START_WITH_CAPITAL_LETTER_FOR_JSX) {
            self.flags |= MUST_START_WITH_CAPITAL_LETTER_FOR_JSX;
        }
    }

    pub fn slot_namespace(&self) -> SlotNamespace {
        if self.kind == SymbolUnbound || self.flags.has(MUST_NOT_BE_RENAMED) {
            return SlotMustNotBeRenamed;
        }
        if self.kind.is_private() {
            return SlotPrivateName;
        }
        if self.kind == SymbolLabel {
            return SlotLabel;
        }
        if self.kind == SymbolMangledProp {
            return SlotMangledProp;
        }
        SlotDefault
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub enum SlotNamespace {
    #[default]
    SlotDefault,
    SlotLabel,
    SlotPrivateName,
    SlotMangledProp,
    SlotMustNotBeRenamed,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct SlotCounts(pub [u32; 4]);

impl SlotCounts {
    pub fn union_max(&mut self, b: SlotCounts) {
        for (ai, bi) in self.0.iter_mut().zip(b.0) {
            if *ai < bi {
                *ai = bi;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct NamespaceAlias<'a> {
    pub alias: &'a [u8],
    pub namespace_ref: Ref,
}

#[derive(Clone, Default, Debug)]
pub struct SymbolMap<'a> {
    /// This could be represented as a "map[Ref]Symbol" but a two-level array was
    /// more efficient in profiles. This appears to be because it doesn't involve
    /// a hash. This representation also makes it trivial to quickly merge symbol
    /// maps from multiple files together. Each file only generates symbols in a
    /// single inner array, so you can join the maps together by just make a
    /// single outer array containing all of the inner arrays. See the comment on
    /// "Ref" for more detail.
    pub symbols_for_source: Vec<Vec<Symbol<'a>>>,
}

pub fn new_symbol_map<'a>(source_count: usize) -> SymbolMap<'a> {
    SymbolMap { symbols_for_source: (0..source_count).map(|_| Vec::new()).collect() }
}

impl<'a> SymbolMap<'a> {
    #[inline]
    pub fn get(&self, r: Ref) -> &Symbol<'a> {
        &self.symbols_for_source[r.source_index as usize][r.inner_index as usize]
    }

    #[inline]
    pub fn get_mut(&mut self, r: Ref) -> &mut Symbol<'a> {
        &mut self.symbols_for_source[r.source_index as usize][r.inner_index as usize]
    }
}

/// Returns the canonical ref that represents the ref for the provided symbol.
/// This may not be the provided ref if the symbol has been merged with another
/// symbol.
pub fn follow_symbols(symbols: &SymbolMap, r: Ref) -> Ref {
    let symbol = symbols.get(r);
    let symbol_link = symbol.link();
    if symbol_link == INVALID_REF {
        return r;
    }

    let link = follow_symbols(symbols, symbol_link);

    // Only write if needed to avoid concurrent map update hazards
    if symbol_link != link {
        symbol.set_link(link);
    }

    link
}

/// Use this before calling "follow_symbols" from separate threads to avoid
/// concurrent map update hazards. Calling "follow_all_symbols" first ensures
/// that all mutation is done up front.
pub fn follow_all_symbols(symbols: &SymbolMap) {
    for (source_index, inner) in symbols.symbols_for_source.iter().enumerate() {
        for symbol_index in 0..inner.len() {
            follow_symbols(symbols, Ref { source_index: source_index as u32, inner_index: symbol_index as u32 });
        }
    }
}

/// Makes "old" point to "new" by joining the linked lists for the two symbols
/// together. That way "follow_symbols" on both "old" and "new" will result in
/// the same ref.
pub fn merge_symbols(symbols: &mut SymbolMap, old: Ref, new: Ref) -> Ref {
    if old == new {
        return new;
    }

    let old_link = symbols.get(old).link();
    if old_link != INVALID_REF {
        let link = merge_symbols(symbols, old_link, new);
        symbols.get(old).set_link(link);
        return link;
    }

    let new_link = symbols.get(new).link();
    if new_link != INVALID_REF {
        let link = merge_symbols(symbols, old, new_link);
        symbols.get(new).set_link(link);
        return link;
    }

    symbols.get(old).set_link(new);
    let old_symbol = symbols.get(old).clone();
    symbols.get_mut(new).merge_contents_with(&old_symbol);
    new
}

/// This is a histogram of character frequencies for minification
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CharFreq(pub [i32; 64]);

impl Default for CharFreq {
    fn default() -> Self {
        CharFreq([0; 64])
    }
}

// Lookup table mapping bytes to CharFreq slots (0..64), or 64 for ignored bytes.
// Matches the order in "DefaultNameMinifier".
const CHAR_FREQ_INDEX: [u8; 256] = {
    let mut table = [64u8; 256];
    let mut c = b'a' as usize;
    while c <= b'z' as usize {
        table[c] = (c - b'a' as usize) as u8;
        c += 1;
    }
    let mut c = b'A' as usize;
    while c <= b'Z' as usize {
        table[c] = (c - b'A' as usize + 26) as u8;
        c += 1;
    }
    let mut c = b'0' as usize;
    while c <= b'9' as usize {
        table[c] = (c - b'0' as usize + 52) as u8;
        c += 1;
    }
    table[b'_' as usize] = 62;
    table[b'$' as usize] = 63;
    table
};

impl CharFreq {
    pub fn scan(&mut self, text: impl AsRef<[u8]>, delta: i32) {
        if delta == 0 {
            return;
        }
        let bytes = text.as_ref();

        // For larger slices (e.g. full source files), unroll 4 ways into local
        // histograms to avoid branch mispredictions and store-to-load stalls.
        if bytes.len() >= 64 {
            let mut c0 = [0i32; 65];
            let mut c1 = [0i32; 65];
            let mut c2 = [0i32; 65];
            let mut c3 = [0i32; 65];
            let chunks = bytes.chunks_exact(4);
            let rem = chunks.remainder();
            for chunk in chunks {
                c0[CHAR_FREQ_INDEX[chunk[0] as usize] as usize] += 1;
                c1[CHAR_FREQ_INDEX[chunk[1] as usize] as usize] += 1;
                c2[CHAR_FREQ_INDEX[chunk[2] as usize] as usize] += 1;
                c3[CHAR_FREQ_INDEX[chunk[3] as usize] as usize] += 1;
            }
            for &b in rem {
                c0[CHAR_FREQ_INDEX[b as usize] as usize] += 1;
            }
            for i in 0..64 {
                let count = c0[i].wrapping_add(c1[i]).wrapping_add(c2[i]).wrapping_add(c3[i]);
                self.0[i] = self.0[i].wrapping_add(count.wrapping_mul(delta));
            }
            return;
        }

        // Branchless lookup for short identifier names
        for &c in bytes {
            let idx = CHAR_FREQ_INDEX[c as usize] as usize;
            if idx < 64 {
                self.0[idx] += delta;
            }
        }
    }

    pub fn include(&mut self, other: &CharFreq) {
        for i in 0..64 {
            self.0[i] += other.0[i];
        }
    }
}

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct NameMinifier {
    head: String,
    tail: String,
}

pub fn default_name_minifier_js() -> NameMinifier {
    NameMinifier {
        head: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_$".to_string(),
        tail: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_$".to_string(),
    }
}

pub fn default_name_minifier_css() -> NameMinifier {
    NameMinifier {
        head: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ_".to_string(),
        tail: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_".to_string(),
    }
}

#[derive(Clone, Copy, Default)]
struct CharAndCount {
    // The Go version stores a one-character string here. Entries past the end
    // of the alphabet are the empty string, which is "None" here.
    char: Option<u8>,
    count: i32,
    index: u8,
}

impl NameMinifier {
    pub fn shuffle_by_char_freq(&self, freq: &CharFreq) -> NameMinifier {
        // Sort the histogram in descending order by count
        let mut array = [CharAndCount::default(); 64];
        for (i, &c) in self.tail.as_bytes().iter().enumerate() {
            array[i] = CharAndCount { char: Some(c), index: i as u8, count: freq.0[i] };
        }
        array.sort_by(|ai, aj| aj.count.cmp(&ai.count).then(ai.index.cmp(&aj.index)));

        // Compute the identifier start and identifier continue sequences
        let mut minifier = NameMinifier::default();
        for item in array {
            let Some(c) = item.char else { continue };
            if !c.is_ascii_digit() {
                minifier.head.push(c as char);
            }
            minifier.tail.push(c as char);
        }
        minifier
    }

    pub fn number_to_minified_name(&self, i: usize) -> String {
        let mut i = i;
        let n_head = self.head.len();
        let n_tail = self.tail.len();

        let j = i % n_head;
        let mut name = String::new();
        name.push(self.head.as_bytes()[j] as char);
        i /= n_head;

        while i > 0 {
            i -= 1;
            let j = i % n_tail;
            name.push(self.tail.as_bytes()[j] as char);
            i /= n_tail;
        }

        name
    }
}
