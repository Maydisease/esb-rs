//! The export arm of parseStmt (js_parser.go:7116–7406).
use super::js_parser_expr::ExprFlag;
use super::*;
use js_ast::*;
use js_lexer::*;

impl<'a> Parser<'a> {
    pub(super) fn parse_export_stmt(&mut self, loc: Loc, mut opts: ParseStmtOpts<'a>) -> LexResult<Stmt<'a>> {
        let previous_export_keyword = self.esm_export_keyword;
        if opts.is_module_scope {
            self.esm_export_keyword = self.lexer.range();
        } else if !opts.is_namespace_scope {
            return Err(self.lexer.unexpected());
        }
        self.lexer.next()?;
        match self.lexer.token {
            TClass | TConst | TFunction | TVar | TAt => {
                opts.is_export = true;
                self.parse_stmt(opts)
            }
            TImport => {
                // "export import foo = bar"
                if self.options.ts.parse && (opts.is_module_scope || opts.is_namespace_scope) {
                    opts.is_export = true;
                    return self.parse_stmt(opts);
                }
                Err(self.lexer.unexpected())
            }
            TEnum => {
                if !self.options.ts.parse {
                    return Err(self.lexer.unexpected());
                }
                opts.is_export = true;
                self.parse_stmt(opts)
            }
            TIdentifier => {
                if self.lexer.is_contextual_keyword("let") {
                    opts.is_export = true;
                    return self.parse_stmt(opts);
                }

                if self.lexer.is_contextual_keyword("as") {
                    // "export as namespace ns;"
                    self.lexer.next()?;
                    self.lexer.expect_contextual_keyword("namespace")?;
                    self.lexer.expect(TIdentifier)?;
                    self.lexer.expect_or_insert_semicolon()?;
                    return Ok(Stmt { loc, data: S::STypeScript(STypeScript::default()) });
                }

                if self.lexer.is_contextual_keyword("async") {
                    // "export async function foo() {}"
                    let async_range = self.lexer.range();
                    self.lexer.next()?;
                    if self.lexer.has_newline_before {
                        self.log.add_error(
                            Some(&mut self.tracker),
                            Range { loc: Loc { start: async_range.end() }, len: 0 },
                            "Unexpected newline after \"async\"",
                        );
                        return Err(LexerPanic);
                    }
                    self.lexer.expect(TFunction)?;
                    opts.is_export = true;
                    return self.parse_fn_stmt(loc, &opts, true, async_range);
                }

                if self.options.ts.parse {
                    match self.lexer.identifier.string.as_ref() {
                        "type" => {
                            // "export type foo = ..."
                            let type_range = self.lexer.range();
                            self.lexer.next()?;
                            if self.lexer.has_newline_before && !matches!(self.lexer.token, TOpenBrace | TAsterisk) {
                                self.log.add_error(
                                    Some(&mut self.tracker),
                                    Range { loc: Loc { start: type_range.end() }, len: 0 },
                                    "Unexpected newline after \"type\"",
                                );
                                return Err(LexerPanic);
                            }
                            self.skip_type_script_type_stmt(&ParseStmtOpts {
                                is_module_scope: opts.is_module_scope,
                                is_export: true,
                                ..Default::default()
                            })?;
                            return Ok(Stmt { loc, data: S::STypeScript(STypeScript::default()) });
                        }
                        "namespace" | "abstract" | "module" | "interface" => {
                            // "export namespace Foo {}"
                            // "export abstract class Foo {}"
                            // "export module Foo {}"
                            // "export interface Foo {}"
                            opts.is_export = true;
                            return self.parse_stmt(opts);
                        }
                        "declare" => {
                            // "export declare class Foo {}"
                            opts.is_export = true;
                            opts.lexical_decl = LexicalDecl::AllowAll;
                            opts.is_type_script_declare = true;
                            return self.parse_stmt(opts);
                        }
                        _ => {}
                    }
                }
                Err(self.lexer.unexpected())
            }
            TDefault => {
                if !opts.is_module_scope && (!opts.is_namespace_scope || !opts.is_type_script_declare) {
                    return Err(self.lexer.unexpected());
                }
                let default_loc = self.lexer.loc();
                self.lexer.next()?;

                // Also pick up comments after the "default" keyword
                if self.lexer.has_comment_before.has(NO_SIDE_EFFECTS_COMMENT_BEFORE) {
                    opts.has_no_side_effects_comment = true;
                }

                // The default name is lazily generated only if no other name is present
                let create_default_name = |p: &mut Self| {
                    // This must be named "default" for when "--keep-names" is active
                    let r#ref = p.new_symbol(ast::SymbolOther, b"default");
                    p.scopes[p.current_scope].generated.push(r#ref);
                    ast::LocRef { loc: default_loc, r#ref }
                };
                let alloc = self.alloc;
                let export = |value, default_name| Stmt {
                    loc,
                    data: S::SExportDefault(alloc.new_box(SExportDefault { default_name, value })),
                };
                let expr_stmt =
                    |value| Stmt { loc, data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })) };
                // Use the statement name if present, since it's a better name
                let stmt_name = |p: &mut Self, stmt: &Stmt<'a>| {
                    let name = match &stmt.data {
                        S::SFunction(s) => s.r#fn.name.as_ref(),
                        S::SClass(s) => s.class.name.as_ref(),
                        _ => None,
                    };
                    name.map_or_else(
                        || create_default_name(p),
                        |name| ast::LocRef { loc: default_loc, r#ref: name.r#ref },
                    )
                };

                // "export default async function() {}"
                // "export default async function foo() {}"
                if self.lexer.is_contextual_keyword("async") {
                    let async_range = self.lexer.range();
                    self.lexer.next()?;
                    if self.lexer.token == TFunction && !self.lexer.has_newline_before {
                        self.lexer.next()?;
                        let stmt = self.parse_fn_stmt(
                            loc,
                            &ParseStmtOpts {
                                is_name_optional: true,
                                lexical_decl: LexicalDecl::AllowAll,
                                has_no_side_effects_comment: opts.has_no_side_effects_comment,
                                ..Default::default()
                            },
                            true,
                            async_range,
                        )?;
                        if matches!(stmt.data, S::STypeScript(_)) {
                            return Ok(stmt); // This was just a type annotation
                        }
                        let default_name = stmt_name(self, &stmt);
                        return Ok(export(stmt, default_name));
                    }
                    let default_name = create_default_name(self);
                    let prefix = self.parse_async_prefix_expr(async_range, LComma, ExprFlag(0))?;
                    let expr = self.parse_suffix(prefix, LComma, None, ExprFlag(0))?;
                    self.lexer.expect_or_insert_semicolon()?;
                    return Ok(export(expr_stmt(expr), default_name));
                }

                // "export default class {}"
                // "export default class Foo {}"
                // "export default @x class {}"
                // "export default @x class Foo {}"
                // "export default function() {}"
                // "export default function foo() {}"
                // "export default interface Foo {}"
                // "export default interface + 1"
                if matches!(self.lexer.token, TFunction | TClass | TAt)
                    || (self.options.ts.parse && self.lexer.is_contextual_keyword("interface"))
                {
                    let stmt = self.parse_stmt(ParseStmtOpts {
                        deferred_decorators: opts.deferred_decorators,
                        is_name_optional: true,
                        is_export_default: true,
                        lexical_decl: LexicalDecl::AllowAll,
                        has_no_side_effects_comment: opts.has_no_side_effects_comment,
                        ..Default::default()
                    })?;
                    if matches!(stmt.data, S::STypeScript(_) | S::SExpr(_)) {
                        return Ok(stmt); // Handle the "interface" case above
                    }
                    let default_name = stmt_name(self, &stmt);
                    return Ok(export(stmt, default_name));
                }

                let is_identifier = self.lexer.token == TIdentifier;
                let is_abstract = self.lexer.identifier.string == "abstract";
                let expr = self.parse_expr(LComma)?;

                // "export default abstract class {}"
                // "export default abstract class Foo {}"
                if self.options.ts.parse
                    && is_identifier
                    && is_abstract
                    && !self.lexer.has_newline_before
                    && matches!(expr.data, E::EIdentifier(_))
                    && self.lexer.token == TClass
                {
                    let stmt = self.parse_class_stmt(
                        loc,
                        ParseStmtOpts {
                            deferred_decorators: opts.deferred_decorators,
                            is_name_optional: true,
                            ..Default::default()
                        },
                    )?;
                    let default_name = stmt_name(self, &stmt);
                    return Ok(export(stmt, default_name));
                }

                self.lexer.expect_or_insert_semicolon()?;
                let default_name = create_default_name(self);
                Ok(export(expr_stmt(expr), default_name))
            }
            TAsterisk => {
                if !opts.is_module_scope && (!opts.is_namespace_scope || !opts.is_type_script_declare) {
                    return Err(self.lexer.unexpected());
                }
                self.lexer.next()?;
                let namespace_ref;
                let mut alias = None;
                let path;
                if self.lexer.is_contextual_keyword("as") {
                    // "export * as ns from 'path'"
                    self.lexer.next()?;
                    let name = self.parse_clause_alias("export")?;
                    namespace_ref = self.store_name_in_ref(&name);
                    alias = Some(
                        self.alloc
                            .new_box(ExportStarAlias { loc: self.lexer.loc(), original_name: self.name_text(&name) }),
                    );
                    self.lexer.next()?;
                    self.lexer.expect_contextual_keyword("from")?;
                    path = self.parse_path()?;
                } else {
                    // "export * from 'path'"
                    self.lexer.expect_contextual_keyword("from")?;
                    path = self.parse_path()?;
                    let mut name = path_name(&path.1);
                    name.push_str("_star");
                    namespace_ref = self.store_allocated_name_in_ref(self.alloc.slice(name.as_bytes()));
                }
                let (range, text, assert_or_with, flags) = path;
                let import_record_index =
                    self.add_import_record(ast::ImportStmt, ast::EvaluationPhase, range, text, assert_or_with, flags);

                // Export-star statements anywhere in the file disable top-level const
                // local prefix because import cycles can be used to trigger TDZ
                self.scopes[self.current_scope].is_after_const_local_prefix = true;
                self.lexer.expect_or_insert_semicolon()?;
                Ok(Stmt {
                    loc,
                    data: S::SExportStar(self.alloc.new_box(SExportStar { namespace_ref, alias, import_record_index })),
                })
            }
            TOpenBrace => {
                if !opts.is_module_scope && (!opts.is_namespace_scope || !opts.is_type_script_declare) {
                    return Err(self.lexer.unexpected());
                }
                let (items, is_single_line) = self.parse_export_clause()?;
                if self.lexer.is_contextual_keyword("from") {
                    // "export {} from 'path'"
                    self.lexer.next()?;
                    let (range, text, assert_or_with, flags) = self.parse_path()?;
                    let import_record_index = self.add_import_record(
                        ast::ImportStmt,
                        ast::EvaluationPhase,
                        range,
                        text,
                        assert_or_with,
                        flags,
                    );
                    let name =
                        "import_".to_owned() + &path_name(&self.import_records[import_record_index as usize].path.text);
                    let namespace_ref = self.store_allocated_name_in_ref(self.alloc.slice(name.as_bytes()));

                    // Export clause statements anywhere in the file disable top-level const
                    // local prefix because import cycles can be used to trigger TDZ
                    self.scopes[self.current_scope].is_after_const_local_prefix = true;
                    self.lexer.expect_or_insert_semicolon()?;
                    return Ok(Stmt {
                        loc,
                        data: S::SExportFrom(self.alloc.new_box(SExportFrom {
                            items,
                            namespace_ref,
                            import_record_index,
                            is_single_line,
                        })),
                    });
                }
                self.lexer.expect_or_insert_semicolon()?;
                Ok(Stmt { loc, data: S::SExportClause(self.alloc.new_box(SExportClause { items, is_single_line })) })
            }
            TEquals => {
                // "export = value;"
                self.esm_export_keyword = previous_export_keyword; // This wasn't an ESM export statement after all
                if self.options.ts.parse {
                    self.lexer.next()?;
                    let value = self.parse_expr(LLowest)?;
                    self.lexer.expect_or_insert_semicolon()?;
                    return Ok(Stmt { loc, data: S::SExportEquals(self.alloc.new_box(SExportEquals { value })) });
                }
                Err(self.lexer.unexpected())
            }
            _ => Err(self.lexer.unexpected()),
        }
    }
}

// Note: Only the ASCII identifier derived from the path uses the string API.
// Invalid bytes are gaps just like any non-ASCII rune. The import record keeps
// the original bytes, including WTF-8 encodings of lone surrogates.
pub(super) fn path_name(path: &[u8]) -> String {
    generate_non_unique_name_from_path(&go_std::utf8::to_string_like_go(path))
}
