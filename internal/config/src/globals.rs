//! Port of esbuild's "internal/config/globals.go".

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use crate::known_globals::KNOWN_GLOBALS;
use go_std::go_flags;
use js_ast::{EBigInt, EBoolean, ENull, ENumber, EString, EUndefined};

/// We currently only support compile-time replacement with certain expressions:
///
///   - Primitive literals
///   - Identifiers
///   - "Entity names" which are identifiers followed by property accesses
///
/// We don't support arbitrary expressions because arbitrary expressions may
/// require the full AST. For example, there could be "import()" or "require()"
/// expressions that need an import record. We also need to re-generate some
/// nodes such as identifiers within the injected context so that they can
/// bind to symbols in that context. Other expressions such as "this" may
/// also be contextual.
#[derive(Default, Debug)]
pub struct DefineExpr<'a> {
    pub constant: Option<DefineConstant<'a>>,
    pub parts: Vec<String>,
    pub injected_define_index: ast::Index32,
}

// Note: Only primitive js_ast nodes can be substituted directly. Keeping them
// inline makes the lifetime covariant, so the same cached globals can be used
// with any file's arena. A full E<'a> also contains mutable arena boxes and
// cannot be shortened from 'static to 'a.
#[derive(Debug)]
pub enum DefineConstant<'a> {
    EUndefined(EUndefined),
    ENull(ENull),
    EBoolean(EBoolean),
    ENumber(ENumber),
    EString(EString<'a>),
    EBigInt(EBigInt<'a>),
}

#[derive(Clone, Default, Debug)]
pub struct DefineData<'a> {
    pub key_parts: Vec<String>,
    pub define_expr: Option<Arc<DefineExpr<'a>>>,
    pub flags: DefineFlags,
}

go_flags! {
    pub struct DefineFlags(u8);

    /// True if accessing this value is known to not have any side effects. For
    /// example, a bare reference to "Object.create" can be removed because it
    /// does not have any observable side effects.
    const CAN_BE_REMOVED_IF_UNUSED = 1 << 0;

    /// True if a call to this value is known to not have any side effects. For
    /// example, a bare call to "Object()" can be removed because it does not
    /// have any observable side effects.
    const CALL_CAN_BE_UNWRAPPED_IF_UNUSED = 1 << 1;

    /// If true, the user has indicated that every direct calls to a property on
    /// this object and all of that call's arguments are to be removed from the
    /// output, even when the arguments have side effects. This is used to
    /// implement the "--drop:console" flag.
    const METHOD_CALLS_MUST_BE_REPLACED_WITH_UNDEFINED = 1 << 2;

    /// Symbol values are known to not have side effects when used as property
    /// names in class declarations and object literals.
    const IS_SYMBOL_INSTANCE = 1 << 3;
}

#[derive(Default, Debug)]
pub struct ProcessedDefines<'a> {
    pub identifier_defines: HashMap<String, DefineData<'a>>,
    pub dot_defines: HashMap<String, Vec<DefineData<'a>>>,
}

fn merge_define_data<'a>(old: &DefineData<'a>, mut new: DefineData<'a>) -> DefineData<'a> {
    new.flags |= old.flags;
    new
}

/// This transformation is expensive, so we only want to do it once. Make sure
/// to only call processDefines() once per compilation. Unfortunately Golang
/// doesn't have an efficient way to copy a map and the overhead of copying
/// all of the properties into a new map once for every new parser noticeably
/// slows down our benchmarks.
pub fn process_defines<'a>(user_defines: &[DefineData<'a>]) -> Arc<ProcessedDefines<'a>> {
    // Optimization: reuse known globals if there are no user-specified defines
    if user_defines.is_empty() {
        // Potentially cache the result for next time
        // Note: OnceLock also prevents concurrent first callers from repeating the work.
        static PROCESSED_GLOBALS: OnceLock<Arc<ProcessedDefines<'static>>> = OnceLock::new();
        return PROCESSED_GLOBALS.get_or_init(|| Arc::new(process_globals())).clone();
    }

    let mut result = process_globals();
    // Then copy the user-specified defines in afterwards, which will overwrite
    // any known globals above.
    for data in user_defines {
        // Identifier defines are special-cased
        if let [name] = &data.key_parts[..] {
            let entry = result.identifier_defines.entry(name.clone()).or_default();
            *entry = merge_define_data(entry, data.clone());
            continue;
        }

        let tail = data.key_parts.last().expect("define must have at least one key part");
        let dot_defines = result.dot_defines.entry(tail.clone()).or_default();

        // Try to merge with existing dot defines first
        if let Some(define) =
            dot_defines.iter_mut().find(|define| helpers::string_arrays_equal(&data.key_parts, &define.key_parts))
        {
            *define = merge_define_data(define, data.clone());
        } else {
            dot_defines.push(data.clone());
        }
    }
    Arc::new(result)
}

fn process_globals<'a>() -> ProcessedDefines<'a> {
    let mut result = ProcessedDefines::default();
    result.identifier_defines.reserve(KNOWN_GLOBALS.len());
    // Mark these property accesses as free of side effects. That means they can
    // be removed if their result is unused. We can't just remove all unused
    // property accesses since property accesses can have side effects. For
    // example, the property access "a.b.c" has the side effect of throwing an
    // exception if "a.b" is undefined.
    for &parts in KNOWN_GLOBALS {
        let tail = *parts.last().unwrap();
        if parts.len() == 1 {
            result
                .identifier_defines
                .insert(tail.into(), DefineData { flags: CAN_BE_REMOVED_IF_UNUSED, ..Default::default() });
        } else {
            let mut flags = CAN_BE_REMOVED_IF_UNUSED;

            // All properties on the "Symbol" global are currently symbol instances
            // (i.e. "typeof Symbol.iterator === 'symbol'"). This is used to avoid
            // treating properties with these names as having side effects.
            if parts[0] == "Symbol" {
                flags |= IS_SYMBOL_INSTANCE;
            }
            result.dot_defines.entry(tail.into()).or_default().push(DefineData {
                key_parts: parts.iter().map(|&s| s.to_owned()).collect(),
                flags,
                ..Default::default()
            });
        }
    }

    // Swap in certain literal values because those can be constant folded
    for (name, constant) in [
        ("undefined", DefineConstant::EUndefined(EUndefined)),
        // Note: Go's math.NaN() and Rust's f64::NAN have different payloads.
        ("NaN", DefineConstant::ENumber(ENumber { value: f64::from_bits(0x7ff8_0000_0000_0001) })),
        ("Infinity", DefineConstant::ENumber(ENumber { value: f64::INFINITY })),
    ] {
        result.identifier_defines.insert(
            name.into(),
            DefineData {
                define_expr: Some(Arc::new(DefineExpr { constant: Some(constant), ..Default::default() })),
                ..Default::default()
            },
        );
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_globals() {
        let rows: Vec<_> = include_str!("../tests/golden/config.tsv")
            .lines()
            .filter_map(|line| line.strip_prefix("known\t"))
            .collect();
        assert_eq!(rows.len(), KNOWN_GLOBALS.len());
        for (parts, expected) in KNOWN_GLOBALS.iter().zip(rows) {
            assert_eq!(parts.join("."), expected);
        }
    }
}
