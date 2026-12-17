//! Port of esbuild's "internal/css_ast/css_ast.go".

use std::collections::HashMap;
use std::vec::Vec as StdVec;

use arena::{Alloc, Box, CloneIn, Vec};
use ast::{ImportRecord, LocRef, Ref, SymbolMap};
use css_lexer::{TComma, TSymbol, T, TURL};
use go_std::go_flags;
use helpers::{hash_combine, hash_combine_string};
use logger::Loc;

// CSS syntax comes in two layers: a minimal syntax that generally accepts
// anything that looks vaguely like CSS, and a large set of built-in rules
// (the things browsers actually interpret). That way CSS parsers can read
// unknown rules and skip over them without having to stop due to errors.
//
// This AST format is mostly just the minimal syntax. It parses unknown rules
// into a tree with enough information that it can write them back out again.
// There are some additional layers of syntax including selectors and @-rules
// which allow for better pretty-printing and minification.
//
// Most of the AST just references ranges of the original file by keeping the
// original "Token" values around from the lexer. This is a memory-efficient
// representation that helps provide good parsing and printing performance.

// Note: Like js_ast::AST, the parser result owns the symbol table, import
// records and other metadata outside the arena. The rules live in the arena.
#[derive(Debug, Default)]
pub struct AST<'a> {
    pub symbols: StdVec<ast::Symbol<'a>>,
    pub char_freq: Option<std::boxed::Box<ast::CharFreq>>,
    pub import_records: StdVec<ImportRecord>,
    pub rules: Vec<'a, crate::Rule<'a>>,
    pub source_map_comment: logger::Span,
    pub approximate_line_count: i32,
    pub local_symbols: StdVec<LocRef>,
    pub local_scope: HashMap<&'a [u8], LocRef>,
    pub global_scope: HashMap<&'a [u8], LocRef>,
    pub composes: HashMap<Ref, Composes<'a>>,
    // These contain all layer names in the file. It can be used to replace the
    // layer-related side effects of importing this file. They are split into two
    // groups (those before and after "@import" rules) so that the linker can put
    // them in the right places.
    pub layers_pre_import: StdVec<StdVec<&'a [u8]>>,
    pub layers_post_import: StdVec<StdVec<&'a [u8]>>,
}

#[derive(Debug, Default)]
pub struct Composes<'a> {
    // Note that each of these can be either local or global. Local examples:
    //
    //   .foo { composes: bar }
    //   .bar { color: red }
    //
    // Global examples:
    //
    //   .foo { composes: bar from global }
    //   .foo :global { composes: bar }
    //   .foo { :global { composes: bar } }
    //   :global .bar { color: red }
    //
    pub names: StdVec<LocRef>,
    // Each of these is local in another file. For example:
    //
    //   .foo { composes: bar from "bar.css" }
    //   .foo { composes: bar from url(bar.css) }
    //
    pub imported_names: StdVec<ImportedComposesName<'a>>,
    // This tracks what CSS properties each class uses so that we can warn when
    // "composes" is used incorrectly to compose two classes from separate files
    // that declare the same CSS properties.
    pub properties: HashMap<&'a [u8], Loc>,
}

#[derive(Debug, Default)]
pub struct ImportedComposesName<'a> {
    pub alias: &'a [u8],
    pub alias_loc: Loc,
    pub import_record_index: u32,
}

// We create a lot of tokens, so make sure this layout is memory-efficient.
// The layout here isn't optimal because it biases for convenience (e.g.
// "string" could be shorter) but at least the ordering of fields was
// deliberately chosen to minimize size.
#[derive(Debug, Default, PartialEq)]
pub struct Token<'a> {
    // Contains the child tokens for component values that are simple blocks.
    // These are either "(", "{", "[", or function tokens. The closing token is
    // implicit and is not stored.
    pub children: Option<Box<'a, Vec<'a, Token<'a>>>>, // 8 bytes

    // This is the raw contents of the token most of the time. However, it
    // contains the decoded string contents for "TString" tokens.
    pub text: &'a [u8], // 16 bytes

    // The source location at the start of the token
    pub loc: Loc, // 4 bytes

    // URL tokens have an associated import record at the top-level of the AST.
    // This index points to that import record.
    //
    // Symbol tokens have an associated symbol. This index is the "InnerIndex"
    // of the "Ref" for this symbol. The "SourceIndex" for the "Ref" is just
    // the source index of the file for this AST.
    pub payload_index: u32, // 4 bytes

    // The division between the number and the unit for "TDimension" tokens.
    pub unit_offset: u16, // 2 bytes

    // This will never be "TWhitespace" because whitespace isn't stored as a
    // token directly. Instead it is stored in "HasWhitespaceAfter" on the
    // previous token. This is to make it easier to pattern-match against
    // tokens when handling CSS rules, since whitespace almost always doesn't
    // matter. That way you can pattern match against e.g. "rgb(r, g, b)" and
    // not have to handle all possible combinations of embedded whitespace
    // tokens.
    //
    // There is one exception to this: when in verbatim whitespace mode and
    // the token list is non-empty and is only whitespace tokens. In that case
    // a single whitespace token is emitted. This is because otherwise there
    // would be no tokens to attach the whitespace before/after flags to.
    pub kind: T, // 1 byte

    // These flags indicate the presence of a "TWhitespace" token before or after
    // this token. There should be whitespace printed between two tokens if either
    // token indicates that there should be whitespace. Note that whitespace may
    // be altered by processing in certain situations (e.g. minification).
    pub whitespace: WhitespaceFlags, // 1 byte
}

go_flags! {
    pub struct WhitespaceFlags(u8);
    const WHITESPACE_BEFORE = 1 << 0;
    const WHITESPACE_AFTER = 1 << 1;
}

// This is necessary when comparing tokens between two different files
#[derive(Debug, Default)]
pub struct CrossFileEqualityCheck<'a> {
    pub import_records_a: &'a [ImportRecord],
    pub import_records_b: &'a [ImportRecord],
    // Note: Borrow the symbol map so FollowSymbols compresses the original links.
    pub symbols: Option<&'a SymbolMap<'a>>,
    pub source_index_a: u32,
    pub source_index_b: u32,
}

impl CrossFileEqualityCheck<'_> {
    pub fn refs_are_equivalent(check: Option<&Self>, a: Ref, b: Ref) -> bool {
        if a == b {
            return true;
        }
        let Some(symbols) = check.and_then(|c| c.symbols) else { return false };
        let a = ast::follow_symbols(symbols, a);
        let b = ast::follow_symbols(symbols, b);
        if a == b {
            return true;
        }
        let a = symbols.get(a);
        let b = symbols.get(b);
        a.kind == ast::SymbolGlobalCSS && b.kind == ast::SymbolGlobalCSS && a.original_name == b.original_name
    }
}

impl Token<'_> {
    pub fn equal(&self, b: &Token, check: Option<&CrossFileEqualityCheck>) -> bool {
        if self.kind != b.kind || self.text != b.text || self.whitespace != b.whitespace {
            return false;
        }

        // URLs should be compared based on the text of the associated import record
        // (which is what will actually be printed) instead of the original text
        if self.kind == TURL {
            if let Some(check) = check {
                // If the tokens come from separate files, compare the import records
                // themselves instead of comparing the indices. This can happen when
                // the linker runs a "DuplicateRuleRemover" during bundling. This
                // doesn't compare the source indices because at this point during
                // linking, paths inside the bundle (e.g. due to the "copy" loader)
                // should have already been converted into text (e.g. the "unique key"
                // string).
                if check.import_records_a[self.payload_index as usize].path.text
                    != check.import_records_b[b.payload_index as usize].path.text
                {
                    return false;
                }
            } else if self.payload_index != b.payload_index {
                // If both tokens are in the same file, just compare the index
                return false;
            }
        }

        // Symbols should be compared based on the symbol reference instead of the
        // original text
        if self.kind == TSymbol {
            if let Some(check) = check {
                // If the tokens come from separate files, compare the symbols themselves
                let a = Ref { source_index: check.source_index_a, inner_index: self.payload_index };
                let b = Ref { source_index: check.source_index_b, inner_index: b.payload_index };
                if !CrossFileEqualityCheck::refs_are_equivalent(Some(check), a, b) {
                    return false;
                }
            } else if self.payload_index != b.payload_index {
                // If both tokens are in the same file, just compare the index
                return false;
            }
        }
        match (&self.children, &b.children) {
            (None, None) => true,
            (Some(a), Some(b)) => tokens_equal(a, b, check),
            _ => false,
        }
    }

    pub fn equal_ignoring_whitespace(&self, b: &Token) -> bool {
        self.kind == b.kind
            && self.text == b.text
            && self.payload_index == b.payload_index
            && match (&self.children, &b.children) {
                (None, None) => true,
                (Some(a), Some(b)) => tokens_equal_ignoring_whitespace(a, b),
                _ => false,
            }
    }
}

pub fn tokens_equal(a: &[Token], b: &[Token], check: Option<&CrossFileEqualityCheck>) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.equal(b, check))
}

pub fn hash_tokens(mut hash: u32, tokens: &[Token]) -> u32 {
    hash = hash_combine(hash, tokens.len() as u32);
    for t in tokens {
        hash = hash_combine(hash, t.kind as u32);
        if t.kind != TURL {
            hash = hash_combine_string(hash, t.text);
        }
        if let Some(children) = &t.children {
            hash = hash_tokens(hash, children);
        }
    }
    hash
}

pub fn tokens_equal_ignoring_whitespace(a: &[Token], b: &[Token]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.equal_ignoring_whitespace(b))
}

pub fn tokens_are_comma_separated(tokens: &[Token]) -> bool {
    (tokens.len() & 1) != 0 && tokens.iter().skip(1).step_by(2).all(|t| t.kind == TComma)
}

impl<'a> CloneIn<'a> for Token<'a> {
    fn clone_in(&self, alloc: Alloc<'a>) -> Self {
        // Note: Only the immutable text is shared. Each copy owns its children.
        Self { children: self.children.clone_in(alloc), ..*self }
    }
}

pub fn clone_tokens_without_import_records<'a>(alloc: Alloc<'a>, tokens_in: &[Token<'a>]) -> Vec<'a, Token<'a>> {
    alloc.vec_from_iter(tokens_in.iter().map(|t| t.clone_in(alloc)))
}

// Note: Append to the caller's output lists in place instead of returning updated Go slice headers.
pub fn clone_tokens_with_import_records<'a>(
    alloc: Alloc<'a>,
    tokens_in: &[Token<'a>],
    import_records_in: &[ImportRecord],
    tokens_out: &mut Vec<'a, Token<'a>>,
    import_records_out: &mut StdVec<ImportRecord>,
) {
    // Preallocate the output array if we can
    tokens_out.reserve(alloc, tokens_in.len());
    for input in tokens_in {
        // Clear the source mapping if this token is being used in another file
        let mut t = Token { loc: Loc::default(), children: None, ..*input };
        // If this is a URL token, also clone the import record
        if t.kind == TURL {
            let index = import_records_out.len();
            import_records_out.push(import_records_in[t.payload_index as usize].clone());
            t.payload_index = index as u32;
        }
        // Also search for URL tokens in this token's children
        if let Some(children) = &input.children {
            let mut cloned = alloc.new_vec();
            clone_tokens_with_import_records(alloc, children, import_records_in, &mut cloned, import_records_out);
            t.children = Some(alloc.new_box(cloned));
        }
        tokens_out.push(alloc, t);
    }
}

// Note: Public so the integration test can exercise this otherwise unused Go helper.
pub fn tokens_contain_ampersand_recursive(tokens: &[Token]) -> bool {
    tokens.iter().any(|t| {
        t.kind == css_lexer::TDelimAmpersand
            || t.children.as_ref().is_some_and(|children| tokens_contain_ampersand_recursive(children))
    })
}
