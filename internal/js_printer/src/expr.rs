//! Port of printExpr and its binary expression visitor in js_printer.go.
use super::*;

go_flags! {
    struct ExprStartFlags(u8);
    const STMT_START_FLAG = 1 << 0;
    const EXPORT_DEFAULT_START_FLAG = 1 << 1;
    const ARROW_EXPR_START_FLAG = 1 << 2;
    const FOR_OF_INIT_START_FLAG = 1 << 3;
}

impl<'a> Printer<'a> {
    fn save_expr_start_flags(&self) -> ExprStartFlags {
        let mut flags = ExprStartFlags::default();
        let n = self.js.len() as isize;
        if self.stmt_start == n {
            flags |= STMT_START_FLAG;
        }
        if self.export_default_start == n {
            flags |= EXPORT_DEFAULT_START_FLAG;
        }
        if self.arrow_expr_start == n {
            flags |= ARROW_EXPR_START_FLAG;
        }
        if self.for_of_init_start == n {
            flags |= FOR_OF_INIT_START_FLAG;
        }
        flags
    }

    fn restore_expr_start_flags(&mut self, flags: ExprStartFlags) {
        if flags != ExprStartFlags::default() {
            let n = self.js.len() as isize;
            if flags.has(STMT_START_FLAG) {
                self.stmt_start = n;
            }
            if flags.has(EXPORT_DEFAULT_START_FLAG) {
                self.export_default_start = n;
            }
            if flags.has(ARROW_EXPR_START_FLAG) {
                self.arrow_expr_start = n;
            }
            if flags.has(FOR_OF_INIT_START_FLAG) {
                self.for_of_init_start = n;
            }
        }
    }

    // Print any stored comments that are associated with this location
    pub(super) fn print_expr_comments_at_loc(&mut self, loc: Loc) {
        if self.options.minify_whitespace || self.expr_comments.is_empty() {
            return;
        }
        if let Some(comments) = self.expr_comments.get(&loc).filter(|_| !self.printed_expr_comments.contains(&loc)) {
            let flags = self.save_expr_start_flags();

            // We must never generate a newline before certain expressions. For example,
            // generating a newline before the expression in a "return" statement will
            // cause a semicolon to be inserted, which would change the code's behavior.
            if self.no_leading_newline_here == self.js.len() as isize {
                for &comment in comments {
                    if let Some(body) = comment.strip_prefix(b"//") {
                        self.print("/*");
                        self.print(body);
                        if comment.starts_with(b"// ") {
                            self.print(" ");
                        }
                        self.print("*/");
                    } else {
                        for line in comment.split(|&ch| ch == b'\n') {
                            self.print(line);
                        }
                    }
                    self.print_space();
                }
            } else {
                for &comment in comments {
                    self.print_indented_comment(comment);
                    self.print_indent();
                }
            }

            // Mark these comments as printed so we don't print them again
            self.printed_expr_comments.insert(loc);
            self.restore_expr_start_flags(flags);
        }
    }

    pub(super) fn print_expr_comments_after_close_token_at_loc(&mut self, loc: Loc) {
        if self.expr_comments.is_empty() {
            return;
        }
        if let Some(comments) = self.expr_comments.get(&loc).filter(|_| !self.printed_expr_comments.contains(&loc)) {
            let flags = self.save_expr_start_flags();
            for &comment in comments {
                self.print_indent();
                self.print_indented_comment(comment);
            }

            // Mark these comments as printed so we don't print them again
            self.printed_expr_comments.insert(loc);
            self.restore_expr_start_flags(flags);
        }
    }

    pub(super) fn print_expr_without_leading_newline<'tree: 'a>(
        &mut self,
        expr: &Expr<'tree>,
        level: L,
        flags: PrintExprFlags,
    ) {
        if !self.options.minify_whitespace && self.will_print_expr_comments_at_loc(expr.loc) {
            self.print("(");
            self.print_newline();
            self.options.indent += 1;
            self.print_indent();
            self.print_expr(expr, level, flags);
            self.print_newline();
            self.options.indent -= 1;
            self.print_indent();
            self.print(")");
            return;
        }

        self.no_leading_newline_here = self.js.len() as isize;
        self.print_expr(expr, level, flags);
    }

    pub(super) fn print_expr<'tree: 'a>(&mut self, expr: &Expr<'tree>, level: L, flags: PrintExprFlags) {
        // If syntax compression is enabled, do a pre-pass over unary and binary
        // operators to inline bitwise operations of cross-module inlined constants.
        // This makes the output a little tighter if people construct bit masks in
        // other files. This is not a general-purpose constant folding pass. In
        // particular, it has no effect on tree shaking because that pass has already
        // been run.
        //
        // This sets a flag to avoid doing this when the parent is a unary or binary
        // operator so that we don't trigger O(n^2) behavior when traversing over a
        // large expression tree.
        if self.options.minify_syntax
            && !flags.has(PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST)
            && matches!(expr.data, E::EUnary(_) | E::EBinary(_) | E::EIf(_))
        {
            if let Some(replacement) = self.late_constant_fold_unary_or_binary_or_if_expr(expr) {
                return self.print_expr_after_fold(&replacement, level, flags);
            }
        }
        self.print_expr_after_fold(expr, level, flags);
    }

    // Note: A replacement in the scratch arena can have a shorter lifetime
    // than the original tree. Borrow either without having to copy the input.
    fn print_expr_after_fold<'tree: 'a>(&mut self, expr: &Expr<'tree>, level: L, mut flags: PrintExprFlags) {
        self.print_expr_comments_at_loc(expr.loc);

        match &expr.data {
            E::EMissing(_) => self.add_source_mapping(expr.loc),
            E::EAnnotation(e) => self.print_expr(&e.value, level, flags),
            E::EUndefined(_) => self.print_undefined(expr.loc, level),
            E::ESuper(_) => {
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("super");
            }
            E::ENull(_) => {
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("null");
            }
            E::EThis(_) => {
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("this");
            }
            E::ESpread(e) => {
                self.add_source_mapping(expr.loc);
                self.print("...");
                self.print_expr(&e.value, LComma, Default::default());
            }
            E::ENewTarget(_) => {
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("new.target");
            }
            E::EImportMeta(_) => {
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("import.meta");
            }
            E::ENameOfSymbol(e) => {
                let name = self.mangled_prop_name(e.r#ref);
                self.add_source_mapping_for_name(expr.loc, name, e.r#ref);
                if !self.options.minify_whitespace && e.has_property_key_comment {
                    self.print("/* @__KEY__ */ ");
                }
                self.print_quoted_utf8(name, PRINT_QUOTED_ALLOW_BACKTICK);
            }
            E::EJSXElement(e) => {
                // Start the opening tag
                self.add_source_mapping(expr.loc);
                self.print("<");
                self.print_jsx_tag(e.tag_or_nil.as_ref());
                if !e.is_tag_single_line {
                    self.options.indent += 1;
                }

                // Print the attributes
                for property in &e.properties {
                    if e.is_tag_single_line {
                        self.print_space();
                    } else {
                        self.print_newline();
                        self.print_indent();
                    }
                    let value = property.value_or_nil.as_ref().expect("missing JSX attribute value");
                    if property.kind == PropertySpread {
                        if self.will_print_expr_comments_at_loc(property.loc) {
                            self.print("{");
                            self.print_newline();
                            self.options.indent += 1;
                            self.print_indent();
                            self.print_expr_comments_at_loc(property.loc);
                            self.print("...");
                            self.print_expr(value, LComma, Default::default());
                            self.print_newline();
                            self.options.indent -= 1;
                            self.print_indent();
                            self.print("}");
                        } else {
                            self.print("{...");
                            self.print_expr(value, LComma, Default::default());
                            self.print("}");
                        }
                        continue;
                    }

                    self.print_space_before_identifier();
                    if let E::ENameOfSymbol(mangled) = &property.key.data {
                        let name = self.mangled_prop_name(mangled.r#ref);
                        self.add_source_mapping_for_name(property.key.loc, name, mangled.r#ref);
                        self.print_identifier(name);
                    } else if let E::EString(s) = &property.key.data {
                        self.add_source_mapping(property.key.loc);
                        self.print(helpers::utf16_to_string(s.value));
                    } else {
                        self.print("{...{");
                        self.print_space();
                        self.print("[");
                        self.print_expr(&property.key, LComma, Default::default());
                        self.print("]:");
                        self.print_space();
                        self.print_expr(value, LComma, Default::default());
                        self.print_space();
                        self.print("}}");
                        continue;
                    }

                    let is_multi_line = self.will_print_expr_comments_at_loc(value.loc);
                    if property.flags.has(PROPERTY_WAS_SHORTHAND) {
                        // Implicit "true" value
                        if matches!(value.data, E::EBoolean(boolean) if boolean.value) {
                            continue;
                        }
                        // JSX element as JSX attribute value
                        if matches!(value.data, E::EJSXElement(_)) {
                            self.print("=");
                            self.print_expr(value, LLowest, Default::default());
                            continue;
                        }
                    }

                    // Special-case raw text
                    if let E::EJSXText(text) = &value.data {
                        self.print("=");
                        self.add_source_mapping(value.loc);
                        self.print(text.raw);
                        continue;
                    }

                    // Generic JS value
                    self.print("={");
                    if is_multi_line {
                        self.print_newline();
                        self.options.indent += 1;
                        self.print_indent();
                    }
                    self.print_expr(value, LComma, Default::default());
                    if is_multi_line {
                        self.print_newline();
                        self.options.indent -= 1;
                        self.print_indent();
                    }
                    self.print("}");
                }

                // End the opening tag
                if !e.is_tag_single_line {
                    self.options.indent -= 1;
                    if !e.properties.is_empty() {
                        self.print_newline();
                        self.print_indent();
                    }
                }
                if e.tag_or_nil.is_some() && e.nullable_children.is_empty() {
                    if e.is_tag_single_line || e.properties.is_empty() {
                        self.print_space();
                    }
                    self.add_source_mapping(e.close_loc);
                    self.print("/>");
                    return;
                }
                self.print(">");

                // Print the children
                for child in &e.nullable_children {
                    if matches!(child.data, E::EJSXElement(_)) {
                        self.print_expr(child, LLowest, Default::default());
                    } else if let E::EJSXText(text) = &child.data {
                        self.add_source_mapping(child.loc);
                        self.print(text.raw);
                    } else if !matches!(child.data, E::EMissing(_)) {
                        // Note: A nil JSX child is stored as EMissing, retaining the location.
                        let is_multi_line = self.will_print_expr_comments_at_loc(child.loc);
                        self.print("{");
                        if is_multi_line {
                            self.print_newline();
                            self.options.indent += 1;
                            self.print_indent();
                        }
                        self.print_expr(child, LComma, Default::default());
                        if is_multi_line {
                            self.print_newline();
                            self.options.indent -= 1;
                            self.print_indent();
                        }
                        self.print("}");
                    } else {
                        self.print("{");
                        if self.will_print_expr_comments_at_loc(child.loc) {
                            // Note: Some people use these comments for AST transformations
                            self.print_newline();
                            self.options.indent += 1;
                            self.print_expr_comments_after_close_token_at_loc(child.loc);
                            self.options.indent -= 1;
                            self.print_indent();
                        }
                        self.print("}");
                    }
                }

                // Print the closing tag
                self.add_source_mapping(e.close_loc);
                self.print("</");
                self.print_jsx_tag(e.tag_or_nil.as_ref());
                self.print(">");
            }
            E::ENew(e) => {
                let mut wrap = level >= LCall;
                let has_pure_comment = !self.options.minify_whitespace && e.can_be_unwrapped_if_unused;
                if has_pure_comment && level >= LPostfix {
                    wrap = true;
                }
                if wrap {
                    self.print("(");
                }
                if has_pure_comment {
                    self.add_source_mapping(expr.loc);
                    self.print("/* @__PURE__ */ ");
                }
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("new");
                self.print_space();
                self.print_expr(&e.target, LNew, IS_NEW_TARGET);

                // Omit the "()" when minifying, but only when safe to do so
                let is_multi_line = !self.options.minify_whitespace
                    && ((e.is_multi_line && !e.args.is_empty())
                        || self.will_print_expr_comments_for_any_of(&e.args)
                        || self.will_print_expr_comments_at_loc(e.close_paren_loc));
                if !self.options.minify_whitespace || !e.args.is_empty() || level >= LPostfix || is_multi_line {
                    let mut needs_newline = true;
                    self.print("(");
                    if is_multi_line {
                        self.options.indent += 1;
                    }
                    for (i, arg) in e.args.iter().enumerate() {
                        if i != 0 {
                            self.print(",");
                        }
                        if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                            if is_multi_line {
                                if needs_newline {
                                    self.print_newline();
                                }
                                self.print_indent();
                            } else if i != 0 {
                                self.print_space();
                            }
                        }
                        self.print_expr(arg, LComma, Default::default());
                        needs_newline = true;
                    }
                    if is_multi_line {
                        if needs_newline || self.will_print_expr_comments_at_loc(e.close_paren_loc) {
                            self.print_newline();
                        }
                        self.print_expr_comments_after_close_token_at_loc(e.close_paren_loc);
                        self.options.indent -= 1;
                        self.print_indent();
                    }
                    if e.close_paren_loc.start > expr.loc.start {
                        self.add_source_mapping(e.close_paren_loc);
                    }
                    self.print(")");
                }
                if wrap {
                    self.print(")");
                }
            }
            E::ECall(e) => {
                if self.options.minify_syntax {
                    let symbol_flags = match &e.target.data {
                        E::EIdentifier(target) => self.symbols.get(target.r#ref).flags,
                        E::EImportIdentifier(target) => {
                            self.symbols.get(follow_symbols(self.symbols, target.r#ref)).flags
                        }
                        _ => ast::SymbolFlags::default(),
                    };

                    // Replace non-mutated empty functions with their arguments at print time
                    if (symbol_flags & (ast::IS_EMPTY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED))
                        == ast::IS_EMPTY_FUNCTION
                    {
                        let mut replacement = None;
                        for arg in &e.args {
                            // Note: Helpers take ownership. Copy into the scratch arena before rewriting.
                            let mut arg = arg.clone_into_arena(self.alloc);
                            if matches!(arg.data, E::ESpread(_)) {
                                arg = Expr {
                                    loc: arg.loc,
                                    data: E::EArray(self.alloc.new_box(EArray {
                                        items: self.alloc.vec_from_iter([arg]),
                                        is_single_line: true,
                                        ..Default::default()
                                    })),
                                };
                            }
                            replacement = join_with_comma(
                                self.alloc,
                                replacement,
                                self.ast_helpers.simplify_unused_expr(
                                    self.alloc,
                                    arg,
                                    self.options.unsupported_features,
                                ),
                            );
                        }
                        if replacement.is_none() || !flags.has(EXPR_RESULT_IS_UNUSED) {
                            replacement = join_with_comma(
                                self.alloc,
                                replacement,
                                Some(Expr { loc: expr.loc, data: E::EUndefined(EUndefined) }),
                            );
                        }
                        let replacement = replacement.unwrap();
                        self.print_guarded_expr(&replacement, level, flags);
                        return;
                    }

                    // Inline non-mutated identity functions at print time
                    if (symbol_flags & (ast::IS_IDENTITY_FUNCTION | ast::COULD_POTENTIALLY_BE_MUTATED))
                        == ast::IS_IDENTITY_FUNCTION
                        && e.args.len() == 1
                    {
                        let arg = &e.args[0];
                        if !matches!(arg.data, E::ESpread(_)) {
                            if flags.has(EXPR_RESULT_IS_UNUSED) {
                                // Note: Keep the original argument intact when the helper takes it apart.
                                let simplified = self
                                    .ast_helpers
                                    .simplify_unused_expr(
                                        self.alloc,
                                        arg.clone_into_arena(self.alloc),
                                        self.options.unsupported_features,
                                    )
                                    .unwrap_or(Expr { loc: Loc::default(), data: E::EUndefined(EUndefined) });
                                self.print_guarded_expr(&simplified, level, flags);
                            } else {
                                self.print_guarded_expr(arg, level, flags);
                            }
                            return;
                        }
                    }

                    // Inline IIFEs that return expressions at print time
                    if e.args.is_empty() {
                        // Note: Do not inline async arrow functions as they are not IIFEs. In
                        // particular, they are not necessarily invoked immediately, and any
                        // exceptions involved in their evaluation will be swallowed without
                        // bubbling up to the surrounding context.
                        if let E::EArrow(arrow) = &e.target.data {
                            if arrow.args.is_empty() && !arrow.is_async {
                                let stmts = &arrow.body.block.stmts;

                                // "(() => {})()" => "void 0"
                                if stmts.is_empty() {
                                    let value = Expr { loc: expr.loc, data: E::EUndefined(EUndefined) };
                                    self.print_guarded_expr(&value, level, flags);
                                    return;
                                }

                                // "(() => 123)()" => "123"
                                if stmts.len() == 1 {
                                    if let S::SReturn(stmt) = &stmts[0].data {
                                        let undefined = Expr { loc: Loc::default(), data: E::EUndefined(EUndefined) };
                                        let value = stmt.value_or_nil.as_ref().unwrap_or(&undefined);
                                        self.print_guarded_expr(value, level, flags);
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }

                let mut wrap = level >= LNew || flags.has(IS_NEW_TARGET);
                let mut target_flags = PrintExprFlags::default();
                if e.optional_chain == OptionalChainNone {
                    target_flags = HAS_NON_OPTIONAL_CHAIN_PARENT;
                } else if flags.has(HAS_NON_OPTIONAL_CHAIN_PARENT) {
                    wrap = true;
                }

                let has_pure_comment = !self.options.minify_whitespace && e.can_be_unwrapped_if_unused;
                if has_pure_comment && level >= LPostfix {
                    wrap = true;
                }

                if wrap {
                    self.print("(");
                }
                if has_pure_comment {
                    let saved = self.save_expr_start_flags();
                    self.add_source_mapping(expr.loc);
                    self.print("/* @__PURE__ */ ");
                    self.restore_expr_start_flags(saved);
                }

                // We don't ever want to accidentally generate a direct eval expression here
                self.call_target = Some(std::ptr::from_ref(&e.target.data).cast());
                if (e.kind != DirectEval
                    && self.is_unbound_eval_identifier(&e.target)
                    && e.optional_chain == OptionalChainNone)
                    || (e.kind != TargetWasOriginallyPropertyAccess && is_property_access(&e.target))
                {
                    self.print("(0,");
                    self.print_space();
                    self.print_expr(&e.target, LPostfix, IS_CALL_TARGET_OR_TEMPLATE_TAG);
                    self.print(")");
                } else {
                    self.print_expr(&e.target, LPostfix, IS_CALL_TARGET_OR_TEMPLATE_TAG | target_flags);
                }
                // Note: The target is uniquely owned. Forget its identity before a
                // later temporary can reuse its address in a different expression.
                self.call_target = None;
                if e.optional_chain == OptionalChainStart {
                    self.print("?.");
                }

                let is_multi_line = !self.options.minify_whitespace
                    && ((e.is_multi_line && !e.args.is_empty())
                        || self.will_print_expr_comments_for_any_of(&e.args)
                        || self.will_print_expr_comments_at_loc(e.close_paren_loc));
                self.print("(");
                if is_multi_line {
                    self.options.indent += 1;
                }
                for (i, arg) in e.args.iter().enumerate() {
                    if i != 0 {
                        self.print(",");
                    }
                    if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                        if is_multi_line {
                            self.print_newline();
                            self.print_indent();
                        } else if i != 0 {
                            self.print_space();
                        }
                    }
                    self.print_expr(arg, LComma, Default::default());
                }
                if is_multi_line {
                    self.print_newline();
                    self.print_expr_comments_after_close_token_at_loc(e.close_paren_loc);
                    self.options.indent -= 1;
                    self.print_indent();
                }
                if e.close_paren_loc.start > expr.loc.start {
                    self.add_source_mapping(e.close_paren_loc);
                }
                self.print(")");
                if wrap {
                    self.print(")");
                }
            }
            E::ERequireString(e) => {
                self.add_source_mapping(expr.loc);
                self.print_require_or_import_expr(
                    e.import_record_index,
                    level,
                    flags,
                    e.close_paren_loc,
                    ast::EvaluationPhase,
                );
            }
            E::ERequireResolveString(e) => {
                let record_loc = self.import_records[e.import_record_index as usize].range.loc;
                let is_multi_line = self.will_print_expr_comments_at_loc(record_loc)
                    || self.will_print_expr_comments_at_loc(e.close_paren_loc);
                let wrap = level >= LNew || flags.has(IS_NEW_TARGET);
                if wrap {
                    self.print("(");
                }
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("require.resolve(");
                if is_multi_line {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                    self.print_expr_comments_at_loc(record_loc);
                }
                self.print_path(e.import_record_index, ast::ImportRequireResolve);
                if is_multi_line {
                    self.print_newline();
                    self.print_expr_comments_after_close_token_at_loc(e.close_paren_loc);
                    self.options.indent -= 1;
                    self.print_indent();
                }
                if e.close_paren_loc.start > expr.loc.start {
                    self.add_source_mapping(e.close_paren_loc);
                }
                self.print(")");
                if wrap {
                    self.print(")");
                }
            }
            E::EImportString(e) => {
                self.add_source_mapping(expr.loc);
                self.print_require_or_import_expr(
                    e.import_record_index,
                    level,
                    flags,
                    e.close_paren_loc,
                    self.import_records[e.import_record_index as usize].phase,
                );
            }
            E::EImportCall(e) => {
                // Only print the second argument if either import assertions or import attributes are supported
                let print_import_assert_or_with = e.options_or_nil.is_some()
                    && (!self.options.unsupported_features.has(compat::IMPORT_ASSERTIONS)
                        || !self.options.unsupported_features.has(compat::IMPORT_ATTRIBUTES));
                let is_multi_line = !self.options.minify_whitespace
                    && (self.will_print_expr_comments_at_loc(e.expr.loc)
                        || (print_import_assert_or_with
                            && self.will_print_expr_comments_at_loc(e.options_or_nil.as_ref().unwrap().loc))
                        || self.will_print_expr_comments_at_loc(e.close_paren_loc));
                let wrap = level >= LNew || flags.has(IS_NEW_TARGET);
                if wrap {
                    self.print("(");
                }
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                match e.phase {
                    ast::DeferPhase => self.print("import.defer("),
                    ast::SourcePhase => self.print("import.source("),
                    _ => self.print("import("),
                }
                if is_multi_line {
                    self.print_newline();
                    self.options.indent += 1;
                    self.print_indent();
                }
                self.print_expr(&e.expr, LComma, Default::default());

                if print_import_assert_or_with {
                    self.print(",");
                    if is_multi_line {
                        self.print_newline();
                        self.print_indent();
                    } else {
                        self.print_space();
                    }
                    self.print_expr(e.options_or_nil.as_ref().unwrap(), LComma, Default::default());
                }
                if is_multi_line {
                    self.print_newline();
                    self.print_expr_comments_after_close_token_at_loc(e.close_paren_loc);
                    self.options.indent -= 1;
                    self.print_indent();
                }
                self.print(")");
                if wrap {
                    self.print(")");
                }
            }
            E::EDot(e) => {
                let mut wrap = false;
                if e.optional_chain == OptionalChainNone {
                    flags |= HAS_NON_OPTIONAL_CHAIN_PARENT;

                    // Inline cross-module TypeScript enum references here
                    if let Some(value) = self.try_to_get_imported_enum_value(&e.target, e.name) {
                        if let Some(s) = value.string {
                            self.print_quoted_utf16(s, PRINT_QUOTED_ALLOW_BACKTICK);
                        } else {
                            self.print_number(value.number, level);
                        }
                        if !self.options.minify_whitespace && !self.options.minify_identifiers && !e.name.contains("*/")
                        {
                            self.print(" /* ");
                            self.print(e.name);
                            self.print(" */");
                        }
                        return;
                    }
                } else {
                    if flags.has(IS_NEW_TARGET | HAS_NON_OPTIONAL_CHAIN_PARENT) {
                        wrap = true;
                        self.print("(");
                    }
                    flags &= !(IS_NEW_TARGET | HAS_NON_OPTIONAL_CHAIN_PARENT);
                }
                self.print_expr(
                    &e.target,
                    LPostfix,
                    (flags & (IS_NEW_TARGET | HAS_NON_OPTIONAL_CHAIN_PARENT)) | IS_PROPERTY_ACCESS_TARGET,
                );
                if self.can_print_identifier(e.name) {
                    if e.optional_chain != OptionalChainStart && self.need_space_before_dot == self.js.len() as isize {
                        // "1.toString" is a syntax error, so print "1 .toString" instead
                        self.print(" ");
                    }
                    if e.optional_chain == OptionalChainStart {
                        self.print("?.");
                    } else {
                        self.print(".");
                    }
                    if self.options.line_limit > 0 {
                        self.print_newline_past_line_limit();
                    }
                    self.add_source_mapping(e.name_loc);
                    self.print_identifier(e.name);
                } else {
                    if e.optional_chain == OptionalChainStart {
                        self.print("?.");
                    }
                    self.print("[");
                    self.add_source_mapping(e.name_loc);
                    self.print_quoted_utf8(e.name, PRINT_QUOTED_ALLOW_BACKTICK);
                    self.print("]");
                }
                if wrap {
                    self.print(")");
                }
            }
            E::EIndex(e) => {
                let mut wrap = false;
                if e.optional_chain == OptionalChainNone {
                    flags |= HAS_NON_OPTIONAL_CHAIN_PARENT;

                    // Inline cross-module TypeScript enum references here
                    if let E::EString(index) = &e.index.data {
                        if let Some((value, name)) = self.try_to_get_imported_enum_value_utf16(&e.target, index.value) {
                            if let Some(s) = value.string {
                                self.print_quoted_utf16(s, PRINT_QUOTED_ALLOW_BACKTICK);
                            } else {
                                self.print_number(value.number, level);
                            }
                            if !self.options.minify_whitespace
                                && !self.options.minify_identifiers
                                && !name.windows(2).any(|pair| pair == b"*/")
                            {
                                self.print(" /* ");
                                self.print(name);
                                self.print(" */");
                            }
                            return;
                        }
                    }
                } else {
                    if flags.has(IS_NEW_TARGET | HAS_NON_OPTIONAL_CHAIN_PARENT) {
                        self.print("(");
                        wrap = true;
                    }
                    flags &= !(IS_NEW_TARGET | HAS_NON_OPTIONAL_CHAIN_PARENT);
                }
                self.print_expr(
                    &e.target,
                    LPostfix,
                    (flags & (IS_NEW_TARGET | HAS_NON_OPTIONAL_CHAIN_PARENT)) | IS_PROPERTY_ACCESS_TARGET,
                );
                if e.optional_chain == OptionalChainStart {
                    self.print("?.");
                }

                // Note: Go defers the closing parenthesis, including in the early returns.
                'index: {
                    match &e.index.data {
                        E::EPrivateIdentifier(index) => {
                            if e.optional_chain != OptionalChainStart {
                                self.print(".");
                            }
                            let name = self.renamer.name_for_symbol(index.r#ref);
                            self.add_source_mapping_for_name(e.index.loc, name, index.r#ref);
                            self.print_identifier(name);
                            break 'index;
                        }
                        E::ENameOfSymbol(index) => {
                            let name = self.mangled_prop_name(index.r#ref);
                            if self.can_print_identifier(name) {
                                if e.optional_chain != OptionalChainStart {
                                    self.print(".");
                                }
                                self.add_source_mapping_for_name(e.index.loc, name, index.r#ref);
                                self.print_identifier(name);
                                break 'index;
                            }
                        }
                        E::EInlinedEnum(index) if self.options.minify_syntax => {
                            if let E::EString(s) = &index.value.data {
                                if self.can_print_identifier_utf16(s.value) {
                                    if e.optional_chain != OptionalChainStart {
                                        self.print(".");
                                    }
                                    self.add_source_mapping(index.value.loc);
                                    self.print_identifier_utf16(s.value);
                                    break 'index;
                                }
                            }
                        }
                        E::EDot(index) if self.options.minify_syntax => {
                            if let Some(s) =
                                self.try_to_get_imported_enum_value(&index.target, index.name).and_then(|v| v.string)
                            {
                                if self.can_print_identifier_utf16(s) {
                                    if e.optional_chain != OptionalChainStart {
                                        self.print(".");
                                    }
                                    self.add_source_mapping(e.index.loc);
                                    self.print_identifier_utf16(s);
                                    break 'index;
                                }
                            }
                        }
                        _ => {}
                    }

                    let is_multi_line = self.will_print_expr_comments_at_loc(e.index.loc)
                        || self.will_print_expr_comments_at_loc(e.close_bracket_loc);
                    self.print("[");
                    if is_multi_line {
                        self.print_newline();
                        self.options.indent += 1;
                        self.print_indent();
                    }
                    self.print_expr(&e.index, LLowest, Default::default());
                    if is_multi_line {
                        self.print_newline();
                        self.print_expr_comments_after_close_token_at_loc(e.close_bracket_loc);
                        self.options.indent -= 1;
                        self.print_indent();
                    }
                    if e.close_bracket_loc.start > expr.loc.start {
                        self.add_source_mapping(e.close_bracket_loc);
                    }
                    self.print("]");
                }
                if wrap {
                    self.print(")");
                }
            }
            E::EIf(e) => {
                let wrap = level >= LConditional;
                if wrap {
                    self.print("(");
                    flags &= !FORBID_IN;
                }
                self.print_expr(&e.test, LConditional, (flags & FORBID_IN) | PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST);
                self.print_space();
                self.print("?");
                if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                    self.print_space();
                }
                self.print_expr_without_leading_newline(&e.yes, LYield, Default::default());
                self.print_space();
                self.print(":");
                if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                    self.print_space();
                }
                self.print_expr_without_leading_newline(&e.no, LYield, flags & FORBID_IN);
                if wrap {
                    self.print(")");
                }
            }
            E::EArrow(e) => {
                let wrap = e.is_parenthesized || level >= LAssign;
                if wrap {
                    self.print("(");
                }
                if !self.options.minify_whitespace && e.has_no_side_effects_comment {
                    self.print("/* @__NO_SIDE_EFFECTS__ */ ");
                }
                if e.is_async {
                    self.add_source_mapping(expr.loc);
                    self.print_space_before_identifier();
                    self.print("async");
                    self.print_space();
                }
                self.print_fn_args(
                    &e.args,
                    FnArgsOpts {
                        open_paren_loc: expr.loc,
                        add_mapping_for_open_paren_loc: !e.is_async,
                        has_rest_arg: e.has_rest_arg,
                        is_arrow: true,
                    },
                );
                self.print_space();
                self.print("=>");
                self.print_space();

                let mut was_printed = false;
                if e.body.block.stmts.len() == 1 && e.prefer_expr {
                    if let S::SReturn(s) = &e.body.block.stmts[0].data {
                        if let Some(value) = &s.value_or_nil {
                            let mut nested_flags = PrintExprFlags::default();
                            if flags.has(FORBID_IN) && !wrap {
                                nested_flags |= FORBID_IN;
                            }
                            self.arrow_expr_start = self.js.len() as isize;
                            self.print_expr_without_leading_newline(value, LComma, nested_flags);
                            was_printed = true;
                        }
                    }
                }
                if !was_printed {
                    self.print_block(e.body.loc, &e.body.block);
                }
                if wrap {
                    self.print(")");
                }
            }
            E::EFunction(e) => {
                let n = self.js.len() as isize;
                let wrap = e.is_parenthesized
                    || self.stmt_start == n
                    || self.export_default_start == n
                    || (flags.has(IS_PROPERTY_ACCESS_TARGET)
                        && self.options.unsupported_features.has(compat::FUNCTION_OR_CLASS_PROPERTY_ACCESS));
                if wrap {
                    self.print("(");
                }
                if !self.options.minify_whitespace && e.r#fn.has_no_side_effects_comment {
                    self.print("/* @__NO_SIDE_EFFECTS__ */ ");
                }
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                if e.r#fn.is_async {
                    self.print("async ");
                }
                self.print("function");
                if e.r#fn.is_generator {
                    self.print("*");
                    self.print_space();
                }
                if let Some(id) = &e.r#fn.name {
                    self.print_space_before_identifier();
                    let name = self.renamer.name_for_symbol(id.r#ref);
                    self.add_source_mapping_for_name(id.loc, name, id.r#ref);
                    self.print_identifier(name);
                }
                self.print_fn(&e.r#fn);
                if wrap {
                    self.print(")");
                }
            }
            E::EClass(e) => {
                let n = self.js.len() as isize;
                let wrap = self.stmt_start == n
                    || self.export_default_start == n
                    || (flags.has(IS_PROPERTY_ACCESS_TARGET)
                        && self.options.unsupported_features.has(compat::FUNCTION_OR_CLASS_PROPERTY_ACCESS));
                if wrap {
                    self.print("(");
                }
                self.print_decorators(&e.class.decorators, PrintSpaceAfterDecorator);
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("class");
                if let Some(id) = &e.class.name {
                    self.print(" ");
                    let name = self.renamer.name_for_symbol(id.r#ref);
                    self.add_source_mapping_for_name(id.loc, name, id.r#ref);
                    self.print_identifier(name);
                }
                self.print_class(&e.class);
                if wrap {
                    self.print(")");
                }
            }
            E::EArray(e) => {
                let is_multi_line = (!e.items.is_empty() && !e.is_single_line)
                    || self.will_print_expr_comments_for_any_of(&e.items)
                    || self.will_print_expr_comments_at_loc(e.close_bracket_loc);
                self.add_source_mapping(expr.loc);
                self.print("[");
                if !e.items.is_empty() || is_multi_line {
                    if is_multi_line {
                        self.options.indent += 1;
                    }
                    for (i, item) in e.items.iter().enumerate() {
                        if i != 0 {
                            self.print(",");
                        }
                        if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                            if is_multi_line {
                                self.print_newline();
                                self.print_indent();
                            } else if i != 0 {
                                self.print_space();
                            }
                        }
                        self.print_expr(item, LComma, Default::default());

                        // Make sure there's a comma after trailing missing items
                        if matches!(item.data, E::EMissing(_)) && i == e.items.len() - 1 {
                            self.print(",");
                        }
                    }
                    if is_multi_line {
                        self.print_newline();
                        self.print_expr_comments_after_close_token_at_loc(e.close_bracket_loc);
                        self.options.indent -= 1;
                        self.print_indent();
                    }
                }
                if e.close_bracket_loc.start > expr.loc.start {
                    self.add_source_mapping(e.close_bracket_loc);
                }
                self.print("]");
            }
            E::EObject(e) => {
                let mut is_multi_line = (!e.properties.is_empty() && !e.is_single_line)
                    || self.will_print_expr_comments_at_loc(e.close_brace_loc);
                if !self.options.minify_whitespace && !is_multi_line {
                    for property in &e.properties {
                        if self.will_print_expr_comments_at_loc(property.loc) {
                            is_multi_line = true;
                            break;
                        }
                    }
                }
                let n = self.js.len() as isize;
                let wrap = self.stmt_start == n || self.arrow_expr_start == n;
                if wrap {
                    self.print("(");
                }
                self.add_source_mapping(expr.loc);
                self.print("{");
                if !e.properties.is_empty() || is_multi_line {
                    if is_multi_line {
                        self.options.indent += 1;
                    }
                    for (i, item) in e.properties.iter().enumerate() {
                        if i != 0 {
                            self.print(",");
                        }
                        if self.options.line_limit <= 0 || !self.print_newline_past_line_limit() {
                            if is_multi_line {
                                self.print_newline();
                                self.print_indent();
                            } else {
                                self.print_space();
                            }
                        }
                        self.print_property(item);
                    }
                    if is_multi_line {
                        self.print_newline();
                        self.print_expr_comments_after_close_token_at_loc(e.close_brace_loc);
                        self.options.indent -= 1;
                        self.print_indent();
                    } else if !e.properties.is_empty() {
                        self.print_space();
                    }
                }
                if e.close_brace_loc.start > expr.loc.start {
                    self.add_source_mapping(e.close_brace_loc);
                }
                self.print("}");
                if wrap {
                    self.print(")");
                }
            }
            E::EBoolean(e) => {
                self.add_source_mapping(expr.loc);
                if self.options.minify_syntax {
                    if level >= LPrefix {
                        self.print(if e.value { "(!0)" } else { "(!1)" });
                    } else {
                        self.print(if e.value { "!0" } else { "!1" });
                    }
                } else {
                    self.print_space_before_identifier();
                    self.print(if e.value { "true" } else { "false" });
                }
            }
            E::EString(e) => {
                let mut flags = PrintQuotedFlags::default();
                if e.contains_unique_key {
                    flags = PRINT_QUOTED_NO_WRAP;
                }
                self.add_source_mapping(expr.loc);
                if !self.options.minify_whitespace && e.has_property_key_comment {
                    self.print("/* @__KEY__ */ ");
                }

                // If this was originally a template literal, print it as one as long as we're not minifying
                if e.prefer_template
                    && !self.options.minify_syntax
                    && !self.options.unsupported_features.has(compat::TEMPLATE_LITERAL)
                {
                    self.print("`");
                    self.print_unquoted_utf16(e.value, b'`', flags);
                    self.print("`");
                    return;
                }
                self.print_quoted_utf16(e.value, flags | PRINT_QUOTED_ALLOW_BACKTICK);
            }
            E::ETemplate(e) => {
                if e.tag_or_nil.is_none() && (self.options.minify_syntax || self.was_lazy_export) {
                    // Inline enums and mangled properties when minifying
                    let mut replaced = None;
                    for (i, part) in e.parts.iter().enumerate() {
                        let inlined_value = match &part.value.data {
                            E::ENameOfSymbol(e2) => Some(E::EString(self.alloc.new_box(EString {
                                value: self.alloc.slice(&helpers::string_to_utf16(self.mangled_prop_name(e2.r#ref))),
                                has_property_key_comment: e2.has_property_key_comment,
                                ..Default::default()
                            }))),
                            E::EDot(e2) => self.try_to_get_imported_enum_value(&e2.target, e2.name).map(|value| {
                                if let Some(s) = value.string {
                                    E::EString(self.alloc.new_box(EString { value: s, ..Default::default() }))
                                } else {
                                    E::ENumber(ENumber { value: value.number })
                                }
                            }),
                            _ => None,
                        };
                        if let Some(inlined_value) = inlined_value {
                            // Note: Copy on the first change only. The helper takes ownership of
                            // the entire template, including the parts that stay unchanged.
                            let copy =
                                replaced.get_or_insert_with(|| self.alloc.new_box(e.clone_into_arena(self.alloc)));
                            copy.parts[i].value.data = inlined_value;
                        }
                    }
                    if let Some(copy) = replaced {
                        let inlined = inline_primitives_into_template(self.alloc, Loc::default(), copy);
                        match &inlined.data {
                            E::EString(e2) => {
                                self.print_quoted_utf16(e2.value, PRINT_QUOTED_ALLOW_BACKTICK);
                                return;
                            }
                            E::ETemplate(e2) => return self.print_template_after_inlining(expr.loc, e2, flags),
                            _ => {}
                        }
                    }
                }
                self.print_template_after_inlining(expr.loc, e, flags);
            }
            E::ERegExp(e) => {
                let buffer = &self.js;
                let n = buffer.len();

                // Avoid forming a single-line comment or "</script" sequence
                if !self.options.unsupported_features.has(compat::INLINE_SCRIPT) && n > 0 {
                    let last = buffer[n - 1];
                    if last == b'/'
                        || (last == b'<' && e.value.len() >= 7 && e.value[..7].eq_ignore_ascii_case(b"/script"))
                    {
                        self.print(" ");
                    }
                }
                self.add_source_mapping(expr.loc);
                self.print(e.value);

                // Need a space before the next identifier to avoid it turning into flags
                self.prev_reg_exp_end = self.js.len() as isize;
            }
            E::EInlinedEnum(e) => {
                self.print_expr(&e.value, level, flags);
                if !self.options.minify_whitespace && !self.options.minify_identifiers {
                    self.print(" /* ");
                    self.print(e.comment);
                    self.print(" */");
                }
            }
            E::EBigInt(e) => {
                if !self.options.unsupported_features.has(compat::BIGINT) {
                    self.print_space_before_identifier();
                    self.add_source_mapping(expr.loc);
                    self.print(e.value);
                    self.print("n");
                    return;
                }

                let mut wrap = level >= LNew || flags.has(IS_NEW_TARGET);
                let has_pure_comment = !self.options.minify_whitespace;
                if has_pure_comment && level >= LPostfix {
                    wrap = true;
                }
                if wrap {
                    self.print("(");
                }
                if has_pure_comment {
                    let saved = self.save_expr_start_flags();
                    self.add_source_mapping(expr.loc);
                    self.print("/* @__PURE__ */ ");
                    self.restore_expr_start_flags(saved);
                }

                let mut value = e.value;
                let mut use_quotes = true;
                let decimal;

                // When minifying, try to convert to a shorter form
                if self.options.minify_syntax {
                    decimal = big_int_decimal(value);

                    // Print without quotes if it can be converted exactly without pulling
                    // Rust's full `core::num::flt2dec` Dragon/Grisu formatter into WASM.
                    if decimal.parse::<f64>().is_ok_and(|num| exact_f64_int_matches_decimal(num, &decimal)) {
                        use_quotes = false;
                    }

                    // Print the converted form if it's shorter (long hex strings may not be shorter)
                    if decimal.len() < value.len() {
                        value = &decimal;
                    }
                }
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                if use_quotes {
                    self.print("BigInt(\"");
                } else {
                    self.print("BigInt(");
                }
                self.print(value);
                if use_quotes {
                    self.print("\")");
                } else {
                    self.print(")");
                }
                if wrap {
                    self.print(")");
                }
            }
            E::ENumber(e) => {
                self.add_source_mapping(expr.loc);
                self.print_number(e.value, level);
            }
            E::EIdentifier(e) => {
                let name = self.renamer.name_for_symbol(e.r#ref);
                let wrap = self.js.len() as isize == self.for_of_init_start
                    && (name == b"let"
                        || (flags.has(IS_FOLLOWED_BY_OF) && !flags.has(IS_INSIDE_FOR_AWAIT) && name == b"async"));
                if wrap {
                    self.print("(");
                }
                self.print_space_before_identifier();
                self.add_source_mapping_for_name(expr.loc, name, e.r#ref);
                self.print_identifier(name);
                if wrap {
                    self.print(")");
                }
            }
            E::EImportIdentifier(e) => {
                // Potentially use a property access instead of an identifier
                let r = follow_symbols(self.symbols, e.r#ref);
                let symbol = self.symbols.get(r);
                if symbol.import_item_status == ast::ImportItemMissing {
                    self.print_undefined(expr.loc, level);
                } else if let Some(namespace_alias) = &symbol.namespace_alias {
                    let wrap =
                        self.call_target == Some(std::ptr::from_ref(&expr.data).cast()) && e.was_originally_identifier;
                    if wrap {
                        self.print("(0,");
                        self.print_space();
                    }
                    self.print_space_before_identifier();
                    self.add_source_mapping(expr.loc);
                    self.print_identifier(self.renamer.name_for_symbol(namespace_alias.namespace_ref));
                    let alias = namespace_alias.alias;
                    if !e.prefer_quoted_key && self.can_print_identifier(alias) {
                        self.print(".");
                        self.add_source_mapping_for_name(expr.loc, alias, r);
                        self.print_identifier(alias);
                    } else {
                        self.print("[");
                        self.add_source_mapping_for_name(expr.loc, alias, r);
                        self.print_quoted_utf8(alias, PRINT_QUOTED_ALLOW_BACKTICK);
                        self.print("]");
                    }
                    if wrap {
                        self.print(")");
                    }
                } else if let Some(&value) = self.options.const_values.get(&r).filter(|v| v.kind != ConstValueNone) {
                    // Handle inlined constants
                    self.print_expr(&const_value_to_expr(self.alloc, expr.loc, value), level, flags);
                } else {
                    self.print_space_before_identifier();
                    let name = self.renamer.name_for_symbol(r);
                    self.add_source_mapping_for_name(expr.loc, name, r);
                    self.print_identifier(name);
                }
            }
            E::EAwait(e) => {
                let wrap = level >= LPrefix;
                if wrap {
                    self.print("(");
                }
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("await");
                self.print_space();
                self.print_expr(&e.value, LExponentiation, Default::default());
                if wrap {
                    self.print(")");
                }
            }
            E::EYield(e) => {
                let wrap = level >= LAssign;
                if wrap {
                    self.print("(");
                }
                self.print_space_before_identifier();
                self.add_source_mapping(expr.loc);
                self.print("yield");
                if let Some(value) = &e.value_or_nil {
                    if e.is_star {
                        self.print("*");
                    }
                    self.print_space();
                    self.print_expr_without_leading_newline(value, LYield, Default::default());
                }
                if wrap {
                    self.print(")");
                }
            }
            E::EUnary(e) => {
                let entry = e.op.entry();
                let wrap = level >= entry.level;
                if wrap {
                    self.print("(");
                }
                if !e.op.is_prefix() {
                    self.print_expr(&e.value, LPrefix, PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST);
                }
                if entry.is_keyword {
                    self.print_space_before_identifier();
                    if e.op.is_prefix() {
                        self.add_source_mapping(expr.loc);
                    }
                    self.print(entry.text);
                    self.print_space();
                } else {
                    self.print_space_before_operator(e.op);
                    if e.op.is_prefix() {
                        self.add_source_mapping(expr.loc);
                    }
                    self.print(entry.text);
                    self.prev_op = e.op;
                    self.prev_op_end = self.js.len() as isize;
                }
                if e.op.is_prefix() {
                    let mut value_flags = PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST;
                    if e.op == UnOpDelete {
                        value_flags |= IS_DELETE_TARGET;
                    }

                    // Never turn "typeof (0, x)" into "typeof x" or "delete (0, x)" into "delete x"
                    if (e.op == UnOpTypeof
                        && !e.was_originally_typeof_identifier
                        && self.is_unbound_identifier(&e.value))
                        || (e.op == UnOpDelete
                            && !e.was_originally_delete_of_identifier_or_property_access
                            && self.is_identifier_or_numeric_constant_or_property_access(&e.value))
                    {
                        self.print("(0,");
                        self.print_space();
                        self.print_expr(&e.value, LExponentiation, value_flags);
                        self.print(")");
                    } else {
                        self.print_expr(&e.value, LExponentiation, value_flags);
                    }
                }
                if wrap {
                    self.print(")");
                }
            }
            E::EBinary(e) => {
                // The handling of binary expressions is convoluted because we're using
                // iteration on the heap instead of recursion on the call stack to avoid
                // stack overflow for deeply-nested ASTs. See the comments for the similar
                // code in the JavaScript parser for details.
                let mut v = BinaryExprVisitor::new(e, level, flags);

                // Use a single stack to reduce allocation overhead
                // Note: The stack is local to this traversal so that its references
                // can point into short-lived expressions built during printing.
                let mut stack = Vec::new();
                loop {
                    // Check whether this node is a special case, and stop if it is
                    if !v.check_and_prepare(self) {
                        break;
                    }
                    let left = &v.e.left;
                    // Stop iterating if iteration doesn't apply to the left node
                    let E::EBinary(left_binary) = &left.data else {
                        self.print_expr(left, v.left_level, v.left_flags);
                        v.visit_right_and_finish(self);
                        break;
                    };

                    // Manually run the code at the start of "printExpr"
                    self.print_expr_comments_at_loc(left.loc);

                    // Only allocate heap memory on the stack for nested binary expressions
                    let next = BinaryExprVisitor::new(left_binary, v.left_level, v.left_flags);
                    stack.push(v);
                    v = next;
                }

                // Process all binary operations from the deepest-visited node back toward
                // our original top-level binary operation
                while let Some(v) = stack.pop() {
                    v.visit_right_and_finish(self);
                }
            }
            E::EPrivateIdentifier(_) | E::EJSXText(_) => panic!("Unexpected expression of type {:?}", expr.data),
        }
    }
    // Note: Dispatch on the scratch expression before borrowing the original.
    fn print_guarded_expr<'tree: 'a>(&mut self, expr: &Expr<'tree>, level: L, flags: PrintExprFlags) {
        if let Some(guarded) = self.guard_against_behavior_change_due_to_substitution(expr, flags) {
            self.print_expr(&guarded, level, flags);
        } else {
            self.print_expr(expr, level, flags);
        }
    }

    // Note: The rewritten template is allocated in the scratch arena and can
    // have a shorter lifetime than the input template.
    fn print_template_after_inlining<'tree: 'a>(&mut self, loc: Loc, e: &ETemplate<'tree>, flags: PrintExprFlags) {
        // Convert no-substitution template literals into strings if it's smaller
        if e.tag_or_nil.is_none() && (self.options.minify_syntax || self.was_lazy_export) && e.parts.is_empty() {
            self.add_source_mapping(loc);
            self.print_quoted_utf16(e.head_cooked, PRINT_QUOTED_ALLOW_BACKTICK);
            return;
        }
        if let Some(tag) = &e.tag_or_nil {
            let tag_is_property_access = matches!(tag.data, E::EDot(_) | E::EIndex(_));
            if !e.tag_was_originally_property_access && tag_is_property_access {
                // Prevent "x``" from becoming "y.z``"
                self.print("(0,");
                self.print_space();
                self.print_expr(tag, LLowest, IS_CALL_TARGET_OR_TEMPLATE_TAG);
                self.print(")");
            } else if is_optional_chain(tag) {
                // Optional chains are forbidden in template tags
                self.print("(");
                self.print_expr(tag, LLowest, IS_CALL_TARGET_OR_TEMPLATE_TAG);
                self.print(")");
            } else {
                self.print_expr(tag, LPostfix, IS_CALL_TARGET_OR_TEMPLATE_TAG | (flags & IS_NEW_TARGET));
            }
        } else {
            self.add_source_mapping(loc);
        }
        self.print("`");
        if e.tag_or_nil.is_some() {
            self.print(e.head_raw);
        } else {
            self.print_unquoted_utf16(e.head_cooked, b'`', Default::default());
        }
        for part in &e.parts {
            self.print("${");
            self.print_expr(&part.value, LLowest, Default::default());
            self.add_source_mapping(part.tail_loc);
            self.print("}");
            if e.tag_or_nil.is_some() {
                self.print(part.tail_raw);
            } else {
                self.print_unquoted_utf16(part.tail_cooked, b'`', Default::default());
            }
        }
        self.print("`");
    }
}

// The handling of binary expressions is convoluted because we're using
// iteration on the heap instead of recursion on the call stack to avoid
// stack overflow for deeply-nested ASTs. See the comments for the similar
// code in the JavaScript parser for details.
struct BinaryExprVisitor<'b, 'tree> {
    // Inputs
    e: &'b EBinary<'tree>,
    level: L,
    flags: PrintExprFlags,

    // Input for visiting the left child
    left_level: L,
    left_flags: PrintExprFlags,

    // "Local variables" passed from "checkAndPrepare" to "visitRightAndFinish"
    entry: &'static OpTableEntry,
    wrap: bool,
    right_level: L,
}

impl<'b, 'tree> BinaryExprVisitor<'b, 'tree> {
    fn new(e: &'b EBinary<'tree>, level: L, flags: PrintExprFlags) -> Self {
        Self {
            e,
            level,
            flags,
            left_level: LLowest,
            left_flags: PrintExprFlags::default(),
            entry: e.op.entry(),
            wrap: false,
            right_level: LLowest,
        }
    }

    fn check_and_prepare<'a>(&mut self, p: &mut Printer<'a>) -> bool
    where
        'tree: 'a,
    {
        let e = self.e;

        // If this is a comma operator then either the result is unused (and we
        // should have already simplified unused expressions), or the result is used
        // (and we can still simplify unused expressions inside the left operand)
        if e.op == BinOpComma {
            if !self.flags.has(DID_ALREADY_SIMPLIFY_UNUSED_EXPRS) {
                let left = p.simplify_unused_expr(&e.left);
                let mut right = None;
                if self.flags.has(EXPR_RESULT_IS_UNUSED) {
                    right = p.simplify_unused_expr(&e.right);
                }
                if left.is_some() || right.is_some() {
                    // Note: Keep the original subtree intact when joining unchanged operands.
                    let left = left.unwrap_or_else(|| Some(e.left.clone_into_arena(p.alloc)));
                    let right = right.unwrap_or_else(|| Some(e.right.clone_into_arena(p.alloc)));
                    let joined = join_with_comma(p.alloc, left, right).expect("missing comma result");
                    let guarded = p.guard_against_behavior_change_due_to_substitution(&joined, self.flags);
                    // Pass a flag so we don't needlessly re-simplify the same expression
                    p.print_expr(
                        guarded.as_ref().unwrap_or(&joined),
                        self.level,
                        self.flags | DID_ALREADY_SIMPLIFY_UNUSED_EXPRS,
                    );
                    return false;
                }
            } else {
                // Pass a flag so we don't needlessly re-simplify the same expression
                self.flags |= DID_ALREADY_SIMPLIFY_UNUSED_EXPRS;
            }
        }

        self.wrap = self.level >= self.entry.level || (e.op == BinOpIn && self.flags.has(FORBID_IN));

        // Destructuring assignments must be parenthesized
        let n = p.js.len() as isize;
        if (p.stmt_start == n || p.arrow_expr_start == n) && matches!(e.left.data, E::EObject(_)) {
            self.wrap = true;
        }

        if self.wrap {
            p.print("(");
            self.flags &= !FORBID_IN;
        }

        self.left_level = previous_level(self.entry.level);
        self.right_level = self.left_level;
        if e.op.is_right_associative() {
            self.left_level = self.entry.level;
        }
        if e.op.is_left_associative() {
            self.right_level = self.entry.level;
        }

        match e.op {
            BinOpNullishCoalescing => {
                // "??" can't directly contain "||" or "&&" without being wrapped in parentheses
                if matches!(&e.left.data, E::EBinary(left) if matches!(left.op, BinOpLogicalOr | BinOpLogicalAnd)) {
                    self.left_level = LPrefix;
                }
                if matches!(&e.right.data, E::EBinary(right) if matches!(right.op, BinOpLogicalOr | BinOpLogicalAnd)) {
                    self.right_level = LPrefix;
                }
            }
            BinOpPow => {
                // "**" can't contain certain unary expressions
                match &e.left.data {
                    E::EUnary(left) if left.op.unary_assign_target() == AssignTargetNone => self.left_level = LCall,
                    E::EAwait(_) => self.left_level = LCall,
                    // Undefined is printed as "void 0"
                    E::EUndefined(_) => self.left_level = LCall,
                    // Negative numbers are printed using a unary operator
                    E::ENumber(_) => self.left_level = LCall,
                    // When minifying, booleans are printed as "!0" and "!1"
                    E::EBoolean(_) if p.options.minify_syntax => self.left_level = LCall,
                    _ => {}
                }
            }
            _ => {}
        }

        // Special-case "#foo in bar"
        if let E::EPrivateIdentifier(private) = &e.left.data {
            if e.op == BinOpIn {
                let name = p.renamer.name_for_symbol(private.r#ref);
                p.add_source_mapping_for_name(e.left.loc, name, private.r#ref);
                p.print_identifier(name);
                self.visit_right_and_finish(p);
                return false;
            }
        }

        if e.op == BinOpComma {
            // The result of the left operand of the comma operator is unused
            self.left_flags = (self.flags & FORBID_IN) | EXPR_RESULT_IS_UNUSED | PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST;
        } else {
            self.left_flags = (self.flags & FORBID_IN) | PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST;
        }
        true
    }

    fn visit_right_and_finish<'a>(&self, p: &mut Printer<'a>)
    where
        'tree: 'a,
    {
        let e = self.e;
        if e.op != BinOpComma {
            p.print_space();
        }
        if self.entry.is_keyword {
            p.print_space_before_identifier();
            p.print(self.entry.text);
        } else {
            p.print_space_before_operator(e.op);
            p.print(self.entry.text);
            p.prev_op = e.op;
            p.prev_op_end = p.js.len() as isize;
        }

        if p.options.line_limit <= 0 || !p.print_newline_past_line_limit() {
            p.print_space();
        }
        if e.op == BinOpComma {
            // The result of the right operand of the comma operator is unused if the caller doesn't use it
            p.print_expr(
                &e.right,
                self.right_level,
                (self.flags & (FORBID_IN | EXPR_RESULT_IS_UNUSED)) | PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST,
            );
        } else {
            p.print_expr(&e.right, self.right_level, (self.flags & FORBID_IN) | PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST);
        }
        if self.wrap {
            p.print(")");
        }
    }
}

impl Printer<'_> {
    pub(super) fn is_unbound_eval_identifier(&self, value: &Expr) -> bool {
        if let E::EIdentifier(id) = &value.data {
            // Using the original name here is ok since unbound symbols are not renamed
            let symbol = self.symbols.get(follow_symbols(self.symbols, id.r#ref));
            return symbol.kind == ast::SymbolUnbound && symbol.original_name == b"eval";
        }
        false
    }
}

// Note: Rust can't subtract one from an enum. These are the levels immediately
// below each of the binary operator levels in js_ast::L.
fn previous_level(level: L) -> L {
    match level {
        LComma => LLowest,
        LAssign => LYield,
        LNullishCoalescing => LConditional,
        LLogicalOr => LNullishCoalescing,
        LLogicalAnd => LLogicalOr,
        LBitwiseOr => LLogicalAnd,
        LBitwiseXor => LBitwiseOr,
        LBitwiseAnd => LBitwiseXor,
        LEquals => LBitwiseAnd,
        LCompare => LEquals,
        LShift => LCompare,
        LAdd => LShift,
        LMultiply => LAdd,
        LExponentiation => LMultiply,
        _ => unreachable!("unexpected binary operator level {level:?}"),
    }
}

// Note: Replace fmt.Sscan into math/big.Int followed by Int.String. The lexer
// has already removed separators and validated the non-negative literal. Store
// groups of nine decimal digits, least significant first, for unbounded values.
fn big_int_decimal(value: &str) -> String {
    use std::fmt::Write;
    let radix = match value.as_bytes() {
        [b'0', b'x' | b'X', ..] => 16,
        [b'0', b'o' | b'O', ..] => 8,
        [b'0', b'b' | b'B', ..] => 2,
        _ => return value.to_owned(),
    };
    const BASE: u64 = 1_000_000_000;
    let mut limbs = vec![0_u64];
    for b in value[2..].bytes() {
        let mut carry = (b as char).to_digit(radix).unwrap() as u64;
        for limb in &mut limbs {
            let n = (*limb * radix as u64) + carry;
            *limb = n % BASE;
            carry = n / BASE;
        }
        if carry != 0 {
            limbs.push(carry);
        }
    }
    let mut decimal = limbs.pop().unwrap().to_string();
    for limb in limbs.iter().rev() {
        write!(decimal, "{limb:09}").unwrap();
    }
    decimal
}

/// Returns true iff `num` is finite and `format!("{num:.0}") == decimal` for a
/// canonical non-negative (or optional `'-'`) decimal integer string.
fn exact_f64_int_matches_decimal(num: f64, decimal: &str) -> bool {
    if !num.is_finite() {
        return false;
    }
    let (neg, digits) = match decimal.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, decimal),
    };
    if num == 0.0 {
        return !neg && digits == "0" && !num.is_sign_negative();
    }
    if num.is_sign_negative() != neg {
        return false;
    }
    let bits = num.abs().to_bits();
    let exp = ((bits >> 52) & 0x7FF) as i32 - 1023;
    if exp < 0 {
        return false;
    }
    let mant = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
    if exp <= 52 {
        let frac_bits = 52 - exp as u32;
        if frac_bits > 0 && (mant & ((1u64 << frac_bits) - 1)) != 0 {
            return false;
        }
        let int_val = mant >> frac_bits;
        return digits.parse::<u64>().ok() == Some(int_val);
    }
    // Exact integer value is `mant * 2^(exp - 52)` in base 10^9.
    const BASE: u64 = 1_000_000_000;
    let mut limbs = vec![(mant % BASE) as u32];
    let hi = mant / BASE;
    if hi > 0 {
        limbs.push(hi as u32);
    }
    let mut shift = (exp - 52) as u32;
    while shift > 0 {
        let step = shift.min(29);
        let mult = 1u64 << step;
        let mut carry = 0u64;
        for limb in &mut limbs {
            let v = (*limb as u64) * mult + carry;
            *limb = (v % BASE) as u32;
            carry = v / BASE;
        }
        while carry > 0 {
            limbs.push((carry % BASE) as u32);
            carry /= BASE;
        }
        shift -= step;
    }
    use std::fmt::Write;
    let mut formatted = limbs.pop().unwrap().to_string();
    for limb in limbs.iter().rev() {
        write!(formatted, "{limb:09}").unwrap();
    }
    formatted == digits
}
