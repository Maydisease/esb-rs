//! The import arm of parseStmt (js_parser.go:7935–8207).
use super::js_parser_exports::path_name;
use super::*;
use js_ast::{LLowest, SExpr, SImport, Stmt, S};
use js_lexer::{range_of_identifier, T::*};

impl<'a> Parser<'a> {
    pub(super) fn parse_import_stmt(&mut self, loc: Loc, mut opts: ParseStmtOpts<'a>) -> LexResult<Stmt<'a>> {
        let previous_import_statement_keyword = self.esm_import_statement_keyword;
        self.esm_import_statement_keyword = self.lexer.range();
        self.lexer.next()?;
        let mut stmt = SImport::default();
        let mut phase = ast::EvaluationPhase;
        let mut was_originally_bare_import = false;

        // "export import foo = bar"
        // "import foo = bar" in a namespace
        if (opts.is_export || (opts.is_namespace_scope && !opts.is_type_script_declare))
            && self.lexer.token != TIdentifier
        {
            return Err(self.lexer.expected(TIdentifier));
        }

        'syntax_before_path: {
            match self.lexer.token {
                TOpenParen | TDot => {
                    // "import('path')"
                    // "import.meta"
                    self.esm_import_statement_keyword = previous_import_statement_keyword; // This wasn't an ESM import statement after all
                    let expr = self.parse_import_expr(loc, LLowest)?;
                    let value = self.parse_suffix(expr, LLowest, None, Default::default())?;
                    self.lexer.expect_or_insert_semicolon()?;
                    return Ok(Stmt { loc, data: S::SExpr(self.alloc.new_box(SExpr { value, ..Default::default() })) });
                }
                TStringLiteral | TNoSubstitutionTemplateLiteral => {
                    // "import 'path'"
                    if !opts.is_module_scope && (!opts.is_namespace_scope || !opts.is_type_script_declare) {
                        return Err(self.lexer.unexpected());
                    }

                    was_originally_bare_import = true;
                }
                TAsterisk => {
                    // "import * as ns from 'path'"
                    if !opts.is_module_scope && (!opts.is_namespace_scope || !opts.is_type_script_declare) {
                        return Err(self.lexer.unexpected());
                    }

                    self.lexer.next()?;
                    self.lexer.expect_contextual_keyword("as")?;
                    stmt.namespace_ref = self.current_name_ref();
                    stmt.star_name_loc = Some(self.lexer.loc());
                    self.lexer.expect(TIdentifier)?;
                    self.lexer.expect_contextual_keyword("from")?;
                }
                TOpenBrace => {
                    // "import {item1, item2} from 'path'"
                    if !opts.is_module_scope && (!opts.is_namespace_scope || !opts.is_type_script_declare) {
                        return Err(self.lexer.unexpected());
                    }

                    let (items, is_single_line) = self.parse_import_clause()?;
                    stmt.items = Some(items);
                    stmt.is_single_line = is_single_line;
                    self.lexer.expect_contextual_keyword("from")?;
                }
                TIdentifier => {
                    // "import defaultItem from 'path'"
                    // "import foo = bar"
                    if !opts.is_module_scope && !opts.is_namespace_scope {
                        return Err(self.lexer.unexpected());
                    }

                    let default_name = self.lexer.identifier.clone();
                    let default_loc = self.lexer.loc();
                    let default_raw = self.lexer.raw();
                    let is_defer_name = default_raw == b"defer";
                    let is_source_name = default_raw == b"source";
                    self.lexer.next()?;

                    if is_defer_name && self.lexer.token == TAsterisk {
                        // "import defer * as foo from 'bar';"
                        self.mark_syntax_feature(compat::IMPORT_DEFER, range_of_identifier(self.source, default_loc));
                        phase = ast::DeferPhase;
                        self.lexer.next()?;
                        self.lexer.expect_contextual_keyword("as")?;
                        stmt.namespace_ref = self.current_name_ref();
                        stmt.star_name_loc = Some(self.lexer.loc());
                        self.lexer.expect(TIdentifier)?;
                        self.lexer.expect_contextual_keyword("from")?;
                        break 'syntax_before_path;
                    }

                    if is_source_name && self.lexer.token == TIdentifier {
                        if self.lexer.raw() == b"from" {
                            let name_substring = self.lexer.identifier.clone();
                            let name_loc = self.lexer.loc();
                            self.lexer.next()?;
                            if self.lexer.is_contextual_keyword("from") {
                                // "import source from from 'foo';"
                                self.mark_syntax_feature(
                                    compat::IMPORT_SOURCE,
                                    range_of_identifier(self.source, default_loc),
                                );
                                phase = ast::SourcePhase;
                                stmt.default_name =
                                    Some(ast::LocRef { loc: name_loc, r#ref: self.store_name_in_ref(&name_substring) });
                                self.lexer.next()?;
                            } else {
                                // "import source from 'foo';"
                                stmt.default_name = Some(ast::LocRef {
                                    loc: default_loc,
                                    r#ref: self.store_name_in_ref(&default_name),
                                });
                            }
                            break 'syntax_before_path;
                        }

                        // "import source foo from 'bar';"
                        self.mark_syntax_feature(compat::IMPORT_SOURCE, range_of_identifier(self.source, default_loc));
                        phase = ast::SourcePhase;
                        stmt.default_name = Some(ast::LocRef { loc: self.lexer.loc(), r#ref: self.current_name_ref() });
                        self.lexer.next()?;
                        self.lexer.expect_contextual_keyword("from")?;
                        break 'syntax_before_path;
                    }

                    let default_ref = self.store_identifier_in_ref(&default_name, default_raw);
                    stmt.default_name = Some(ast::LocRef { loc: default_loc, r#ref: default_ref });

                    if self.options.ts.parse {
                        // Skip over type-only imports
                        if default_name.string == "type" {
                            match self.lexer.token {
                                TIdentifier => {
                                    let name_substring =
                                        self.identifier_bytes(&self.lexer.identifier, self.lexer.raw());
                                    let name_loc = self.lexer.loc();
                                    self.lexer.next()?;
                                    if self.lexer.token == TEquals {
                                        // "import type foo = require('bar');"
                                        // "import type foo = bar.baz;"
                                        opts.is_type_script_declare = true;
                                        return self.parse_type_script_import_equals_stmt(
                                            loc,
                                            opts,
                                            name_loc,
                                            name_substring,
                                        );
                                    } else if self.lexer.token == TStringLiteral && name_substring == b"from" {
                                        // "import type from 'bar';"
                                        break 'syntax_before_path;
                                    } else {
                                        // "import type foo from 'bar';"
                                        self.lexer.expect_contextual_keyword("from")?;
                                        self.parse_path()?;
                                        self.lexer.expect_or_insert_semicolon()?;
                                        return Ok(Stmt { loc, data: S::STypeScript(Default::default()) });
                                    }
                                }
                                TAsterisk => {
                                    // "import type * as foo from 'bar';"
                                    self.lexer.next()?;
                                    self.lexer.expect_contextual_keyword("as")?;
                                    self.lexer.expect(TIdentifier)?;
                                    self.lexer.expect_contextual_keyword("from")?;
                                    self.parse_path()?;
                                    self.lexer.expect_or_insert_semicolon()?;
                                    return Ok(Stmt { loc, data: S::STypeScript(Default::default()) });
                                }
                                TOpenBrace => {
                                    // "import type {foo} from 'bar';"
                                    self.parse_import_clause()?;
                                    self.lexer.expect_contextual_keyword("from")?;
                                    self.parse_path()?;
                                    self.lexer.expect_or_insert_semicolon()?;
                                    return Ok(Stmt { loc, data: S::STypeScript(Default::default()) });
                                }
                                _ => {}
                            }
                        }

                        // Parse TypeScript import assignment statements
                        if self.lexer.token == TEquals
                            || opts.is_export
                            || (opts.is_namespace_scope && !opts.is_type_script_declare)
                        {
                            self.esm_import_statement_keyword = previous_import_statement_keyword; // This wasn't an ESM import statement after all
                            return self.parse_type_script_import_equals_stmt(
                                loc,
                                opts,
                                default_loc,
                                self.load_name_from_ref(default_ref),
                            );
                        }
                    }

                    if self.lexer.token == TComma {
                        self.lexer.next()?;
                        match self.lexer.token {
                            TAsterisk => {
                                // "import defaultItem, * as ns from 'path'"
                                self.lexer.next()?;
                                self.lexer.expect_contextual_keyword("as")?;
                                stmt.namespace_ref = self.current_name_ref();
                                stmt.star_name_loc = Some(self.lexer.loc());
                                self.lexer.expect(TIdentifier)?;
                            }
                            TOpenBrace => {
                                // "import defaultItem, {item1, item2} from 'path'"
                                let (items, is_single_line) = self.parse_import_clause()?;
                                stmt.items = Some(items);
                                stmt.is_single_line = is_single_line;
                            }
                            _ => return Err(self.lexer.unexpected()),
                        }
                    }

                    self.lexer.expect_contextual_keyword("from")?;
                }
                _ => return Err(self.lexer.unexpected()),
            }
        }

        let (path_loc, path_text, assert_or_with, mut flags) = self.parse_path()?;
        self.lexer.expect_or_insert_semicolon()?;

        // If TypeScript's "preserveValueImports": true setting is active, TypeScript's
        // "importsNotUsedAsValues": "preserve" setting is NOT active, and the import
        // clause is present and empty (or is non-empty but filled with type-only
        // items), then the import statement should still be removed entirely to match
        // the behavior of the TypeScript compiler:
        //
        //   // Keep these
        //   import 'x'
        //   import { y } from 'x'
        //   import { y, type z } from 'x'
        //
        //   // Remove these
        //   import {} from 'x'
        //   import { type y } from 'x'
        //
        //   // Remove the items from these
        //   import d, {} from 'x'
        //   import d, { type y } from 'x'
        //
        if self.options.ts.parse
            && self.options.ts.config.unused_import_flags() == config::TS_UNUSED_IMPORT_KEEP_VALUES
            && stmt.items.as_ref().is_some_and(|items| items.is_empty())
        {
            if stmt.default_name.is_none() {
                return Ok(Stmt { loc, data: S::STypeScript(Default::default()) });
            }
            stmt.items = None;
        }

        if was_originally_bare_import {
            flags |= ast::WAS_ORIGINALLY_BARE_IMPORT;
        }
        stmt.import_record_index =
            self.add_import_record(ast::ImportStmt, phase, path_loc, path_text, assert_or_with, flags);

        if let Some(star_name_loc) = stmt.star_name_loc {
            let name = self.load_name_from_ref(stmt.namespace_ref);
            stmt.namespace_ref = self.declare_symbol(ast::SymbolImport, star_name_loc, name);
        } else {
            // Generate a symbol for the namespace
            let name =
                "import_".to_owned() + &path_name(&self.import_records[stmt.import_record_index as usize].path.text);
            stmt.namespace_ref = self.new_symbol(ast::SymbolOther, self.alloc.slice(name.as_bytes()));
            self.scopes[self.current_scope].generated.push(stmt.namespace_ref);
        }
        let mut item_refs = HashMap::default();

        // Link the default item to the namespace
        if let Some(default_name) = &mut stmt.default_name {
            let name = self.load_name_from_ref(default_name.r#ref);
            let r = self.declare_symbol(ast::SymbolImport, default_name.loc, name);
            self.is_import_item.insert(r, true);
            default_name.r#ref = r;
        }

        // Link each import item to the namespace
        if let Some(items) = &mut stmt.items {
            for item in items {
                let name = self.load_name_from_ref(item.name.r#ref);
                let r = self.declare_symbol(ast::SymbolImport, item.name.loc, name);
                self.check_for_unrepresentable_identifier(item.alias_loc, item.alias.as_bytes());
                self.is_import_item.insert(r, true);
                item.name.r#ref = r;
                item_refs.insert(item.alias.as_bytes(), ast::LocRef { loc: item.name.loc, r#ref: r });
            }
        }

        // Track the items for this namespace
        self.import_items_for_namespace.insert(
            stmt.namespace_ref,
            NamespaceImportItems { entries: item_refs, import_record_index: stmt.import_record_index },
        );

        // Import statements anywhere in the file disable top-level const
        // local prefix because import cycles can be used to trigger TDZ
        self.scopes[self.current_scope].is_after_const_local_prefix = true;
        Ok(Stmt { loc, data: S::SImport(self.alloc.new_box(stmt)) })
    }
}
