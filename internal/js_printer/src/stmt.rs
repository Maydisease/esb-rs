// Port of internal/js_printer/js_printer.go, printDeclStmt through printStmt.
use super::*;

impl<'a> Printer<'a> {
    fn print_decl_stmt<'tree: 'a>(&mut self, is_export: bool, keyword: &str, decls: &[Decl<'tree>]) {
        self.print_indent();
        self.print_space_before_identifier();
        if is_export {
            self.print("export ");
        }
        self.print_decls(keyword, decls, Default::default());
        self.print_semicolon_after_statement();
    }

    fn print_for_loop_init<'tree: 'a>(&mut self, init: &Stmt<'tree>, flags: PrintExprFlags) {
        match &init.data {
            S::SExpr(s) => self.print_expr(&s.value, LLowest, flags | EXPR_RESULT_IS_UNUSED),
            S::SLocal(s) => match s.kind {
                LocalAwaitUsing => self.print_decls("await using", &s.decls, flags),
                LocalConst => self.print_decls("const", &s.decls, flags),
                LocalLet => self.print_decls("let", &s.decls, flags),
                LocalUsing => self.print_decls("using", &s.decls, flags),
                LocalVar => self.print_decls("var", &s.decls, flags),
            },
            _ => panic!("Internal error"),
        }
    }

    fn print_decls<'tree: 'a>(&mut self, keyword: &str, decls: &[Decl<'tree>], flags: PrintExprFlags) {
        self.print(keyword);
        self.print_space();

        for (i, decl) in decls.iter().enumerate() {
            if i != 0 {
                self.print(",");
                if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                    self.print_space();
                }
            }
            self.print_binding(&decl.binding);

            if let Some(value) = &decl.value_or_nil {
                self.print_space();
                self.print("=");
                self.print_space();
                self.print_expr_without_leading_newline(value, LComma, flags);
            }
        }
    }

    fn print_body<'tree: 'a>(&mut self, body: &Stmt<'tree>, is_single_line: bool) {
        if let S::SBlock(block) = &body.data {
            self.print_space();
            self.print_block(body.loc, block);
            self.print_newline();
        } else if is_single_line {
            self.print_next_indent_as_space = true;
            self.print_stmt(body, Default::default());
        } else {
            self.print_newline();
            self.options.indent += 1;
            self.print_stmt(body, Default::default());
            self.options.indent -= 1;
        }
    }

    pub(super) fn print_block<'tree: 'a>(&mut self, loc: logger::Loc, block: &SBlock<'tree>) {
        self.add_source_mapping(loc);
        self.print("{");
        self.print_newline();

        self.options.indent += 1;
        if let Some(body) = self.pending_wrapper_body.take() {
            body.print_body(self);
        } else {
            for stmt in &block.stmts {
                self.print_semicolon_if_needed();
                self.print_stmt(stmt, CAN_OMIT_STATEMENT);
            }
        }
        self.options.indent -= 1;
        self.needs_semicolon = false;

        self.print_indent();
        if block.close_brace_loc.start > loc.start {
            self.add_source_mapping(block.close_brace_loc);
        }
        self.print("}");
    }
}

fn wrap_to_avoid_ambiguous_else(mut s: &S<'_>) -> bool {
    loop {
        s = match s {
            S::SIf(current) => {
                let Some(no) = &current.no_or_nil else {
                    return true;
                };
                &no.data
            }
            S::SFor(current) => &current.body.data,
            S::SForIn(current) => &current.body.data,
            S::SForOf(current) => &current.body.data,
            S::SWhile(current) => &current.body.data,
            S::SWith(current) => &current.body.data,
            S::SLabel(current) => &current.stmt.data,
            _ => return false,
        };
    }
}

impl<'a> Printer<'a> {
    fn print_if<'tree: 'a>(&mut self, s: &SIf<'tree>) {
        self.print_space_before_identifier();
        self.print("if");
        self.print_space();
        self.print("(");
        if self.will_print_expr_comments_at_loc(s.test.loc) {
            self.print_newline();
            self.options.indent += 1;
            self.print_indent();
            self.print_expr(&s.test, LLowest, Default::default());
            self.print_newline();
            self.options.indent -= 1;
            self.print_indent();
        } else {
            self.print_expr(&s.test, LLowest, Default::default());
        }
        self.print(")");

        // Simplify the else branch, which may disappear entirely
        let no = s.no_or_nil.as_ref();
        if let Some(Stmt { data: S::SExpr(expr), loc }) = no {
            if let Some(value) = self.simplify_unused_expr(&expr.value) {
                // Note: Build the replacement in the scratch arena to leave the input tree intact.
                let replacement = value.map(|value| Stmt {
                    loc: *loc,
                    data: S::SExpr(self.alloc.new_box(SExpr { value, ..Default::default() })),
                });
                return self.print_if_branches(s, replacement.as_ref());
            }
        }
        self.print_if_branches(s, no);
    }

    // Note: The else branch may be allocated in a different arena from the if branch.
    fn print_if_branches<'tree: 'a, 'other: 'a>(&mut self, s: &SIf<'tree>, no: Option<&Stmt<'other>>) {
        if let S::SBlock(yes) = &s.yes.data {
            self.print_space();
            self.print_block(s.yes.loc, yes);

            if no.is_some() {
                self.print_space();
            } else {
                self.print_newline();
            }
        } else if wrap_to_avoid_ambiguous_else(&s.yes.data) {
            self.print_space();
            self.print("{");
            self.print_newline();

            self.options.indent += 1;
            self.print_stmt(&s.yes, CAN_OMIT_STATEMENT);
            self.options.indent -= 1;
            self.needs_semicolon = false;

            self.print_indent();
            self.print("}");

            if no.is_some() {
                self.print_space();
            } else {
                self.print_newline();
            }
        } else {
            self.print_body(&s.yes, s.is_single_line_yes);

            if no.is_some() {
                self.print_indent();
            }
        }

        if let Some(no) = no {
            self.print_semicolon_if_needed();
            self.print_space_before_identifier();
            self.print("else");

            if let S::SBlock(block) = &no.data {
                self.print_space();
                self.print_block(no.loc, block);
                self.print_newline();
            } else if let S::SIf(if_stmt) = &no.data {
                self.print_if(if_stmt);
            } else {
                self.print_body(no, s.is_single_line_no);
            }
        }
    }

    pub(super) fn print_indented_comment(&mut self, text: &[u8]) {
        // Avoid generating a comment containing the character sequence "</script"
        let escaped;
        let mut text = text;
        if !self.options.unsupported_features.has(compat::INLINE_SCRIPT) {
            escaped = helpers::escape_closing_tag(text, "/script");
            text = &escaped;
        }

        if text.starts_with(b"/*") {
            // Re-indent multi-line comments
            while let Some(newline) = text.iter().position(|&c| c == b'\n') {
                self.print(&text[..=newline]);
                self.print_indent();
                text = &text[newline + 1..];
            }
            self.print(text);
            self.print_newline();
        } else {
            // Print a mandatory newline after single-line comments
            self.print(text);
            self.print("\n");
        }
    }

    pub(super) fn print_path(&mut self, import_record_index: u32, import_kind: ast::ImportKind) {
        let record = &self.import_records[import_record_index as usize];
        self.add_source_mapping(record.range.loc);
        self.print_quoted_utf8(&record.path.text, PRINT_QUOTED_NO_WRAP);

        if !cfg!(feature = "wasm-slim") && self.options.needs_metafile {
            let external = !record.flags.has(ast::SHOULD_NOT_BE_EXTERNAL_IN_METAFILE);
            let path = helpers::quote_for_json(&record.path.text, self.options.ascii_only);
            let kind = helpers::quote_for_json(import_kind.string_for_metafile().as_bytes(), self.options.ascii_only);
            // Note: Rust's format string must be a literal. Select the two templates
            // directly, preserving whitespace within the quoted path.
            let path = std::str::from_utf8(&path).unwrap();
            let kind = std::str::from_utf8(&kind).unwrap();
            let json = if self.options.metafile_format == config::MinifiedMetafile {
                let suffix = if external { ",\"external\":true" } else { "" };
                format!("{{\"path\":{path},\"kind\":{kind}{suffix}}}")
            } else {
                let suffix = if external { ",\n          \"external\": true" } else { "" };
                format!("\n        {{\n          \"path\": {path},\n          \"kind\": {kind}{suffix}\n        }}")
            };
            self.json_metadata_imports.push(json);
        }

        if let (Some(assert_or_with), ast::ImportStmt) = (&record.assert_or_with, import_kind) {
            let mut feature = compat::IMPORT_ATTRIBUTES;
            if assert_or_with.keyword == ast::AssertKeyword {
                feature = compat::IMPORT_ASSERTIONS;
            }

            // Omit import assertions/attributes on this import statement if they would cause a syntax error
            if self.options.unsupported_features.has(feature) {
                return;
            }

            self.print_space();
            self.add_source_mapping(assert_or_with.keyword_loc);
            self.print(assert_or_with.keyword.string());
            self.print_space();
            self.print_import_assert_or_with_clause(assert_or_with);
        }
    }

    pub(super) fn print_import_call_assert_or_with(
        &mut self,
        assert_or_with: &ast::ImportAssertOrWith,
        outer_is_multi_line: bool,
    ) {
        // Omit import assertions/attributes if we know the "import()" syntax doesn't
        // support a second argument (i.e. both import assertions and import
        // attributes aren't supported) and doing so would cause a syntax error
        // Note: The caller already checked for a missing assertion.
        if self.options.unsupported_features.has(compat::IMPORT_ASSERTIONS)
            && self.options.unsupported_features.has(compat::IMPORT_ATTRIBUTES)
        {
            return;
        }

        let is_multi_line = self.will_print_expr_comments_at_loc(assert_or_with.keyword_loc)
            || self.will_print_expr_comments_at_loc(assert_or_with.inner_open_brace_loc)
            || self.will_print_expr_comments_at_loc(assert_or_with.outer_close_brace_loc);

        self.print(",");
        if outer_is_multi_line {
            self.print_newline();
            self.print_indent();
        } else {
            self.print_space();
        }
        self.print_expr_comments_at_loc(assert_or_with.outer_open_brace_loc);
        self.add_source_mapping(assert_or_with.outer_open_brace_loc);
        self.print("{");

        if is_multi_line {
            self.print_newline();
            self.options.indent += 1;
            self.print_indent();
        } else {
            self.print_space();
        }

        self.print_expr_comments_at_loc(assert_or_with.keyword_loc);
        self.add_source_mapping(assert_or_with.keyword_loc);
        self.print(assert_or_with.keyword.string());
        self.print(":");

        if self.will_print_expr_comments_at_loc(assert_or_with.inner_open_brace_loc) {
            self.print_newline();
            self.options.indent += 1;
            self.print_indent();
            self.print_expr_comments_at_loc(assert_or_with.inner_open_brace_loc);
            self.print_import_assert_or_with_clause(assert_or_with);
            self.options.indent -= 1;
        } else {
            self.print_space();
            self.print_import_assert_or_with_clause(assert_or_with);
        }

        if is_multi_line {
            self.print_newline();
            self.print_expr_comments_after_close_token_at_loc(assert_or_with.outer_close_brace_loc);
            self.options.indent -= 1;
            self.print_indent();
        } else {
            self.print_space();
        }

        self.add_source_mapping(assert_or_with.outer_close_brace_loc);
        self.print("}");
    }

    fn print_import_assert_or_with_clause(&mut self, assert_or_with: &ast::ImportAssertOrWith) {
        let mut is_multi_line = self.will_print_expr_comments_at_loc(assert_or_with.inner_close_brace_loc);
        if !is_multi_line {
            for entry in &assert_or_with.entries {
                if self.will_print_expr_comments_at_loc(entry.key_loc)
                    || self.will_print_expr_comments_at_loc(entry.value_loc)
                {
                    is_multi_line = true;
                    break;
                }
            }
        }

        self.add_source_mapping(assert_or_with.inner_open_brace_loc);
        self.print("{");
        if is_multi_line {
            self.options.indent += 1;
        }

        for (i, entry) in assert_or_with.entries.iter().enumerate() {
            if i > 0 {
                self.print(",");
            }
            if is_multi_line {
                self.print_newline();
                self.print_indent();
            } else {
                self.print_space();
            }

            self.print_expr_comments_at_loc(entry.key_loc);
            self.add_source_mapping(entry.key_loc);
            if !entry.prefer_quoted_key && self.can_print_identifier_utf16(&entry.key) {
                self.print_space_before_identifier();
                self.print_identifier_utf16(&entry.key);
            } else {
                self.print_quoted_utf16(&entry.key, Default::default());
            }

            self.print(":");

            if self.will_print_expr_comments_at_loc(entry.value_loc) {
                self.print_newline();
                self.options.indent += 1;
                self.print_indent();
                self.print_expr_comments_at_loc(entry.value_loc);
                self.add_source_mapping(entry.value_loc);
                self.print_quoted_utf16(&entry.value, Default::default());
                self.options.indent -= 1;
            } else {
                self.print_space();
                self.add_source_mapping(entry.value_loc);
                self.print_quoted_utf16(&entry.value, Default::default());
            }
        }

        if is_multi_line {
            self.print_newline();
            self.print_expr_comments_after_close_token_at_loc(assert_or_with.inner_close_brace_loc);
            self.options.indent -= 1;
            self.print_indent();
        } else if !assert_or_with.entries.is_empty() {
            self.print_space();
        }

        self.add_source_mapping(assert_or_with.inner_close_brace_loc);
        self.print("}");
    }
}

go_std::go_flags! {
    pub(super) struct PrintStmtFlags(u8);
    const CAN_OMIT_STATEMENT = 1 << 0;
    const STRIP_EXPORT = 1 << 1;
}

impl<'a> Printer<'a> {
    pub(super) fn print_stmt<'tree: 'a>(&mut self, stmt: &Stmt<'tree>, flags: PrintStmtFlags) {
        if self.options.line_limit > 0 {
            self.print_newline_past_line_limit();
        }

        match &stmt.data {
            S::SComment(s) => {
                let text = s.text;

                if s.is_legal_comment {
                    match self.options.legal_comments {
                        config::LegalCommentsNone => return,
                        config::LegalCommentsEndOfFile
                        | config::LegalCommentsLinkedWithComment
                        | config::LegalCommentsExternalWithoutComment => {
                            // Don't record the same legal comment more than once per file
                            if self.has_legal_comment.insert(text) {
                                // Note: The result can outlive the input AST.
                                self.extracted_legal_comments.push(text.to_vec());
                            }
                            return;
                        }
                        config::LegalCommentsInline => {}
                    }
                }

                self.print_indent();
                self.add_source_mapping(stmt.loc);
                self.print_indented_comment(text);
            }

            S::SFunction(s) => {
                if !self.options.minify_whitespace && s.r#fn.has_no_side_effects_comment {
                    self.print_indent();
                    self.print("// @__NO_SIDE_EFFECTS__\n");
                }
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                if s.is_export && !flags.has(STRIP_EXPORT) {
                    self.print("export ");
                }
                if s.r#fn.is_async {
                    self.print("async ");
                }
                self.print("function");
                if s.r#fn.is_generator {
                    self.print("*");
                    self.print_space();
                }
                self.print_space_before_identifier();
                let id = s.r#fn.name.unwrap();
                let name = self.renamer.name_for_symbol(id.r#ref);
                self.add_source_mapping_for_name(id.loc, name, id.r#ref);
                self.print_identifier(name);
                self.print_fn(&s.r#fn);
                self.print_newline();
            }

            S::SClass(s) => {
                let omit_indent = self.print_decorators(&s.class.decorators, PrintNewlineAfterDecorator);
                if !omit_indent {
                    self.print_indent();
                }
                self.print_space_before_identifier();
                self.add_source_mapping(stmt.loc);
                if s.is_export && !flags.has(STRIP_EXPORT) {
                    self.print("export ");
                }
                self.print("class ");
                let id = s.class.name.unwrap();
                let name = self.renamer.name_for_symbol(id.r#ref);
                self.add_source_mapping_for_name(id.loc, name, id.r#ref);
                self.print_identifier(name);
                self.print_class(&s.class);
                self.print_newline();
            }

            S::SEmpty(_) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print(";");
                self.print_newline();
            }

            S::SExportDefault(s) => {
                if !self.options.minify_whitespace
                    && matches!(&s.value.data, S::SFunction(s2) if s2.r#fn.has_no_side_effects_comment)
                {
                    self.print_indent();
                    self.print("// @__NO_SIDE_EFFECTS__\n");
                }
                let mut omit_indent = false;
                if let S::SClass(s2) = &s.value.data {
                    omit_indent = self.print_decorators(&s2.class.decorators, PrintNewlineAfterDecorator);
                }
                self.add_source_mapping(stmt.loc);
                if !omit_indent {
                    self.print_indent();
                }
                self.print_space_before_identifier();
                self.print("export default");
                self.print_space();

                match &s.value.data {
                    S::SExpr(s2) => {
                        // Functions and classes must be wrapped to avoid confusion with their statement forms
                        self.export_default_start = self.js.len() as isize;

                        self.print_expr_without_leading_newline(&s2.value, LComma, Default::default());
                        self.print_semicolon_after_statement();
                    }

                    S::SFunction(s2) => {
                        self.print_space_before_identifier();
                        if s2.r#fn.is_async {
                            self.print("async ");
                        }
                        self.print("function");
                        if s2.r#fn.is_generator {
                            self.print("*");
                            self.print_space();
                        }
                        if let Some(id) = s2.r#fn.name {
                            self.print_space_before_identifier();
                            let name = self.renamer.name_for_symbol(id.r#ref);
                            self.add_source_mapping_for_name(id.loc, name, id.r#ref);
                            self.print_identifier(name);
                        }
                        self.print_fn(&s2.r#fn);
                        self.print_newline();
                    }

                    S::SClass(s2) => {
                        self.print_space_before_identifier();
                        self.print("class");
                        if let Some(id) = s2.class.name {
                            self.print(" ");
                            let name = self.renamer.name_for_symbol(id.r#ref);
                            self.add_source_mapping_for_name(id.loc, name, id.r#ref);
                            self.print_identifier(name);
                        }
                        self.print_class(&s2.class);
                        self.print_newline();
                    }

                    _ => panic!("Internal error"),
                }
            }

            S::SExportStar(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("export");
                self.print_space();
                self.print("*");
                self.print_space();
                if let Some(alias) = &s.alias {
                    self.print("as");
                    self.print_space();
                    self.print_clause_alias(alias.loc, alias.original_name);
                    self.print_space();
                    self.print_space_before_identifier();
                }
                self.print("from");
                self.print_space();
                self.print_path(s.import_record_index, ast::ImportStmt);
                self.print_semicolon_after_statement();
            }

            S::SExportClause(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("export");
                self.print_space();
                self.print("{");

                if !s.is_single_line {
                    self.options.indent += 1;
                }

                for (i, item) in s.items.iter().enumerate() {
                    if i != 0 {
                        self.print(",");
                    }

                    if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                        if s.is_single_line {
                            self.print_space();
                        } else {
                            self.print_newline();
                            self.print_indent();
                        }
                    }

                    let name = self.renamer.name_for_symbol(item.name.r#ref);
                    self.add_source_mapping_for_name(item.name.loc, name, item.name.r#ref);
                    self.print_identifier(name);
                    if name != item.alias.as_bytes() {
                        self.print(" as");
                        self.print_space();
                        self.print_clause_alias(item.alias_loc, item.alias);
                    }
                }

                if !s.is_single_line {
                    self.options.indent -= 1;
                    self.print_newline();
                    self.print_indent();
                } else if !s.items.is_empty() {
                    self.print_space();
                }

                self.print("}");
                self.print_semicolon_after_statement();
            }

            S::SExportFrom(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("export");
                self.print_space();
                self.print("{");

                if !s.is_single_line {
                    self.options.indent += 1;
                }

                for (i, item) in s.items.iter().enumerate() {
                    if i != 0 {
                        self.print(",");
                    }

                    if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                        if s.is_single_line {
                            self.print_space();
                        } else {
                            self.print_newline();
                            self.print_indent();
                        }
                    }

                    self.print_clause_alias(item.name.loc, item.original_name);
                    if item.original_name != item.alias {
                        self.print_space();
                        self.print_space_before_identifier();
                        self.print("as");
                        self.print_space();
                        self.print_clause_alias(item.alias_loc, item.alias);
                    }
                }

                if !s.is_single_line {
                    self.options.indent -= 1;
                    self.print_newline();
                    self.print_indent();
                } else if !s.items.is_empty() {
                    self.print_space();
                }

                self.print("}");
                self.print_space();
                self.print("from");
                self.print_space();
                self.print_path(s.import_record_index, ast::ImportStmt);
                self.print_semicolon_after_statement();
            }

            S::SLocal(s) => {
                self.add_source_mapping(stmt.loc);
                let is_export = s.is_export && !flags.has(STRIP_EXPORT);
                match s.kind {
                    LocalAwaitUsing => self.print_decl_stmt(is_export, "await using", &s.decls),
                    LocalConst => self.print_decl_stmt(is_export, "const", &s.decls),
                    LocalLet => self.print_decl_stmt(is_export, "let", &s.decls),
                    LocalUsing => self.print_decl_stmt(is_export, "using", &s.decls),
                    LocalVar => self.print_decl_stmt(is_export, "var", &s.decls),
                }
            }

            S::SIf(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_if(s);
            }

            S::SDoWhile(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("do");
                if let S::SBlock(block) = &s.body.data {
                    self.print_space();
                    self.print_block(s.body.loc, block);
                    self.print_space();
                } else {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_stmt(&s.body, Default::default());
                    self.print_semicolon_if_needed();
                    self.options.indent -= 1;
                    self.print_indent();
                }
                self.print("while");
                self.print_space();
                self.print("(");
                if self.will_print_expr_comments_at_loc(s.test.loc) {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                    self.print_expr(&s.test, LLowest, Default::default());
                    self.print_newline();
                    self.options.indent -= 1;
                    self.print_indent();
                } else {
                    self.print_expr(&s.test, LLowest, Default::default());
                }
                self.print(")");
                self.print_semicolon_after_statement();
            }

            S::SForIn(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("for");
                self.print_space();
                self.print("(");
                let has_init_comment = self.will_print_expr_comments_at_loc(s.init.loc);
                let has_value_comment = self.will_print_expr_comments_at_loc(s.value.loc);
                if has_init_comment || has_value_comment {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                }
                self.print_for_loop_init(&s.init, FORBID_IN);
                self.print_space();
                self.print_space_before_identifier();
                self.print("in");
                if has_value_comment {
                    self.print_newline();
                    self.print_indent();
                } else {
                    self.print_space();
                }
                self.print_expr(&s.value, LLowest, Default::default());
                if has_init_comment || has_value_comment {
                    self.print_newline();
                    self.options.indent -= 1;
                    self.print_indent();
                }
                self.print(")");
                self.print_body(&s.body, s.is_single_line_body);
            }

            S::SForOf(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("for");
                if s.r#await.len > 0 {
                    self.print(" await");
                }
                self.print_space();
                self.print("(");
                let has_init_comment = self.will_print_expr_comments_at_loc(s.init.loc);
                let has_value_comment = self.will_print_expr_comments_at_loc(s.value.loc);
                let mut flags = FORBID_IN | IS_FOLLOWED_BY_OF;
                if s.r#await.len > 0 {
                    flags |= IS_INSIDE_FOR_AWAIT;
                }
                if has_init_comment || has_value_comment {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                }
                self.for_of_init_start = self.js.len() as isize;
                self.print_for_loop_init(&s.init, flags);
                self.print_space();
                self.print_space_before_identifier();
                self.print("of");
                if has_value_comment {
                    self.print_newline();
                    self.print_indent();
                } else {
                    self.print_space();
                }
                self.print_expr(&s.value, LComma, Default::default());
                if has_init_comment || has_value_comment {
                    self.print_newline();
                    self.options.indent -= 1;
                    self.print_indent();
                }
                self.print(")");
                self.print_body(&s.body, s.is_single_line_body);
            }

            S::SWhile(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("while");
                self.print_space();
                self.print("(");
                if self.will_print_expr_comments_at_loc(s.test.loc) {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                    self.print_expr(&s.test, LLowest, Default::default());
                    self.print_newline();
                    self.options.indent -= 1;
                    self.print_indent();
                } else {
                    self.print_expr(&s.test, LLowest, Default::default());
                }
                self.print(")");
                self.print_body(&s.body, s.is_single_line_body);
            }

            S::SWith(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("with");
                self.print_space();
                self.print("(");
                if self.will_print_expr_comments_at_loc(s.value.loc) {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                    self.print_expr(&s.value, LLowest, Default::default());
                    self.print_newline();
                    self.options.indent -= 1;
                    self.print_indent();
                } else {
                    self.print_expr(&s.value, LLowest, Default::default());
                }
                self.print(")");
                self.with_nesting += 1;
                self.print_body(&s.body, s.is_single_line_body);
                self.with_nesting -= 1;
            }

            S::SLabel(s) => {
                // Avoid printing a source mapping that masks the one from the label
                if !self.options.minify_whitespace && (self.options.indent > 0 || self.print_next_indent_as_space) {
                    self.add_source_mapping(stmt.loc);
                    self.print_indent();
                }

                self.print_space_before_identifier();
                let name = self.renamer.name_for_symbol(s.name.r#ref);
                self.add_source_mapping_for_name(s.name.loc, name, s.name.r#ref);
                self.print_identifier(name);
                self.print(":");
                self.print_body(&s.stmt, s.is_single_line_stmt);
            }

            S::STry(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("try");
                self.print_space();
                self.print_block(s.block_loc, &s.block);

                if let Some(catch) = &s.catch {
                    self.print_space();
                    self.print("catch");
                    if let Some(binding) = &catch.binding_or_nil {
                        self.print_space();
                        self.print("(");
                        self.print_binding(binding);
                        self.print(")");
                    }
                    self.print_space();
                    self.print_block(catch.block_loc, &catch.block);
                }

                if let Some(finally) = &s.finally {
                    self.print_space();
                    self.print("finally");
                    self.print_space();
                    self.print_block(finally.loc, &finally.block);
                }

                self.print_newline();
            }

            S::SFor(s) => {
                let mut init = s.init_or_nil.as_ref();
                let mut update = s.update_or_nil.as_ref();
                // Note: Only replacements are in the scratch arena. Keep the original
                // references separate so unchanged inputs don't need to be copied.
                let mut replacement_init = None;
                let mut replacement_update = None;

                // Omit calls to empty functions from the output completely
                if self.options.minify_syntax {
                    if let Some(Stmt { data: S::SExpr(expr), loc }) = init {
                        if let Some(value) = self.simplify_unused_expr(&expr.value) {
                            // Note: Build the replacement in the scratch arena to leave the input tree intact.
                            replacement_init = value.map(|value| Stmt {
                                loc: *loc,
                                data: S::SExpr(self.alloc.new_box(SExpr { value, ..Default::default() })),
                            });
                            init = None;
                        }
                    }
                    if let Some(expr) = update {
                        if let Some(value) = self.simplify_unused_expr(expr) {
                            replacement_update = value;
                            update = None;
                        }
                    }
                }

                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("for");
                self.print_space();
                self.print("(");
                let init_loc = init.map(|s| s.loc).or_else(|| replacement_init.as_ref().map(|s| s.loc));
                let update_loc = update.map(|e| e.loc).or_else(|| replacement_update.as_ref().map(|e| e.loc));
                let is_multi_line = init_loc.is_some_and(|loc| self.will_print_expr_comments_at_loc(loc))
                    || s.test_or_nil.as_ref().is_some_and(|test| self.will_print_expr_comments_at_loc(test.loc))
                    || update_loc.is_some_and(|loc| self.will_print_expr_comments_at_loc(loc));
                if is_multi_line {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                }
                if let Some(init) = init {
                    self.print_for_loop_init(init, FORBID_IN);
                } else if let Some(init) = &replacement_init {
                    self.print_for_loop_init(init, FORBID_IN);
                }
                self.print(";");
                if is_multi_line {
                    self.print_newline();
                    self.print_indent();
                } else {
                    self.print_space();
                }
                if let Some(test) = &s.test_or_nil {
                    self.print_expr(test, LLowest, Default::default());
                }
                self.print(";");
                if !is_multi_line {
                    self.print_space();
                } else if update_loc.is_some() {
                    self.print_newline();
                    self.print_indent();
                }
                if let Some(update) = update {
                    self.print_expr(update, LLowest, EXPR_RESULT_IS_UNUSED);
                } else if let Some(update) = &replacement_update {
                    self.print_expr(update, LLowest, EXPR_RESULT_IS_UNUSED);
                }
                if is_multi_line {
                    self.print_newline();
                    self.options.indent -= 1;
                    self.print_indent();
                }
                self.print(")");
                self.print_body(&s.body, s.is_single_line_body);
            }

            S::SSwitch(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("switch");
                self.print_space();
                self.print("(");
                if self.will_print_expr_comments_at_loc(s.test.loc) {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                    self.print_expr(&s.test, LLowest, Default::default());
                    self.print_newline();
                    self.options.indent -= 1;
                    self.print_indent();
                } else {
                    self.print_expr(&s.test, LLowest, Default::default());
                }
                self.print(")");
                self.print_space();
                self.add_source_mapping(s.body_loc);
                self.print("{");
                self.print_newline();
                self.options.indent += 1;

                for c in &s.cases {
                    self.print_semicolon_if_needed();
                    self.print_indent();
                    self.print_expr_comments_at_loc(c.loc);
                    self.add_source_mapping(c.loc);

                    if let Some(value) = &c.value_or_nil {
                        self.print("case");
                        self.print_space();
                        self.print_expr(value, LLogicalAnd, Default::default());
                    } else {
                        self.print("default");
                    }
                    self.print(":");

                    if c.body.len() == 1 {
                        if let S::SBlock(block) = &c.body[0].data {
                            self.print_space();
                            self.print_block(c.body[0].loc, block);
                            self.print_newline();
                            continue;
                        }
                    }

                    self.print_newline();
                    self.options.indent += 1;
                    for stmt in &c.body {
                        self.print_semicolon_if_needed();
                        self.print_stmt(stmt, CAN_OMIT_STATEMENT);
                    }
                    self.options.indent -= 1;
                }

                self.options.indent -= 1;
                self.print_indent();
                self.add_source_mapping(s.close_brace_loc);
                self.print("}");
                self.print_newline();
                self.needs_semicolon = false;
            }

            S::SImport(s) => {
                let mut item_count = 0;

                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                match self.import_records[s.import_record_index as usize].phase {
                    ast::DeferPhase => self.print("import defer"),
                    ast::SourcePhase => self.print("import source"),
                    _ => self.print("import"),
                }
                self.print_space();

                if let Some(id) = s.default_name {
                    self.print_space_before_identifier();
                    let name = self.renamer.name_for_symbol(id.r#ref);
                    self.add_source_mapping_for_name(id.loc, name, id.r#ref);
                    self.print_identifier(name);
                    item_count += 1;
                }

                if let Some(items) = &s.items {
                    if item_count > 0 {
                        self.print(",");
                        self.print_space();
                    }

                    self.print("{");
                    if !s.is_single_line {
                        self.options.indent += 1;
                    }

                    for (i, item) in items.iter().enumerate() {
                        if i != 0 {
                            self.print(",");
                        }

                        if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                            if s.is_single_line {
                                self.print_space();
                            } else {
                                self.print_newline();
                                self.print_indent();
                            }
                        }

                        self.print_clause_alias(item.alias_loc, item.alias);

                        let name = self.renamer.name_for_symbol(item.name.r#ref);
                        if name != item.alias.as_bytes() {
                            self.print_space();
                            self.print_space_before_identifier();
                            self.print("as ");
                            self.add_source_mapping_for_name(item.name.loc, name, item.name.r#ref);
                            self.print_identifier(name);
                        }
                    }

                    if !s.is_single_line {
                        self.options.indent -= 1;
                        self.print_newline();
                        self.print_indent();
                    } else if !items.is_empty() {
                        self.print_space();
                    }

                    self.print("}");
                    item_count += 1;
                }

                if let Some(star_name_loc) = s.star_name_loc {
                    if item_count > 0 {
                        self.print(",");
                        self.print_space();
                    }

                    self.print("*");
                    self.print_space();
                    self.print("as ");
                    let name = self.renamer.name_for_symbol(s.namespace_ref);
                    self.add_source_mapping_for_name(star_name_loc, name, s.namespace_ref);
                    self.print_identifier(name);
                    item_count += 1;
                }

                if item_count > 0 {
                    self.print_space();
                    self.print_space_before_identifier();
                    self.print("from");
                    self.print_space();
                }

                self.print_path(s.import_record_index, ast::ImportStmt);
                self.print_semicolon_after_statement();
            }

            S::SBlock(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_block(stmt.loc, s);
                self.print_newline();
            }

            S::SDebugger(_) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("debugger");
                self.print_semicolon_after_statement();
            }

            S::SDirective(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print_quoted_utf16(s.value, Default::default());
                self.print_semicolon_after_statement();
            }

            S::SBreak(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("break");
                if let Some(label) = s.label {
                    self.print(" ");
                    let name = self.renamer.name_for_symbol(label.r#ref);
                    self.add_source_mapping_for_name(label.loc, name, label.r#ref);
                    self.print_identifier(name);
                }
                self.print_semicolon_after_statement();
            }

            S::SContinue(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("continue");
                if let Some(label) = s.label {
                    self.print(" ");
                    let name = self.renamer.name_for_symbol(label.r#ref);
                    self.add_source_mapping_for_name(label.loc, name, label.r#ref);
                    self.print_identifier(name);
                }
                self.print_semicolon_after_statement();
            }

            S::SReturn(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("return");
                if let Some(value) = &s.value_or_nil {
                    self.print_space();
                    self.print_expr_without_leading_newline(value, LLowest, Default::default());
                }
                self.print_semicolon_after_statement();
            }

            S::SThrow(s) => {
                self.add_source_mapping(stmt.loc);
                self.print_indent();
                self.print_space_before_identifier();
                self.print("throw");
                self.print_space();
                self.print_expr_without_leading_newline(&s.value, LLowest, Default::default());
                self.print_semicolon_after_statement();
            }

            S::SExpr(s) => {
                let mut replacement = None;

                // Omit calls to empty functions from the output completely
                if self.options.minify_syntax {
                    if let Some(simplified) = self.simplify_unused_expr(&s.value) {
                        let Some(expr) = simplified else {
                            // If this statement is not in a block, then we still need to emit something
                            if !flags.has(CAN_OMIT_STATEMENT) {
                                // "if (x) empty();" => "if (x) ;"
                                self.add_source_mapping(stmt.loc);
                                self.print_indent();
                                self.print(";");
                                self.print_newline();
                            } else {
                                // "if (x) { empty(); }" => "if (x) {}"
                            }
                            return;
                        };
                        replacement = Some(expr);
                    }
                }

                // Avoid printing a source mapping when the expression would print one in
                // the same spot. We don't want to accidentally mask the mapping it emits.
                if !self.options.minify_whitespace && (self.options.indent > 0 || self.print_next_indent_as_space) {
                    self.add_source_mapping(stmt.loc);
                    self.print_indent();
                }

                self.stmt_start = self.js.len() as isize;
                if let Some(value) = &replacement {
                    self.print_expr(value, LLowest, EXPR_RESULT_IS_UNUSED);
                } else {
                    self.print_expr(&s.value, LLowest, EXPR_RESULT_IS_UNUSED);
                }
                self.print_semicolon_after_statement();
            }

            S::STypeScript(_) => panic!("Unexpected statement of type *js_ast.STypeScript"),
            S::SExportEquals(_) => panic!("Unexpected statement of type *js_ast.SExportEquals"),
            S::SLazyExport(_) => panic!("Unexpected statement of type *js_ast.SLazyExport"),
            S::SEnum(_) => panic!("Unexpected statement of type *js_ast.SEnum"),
            S::SNamespace(_) => panic!("Unexpected statement of type *js_ast.SNamespace"),
        }
    }
}
