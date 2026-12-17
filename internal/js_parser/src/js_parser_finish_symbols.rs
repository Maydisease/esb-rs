//! Import patterns, symbol uses and identifier substitution, js_parser.go:16598–17198.
use super::seam_visit_expr::IdentifierOpts;
use super::*;
use arena::CloneIn;
use helpers::GlobWildcard::*;
use js_ast::*;

pub(super) fn remap_expr_locs_in_json(expr: &mut Expr<'_>, table: &[logger::StringInJSTableEntry]) {
    expr.loc = logger::remap_string_in_js_loc(table, expr.loc);
    match &mut expr.data {
        E::EArray(e) => {
            e.close_bracket_loc = logger::remap_string_in_js_loc(table, e.close_bracket_loc);
            for item in &mut e.items {
                remap_expr_locs_in_json(item, table);
            }
        }
        E::EObject(e) => {
            e.close_brace_loc = logger::remap_string_in_js_loc(table, e.close_brace_loc);
            for prop in &mut e.properties {
                remap_expr_locs_in_json(&mut prop.key, table);
                if let Some(value) = &mut prop.value_or_nil {
                    remap_expr_locs_in_json(value, table);
                }
            }
        }
        _ => {}
    }
}

impl<'a> Parser<'a> {
    pub(super) fn handle_glob_pattern(
        &mut self,
        expr: &Expr<'a>,
        kind: ast::ImportKind,
        phase: ast::ImportPhase,
        prefix: &str,
        assert_or_with: Option<Arc<ast::ImportAssertOrWith>>,
    ) -> Option<Expr<'a>> {
        let (pattern, approximate_range) = self.glob_pattern_from_expr(expr)?;
        let mut last = helpers::GlobPart::default();
        let mut parts = Vec::new();

        for part in pattern {
            if part.is_wildcard {
                if last.wildcard == GlobNone {
                    if !last.prefix.ends_with('/') {
                        // "`a${b}c`" => "a*c"
                        last.wildcard = GlobAllExceptSlash;
                    } else {
                        // "`a/${b}c`" => "a/**/*c"
                        last.wildcard = GlobAllIncludingSlash;
                        parts.push(last);
                        last = helpers::GlobPart { prefix: "/".into(), wildcard: GlobAllExceptSlash };
                    }
                }
            } else if !part.text.is_empty() {
                if last.wildcard != GlobNone {
                    parts.push(std::mem::take(&mut last));
                }
                // Note: helpers::GlobPart.prefix is a String. A lone surrogate in
                // a glob prefix cannot be represented by the shared helper yet.
                last.prefix.push_str(&go_std::utf8::to_string_like_go(&part.text));
            }
        }
        parts.push(last);

        // Don't handle this if it's a string constant
        if parts.len() == 1 && parts[0].wildcard == GlobNone {
            return None;
        }

        // We currently only support relative globs
        if !parts[0].prefix.starts_with("./") && !parts[0].prefix.starts_with("../") {
            return None;
        }

        let mut r = ast::INVALID_REF;

        // Don't generate duplicate glob imports
        'outer: for glob_pattern in &self.glob_pattern_imports {
            // Check the kind and phase
            if glob_pattern.kind != kind || glob_pattern.phase != phase {
                continue;
            }

            // Check the parts
            if glob_pattern.parts != parts {
                continue;
            }

            // Check the import assertions/attributes
            match (assert_or_with.as_deref(), glob_pattern.assert_or_with.as_ref()) {
                (None, None) => {}
                (Some(a), Some(b)) => {
                    if a.keyword != b.keyword || a.entries.len() != b.entries.len() {
                        continue;
                    }
                    for (ai, bi) in a.entries.iter().zip(&b.entries) {
                        if ai.key != bi.key || ai.value != bi.value {
                            continue 'outer;
                        }
                    }
                }
                _ => continue,
            }

            // If we get here, then these are the same glob pattern
            r = glob_pattern.r#ref;
            break;
        }

        // If there's no duplicate glob import, then generate a new glob import
        if r == ast::INVALID_REF && !prefix.is_empty() {
            let mut sb = String::from(prefix);
            for part in &parts {
                let mut gap = true;
                for (_, c) in go_std::utf8::runes(part.prefix.as_bytes()) {
                    if !is_identifier_continue(c) {
                        gap = true;
                    } else {
                        if gap {
                            sb.push('_');
                            gap = false;
                        }
                        sb.push(c);
                    }
                }
            }
            let name = self.alloc.str(&sb);
            r = self.new_symbol(ast::SymbolOther, name.as_bytes());
            self.scopes[self.module_scope].generated.push(r);
            self.glob_pattern_imports.push(GlobPatternImport {
                assert_or_with: assert_or_with.map(Arc::unwrap_or_clone),
                parts,
                name,
                approximate_range,
                r#ref: r,
                kind,
                phase,
            });
        }

        self.record_usage(r);
        let loc = expr.loc;
        Some(Expr {
            loc,
            data: E::ECall(self.alloc.new_box(ECall {
                target: Expr {
                    loc,
                    data: E::EIdentifier(self.alloc.new_box(EIdentifier { r#ref: r, ..Default::default() })),
                },
                // Note: The caller owns the argument while testing for a glob.
                // Give the generated call its own copy of the expression.
                args: self.alloc.vec_from_iter([expr.clone_in(self.alloc)]),
                ..Default::default()
            })),
        })
    }
}

#[derive(Default)]
struct GlobPart {
    text: Vec<u8>,
    is_wildcard: bool,
}

impl Parser<'_> {
    fn glob_pattern_from_expr(&self, expr: &Expr<'_>) -> Option<(Vec<GlobPart>, Range)> {
        match &expr.data {
            E::EString(e) => Some((
                vec![GlobPart { text: helpers::utf16_to_string(e.value), ..Default::default() }],
                self.source.range_of_string(expr.loc),
            )),
            E::ETemplate(e) => {
                if e.tag_or_nil.is_some() {
                    return None;
                }
                let mut pattern = Vec::with_capacity(1 + 2 * e.parts.len());
                pattern.push(GlobPart { text: helpers::utf16_to_string(e.head_cooked), ..Default::default() });
                for part in &e.parts {
                    if let Some((part_pattern, _)) = self.glob_pattern_from_expr(&part.value) {
                        pattern.extend(part_pattern);
                    } else {
                        pattern.push(GlobPart { is_wildcard: true, ..Default::default() });
                    }
                    pattern.push(GlobPart { text: helpers::utf16_to_string(part.tail_cooked), ..Default::default() });
                }

                let Some(last) = e.parts.last() else {
                    return Some((pattern, self.source.range_of_string(expr.loc)));
                };

                let text = &self.source.contents;
                let mut template_range = Range { loc: e.head_loc, len: 0 };
                let mut i = last.tail_loc.start;
                while i < text.len() as i32 {
                    let c = text[i as usize];
                    if c == b'`' {
                        template_range.len = i + 1 - template_range.loc.start;
                        break;
                    } else if c == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                Some((pattern, template_range))
            }

            E::EBinary(e) => {
                if e.op != BinOpAdd {
                    return None;
                }
                let (mut pattern, mut left_range) = self.glob_pattern_from_expr(&e.left)?;

                if let Some((right_pattern, right_range)) = self.glob_pattern_from_expr(&e.right) {
                    pattern.extend(right_pattern);
                    left_range.len = right_range.end() - left_range.loc.start;
                    return Some((pattern, left_range));
                }
                pattern.push(GlobPart { is_wildcard: true, ..Default::default() });

                // Try to extend the left range by the right operand in some common cases
                match &e.right.data {
                    E::EIdentifier(_) => {
                        left_range.len =
                            js_lexer::range_of_identifier(self.source, e.right.loc).end() - left_range.loc.start;
                    }
                    E::ECall(right) if right.close_paren_loc.start > 0 => {
                        left_range.len = right.close_paren_loc.start + 1 - left_range.loc.start;
                    }
                    _ => {}
                }

                Some((pattern, left_range))
            }
            _ => None,
        }
    }
}

impl<'a> Parser<'a> {
    pub(super) fn convert_symbol_use_to_call(&mut self, r: Ref, is_single_non_spread_arg_call: bool) {
        // Remove the normal symbol use
        let part = self.current_part.as_mut().unwrap();
        let usage = part.symbol_uses.entry(r).or_default();
        usage.count_estimate = usage.count_estimate.wrapping_sub(1);
        if usage.count_estimate == 0 {
            part.symbol_uses.remove(&r);
        }

        // Add a special symbol use instead
        let usage = part.symbol_call_uses.entry(r).or_default();
        usage.call_count_estimate = usage.call_count_estimate.wrapping_add(1);
        if is_single_non_spread_arg_call {
            usage.single_arg_non_spread_call_count_estimate =
                usage.single_arg_non_spread_call_count_estimate.wrapping_add(1);
        }
    }

    pub(super) fn warn_about_import_namespace_call(&mut self, target: &Expr<'_>, kind: ImportNamespaceCallKind) {
        if self.options.output_format == config::FormatPreserve {
            return;
        }
        let E::EIdentifier(id) = &target.data else { return };
        if !self.import_items_for_namespace.contains_key(&id.r#ref) {
            return;
        }
        let key = ImportNamespaceCall { r#ref: id.r#ref, kind };

        // Don't log a warning for the same identifier more than once
        if self.import_namespace_cc_map.insert(key, true).is_some() {
            return;
        }
        let r = js_lexer::range_of_identifier(self.source, target.loc);
        let mut notes = Vec::new();
        let name = self.symbols[id.r#ref.inner_index as usize].original_name;
        let quoted = go_std::strconv::quote(name);
        if let Some(member) = self.scopes[self.module_scope].members.get(name).filter(|m| m.r#ref == id.r#ref) {
            let star = self.source.range_of_operator_before(member.loc, "*");
            if star.len > 0 {
                let as_range = self.source.range_of_operator_before(member.loc, "as");
                if as_range.len > 0 && as_range.loc.start > star.loc.start {
                    let mut note = self.tracker.msg_data(
                        Range {
                            loc: star.loc,
                            len: js_lexer::range_of_identifier(self.source, member.loc).end() - star.loc.start,
                        },
                        format!("Consider changing {quoted} to a default import instead:"),
                    );
                    note.location.as_mut().unwrap().suggestion = go_std::utf8::to_string_like_go(name).into_owned();
                    notes.push(note);
                }
            }
        }

        if self.options.ts.parse {
            notes.push(logger::MsgData {
                text: "Make sure to enable TypeScript's \"esModuleInterop\" setting so that TypeScript's type checker generates an error when you try to do this. \
                       You can read more about this setting here: https://www.typescriptlang.org/tsconfig#esModuleInterop".into(),
                ..Default::default()
            });
        }

        let (verb, where_, noun) = match kind {
            ImportNamespaceCallKind::ExprKindCall => ("Calling", "", "function"),
            ImportNamespaceCallKind::ExprKindNew => ("Constructing", "", "constructor"),
            ImportNamespaceCallKind::ExprKindJSXTag => ("Using", " in a JSX expression", "component"),
        };

        self.log.add_id_with_notes(
            logger::MSG_ID_JS_CALL_IMPORT_NAMESPACE,
            logger::Warning,
            Some(&mut self.tracker),
            r,
            format!(
                "{verb} {quoted}{where_} will crash at run-time because it's an import namespace object, not a {noun}"
            ),
            notes,
        );
    }

    pub(super) fn maybe_mark_known_global_constructor_as_pure(&self, e: &mut ENew<'a>) {
        let E::EIdentifier(id) = &e.target.data else { return };
        let symbol = &self.symbols[id.r#ref.inner_index as usize];
        if symbol.kind != ast::SymbolUnbound {
            return;
        }
        e.can_be_unwrapped_if_unused |= match symbol.original_name {
            b"WeakSet" | b"WeakMap" => match &e.args[..] {
                // "new WeakSet()" is pure
                [] => true,
                // "new WeakSet(null)" is pure
                // "new WeakSet(void 0)" is pure
                [Expr { data: E::ENull(_) | E::EUndefined(_), .. }] => true,
                // "new WeakSet([])" is pure
                // "new WeakSet([x])" is impure because an exception is thrown if "x" is not an object
                [Expr { data: E::EArray(arg), .. }] => arg.items.is_empty(),
                // "new WeakSet(x)" is impure because the iterator for "x" could have side effects
                _ => false,
            },
            b"Date" => match &e.args[..] {
                // "new Date()" is pure
                [] => true,
                // "new Date('')" is pure
                // "new Date(0)" is pure
                // "new Date(null)" is pure
                // "new Date(true)" is pure
                // "new Date(false)" is pure
                // "new Date(undefined)" is pure
                // "new Date(x)" is impure because converting "x" to a string could have side effects
                [arg] => matches!(
                    known_primitive_type(&arg.data),
                    PrimitiveNull | PrimitiveUndefined | PrimitiveBoolean | PrimitiveNumber | PrimitiveString
                ),
                _ => false,
            },
            // "new Set()" is pure
            // "new Set([a, b, c])" is pure
            // "new Set(null)" is pure
            // "new Set(void 0)" is pure
            // "new Set(x)" is impure because the iterator for "x" could have side effects
            b"Set" => matches!(&e.args[..], [] | [Expr { data: E::EArray(_) | E::ENull(_) | E::EUndefined(_), .. }]),
            b"Map" => match &e.args[..] {
                // "new Map()" is pure
                [] => true,
                // "new Map(null)" is pure
                // "new Map(void 0)" is pure
                [Expr { data: E::ENull(_) | E::EUndefined(_), .. }] => true,
                // "new Map([x])" is impure because "x[0]" could have side effects
                // "new Map([[a, b], [c, d]])" is pure
                [Expr { data: E::EArray(arg), .. }] => arg.items.iter().all(|item| matches!(item.data, E::EArray(_))),
                // "new Map(x)" is impure because the iterator for "x" could have side effects
                _ => false,
            },
            _ => false,
        };
    }
}

impl<'a> Parser<'a> {
    pub(super) fn handle_identifier(
        &mut self,
        loc: Loc,
        e: arena::Box<'a, EIdentifier>,
        opts: IdentifierOpts,
    ) -> Expr<'a> {
        let r = e.r#ref;

        // Substitute inlined constants
        if self.options.minify_syntax && !self.scopes[self.current_scope].contains_direct_eval {
            if let Some(&value) = self.const_values.get(&r) {
                self.ignore_usage(r);
                return const_value_to_expr(self.alloc, loc, value);
            }
        }

        // Capture the "arguments" variable if necessary
        if self.fn_only_data_visit.arguments_ref == Some(r) {
            let is_inside_unsupported_arrow =
                self.fn_or_arrow_data_visit.is_arrow && self.options.unsupported_js_features.has(compat::ARROW);
            let is_inside_unsupported_async_arrow = self.fn_only_data_visit.is_inside_async_arrow_fn
                && self.options.unsupported_js_features.has(compat::ASYNC_AWAIT);
            if is_inside_unsupported_arrow || is_inside_unsupported_async_arrow {
                // Note: Inline captureArguments (js_parser_lower.go:265) until the
                // separate lowering pass is integrated.
                let capture = match self.fn_only_data_visit.arguments_capture_ref {
                    Some(r) => r,
                    None => {
                        let r = self.new_symbol(ast::SymbolHoisted, b"_arguments");
                        self.fn_only_data_visit.arguments_capture_ref = Some(r);
                        r
                    }
                };
                self.record_usage(capture);
                return Expr {
                    loc,
                    data: E::EIdentifier(self.alloc.new_box(EIdentifier { r#ref: capture, ..Default::default() })),
                };
            }
        }

        // Create an error for assigning to an import namespace
        let symbol = &self.symbols[r.inner_index as usize];
        if (opts.assign_target != AssignTargetNone
            || (opts.is_delete_target && symbol.import_item_status == ast::ImportItemGenerated))
            && symbol.kind == ast::SymbolImport
        {
            let range = js_lexer::range_of_identifier(self.source, loc);

            // Try to come up with a setter name to try to make this message more understandable
            let mut setter_hint = String::new();
            let original_name = symbol.original_name;
            if is_identifier(original_name) && original_name != b"_" {
                let text = std::str::from_utf8(original_name).expect("identifier");
                if original_name.len() == 1 || (original_name.len() > 1 && original_name[0].is_ascii()) {
                    setter_hint = format!(" (e.g. \"set{}{}\")", text[..1].to_ascii_uppercase(), &text[1..]);
                } else {
                    setter_hint = format!(" (e.g. \"set_{text}\")");
                }
            }

            let notes = vec![logger::MsgData {
                text: format!("Imports are immutable in JavaScript. To modify the value of this import, you must export a setter function in the imported file{setter_hint} and then import and call that function here instead."),
                ..Default::default()
            }];
            let quoted = go_std::strconv::quote(original_name);
            if self.options.mode == config::ModeBundle {
                self.log.add_error_with_notes(
                    Some(&mut self.tracker),
                    range,
                    format!("Cannot assign to import {quoted}"),
                    notes,
                );
            } else {
                let kind = if self.suppress_warnings_about_weird_code { logger::Debug } else { logger::Warning };
                self.log.add_id_with_notes(
                    logger::MSG_ID_JS_ASSIGN_TO_IMPORT,
                    kind,
                    Some(&mut self.tracker),
                    range,
                    format!("This assignment will throw because {quoted} is an import"),
                    notes,
                );
            }
        }

        // Substitute an EImportIdentifier now if this has a namespace alias
        if opts.assign_target == AssignTargetNone && !opts.is_delete_target {
            if let Some(ns_alias) = symbol.namespace_alias.as_deref().copied() {
                let data = self.dot_or_mangled_prop_visit(
                    Expr {
                        loc,
                        data: E::EIdentifier(
                            self.alloc.new_box(EIdentifier { r#ref: ns_alias.namespace_ref, ..Default::default() }),
                        ),
                    },
                    std::str::from_utf8(symbol.original_name).expect("namespace identifier"),
                    loc,
                );

                // Handle references to namespaces or namespace members
                if let Some(TSNamespaceMemberData::TSNamespaceMemberNamespace(ns)) =
                    self.ref_to_ts_namespace_member_data.get(&ns_alias.namespace_ref)
                {
                    if let Some(member) = self.scopes[ns.exported_members].get(ns_alias.alias.as_bytes()) {
                        match member.data {
                            TSNamespaceMemberData::TSNamespaceMemberEnumNumber(m) => {
                                return self.wrap_inlined_enum(
                                    Expr { loc, data: E::ENumber(ENumber { value: m.value }) },
                                    ns_alias.alias.as_bytes(),
                                )
                            }
                            TSNamespaceMemberData::TSNamespaceMemberEnumString(m) => {
                                return self.wrap_inlined_enum(
                                    Expr {
                                        loc,
                                        data: E::EString(
                                            self.alloc.new_box(EString { value: m.value, ..Default::default() }),
                                        ),
                                    },
                                    ns_alias.alias.as_bytes(),
                                )
                            }
                            TSNamespaceMemberData::TSNamespaceMemberNamespace(_) => {
                                // Note: The caller carries the metadata alongside the
                                // returned expression instead of comparing node pointers.
                                self.ts_namespace_member_data = Some(member.data);
                            }
                            _ => {}
                        }
                    }
                }

                return Expr { loc, data };
            }
        }

        // Substitute an EImportIdentifier now if this is an import item
        if self.is_import_item.get(&r) == Some(&true) {
            return Expr {
                loc,
                data: E::EImportIdentifier(self.alloc.new_box(EImportIdentifier {
                    r#ref: r,
                    prefer_quoted_key: opts.prefer_quoted_key,
                    was_originally_identifier: opts.was_originally_identifier,
                })),
            };
        }

        // Handle references to namespaces or namespace members
        if let Some(&data) = self.ref_to_ts_namespace_member_data.get(&r) {
            match data {
                TSNamespaceMemberData::TSNamespaceMemberNamespace(_) => self.ts_namespace_member_data = Some(data),
                TSNamespaceMemberData::TSNamespaceMemberEnumNumber(m) => {
                    return self.wrap_inlined_enum(
                        Expr { loc, data: E::ENumber(ENumber { value: m.value }) },
                        symbol.original_name,
                    )
                }
                TSNamespaceMemberData::TSNamespaceMemberEnumString(m) => {
                    return self.wrap_inlined_enum(
                        Expr {
                            loc,
                            data: E::EString(self.alloc.new_box(EString { value: m.value, ..Default::default() })),
                        },
                        symbol.original_name,
                    )
                }
                _ => {}
            }
        }

        // Substitute a namespace export reference now if appropriate
        if self.options.ts.parse {
            if let Some(&ns_ref) = self.is_exported_inside_namespace.get(&r) {
                let name = symbol.original_name;

                // Otherwise, create a property access on the namespace
                self.record_usage(ns_ref);
                let property_access = self.dot_or_mangled_prop_visit(
                    Expr {
                        loc,
                        data: E::EIdentifier(self.alloc.new_box(EIdentifier { r#ref: ns_ref, ..Default::default() })),
                    },
                    std::str::from_utf8(name).expect("namespace identifier"),
                    loc,
                );
                // Note: Any namespace metadata above already applies to the
                // replacement, since the caller takes it with the return value.
                return Expr { loc, data: property_access };
            }
        }

        // Swap references to the global "require" function with our "__require" stub
        if r == self.require_ref && !opts.is_call_target {
            if self.options.mode == config::ModeBundle
                && self.source.index != runtime::SOURCE_INDEX
                && !opts.is_dot_or_index_target
            {
                self.log.add_id(
                    logger::MSG_ID_JS_INDIRECT_REQUIRE,
                    logger::Debug,
                    Some(&mut self.tracker),
                    js_lexer::range_of_identifier(self.source, loc),
                    "Indirect calls to \"require\" will not be bundled",
                );
            }
            return self.value_to_substitute_for_require(loc);
        }

        // Mark any mutated symbols as mutable
        if opts.assign_target != AssignTargetNone {
            self.symbols[r.inner_index as usize].flags |= ast::COULD_POTENTIALLY_BE_MUTATED;
        }
        Expr { loc, data: E::EIdentifier(e) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A synthesized call may have no closing parenthesis in the source. In
    // particular, zero is the sentinel here even though it's a valid offset.
    #[test]
    fn glob_range_boundaries() {
        for line in include_str!("../tests/golden/parse_full_bounds.tsv").lines() {
            let mut fields = line.split('\t');
            let op = fields.next().unwrap();
            let source = test_util::source_for_test(fields.next().unwrap());
            let loc = Loc { start: fields.next().unwrap().parse().unwrap() };
            let expected: i32 = fields.next().unwrap().parse().unwrap();
            let arena = arena::Arena::new();
            let alloc = arena.alloc();
            let log = logger::new_defer_log(logger::DeferLogAll, None);
            let config = config::Options { output_format: config::FormatESModule, ..Default::default() };
            let lexer = super::super::js_parser_finish::empty_lexer(log.clone());
            let mut p = new_parser(alloc, log.clone(), &source, lexer, options_from_config(&config));
            let data = match op {
                "call" => E::EBinary(alloc.new_box(EBinary {
                    op: BinOpAdd,
                    is_parenthesized: false,
                    left: Expr {
                        data: E::EString(
                            alloc.new_box(EString { value: &[b'.' as u16, b'/' as u16], ..Default::default() }),
                        ),
                        ..Default::default()
                    },
                    right: Expr {
                        data: E::ECall(alloc.new_box(ECall { close_paren_loc: loc, ..Default::default() })),
                        ..Default::default()
                    },
                })),
                "tail" => E::ETemplate(alloc.new_box(ETemplate {
                    parts: alloc.vec_from_iter([TemplatePart { tail_loc: loc, ..Default::default() }]),
                    ..Default::default()
                })),
                "constant" => {
                    p.prepare_for_visit_pass();
                    p.current_part = Some(Part::default());
                    let expr = Expr {
                        loc,
                        data: E::EString(alloc.new_box(EString {
                            value: alloc.slice(&helpers::string_to_utf16(b"./x")),
                            ..Default::default()
                        })),
                    };
                    let glob =
                        p.handle_glob_pattern(&expr, ast::ImportRequire, ast::EvaluationPhase, "globRequire", None);
                    assert_eq!(i32::from(glob.is_some()), expected, "{line}");
                    continue;
                }
                "star" => {
                    p.prepare_for_visit_pass();
                    let r = p.new_symbol(ast::SymbolImport, b"ns");
                    p.scopes[p.module_scope].members.insert(b"ns", ScopeMember { r#ref: r, loc });
                    p.import_items_for_namespace.insert(r, NamespaceImportItems::default());
                    p.warn_about_import_namespace_call(
                        &Expr {
                            loc,
                            data: E::EIdentifier(alloc.new_box(EIdentifier { r#ref: r, ..Default::default() })),
                        },
                        ImportNamespaceCallKind::ExprKindCall,
                    );
                    assert_eq!(log.done()[0].notes.len() as i32, expected, "{line}");
                    continue;
                }
                _ => panic!("unexpected operation {op}"),
            };
            let expr = Expr { loc: Loc::default(), data };
            assert_eq!(p.glob_pattern_from_expr(&expr).unwrap().1.len, expected, "{line}");
        }
    }

    // Exercise capture independently of the separate lowerFunction pass.
    #[test]
    fn capture_arguments_in_lowered_arrows() {
        let source = test_util::source_for_test("arguments");
        for (features, arrow, async_arrow, capture) in [
            (compat::ARROW, false, false, false),
            (compat::ARROW, true, false, true),
            (compat::ASYNC_AWAIT, true, false, false),
            (compat::ASYNC_AWAIT, true, true, true),
            (compat::ASYNC_AWAIT, false, true, true),
            (compat::JSFeature::default(), true, true, false),
        ] {
            let arena = arena::Arena::new();
            let alloc = arena.alloc();
            let log = logger::new_defer_log(logger::DeferLogAll, None);
            let config = config::Options { unsupported_js_features: features, ..Default::default() };
            let lexer = js_lexer::new_lexer(log.clone(), &source, config.ts).unwrap();
            let mut p = new_parser(alloc, log, &source, lexer, options_from_config(&config));
            p.current_part = Some(Part::default());
            p.require_ref = ast::INVALID_REF;
            let arguments = p.new_symbol(ast::SymbolArguments, b"arguments");
            p.fn_only_data_visit.arguments_ref = Some(arguments);
            p.fn_or_arrow_data_visit.is_arrow = arrow;
            p.fn_only_data_visit.is_inside_async_arrow_fn = async_arrow;

            for count in 1..=2 {
                let e = alloc.new_box(EIdentifier { r#ref: arguments, ..Default::default() });
                let result = p.handle_identifier(Loc::default(), e, IdentifierOpts::default());
                let E::EIdentifier(id) = result.data else { panic!() };
                assert_eq!(p.fn_only_data_visit.arguments_capture_ref.is_some(), capture);
                if capture {
                    assert_eq!(Some(id.r#ref), p.fn_only_data_visit.arguments_capture_ref);
                    let symbol = &p.symbols[id.r#ref.inner_index as usize];
                    assert_eq!(symbol.original_name, b"_arguments");
                    assert_eq!(symbol.use_count_estimate, count);
                } else {
                    assert_eq!(id.r#ref, arguments);
                }
            }
        }
    }
}
