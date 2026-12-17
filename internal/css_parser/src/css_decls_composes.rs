//! Port of esbuild's "internal/css_parser/css_decls_composes.go".

use std::vec::Vec as StdVec;

use ast::{ImportComposesFrom, ImportRecord, Ref};
use css_ast::{ImportedComposesName, Token};
use css_lexer::{range_of_identifier, TBadURL, TIdent, TString, TUnterminatedString, TURL};
use go_std::{strconv, strings::equal_fold, utf8::to_string_like_go};
use logger::{Loc, Path, Range, Warning, MSG_ID_CSS_CSS_SYNTAX_ERROR};

use crate::css_parser::{bytes_to_arena_str, Parser};

#[derive(Default)]
pub(crate) struct ComposesContext {
    pub(crate) parent_refs: StdVec<Ref>,
    pub(crate) parent_range: Range,
    pub(crate) problem_range: Range,
}

impl<'a> Parser<'a, '_> {
    pub(crate) fn handle_composes_pragma(&mut self, context: &ComposesContext, tokens: &[Token<'a>]) {
        struct NameWithLoc<'a> {
            loc: Loc,
            text: &'a str,
        }
        let mut names: StdVec<NameWithLoc<'a>> = StdVec::new();
        let mut from_global = false;

        for (i, t) in tokens.iter().enumerate() {
            if t.kind == TIdent {
                // Check for a "from" clause at the end
                if equal_fold(&to_string_like_go(t.text), "from") && i + 2 == tokens.len() {
                    let last = &tokens[i + 1];

                    // A string or a URL is an external file
                    if last.kind == TString || last.kind == TURL {
                        let import_record_index = if last.kind == TString {
                            let idx = self.import_records.len() as u32;
                            self.import_records.push(ImportRecord {
                                kind: ImportComposesFrom,
                                path: Path {
                                    text: String::from_utf8_lossy(last.text).into_owned(),
                                    ..Default::default()
                                },
                                range: self.source.range_of_string(last.loc),
                                ..Default::default()
                            });
                            idx
                        } else {
                            let idx = last.payload_index;
                            self.import_records[idx as usize].kind = ImportComposesFrom;
                            idx
                        };
                        for &parent_ref in &context.parent_refs {
                            let composes = self.composes.get_mut(&parent_ref).unwrap();
                            for name in &names {
                                composes.imported_names.push(ImportedComposesName {
                                    import_record_index,
                                    alias: name.text,
                                    alias_loc: name.loc,
                                });
                            }
                        }
                        return;
                    }

                    // An identifier must be "global"
                    if last.kind == TIdent {
                        if equal_fold(&to_string_like_go(last.text), "global") {
                            from_global = true;
                            break;
                        }

                        self.log.add_id(
                            MSG_ID_CSS_CSS_SYNTAX_ERROR,
                            Warning,
                            Some(&mut self.tracker),
                            range_of_identifier(self.source, last.loc),
                            format!("\"composes\" declaration uses invalid location {}", strconv::quote(last.text)),
                        );
                        self.prev_error = t.loc;
                        return;
                    }
                }

                names.push(NameWithLoc { loc: t.loc, text: bytes_to_arena_str(self.alloc, t.text) });
                continue;
            }

            // Any unexpected tokens are a syntax error
            let text = match t.kind {
                TURL | TBadURL | TString | TUnterminatedString => format!("Unexpected {}", t.kind.string()),
                _ => format!("Unexpected {}", strconv::quote(t.text)),
            };
            self.log.add_id(
                MSG_ID_CSS_CSS_SYNTAX_ERROR,
                Warning,
                Some(&mut self.tracker),
                Range { loc: t.loc, len: 0 },
                text,
            );
            self.prev_error = t.loc;
            return;
        }

        // If we get here, all of these names are not references to another file
        let old = self.make_local_symbols;
        if from_global {
            self.make_local_symbols = false;
        }
        for &parent_ref in &context.parent_refs {
            for name in &names {
                let loc_ref = self.symbol_for_name(name.loc, name.text);
                self.composes.get_mut(&parent_ref).unwrap().names.push(loc_ref);
            }
        }
        self.make_local_symbols = old;
    }
}
