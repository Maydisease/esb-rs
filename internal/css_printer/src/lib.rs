//! Port of esbuild's Go package "internal/css_printer".

use std::collections::{HashMap, HashSet};
use std::io::Write;

use css_ast::{
    ComplexSelector, CompoundSelector, MediaQuery, NamespacedName, NthIndex, Rule, SSPseudoClass, Token, MQ, R, SS,
};
use css_lexer::T::*;
use go_std::{go_flags, utf8};
use logger::Loc;

const QUOTE_FOR_URL: u8 = 0;

struct Printer<'a, 'tree> {
    options: Options<'a>,
    symbols: &'a ast::SymbolMap<'a>,
    import_records: &'a [ast::ImportRecord],
    css: Vec<u8>,
    has_legal_comment: HashSet<&'tree [u8]>,
    extracted_legal_comments: Vec<Vec<u8>>,
    json_metadata_imports: Vec<String>,
    builder: sourcemap::ChunkBuilder<'a>,
    old_line_start: usize,
    old_line_end: usize,
}

#[derive(Clone, Copy, Default)]
pub struct Options<'a> {
    // This will be present if the input file had a source map. In that case we
    // want to map all the way back to the original input file(s).
    pub input_source_map: Option<&'a sourcemap::SourceMap>,

    // If we're writing out a source map, this table of line start indices lets
    // us do binary search on to figure out what line a given AST node came from
    pub line_offset_tables: &'a [sourcemap::LineOffsetTable],

    // Local symbol renaming results go here
    pub local_names: Option<&'a HashMap<ast::Ref, String>>,

    pub line_limit: isize,
    pub input_source_index: u32,
    pub unsupported_features: compat::CSSFeature,
    pub minify_whitespace: bool,
    pub ascii_only: bool,
    pub source_map: config::SourceMap,
    pub add_source_mappings: bool,
    pub legal_comments: config::LegalComments,
    pub needs_metafile: bool,
    pub metafile_format: config::MetafileFormat,
}

#[derive(Debug, Default)]
pub struct PrintResult {
    pub css: Vec<u8>,
    pub extracted_legal_comments: Vec<Vec<u8>>,
    pub json_metadata_imports: Vec<String>,

    // This source map chunk just contains the VLQ-encoded offsets for the "CSS"
    // field above. It's not a full source map. The bundler will be joining many
    // source map chunks together to form the final source map.
    pub source_map_chunk: sourcemap::Chunk,
}

// Note: Borrow the finished tree and the symbol map. As in Go, following
// merged symbols can compress their links, but printing never consumes the AST.
pub fn print(tree: &css_ast::AST, symbols: &ast::SymbolMap, options: Options) -> PrintResult {
    let mut p = Printer::new(symbols, &tree.import_records, options);
    for rule in &tree.rules {
        p.print_rule(rule, 0, false);
    }
    let mut result = PrintResult {
        css: p.css,
        extracted_legal_comments: p.extracted_legal_comments,
        json_metadata_imports: p.json_metadata_imports,
        ..Default::default()
    };
    if options.source_map != config::SourceMapNone {
        // This is expensive. Only do this if it's necessary. For example, skipping
        // this if it's not needed sped up end-to-end parsing and printing of a
        // large CSS file from 66ms to 52ms (around 25% faster).
        result.source_map_chunk = p.builder.generate_chunk(&result.css);
    }
    result
}

go_flags! {
    struct MqFlags(u8);
    const MQ_NEEDS_PARENS = 1 << 0;
    const MQ_AFTER_IDENTIFIER = 1 << 1;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectorLayout {
    LayoutMultiLine,
    LayoutSingleLine,
}
use SelectorLayout::*;

impl<'a, 'tree> Printer<'a, 'tree> {
    fn new(symbols: &'a ast::SymbolMap<'a>, import_records: &'a [ast::ImportRecord], options: Options<'a>) -> Self {
        Self {
            options,
            symbols,
            import_records,
            css: Vec::new(),
            has_legal_comment: HashSet::new(),
            extracted_legal_comments: Vec::new(),
            json_metadata_imports: Vec::new(),
            builder: sourcemap::make_chunk_builder(
                options.input_source_map,
                options.line_offset_tables,
                options.ascii_only,
            ),
            old_line_start: 0,
            old_line_end: 0,
        }
    }

    fn record_import_path_for_metafile(&mut self, import_record_index: u32) {
        if self.options.needs_metafile {
            let record = &self.import_records[import_record_index as usize];
            let external = !record.flags.has(ast::SHOULD_NOT_BE_EXTERNAL_IN_METAFILE);
            let path = helpers::quote_for_json(record.path.text.as_bytes(), self.options.ascii_only);
            let kind = helpers::quote_for_json(record.kind.string_for_metafile().as_bytes(), self.options.ascii_only);
            // Note: Format the two fixed templates directly. The JSON-quoted
            // path and kind are always UTF-8, even with ASCIIOnly disabled.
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
    }

    fn print_rule(&mut self, rule: &Rule<'tree>, indent: i32, omit_trailing_semicolon: bool) {
        if let R::RComment(r) = &rule.data {
            match self.options.legal_comments {
                config::LegalCommentsNone => return,
                config::LegalCommentsEndOfFile
                | config::LegalCommentsLinkedWithComment
                | config::LegalCommentsExternalWithoutComment => {
                    // Don't record the same legal comment more than once per file
                    if self.has_legal_comment.insert(r.text) {
                        // Note: The result can outlive the AST. Copy the raw comment once.
                        self.extracted_legal_comments.push(r.text.to_vec());
                    }
                    return;
                }
                config::LegalCommentsInline => {}
            }
        }

        if self.options.line_limit > 0 {
            self.print_newline_past_line_limit(indent);
        }

        let minify = self.options.minify_whitespace;
        if self.options.add_source_mappings {
            // These rules will begin with a potentially more accurate mapping. We
            // shouldn't print a mapping here if there's no indent in between this
            // mapping and the rule.
            let skip = (indent == 0 || minify)
                && matches!(rule.data, R::RSelector(_) | R::RQualified(_) | R::RBadDeclaration(_));
            if !skip {
                self.builder.add_source_mapping(rule.loc, "", &self.css);
            }
        }

        if !minify {
            self.print_indent(indent);
        }

        match &rule.data {
            R::RAtCharset(r) => {
                // It's not valid to remove the space in between these two tokens
                self.print("@charset ");

                // It's not valid to print the string with single quotes
                self.print_quoted_with_quote(r.encoding.as_bytes(), b'"', PrintQuotedFlags(0));
                self.print(";");
            }
            R::RAtImport(r) => {
                self.print(if minify { "@import" } else { "@import " });
                let record = &self.import_records[r.import_record_index as usize];
                let mut flags = PrintQuotedFlags(0);
                if record.flags.has(ast::CONTAINS_UNIQUE_KEY) {
                    flags |= PRINT_QUOTED_NO_WRAP;
                }
                self.print_quoted(record.path.text.as_bytes(), flags);
                self.record_import_path_for_metafile(r.import_record_index);
                if let Some(conditions) = &r.import_conditions {
                    let mut space = !minify;
                    for tokens in [&conditions.layers, &conditions.supports] {
                        if !tokens.is_empty() {
                            if space {
                                self.print(" ");
                            }
                            self.print_tokens(tokens, PrintTokensOpts::default());
                            space = true;
                        }
                    }
                    if !conditions.queries.is_empty() {
                        if space {
                            self.print(" ");
                        }
                        self.print_media_queries(&conditions.queries, MqFlags(0));
                    }
                }
                self.print(";");
            }
            R::RAtKeyframes(r) => {
                self.print("@");
                self.print_ident(r.at_token.as_bytes(), IdentNormal, MayNeedWhitespaceAfter);
                self.print(" ");
                self.print_symbol(r.name.loc, r.name.r#ref, IdentNormal, CanDiscardWhitespaceAfter);
                self.print(if minify { "{" } else { " {\n" });
                for block in &r.blocks {
                    if self.options.add_source_mappings {
                        self.builder.add_source_mapping(block.loc, "", &self.css);
                    }
                    if !minify {
                        self.print_indent(indent + 1);
                    }
                    for (i, sel) in block.selectors.iter().enumerate() {
                        if i > 0 {
                            self.print(if minify { "," } else { ", " });
                        }
                        self.print(sel);
                    }
                    if !minify {
                        self.print(" ");
                    }
                    self.print_rule_block(&block.rules, indent + 1, block.close_brace_loc);
                    if !minify {
                        self.print("\n");
                    }
                }
                self.print_close_brace(indent, r.close_brace_loc);
            }
            R::RKnownAt(r) => {
                self.print_at_prelude(r.at_token, &r.prelude, r.rules.is_some());
                if let Some(rules) = &r.rules {
                    self.print_rule_block(rules, indent, r.close_brace_loc);
                } else {
                    self.print(";");
                }
            }
            R::RUnknownAt(r) => {
                self.print_at_prelude(r.at_token, &r.prelude, !r.block.is_empty());
                if r.block.is_empty() {
                    self.print(";");
                } else {
                    self.print_tokens(&r.block, PrintTokensOpts::default());
                }
            }
            R::RSelector(r) => {
                self.print_complex_selectors(&r.selectors, indent, LayoutMultiLine);
                if !minify {
                    self.print(" ");
                }
                self.print_rule_block(&r.rules, indent, r.close_brace_loc);
            }
            R::RQualified(r) => {
                let has_whitespace_after = self.print_tokens(&r.prelude, PrintTokensOpts::default());
                if !has_whitespace_after && !minify {
                    self.print(" ");
                }
                self.print_rule_block(&r.rules, indent, r.close_brace_loc);
            }
            R::RDeclaration(r) => {
                self.print_ident(r.key_text.as_bytes(), IdentNormal, CanDiscardWhitespaceAfter);
                self.print(":");
                let has_whitespace_after =
                    self.print_tokens(&r.value, PrintTokensOpts { indent, is_declaration: true, ..Default::default() });
                if r.important {
                    if !has_whitespace_after && !minify && !r.value.is_empty() {
                        self.print(" ");
                    }
                    self.print("!important");
                }
                if !omit_trailing_semicolon {
                    self.print(";");
                }
            }
            R::RBadDeclaration(r) => {
                self.print_tokens(&r.tokens, PrintTokensOpts::default());
                if !omit_trailing_semicolon {
                    self.print(";");
                }
            }
            R::RComment(r) => self.print_indented_comment(indent, r.text),
            R::RAtLayer(r) => {
                self.print("@layer");
                for (i, parts) in r.names.iter().enumerate() {
                    self.print(if i == 0 {
                        " "
                    } else if minify {
                        ","
                    } else {
                        ", "
                    });
                    for (j, part) in parts.iter().enumerate() {
                        if j > 0 {
                            self.print(".");
                        }
                        self.print(part);
                    }
                }
                if let Some(rules) = &r.rules {
                    if !minify {
                        self.print(" ");
                    }
                    self.print_rule_block(rules, indent, r.close_brace_loc);
                } else {
                    self.print(";");
                }
            }
            R::RAtMedia(r) => {
                self.print("@media");
                let flags = if minify {
                    MQ_AFTER_IDENTIFIER
                } else {
                    self.print(" ");
                    MqFlags(0)
                };
                self.print_media_queries(&r.queries, flags);
                if !minify && !r.queries.is_empty() {
                    self.print(" ");
                }
                self.print_rule_block(&r.rules, indent, r.close_brace_loc);
            }
            R::RAtScope(r) => {
                self.print("@scope");
                if !r.start.is_empty() {
                    self.print(if minify { "(" } else { " (" });
                    self.print_complex_selectors(&r.start, indent, LayoutSingleLine);
                    self.print(")");
                }
                if !r.end.is_empty() {
                    self.print(if minify { "to (" } else { " to (" });
                    self.print_complex_selectors(&r.end, indent, LayoutSingleLine);
                    self.print(")");
                }
                if !minify {
                    self.print(" ");
                }
                self.print_rule_block(&r.rules, indent, r.close_brace_loc);
            }
            R::None => panic!("Internal error"),
        }
        if !minify {
            self.print("\n");
        }
    }

    fn print_at_prelude(&mut self, name: &str, prelude: &[Token], has_block: bool) {
        self.print("@");
        let whitespace = if prelude.is_empty() { CanDiscardWhitespaceAfter } else { MayNeedWhitespaceAfter };
        self.print_ident(name.as_bytes(), IdentNormal, whitespace);
        let space_around_block = !self.options.minify_whitespace && has_block;
        if space_around_block || !prelude.is_empty() {
            self.print(" ");
        }
        self.print_tokens(prelude, PrintTokensOpts::default());
        if space_around_block && !prelude.is_empty() {
            self.print(" ");
        }
    }

    fn print_media_queries(&mut self, queries: &[MediaQuery], mut flags: MqFlags) {
        for (i, query) in queries.iter().enumerate() {
            if i > 0 {
                self.print(if self.options.minify_whitespace { "," } else { ", " });
            }
            self.print_media_query(query, flags);
            flags = MqFlags(0);
        }
    }

    fn print_media_query(&mut self, query: &MediaQuery, flags: MqFlags) {
        let minify = self.options.minify_whitespace;
        match &query.data {
            MQ::MQArbitraryTokens(q) => {
                if flags.has(MQ_AFTER_IDENTIFIER) {
                    self.print(" ");
                }
                self.print_tokens(&q.tokens, PrintTokensOpts::default());
            }
            MQ::MQType(q) => {
                if flags.has(MQ_AFTER_IDENTIFIER) {
                    self.print(" ");
                }
                if self.options.add_source_mappings {
                    self.builder.add_source_mapping(query.loc, "", &self.css);
                }
                match q.op {
                    css_ast::MQTypeOpNot => self.print("not "),
                    css_ast::MQTypeOpOnly => self.print("only "),
                    css_ast::MQTypeOpNone => {}
                }
                self.print_ident(q.r#type.as_bytes(), IdentNormal, MayNeedWhitespaceAfter);
                if !matches!(q.and_or_null.data, MQ::None) {
                    self.print(" and ");
                    let mut flags = MqFlags(0);
                    if matches!(&q.and_or_null.data, MQ::MQBinary(binary) if binary.op == css_ast::MQBinaryOpOr) {
                        flags = MQ_NEEDS_PARENS;
                    }
                    self.print_media_query(&q.and_or_null, flags);
                }
            }
            MQ::MQNot(q) => {
                if flags.has(MQ_NEEDS_PARENS) {
                    self.print("(");
                } else if flags.has(MQ_AFTER_IDENTIFIER) {
                    self.print(" ");
                }
                if self.options.add_source_mappings {
                    self.builder.add_source_mapping(query.loc, "", &self.css);
                }
                self.print("not ");
                self.print_media_query(&q.inner, MQ_NEEDS_PARENS);
                if flags.has(MQ_NEEDS_PARENS) {
                    self.print(")");
                }
            }
            MQ::MQBinary(q) => {
                if flags.has(MQ_NEEDS_PARENS) {
                    self.print("(");
                }
                for (i, inner) in q.terms.iter().enumerate() {
                    if i > 0 {
                        if !minify {
                            self.print(" ");
                        }
                        match q.op {
                            css_ast::MQBinaryOpAnd => self.print("and "),
                            css_ast::MQBinaryOpOr => self.print("or "),
                        }
                    }
                    self.print_media_query(inner, MQ_NEEDS_PARENS);
                }
                if flags.has(MQ_NEEDS_PARENS) {
                    self.print(")");
                }
            }
            MQ::MQPlainOrBoolean(q) => {
                self.print("(");
                if self.options.add_source_mappings {
                    self.builder.add_source_mapping(query.loc, "", &self.css);
                }
                self.print_ident(q.name.as_bytes(), IdentNormal, MayNeedWhitespaceAfter);
                if let Some(value) = &q.value_or_nil {
                    self.print(if minify { ":" } else { ": " });
                    self.print_tokens(value, PrintTokensOpts::default());
                }
                self.print(")");
            }
            MQ::MQRange(q) => {
                let space = if minify { "" } else { " " };
                self.print("(");
                if q.before_cmp != css_ast::MQCmpNone {
                    self.print_tokens(&q.before, PrintTokensOpts::default());
                    self.print(space);
                    self.print(q.before_cmp.string());
                    self.print(space);
                }
                if self.options.add_source_mappings {
                    self.builder.add_source_mapping(q.name_loc, "", &self.css);
                }
                self.print_ident(q.name.as_bytes(), IdentNormal, MayNeedWhitespaceAfter);
                if q.after_cmp != css_ast::MQCmpNone {
                    self.print(space);
                    self.print(q.after_cmp.string());
                    self.print(space);
                    self.print_tokens(&q.after, PrintTokensOpts::default());
                }
                self.print(")");
            }
            MQ::None => panic!("Internal error"),
        }
    }

    fn print_indented_comment(&mut self, indent: i32, text: &[u8]) {
        // Avoid generating a comment containing the character sequence "</style"
        let escaped;
        let mut text = text;
        if !self.options.unsupported_features.has(compat::INLINE_STYLE) {
            escaped = helpers::escape_closing_tag(text, "/style");
            text = &escaped;
        }

        // Re-indent multi-line comments
        while let Some(newline) = text.iter().position(|&c| c == b'\n') {
            self.print(&text[..=newline]);
            if !self.options.minify_whitespace {
                self.print_indent(indent);
            }
            text = &text[newline + 1..];
        }
        self.print(text);
    }

    fn print_rule_block(&mut self, rules: &[Rule<'tree>], indent: i32, close_brace_loc: Loc) {
        let minify = self.options.minify_whitespace;
        self.print(if minify { "{" } else { "{\n" });
        for (i, decl) in rules.iter().enumerate() {
            let omit_trailing_semicolon = minify && i + 1 == rules.len();
            self.print_rule(decl, indent + 1, omit_trailing_semicolon);
        }
        self.print_close_brace(indent, close_brace_loc);
    }

    fn print_close_brace(&mut self, indent: i32, close_brace_loc: Loc) {
        if self.options.add_source_mappings && close_brace_loc.start != 0 {
            self.builder.add_source_mapping(close_brace_loc, "", &self.css);
        }
        if !self.options.minify_whitespace {
            self.print_indent(indent);
        }
        self.print("}");
    }

    fn print_complex_selectors(&mut self, selectors: &[ComplexSelector], indent: i32, layout: SelectorLayout) {
        for (i, complex) in selectors.iter().enumerate() {
            if i > 0 {
                if self.options.minify_whitespace {
                    self.print(",");
                    if self.options.line_limit > 0 {
                        self.print_newline_past_line_limit(indent);
                    }
                } else if layout == LayoutMultiLine {
                    self.print(",\n");
                    self.print_indent(indent);
                } else {
                    self.print(", ");
                }
            }
            for (j, compound) in complex.selectors.iter().enumerate() {
                self.print_compound_selector(compound, j == 0, indent);
            }
        }
    }

    fn print_compound_selector(&mut self, sel: &CompoundSelector, is_first: bool, indent: i32) {
        let minify = self.options.minify_whitespace;
        // A space is required in between compound selectors if there is no
        // combinator in the middle. It's fine to convert "a + b" into "a+b"
        // but not to convert "a b" into "ab".
        if !is_first
            && sel.combinator.byte == 0
            && (self.options.line_limit <= 0 || !self.print_newline_past_line_limit(indent))
        {
            self.print(" ");
        }

        if sel.combinator.byte != 0 {
            if !is_first && !minify {
                self.print(" ");
            }
            if self.options.add_source_mappings {
                self.builder.add_source_mapping(sel.combinator.loc, "", &self.css);
            }
            self.css.push(sel.combinator.byte);
            if (self.options.line_limit <= 0 || !self.print_newline_past_line_limit(indent)) && !minify {
                self.print(" ");
            }
        }

        if let Some(type_selector) = &sel.type_selector {
            let mut whitespace = MayNeedWhitespaceAfter;
            if !sel.subclass_selectors.is_empty() {
                // There is no chance of whitespace before a subclass selector or pseudo
                // class selector
                whitespace = CanDiscardWhitespaceAfter;
            }
            self.print_namespaced_name(type_selector, whitespace);
        }

        for &loc in &sel.nesting_selector_locs {
            if self.options.add_source_mappings {
                self.builder.add_source_mapping(loc, "", &self.css);
            }
            self.print("&");
        }

        for (i, ss) in sel.subclass_selectors.iter().enumerate() {
            let mut whitespace = MayNeedWhitespaceAfter;
            // There is no chance of whitespace between subclass selectors
            if i + 1 < sel.subclass_selectors.len() {
                whitespace = CanDiscardWhitespaceAfter;
            }
            if self.options.add_source_mappings {
                self.builder.add_source_mapping(ss.range.loc, "", &self.css);
            }
            match &ss.data {
                SS::SSHash(s) => {
                    self.print("#");

                    // This deliberately does not use identHash. From the specification:
                    // "In <id-selector>, the <hash-token>'s value must be an identifier."
                    self.print_symbol(s.name.loc, s.name.r#ref, IdentNormal, whitespace);
                }
                SS::SSClass(s) => {
                    self.print(".");
                    self.print_symbol(s.name.loc, s.name.r#ref, IdentNormal, whitespace);
                }
                SS::SSAttribute(s) => {
                    self.print("[");
                    self.print_namespaced_name(&s.namespaced_name, CanDiscardWhitespaceAfter);
                    if !s.matcher_op.is_empty() {
                        self.print(s.matcher_op);
                        let value = s.matcher_value.as_bytes();
                        // Print the value as an identifier if it's possible
                        if css_lexer::would_start_identifier_without_escapes(value)
                            && utf8::runes(value).all(|(_, c)| css_lexer::is_name_continue(c))
                        {
                            self.print_ident(value, IdentNormal, CanDiscardWhitespaceAfter);
                        } else {
                            self.print_quoted(value, PrintQuotedFlags(0));
                        }
                    }
                    if s.matcher_modifier != 0 {
                        self.print(" ");
                        utf8::append_rune(&mut self.css, s.matcher_modifier as char);
                    }
                    self.print("]");
                }
                SS::SSPseudoClass(s) => self.print_pseudo_class_selector(s, whitespace),
                SS::SSPseudoClassWithSelectorList(s) => {
                    self.print(":");
                    self.print(s.kind.string());
                    self.print("(");
                    if !s.index.a.is_empty() || !s.index.b.is_empty() {
                        self.print_nth_index(&s.index);
                        if let Some(first) = s.selectors.first() {
                            if minify && first.selectors[0].type_selector.is_none() {
                                self.print(" of");
                            } else {
                                self.print(" of ");
                            }
                        }
                    }
                    self.print_complex_selectors(&s.selectors, indent, LayoutSingleLine);
                    self.print(")");
                }
                SS::None => panic!("Internal error"),
            }
        }
    }

    fn print_nth_index(&mut self, index: &NthIndex) {
        if !index.a.is_empty() {
            if index.a == "-1" {
                self.print("-");
            } else if index.a != "1" {
                self.print(index.a);
            }
            self.print("n");
            if !index.b.is_empty() {
                if !index.b.starts_with('-') {
                    self.print("+");
                }
                self.print(index.b);
            }
        } else if !index.b.is_empty() {
            self.print(index.b);
        }
    }

    fn print_namespaced_name(&mut self, ns_name: &NamespacedName, whitespace: TrailingWhitespace) {
        if let Some(prefix) = &ns_name.namespace_prefix {
            if self.options.add_source_mappings {
                self.builder.add_source_mapping(prefix.range.loc, "", &self.css);
            }
            match prefix.kind {
                TIdent => self.print_ident(prefix.text.as_bytes(), IdentNormal, CanDiscardWhitespaceAfter),
                TDelimAsterisk => self.print("*"),
                _ => panic!("Internal error"),
            }
            self.print("|");
        }
        if self.options.add_source_mappings {
            self.builder.add_source_mapping(ns_name.name.range.loc, "", &self.css);
        }
        match ns_name.name.kind {
            TIdent => self.print_ident(ns_name.name.text.as_bytes(), IdentNormal, whitespace),
            TDelimAsterisk => self.print("*"),
            TDelimAmpersand => self.print("&"),
            _ => panic!("Internal error"),
        }
    }

    fn print_pseudo_class_selector(&mut self, pseudo: &SSPseudoClass, whitespace: TrailingWhitespace) {
        self.print(if pseudo.is_element { "::" } else { ":" });
        // This checks for "nil" so we can distinguish ":is()" from ":is"
        if let Some(args) = &pseudo.args {
            self.print_ident(pseudo.name.as_bytes(), IdentNormal, CanDiscardWhitespaceAfter);
            self.print("(");
            self.print_tokens(args, PrintTokensOpts::default());
            self.print(")");
        } else {
            self.print_ident(pseudo.name.as_bytes(), IdentNormal, whitespace);
        }
    }

    fn print(&mut self, text: impl AsRef<[u8]>) {
        self.css.extend_from_slice(text.as_ref());
    }
}

fn best_quote_char_for_string(text: &[u8], for_url: bool) -> u8 {
    let mut for_url_cost = 0usize;
    let mut single_cost = 2;
    let mut double_cost = 2;

    for (_, c) in utf8::runes(text) {
        match c {
            '\'' => {
                for_url_cost += 1;
                single_cost += 1;
            }
            '"' => {
                for_url_cost += 1;
                double_cost += 1;
            }
            '(' | ')' | ' ' | '\t' => for_url_cost += 1,
            '\\' | '\n' | '\r' | '\x0c' => {
                for_url_cost += 1;
                single_cost += 1;
                double_cost += 1;
            }
            _ => {}
        }
    }

    // Quotes can sometimes be omitted for URL tokens
    if for_url && for_url_cost < single_cost && for_url_cost < double_cost {
        return QUOTE_FOR_URL;
    }

    // Prefer double quotes to single quotes if there is no cost difference
    if single_cost < double_cost {
        b'\''
    } else {
        b'"'
    }
}

go_flags! {
    struct PrintQuotedFlags(u8);
    const PRINT_QUOTED_NO_WRAP = 1 << 0;
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // These are the names used in the Go code
enum EscapeKind {
    EscapeNone,
    EscapeBackslash,
    EscapeHex,
}
use EscapeKind::*;

impl Printer<'_, '_> {
    fn print_quoted(&mut self, text: &[u8], flags: PrintQuotedFlags) {
        self.print_quoted_with_quote(text, best_quote_char_for_string(text, false), flags);
    }

    fn print_with_escape(
        &mut self,
        c: char,
        mut escape: EscapeKind,
        remaining_text: &[u8],
        may_need_whitespace_after: bool,
    ) {
        if escape == EscapeBackslash && c.is_ascii_hexdigit() {
            // Hexadecimal characters cannot use a plain backslash escape
            escape = EscapeHex;
        }

        match escape {
            EscapeNone => utf8::append_rune(&mut self.css, c),
            EscapeBackslash => {
                self.css.push(b'\\');
                utf8::append_rune(&mut self.css, c);
            }
            EscapeHex => {
                let start = self.css.len();
                write!(self.css, "\\{:x}", c as u32).unwrap();

                // Make sure the next character is not interpreted as part of the escape sequence
                if self.css.len() - start < 1 + 6 {
                    if let Some(&next) = remaining_text.get(utf8::rune_len(c)) {
                        if next == b' ' || next == b'\t' || next.is_ascii_hexdigit() {
                            self.css.push(b' ');
                        }
                    } else if may_need_whitespace_after {
                        // If the last character is a hexadecimal escape, print a space afterwards
                        // for the escape sequence to consume. That way we're sure it won't
                        // accidentally consume a semantically significant space afterward.
                        self.css.push(b' ');
                    }
                }
            }
        }
    }

    // Note: This function is hot in profiles
    fn print_quoted_with_quote(&mut self, text: &[u8], quote: u8, flags: PrintQuotedFlags) {
        if quote != QUOTE_FOR_URL {
            self.css.push(quote);
        }

        let mut i = 0;
        let mut run_start = 0;

        // Only compute the line length if necessary
        let limit = self.options.line_limit;
        let wrap_long_lines = limit > 0 && quote != QUOTE_FOR_URL && !flags.has(PRINT_QUOTED_NO_WRAP);
        let mut start_line_length = if wrap_long_lines { self.current_line_length().min(limit) } else { 0 };

        while i < text.len() {
            // Wrap long lines that are over the limit using escaped newlines
            if wrap_long_lines && start_line_length + i as isize >= limit {
                if run_start < i {
                    self.print(&text[run_start..i]);
                    run_start = i;
                }
                self.print("\\\n");
                start_line_length -= limit;
            }

            let (c, width) = utf8::decode_rune(&text[i..]);
            let escape = match c {
                // Use a hexadecimal escape for characters that would be invalid escapes
                '\0' | '\r' | '\n' | '\x0c' => EscapeHex,
                '\\' => EscapeBackslash,
                _ if c == char::from(quote) => EscapeBackslash,
                // These characters must be escaped in URL tokens
                '(' | ')' | ' ' | '\t' | '"' | '\'' if quote == QUOTE_FOR_URL => EscapeBackslash,
                // Avoid generating the sequence "</style" in CSS code
                // Note: EqualFold on a fixed five-byte slice can only match ASCII "style".
                '/' if !self.options.unsupported_features.has(compat::INLINE_STYLE)
                    && i >= 1
                    && text[i - 1] == b'<'
                    && text.get(i + 1..i + 6).is_some_and(|s| s.eq_ignore_ascii_case(b"style")) =>
                {
                    EscapeBackslash
                }
                _ if (self.options.ascii_only && !c.is_ascii()) || c == '\u{feff}' => EscapeHex,
                _ => EscapeNone,
            };

            if escape != EscapeNone {
                if run_start < i {
                    self.print(&text[run_start..i]);
                }
                self.print_with_escape(c, escape, &text[i..], false);
                run_start = i + width;
            }
            i += width;
        }

        if run_start < text.len() {
            self.print(&text[run_start..]);
        }
        if quote != QUOTE_FOR_URL {
            self.css.push(quote);
        }
    }

    fn current_line_length(&mut self) -> isize {
        let n = self.css.len();
        // Update "oldLineStart" to the start of the current line
        if let Some(i) = self.css[self.old_line_end..].iter().rposition(|&c| c == b'\r' || c == b'\n') {
            self.old_line_start = self.old_line_end + i + 1;
        }
        self.old_line_end = n;
        (n - self.old_line_start) as isize
    }

    fn print_newline_past_line_limit(&mut self, indent: i32) -> bool {
        if self.current_line_length() < self.options.line_limit {
            return false;
        }
        self.print("\n");
        if !self.options.minify_whitespace {
            self.print_indent(indent);
        }
        true
    }

    fn print_indent(&mut self, indent: i32) {
        let mut n = indent as isize;
        if self.options.line_limit > 0 && n * 2 >= self.options.line_limit {
            n = self.options.line_limit / 2;
        }
        for _ in 0..n {
            self.print("  ");
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[allow(clippy::enum_variant_names)] // These are the names used in the Go code
enum IdentMode {
    IdentNormal,
    IdentHash,
    IdentDimensionUnit,
    IdentDimensionUnitAfterExponent,
}
use IdentMode::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrailingWhitespace {
    MayNeedWhitespaceAfter,
    CanDiscardWhitespaceAfter,
}
use TrailingWhitespace::*;

impl Printer<'_, '_> {
    // Note: This function is hot in profiles
    fn print_ident(&mut self, text: &[u8], mode: IdentMode, whitespace: TrailingWhitespace) {
        // Special escape behavior for the first character
        let mut initial_escape = EscapeNone;
        match mode {
            IdentNormal => {
                if !css_lexer::would_start_identifier_without_escapes(text) {
                    initial_escape = EscapeBackslash;
                }
            }
            IdentDimensionUnit | IdentDimensionUnitAfterExponent => {
                if !css_lexer::would_start_identifier_without_escapes(text) {
                    initial_escape = EscapeBackslash;
                } else if let Some(&c) = text.first() {
                    if c.is_ascii_digit() {
                        // Unit: "2x"
                        initial_escape = EscapeHex;
                    } else if matches!(c, b'e' | b'E') && mode != IdentDimensionUnitAfterExponent {
                        // Unit: "e2x" or "e-2x"
                        if matches!(&text[1..], [b'0'..=b'9', ..] | [b'-', b'0'..=b'9', ..]) {
                            initial_escape = EscapeHex;
                        }
                    }
                }
            }
            IdentHash => {}
        }

        // Fast path: the identifier does not need to be escaped. This fast path is
        // important for performance. For example, doing this sped up end-to-end
        // parsing and printing of a large CSS file from 84ms to 66ms (around 25%
        // faster).
        if initial_escape == EscapeNone && text.iter().all(|&c| c.is_ascii() && css_lexer::is_name_continue(c as char))
        {
            self.print(text);
            return;
        }

        // Slow path: the identifier needs to be escaped
        for (i, c) in utf8::runes(text) {
            let mut escape = EscapeNone;
            if (self.options.ascii_only && !c.is_ascii()) || matches!(c, '\r' | '\n' | '\x0c' | '\u{feff}') {
                // Use a hexadecimal escape for characters that would be invalid escapes
                escape = EscapeHex;
            } else {
                // Escape non-identifier characters
                if !css_lexer::is_name_continue(c) {
                    escape = EscapeBackslash;
                }

                // Special escape behavior for the first character
                if i == 0 && initial_escape != EscapeNone {
                    escape = initial_escape;
                }
            }

            // If the last character is a hexadecimal escape, print a space afterwards
            // for the escape sequence to consume. That way we're sure it won't
            // accidentally consume a semantically significant space afterward.
            let may_need_whitespace_after =
                whitespace == MayNeedWhitespaceAfter && escape != EscapeNone && i + utf8::rune_len(c) == text.len();
            self.print_with_escape(c, escape, &text[i..], may_need_whitespace_after);
        }
    }

    fn print_symbol(&mut self, loc: Loc, reference: ast::Ref, mode: IdentMode, whitespace: TrailingWhitespace) {
        let reference = ast::follow_symbols(self.symbols, reference);
        let original_name = self.symbols.get(reference).original_name;
        let name =
            self.options.local_names.and_then(|names| names.get(&reference)).map_or(original_name, String::as_str);
        if self.options.add_source_mappings {
            let original_name = if original_name == name { "" } else { original_name };
            self.builder.add_source_mapping(loc, original_name, &self.css);
        }
        self.print_ident(name.as_bytes(), mode, whitespace);
    }
}

#[derive(Default)]
struct PrintTokensOpts {
    indent: i32,
    multi_line_comma_period: u8,
    is_declaration: bool,
}

fn function_multi_line_comma_period(token: &Token) -> u8 {
    if token.kind != TFunction {
        return 0;
    }
    let comma_count = token.children.as_ref().unwrap().iter().filter(|t| t.kind == TComma).count();
    // Note: Invalid bytes lower-case to U+FFFD in Go and can't match any of
    // these names. Use Go's simple lower-case mapping for non-ASCII names.
    let Ok(name) = std::str::from_utf8(token.text) else {
        return 0;
    };
    match go_std::strings::to_lower(name).as_str() {
        "linear-gradient"
        | "radial-gradient"
        | "conic-gradient"
        | "repeating-linear-gradient"
        | "repeating-radial-gradient"
        | "repeating-conic-gradient"
            if comma_count >= 2 =>
        {
            1
        }
        "matrix" if comma_count == 5 => 2,
        "matrix3d" if comma_count == 15 => 4,
        _ => 0,
    }
}

impl Printer<'_, '_> {
    fn print_tokens(&mut self, tokens: &[Token], opts: PrintTokensOpts) -> bool {
        let mut has_whitespace_after = tokens.first().is_some_and(|t| t.whitespace.has(css_ast::WHITESPACE_BEFORE));
        let minify = self.options.minify_whitespace;

        // Pretty-print long comma-separated declarations of 3 or more items
        let mut comma_period = opts.multi_line_comma_period as usize;
        if !minify && opts.is_declaration {
            let mut comma_count = 0;
            for t in tokens {
                if t.kind == TComma {
                    comma_count += 1;
                    if comma_count >= 2 {
                        comma_period = 1;
                        break;
                    }
                }
                if t.kind == TFunction && function_multi_line_comma_period(t) > 0 {
                    comma_period = 1;
                    break;
                }
            }
        }

        let mut comma_count = 0;
        for (i, t) in tokens.iter().enumerate() {
            if t.kind == TComma {
                comma_count += 1;
            }
            if t.kind == TWhitespace {
                has_whitespace_after = true;
                continue;
            }
            if has_whitespace_after {
                if comma_period > 0 && (i == 0 || (tokens[i - 1].kind == TComma && comma_count % comma_period == 0)) {
                    self.print("\n");
                    self.print_indent(opts.indent + 1);
                } else if self.options.line_limit <= 0 || !self.print_newline_past_line_limit(opts.indent + 1) {
                    self.print(" ");
                }
            }
            has_whitespace_after = t.whitespace.has(css_ast::WHITESPACE_AFTER)
                || tokens.get(i + 1).is_some_and(|t| t.whitespace.has(css_ast::WHITESPACE_BEFORE));
            let whitespace = if has_whitespace_after { MayNeedWhitespaceAfter } else { CanDiscardWhitespaceAfter };
            if self.options.add_source_mappings {
                self.builder.add_source_mapping(t.loc, "", &self.css);
            }

            match t.kind {
                TIdent => self.print_ident(t.text, IdentNormal, whitespace),
                TSymbol => {
                    let reference =
                        ast::Ref { source_index: self.options.input_source_index, inner_index: t.payload_index };
                    self.print_symbol(t.loc, reference, IdentNormal, whitespace);
                }
                TFunction => {
                    self.print_ident(t.text, IdentNormal, whitespace);
                    self.print("(");
                }
                TDimension => {
                    let value = t.dimension_value();
                    self.print(value);
                    let mode = if value.iter().any(|&c| c == b'e' || c == b'E') {
                        IdentDimensionUnitAfterExponent
                    } else {
                        IdentDimensionUnit
                    };
                    self.print_ident(t.dimension_unit(), mode, whitespace);
                }
                TAtKeyword => {
                    self.print("@");
                    self.print_ident(t.text, IdentNormal, whitespace);
                }
                THash => {
                    self.print("#");
                    self.print_ident(t.text, IdentHash, whitespace);
                }
                TString => self.print_quoted(t.text, PrintQuotedFlags(0)),
                TURL => {
                    let record = &self.import_records[t.payload_index as usize];
                    let text = record.path.text.as_bytes();
                    let mut try_to_avoid_quote = true;
                    let mut flags = PrintQuotedFlags(0);
                    if record.flags.has(ast::CONTAINS_UNIQUE_KEY) {
                        flags |= PRINT_QUOTED_NO_WRAP;

                        // If the caller will be substituting a path here later using string
                        // substitution, then we can't be sure that it will form a valid URL
                        // token when unquoted (e.g. it may contain spaces). So we need to
                        // quote the unique key here just in case. For more info see this
                        // issue: https://github.com/evanw/esbuild/issues/3410
                        try_to_avoid_quote = false;
                    } else if self.options.line_limit > 0
                        && self.current_line_length() + text.len() as isize >= self.options.line_limit
                    {
                        try_to_avoid_quote = false;
                    }
                    self.print("url(");
                    self.print_quoted_with_quote(text, best_quote_char_for_string(text, try_to_avoid_quote), flags);
                    self.print(")");
                    self.record_import_path_for_metafile(t.payload_index);
                }
                TUnterminatedString => {
                    // We must end this with a newline so that this string stays unterminated
                    self.print(t.text);
                    self.print("\n");
                    if !minify {
                        self.print_indent(opts.indent);
                    }
                    has_whitespace_after = false;
                }
                _ => self.print(t.text),
            }

            if let Some(children) = &t.children {
                let child_comma_period =
                    if comma_period > 0 && opts.is_declaration { function_multi_line_comma_period(t) } else { 0 };
                let indent = opts.indent + i32::from(child_comma_period > 0);
                if child_comma_period > 0 && !minify {
                    self.print("\n");
                    self.print_indent(indent + 1);
                }
                self.print_tokens(
                    children,
                    PrintTokensOpts { indent, multi_line_comma_period: child_comma_period, ..Default::default() },
                );
                match t.kind {
                    TFunction | TOpenParen => self.print(")"),
                    TOpenBrace => self.print("}"),
                    TOpenBracket => self.print("]"),
                    _ => {}
                }
            }
        }
        if has_whitespace_after {
            self.print(" ");
        }
        has_whitespace_after
    }
}

#[cfg(test)]
mod tests;
