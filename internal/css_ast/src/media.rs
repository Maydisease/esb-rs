//! Media queries and import conditions from "internal/css_ast/css_ast.go".

use arena::{Alloc, Box, Vec};
use ast::ImportRecord;
use helpers::{hash_combine, hash_combine_string};
use logger::Loc;
use std::vec::Vec as StdVec;

use crate::{
    clone_tokens_with_import_records, hash_tokens, tokens_equal, tokens_equal_ignoring_whitespace,
    CrossFileEqualityCheck, Token,
};

pub use MQBinaryOp::*;
pub use MQCmp::*;
pub use MQTypeOp::*;

#[derive(Debug, Default, PartialEq)]
pub struct ImportConditions<'a> {
    // The syntax for "@import" has been extended with optional conditions that
    // behave as if the imported file was wrapped in a "@layer", "@supports",
    // and/or "@media" rule. The possible syntax combinations are as follows:
    //
    //   @import url(...);
    //   @import url(...) layer;
    //   @import url(...) layer(layer-name);
    //   @import url(...) layer(layer-name) supports(supports-condition);
    //   @import url(...) layer(layer-name) supports(supports-condition) list-of-media-queries;
    //   @import url(...) layer(layer-name) list-of-media-queries;
    //   @import url(...) supports(supports-condition);
    //   @import url(...) supports(supports-condition) list-of-media-queries;
    //   @import url(...) list-of-media-queries;
    //
    // From: https://developer.mozilla.org/en-US/docs/Web/CSS/@import#syntax
    pub queries: Vec<'a, MediaQuery<'a>>,

    // These two fields will only ever have zero or one tokens. However, they are
    // implemented as arrays for convenience because most of esbuild's helper
    // functions that operate on tokens take arrays instead of individual tokens.
    pub layers: Vec<'a, Token<'a>>,
    pub supports: Vec<'a, Token<'a>>,
}

impl<'a> ImportConditions<'a> {
    pub fn clone_with_import_records(
        &self,
        alloc: Alloc<'a>,
        input: &[ImportRecord],
        out: &mut StdVec<ImportRecord>,
    ) -> Self {
        let mut result = Self::default();
        clone_tokens_with_import_records(alloc, &self.layers, input, &mut result.layers, out);
        clone_tokens_with_import_records(alloc, &self.supports, input, &mut result.supports, out);
        clone_media_queries_with_import_records(alloc, &self.queries, input, &mut result.queries, out);
        result
    }
}

pub fn clone_media_queries_with_import_records<'a>(
    alloc: Alloc<'a>,
    queries_in: &[MediaQuery<'a>],
    import_records_in: &[ImportRecord],
    queries_out: &mut Vec<'a, MediaQuery<'a>>,
    import_records_out: &mut StdVec<ImportRecord>,
) {
    // Preallocate the output array if we can
    queries_out.reserve(alloc, queries_in.len());
    // Recursively clone each query
    for query in queries_in {
        queries_out.push(
            alloc,
            MediaQuery {
                loc: query.loc,
                data: query.data.clone_with_import_records(alloc, import_records_in, import_records_out),
            },
        );
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct MediaQuery<'a> {
    pub loc: Loc,
    pub data: MQ<'a>,
}

#[derive(Debug, Default, PartialEq)]
pub enum MQ<'a> {
    // Note: The nil interface in MQType.AndOrNull.
    #[default]
    None,
    MQType(Box<'a, MQType<'a>>),
    MQNot(Box<'a, MQNot<'a>>),
    MQBinary(Box<'a, MQBinary<'a>>),
    MQArbitraryTokens(Box<'a, MQArbitraryTokens<'a>>),
    MQPlainOrBoolean(Box<'a, MQPlainOrBoolean<'a>>),
    MQRange(Box<'a, MQRange<'a>>),
}

pub fn media_queries_equal(a: &[MediaQuery], b: &[MediaQuery], check: Option<&CrossFileEqualityCheck>) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.data.equal(&b.data, check))
}

pub fn media_queries_equal_ignoring_whitespace(a: &[MediaQuery], b: &[MediaQuery]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.data.equal_ignoring_whitespace(&b.data))
}

pub fn hash_media_queries(mut hash: u32, queries: &[MediaQuery]) -> u32 {
    hash = hash_combine(hash, queries.len() as u32);
    for q in queries {
        hash = hash_combine(hash, q.data.hash());
    }
    hash
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum MQTypeOp {
    #[default]
    MQTypeOpNone,
    MQTypeOpNot,
    MQTypeOpOnly,
}

#[derive(Debug, Default, PartialEq)]
pub struct MQType<'a> {
    pub op: MQTypeOp,
    pub r#type: &'a [u8],
    pub and_or_null: MediaQuery<'a>,
}

#[derive(Debug, Default, PartialEq)]
pub struct MQNot<'a> {
    pub inner: MediaQuery<'a>,
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum MQBinaryOp {
    #[default]
    MQBinaryOpAnd,
    MQBinaryOpOr,
}

#[derive(Debug, Default, PartialEq)]
pub struct MQBinary<'a> {
    pub op: MQBinaryOp,
    pub terms: Vec<'a, MediaQuery<'a>>,
}

#[derive(Debug, Default, PartialEq)]
pub struct MQArbitraryTokens<'a> {
    pub tokens: Vec<'a, Token<'a>>,
}

#[derive(Debug, Default, PartialEq)]
pub struct MQPlainOrBoolean<'a> {
    pub name: &'a [u8],
    pub value_or_nil: Option<Vec<'a, Token<'a>>>,
}

#[derive(Debug, Default, PartialEq)]
pub struct MQRange<'a> {
    pub before: Vec<'a, Token<'a>>,
    pub name: &'a [u8],
    pub after: Vec<'a, Token<'a>>,
    pub name_loc: Loc,
    pub before_cmp: MQCmp,
    pub after_cmp: MQCmp,
}

impl<'a> MQ<'a> {
    pub fn equal(&self, query: &MQ, check: Option<&CrossFileEqualityCheck>) -> bool {
        self.compare(
            query,
            |a, b| tokens_equal(a, b, check),
            |a, b| a.equal(b, check),
            |a, b| media_queries_equal(a, b, check),
        )
    }

    pub fn equal_ignoring_whitespace(&self, query: &MQ) -> bool {
        self.compare(
            query,
            tokens_equal_ignoring_whitespace,
            |a, b| a.equal_ignoring_whitespace(b),
            media_queries_equal_ignoring_whitespace,
        )
    }

    // Both comparisons use exactly the same structure, differing only in
    // how they compare token lists and the queries that contain them.
    fn compare(
        &self,
        query: &MQ,
        tokens: impl Fn(&[Token], &[Token]) -> bool,
        nested: impl Fn(&MQ, &MQ) -> bool,
        terms: impl Fn(&[MediaQuery], &[MediaQuery]) -> bool,
    ) -> bool {
        match (self, query) {
            (MQ::None, _) => panic!("Internal error"),
            (MQ::MQType(q), MQ::MQType(p)) => {
                q.op == p.op
                    && q.r#type == p.r#type
                    && match (&q.and_or_null.data, &p.and_or_null.data) {
                        (MQ::None, MQ::None) => true,
                        (MQ::None, _) | (_, MQ::None) => false,
                        (a, b) => nested(a, b),
                    }
            }
            (MQ::MQNot(q), MQ::MQNot(p)) => nested(&q.inner.data, &p.inner.data),
            (MQ::MQBinary(q), MQ::MQBinary(p)) => q.op == p.op && terms(&q.terms, &p.terms),
            (MQ::MQArbitraryTokens(q), MQ::MQArbitraryTokens(p)) => tokens(&q.tokens, &p.tokens),
            (MQ::MQPlainOrBoolean(q), MQ::MQPlainOrBoolean(p)) => {
                q.name == p.name
                    && tokens(
                        q.value_or_nil.as_deref().unwrap_or_default(),
                        p.value_or_nil.as_deref().unwrap_or_default(),
                    )
            }
            (MQ::MQRange(q), MQ::MQRange(p)) => {
                q.before_cmp == p.before_cmp
                    && q.after_cmp == p.after_cmp
                    && q.name == p.name
                    && tokens(&q.before, &p.before)
                    && tokens(&q.after, &p.after)
            }
            _ => false,
        }
    }

    pub fn hash(&self) -> u32 {
        match self {
            MQ::None => panic!("Internal error"),
            MQ::MQType(q) => {
                let mut hash = hash_combine_string(hash_combine(0, q.op as u32), q.r#type);
                if !matches!(q.and_or_null.data, MQ::None) {
                    hash = hash_combine(hash, q.and_or_null.data.hash());
                }
                hash
            }
            MQ::MQNot(q) => hash_combine(1, q.inner.data.hash()),
            MQ::MQBinary(q) => hash_media_queries(hash_combine(2, q.op as u32), &q.terms),
            MQ::MQArbitraryTokens(q) => hash_tokens(3, &q.tokens),
            MQ::MQPlainOrBoolean(q) => {
                hash_tokens(hash_combine_string(4, q.name), q.value_or_nil.as_deref().unwrap_or_default())
            }
            MQ::MQRange(q) => {
                let mut hash = hash_tokens(5, &q.before);
                hash = hash_combine(hash, q.before_cmp as u32);
                hash = hash_combine_string(hash, q.name);
                hash = hash_combine(hash, q.after_cmp as u32);
                hash_tokens(hash, &q.after)
            }
        }
    }

    pub fn clone_with_import_records(
        &self,
        alloc: Alloc<'a>,
        input: &[ImportRecord],
        out: &mut StdVec<ImportRecord>,
    ) -> Self {
        // The outer query retains its location. Nested queries and range names
        // get zero locations when moving between files.
        let mut tokens = |items: &[Token<'a>]| {
            let mut result = alloc.new_vec();
            clone_tokens_with_import_records(alloc, items, input, &mut result, out);
            result
        };
        match self {
            MQ::None => panic!("Internal error"),
            MQ::MQType(q) => MQ::MQType(alloc.new_box(MQType {
                op: q.op,
                r#type: q.r#type,
                and_or_null: MediaQuery {
                    data: match &q.and_or_null.data {
                        MQ::None => MQ::None,
                        data => data.clone_with_import_records(alloc, input, out),
                    },
                    ..Default::default()
                },
            })),
            MQ::MQNot(q) => MQ::MQNot(alloc.new_box(MQNot {
                inner: MediaQuery {
                    data: q.inner.data.clone_with_import_records(alloc, input, out),
                    ..Default::default()
                },
            })),
            MQ::MQBinary(q) => MQ::MQBinary(alloc.new_box(MQBinary {
                op: q.op,
                terms: alloc.vec_from_iter(q.terms.iter().map(|term| MediaQuery {
                    data: term.data.clone_with_import_records(alloc, input, out),
                    ..Default::default()
                })),
            })),
            MQ::MQArbitraryTokens(q) => {
                MQ::MQArbitraryTokens(alloc.new_box(MQArbitraryTokens { tokens: tokens(&q.tokens) }))
            }
            MQ::MQPlainOrBoolean(q) => MQ::MQPlainOrBoolean(
                alloc.new_box(MQPlainOrBoolean { name: q.name, value_or_nil: q.value_or_nil.as_deref().map(tokens) }),
            ),
            MQ::MQRange(q) => MQ::MQRange(alloc.new_box(MQRange {
                before: tokens(&q.before),
                before_cmp: q.before_cmp,
                name: q.name,
                after_cmp: q.after_cmp,
                after: tokens(&q.after),
                ..Default::default()
            })),
        }
    }
}

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum MQCmp {
    #[default]
    MQCmpNone,
    MQCmpEq,
    MQCmpLt,
    MQCmpLe,
    MQCmpGt,
    MQCmpGe,
}

impl MQCmp {
    pub fn string(self) -> &'static str {
        match self {
            MQCmpLt => "<",
            MQCmpLe => "<=",
            MQCmpGt => ">",
            MQCmpGe => ">=",
            _ => "=",
        }
    }
    pub fn dir(self) -> isize {
        match self {
            MQCmpLt | MQCmpLe => -1,
            MQCmpGt | MQCmpGe => 1,
            _ => 0,
        }
    }
    pub fn flip(self) -> Self {
        match self {
            MQCmpLt => MQCmpGe,
            MQCmpLe => MQCmpGt,
            MQCmpGt => MQCmpLe,
            MQCmpGe => MQCmpLt,
            _ => self,
        }
    }
    pub fn reverse(self) -> Self {
        match self {
            MQCmpLt => MQCmpGt,
            MQCmpLe => MQCmpGe,
            MQCmpGt => MQCmpLt,
            MQCmpGe => MQCmpLe,
            _ => self,
        }
    }
}
