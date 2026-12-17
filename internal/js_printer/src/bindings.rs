// Port of printBinding, printFnArgs through canUseShorthandProperty in js_printer.go.
use super::*;

impl<'a> Printer<'a> {
    pub(super) fn print_binding<'tree: 'a>(&mut self, binding: &Binding<'tree>) {
        match &binding.data {
            B::BMissing(_) => self.add_source_mapping(binding.loc),

            B::BIdentifier(b) => {
                let name = self.renamer.name_for_symbol(b.r#ref);
                self.print_space_before_identifier();
                self.add_source_mapping_for_name(binding.loc, name, b.r#ref);
                self.print_identifier(name);
            }

            B::BArray(b) => {
                let mut is_multi_line = (!b.items.is_empty() && !b.is_single_line)
                    || self.will_print_expr_comments_at_loc(b.close_bracket_loc);
                if !self.options.minify_whitespace && !is_multi_line {
                    for item in &b.items {
                        if self.will_print_expr_comments_at_loc(item.loc) {
                            is_multi_line = true;
                            break;
                        }
                    }
                }
                self.add_source_mapping(binding.loc);
                self.print("[");
                if !b.items.is_empty() || is_multi_line {
                    if is_multi_line {
                        self.options.indent += 1;
                    }

                    for (i, item) in b.items.iter().enumerate() {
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
                        self.print_expr_comments_at_loc(item.loc);
                        if b.has_spread && i + 1 == b.items.len() {
                            self.add_source_mapping(item.loc);
                            self.print("...");
                            self.print_expr_comments_at_loc(item.binding.loc);
                        }
                        self.print_binding(&item.binding);

                        if let Some(default) = &item.default_value_or_nil {
                            self.print_space();
                            self.print("=");
                            self.print_space();
                            self.print_expr_without_leading_newline(default, LComma, Default::default());
                        }

                        // Make sure there's a comma after trailing missing items
                        if matches!(item.binding.data, B::BMissing(_)) && i == b.items.len() - 1 {
                            self.print(",");
                        }
                    }

                    if is_multi_line {
                        self.print_newline();
                        self.print_expr_comments_after_close_token_at_loc(b.close_bracket_loc);
                        self.options.indent -= 1;
                        self.print_indent();
                    }
                }
                self.add_source_mapping(b.close_bracket_loc);
                self.print("]");
            }

            B::BObject(b) => {
                let mut is_multi_line = (!b.properties.is_empty() && !b.is_single_line)
                    || self.will_print_expr_comments_at_loc(b.close_brace_loc);
                if !self.options.minify_whitespace && !is_multi_line {
                    for property in &b.properties {
                        if self.will_print_expr_comments_at_loc(property.loc) {
                            is_multi_line = true;
                            break;
                        }
                    }
                }
                self.add_source_mapping(binding.loc);
                self.print("{");
                if !b.properties.is_empty() || is_multi_line {
                    if is_multi_line {
                        self.options.indent += 1;
                    }

                    for (i, property) in b.properties.iter().enumerate() {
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

                        self.print_expr_comments_at_loc(property.loc);

                        if property.is_spread {
                            self.add_source_mapping(property.loc);
                            self.print("...");
                            self.print_expr_comments_at_loc(property.value.loc);
                        } else {
                            if property.is_computed {
                                self.add_source_mapping(property.loc);
                                let is_multi_line = self.will_print_expr_comments_at_loc(property.key.loc)
                                    || self.will_print_expr_comments_at_loc(property.close_bracket_loc);
                                self.print("[");
                                if is_multi_line {
                                    self.print_newline();
                                    self.options.indent += 1;
                                    self.print_indent();
                                }
                                self.print_expr(&property.key, LComma, Default::default());
                                if is_multi_line {
                                    self.print_newline();
                                    self.print_expr_comments_after_close_token_at_loc(property.close_bracket_loc);
                                    self.options.indent -= 1;
                                    self.print_indent();
                                }
                                if property.close_bracket_loc.start > property.loc.start {
                                    self.add_source_mapping(property.close_bracket_loc);
                                }
                                self.print("]:");
                                self.print_space();
                                self.print_binding(&property.value);

                                if let Some(default) = &property.default_value_or_nil {
                                    self.print_space();
                                    self.print("=");
                                    self.print_space();
                                    self.print_expr_without_leading_newline(default, LComma, Default::default());
                                }
                                continue;
                            }

                            match &property.key.data {
                                E::EString(string)
                                    if !property.prefer_quoted_key && self.can_print_identifier_utf16(string.value) =>
                                {
                                    // Use a shorthand property if the names are the same
                                    if let B::BIdentifier(id) = &property.value.data {
                                        let name = self.renamer.name_for_symbol(id.r#ref);
                                        if !self.will_print_expr_comments_at_loc(property.value.loc)
                                            && helpers::utf16_equals_string(string.value, name)
                                        {
                                            if self.options.add_source_mappings {
                                                // Note: The equality check above already gives us the UTF-8 spelling.
                                                self.add_source_mapping_for_name(property.key.loc, name, id.r#ref);
                                            }
                                            self.print_identifier_utf16(string.value);
                                            if let Some(default) = &property.default_value_or_nil {
                                                self.print_space();
                                                self.print("=");
                                                self.print_space();
                                                self.print_expr_without_leading_newline(
                                                    default,
                                                    LComma,
                                                    Default::default(),
                                                );
                                            }
                                            continue;
                                        }
                                    }

                                    self.add_source_mapping(property.key.loc);
                                    self.print_identifier_utf16(string.value);
                                }

                                E::ENameOfSymbol(mangled) => {
                                    let name = self.mangled_prop_name(mangled.r#ref);
                                    if self.can_print_identifier(name) {
                                        self.add_source_mapping_for_name(property.key.loc, name, mangled.r#ref);
                                        self.print_identifier(name);

                                        // Use a shorthand property if the names are the same
                                        if matches!(&property.value.data, B::BIdentifier(id)
                                            if !self.will_print_expr_comments_at_loc(property.value.loc)
                                                && name == self.renamer.name_for_symbol(id.r#ref))
                                        {
                                            if let Some(default) = &property.default_value_or_nil {
                                                self.print_space();
                                                self.print("=");
                                                self.print_space();
                                                self.print_expr_without_leading_newline(
                                                    default,
                                                    LComma,
                                                    Default::default(),
                                                );
                                            }
                                            continue;
                                        }
                                    } else {
                                        self.add_source_mapping(property.key.loc);
                                        self.print_quoted_utf8(name, Default::default());
                                    }
                                }
                                _ => self.print_expr(&property.key, LLowest, Default::default()),
                            }

                            self.print(":");
                            self.print_space();
                        }
                        self.print_binding(&property.value);

                        if let Some(default) = &property.default_value_or_nil {
                            self.print_space();
                            self.print("=");
                            self.print_space();
                            self.print_expr_without_leading_newline(default, LComma, Default::default());
                        }
                    }

                    if is_multi_line {
                        self.print_newline();
                        self.print_expr_comments_after_close_token_at_loc(b.close_brace_loc);
                        self.options.indent -= 1;
                        self.print_indent();
                    } else {
                        // This block is only reached if len(b.Properties) > 0
                        self.print_space();
                    }
                }
                self.add_source_mapping(b.close_brace_loc);
                self.print("}");
            }
        }
    }
}

#[derive(Default)]
pub(super) struct FnArgsOpts {
    pub(super) open_paren_loc: Loc,
    pub(super) add_mapping_for_open_paren_loc: bool,
    pub(super) has_rest_arg: bool,
    pub(super) is_arrow: bool,
}

impl<'a> Printer<'a> {
    pub(super) fn print_fn_args<'tree: 'a>(&mut self, args: &[Arg<'tree>], opts: FnArgsOpts) {
        let mut wrap = true;

        // Minify "(a) => {}" as "a=>{}"
        if self.options.minify_whitespace
            && !opts.has_rest_arg
            && opts.is_arrow
            && args.len() == 1
            && matches!(args[0].binding.data, B::BIdentifier(_))
            && args[0].default_or_nil.is_none()
        {
            wrap = false;
        }

        if wrap {
            if opts.add_mapping_for_open_paren_loc {
                self.add_source_mapping(opts.open_paren_loc);
            }
            self.print("(");
        }

        for (i, arg) in args.iter().enumerate() {
            if i != 0 {
                self.print(",");
                self.print_space();
            }
            self.print_decorators(&arg.decorators, PrintSpaceAfterDecorator);
            if opts.has_rest_arg && i + 1 == args.len() {
                self.print("...");
            }
            self.print_binding(&arg.binding);

            if let Some(default) = &arg.default_or_nil {
                self.print_space();
                self.print("=");
                self.print_space();
                self.print_expr_without_leading_newline(default, LComma, Default::default());
            }
        }

        if wrap {
            self.print(")");
        }
    }

    pub(super) fn print_fn<'tree: 'a>(&mut self, f: &js_ast::Fn<'tree>) {
        self.print_fn_args(&f.args, FnArgsOpts { has_rest_arg: f.has_rest_arg, ..Default::default() });
        self.print_space();
        self.print_block(f.body.loc, &f.body.block);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PrintAfterDecorator {
    PrintNewlineAfterDecorator,
    PrintSpaceAfterDecorator,
}
pub(super) use PrintAfterDecorator::*;

impl<'a> Printer<'a> {
    pub(super) fn print_decorators<'tree: 'a>(
        &mut self,
        decorators: &[Decorator<'tree>],
        default_mode: PrintAfterDecorator,
    ) -> bool {
        let mut old_mode = default_mode;

        for decorator in decorators {
            let mut was_call_target = false;
            let mut expr = &decorator.value;
            let mut mode = default_mode;
            if decorator.omit_newline_after {
                mode = PrintSpaceAfterDecorator;
            }

            let wrap = 'outer: loop {
                let is_call_target = was_call_target;
                was_call_target = false;

                match &expr.data {
                    E::EIdentifier(_) => {
                        // "@foo"
                        break 'outer false;
                    }

                    E::ECall(e) => {
                        // "@foo()"
                        expr = &e.target;
                        was_call_target = true;
                        continue;
                    }

                    E::EDot(e) => {
                        // "@foo.bar"
                        if self.can_print_identifier(e.name) {
                            expr = &e.target;
                            continue;
                        }

                        // "@foo.\u30FF" => "@(foo['\u30FF'])"
                    }

                    E::EIndex(e) => {
                        if matches!(e.index.data, E::EPrivateIdentifier(_)) {
                            // "@foo.#bar"
                            expr = &e.target;
                            continue;
                        }

                        // "@(foo[bar])"
                    }

                    E::EImportIdentifier(e) => {
                        let r = follow_symbols(self.symbols, e.r#ref);
                        let symbol = self.symbols.get(r);

                        if symbol.import_item_status == ast::ImportItemMissing {
                            // "@(void 0)"
                            break 'outer true;
                        }

                        if symbol.namespace_alias.is_some() && is_call_target && e.was_originally_identifier {
                            // "@((0, import_ns.fn)())"
                            break 'outer true;
                        }

                        if self.options.const_values.get(&r).is_some_and(|v| v.kind != ConstValueNone) {
                            // "@(<inlined constant>)"
                            break 'outer true;
                        }

                        // "@foo"
                        // "@import_ns.fn"
                        break 'outer false;
                    }

                    _ => {
                        // "@(foo + bar)"
                        // "@(() => {})"
                    }
                }

                break 'outer true;
            };

            self.add_source_mapping(decorator.at_loc);
            if old_mode == PrintNewlineAfterDecorator {
                self.print_indent();
            }

            self.print("@");
            if wrap {
                self.print("(");
            }
            self.print_expr(&decorator.value, LLowest, Default::default());
            if wrap {
                self.print(")");
            }

            match mode {
                PrintNewlineAfterDecorator => self.print_newline(),
                PrintSpaceAfterDecorator => self.print_space(),
            }
            old_mode = mode;
        }

        old_mode == PrintSpaceAfterDecorator
    }

    pub(super) fn print_class<'tree: 'a>(&mut self, class: &Class<'tree>) {
        if let Some(extends) = &class.extends_or_nil {
            self.print(" extends");
            self.print_space();
            self.print_expr(extends, LPostfix, Default::default()); // LNew - 1
        }
        self.print_space();

        self.add_source_mapping(class.body_loc);
        self.print("{");
        self.print_newline();
        self.options.indent += 1;

        for item in &class.properties {
            self.print_semicolon_if_needed();
            let omit_indent = self.print_decorators(&item.decorators, PrintNewlineAfterDecorator);
            if !omit_indent {
                self.print_indent();
            }

            if item.kind == PropertyClassStaticBlock {
                self.add_source_mapping(item.loc);
                self.print("static");
                self.print_space();
                let block = item.class_static_block.as_ref().unwrap();
                self.print_block(block.loc, &block.block);
                self.print_newline();
                continue;
            }

            self.print_property(item);

            // Need semicolons after class fields
            if item.value_or_nil.is_none() {
                self.print_semicolon_after_statement();
            } else {
                self.print_newline();
            }
        }

        self.needs_semicolon = false;
        self.print_expr_comments_after_close_token_at_loc(class.close_brace_loc);
        self.options.indent -= 1;
        self.print_indent();
        if class.close_brace_loc.start > class.body_loc.start {
            self.add_source_mapping(class.close_brace_loc);
        }
        self.print("}");
    }
}

impl<'a> Printer<'a> {
    pub(super) fn print_property<'tree: 'a>(&mut self, property: &Property<'tree>) {
        self.print_expr_comments_at_loc(property.loc);

        if property.kind == PropertySpread {
            self.add_source_mapping(property.loc);
            self.print("...");
            self.print_expr(property.value_or_nil.as_ref().unwrap(), LComma, Default::default());
            return;
        }

        // Handle key syntax compression for cross-module constant inlining of enums
        let mut key_flags = PrintExprFlags::default();
        if self.options.minify_syntax && property.flags.has(PROPERTY_IS_COMPUTED) {
            let folded = self.late_constant_fold_unary_or_binary_or_if_expr(&property.key);
            key_flags |= PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST;
            if let Some(key) = &folded {
                return self.print_property_with_key(property, key, key_flags);
            }
        }
        self.print_property_with_key(property, &property.key, key_flags);
    }

    // Note: A folded key lives in the printer's scratch arena. Keep a separate
    // lifetime for this one field instead of copying the entire property.
    fn print_property_with_key<'tree: 'a, 'key: 'a>(
        &mut self,
        property: &Property<'tree>,
        mut key: &Expr<'key>,
        key_flags: PrintExprFlags,
    ) {
        let mut flags = property.flags;
        if key_flags.has(PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST) {
            if let E::EInlinedEnum(inlined) = &key.data {
                key = &inlined.value;
            }

            // Remove the computed flag if it's no longer needed
            match &key.data {
                E::ENumber(_) => flags &= !PROPERTY_IS_COMPUTED,
                E::EString(string)
                    if !helpers::utf16_equals_string(string.value, "__proto__")
                        && !helpers::utf16_equals_string(string.value, "constructor")
                        && !helpers::utf16_equals_string(string.value, "prototype") =>
                {
                    flags &= !PROPERTY_IS_COMPUTED;
                }
                _ => {}
            }
        }

        if flags.has(PROPERTY_IS_STATIC) {
            self.print_space_before_identifier();
            self.add_source_mapping(property.loc);
            self.print("static");
            self.print_space();
        }

        match property.kind {
            PropertyGetter => {
                self.print_space_before_identifier();
                self.add_source_mapping(property.loc);
                self.print("get");
                self.print_space();
            }

            PropertySetter => {
                self.print_space_before_identifier();
                self.add_source_mapping(property.loc);
                self.print("set");
                self.print_space();
            }

            PropertyAutoAccessor => {
                self.print_space_before_identifier();
                self.add_source_mapping(property.loc);
                self.print("accessor");
                self.print_space();
            }
            _ => {}
        }

        let method = match &property.value_or_nil {
            Some(Expr { data: E::EFunction(f), .. }) if property.kind.is_method_definition() => Some(&f.r#fn),
            _ => None,
        };
        if let Some(f) = method {
            if f.is_async {
                self.print_space_before_identifier();
                self.add_source_mapping(property.loc);
                self.print("async");
                self.print_space();
            }
            if f.is_generator {
                self.add_source_mapping(property.loc);
                self.print("*");
            }
        }

        let mut is_computed = flags.has(PROPERTY_IS_COMPUTED);

        // Automatically print numbers that would cause a syntax error as computed properties
        if !is_computed {
            if let E::ENumber(n) = &key.data {
                if n.value.is_sign_negative() || (n.value == f64::INFINITY && self.options.minify_syntax) {
                    // "{ -1: 0 }" must be printed as "{ [-1]: 0 }"
                    // "{ 1/0: 0 }" must be printed as "{ [1/0]: 0 }"
                    is_computed = true;
                }
            }
        }

        if is_computed {
            self.add_source_mapping(property.loc);
            let is_multi_line = self.will_print_expr_comments_at_loc(key.loc)
                || self.will_print_expr_comments_at_loc(property.close_bracket_loc);
            self.print("[");
            if is_multi_line {
                self.print_newline();
                self.options.indent += 1;
                self.print_indent();
            }
            self.print_expr(key, LComma, key_flags);
            if is_multi_line {
                self.print_newline();
                self.print_expr_comments_after_close_token_at_loc(property.close_bracket_loc);
                self.options.indent -= 1;
                self.print_indent();
            }
            if property.close_bracket_loc.start > property.loc.start {
                self.add_source_mapping(property.close_bracket_loc);
            }
            self.print("]");

            if let Some(value) = &property.value_or_nil {
                if let Some(f) = method {
                    self.print_fn(f);
                    return;
                }

                self.print(":");
                self.print_space();
                self.print_expr_without_leading_newline(value, LComma, Default::default());
            }

            if let Some(initializer) = &property.initializer_or_nil {
                self.print_space();
                self.print("=");
                self.print_space();
                self.print_expr_without_leading_newline(initializer, LComma, Default::default());
            }
            return;
        }

        match &key.data {
            E::EPrivateIdentifier(private) => {
                let name = self.renamer.name_for_symbol(private.r#ref);
                self.add_source_mapping_for_name(key.loc, name, private.r#ref);
                self.print_identifier(name);
            }

            E::ENameOfSymbol(mangled) => {
                let name = self.mangled_prop_name(mangled.r#ref);
                if self.can_print_identifier(name) {
                    self.print_space_before_identifier();
                    self.add_source_mapping_for_name(key.loc, name, mangled.r#ref);
                    self.print_identifier(name);

                    // Use a shorthand property if the names are the same
                    if let Some(value) = property.value_or_nil.as_ref().filter(|v| {
                        !self.options.unsupported_features.has(compat::OBJECT_EXTENSIONS)
                            && !self.will_print_expr_comments_at_loc(v.loc)
                    }) {
                        match &value.data {
                            E::EIdentifier(e) if name == self.renamer.name_for_symbol(e.r#ref) => {
                                if let Some(initializer) = &property.initializer_or_nil {
                                    self.print_space();
                                    self.print("=");
                                    self.print_space();
                                    self.print_expr_without_leading_newline(initializer, LComma, Default::default());
                                }
                                return;
                            }

                            E::EImportIdentifier(e) => {
                                // Make sure we're not using a property access instead of an identifier
                                let r = follow_symbols(self.symbols, e.r#ref);
                                let symbol = self.symbols.get(r);
                                if symbol.namespace_alias.is_none()
                                    && name == self.renamer.name_for_symbol(r)
                                    && self.options.const_values.get(&r).is_none_or(|v| v.kind == ConstValueNone)
                                {
                                    if let Some(initializer) = &property.initializer_or_nil {
                                        self.print_space();
                                        self.print("=");
                                        self.print_space();
                                        self.print_expr_without_leading_newline(
                                            initializer,
                                            LComma,
                                            Default::default(),
                                        );
                                    }
                                    return;
                                }
                            }
                            _ => {}
                        }
                    }
                } else {
                    self.add_source_mapping(key.loc);
                    self.print_quoted_utf8(name, Default::default());
                }
            }

            E::EString(string) => {
                if !flags.has(PROPERTY_PREFER_QUOTED_KEY) && self.can_print_identifier_utf16(string.value) {
                    self.print_space_before_identifier();

                    // Use a shorthand property if the names are the same
                    if let Some(value) = property.value_or_nil.as_ref().filter(|v| {
                        !self.options.unsupported_features.has(compat::OBJECT_EXTENSIONS)
                            && !self.will_print_expr_comments_at_loc(v.loc)
                    }) {
                        match &value.data {
                            E::EIdentifier(e) => {
                                let name = self.renamer.name_for_symbol(e.r#ref);
                                if can_use_shorthand_property(string.value, name, flags) {
                                    if self.options.add_source_mappings {
                                        // Note: The shorthand check already gives us the UTF-8 spelling.
                                        self.add_source_mapping_for_name(key.loc, name, e.r#ref);
                                    }
                                    self.print_identifier_utf16(string.value);
                                    if let Some(initializer) = &property.initializer_or_nil {
                                        self.print_space();
                                        self.print("=");
                                        self.print_space();
                                        self.print_expr_without_leading_newline(
                                            initializer,
                                            LComma,
                                            Default::default(),
                                        );
                                    }
                                    return;
                                }
                            }

                            E::EImportIdentifier(e) => {
                                // Make sure we're not using a property access instead of an identifier
                                let r = follow_symbols(self.symbols, e.r#ref);
                                let symbol = self.symbols.get(r);
                                if symbol.namespace_alias.is_none()
                                    && can_use_shorthand_property(string.value, self.renamer.name_for_symbol(r), flags)
                                    && self.options.const_values.get(&r).is_none_or(|v| v.kind == ConstValueNone)
                                {
                                    if self.options.add_source_mappings {
                                        // Note: The shorthand check already gives us the UTF-8 spelling.
                                        self.add_source_mapping_for_name(key.loc, self.renamer.name_for_symbol(r), r);
                                    }
                                    self.print_identifier_utf16(string.value);
                                    if let Some(initializer) = &property.initializer_or_nil {
                                        self.print_space();
                                        self.print("=");
                                        self.print_space();
                                        self.print_expr_without_leading_newline(
                                            initializer,
                                            LComma,
                                            Default::default(),
                                        );
                                    }
                                    return;
                                }
                            }
                            _ => {}
                        }
                    }

                    // The JavaScript specification special-cases the property identifier
                    // "__proto__" with a colon after it to set the prototype of the object.
                    // If we keep the identifier but add a colon then we'll cause a behavior
                    // change because the prototype will now be set. Avoid using an identifier
                    // by using a computed property with a string instead. For more info see:
                    // https://tc39.es/ecma262/#sec-runtime-semantics-propertydefinitionevaluation
                    if flags.has(PROPERTY_WAS_SHORTHAND)
                        && !self.options.unsupported_features.has(compat::OBJECT_EXTENSIONS)
                        && helpers::utf16_equals_string(string.value, "__proto__")
                    {
                        self.print("[");
                        self.add_source_mapping(key.loc);
                        self.print_quoted_utf16(string.value, Default::default());
                        self.print("]");
                    } else {
                        self.add_source_mapping(key.loc);
                        self.print_identifier_utf16(string.value);
                    }
                } else {
                    self.add_source_mapping(key.loc);
                    self.print_quoted_utf16(string.value, Default::default());
                }
            }

            _ => self.print_expr(key, LLowest, key_flags),
        }

        if let Some(f) = method {
            self.print_fn(f);
            return;
        }

        if let Some(value) = &property.value_or_nil {
            self.print(":");
            self.print_space();
            self.print_expr_without_leading_newline(value, LComma, Default::default());
        }

        if let Some(initializer) = &property.initializer_or_nil {
            self.print_space();
            self.print("=");
            self.print_space();
            self.print_expr_without_leading_newline(initializer, LComma, Default::default());
        }
    }
}

fn can_use_shorthand_property(key: &[u16], name: &[u8], flags: PropertyFlags) -> bool {
    // The JavaScript specification special-cases the property identifier
    // "__proto__" with a colon after it to set the prototype of the object. If
    // we remove the colon then we'll cause a behavior change because the
    // prototype will no longer be set, but we also don't want to add a colon
    // if it was omitted. Always use a shorthand property if the property is not
    // "__proto__", otherwise try to preserve the original shorthand status. See:
    // https://tc39.es/ecma262/#sec-runtime-semantics-propertydefinitionevaluation
    if !helpers::utf16_equals_string(key, name) {
        return false;
    }
    helpers::utf16_equals_string(key, name) && (name != b"__proto__" || flags.has(PROPERTY_WAS_SHORTHAND))
}
