//! Rules from "internal/css_ast/css_ast.go".

use arena::{Box, Vec};
use ast::LocRef;
use go_std::{strings::equal_fold, utf8::to_string_like_go};
use helpers::{hash_combine, hash_combine_string};
use logger::{Loc, Range};

use crate::{
    complex_selectors_equal, hash_complex_selectors, hash_media_queries, hash_tokens, media_queries_equal,
    tokens_equal, ComplexSelector, CrossFileEqualityCheck, DUnknown, ImportConditions, MediaQuery, Token, D,
};

#[derive(Debug, Default)]
pub struct Rule<'a> {
    pub data: R<'a>,
    pub loc: Loc,
}

#[derive(Debug, Default)]
pub enum R<'a> {
    // Note: Go's zero value has a nil interface. Only populated rules can be hashed.
    #[default]
    None,
    RAtCharset(Box<'a, RAtCharset<'a>>),
    RSelector(Box<'a, RSelector<'a>>),
    RAtScope(Box<'a, RAtScope<'a>>),
    RAtImport(Box<'a, RAtImport<'a>>),
    RAtMedia(Box<'a, RAtMedia<'a>>),
    RAtKeyframes(Box<'a, RAtKeyframes<'a>>),
    RKnownAt(Box<'a, RKnownAt<'a>>),
    RUnknownAt(Box<'a, RUnknownAt<'a>>),
    RQualified(Box<'a, RQualified<'a>>),
    RDeclaration(Box<'a, RDeclaration<'a>>),
    RBadDeclaration(Box<'a, RBadDeclaration<'a>>),
    RComment(Box<'a, RComment<'a>>),
    RAtLayer(Box<'a, RAtLayer<'a>>),
}

pub fn rules_equal(a: &[Rule], b: &[Rule], check: Option<&CrossFileEqualityCheck>) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.data.equal(&b.data, check))
}

pub fn hash_rules(mut hash: u32, rules: &[Rule]) -> u32 {
    hash = hash_combine(hash, rules.len() as u32);
    for child in rules {
        hash = hash_combine(hash, child.data.hash().unwrap_or(0));
    }
    hash
}

#[derive(Debug, Default)]
pub struct RAtCharset<'a> {
    pub encoding: &'a [u8],
}

#[derive(Debug, Default)]
pub struct RAtKeyframes<'a> {
    pub at_token: &'a [u8],
    pub name: LocRef,
    pub blocks: Vec<'a, KeyframeBlock<'a>>,
    pub close_brace_loc: Loc,
}

#[derive(Debug, Default)]
pub struct KeyframeBlock<'a> {
    pub selectors: Vec<'a, &'a [u8]>,
    pub rules: Vec<'a, Rule<'a>>,
    pub loc: Loc,
    pub close_brace_loc: Loc,
}

#[derive(Debug, Default)]
pub struct RKnownAt<'a> {
    pub at_token: &'a [u8],
    pub prelude: Vec<'a, Token<'a>>,
    // Note: nil prints a semicolon, an empty list prints an empty block.
    pub rules: Option<Vec<'a, Rule<'a>>>,
    pub close_brace_loc: Loc,
}

#[derive(Debug, Default)]
pub struct RUnknownAt<'a> {
    pub at_token: &'a [u8],
    pub prelude: Vec<'a, Token<'a>>,
    pub block: Vec<'a, Token<'a>>,
}

#[derive(Debug, Default)]
pub struct RQualified<'a> {
    pub prelude: Vec<'a, Token<'a>>,
    pub rules: Vec<'a, Rule<'a>>,
    pub close_brace_loc: Loc,
}

#[derive(Debug, Default)]
pub struct RDeclaration<'a> {
    pub key_text: &'a [u8],
    pub value: Vec<'a, Token<'a>>,
    pub key_range: Range,
    pub key: D, // Compare using this instead of "Key" for speed
    pub important: bool,
}

#[derive(Debug, Default)]
pub struct RBadDeclaration<'a> {
    pub tokens: Vec<'a, Token<'a>>,
}

#[derive(Debug, Default)]
pub struct RComment<'a> {
    pub text: &'a [u8],
}

#[derive(Debug, Default)]
pub struct RAtLayer<'a> {
    pub names: Vec<'a, Vec<'a, &'a [u8]>>,
    // Note: Preserve the same nil vs. empty distinction as RKnownAt.
    pub rules: Option<Vec<'a, Rule<'a>>>,
    pub close_brace_loc: Loc,
}

#[derive(Debug, Default)]
pub struct RAtImport<'a> {
    pub import_conditions: Option<Box<'a, ImportConditions<'a>>>,
    pub import_record_index: u32,
}

#[derive(Debug, Default)]
pub struct RAtMedia<'a> {
    pub queries: Vec<'a, MediaQuery<'a>>,
    pub rules: Vec<'a, Rule<'a>>,
    pub close_brace_loc: Loc,
}

#[derive(Debug, Default)]
pub struct RSelector<'a> {
    pub selectors: Vec<'a, ComplexSelector<'a>>,
    pub rules: Vec<'a, Rule<'a>>,
    pub close_brace_loc: Loc,
}

#[derive(Debug, Default)]
pub struct RAtScope<'a> {
    pub start: Vec<'a, ComplexSelector<'a>>,
    pub end: Vec<'a, ComplexSelector<'a>>,
    pub rules: Vec<'a, Rule<'a>>,
    pub close_brace_loc: Loc,
}

impl R<'_> {
    pub fn equal(&self, rule: &R, check: Option<&CrossFileEqualityCheck>) -> bool {
        match (self, rule) {
            (R::None, _) => panic!("Internal error"),
            (R::RSelector(a), R::RSelector(b)) => {
                complex_selectors_equal(&a.selectors, &b.selectors, check) && rules_equal(&a.rules, &b.rules, check)
            }
            (R::RAtScope(a), R::RAtScope(b)) => {
                complex_selectors_equal(&a.start, &b.start, check)
                    && complex_selectors_equal(&a.end, &b.end, check)
                    && rules_equal(&a.rules, &b.rules, check)
            }
            (R::RAtImport(_), _) => false,
            (R::RAtMedia(a), R::RAtMedia(b)) => {
                media_queries_equal(&a.queries, &b.queries, check) && rules_equal(&a.rules, &b.rules, check)
            }
            (R::RAtCharset(a), R::RAtCharset(b)) => a.encoding == b.encoding,
            (R::RAtKeyframes(a), R::RAtKeyframes(b)) => {
                equal_fold(&to_string_like_go(a.at_token), &to_string_like_go(b.at_token))
                    && CrossFileEqualityCheck::refs_are_equivalent(check, a.name.r#ref, b.name.r#ref)
                    && a.blocks.len() == b.blocks.len()
                    && a.blocks
                        .iter()
                        .zip(&b.blocks)
                        .all(|(a, b)| *a.selectors == *b.selectors && rules_equal(&a.rules, &b.rules, check))
            }
            (R::RKnownAt(a), R::RKnownAt(b)) => {
                equal_fold(&to_string_like_go(a.at_token), &to_string_like_go(b.at_token))
                    && tokens_equal(&a.prelude, &b.prelude, check)
                    && rules_equal(
                        a.rules.as_deref().unwrap_or_default(),
                        b.rules.as_deref().unwrap_or_default(),
                        check,
                    )
            }
            (R::RUnknownAt(a), R::RUnknownAt(b)) => {
                equal_fold(&to_string_like_go(a.at_token), &to_string_like_go(b.at_token))
                    && tokens_equal(&a.prelude, &b.prelude, check)
                    && tokens_equal(&a.block, &b.block, check)
            }
            (R::RQualified(a), R::RQualified(b)) => {
                tokens_equal(&a.prelude, &b.prelude, check) && rules_equal(&a.rules, &b.rules, check)
            }
            (R::RDeclaration(a), R::RDeclaration(b)) => {
                a.key_text == b.key_text && tokens_equal(&a.value, &b.value, check) && a.important == b.important
            }
            (R::RBadDeclaration(a), R::RBadDeclaration(b)) => tokens_equal(&a.tokens, &b.tokens, check),
            (R::RComment(a), R::RComment(b)) => a.text == b.text,
            (R::RAtLayer(a), R::RAtLayer(b)) => {
                // Go falls through to false even when all names and rules match.
                // Still visit matching children since FollowSymbols can compress links.
                let ar = a.rules.as_deref().unwrap_or_default();
                let br = b.rules.as_deref().unwrap_or_default();
                if ar.len() == br.len()
                    && a.names.len() == b.names.len()
                    && a.names.iter().zip(&b.names).all(|(a, b)| **a == **b)
                {
                    rules_equal(ar, br, check);
                }
                false
            }
            _ => false,
        }
    }

    // Note: None represents Go's (0, false) for a rule that cannot be deduplicated.
    pub fn hash(&self) -> Option<u32> {
        Some(match self {
            R::None => panic!("Internal error"),
            R::RSelector(r) => {
                let hash = hash_combine(5, r.selectors.len() as u32);
                hash_rules(hash_complex_selectors(hash, &r.selectors), &r.rules)
            }
            R::RAtScope(r) => {
                let hash = hash_complex_selectors(11, &r.start);
                hash_rules(hash_complex_selectors(hash, &r.end), &r.rules)
            }
            R::RAtImport(_) => return None,
            R::RAtMedia(r) => hash_rules(hash_media_queries(10, &r.queries), &r.rules),
            R::RAtCharset(r) => hash_combine_string(1, r.encoding),
            R::RAtKeyframes(r) => {
                let mut hash = hash_combine_string(2, r.at_token);
                hash = hash_combine(hash, r.blocks.len() as u32);
                for block in &r.blocks {
                    hash = hash_combine(hash, block.selectors.len() as u32);
                    for sel in &block.selectors {
                        hash = hash_combine_string(hash, sel);
                    }
                    hash = hash_rules(hash, &block.rules);
                }
                hash
            }
            R::RKnownAt(r) => hash_rules(
                hash_tokens(hash_combine_string(3, r.at_token), &r.prelude),
                r.rules.as_deref().unwrap_or_default(),
            ),
            R::RUnknownAt(r) => hash_tokens(hash_tokens(hash_combine_string(4, r.at_token), &r.prelude), &r.block),
            R::RQualified(r) => hash_rules(hash_tokens(6, &r.prelude), &r.rules),
            R::RDeclaration(r) => {
                let hash = if r.key == DUnknown {
                    hash_combine_string(if r.important { 7 } else { 8 }, r.key_text)
                } else {
                    hash_combine(if r.important { 9 } else { 10 }, r.key as u32)
                };
                hash_tokens(hash, &r.value)
            }
            R::RBadDeclaration(r) => hash_tokens(7, &r.tokens),
            R::RComment(r) => hash_combine_string(8, r.text),
            R::RAtLayer(r) => {
                let mut hash = hash_combine(9, r.names.len() as u32);
                for parts in &r.names {
                    hash = hash_combine(hash, parts.len() as u32);
                    for part in parts {
                        hash = hash_combine_string(hash, part);
                    }
                }
                hash_rules(hash, r.rules.as_deref().unwrap_or_default())
            }
        })
    }
}
