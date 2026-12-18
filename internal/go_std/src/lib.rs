//! Go standard library behavior that esbuild's observable output depends on.
//!
//! esbuild is written against Go semantics: strings are arbitrary byte
//! sequences, iterating over one yields U+FFFD with a width of one byte for
//! every invalid byte, "%q" escapes using Go's own notion of a printable
//! character, and so on. A faithful port has to reproduce those details, so
//! they live here instead of being approximated with their Rust equivalents.

pub mod base32;
pub mod base64;
mod casefold_table;
mod flags;
pub mod http;
mod isprint_table;
pub mod math;
pub mod path;
pub mod shared_bytes;
pub mod strconv;
pub mod strings;
pub mod utf8;

pub use memchr;
pub use rustc_hash::{FxBuildHasher, FxHashMap, FxHashSet};
pub use shared_bytes::SharedBytes;
