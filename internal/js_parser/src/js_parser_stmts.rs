//! Statement parsing (js_parser.go:7101–8656).
use super::js_parser_expr::ExprFlag;
use super::*;
use arena::CloneIn;
use js_ast::*;
use js_lexer::*;
use std::borrow::Cow;

impl<'a> Parser<'a> {
    // Note: Suspend statements that need a nested body on an explicit
    // stack. The frames own the unfinished nodes, so blocks and chains of
    // control-flow statements do not use the native call stack.
    pub(super) fn parse_stmt(&mut self, opts: ParseStmtOpts<'a>) -> LexResult<Stmt<'a>> {
        let mut pending = Vec::new();
        let result = self.parse_stmt_inner(opts, &mut pending);
        // Run the deferred scope pops on syntax errors too.
        for (stmt, _) in pending.into_iter().rev() {
            if matches!(
                stmt.data,
                S::SBlock(_) | S::SLabel(_) | S::SSwitch(_) | S::SFor(_) | S::SForIn(_) | S::SForOf(_)
            ) {
                self.pop_scope();
            }
        }
        result
    }

    fn parse_stmt_inner(
        &mut self,
        mut opts: ParseStmtOpts<'a>,
        pending: &mut Vec<(Stmt<'a>, i32)>,
    ) -> LexResult<Stmt<'a>> {
        let mut switches = Vec::new();
        'parse: loop {
            let loc = self.lexer.loc();
            if self.lexer.has_comment_before.has(NO_SIDE_EFFECTS_COMMENT_BEFORE) {
                opts.has_no_side_effects_comment = true;
            }

            // Do not attach any leading comments to the next expression
            self.lexer.comments_before_token.clear();
            let mut stmt = match self.lexer.token {
                TIf => {
                    self.lexer.next()?;
                    self.lexer.expect(TOpenParen)?;
                    let test = self.parse_expr(LLowest)?;
                    self.lexer.expect(TCloseParen)?;
                    let is_single_line_yes = self.is_single_line_body();
                    let data = S::SIf(self.alloc.new_box(SIf { test, is_single_line_yes, ..Default::default() }));
                    pending.push((Stmt { loc, data }, -1));
                    opts = ParseStmtOpts { lexical_decl: LexicalDecl::AllowFnInsideIf, ..Default::default() };
                    continue;
                }
                TDo => {
                    self.lexer.next()?;
                    let data = S::SDoWhile(self.alloc.new_box(SDoWhile::default()));
                    pending.push((Stmt { loc, data }, -1));
                    opts = ParseStmtOpts::default();
                    continue;
                }
                TWhile => {
                    self.lexer.next()?;
                    self.lexer.expect(TOpenParen)?;
                    let test = self.parse_expr(LLowest)?;
                    self.lexer.expect(TCloseParen)?;
                    let is_single_line_body = self.is_single_line_body();
                    let data =
                        S::SWhile(self.alloc.new_box(SWhile { test, is_single_line_body, ..Default::default() }));
                    pending.push((Stmt { loc, data }, -1));
                    opts = ParseStmtOpts::default();
                    continue;
                }
                TWith => {
                    self.lexer.next()?;
                    self.lexer.expect(TOpenParen)?;
                    let value = self.parse_expr(LLowest)?;
                    let body_loc = self.lexer.loc();
                    self.lexer.expect(TCloseParen)?;

                    // Push a scope so we make sure to prevent any bare identifiers referenced
                    // within the body from being renamed. Renaming them might change the
                    // semantics of the code.
                    self.push_scope_for_parse_pass(ScopeWith, body_loc);
                    let is_single_line_body = self.is_single_line_body();
                    let data = S::SWith(self.alloc.new_box(SWith {
                        value,
                        body_loc,
                        is_single_line_body,
                        ..Default::default()
                    }));
                    pending.push((Stmt { loc, data }, -1));
                    opts = ParseStmtOpts::default();
                    continue;
                }
                TSwitch => {
                    let (mut switch, mut state) = self.parse_switch_header()?;
                    let more = self.parse_switch_cases(&mut switch, &mut state);
                    if matches!(more, Ok(true)) {
                        switches.push(state);
                        pending.push((Stmt { loc, data: S::SSwitch(self.alloc.new_box(switch)) }, -1));
                        opts = ParseStmtOpts {
                            lexical_decl: LexicalDecl::AllowAll,
                            is_case_body: true,
                            ..Default::default()
                        };
                        continue;
                    }
                    self.pop_scope();
                    more?;
                    Stmt { loc, data: S::SSwitch(self.alloc.new_box(switch)) }
                }
                TTry => {
                    let mut s = self.parse_try_header(loc)?;
                    let mut return_start = -1;
                    let more = self.parse_try_clauses(&mut s, &mut return_start)?;
                    let stmt = Stmt { loc, data: S::STry(self.alloc.new_box(s)) };
                    if more {
                        pending.push((stmt, return_start));
                        opts = ParseStmtOpts { lexical_decl: LexicalDecl::AllowAll, ..Default::default() };
                        continue;
                    }
                    stmt
                }
                TFor => {
                    self.push_scope_for_parse_pass(ScopeBlock, loc);
                    let data = match self.parse_for_header() {
                        Ok(data) => data,
                        Err(err) => {
                            self.pop_scope();
                            return Err(err);
                        }
                    };
                    pending.push((Stmt { loc, data }, -1));
                    opts = ParseStmtOpts::default();
                    continue;
                }
                TOpenBrace => {
                    self.push_scope_for_parse_pass(ScopeBlock, loc);
                    let data = S::SBlock(self.alloc.new_box(SBlock::default()));
                    pending.push((Stmt { loc, data }, -1));
                    self.lexer.next()?;
                    let S::SBlock(block) = &mut pending.last_mut().unwrap().0.data else { unreachable!() };
                    self.preserve_legal_comments(&mut block.stmts);
                    if self.lexer.token != TCloseBrace {
                        opts = ParseStmtOpts { lexical_decl: LexicalDecl::AllowAll, ..Default::default() };
                        continue;
                    }
                    block.close_brace_loc = self.lexer.loc();
                    self.lexer.next()?;
                    self.pop_scope();
                    pending.pop().unwrap().0
                }
                _ => {
                    let lexical_decl = opts.lexical_decl;
                    let stmt = self.parse_stmt_without_body(loc, opts)?;
                    if matches!(stmt.data, S::SLabel(_)) {
                        let mut nested_opts = ParseStmtOpts::default();
                        if matches!(lexical_decl, LexicalDecl::AllowAll | LexicalDecl::AllowFnInsideLabel) {
                            nested_opts.lexical_decl = LexicalDecl::AllowFnInsideLabel;
                        }
                        pending.push((stmt, -1));
                        opts = nested_opts;
                        continue;
                    }
                    stmt
                }
            };

            while let Some((mut parent, mut return_start)) = pending.pop() {
                match &mut parent.data {
                    S::SIf(s) => {
                        if s.no_or_nil.is_some() {
                            s.no_or_nil = Some(stmt);
                        } else {
                            s.yes = stmt;
                            if self.lexer.token == TElse {
                                self.lexer.next()?;
                                s.is_single_line_no = self.is_single_line_body();
                                s.no_or_nil = Some(Stmt::default());
                                pending.push((parent, -1));
                                opts =
                                    ParseStmtOpts { lexical_decl: LexicalDecl::AllowFnInsideIf, ..Default::default() };
                                continue 'parse;
                            }
                        }
                    }
                    S::SDoWhile(s) => {
                        s.body = stmt;
                        self.lexer.expect(TWhile)?;
                        self.lexer.expect(TOpenParen)?;
                        s.test = self.parse_expr(LLowest)?;
                        self.lexer.expect(TCloseParen)?;
                        // This is a weird corner case where automatic semicolon insertion applies
                        // even without a newline present
                        if self.lexer.token == TSemicolon {
                            self.lexer.next()?;
                        }
                    }
                    S::SWhile(s) => s.body = stmt,
                    S::SWith(s) => {
                        s.body = stmt;
                        self.pop_scope();
                    }
                    S::SSwitch(s) => {
                        s.cases.last_mut().unwrap().body.push(self.alloc, stmt);
                        let more = self.parse_switch_cases(s, switches.last_mut().unwrap());
                        if matches!(more, Ok(true)) {
                            pending.push((parent, -1));
                            opts = ParseStmtOpts {
                                lexical_decl: LexicalDecl::AllowAll,
                                is_case_body: true,
                                ..Default::default()
                            };
                            continue 'parse;
                        }
                        switches.pop();
                        self.pop_scope();
                        more?;
                    }
                    S::STry(s) => {
                        if !self.options.ts.parse || !matches!(stmt.data, S::STypeScript(_)) {
                            self.check_asi_after_return(&stmt, &mut return_start);
                            js_parser_control::try_block(s).stmts.push(self.alloc, stmt);
                        }
                        if self.parse_try_clauses(s, &mut return_start)? {
                            pending.push((parent, return_start));
                            opts = ParseStmtOpts { lexical_decl: LexicalDecl::AllowAll, ..Default::default() };
                            continue 'parse;
                        }
                    }
                    S::SFor(s) => {
                        s.body = stmt;
                        self.pop_scope();
                    }
                    S::SForIn(s) => {
                        s.body = stmt;
                        self.pop_scope();
                    }
                    S::SForOf(s) => {
                        s.body = stmt;
                        self.pop_scope();
                    }
                    S::SLabel(s) => {
                        s.stmt = stmt;
                        self.pop_scope();
                    }
                    S::SBlock(block) => {
                        if !self.options.ts.parse || !matches!(stmt.data, S::STypeScript(_)) {
                            self.check_asi_after_return(&stmt, &mut return_start);
                            block.stmts.push(self.alloc, stmt);
                        }
                        self.preserve_legal_comments(&mut block.stmts);
                        if self.lexer.token != TCloseBrace {
                            pending.push((parent, return_start));
                            opts = ParseStmtOpts { lexical_decl: LexicalDecl::AllowAll, ..Default::default() };
                            continue 'parse;
                        }
                        block.close_brace_loc = self.lexer.loc();
                        let result = self.lexer.next();
                        self.pop_scope();
                        result?;
                    }
                    _ => unreachable!(),
                }
                stmt = parent;
            }
            return Ok(stmt);
        }
    }

    pub(super) fn is_single_line_body(&self) -> bool {
        !self.lexer.has_newline_before && self.lexer.token != TOpenBrace
    }

    fn parse_stmt_without_body(&mut self, loc: Loc, mut opts: ParseStmtOpts<'a>) -> LexResult<Stmt<'a>> {
        let data = match self.lexer.token {
            TSemicolon => {
                self.lexer.next()?;
                S::SEmpty(SEmpty)
            }
            TExport => return self.parse_export_stmt(loc, opts),
            TFunction => {
                self.lexer.next()?;
                return self.parse_fn_stmt(loc, &opts, false, Range::default());
            }
            TEnum => {
                if !self.options.ts.parse {
                    return Err(self.lexer.unexpected());
                }
                return self.parse_type_script_enum_stmt(loc, opts);
            }
            TAt => {
                // Parse decorators before class statements, which are potentially exported
                let scope_index = self.scopes_in_order.len();
                let decorators =
                    self.parse_decorators(self.current_scope, Range::default(), DecoratorContextFlags(0))?;

                // "@x export @y class Foo {}"
                if opts.deferred_decorators.is_some() {
                    self.log.add_error(Some(&mut self.tracker), Range { loc, len: 1 }, "Decorators are not valid here");
                    self.discard_scopes_up_to(scope_index);
                    return self.parse_stmt(opts);
                }

                // If this turns out to be a "declare class" statement, we need to undo the
                // scopes that were potentially pushed while parsing the decorator arguments.
                // That can look like any one of the following:
                //
                //   "@decorator declare class Foo {}"
                //   "@decorator declare abstract class Foo {}"
                //   "@decorator export declare class Foo {}"
                //   "@decorator export declare abstract class Foo {}"
                //
                opts.deferred_decorators = Some(decorators);
                let mut stmt = self.parse_stmt(opts)?;
                // Check for valid decorator targets
                match &stmt.data {
                    S::SClass(_) => return Ok(stmt),
                    S::SExportDefault(s) if matches!(s.value.data, S::SClass(_)) => return Ok(stmt),
                    S::STypeScript(s) if s.was_declare_class => {
                        // If this is a type declaration, discard any scopes that were pushed
                        // while parsing decorators. Unlike with the class statements above,
                        // these scopes won't end up being visited during the upcoming visit
                        // pass because type declarations aren't visited at all.
                        self.discard_scopes_up_to(scope_index);
                        return Ok(stmt);
                    }
                    _ => {}
                }
                // Forbid decorators on anything other than a class statement
                self.log.add_error(Some(&mut self.tracker), Range { loc, len: 1 }, "Decorators are not valid here");
                stmt.data = S::STypeScript(STypeScript::default());
                self.discard_scopes_up_to(scope_index);
                return Ok(stmt);
            }
            TClass => {
                if opts.lexical_decl != LexicalDecl::AllowAll {
                    self.forbid_lexical_decl(loc);
                }
                return self.parse_class_stmt(loc, opts);
            }
            TVar => {
                self.lexer.next()?;
                let decls = self.parse_and_declare_decls(ast::SymbolHoisted, &opts)?;
                self.lexer.expect_or_insert_semicolon()?;
                S::SLocal(self.alloc.new_box(SLocal {
                    kind: LocalVar,
                    decls,
                    is_export: opts.is_export,
                    ..Default::default()
                }))
            }
            TConst => {
                if opts.lexical_decl != LexicalDecl::AllowAll {
                    self.forbid_lexical_decl(loc);
                }
                self.mark_syntax_feature(compat::CONST_AND_LET, self.lexer.range());
                self.lexer.next()?;
                if self.options.ts.parse && self.lexer.token == TEnum {
                    return self.parse_type_script_enum_stmt(loc, opts);
                }
                let decls = self.parse_and_declare_decls(ast::SymbolConst, &opts)?;
                self.lexer.expect_or_insert_semicolon()?;
                if !opts.is_type_script_declare {
                    self.require_initializers(LocalConst, &decls);
                }
                S::SLocal(self.alloc.new_box(SLocal {
                    kind: LocalConst,
                    decls,
                    is_export: opts.is_export,
                    ..Default::default()
                }))
            }
            TImport => return self.parse_import_stmt(loc, opts),
            TBreak => {
                self.lexer.next()?;
                let label = self.parse_label_name()?;
                self.lexer.expect_or_insert_semicolon()?;
                S::SBreak(self.alloc.new_box(SBreak { label }))
            }
            TContinue => {
                self.lexer.next()?;
                let label = self.parse_label_name()?;
                self.lexer.expect_or_insert_semicolon()?;
                S::SContinue(self.alloc.new_box(SContinue { label }))
            }
            TReturn => {
                if self.fn_or_arrow_data_parse.is_return_disallowed {
                    self.log.add_error(
                        Some(&mut self.tracker),
                        self.lexer.range(),
                        "A return statement cannot be used here:",
                    );
                }
                self.lexer.next()?;
                let value_or_nil = if !matches!(self.lexer.token, TSemicolon | TCloseBrace | TEndOfFile)
                    && !self.lexer.has_newline_before
                {
                    Some(self.parse_expr(LLowest)?)
                } else {
                    None
                };
                self.latest_return_had_semicolon = self.lexer.token == TSemicolon;
                self.lexer.expect_or_insert_semicolon()?;
                S::SReturn(self.alloc.new_box(SReturn { value_or_nil }))
            }
            TThrow => {
                self.lexer.next()?;
                let value = if self.lexer.has_newline_before {
                    let end_loc = Loc { start: loc.start + 5 };
                    self.log.add_error(
                        Some(&mut self.tracker),
                        Range { loc: end_loc, len: 0 },
                        "Unexpected newline after \"throw\"",
                    );
                    Expr { loc: end_loc, data: E::ENull(ENull) }
                } else {
                    let expr = self.parse_expr(LLowest)?;
                    self.lexer.expect_or_insert_semicolon()?;
                    expr
                };
                S::SThrow(self.alloc.new_box(SThrow { value }))
            }
            TDebugger => {
                self.lexer.next()?;
                self.lexer.expect_or_insert_semicolon()?;
                S::SDebugger(SDebugger)
            }
            _ => return self.parse_expr_stmt(loc, opts),
        };
        Ok(Stmt { loc, data })
    }

    fn parse_expr_stmt(&mut self, loc: Loc, mut opts: ParseStmtOpts<'a>) -> LexResult<Stmt<'a>> {
        let is_identifier = self.lexer.token == TIdentifier;
        let name_range = self.lexer.range();
        let name = self.lexer.identifier.string.clone();
        let alloc = self.alloc;
        let expr_stmt = |value| Stmt { loc, data: S::SExpr(alloc.new_box(SExpr { value, ..Default::default() })) };
        let type_stmt = || Stmt { loc, data: S::STypeScript(STypeScript::default()) };
        // Parse either an async function, an async expression, or a normal expression
        let expr = if is_identifier && self.lexer.raw() == b"async" {
            self.lexer.next()?;
            if self.lexer.token == TFunction && !self.lexer.has_newline_before {
                self.lexer.next()?;
                return self.parse_fn_stmt(name_range.loc, &opts, true, name_range);
            }
            let prefix = self.parse_async_prefix_expr(name_range, LLowest, ExprFlag(0))?;
            self.parse_suffix(prefix, LLowest, None, ExprFlag(0))?
        } else {
            // Note: Expression/declaration disambiguation doesn't use decorators.
            // Keep them for a possible TypeScript class declaration below.
            let (expr, stmt) =
                self.parse_expr_or_let_or_using_stmt(ParseStmtOpts { deferred_decorators: None, ..opts })?;
            if let Some(stmt) = stmt {
                self.lexer.expect_or_insert_semicolon()?;
                return Ok(stmt);
            }
            expr.unwrap()
        };

        if is_identifier {
            if let E::EIdentifier(ident) = &expr.data {
                if self.lexer.token == TColon && opts.deferred_decorators.is_none() {
                    self.push_scope_for_parse_pass(ScopeLabel, loc);
                    // Parse a labeled statement
                    if let Err(err) = self.lexer.next() {
                        self.pop_scope();
                        return Err(err);
                    }
                    let name = ast::LocRef { loc: expr.loc, r#ref: ident.r#ref };
                    let is_single_line_stmt = self.is_single_line_body();
                    // Note: The driver parses the nested statement and pops the label scope.
                    return Ok(Stmt {
                        loc,
                        data: S::SLabel(alloc.new_box(SLabel { name, is_single_line_stmt, ..Default::default() })),
                    });
                }
                if self.options.ts.parse {
                    match name.as_ref() {
                        "type" if !self.lexer.has_newline_before && self.lexer.token == TIdentifier => {
                            // "type Foo = any"
                            self.skip_type_script_type_stmt(&ParseStmtOpts {
                                is_module_scope: opts.is_module_scope,
                                ..Default::default()
                            })?;
                            return Ok(type_stmt());
                        }
                        // "namespace Foo {}"
                        // "module Foo {}"
                        // "declare module 'fs' {}"
                        // "declare module 'fs';"
                        "namespace" | "module"
                            if !self.lexer.has_newline_before
                                && (opts.is_module_scope || opts.is_namespace_scope)
                                && (self.lexer.token == TIdentifier
                                    || (self.lexer.token == TStringLiteral && opts.is_type_script_declare)) =>
                        {
                            return self.parse_type_script_namespace_stmt(loc, opts);
                        }
                        "interface" => {
                            // "interface Foo {}"
                            // "export default interface Foo {}"
                            // "export default interface \n Foo {}"
                            if !self.lexer.has_newline_before || opts.is_export_default {
                                self.skip_type_script_interface_stmt(&ParseStmtOpts {
                                    is_module_scope: opts.is_module_scope,
                                    ..Default::default()
                                })?;
                                return Ok(type_stmt());
                            }
                            // "interface \n Foo {}"
                            // "export interface \n Foo {}"
                            if opts.is_export {
                                self.log.add_error(Some(&mut self.tracker), name_range, "Unexpected \"interface\"");
                                return Err(LexerPanic);
                            }
                        }
                        "abstract" if !self.lexer.has_newline_before && self.lexer.token == TClass => {
                            return self.parse_class_stmt(loc, opts);
                        }
                        // "declare module 'fs' { global { namespace NodeJS {} } }"
                        "global"
                            if opts.is_namespace_scope
                                && opts.is_type_script_declare
                                && self.lexer.token == TOpenBrace =>
                        {
                            self.lexer.next()?;
                            self.parse_stmts_up_to(TCloseBrace, opts)?;
                            self.lexer.next()?;
                            return Ok(type_stmt());
                        }
                        "declare" if !self.lexer.has_newline_before => {
                            opts.lexical_decl = LexicalDecl::AllowAll;
                            opts.is_type_script_declare = true;
                            // "declare global { ... }"
                            if self.lexer.is_contextual_keyword("global") {
                                self.lexer.next()?;
                                self.lexer.expect(TOpenBrace)?;
                                self.parse_stmts_up_to(TCloseBrace, opts)?;
                                self.lexer.next()?;
                                return Ok(type_stmt());
                            }

                            // "declare const x: any"
                            let scope_index = self.scopes_in_order.len();
                            let old_lexer = self.lexer.snapshot();
                            let export_in_namespace = opts.is_namespace_scope && opts.is_export;
                            let result = self.parse_stmt(opts);
                            let stmt = match result {
                                Ok(stmt) => stmt,
                                Err(err) => {
                                    self.lexer.commit(old_lexer);
                                    return Err(err);
                                }
                            };
                            let mut type_declaration_data = STypeScript::default();
                            match &stmt.data {
                                S::SEmpty(_) => {
                                    self.lexer.commit(old_lexer);
                                    return Ok(expr_stmt(expr));
                                }
                                S::STypeScript(s) => {
                                    // Type declarations are expected. Propagate the "declare class"
                                    // status in case our caller is a decorator that needs to know
                                    // this was a "declare class" statement.
                                    type_declaration_data = *s;
                                }
                                S::SLocal(_) => {
                                    // This is also a type declaration (but doesn't use "STypeScript"
                                    // because we need to be able to handle namespace exports below)
                                }
                                _ => {
                                    // Anything that we don't expect is a syntax error. For example,
                                    // we consider this a syntax error:
                                    //
                                    //   declare let declare: any, foo: any
                                    //   declare foo
                                    //
                                    // Strangely TypeScript allows this code starting with version
                                    // 4.4, but I assume this is a bug. This bug was reported here:
                                    // https://github.com/microsoft/TypeScript/issues/54602
                                    self.lexer.restore(old_lexer);
                                    return Err(self.lexer.unexpected());
                                }
                            }
                            self.lexer.commit(old_lexer);
                            self.discard_scopes_up_to(scope_index);

                            // Unlike almost all uses of "declare", statements that use
                            // "export declare" with "var/let/const" inside a namespace affect
                            // code generation. They cause any declared bindings to be
                            // considered exports of the namespace. Identifier references to
                            // those names must be converted into property accesses off the
                            // namespace object:
                            //
                            //   namespace ns {
                            //     export declare const x
                            //     export function y() { return x }
                            //   }
                            //
                            //   (ns as any).x = 1
                            //   console.log(ns.y())
                            //
                            // In this example, "return x" must be replaced with "return ns.x".
                            // This is handled by replacing each "export declare" statement
                            // inside a namespace with an "export var" statement containing all
                            // of the declared bindings. That "export var" statement will later
                            // cause identifiers to be transformed into property accesses.
                            if export_in_namespace {
                                let mut decls = alloc.new_vec();
                                if let S::SLocal(s) = &stmt.data {
                                    ts_parser::for_each_identifier_binding_in_decls(&s.decls, &mut |loc, b| {
                                        decls.push(
                                            alloc,
                                            Decl {
                                                binding: Binding { loc, data: B::BIdentifier(*b) },
                                                value_or_nil: None,
                                            },
                                        );
                                    });
                                }
                                if !decls.is_empty() {
                                    return Ok(Stmt {
                                        loc,
                                        data: S::SLocal(alloc.new_box(SLocal {
                                            kind: LocalVar,
                                            is_export: true,
                                            decls,
                                            ..Default::default()
                                        })),
                                    });
                                }
                            }
                            return Ok(Stmt { loc, data: S::STypeScript(type_declaration_data) });
                        }
                        _ => {}
                    }
                }
            }
        }
        self.lexer.expect_or_insert_semicolon()?;
        Ok(expr_stmt(expr))
    }

    pub(super) fn add_import_record(
        &mut self,
        kind: ast::ImportKind,
        phase: ast::ImportPhase,
        path_range: Range,
        text: Vec<u8>,
        assert_or_with: Option<Arc<ast::ImportAssertOrWith>>,
        flags: ast::ImportRecordFlags,
    ) -> u32 {
        let index = self.import_records.len() as u32;
        self.import_records.push(ast::ImportRecord {
            kind,
            range: path_range,
            path: logger::Path { text, ..Default::default() },
            assert_or_with,
            phase,
            flags,
            ..Default::default()
        });
        index
    }

    pub(super) fn parse_fn_body(&mut self, data: FnOrArrowDataParse) -> LexResult<FnBody<'a>> {
        let old_fn_or_arrow_data = std::mem::replace(&mut self.fn_or_arrow_data_parse, data);
        let old_allow_in = std::mem::replace(&mut self.allow_in, true);
        let loc = self.lexer.loc();
        self.push_scope_for_parse_pass(ScopeFunctionBody, loc);
        let result = (|| {
            self.lexer.expect(TOpenBrace)?;
            let stmts = self.parse_stmts_up_to(
                TCloseBrace,
                ParseStmtOpts { allow_directive_prologue: true, ..Default::default() },
            )?;
            let close_brace_loc = self.lexer.loc();
            self.lexer.next()?;
            self.allow_in = old_allow_in;
            self.fn_or_arrow_data_parse = old_fn_or_arrow_data;
            Ok(FnBody { loc, block: SBlock { stmts, close_brace_loc } })
        })();
        self.pop_scope();
        result
    }

    // js_parser.go:8492
    pub(super) fn forbid_lexical_decl(&mut self, loc: Loc) {
        let r = js_lexer::range_of_identifier(self.source, loc);
        self.log.add_error_with_notes(
            Some(&mut self.tracker),
            r,
            "Cannot use a declaration in a single-statement context",
            vec![logger::MsgData {
                text: "Wrap this declaration in a block statement to use it here.".into(),
                ..Default::default()
            }],
        );
    }

    // js_parser.go:8498
    pub(super) fn forbid_using_in_switch(&mut self, loc: Loc) {
        let r = js_lexer::range_of_identifier(self.source, loc);
        self.log.add_error_with_notes(
            Some(&mut self.tracker),
            r,
            "Cannot use a \"using\" declaration directly inside a switch case",
            vec![logger::MsgData {
                text: "Wrap this declaration in a block statement to use it here.".into(),
                ..Default::default()
            }],
        );
    }

    pub(super) fn parse_stmts_up_to(
        &mut self,
        end: T,
        mut opts: ParseStmtOpts<'a>,
    ) -> LexResult<arena::Vec<'a, Stmt<'a>>> {
        let mut stmts = self.alloc.new_vec();
        let mut return_without_semicolon_start = -1;
        opts.lexical_decl = LexicalDecl::AllowAll;
        let mut is_directive_prologue = opts.allow_directive_prologue;
        loop {
            self.preserve_legal_comments(&mut stmts);
            if self.lexer.token == end {
                break;
            }
            // Note: Statement options are passed by value in Go. Only deferred
            // decorators need an arena copy if shared by multiple statements.
            let mut stmt = self.parse_stmt(ParseStmtOpts {
                deferred_decorators: opts.deferred_decorators.clone_in(self.alloc),
                ..opts
            })?;
            // Skip TypeScript types entirely
            if self.options.ts.parse && matches!(stmt.data, S::STypeScript(_)) {
                continue;
            }

            // Parse one or more directives at the beginning
            if is_directive_prologue {
                is_directive_prologue = false;
                if let S::SExpr(expr) = &stmt.data {
                    if let E::EString(string) = &expr.value.data {
                        if !string.prefer_template {
                            let loc = expr.value.loc;
                            let value = string.value;
                            stmt.data = S::SDirective(
                                self.alloc.new_box(SDirective { value, legacy_octal_loc: string.legacy_octal_loc }),
                            );
                            is_directive_prologue = true;
                            if helpers::utf16_equals_string(value, "use strict") {
                                // Track "use strict" directives
                                let scope = &mut self.scopes[self.current_scope];
                                scope.strict_mode = ExplicitStrictMode;
                                scope.use_strict_loc = loc;

                                // Inside a function, strict mode actually propagates from the child
                                // scope to the parent scope:
                                //
                                //   // This is a syntax error
                                //   function fn(arguments) {
                                //     "use strict";
                                //   }
                                //
                                if scope.kind == ScopeFunctionBody {
                                    let parent = scope.parent.unwrap();
                                    let parent = &mut self.scopes[parent];
                                    if parent.kind == ScopeFunctionArgs && parent.strict_mode == SloppyMode {
                                        parent.strict_mode = ExplicitStrictMode;
                                        parent.use_strict_loc = loc;
                                    }
                                }
                            } else if helpers::utf16_equals_string(value, "use asm") {
                                // Deliberately remove "use asm" directives. The asm.js subset of
                                // JavaScript has complicated validation rules that are triggered
                                // by this directive. This parser is not designed with asm.js in
                                // mind and round-tripping asm.js code through esbuild will very
                                // likely cause it to no longer validate as asm.js. When this
                                // happens, V8 prints a warning and people don't like seeing the
                                // warning.
                                //
                                // We deliberately do not attempt to preserve the validity of
                                // asm.js code because it's a complicated legacy format and it's
                                // obsolete now that WebAssembly exists. By removing this directive
                                // it will just become normal JavaScript, which will work fine and
                                // won't generate a warning (but will run slower). We don't generate
                                // a warning ourselves in this case because there isn't necessarily
                                // anything easy and actionable that the user can do to fix this.
                                stmt.data = S::SEmpty(SEmpty);
                            }
                        }
                    }
                }
            }
            self.check_asi_after_return(&stmt, &mut return_without_semicolon_start);
            stmts.push(self.alloc, stmt);
        }
        Ok(stmts)
    }

    pub(super) fn preserve_legal_comments(&self, stmts: &mut arena::Vec<'a, Stmt<'a>>) {
        // Preserve some statement-level comments
        for &comment in &self.lexer.legal_comments_before_token {
            let text = match self.source.comment_text_without_indent(comment) {
                Cow::Borrowed(bytes) => bytes,
                Cow::Owned(bytes) => self.alloc.slice(&bytes),
            };
            stmts.push(
                self.alloc,
                Stmt {
                    loc: comment.loc,
                    data: S::SComment(self.alloc.new_box(SComment { text, is_legal_comment: true })),
                },
            );
        }
    }

    fn check_asi_after_return(&mut self, stmt: &Stmt<'a>, start: &mut i32) {
        if cfg!(feature = "wasm-slim") {
            return;
        }
        // Warn about ASI and return statements. Here's an example of code with
        // this problem: https://github.com/rollup/rollup/issues/3729
        if !self.suppress_warnings_about_weird_code {
            if matches!(&stmt.data, S::SReturn(s) if s.value_or_nil.is_none()) && !self.latest_return_had_semicolon {
                *start = stmt.loc.start;
            } else {
                if *start != -1 && matches!(stmt.data, S::SExpr(_)) {
                    self.log.add_id(
                        logger::MSG_ID_JS_SEMICOLON_AFTER_RETURN,
                        logger::Warning,
                        Some(&mut self.tracker),
                        Range { loc: Loc { start: *start + 6 }, len: 0 },
                        "The following expression is not returned because of an automatically-inserted semicolon",
                    );
                }
                *start = -1;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // Keep the Go names.
pub(super) enum GenerateTempRefArg {
    TempRefNeedsDeclare,
    TempRefNoDeclare,

    // This is used when the generated temporary may a) be used inside of a loop
    // body and b) may be used inside of a closure. In that case we can't use
    // "var" for the temporary and we can't declare the temporary at the top of
    // the enclosing function. Instead, we need to use "let" and we need to
    // declare the temporary in the enclosing block (so it's inside of the loop
    // body).
    TempRefNeedsDeclareMayBeCapturedInsideLoop,
}
use GenerateTempRefArg::*;

impl<'a> Parser<'a> {
    pub(super) fn generate_temp_ref(&mut self, declare: GenerateTempRefArg, mut optional_name: &'a [u8]) -> Ref {
        let mut scope = self.current_scope;
        if declare != TempRefNeedsDeclareMayBeCapturedInsideLoop {
            while !self.scopes[scope].kind.stops_hoisting() {
                scope = self.scopes[scope].parent.unwrap();
            }
        }

        if optional_name.is_empty() {
            optional_name = self.temp_ref_name(self.temp_ref_count);
            self.temp_ref_count += 1;
        }
        let r#ref = self.new_symbol(ast::SymbolOther, optional_name);

        if declare == TempRefNeedsDeclareMayBeCapturedInsideLoop && !self.scopes[scope].kind.stops_hoisting() {
            self.temp_lets_to_declare.push(r#ref);
        } else if declare != TempRefNoDeclare {
            self.temp_refs_to_declare.push(TempRef { r#ref, ..Default::default() });
        }

        self.scopes[scope].generated.push(r#ref);
        r#ref
    }

    pub(super) fn generate_top_level_temp_ref(&mut self) -> Ref {
        let r#ref = self.new_symbol(ast::SymbolOther, self.temp_ref_name(self.top_level_temp_ref_count));
        self.top_level_temp_refs_to_declare.push(TempRef { r#ref, ..Default::default() });
        self.scopes[self.module_scope].generated.push(r#ref);
        self.top_level_temp_ref_count += 1;
        r#ref
    }

    fn temp_ref_name(&self, index: usize) -> &'a [u8] {
        static MINIFIER: std::sync::LazyLock<ast::NameMinifier> =
            std::sync::LazyLock::new(ast::default_name_minifier_js);
        let name = MINIFIER.number_to_minified_name(index);
        self.alloc.slice_from_iter((0..name.len() + 1).map(|i| if i == 0 { b'_' } else { name.as_bytes()[i - 1] }))
    }
}

#[cfg(test)]
#[path = "stmt_deep_tests.rs"]
mod stmt_deep_tests;
