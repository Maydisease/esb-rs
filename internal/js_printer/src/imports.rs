//! Port of printRequireOrImportExpr and related helpers in js_printer.go.
use super::*;

impl Printer<'_> {
    pub(super) fn print_require_or_import_expr(
        &mut self,
        import_record_index: u32,
        mut level: L,
        flags: PrintExprFlags,
        close_paren_loc: Loc,
        phase: ast::ImportPhase,
    ) {
        let record = &self.import_records[import_record_index as usize];

        let wrap = level >= LNew || flags.has(IS_NEW_TARGET);
        if wrap {
            self.print("(");
            level = LLowest;
        }

        // Note: The outer closing parenthesis is deferred in Go. Break out of
        // this block on each early return and print any suffixes in LIFO order.
        'body: {
            if !record.source_index.is_valid() {
                // External "require()"
                if record.kind != ast::ImportDynamic {
                    // Wrap this with a call to "__toESM()" if this is a CommonJS file
                    let wrap_with_to_esm = record.flags.has(ast::WRAP_WITH_TO_ESM);
                    if wrap_with_to_esm {
                        self.print_space_before_identifier();
                        self.print_identifier(self.renamer.name_for_symbol(self.options.to_esm_ref));
                        self.print("(");
                    }

                    // Potentially substitute our own "__require" stub for "require"
                    self.print_space_before_identifier();
                    if record.flags.has(ast::CALL_RUNTIME_REQUIRE) {
                        self.print_identifier(self.renamer.name_for_symbol(self.options.runtime_require_ref));
                    } else {
                        self.print("require");
                    }

                    let is_multi_line = self.will_print_expr_comments_at_loc(record.range.loc)
                        || self.will_print_expr_comments_at_loc(close_paren_loc);
                    self.print("(");
                    if is_multi_line {
                        self.print_newline();
                        self.options.indent += 1;
                        self.print_indent();
                    }
                    self.print_expr_comments_at_loc(record.range.loc);
                    self.print_path(import_record_index, ast::ImportRequire);
                    if is_multi_line {
                        self.print_newline();
                        self.print_expr_comments_after_close_token_at_loc(close_paren_loc);
                        self.options.indent -= 1;
                        self.print_indent();
                    }
                    if close_paren_loc.start > record.range.loc.start {
                        self.add_source_mapping(close_paren_loc);
                    }
                    self.print(")");

                    // Finish the call to "__toESM()"
                    if wrap_with_to_esm {
                        if self.module_type.is_esm() {
                            self.print(",");
                            self.print_space();
                            self.print("1");
                        }
                        self.print(")");
                    }
                    break 'body;
                }

                // External "import()"
                let mut kind = ast::ImportDynamic;
                let lower = self.options.unsupported_features.has(compat::DYNAMIC_IMPORT);
                if !lower {
                    self.print_space_before_identifier();
                    match phase {
                        ast::DeferPhase => self.print("import.defer("),
                        ast::SourcePhase => self.print("import.source("),
                        _ => self.print("import("),
                    }
                } else {
                    kind = ast::ImportRequire;
                    self.print_space_before_identifier();
                    self.print("Promise.resolve()");
                    self.print_dot_then_prefix();

                    // Wrap this with a call to "__toESM()" if this is a CommonJS file
                    if record.flags.has(ast::WRAP_WITH_TO_ESM) {
                        self.print_space_before_identifier();
                        self.print_identifier(self.renamer.name_for_symbol(self.options.to_esm_ref));
                        self.print("(");
                    }

                    // Potentially substitute our own "__require" stub for "require"
                    self.print_space_before_identifier();
                    if record.flags.has(ast::CALL_RUNTIME_REQUIRE) {
                        self.print_identifier(self.renamer.name_for_symbol(self.options.runtime_require_ref));
                    } else {
                        self.print("require");
                    }
                    self.print("(");
                }
                let is_multi_line = self.will_print_expr_comments_at_loc(record.range.loc)
                    || self.will_print_expr_comments_at_loc(close_paren_loc)
                    || (record.assert_or_with.as_ref().is_some_and(|attrs| {
                        !lower
                            && (!self.options.unsupported_features.has(compat::IMPORT_ASSERTIONS)
                                || !self.options.unsupported_features.has(compat::IMPORT_ATTRIBUTES))
                            && self.will_print_expr_comments_at_loc(attrs.outer_open_brace_loc)
                    }));
                if is_multi_line {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                }
                self.print_expr_comments_at_loc(record.range.loc);
                self.print_path(import_record_index, kind);
                if !lower {
                    if let Some(attrs) = &record.assert_or_with {
                        self.print_import_call_assert_or_with(attrs, is_multi_line);
                    }
                }
                if is_multi_line {
                    self.print_newline();
                    self.print_expr_comments_after_close_token_at_loc(close_paren_loc);
                    self.options.indent -= 1;
                    self.print_indent();
                }
                if close_paren_loc.start > record.range.loc.start {
                    self.add_source_mapping(close_paren_loc);
                }
                self.print(")");
                if lower {
                    if record.flags.has(ast::WRAP_WITH_TO_ESM) {
                        if self.module_type.is_esm() {
                            self.print(",");
                            self.print_space();
                            self.print("1");
                        }
                        self.print(")");
                    }
                    self.print_dot_then_suffix();
                }
                break 'body;
            }

            let mut meta =
                self.options.require_or_import_meta_for_source.expect("missing require/import metadata callback")(
                    record.source_index.get_index(),
                );

            // Don't need the namespace object if the result is unused anyway
            if flags.has(EXPR_RESULT_IS_UNUSED) {
                meta.exports_ref = INVALID_REF;
            }

            // Internal "import()" of async ESM
            if record.kind == ast::ImportDynamic && meta.is_wrapper_async {
                self.print_space_before_identifier();
                self.print_identifier(self.renamer.name_for_symbol(meta.wrapper_ref));
                self.print("()");
                if meta.exports_ref != INVALID_REF {
                    self.print_dot_then_prefix();
                    self.print_space_before_identifier();
                    self.print_identifier(self.renamer.name_for_symbol(meta.exports_ref));
                    self.print_dot_then_suffix();
                }
                break 'body;
            }

            // Internal "require()" or "import()"
            if record.kind == ast::ImportDynamic {
                self.print_space_before_identifier();
                self.print("Promise.resolve()");
                level = self.print_dot_then_prefix();
            }

            // Make sure the comma operator is properly wrapped
            let wrap_comma = meta.exports_ref != INVALID_REF && level >= LComma;
            if wrap_comma {
                self.print("(");
            }

            // Wrap this with a call to "__toESM()" if this is a CommonJS file
            let wrap_with_to_esm = record.flags.has(ast::WRAP_WITH_TO_ESM);
            if wrap_with_to_esm {
                self.print_space_before_identifier();
                self.print_identifier(self.renamer.name_for_symbol(self.options.to_esm_ref));
                self.print("(");
            }

            // Call the wrapper
            self.print_space_before_identifier();
            self.print_identifier(self.renamer.name_for_symbol(meta.wrapper_ref));
            self.print("()");

            // Return the namespace object if this is an ESM file
            if meta.exports_ref != INVALID_REF {
                self.print(",");
                self.print_space();

                // Wrap this with a call to "__toCommonJS()" if this is an ESM file
                let wrap_with_to_cjs = record.flags.has(ast::WRAP_WITH_TO_CJS);
                if wrap_with_to_cjs {
                    self.print_identifier(self.renamer.name_for_symbol(self.options.to_common_js_ref));
                    self.print("(");
                }
                self.print_identifier(self.renamer.name_for_symbol(meta.exports_ref));
                if wrap_with_to_cjs {
                    self.print(")");
                }
            }

            // Finish the call to "__toESM()"
            if wrap_with_to_esm {
                if self.module_type.is_esm() {
                    self.print(",");
                    self.print_space();
                    self.print("1");
                }
                self.print(")");
            }
            if wrap_comma {
                self.print(")");
            }
            if record.kind == ast::ImportDynamic {
                self.print_dot_then_suffix();
            }
        }
        if wrap {
            self.print(")");
        }
    }

    fn print_dot_then_prefix(&mut self) -> L {
        if self.options.unsupported_features.has(compat::ARROW) {
            self.print(".then(function()");
            self.print_space();
            self.print("{");
            self.print_newline();
            self.options.indent += 1;
            self.print_indent();
            self.print("return");
            self.print_space();
            LLowest
        } else {
            self.print(".then(()");
            self.print_space();
            self.print("=>");
            self.print_space();
            LComma
        }
    }

    fn print_dot_then_suffix(&mut self) {
        if self.options.unsupported_features.has(compat::ARROW) {
            if !self.options.minify_whitespace {
                self.print(";");
            }
            self.print_newline();
            self.options.indent -= 1;
            self.print_indent();
            self.print("})");
        } else {
            self.print(")");
        }
    }

    pub(super) fn print_undefined(&mut self, loc: Loc, level: L) {
        if level >= LPrefix {
            self.add_source_mapping(loc);
            self.print("(void 0)");
        } else {
            self.print_space_before_identifier();
            self.add_source_mapping(loc);
            self.print("void 0");
        }
    }
}
