//! Port of esbuild's Go package "internal/js_printer".

mod bindings;
mod expr;
mod imports;
mod numbers;
mod simplify;
mod stmt;
mod strings;
use arena::{Alloc, Arena};
use ast::{follow_symbols, Ref, INVALID_REF};
use bindings::*;
use go_std::{go_flags, utf8, FxHashMap as HashMap, FxHashSet as HashSet};
use js_ast::*;
use logger::Loc;
use std::io::Write;
use stmt::{CAN_OMIT_STATEMENT, STRIP_EXPORT};

const HEX_CHARS: &[u8; 16] = b"0123456789ABCDEF";
const FIRST_ASCII: u32 = 0x20;
const LAST_ASCII: u32 = 0x7E;
const FIRST_HIGH_SURROGATE: u16 = 0xD800;
const LAST_HIGH_SURROGATE: u16 = 0xDBFF;
const FIRST_LOW_SURROGATE: u16 = 0xDC00;
const LAST_LOW_SURROGATE: u16 = 0xDFFF;

#[inline]
fn escape_bmp(js: &mut Vec<u8>, c: u16) {
    let c = c as usize;
    js.extend_from_slice(&[
        b'\\',
        b'u',
        HEX_CHARS[c >> 12],
        HEX_CHARS[(c >> 8) & 15],
        HEX_CHARS[(c >> 4) & 15],
        HEX_CHARS[c & 15],
    ]);
}

fn escape_identifier_char(js: &mut Vec<u8>, c: u32, unsupported_features: compat::JSFeature) {
    if c <= 0xFFFF {
        escape_bmp(js, c as u16);
    } else if !unsupported_features.has(compat::UNICODE_ESCAPES) {
        write!(js, "\\u{{{c:X}}}").unwrap();
    } else {
        panic!("Internal error: Cannot encode identifier: Unicode escapes are unsupported");
    }
}

pub fn quote_identifier(js: &mut Vec<u8>, name: impl AsRef<[u8]>, unsupported_features: compat::JSFeature) {
    let name = name.as_ref();
    let mut is_ascii = false;
    let mut ascii_start = 0;
    for (i, c) in utf8::runes(name) {
        if (FIRST_ASCII..=LAST_ASCII).contains(&(c as u32)) {
            // Fast path: a run of ASCII characters
            if !is_ascii {
                is_ascii = true;
                ascii_start = i;
            }
        } else {
            // Slow path: escape non-ACSII characters
            if is_ascii {
                js.extend_from_slice(&name[ascii_start..i]);
                is_ascii = false;
            }
            escape_identifier_char(js, c as u32, unsupported_features);
        }
    }
    if is_ascii {
        // Print one final run of ASCII characters
        js.extend_from_slice(&name[ascii_start..]);
    }
}

// Note: The functions below check whether something can be printed as an
// identifier or if it needs to be quoted (e.g. "x.y" vs. "x['y']") using the
// ES5 identifier validity test to maximize cross-platform portability. Even
// though newer JavaScript environments can handle more Unicode characters,
// there isn't a published document that says which Unicode versions are
// supported by which browsers. Even if a character is considered valid in the
// latest version of Unicode, we don't know if the browser we're targeting
// contains an older version of Unicode or not. So for safety, we quote
// anything that isn't guaranteed to be compatible with ES5, the oldest
// JavaScript language target that we support.

pub fn can_escape_identifier(
    name: impl AsRef<[u8]>,
    unsupported_features: compat::JSFeature,
    ascii_only: bool,
) -> bool {
    let name = name.as_ref();
    js_ast::is_identifier_es5_and_es_next(name)
        && (!ascii_only
            || !unsupported_features.has(compat::UNICODE_ESCAPES)
            || !helpers::contains_non_bmp_code_point(name))
}

struct Printer<'a> {
    // Note: Print owns the scratch arena. Temporary nodes live only for this print.
    alloc: Alloc<'a>,
    symbols: &'a ast::SymbolMap<'a>,
    ast_helpers: HelperContext<'a>,
    renamer: &'a dyn renamer::Renamer,
    import_records: &'a [ast::ImportRecord],
    // Note: only compared for identity, never dereferenced.
    call_target: Option<*const ()>,
    expr_comments: &'a HashMap<Loc, Vec<&'a [u8]>>,
    printed_expr_comments: HashSet<Loc>,
    has_legal_comment: HashSet<&'a [u8]>,
    extracted_legal_comments: Vec<Vec<u8>>,
    js: Vec<u8>,
    json_metadata_imports: Vec<String>,
    options: Options<'a>,
    // Note: borrow names independently so they can be used across mutable printer calls.
    mangled_props: &'a HashMap<Ref, String>,
    builder: sourcemap::ChunkBuilder<'a>,
    print_next_indent_as_space: bool,
    stmt_start: isize,
    export_default_start: isize,
    arrow_expr_start: isize,
    for_of_init_start: isize,
    with_nesting: usize,
    prev_op_end: isize,
    need_space_before_dot: isize,
    prev_reg_exp_end: isize,
    no_leading_newline_here: isize,
    old_line_start: usize,
    old_line_end: usize,
    int_to_bytes_buffer: [u8; 64],
    needs_semicolon: bool,
    was_lazy_export: bool,
    prev_op: OpCode,
    module_type: ModuleType,
    // Note: Replaces the empty SBlock body of a synthetic CJS/ESM wrapper so
    // the linker can print borrowed cached AST statements without cloning them.
    pending_wrapper_body: Option<&'a dyn WrapperBodyPrinter<'a>>,
}

// Note: Allows the linker to print borrowed cached AST statements alongside
// newly-synthesized or wrapped statements without cloning untouched subtrees.
pub enum PrintStmt<'a, 'g> {
    Borrowed(&'g Stmt<'g>),
    BorrowedStripExport(&'g Stmt<'g>),
    Owned(Stmt<'a>),
    Wrapper { stmt: Stmt<'a>, body: Vec<PrintStmt<'a, 'g>> },
}

trait WrapperBodyPrinter<'a> {
    fn print_body(&'a self, p: &mut Printer<'a>);
}

impl<'a, 's: 'a, 'g: 'a> WrapperBodyPrinter<'a> for Vec<PrintStmt<'s, 'g>> {
    fn print_body(&'a self, p: &mut Printer<'a>) {
        for stmt in self {
            p.print_semicolon_if_needed();
            p.print_print_stmt(stmt);
        }
    }
}

go_flags! {
    struct PrintQuotedFlags(u8);
    const PRINT_QUOTED_ALLOW_BACKTICK = 1 << 0;
    const PRINT_QUOTED_NO_WRAP = 1 << 1;
}

go_flags! {
    struct PrintExprFlags(u16);
    const IS_NEW_TARGET = 1 << 0;
    const FORBID_IN = 1 << 1;
    const HAS_NON_OPTIONAL_CHAIN_PARENT = 1 << 2;
    const EXPR_RESULT_IS_UNUSED = 1 << 3;
    const DID_ALREADY_SIMPLIFY_UNUSED_EXPRS = 1 << 4;
    const IS_FOLLOWED_BY_OF = 1 << 5;
    const IS_INSIDE_FOR_AWAIT = 1 << 6;
    const IS_DELETE_TARGET = 1 << 7;
    const IS_CALL_TARGET_OR_TEMPLATE_TAG = 1 << 8;
    const IS_PROPERTY_ACCESS_TARGET = 1 << 9;
    const PARENT_WAS_UNARY_OR_BINARY_OR_IF_TEST = 1 << 10;
}

impl<'a> Printer<'a> {
    fn print(&mut self, text: impl AsRef<[u8]>) {
        self.js.extend_from_slice(text.as_ref());
    }

    // This is the same as "print(string(bytes))" without any unnecessary temporary
    // allocations
    fn print_bytes(&mut self, bytes: &[u8]) {
        self.js.extend_from_slice(bytes);
    }

    fn add_source_mapping(&mut self, loc: Loc) {
        if self.options.add_source_mappings {
            self.builder.add_source_mapping(loc, "", &self.js);
        }
    }

    fn add_source_mapping_for_name(&mut self, loc: Loc, name: &[u8], r: Ref) {
        if self.options.add_source_mappings {
            let original_name = self.symbols.get(follow_symbols(self.symbols, r)).original_name;
            self.builder.add_source_mapping(loc, if original_name != name { original_name } else { b"" }, &self.js);
        }
    }

    fn print_indent(&mut self) {
        if self.options.minify_whitespace {
            return;
        }
        if self.print_next_indent_as_space {
            self.print(" ");
            self.print_next_indent_as_space = false;
            return;
        }
        let mut indent = self.options.indent;
        if self.options.line_limit > 0 && indent.wrapping_mul(2) >= self.options.line_limit {
            indent = self.options.line_limit / 2;
        }
        for _ in 0..indent {
            self.print("  ");
        }
    }

    fn mangled_prop_name(&self, r: Ref) -> &'a [u8] {
        let r = follow_symbols(self.symbols, r);
        if let Some(name) = self.mangled_props.get(&r) {
            return name.as_bytes();
        }
        self.renamer.name_for_symbol(r)
    }

    fn try_to_get_imported_enum_value(&self, target: &Expr, name: &str) -> Option<TSEnumValue<'a>> {
        if let E::EImportIdentifier(id) = &target.data {
            let r = follow_symbols(self.symbols, id.r#ref);
            if self.symbols.get(r).kind == ast::SymbolTSEnum {
                return self.options.ts_enums.get(&r)?.get(name.as_bytes()).copied();
            }
        }
        None
    }

    fn try_to_get_imported_enum_value_utf16(&self, target: &Expr, name: &[u16]) -> Option<(TSEnumValue<'a>, &'a [u8])> {
        if let E::EImportIdentifier(id) = &target.data {
            let r = follow_symbols(self.symbols, id.r#ref);
            if self.symbols.get(r).kind == ast::SymbolTSEnum {
                let values = self.options.ts_enums.get(&r)?;
                let name = helpers::utf16_to_string(name);
                let (&name, &value) = values.get_key_value(name.as_slice())?;
                return Some((value, name));
            }
        }
        None
    }

    fn will_print_expr_comments_at_loc(&self, loc: Loc) -> bool {
        !self.options.minify_whitespace
            && !self.expr_comments.is_empty()
            && self.expr_comments.contains_key(&loc)
            && !self.printed_expr_comments.contains(&loc)
    }

    fn will_print_expr_comments_for_any_of(&self, exprs: &[Expr]) -> bool {
        exprs.iter().any(|expr| self.will_print_expr_comments_at_loc(expr.loc))
    }

    fn print_space(&mut self) {
        if !self.options.minify_whitespace {
            self.print(" ");
        }
    }

    fn print_newline(&mut self) {
        if !self.options.minify_whitespace {
            self.print("\n");
        }
    }

    fn current_line_length(&mut self) -> isize {
        let n = self.js.len();
        let stop = self.old_line_end;
        // Update "oldLineStart" to the start of the current line
        for i in (stop..n).rev() {
            if matches!(self.js[i], b'\r' | b'\n') {
                self.old_line_start = i + 1;
                break;
            }
        }
        self.old_line_end = n;
        (n - self.old_line_start) as isize
    }

    fn print_newline_past_line_limit(&mut self) -> bool {
        if self.current_line_length() < self.options.line_limit {
            return false;
        }
        self.print("\n");
        self.print_indent();
        true
    }

    fn print_space_before_operator(&mut self, next: OpCode) {
        if self.prev_op_end == self.js.len() as isize {
            let prev = self.prev_op;
            // "+ + y" => "+ +y"
            // "+ ++ y" => "+ ++y"
            // "x + + y" => "x+ +y"
            // "x ++ + y" => "x+++y"
            // "x + ++ y" => "x+ ++y"
            // "-- >" => "-- >"
            // "< ! --" => "<! --"
            if (matches!(prev, BinOpAdd | UnOpPos) && matches!(next, BinOpAdd | UnOpPos | UnOpPreInc))
                || (matches!(prev, BinOpSub | UnOpNeg) && matches!(next, BinOpSub | UnOpNeg | UnOpPreDec))
                || (prev == UnOpPostDec && next == BinOpGt)
                || (prev == UnOpNot && next == UnOpPreDec && self.js.len() > 1 && self.js[self.js.len() - 2] == b'<')
            {
                self.print(" ");
            }
        }
    }

    fn print_semicolon_after_statement(&mut self) {
        if !self.options.minify_whitespace {
            self.print(";\n");
        } else {
            self.needs_semicolon = true;
        }
    }

    fn print_semicolon_if_needed(&mut self) {
        if self.needs_semicolon {
            self.print(";");
            self.needs_semicolon = false;
        }
    }

    fn print_space_before_identifier(&mut self) {
        let (c, _) = utf8::decode_last_rune(&self.js);
        if is_identifier_continue(c) || self.prev_reg_exp_end == self.js.len() as isize {
            self.print(" ");
        }
    }
}

#[derive(Default)]
pub struct Options<'a> {
    pub require_or_import_meta_for_source: Option<&'a dyn std::ops::Fn(u32) -> RequireOrImportMeta>,
    // Cross-module inlining of TypeScript enums is actually done during printing
    pub ts_enums: HashMap<Ref, HashMap<&'a [u8], TSEnumValue<'a>>>,
    // Cross-module inlining of detected inlinable constants is also done during printing
    pub const_values: HashMap<Ref, ConstValue<'a>>,
    // Property mangling results go here
    pub mangled_props: HashMap<Ref, String>,
    // This will be present if the input file had a source map. In that case we
    // want to map all the way back to the original input file(s).
    pub input_source_map: Option<&'a sourcemap::SourceMap>,
    // If we're writing out a source map, this table of line start indices lets
    // us do binary search on to figure out what line a given AST node came from
    pub line_offset_tables: &'a [sourcemap::LineOffsetTable],
    pub to_common_js_ref: Ref,
    pub to_esm_ref: Ref,
    pub runtime_require_ref: Ref,
    pub unsupported_features: compat::JSFeature,
    pub indent: isize,
    pub line_limit: isize,
    pub output_format: config::Format,
    pub minify_whitespace: bool,
    pub minify_identifiers: bool,
    pub minify_syntax: bool,
    pub ascii_only: bool,
    pub legal_comments: config::LegalComments,
    pub source_map: config::SourceMap,
    pub add_source_mappings: bool,
    pub needs_metafile: bool,
    pub metafile_format: config::MetafileFormat,
}

#[derive(Default, Clone, Copy)]
pub struct RequireOrImportMeta {
    // CommonJS files will return the "require_*" wrapper function and an invalid
    // exports object reference. Lazily-initialized ESM files will return the
    // "init_*" wrapper function and the exports object for that file.
    pub wrapper_ref: Ref,
    pub exports_ref: Ref,
    pub is_wrapper_async: bool,
}

#[derive(Default, Debug)]
pub struct PrintResult {
    pub js: Vec<u8>,
    pub extracted_legal_comments: Vec<Vec<u8>>,
    pub json_metadata_imports: Vec<String>,
    // This source map chunk just contains the VLQ-encoded offsets for the "JS"
    // field above. It's not a full source map. The bundler will be joining many
    // source map chunks together to form the final source map.
    pub source_map_chunk: sourcemap::Chunk,
}

impl<'a> Printer<'a> {
    // JSX tag syntax doesn't support character escapes so non-ASCII identifiers
    // must be printed as UTF-8 even when the charset is set to ASCII.
    fn print_jsx_tag<'tree: 'a>(&mut self, tag_or_nil: Option<&Expr<'tree>>) {
        let Some(tag) = tag_or_nil else { return };
        match &tag.data {
            E::EString(e) => {
                self.add_source_mapping(tag.loc);
                self.print(helpers::utf16_to_string(e.value));
            }
            E::EIdentifier(e) => {
                let name = self.renamer.name_for_symbol(e.r#ref);
                self.add_source_mapping_for_name(tag.loc, name, e.r#ref);
                self.print(name);
            }
            E::EDot(e) => {
                self.print_jsx_tag(Some(&e.target));
                self.print(".");
                self.add_source_mapping(e.name_loc);
                self.print(e.name);
            }
            _ => self.print_expr(tag, LLowest, Default::default()),
        }
    }
}

impl<'a> Printer<'a> {
    fn print_print_stmt<'s: 'a, 'g: 'a>(&mut self, stmt: &'a PrintStmt<'s, 'g>) {
        match stmt {
            PrintStmt::Borrowed(s) => self.print_stmt(s, CAN_OMIT_STATEMENT),
            PrintStmt::BorrowedStripExport(s) => self.print_stmt(s, CAN_OMIT_STATEMENT | STRIP_EXPORT),
            PrintStmt::Owned(s) => self.print_stmt(s, CAN_OMIT_STATEMENT),
            PrintStmt::Wrapper { stmt, body } => {
                debug_assert!(self.pending_wrapper_body.is_none());
                self.pending_wrapper_body = Some(body);
                self.print_stmt(stmt, CAN_OMIT_STATEMENT);
                debug_assert!(self.pending_wrapper_body.is_none());
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn new_with_parts(
        alloc: Alloc<'a>,
        import_records: &'a [ast::ImportRecord],
        module_type: ModuleType,
        expr_comments: &'a HashMap<Loc, Vec<&'a [u8]>>,
        was_lazy_export: bool,
        symbols: &'a ast::SymbolMap<'a>,
        r: &'a dyn renamer::Renamer,
        options: Options<'a>,
        ast_helpers: HelperContext<'a>,
        mangled_props: &'a HashMap<Ref, String>,
    ) -> Self {
        Self {
            alloc,
            symbols,
            renamer: r,
            import_records,
            module_type,
            expr_comments,
            was_lazy_export,
            stmt_start: -1,
            export_default_start: -1,
            arrow_expr_start: -1,
            for_of_init_start: -1,
            prev_op_end: -1,
            need_space_before_dot: -1,
            prev_reg_exp_end: -1,
            no_leading_newline_here: -1,
            builder: sourcemap::make_chunk_builder(
                options.input_source_map,
                options.line_offset_tables,
                options.ascii_only,
            ),
            options,
            ast_helpers,
            mangled_props,
            call_target: None,
            printed_expr_comments: HashSet::default(),
            has_legal_comment: HashSet::default(),
            extracted_legal_comments: Vec::new(),
            js: Vec::new(),
            json_metadata_imports: Vec::new(),
            print_next_indent_as_space: false,
            with_nesting: 0,
            old_line_start: 0,
            old_line_end: 0,
            int_to_bytes_buffer: [0; 64],
            needs_semicolon: false,
            prev_op: Default::default(),
            pending_wrapper_body: None,
        }
    }

    fn new<'tree: 'a>(
        alloc: Alloc<'a>,
        tree: &'a AST<'tree>,
        symbols: &'a ast::SymbolMap<'a>,
        r: &'a dyn renamer::Renamer,
        options: Options<'a>,
        ast_helpers: HelperContext<'a>,
        mangled_props: &'a HashMap<Ref, String>,
    ) -> Self {
        Self::new_with_parts(
            alloc,
            &tree.import_records,
            tree.module_type_data.r#type,
            &tree.expr_comments,
            tree.has_lazy_export,
            symbols,
            r,
            options,
            ast_helpers,
            mangled_props,
        )
    }

    fn finish(self) -> PrintResult {
        let mut result = PrintResult {
            js: self.js,
            json_metadata_imports: self.json_metadata_imports,
            extracted_legal_comments: self.extracted_legal_comments,
            source_map_chunk: Default::default(),
        };
        if self.options.source_map != config::SourceMapNone {
            // This is expensive. Only do this if it's necessary.
            result.source_map_chunk = self.builder.generate_chunk(&result.js);
        }
        result
    }
}

pub fn print(
    tree: &AST<'_>,
    symbols: &ast::SymbolMap<'_>,
    r: &dyn renamer::Renamer,
    mut options: Options<'_>,
) -> PrintResult {
    let scratch = Arena::new();
    let is_unbound = |r| symbols.get(follow_symbols(symbols, r)).kind == ast::SymbolUnbound;
    let mangled_props = std::mem::take(&mut options.mangled_props);
    let mut p =
        Printer::new(scratch.alloc(), tree, symbols, r, options, make_helper_context(&is_unbound), &mangled_props);
    // Add the top-level directive if present
    for directive in &tree.directives {
        p.print_indent();
        p.print_quoted_utf8(directive, Default::default());
        p.print(";");
        p.print_newline();
    }
    for part in &tree.parts {
        for stmt in &part.stmts {
            p.print_stmt(stmt, CAN_OMIT_STATEMENT);
            p.print_semicolon_if_needed();
        }
    }
    p.finish()
}

// Note: Like `print`, but prints borrowed/owned statements directly without
// cloning untouched subtrees, `import_records`, or `expr_comments`.
#[allow(clippy::too_many_arguments)]
pub fn print_stmts<'s, 'g>(
    stmts: &[PrintStmt<'s, 'g>],
    import_records: &[ast::ImportRecord],
    module_type: ModuleType,
    expr_comments: &HashMap<Loc, Vec<&'g [u8]>>,
    was_lazy_export: bool,
    symbols: &ast::SymbolMap<'_>,
    r: &dyn renamer::Renamer,
    mut options: Options<'_>,
) -> PrintResult {
    let scratch = Arena::new();
    let is_unbound = |r| symbols.get(follow_symbols(symbols, r)).kind == ast::SymbolUnbound;
    let mangled_props = std::mem::take(&mut options.mangled_props);
    let mut p = Printer::new_with_parts(
        scratch.alloc(),
        import_records,
        module_type,
        expr_comments,
        was_lazy_export,
        symbols,
        r,
        options,
        make_helper_context(&is_unbound),
        &mangled_props,
    );
    for stmt in stmts {
        p.print_print_stmt(stmt);
        p.print_semicolon_if_needed();
    }
    p.finish()
}

#[cfg(test)]
mod tests;
