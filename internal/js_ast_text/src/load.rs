use go_std::FxHashMap as HashMap;
use std::fmt;
use std::sync::Arc;

use arena::{Alloc, Vec as ArenaVec};
use ast::{
    make_index32, AssertOrWithEntry, AtomicRef, CharFreq, GlobPattern, ImportAssertOrWith, ImportKind, ImportPhase,
    ImportRecord, ImportRecordFlags, Index32, LocRef, NamespaceAlias, Ref, SlotCounts, Symbol, SymbolFlags,
    INVALID_REF,
};
use helpers::GlobPart;
use js_ast::{
    AnnotationFlags, Arg, ArrayBinding, BArray, BIdentifier, BMissing, BObject, Binding, Case, Catch, Class,
    ClassStaticBlock, ClauseItem, ConstValue, Decl, Decorator, EAnnotation, EArray, EArrow, EAwait, EBigInt, EBinary,
    EBoolean, ECall, EClass, EDot, EFunction, EIdentifier, EIf, EImportCall, EImportIdentifier, EImportMeta,
    EImportString, EIndex, EInlinedEnum, EJSXElement, EJSXText, EMissing, ENameOfSymbol, ENew, ENewTarget, ENull,
    ENumber, EObject, EPrivateIdentifier, ERegExp, ERequireResolveString, ERequireString, ESpread, EString, ESuper,
    ETemplate, EThis, EUnary, EUndefined, EYield, EnumValue, ExportStarAlias, ExportsKind, Expr, Finally, Fn, FnBody,
    ModuleTypeData, NamedExport, NamedImport, Part, Property, PropertyBinding, PropertyFlags, SBlock, SBreak, SClass,
    SComment, SContinue, SDebugger, SDirective, SDoWhile, SEmpty, SEnum, SExportClause, SExportDefault, SExportEquals,
    SExportFrom, SExportStar, SExpr, SFor, SForIn, SForOf, SFunction, SIf, SImport, SLabel, SLazyExport, SLocal,
    SNamespace, SReturn, SSwitch, SThrow, STry, STypeScript, SWhile, SWith, Scope, ScopeId, ScopeMember, ScopeTree,
    Stmt, SymbolCallUse, SymbolUse, TSEnumValue, TSNamespaceMember, TSNamespaceMemberData, TSNamespaceMemberEnumNumber,
    TSNamespaceMemberEnumString, TSNamespaceMemberNamespace, TSNamespaceMemberProperty, TSNamespaceMembers,
    TSNamespaceMembersId, TSNamespaceScope, TemplatePart, AST, B, E, S,
};
use logger::{encode_import_attributes, Loc, Path, PathFlags, PrettyPaths, Range, SharedBytes, Source, Span};

use crate::tables::{
    parse_assert_or_with_keyword, parse_call_kind, parse_const_value_kind, parse_exports_kind, parse_flags,
    parse_glob_wildcard, parse_import_item_status, parse_import_kind, parse_import_phase, parse_local_kind,
    parse_module_type, parse_op_code, parse_optional_chain, parse_property_kind, parse_scope_kind,
    parse_strict_mode_kind, parse_symbol_kind, ANNOTATION_FLAG_NAMES, IMPORT_RECORD_FLAG_NAMES, PATH_FLAG_NAMES,
    PROPERTY_FLAG_NAMES, SYMBOL_FLAG_NAMES,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for LoadError {}

/// Loads a `js_ast::AST` from the text format produced by `dump` or Go's
/// `DumpAST`. Panics if the input is malformed; use `try_load` for fallible
/// loading.
pub fn load<'a>(text: &str, alloc: Alloc<'a>) -> AST<'a> {
    try_load(text, alloc).unwrap_or_else(|e| panic!("js_ast_text::load failed: {e}"))
}

/// Fallible version of `load`.
pub fn try_load<'a>(text: &str, alloc: Alloc<'a>) -> Result<AST<'a>, LoadError> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let mut loader = Loader { lines, pos: 0, alloc };
    let ast = loader.parse_ast()?;
    if loader.pos != loader.lines.len() {
        return Err(loader.err(format!("unexpected trailing line: {:?}", loader.lines[loader.pos])));
    }
    Ok(ast)
}

struct Loader<'s, 'a> {
    lines: Vec<&'s str>,
    pos: usize,
    alloc: Alloc<'a>,
}

impl<'s, 'a> Loader<'s, 'a> {
    fn err(&self, message: impl Into<String>) -> LoadError {
        LoadError { line: self.pos + 1, message: message.into() }
    }

    fn err_prev(&self, message: impl Into<String>) -> LoadError {
        LoadError { line: self.pos.max(1), message: message.into() }
    }

    fn peek(&self) -> Option<(usize, &'s str)> {
        let line = *self.lines.get(self.pos)?;
        let spaces = line.bytes().take_while(|&b| b == b' ').count();
        if spaces % 2 != 0 {
            return Some((usize::MAX, line));
        }
        Some((spaces / 2, &line[spaces..]))
    }

    fn peek_at(&self, expected_indent: usize) -> Result<Option<&'s str>, LoadError> {
        let Some((indent, content)) = self.peek() else {
            return Ok(None);
        };
        if indent == usize::MAX {
            return Err(self.err("odd number of leading spaces"));
        }
        if indent == expected_indent {
            Ok(Some(content))
        } else if indent < expected_indent {
            Ok(None)
        } else {
            Err(self.err(format!("unexpected indentation {indent} (expected <= {expected_indent}): {content:?}")))
        }
    }

    fn next_line(&mut self, expected_indent: usize) -> Result<&'s str, LoadError> {
        let Some((indent, content)) = self.peek() else {
            return Err(self.err(format!("unexpected EOF (expected indent {expected_indent})")));
        };
        if indent == usize::MAX {
            return Err(self.err("odd number of leading spaces"));
        }
        if indent != expected_indent {
            return Err(self.err(format!("expected indent {expected_indent}, got {indent}: {content:?}")));
        }
        self.pos += 1;
        Ok(content)
    }

    fn alloc_str(&self, s: &str) -> &'a str {
        self.alloc.str(s)
    }

    fn alloc_bytes(&self, b: &[u8]) -> &'a [u8] {
        self.alloc.slice(b)
    }

    fn alloc_utf16(&self, u: &[u16]) -> &'a [u16] {
        self.alloc.slice(u)
    }

    fn parse_ast(&mut self) -> Result<AST<'a>, LoadError> {
        let header = self.next_line(0)?;
        if header != "AST" {
            return Err(self.err_prev(format!("expected \"AST\", got {header:?}")));
        }

        let mut exports_kind = ExportsKind::ExportsNone;
        let mut exports_ref = Ref::default();
        let mut module_ref = Ref::default();
        let mut wrapper_ref = Ref::default();
        let mut approximate_line_count: i32 = 0;
        let mut nested_scope_slot_counts = SlotCounts::default();
        let mut has_lazy_export = false;
        let mut uses_exports_ref = false;
        let mut uses_module_ref = false;
        let mut export_keyword = Range::default();
        let mut top_level_await_keyword = Range::default();
        let mut live_top_level_await_keyword = Range::default();
        let mut source_map_comment = Span::default();
        let mut hashbang: &'a [u8] = &[];
        let mut url_for_css = String::new();
        let mut directives: Vec<&'a [u8]> = Vec::new();
        let mut module_type_data = ModuleTypeData::default();
        let mut char_freq: Option<Box<CharFreq>> = None;
        let mut manifest_for_yarn_pnp: Option<Expr<'a>> = None;
        let mut expr_comments: HashMap<Loc, Vec<&'a [u8]>> = HashMap::default();
        let mut top_level_symbol_to_parts_from_parser: HashMap<Ref, Vec<u32>> = HashMap::default();
        let mut ts_enums: HashMap<Ref, HashMap<&'a [u8], TSEnumValue<'a>>> = HashMap::default();
        let mut const_values: HashMap<Ref, ConstValue<'a>> = HashMap::default();
        let mut mangled_props: HashMap<&'a [u8], Ref> = HashMap::default();
        let mut reserved_props: HashMap<&'a [u8], bool> = HashMap::default();
        let mut named_imports: HashMap<Ref, NamedImport<'a>> = HashMap::default();
        let mut named_exports: HashMap<&'a str, NamedExport> = HashMap::default();
        let mut export_star_import_records: Vec<u32> = Vec::new();
        let mut symbols: Vec<Symbol<'a>> = Vec::new();
        let mut scopes = ScopeTree::default();
        let mut module_scope = ScopeId(0);
        let mut import_records: Vec<ImportRecord> = Vec::new();
        let mut parts: Vec<Part<'a>> = Vec::new();

        let mut saw_exports_kind = false;
        let mut saw_exports_ref = false;
        let mut saw_module_ref = false;
        let mut saw_wrapper_ref = false;
        let mut saw_symbols = false;
        let mut saw_scopes = false;
        let mut saw_parts = false;

        while let Some(line) = self.peek_at(1)? {
            self.pos += 1;
            let mut sc = Scanner::new(line, self.pos);
            let key = sc.read_key_or_word()?;
            match key {
                "exports_kind:" => {
                    saw_exports_kind = true;
                    let w = sc.read_word()?;
                    exports_kind = parse_exports_kind(w).ok_or_else(|| sc.err(format!("invalid exports_kind: {w}")))?;
                    sc.expect_eol()?;
                }
                "exports_ref:" => {
                    saw_exports_ref = true;
                    exports_ref = sc.read_ref()?;
                    sc.expect_eol()?;
                }
                "module_ref:" => {
                    saw_module_ref = true;
                    module_ref = sc.read_ref()?;
                    sc.expect_eol()?;
                }
                "wrapper_ref:" => {
                    saw_wrapper_ref = true;
                    wrapper_ref = sc.read_ref()?;
                    sc.expect_eol()?;
                }
                "approximate_line_count:" => {
                    approximate_line_count = sc.read_i32()?;
                    sc.expect_eol()?;
                }
                "nested_scope_slot_counts:" => {
                    let xs = sc.read_u32_slice()?;
                    if xs.len() != 4 {
                        return Err(sc.err("expected 4 elements in nested_scope_slot_counts"));
                    }
                    nested_scope_slot_counts = SlotCounts([xs[0], xs[1], xs[2], xs[3]]);
                    sc.expect_eol()?;
                }
                "has_lazy_export" => {
                    has_lazy_export = true;
                    sc.expect_eol()?;
                }
                "uses_exports_ref" => {
                    uses_exports_ref = true;
                    sc.expect_eol()?;
                }
                "uses_module_ref" => {
                    uses_module_ref = true;
                    sc.expect_eol()?;
                }
                "export_keyword:" => {
                    export_keyword = sc.read_range()?;
                    sc.expect_eol()?;
                }
                "top_level_await_keyword:" => {
                    top_level_await_keyword = sc.read_range()?;
                    sc.expect_eol()?;
                }
                "live_top_level_await_keyword:" => {
                    live_top_level_await_keyword = sc.read_range()?;
                    sc.expect_eol()?;
                }
                "source_map_comment:" => {
                    let range = sc.read_range()?;
                    let text = sc.read_quoted_str()?;
                    source_map_comment = Span { text, range };
                    sc.expect_eol()?;
                }
                "hashbang:" => {
                    let b = sc.read_bytes_lit()?;
                    hashbang = self.alloc_bytes(&b);
                    sc.expect_eol()?;
                }
                "url_for_css:" => {
                    url_for_css = sc.read_quoted_str()?;
                    sc.expect_eol()?;
                }
                "directives" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    directives.reserve(n);
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let b = s2.read_bytes_lit()?;
                        s2.expect_eol()?;
                        directives.push(self.alloc_bytes(&b));
                    }
                }
                "module_type_data:" => {
                    let mt = sc.read_word()?;
                    let r#type = parse_module_type(mt).ok_or_else(|| sc.err(format!("invalid module_type: {mt}")))?;
                    let range = sc.read_range()?;
                    sc.expect_eol()?;
                    let mut source = None;
                    if let Some(sub) = self.peek_at(2)? {
                        if sub == "source:" {
                            self.pos += 1;
                            source = Some(Arc::new(self.parse_source(3)?));
                        } else {
                            return Err(self.err(format!("unexpected line under module_type_data: {sub:?}")));
                        }
                    }
                    module_type_data = ModuleTypeData { source, range, r#type };
                }
                "char_freq:" => {
                    let arr = sc.read_i32_array_64()?;
                    sc.expect_eol()?;
                    char_freq = Some(Box::new(CharFreq(arr)));
                }
                "manifest_for_yarn_pnp:" => {
                    let rest = sc.rest();
                    manifest_for_yarn_pnp = Some(self.parse_expr_from_header(rest, 1)?);
                }
                "expr_comments" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let loc = s2.read_at_loc()?;
                        let m = s2.read_count()?;
                        s2.expect_eol()?;
                        let mut list = Vec::with_capacity(m);
                        for _ in 0..m {
                            let cl = self.next_line(3)?;
                            let mut s3 = Scanner::new(cl, self.pos);
                            let b = s3.read_bytes_lit()?;
                            s3.expect_eol()?;
                            list.push(self.alloc_bytes(&b));
                        }
                        expr_comments.insert(loc, list);
                    }
                }
                "top_level_symbol_to_parts" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let r = s2.read_ref_colon()?;
                        let xs = s2.read_u32_slice()?;
                        s2.expect_eol()?;
                        top_level_symbol_to_parts_from_parser.insert(r, xs);
                    }
                }
                "ts_enums" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let r = s2.read_ref()?;
                        let m = s2.read_count()?;
                        s2.expect_eol()?;
                        let mut inner = HashMap::with_capacity_and_hasher(m, Default::default());
                        for _ in 0..m {
                            let kl = self.next_line(3)?;
                            let mut s3 = Scanner::new(kl, self.pos);
                            let k = s3.read_bytes_lit()?;
                            s3.expect_char(':')?;
                            let mut val = TSEnumValue::default();
                            while !s3.is_eol() {
                                let w = s3.read_word_or_kv_key()?;
                                if w == "empty" {
                                    // default
                                } else if w == "string=" {
                                    let u = s3.read_utf16_lit()?;
                                    val.string = Some(self.alloc_utf16(&u));
                                } else if w == "number=" {
                                    val.number = s3.read_f64()?;
                                } else {
                                    return Err(s3.err(format!("unexpected TSEnumValue token: {w}")));
                                }
                            }
                            inner.insert(self.alloc_bytes(&k), val);
                        }
                        ts_enums.insert(r, inner);
                    }
                }
                "const_values" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let r = s2.read_ref_colon()?;
                        let kw = s2.read_word()?;
                        let kind = parse_const_value_kind(kw)
                            .ok_or_else(|| s2.err(format!("invalid ConstValueKind: {kw}")))?;
                        let mut cv = ConstValue { kind, ..Default::default() };
                        while !s2.is_eol() {
                            let w = s2.read_word_or_kv_key()?;
                            if w == "number=" {
                                cv.number = s2.read_f64()?;
                            } else if w == "string=" {
                                let u = s2.read_utf16_lit()?;
                                cv.string = self.alloc_utf16(&u);
                            } else {
                                return Err(s2.err(format!("unexpected ConstValue token: {w}")));
                            }
                        }
                        const_values.insert(r, cv);
                    }
                }
                "mangled_props" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let k = s2.read_bytes_lit()?;
                        s2.expect_char(':')?;
                        let r = s2.read_ref()?;
                        s2.expect_eol()?;
                        mangled_props.insert(self.alloc_bytes(&k), r);
                    }
                }
                "reserved_props" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let k = s2.read_bytes_lit()?;
                        s2.expect_char(':')?;
                        let b = s2.read_bool()?;
                        s2.expect_eol()?;
                        reserved_props.insert(self.alloc_bytes(&k), b);
                    }
                }
                "named_imports" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let r = s2.read_ref_colon()?;
                        let mut ni = NamedImport::default();
                        while !s2.is_eol() {
                            let w = s2.read_word_or_kv_key()?;
                            match w {
                                "alias=" => {
                                    let a = s2.read_bytes_lit()?;
                                    ni.alias = self.alloc_bytes(&a);
                                }
                                "namespace=" => ni.namespace_ref = s2.read_ref()?,
                                "import_record=" => ni.import_record_index = s2.read_u32()?,
                                "alias_loc=" => ni.alias_loc = Loc { start: s2.read_i32()? },
                                "alias_is_star" => ni.alias_is_star = true,
                                "is_exported" => ni.is_exported = true,
                                "local_parts=" => ni.local_parts_with_uses = s2.read_u32_slice()?,
                                _ => {
                                    return Err(s2.err(format!("unexpected NamedImport token: {w}")));
                                }
                            }
                        }
                        named_imports.insert(r, ni);
                    }
                }
                "named_exports" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    for _ in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let k = s2.read_quoted_str()?;
                        s2.expect_char(':')?;
                        let r#ref = s2.read_ref()?;
                        let mut alias_loc = Loc::default();
                        while !s2.is_eol() {
                            let w = s2.read_word_or_kv_key()?;
                            match w {
                                "alias_loc=" => alias_loc = Loc { start: s2.read_i32()? },
                                _ => {
                                    return Err(s2.err(format!("unexpected NamedExport token: {w}")));
                                }
                            }
                        }
                        named_exports.insert(self.alloc_str(&k), NamedExport { r#ref, alias_loc });
                    }
                }
                "export_star_import_records:" => {
                    export_star_import_records = sc.read_u32_slice()?;
                    sc.expect_eol()?;
                }
                "symbols" => {
                    saw_symbols = true;
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    symbols.reserve(n);
                    for i in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let idx = s2.read_usize_colon()?;
                        if idx != i {
                            return Err(s2.err(format!("expected symbol index {i}, got {idx}")));
                        }
                        s2.expect_word("Symbol")?;
                        let orig = s2.read_bytes_lit()?;
                        let mut sym = Symbol { original_name: self.alloc_bytes(&orig), ..Default::default() };
                        while !s2.is_eol() {
                            let w = s2.read_word_or_kv_key()?;
                            match w {
                                "kind=" => {
                                    let kw = s2.read_word()?;
                                    sym.kind = parse_symbol_kind(kw)
                                        .ok_or_else(|| s2.err(format!("invalid SymbolKind: {kw}")))?;
                                }
                                "link=" => sym.link = AtomicRef::new(s2.read_ref()?),
                                "uses=" => sym.use_count_estimate = s2.read_u32()?,
                                "chunk_index=" => sym.chunk_index = make_index32(s2.read_u32()?),
                                "nested_scope_slot=" => {
                                    sym.nested_scope_slot = make_index32(s2.read_u32()?);
                                }
                                "flags=" => {
                                    let fw = s2.read_word()?;
                                    let bits = parse_flags(fw, SYMBOL_FLAG_NAMES, u16::MAX as u64)
                                        .ok_or_else(|| s2.err(format!("invalid SymbolFlags: {fw}")))?;
                                    sym.flags = SymbolFlags(bits as u16);
                                }
                                "import_item_status=" => {
                                    let sw = s2.read_word()?;
                                    sym.import_item_status = parse_import_item_status(sw)
                                        .ok_or_else(|| s2.err(format!("invalid ImportItemStatus: {sw}")))?;
                                }
                                "namespace_alias=" => {
                                    let namespace_ref = s2.read_ref()?;
                                    let alias = s2.read_bytes_lit()?;
                                    sym.namespace_alias = Some(Box::new(NamespaceAlias {
                                        alias: self.alloc_bytes(&alias),
                                        namespace_ref,
                                    }));
                                }
                                _ => return Err(s2.err(format!("unexpected Symbol token: {w}"))),
                            }
                        }
                        symbols.push(sym);
                    }
                }
                "ts_namespace_members" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    scopes.ts_namespace_members.reserve(n);
                    for i in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let idx = s2.read_usize_colon()?;
                        if idx != i {
                            return Err(s2.err(format!("expected ts_namespace_members index {i}, got {idx}")));
                        }
                        let m = s2.read_count()?;
                        s2.expect_eol()?;
                        let mut map = TSNamespaceMembers::with_capacity_and_hasher(m, Default::default());
                        for _ in 0..m {
                            let ml = self.next_line(3)?;
                            let mut s3 = Scanner::new(ml, self.pos);
                            let k = s3.read_bytes_lit()?;
                            s3.expect_char(':')?;
                            let variant = s3.read_word()?;
                            let data = match variant {
                                "Property" => {
                                    TSNamespaceMemberData::TSNamespaceMemberProperty(TSNamespaceMemberProperty)
                                }
                                "Namespace" => {
                                    let id = s3.read_u32()?;
                                    if (id as usize) >= n {
                                        return Err(s3.err(format!("ts_namespace_members id {id} out of range {n}")));
                                    }
                                    TSNamespaceMemberData::TSNamespaceMemberNamespace(TSNamespaceMemberNamespace {
                                        exported_members: TSNamespaceMembersId(id),
                                    })
                                }
                                "EnumNumber" => {
                                    TSNamespaceMemberData::TSNamespaceMemberEnumNumber(TSNamespaceMemberEnumNumber {
                                        value: s3.read_f64()?,
                                    })
                                }
                                "EnumString" => {
                                    let u = s3.read_utf16_lit()?;
                                    TSNamespaceMemberData::TSNamespaceMemberEnumString(TSNamespaceMemberEnumString {
                                        value: self.alloc_utf16(&u),
                                    })
                                }
                                _ => {
                                    return Err(s3.err(format!("unknown TSNamespaceMemberData: {variant}")));
                                }
                            };
                            let mut loc = Loc::default();
                            let mut is_enum_value = false;
                            while !s3.is_eol() {
                                let w = s3.read_word_or_kv_key()?;
                                match w {
                                    "loc=" => loc = Loc { start: s3.read_i32()? },
                                    "is_enum_value" => is_enum_value = true,
                                    _ => {
                                        return Err(s3.err(format!("unexpected TSNamespaceMember token: {w}")));
                                    }
                                }
                            }
                            map.insert(self.alloc_bytes(&k), TSNamespaceMember { data, loc, is_enum_value });
                        }
                        scopes.ts_namespace_members.push(map);
                    }
                }
                "scopes" => {
                    saw_scopes = true;
                    let n = sc.read_count()?;
                    let mut ms_opt: Option<u32> = None;
                    while !sc.is_eol() {
                        let w = sc.read_word_or_kv_key()?;
                        if w == "module_scope=" {
                            ms_opt = Some(sc.read_u32()?);
                        } else {
                            return Err(sc.err(format!("unexpected scopes token: {w}")));
                        }
                    }
                    if let Some(ms) = ms_opt {
                        if (ms as usize) >= n {
                            return Err(self.err_prev(format!("module_scope {ms} out of range {n}")));
                        }
                        module_scope = ScopeId(ms);
                    }
                    scopes.scopes.reserve(n);
                    let ns_count = scopes.ts_namespace_members.len();
                    for i in 0..n {
                        let l = self.next_line(2)?;
                        let mut s2 = Scanner::new(l, self.pos);
                        let idx = s2.read_usize_colon()?;
                        if idx != i {
                            return Err(s2.err(format!("expected scope index {i}, got {idx}")));
                        }
                        s2.expect_word("Scope")?;
                        let mut scope = Scope::default();
                        while !s2.is_eol() {
                            let w = s2.read_word_or_kv_key()?;
                            match w {
                                "kind=" => {
                                    let kw = s2.read_word()?;
                                    scope.kind = parse_scope_kind(kw)
                                        .ok_or_else(|| s2.err(format!("invalid ScopeKind: {kw}")))?;
                                }
                                "strict=" => {
                                    let sw = s2.read_word()?;
                                    scope.strict_mode = parse_strict_mode_kind(sw)
                                        .ok_or_else(|| s2.err(format!("invalid StrictModeKind: {sw}")))?;
                                }
                                "parent=" => {
                                    let pid = s2.read_u32()?;
                                    if (pid as usize) >= n {
                                        return Err(s2.err(format!("parent scope {pid} out of range {n}")));
                                    }
                                    scope.parent = Some(ScopeId(pid));
                                }
                                "use_strict_loc=" => {
                                    scope.use_strict_loc = Loc { start: s2.read_i32()? };
                                }
                                "label=" => scope.label = s2.read_loc_ref()?,
                                "label_stmt_is_loop" => scope.label_stmt_is_loop = true,
                                "contains_direct_eval" => scope.contains_direct_eval = true,
                                "forbid_arguments" => scope.forbid_arguments = true,
                                "is_after_const_local_prefix" => {
                                    scope.is_after_const_local_prefix = true;
                                }
                                _ => return Err(s2.err(format!("unexpected Scope token: {w}"))),
                            }
                        }
                        while let Some(sub) = self.peek_at(3)? {
                            self.pos += 1;
                            let mut s3 = Scanner::new(sub, self.pos);
                            let sk = s3.read_key_or_word()?;
                            match sk {
                                "children:" => {
                                    let ids = s3.read_u32_slice()?;
                                    s3.expect_eol()?;
                                    for id in ids {
                                        if (id as usize) >= n {
                                            return Err(s3.err(format!("child scope {id} out of range {n}")));
                                        }
                                        scope.children.push(ScopeId(id));
                                    }
                                }
                                "members" => {
                                    let m = s3.read_count()?;
                                    s3.expect_eol()?;
                                    for _ in 0..m {
                                        let ml = self.next_line(4)?;
                                        let mut s4 = Scanner::new(ml, self.pos);
                                        let k = s4.read_bytes_lit()?;
                                        s4.expect_char(':')?;
                                        let lr = s4.read_loc_ref()?;
                                        s4.expect_eol()?;
                                        scope
                                            .members
                                            .insert(self.alloc_bytes(&k), ScopeMember { r#ref: lr.r#ref, loc: lr.loc });
                                    }
                                }
                                "replaced" => {
                                    let m = s3.read_count()?;
                                    s3.expect_eol()?;
                                    for _ in 0..m {
                                        let ml = self.next_line(4)?;
                                        let mut s4 = Scanner::new(ml, self.pos);
                                        let lr = s4.read_loc_ref()?;
                                        s4.expect_eol()?;
                                        scope.replaced.push(ScopeMember { r#ref: lr.r#ref, loc: lr.loc });
                                    }
                                }
                                "generated:" => {
                                    scope.generated = s3.read_ref_slice()?;
                                    s3.expect_eol()?;
                                }
                                "ts_namespace:" => {
                                    let mut exported_members = None;
                                    let mut arg_ref = Ref::default();
                                    let mut is_enum_scope = false;
                                    while !s3.is_eol() {
                                        let w = s3.read_word_or_kv_key()?;
                                        match w {
                                            "exported_members=" => {
                                                let id = s3.read_u32()?;
                                                if (id as usize) >= ns_count {
                                                    return Err(s3.err(format!(
                                                        "exported_members {id} out of range {ns_count}"
                                                    )));
                                                }
                                                exported_members = Some(TSNamespaceMembersId(id));
                                            }
                                            "arg_ref=" => arg_ref = s3.read_ref()?,
                                            "is_enum_scope" => is_enum_scope = true,
                                            _ => {
                                                return Err(s3.err(format!("unexpected ts_namespace token: {w}")));
                                            }
                                        }
                                    }
                                    let exported_members = exported_members
                                        .ok_or_else(|| self.err_prev("missing exported_members in ts_namespace"))?;
                                    let mut lazily = HashMap::default();
                                    if let Some(sub4) = self.peek_at(4)? {
                                        self.pos += 1;
                                        let mut s4 = Scanner::new(sub4, self.pos);
                                        s4.expect_word("lazily_generated_propery_accesses")?;
                                        let m = s4.read_count()?;
                                        s4.expect_eol()?;
                                        for _ in 0..m {
                                            let ml = self.next_line(5)?;
                                            let mut s5 = Scanner::new(ml, self.pos);
                                            let k = s5.read_bytes_lit()?;
                                            s5.expect_char(':')?;
                                            let r = s5.read_ref()?;
                                            s5.expect_eol()?;
                                            lazily.insert(self.alloc_bytes(&k), r);
                                        }
                                    }
                                    scope.ts_namespace = Some(Box::new(TSNamespaceScope {
                                        exported_members,
                                        lazily_generated_propery_accesses: lazily,
                                        arg_ref,
                                        is_enum_scope,
                                    }));
                                }
                                _ => {
                                    return Err(s3.err(format!("unexpected scope sub-field: {sk}")));
                                }
                            }
                        }
                        scopes.scopes.push(scope);
                    }
                }
                "import_records" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    import_records.reserve(n);
                    for i in 0..n {
                        import_records.push(self.parse_import_record(2, i)?);
                    }
                }
                "parts" => {
                    saw_parts = true;
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    parts.reserve(n);
                    let scope_count = scopes.scopes.len();
                    for i in 0..n {
                        parts.push(self.parse_part(2, i, scope_count)?);
                    }
                }
                _ => return Err(sc.err(format!("unexpected AST field: {key}"))),
            }
        }

        if !(saw_exports_kind
            && saw_exports_ref
            && saw_module_ref
            && saw_wrapper_ref
            && saw_symbols
            && saw_scopes
            && saw_parts)
        {
            return Err(self.err("AST missing required section"));
        }

        Ok(AST {
            module_type_data,
            parts,
            symbols,
            expr_comments,
            scopes,
            module_scope,
            char_freq,
            manifest_for_yarn_pnp,
            hashbang,
            directives,
            url_for_css,
            top_level_symbol_to_parts_from_parser,
            ts_enums,
            const_values,
            mangled_props,
            reserved_props,
            import_records,
            named_imports,
            named_exports,
            export_star_import_records,
            source_map_comment,
            export_keyword,
            top_level_await_keyword,
            live_top_level_await_keyword,
            exports_ref,
            module_ref,
            wrapper_ref,
            approximate_line_count,
            nested_scope_slot_counts,
            has_lazy_export,
            uses_exports_ref,
            uses_module_ref,
            exports_kind,
        })
    }

    fn parse_source(&mut self, indent: usize) -> Result<Source, LoadError> {
        let mut src = Source::default();
        while let Some(line) = self.peek_at(indent)? {
            self.pos += 1;
            let mut sc = Scanner::new(line, self.pos);
            let k = sc.read_key_or_word()?;
            match k {
                "index:" => {
                    src.index = sc.read_u32()?;
                    sc.expect_eol()?;
                }
                "identifier_name:" => {
                    src.identifier_name = sc.read_quoted_str()?;
                    sc.expect_eol()?;
                }
                "pretty_paths:" => {
                    let abs = sc.read_quoted_str()?;
                    let rel = sc.read_quoted_str()?;
                    sc.expect_eol()?;
                    src.pretty_paths = PrettyPaths { abs, rel };
                }
                "contents:" => {
                    let b = sc.read_bytes_lit()?;
                    sc.expect_eol()?;
                    src.contents = SharedBytes::from(b);
                }
                "key_path:" => {
                    src.key_path = self.parse_path_body(sc, indent)?;
                }
                _ => return Err(sc.err(format!("unexpected Source field: {k}"))),
            }
        }
        Ok(src)
    }

    fn parse_path_body(&mut self, mut sc: Scanner<'s>, indent: usize) -> Result<Path, LoadError> {
        let mut path = Path::default();
        while !sc.is_eol() {
            let w = sc.read_word_or_kv_key()?;
            match w {
                "text=" => path.text = sc.read_bytes_lit()?,
                "namespace=" => path.namespace = sc.read_quoted_str()?,
                "ignored_suffix=" => path.ignored_suffix = sc.read_quoted_str()?,
                "flags=" => {
                    let fw = sc.read_word()?;
                    let bits = parse_flags(fw, PATH_FLAG_NAMES, u8::MAX as u64)
                        .ok_or_else(|| sc.err(format!("invalid PathFlags: {fw}")))?;
                    path.flags = PathFlags(bits as u8);
                }
                _ => return Err(sc.err(format!("unexpected Path token: {w}"))),
            }
        }
        if let Some(sub) = self.peek_at(indent + 1)? {
            self.pos += 1;
            let mut s2 = Scanner::new(sub, self.pos);
            s2.expect_word("import_attributes")?;
            let n = s2.read_count()?;
            s2.expect_eol()?;
            let mut map = std::collections::HashMap::with_capacity(n);
            for _ in 0..n {
                let al = self.next_line(indent + 2)?;
                let mut s3 = Scanner::new(al, self.pos);
                let k = s3.read_quoted_str()?;
                s3.expect_char(':')?;
                let v = s3.read_quoted_str()?;
                s3.expect_eol()?;
                map.insert(k, v);
            }
            path.import_attributes = encode_import_attributes(&map);
        }
        Ok(path)
    }

    fn parse_import_record(&mut self, indent: usize, expected_idx: usize) -> Result<ImportRecord, LoadError> {
        let l = self.next_line(indent)?;
        let mut sc = Scanner::new(l, self.pos);
        let idx = sc.read_usize_colon()?;
        if idx != expected_idx {
            return Err(sc.err(format!("expected import_record index {expected_idx}, got {idx}")));
        }
        sc.expect_word("ImportRecord")?;
        let mut rec = ImportRecord {
            kind: ImportKind::ImportEntryPoint,
            phase: ImportPhase::EvaluationPhase,
            source_index: Index32::default(),
            copy_source_index: Index32::default(),
            ..Default::default()
        };
        while !sc.is_eol() {
            let w = sc.read_word_or_kv_key()?;
            match w {
                "kind=" => {
                    let kw = sc.read_word()?;
                    rec.kind = parse_import_kind(kw).ok_or_else(|| sc.err(format!("invalid ImportKind: {kw}")))?;
                }
                "phase=" => {
                    let pw = sc.read_word()?;
                    rec.phase = parse_import_phase(pw).ok_or_else(|| sc.err(format!("invalid ImportPhase: {pw}")))?;
                }
                "range=" => rec.range = sc.read_range()?,
                "error_handler_loc=" => rec.error_handler_loc = Loc { start: sc.read_i32()? },
                "source_index=" => rec.source_index = make_index32(sc.read_u32()?),
                "copy_source_index=" => rec.copy_source_index = make_index32(sc.read_u32()?),
                "flags=" => {
                    let fw = sc.read_word()?;
                    let bits = parse_flags(fw, IMPORT_RECORD_FLAG_NAMES, u16::MAX as u64)
                        .ok_or_else(|| sc.err(format!("invalid ImportRecordFlags: {fw}")))?;
                    rec.flags = ImportRecordFlags(bits as u16);
                }
                _ => return Err(sc.err(format!("unexpected ImportRecord token: {w}"))),
            }
        }
        while let Some(sub) = self.peek_at(indent + 1)? {
            self.pos += 1;
            let mut s2 = Scanner::new(sub, self.pos);
            let sk = s2.read_key_or_word()?;
            match sk {
                "path:" => {
                    rec.path = self.parse_path_body(s2, indent + 1)?;
                }
                "assert_or_with:" => {
                    let kw = s2.read_word()?;
                    let keyword = parse_assert_or_with_keyword(kw)
                        .ok_or_else(|| s2.err(format!("invalid AssertOrWithKeyword: {kw}")))?;
                    let mut aw = ImportAssertOrWith { keyword, ..Default::default() };
                    while !s2.is_eol() {
                        let w = s2.read_word_or_kv_key()?;
                        match w {
                            "keyword_loc=" => aw.keyword_loc = Loc { start: s2.read_i32()? },
                            "inner_open=" => {
                                aw.inner_open_brace_loc = Loc { start: s2.read_i32()? };
                            }
                            "inner_close=" => {
                                aw.inner_close_brace_loc = Loc { start: s2.read_i32()? };
                            }
                            "outer_open=" => {
                                aw.outer_open_brace_loc = Loc { start: s2.read_i32()? };
                            }
                            "outer_close=" => {
                                aw.outer_close_brace_loc = Loc { start: s2.read_i32()? };
                            }
                            _ => {
                                return Err(s2.err(format!("unexpected assert_or_with token: {w}")));
                            }
                        }
                    }
                    if let Some(el) = self.peek_at(indent + 2)? {
                        self.pos += 1;
                        let mut s3 = Scanner::new(el, self.pos);
                        s3.expect_word("entries")?;
                        let n = s3.read_count()?;
                        s3.expect_eol()?;
                        for _ in 0..n {
                            let item = self.next_line(indent + 3)?;
                            let mut s4 = Scanner::new(item, self.pos);
                            let key = s4.read_utf16_lit()?;
                            s4.expect_word("=")?;
                            let value = s4.read_utf16_lit()?;
                            let mut entry = AssertOrWithEntry { key, value, ..Default::default() };
                            while !s4.is_eol() {
                                let w = s4.read_word_or_kv_key()?;
                                match w {
                                    "key_loc=" => entry.key_loc = Loc { start: s4.read_i32()? },
                                    "value_loc=" => {
                                        entry.value_loc = Loc { start: s4.read_i32()? };
                                    }
                                    "prefer_quoted_key" => entry.prefer_quoted_key = true,
                                    _ => {
                                        return Err(s4.err(format!("unexpected AssertOrWithEntry token: {w}")));
                                    }
                                }
                            }
                            aw.entries.push(entry);
                        }
                    }
                    rec.assert_or_with = Some(Arc::new(aw));
                }
                "glob_pattern:" => {
                    let mut gp = GlobPattern::default();
                    while !s2.is_eol() {
                        let w = s2.read_word_or_kv_key()?;
                        match w {
                            "kind=" => {
                                let kw = s2.read_word()?;
                                gp.kind =
                                    parse_import_kind(kw).ok_or_else(|| s2.err(format!("invalid ImportKind: {kw}")))?;
                            }
                            "export_alias=" => gp.export_alias = s2.read_quoted_str()?,
                            _ => {
                                return Err(s2.err(format!("unexpected glob_pattern token: {w}")));
                            }
                        }
                    }
                    if let Some(pl) = self.peek_at(indent + 2)? {
                        self.pos += 1;
                        let mut s3 = Scanner::new(pl, self.pos);
                        s3.expect_word("parts")?;
                        let n = s3.read_count()?;
                        s3.expect_eol()?;
                        for _ in 0..n {
                            let item = self.next_line(indent + 3)?;
                            let mut s4 = Scanner::new(item, self.pos);
                            let ww = s4.read_word()?;
                            let wildcard =
                                parse_glob_wildcard(ww).ok_or_else(|| s4.err(format!("invalid GlobWildcard: {ww}")))?;
                            let prefix = s4.read_quoted_str()?;
                            s4.expect_eol()?;
                            gp.parts.push(GlobPart { prefix, wildcard });
                        }
                    }
                    rec.glob_pattern = Some(Arc::new(gp));
                }
                _ => return Err(s2.err(format!("unexpected ImportRecord sub-field: {sk}"))),
            }
        }
        Ok(rec)
    }

    fn parse_part(&mut self, indent: usize, expected_idx: usize, scope_count: usize) -> Result<Part<'a>, LoadError> {
        let l = self.next_line(indent)?;
        let mut sc = Scanner::new(l, self.pos);
        let idx = sc.read_usize_colon()?;
        if idx != expected_idx {
            return Err(sc.err(format!("expected part index {expected_idx}, got {idx}")));
        }
        sc.expect_word("Part")?;
        let mut part = Part::default();
        while !sc.is_eol() {
            let w = sc.read_word()?;
            match w {
                "can_be_removed_if_unused" => part.can_be_removed_if_unused = true,
                "force_tree_shaking" => part.force_tree_shaking = true,
                "is_live" => part.is_live = true,
                _ => return Err(sc.err(format!("unexpected Part token: {w}"))),
            }
        }
        while let Some(sub) = self.peek_at(indent + 1)? {
            self.pos += 1;
            let mut s2 = Scanner::new(sub, self.pos);
            let sk = s2.read_key_or_word()?;
            match sk {
                "scopes:" => {
                    let ids = s2.read_u32_slice()?;
                    s2.expect_eol()?;
                    for id in ids {
                        if (id as usize) >= scope_count {
                            return Err(s2.err(format!("part scope {id} out of range {scope_count}")));
                        }
                        part.scopes.push(ScopeId(id));
                    }
                }
                "import_record_indices:" => {
                    part.import_record_indices = s2.read_u32_slice()?;
                    s2.expect_eol()?;
                }
                "declared_symbols" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    for _ in 0..n {
                        let dl = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(dl, self.pos);
                        let r#ref = s3.read_ref()?;
                        let mut is_top_level = false;
                        while !s3.is_eol() {
                            let w = s3.read_word()?;
                            if w == "top_level" {
                                is_top_level = true;
                            } else {
                                return Err(s3.err(format!("unexpected DeclaredSymbol token: {w}")));
                            }
                        }
                        part.declared_symbols.push(js_ast::DeclaredSymbol { r#ref, is_top_level });
                    }
                }
                "symbol_uses" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    for _ in 0..n {
                        let ul = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(ul, self.pos);
                        let r = s3.read_ref_colon()?;
                        let count_estimate = s3.read_u32()?;
                        s3.expect_eol()?;
                        part.symbol_uses.insert(r, SymbolUse { count_estimate });
                    }
                }
                "symbol_call_uses" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    for _ in 0..n {
                        let ul = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(ul, self.pos);
                        let r = s3.read_ref_colon()?;
                        let call_count_estimate = s3.read_u32()?;
                        let single_arg_non_spread_call_count_estimate = s3.read_u32()?;
                        s3.expect_eol()?;
                        part.symbol_call_uses.insert(
                            r,
                            SymbolCallUse { call_count_estimate, single_arg_non_spread_call_count_estimate },
                        );
                    }
                }
                "import_symbol_property_uses" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    for _ in 0..n {
                        let rl = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(rl, self.pos);
                        let r = s3.read_ref()?;
                        let m = s3.read_count()?;
                        s3.expect_eol()?;
                        let mut inner = HashMap::with_capacity_and_hasher(m, Default::default());
                        for _ in 0..m {
                            let kl = self.next_line(indent + 3)?;
                            let mut s4 = Scanner::new(kl, self.pos);
                            let k = s4.read_bytes_lit()?;
                            s4.expect_char(':')?;
                            let count_estimate = s4.read_u32()?;
                            s4.expect_eol()?;
                            inner.insert(self.alloc_bytes(&k), SymbolUse { count_estimate });
                        }
                        part.import_symbol_property_uses.insert(r, inner);
                    }
                }
                "dependencies" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    for _ in 0..n {
                        let dl = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(dl, self.pos);
                        let (source_index, part_index) = s3.read_u32_pair(':')?;
                        s3.expect_eol()?;
                        part.dependencies.push(js_ast::Dependency { source_index, part_index });
                    }
                }
                "stmts" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    part.stmts = self.parse_stmts(indent + 2, n)?;
                }
                _ => return Err(s2.err(format!("unexpected Part sub-field: {sk}"))),
            }
        }
        Ok(part)
    }

    fn parse_stmts(&mut self, indent: usize, n: usize) -> Result<ArenaVec<'a, Stmt<'a>>, LoadError> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            let line = self.next_line(indent)?;
            v.push(self.parse_stmt_from_header(line, indent)?);
        }
        Ok(self.alloc.vec_from_std(v))
    }

    fn parse_exprs(&mut self, indent: usize, n: usize) -> Result<ArenaVec<'a, Expr<'a>>, LoadError> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            let line = self.next_line(indent)?;
            v.push(self.parse_expr_from_header(line, indent)?);
        }
        Ok(self.alloc.vec_from_std(v))
    }

    fn parse_decorators(&mut self, indent: usize, n: usize) -> Result<ArenaVec<'a, Decorator<'a>>, LoadError> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            let line = self.next_line(indent)?;
            let mut sc = Scanner::new(line, self.pos);
            sc.expect_word("Decorator")?;
            let at_loc = sc.read_at_loc()?;
            let mut omit_newline_after = false;
            while !sc.is_eol() {
                let w = sc.read_word()?;
                if w == "omit_newline_after" {
                    omit_newline_after = true;
                } else {
                    return Err(sc.err(format!("unexpected Decorator token: {w}")));
                }
            }
            let vl = self.next_line(indent + 1)?;
            let mut sv = Scanner::new(vl, self.pos);
            sv.expect_word("value:")?;
            let value = self.parse_expr_from_header(sv.rest(), indent + 1)?;
            v.push(Decorator { value, at_loc, omit_newline_after });
        }
        Ok(self.alloc.vec_from_std(v))
    }

    fn parse_sblock_fields(&mut self, indent: usize) -> Result<SBlock<'a>, LoadError> {
        let mut block = SBlock::default();
        while let Some(line) = self.peek_at(indent)? {
            self.pos += 1;
            let mut sc = Scanner::new(line, self.pos);
            let k = sc.read_key_or_word()?;
            match k {
                "close_brace_loc:" => {
                    block.close_brace_loc = Loc { start: sc.read_i32()? };
                    sc.expect_eol()?;
                }
                "stmts" => {
                    let n = sc.read_count()?;
                    sc.expect_eol()?;
                    block.stmts = self.parse_stmts(indent + 1, n)?;
                }
                _ => return Err(sc.err(format!("unexpected SBlock field: {k}"))),
            }
        }
        Ok(block)
    }

    fn parse_fn_body(&mut self, mut sc: Scanner<'s>, indent: usize) -> Result<FnBody<'a>, LoadError> {
        sc.expect_word("FnBody")?;
        let loc = sc.read_at_loc()?;
        let mut close_brace_loc = Loc::default();
        while !sc.is_eol() {
            let w = sc.read_word_or_kv_key()?;
            if w == "close_brace_loc=" {
                close_brace_loc = Loc { start: sc.read_i32()? };
            } else {
                return Err(sc.err(format!("unexpected FnBody token: {w}")));
            }
        }
        let sl = self.next_line(indent + 1)?;
        let mut ss = Scanner::new(sl, self.pos);
        ss.expect_word("stmts")?;
        let n = ss.read_count()?;
        ss.expect_eol()?;
        let stmts = self.parse_stmts(indent + 2, n)?;
        Ok(FnBody { block: SBlock { stmts, close_brace_loc }, loc })
    }

    fn parse_args(&mut self, indent: usize, n: usize) -> Result<ArenaVec<'a, Arg<'a>>, LoadError> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            let line = self.next_line(indent)?;
            let mut sc = Scanner::new(line, self.pos);
            sc.expect_word("Arg")?;
            let mut arg = Arg::default();
            while !sc.is_eol() {
                let w = sc.read_word()?;
                if w == "is_ts_ctor_field" {
                    arg.is_type_script_ctor_field = true;
                } else {
                    return Err(sc.err(format!("unexpected Arg token: {w}")));
                }
            }
            while let Some(sub) = self.peek_at(indent + 1)? {
                self.pos += 1;
                let mut s2 = Scanner::new(sub, self.pos);
                let k = s2.read_key_or_word()?;
                match k {
                    "decorators" => {
                        let m = s2.read_count()?;
                        s2.expect_eol()?;
                        arg.decorators = self.parse_decorators(indent + 2, m)?;
                    }
                    "binding:" => {
                        arg.binding = self.parse_binding_from_header(s2.rest(), indent + 1)?;
                    }
                    "default:" => {
                        arg.default_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                    }
                    _ => return Err(s2.err(format!("unexpected Arg sub-field: {k}"))),
                }
            }
            v.push(arg);
        }
        Ok(self.alloc.vec_from_std(v))
    }

    fn parse_fn(&mut self, mut sc: Scanner<'s>, indent: usize) -> Result<Fn<'a>, LoadError> {
        sc.expect_word("Fn")?;
        let mut f = Fn::default();
        while !sc.is_eol() {
            let w = sc.read_word_or_kv_key()?;
            match w {
                "arguments_ref=" => f.arguments_ref = sc.read_ref()?,
                "name=" => f.name = Some(sc.read_loc_ref()?),
                "open_paren_loc=" => f.open_paren_loc = Loc { start: sc.read_i32()? },
                "is_async" => f.is_async = true,
                "is_generator" => f.is_generator = true,
                "has_rest_arg" => f.has_rest_arg = true,
                "has_if_scope" => f.has_if_scope = true,
                "has_no_side_effects_comment" => f.has_no_side_effects_comment = true,
                "is_unique_formal_parameters" => f.is_unique_formal_parameters = true,
                _ => return Err(sc.err(format!("unexpected Fn token: {w}"))),
            }
        }
        while let Some(sub) = self.peek_at(indent + 1)? {
            self.pos += 1;
            let mut s2 = Scanner::new(sub, self.pos);
            let k = s2.read_key_or_word()?;
            match k {
                "args" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    f.args = self.parse_args(indent + 2, n)?;
                }
                "body:" => {
                    f.body = self.parse_fn_body(s2, indent + 1)?;
                }
                _ => return Err(s2.err(format!("unexpected Fn sub-field: {k}"))),
            }
        }
        Ok(f)
    }

    fn parse_properties(&mut self, indent: usize, n: usize) -> Result<ArenaVec<'a, Property<'a>>, LoadError> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            let line = self.next_line(indent)?;
            let mut sc = Scanner::new(line, self.pos);
            sc.expect_word("Property")?;
            let loc = sc.read_at_loc()?;
            let mut prop = Property { loc, ..Default::default() };
            while !sc.is_eol() {
                let w = sc.read_word_or_kv_key()?;
                match w {
                    "kind=" => {
                        let kw = sc.read_word()?;
                        prop.kind =
                            parse_property_kind(kw).ok_or_else(|| sc.err(format!("invalid PropertyKind: {kw}")))?;
                    }
                    "close_bracket_loc=" => prop.close_bracket_loc = Loc { start: sc.read_i32()? },
                    "flags=" => {
                        let fw = sc.read_word()?;
                        let bits = parse_flags(fw, PROPERTY_FLAG_NAMES, u8::MAX as u64)
                            .ok_or_else(|| sc.err(format!("invalid PropertyFlags: {fw}")))?;
                        prop.flags = PropertyFlags(bits as u8);
                    }
                    _ => return Err(sc.err(format!("unexpected Property token: {w}"))),
                }
            }
            while let Some(sub) = self.peek_at(indent + 1)? {
                self.pos += 1;
                let mut s2 = Scanner::new(sub, self.pos);
                let k = s2.read_key_or_word()?;
                match k {
                    "decorators" => {
                        let m = s2.read_count()?;
                        s2.expect_eol()?;
                        prop.decorators = self.parse_decorators(indent + 2, m)?;
                    }
                    "class_static_block:" => {
                        let sb_loc = s2.read_at_loc()?;
                        let mut close_brace_loc = Loc::default();
                        while !s2.is_eol() {
                            let w = s2.read_word_or_kv_key()?;
                            if w == "close_brace_loc=" {
                                close_brace_loc = Loc { start: s2.read_i32()? };
                            } else {
                                return Err(s2.err(format!("unexpected class_static_block token: {w}")));
                            }
                        }
                        let sl = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(sl, self.pos);
                        s3.expect_word("stmts")?;
                        let m = s3.read_count()?;
                        s3.expect_eol()?;
                        let stmts = self.parse_stmts(indent + 3, m)?;
                        prop.class_static_block = Some(
                            self.alloc
                                .new_box(ClassStaticBlock { block: SBlock { stmts, close_brace_loc }, loc: sb_loc }),
                        );
                    }
                    "key:" => {
                        prop.key = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                    }
                    "value:" => {
                        prop.value_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                    }
                    "initializer:" => {
                        prop.initializer_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                    }
                    _ => return Err(s2.err(format!("unexpected Property sub-field: {k}"))),
                }
            }
            v.push(prop);
        }
        Ok(self.alloc.vec_from_std(v))
    }

    fn parse_class(&mut self, mut sc: Scanner<'s>, indent: usize) -> Result<Class<'a>, LoadError> {
        sc.expect_word("Class")?;
        let mut class = Class::default();
        while !sc.is_eol() {
            let w = sc.read_word_or_kv_key()?;
            match w {
                "name=" => class.name = Some(sc.read_loc_ref()?),
                "class_keyword=" => class.class_keyword = sc.read_range()?,
                "body_loc=" => class.body_loc = Loc { start: sc.read_i32()? },
                "close_brace_loc=" => class.close_brace_loc = Loc { start: sc.read_i32()? },
                "should_lower_standard_decorators" => {
                    class.should_lower_standard_decorators = true;
                }
                "use_define_for_class_fields" => class.use_define_for_class_fields = true,
                _ => return Err(sc.err(format!("unexpected Class token: {w}"))),
            }
        }
        while let Some(sub) = self.peek_at(indent + 1)? {
            self.pos += 1;
            let mut s2 = Scanner::new(sub, self.pos);
            let k = s2.read_key_or_word()?;
            match k {
                "decorators" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    class.decorators = self.parse_decorators(indent + 2, n)?;
                }
                "extends:" => {
                    class.extends_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                }
                "properties" => {
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    class.properties = self.parse_properties(indent + 2, n)?;
                }
                _ => return Err(s2.err(format!("unexpected Class sub-field: {k}"))),
            }
        }
        Ok(class)
    }

    fn parse_clause_items(&mut self, indent: usize, n: usize) -> Result<ArenaVec<'a, ClauseItem<'a>>, LoadError> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            let line = self.next_line(indent)?;
            let mut sc = Scanner::new(line, self.pos);
            sc.expect_word("ClauseItem")?;
            let mut item = ClauseItem::default();
            while !sc.is_eol() {
                let w = sc.read_word_or_kv_key()?;
                match w {
                    "alias=" => {
                        let a = sc.read_quoted_str()?;
                        item.alias = self.alloc_str(&a);
                    }
                    "original_name=" => {
                        let o = sc.read_quoted_str()?;
                        item.original_name = self.alloc_str(&o);
                    }
                    "alias_loc=" => item.alias_loc = Loc { start: sc.read_i32()? },
                    "name=" => item.name = sc.read_loc_ref()?,
                    _ => return Err(sc.err(format!("unexpected ClauseItem token: {w}"))),
                }
            }
            v.push(item);
        }
        Ok(self.alloc.vec_from_std(v))
    }

    fn parse_binding_from_header(&mut self, header: &'s str, indent: usize) -> Result<Binding<'a>, LoadError> {
        let mut sc = Scanner::new(header, self.pos);
        let tag = sc.read_word()?;
        let loc = sc.read_at_loc()?;
        let data = match tag {
            "BMissing" => {
                sc.expect_eol()?;
                B::BMissing(BMissing)
            }
            "BIdentifier" => {
                let r#ref = sc.read_ref()?;
                sc.expect_eol()?;
                B::BIdentifier(BIdentifier { r#ref })
            }
            "BArray" => {
                let mut node = BArray::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "close_bracket_loc=" => {
                            node.close_bracket_loc = Loc { start: sc.read_i32()? };
                        }
                        "has_spread" => node.has_spread = true,
                        "is_single_line" => node.is_single_line = true,
                        _ => return Err(sc.err(format!("unexpected BArray token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("items")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    let mut items = Vec::with_capacity(n);
                    for _ in 0..n {
                        let il = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(il, self.pos);
                        s3.expect_word("ArrayBinding")?;
                        let iloc = s3.read_at_loc()?;
                        s3.expect_eol()?;
                        let mut ab = ArrayBinding { loc: iloc, ..Default::default() };
                        while let Some(fl) = self.peek_at(indent + 3)? {
                            self.pos += 1;
                            let mut s4 = Scanner::new(fl, self.pos);
                            let fk = s4.read_key_or_word()?;
                            match fk {
                                "binding:" => {
                                    ab.binding = self.parse_binding_from_header(s4.rest(), indent + 3)?;
                                }
                                "default:" => {
                                    ab.default_value_or_nil = Some(self.parse_expr_from_header(s4.rest(), indent + 3)?);
                                }
                                _ => {
                                    return Err(s4.err(format!("unexpected ArrayBinding field: {fk}")));
                                }
                            }
                        }
                        items.push(ab);
                    }
                    node.items = self.alloc.vec_from_std(items);
                }
                B::BArray(self.alloc.new_box(node))
            }
            "BObject" => {
                let mut node = BObject::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "close_brace_loc=" => {
                            node.close_brace_loc = Loc { start: sc.read_i32()? };
                        }
                        "is_single_line" => node.is_single_line = true,
                        _ => return Err(sc.err(format!("unexpected BObject token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("properties")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    let mut props = Vec::with_capacity(n);
                    for _ in 0..n {
                        let pl = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(pl, self.pos);
                        s3.expect_word("PropertyBinding")?;
                        let ploc = s3.read_at_loc()?;
                        let mut pb = PropertyBinding { loc: ploc, ..Default::default() };
                        while !s3.is_eol() {
                            let w = s3.read_word_or_kv_key()?;
                            match w {
                                "close_bracket_loc=" => {
                                    pb.close_bracket_loc = Loc { start: s3.read_i32()? };
                                }
                                "is_computed" => pb.is_computed = true,
                                "is_spread" => pb.is_spread = true,
                                "prefer_quoted_key" => pb.prefer_quoted_key = true,
                                _ => {
                                    return Err(s3.err(format!("unexpected PropertyBinding token: {w}")));
                                }
                            }
                        }
                        while let Some(fl) = self.peek_at(indent + 3)? {
                            self.pos += 1;
                            let mut s4 = Scanner::new(fl, self.pos);
                            let fk = s4.read_key_or_word()?;
                            match fk {
                                "key:" => {
                                    pb.key = self.parse_expr_from_header(s4.rest(), indent + 3)?;
                                }
                                "value:" => {
                                    pb.value = self.parse_binding_from_header(s4.rest(), indent + 3)?;
                                }
                                "default:" => {
                                    pb.default_value_or_nil = Some(self.parse_expr_from_header(s4.rest(), indent + 3)?);
                                }
                                _ => {
                                    return Err(s4.err(format!("unexpected PropertyBinding field: {fk}")));
                                }
                            }
                        }
                        props.push(pb);
                    }
                    node.properties = self.alloc.vec_from_std(props);
                }
                B::BObject(self.alloc.new_box(node))
            }
            _ => return Err(sc.err(format!("unknown binding tag: {tag}"))),
        };
        Ok(Binding { data, loc })
    }

    fn parse_expr_from_header(&mut self, header: &'s str, indent: usize) -> Result<Expr<'a>, LoadError> {
        let mut sc = Scanner::new(header, self.pos);
        let tag = sc.read_word()?;
        let loc = sc.read_at_loc()?;
        let data = match tag {
            "EMissing" => {
                sc.expect_eol()?;
                E::EMissing(EMissing)
            }
            "ESuper" => {
                sc.expect_eol()?;
                E::ESuper(ESuper)
            }
            "ENull" => {
                sc.expect_eol()?;
                E::ENull(ENull)
            }
            "EUndefined" => {
                sc.expect_eol()?;
                E::EUndefined(EUndefined)
            }
            "EThis" => {
                sc.expect_eol()?;
                E::EThis(EThis)
            }
            "EBoolean" => {
                let value = sc.read_bool()?;
                sc.expect_eol()?;
                E::EBoolean(EBoolean { value })
            }
            "ENumber" => {
                let value = sc.read_f64()?;
                sc.expect_eol()?;
                E::ENumber(ENumber { value })
            }
            "EBigInt" => {
                let s = sc.read_quoted_str()?;
                sc.expect_eol()?;
                E::EBigInt(self.alloc.new_box(EBigInt { value: self.alloc_str(&s) }))
            }
            "ERegExp" => {
                let b = sc.read_bytes_lit()?;
                sc.expect_eol()?;
                E::ERegExp(self.alloc.new_box(ERegExp { value: self.alloc_bytes(&b) }))
            }
            "EJSXText" => {
                let b = sc.read_bytes_lit()?;
                sc.expect_eol()?;
                E::EJSXText(self.alloc.new_box(EJSXText { raw: self.alloc_bytes(&b) }))
            }
            "ENewTarget" => {
                let range = sc.read_range()?;
                sc.expect_eol()?;
                E::ENewTarget(ENewTarget { range })
            }
            "EImportMeta" => {
                let range_len = sc.read_i32()?;
                sc.expect_eol()?;
                E::EImportMeta(EImportMeta { range_len })
            }
            "EIdentifier" => {
                let r#ref = sc.read_ref()?;
                let mut node = EIdentifier { r#ref, ..Default::default() };
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    match w {
                        "must_keep_due_to_with_stmt" => node.must_keep_due_to_with_stmt = true,
                        "can_be_removed_if_unused" => node.can_be_removed_if_unused = true,
                        "call_can_be_unwrapped_if_unused" => {
                            node.call_can_be_unwrapped_if_unused = true;
                        }
                        _ => return Err(sc.err(format!("unexpected EIdentifier token: {w}"))),
                    }
                }
                E::EIdentifier(self.alloc.new_box(node))
            }
            "EImportIdentifier" => {
                let r#ref = sc.read_ref()?;
                let mut node = EImportIdentifier { r#ref, ..Default::default() };
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    match w {
                        "prefer_quoted_key" => node.prefer_quoted_key = true,
                        "was_originally_identifier" => node.was_originally_identifier = true,
                        _ => {
                            return Err(sc.err(format!("unexpected EImportIdentifier token: {w}")));
                        }
                    }
                }
                E::EImportIdentifier(self.alloc.new_box(node))
            }
            "EPrivateIdentifier" => {
                let r#ref = sc.read_ref()?;
                sc.expect_eol()?;
                E::EPrivateIdentifier(self.alloc.new_box(EPrivateIdentifier { r#ref }))
            }
            "ENameOfSymbol" => {
                let r#ref = sc.read_ref()?;
                let mut has_property_key_comment = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "has_property_key_comment" {
                        has_property_key_comment = true;
                    } else {
                        return Err(sc.err(format!("unexpected ENameOfSymbol token: {w}")));
                    }
                }
                E::ENameOfSymbol(self.alloc.new_box(ENameOfSymbol { r#ref, has_property_key_comment }))
            }
            "EString" => {
                let u = sc.read_utf16_lit()?;
                let mut node = EString { value: self.alloc_utf16(&u), ..Default::default() };
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "legacy_octal_loc=" => node.legacy_octal_loc = Loc { start: sc.read_i32()? },
                        "prefer_template" => node.prefer_template = true,
                        "has_property_key_comment" => node.has_property_key_comment = true,
                        "contains_unique_key" => node.contains_unique_key = true,
                        _ => return Err(sc.err(format!("unexpected EString token: {w}"))),
                    }
                }
                E::EString(self.alloc.new_box(node))
            }
            "ERequireString" => {
                let import_record_index = sc.read_u32()?;
                let mut close_paren_loc = Loc::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "close_paren_loc=" {
                        close_paren_loc = Loc { start: sc.read_i32()? };
                    } else {
                        return Err(sc.err(format!("unexpected ERequireString token: {w}")));
                    }
                }
                E::ERequireString(self.alloc.new_box(ERequireString { import_record_index, close_paren_loc }))
            }
            "ERequireResolveString" => {
                let import_record_index = sc.read_u32()?;
                let mut close_paren_loc = Loc::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "close_paren_loc=" {
                        close_paren_loc = Loc { start: sc.read_i32()? };
                    } else {
                        return Err(sc.err(format!("unexpected ERequireResolveString token: {w}")));
                    }
                }
                E::ERequireResolveString(
                    self.alloc.new_box(ERequireResolveString { import_record_index, close_paren_loc }),
                )
            }
            "EImportString" => {
                let import_record_index = sc.read_u32()?;
                let mut close_paren_loc = Loc::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "close_paren_loc=" {
                        close_paren_loc = Loc { start: sc.read_i32()? };
                    } else {
                        return Err(sc.err(format!("unexpected EImportString token: {w}")));
                    }
                }
                E::EImportString(self.alloc.new_box(EImportString { import_record_index, close_paren_loc }))
            }
            "EImportCall" => {
                let mut node = EImportCall::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "phase=" => {
                            let pw = sc.read_word()?;
                            node.phase =
                                parse_import_phase(pw).ok_or_else(|| sc.err(format!("invalid ImportPhase: {pw}")))?;
                        }
                        "close_paren_loc=" => {
                            node.close_paren_loc = Loc { start: sc.read_i32()? };
                        }
                        _ => return Err(sc.err(format!("unexpected EImportCall token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "expr:" => {
                            node.expr = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                        }
                        "options:" => {
                            node.options_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                        }
                        _ => return Err(s2.err(format!("unexpected EImportCall sub-field: {k}"))),
                    }
                }
                E::EImportCall(self.alloc.new_box(node))
            }
            "EArray" => {
                let mut node = EArray::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "comma_after_spread=" => {
                            node.comma_after_spread = Loc { start: sc.read_i32()? };
                        }
                        "close_bracket_loc=" => {
                            node.close_bracket_loc = Loc { start: sc.read_i32()? };
                        }
                        "is_single_line" => node.is_single_line = true,
                        "is_parenthesized" => node.is_parenthesized = true,
                        _ => return Err(sc.err(format!("unexpected EArray token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("items")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    node.items = self.parse_exprs(indent + 2, n)?;
                }
                E::EArray(self.alloc.new_box(node))
            }
            "EUnary" => {
                let opw = sc.read_word()?;
                let op = parse_op_code(opw).ok_or_else(|| sc.err(format!("invalid OpCode: {opw}")))?;
                let mut node = EUnary { op, ..Default::default() };
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    match w {
                        "was_originally_typeof_identifier" => {
                            node.was_originally_typeof_identifier = true;
                        }
                        "was_originally_delete_of_identifier_or_property_access" => {
                            node.was_originally_delete_of_identifier_or_property_access = true;
                        }
                        _ => return Err(sc.err(format!("unexpected EUnary token: {w}"))),
                    }
                }
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                node.value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                E::EUnary(self.alloc.new_box(node))
            }
            "EBinary" => {
                let opw = sc.read_word()?;
                let op = parse_op_code(opw).ok_or_else(|| sc.err(format!("invalid OpCode: {opw}")))?;
                let mut node = EBinary { op, ..Default::default() };
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_parenthesized" {
                        node.is_parenthesized = true;
                    } else {
                        return Err(sc.err(format!("unexpected EBinary token: {w}")));
                    }
                }
                let ll = self.next_line(indent + 1)?;
                let mut sl = Scanner::new(ll, self.pos);
                sl.expect_word("left:")?;
                node.left = self.parse_expr_from_header(sl.rest(), indent + 1)?;
                let rl = self.next_line(indent + 1)?;
                let mut sr = Scanner::new(rl, self.pos);
                sr.expect_word("right:")?;
                node.right = self.parse_expr_from_header(sr.rest(), indent + 1)?;
                E::EBinary(self.alloc.new_box(node))
            }
            "ENew" => {
                let mut node = ENew::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "close_paren_loc=" => node.close_paren_loc = Loc { start: sc.read_i32()? },
                        "is_multi_line" => node.is_multi_line = true,
                        "can_be_unwrapped_if_unused" => node.can_be_unwrapped_if_unused = true,
                        _ => return Err(sc.err(format!("unexpected ENew token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "target:" => {
                            node.target = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                        }
                        "args" => {
                            let n = s2.read_count()?;
                            s2.expect_eol()?;
                            node.args = self.parse_exprs(indent + 2, n)?;
                        }
                        _ => return Err(s2.err(format!("unexpected ENew sub-field: {k}"))),
                    }
                }
                E::ENew(self.alloc.new_box(node))
            }
            "ECall" => {
                let mut node = ECall::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "close_paren_loc=" => node.close_paren_loc = Loc { start: sc.read_i32()? },
                        "optional_chain=" => {
                            let oc = sc.read_word()?;
                            node.optional_chain = parse_optional_chain(oc)
                                .ok_or_else(|| sc.err(format!("invalid OptionalChain: {oc}")))?;
                        }
                        "kind=" => {
                            let kw = sc.read_word()?;
                            node.kind = parse_call_kind(kw).ok_or_else(|| sc.err(format!("invalid CallKind: {kw}")))?;
                        }
                        "is_multi_line" => node.is_multi_line = true,
                        "can_be_unwrapped_if_unused" => node.can_be_unwrapped_if_unused = true,
                        _ => return Err(sc.err(format!("unexpected ECall token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "target:" => {
                            node.target = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                        }
                        "args" => {
                            let n = s2.read_count()?;
                            s2.expect_eol()?;
                            node.args = self.parse_exprs(indent + 2, n)?;
                        }
                        _ => return Err(s2.err(format!("unexpected ECall sub-field: {k}"))),
                    }
                }
                E::ECall(self.alloc.new_box(node))
            }
            "EDot" => {
                let name = sc.read_quoted_str()?;
                let mut node = EDot { name: self.alloc_str(&name), ..Default::default() };
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "name_loc=" => node.name_loc = Loc { start: sc.read_i32()? },
                        "optional_chain=" => {
                            let oc = sc.read_word()?;
                            node.optional_chain = parse_optional_chain(oc)
                                .ok_or_else(|| sc.err(format!("invalid OptionalChain: {oc}")))?;
                        }
                        "can_be_removed_if_unused" => node.can_be_removed_if_unused = true,
                        "call_can_be_unwrapped_if_unused" => {
                            node.call_can_be_unwrapped_if_unused = true;
                        }
                        "is_symbol_instance" => node.is_symbol_instance = true,
                        _ => return Err(sc.err(format!("unexpected EDot token: {w}"))),
                    }
                }
                let tl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(tl, self.pos);
                s2.expect_word("target:")?;
                node.target = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                E::EDot(self.alloc.new_box(node))
            }
            "EIndex" => {
                let mut node = EIndex::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "close_bracket_loc=" => {
                            node.close_bracket_loc = Loc { start: sc.read_i32()? };
                        }
                        "optional_chain=" => {
                            let oc = sc.read_word()?;
                            node.optional_chain = parse_optional_chain(oc)
                                .ok_or_else(|| sc.err(format!("invalid OptionalChain: {oc}")))?;
                        }
                        "can_be_removed_if_unused" => node.can_be_removed_if_unused = true,
                        "call_can_be_unwrapped_if_unused" => {
                            node.call_can_be_unwrapped_if_unused = true;
                        }
                        "is_symbol_instance" => node.is_symbol_instance = true,
                        _ => return Err(sc.err(format!("unexpected EIndex token: {w}"))),
                    }
                }
                let tl = self.next_line(indent + 1)?;
                let mut st = Scanner::new(tl, self.pos);
                st.expect_word("target:")?;
                node.target = self.parse_expr_from_header(st.rest(), indent + 1)?;
                let il = self.next_line(indent + 1)?;
                let mut si = Scanner::new(il, self.pos);
                si.expect_word("index:")?;
                node.index = self.parse_expr_from_header(si.rest(), indent + 1)?;
                E::EIndex(self.alloc.new_box(node))
            }
            "EArrow" => {
                let mut node = EArrow::default();
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    match w {
                        "is_async" => node.is_async = true,
                        "has_rest_arg" => node.has_rest_arg = true,
                        "prefer_expr" => node.prefer_expr = true,
                        "is_parenthesized" => node.is_parenthesized = true,
                        "has_no_side_effects_comment" => node.has_no_side_effects_comment = true,
                        _ => return Err(sc.err(format!("unexpected EArrow token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "args" => {
                            let n = s2.read_count()?;
                            s2.expect_eol()?;
                            node.args = self.parse_args(indent + 2, n)?;
                        }
                        "body:" => {
                            node.body = self.parse_fn_body(s2, indent + 1)?;
                        }
                        _ => return Err(s2.err(format!("unexpected EArrow sub-field: {k}"))),
                    }
                }
                E::EArrow(self.alloc.new_box(node))
            }
            "EFunction" => {
                let mut is_parenthesized = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_parenthesized" {
                        is_parenthesized = true;
                    } else {
                        return Err(sc.err(format!("unexpected EFunction token: {w}")));
                    }
                }
                let fl = self.next_line(indent + 1)?;
                let mut sf = Scanner::new(fl, self.pos);
                sf.expect_word("fn:")?;
                let r#fn = self.parse_fn(sf, indent + 1)?;
                E::EFunction(self.alloc.new_box(EFunction { r#fn, is_parenthesized }))
            }
            "EClass" => {
                sc.expect_eol()?;
                let cl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(cl, self.pos);
                s2.expect_word("class:")?;
                let class = self.parse_class(s2, indent + 1)?;
                E::EClass(self.alloc.new_box(EClass { class }))
            }
            "EJSXElement" => {
                let mut node = EJSXElement::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "close_loc=" => node.close_loc = Loc { start: sc.read_i32()? },
                        "is_tag_single_line" => node.is_tag_single_line = true,
                        _ => return Err(sc.err(format!("unexpected EJSXElement token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "tag:" => {
                            node.tag_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                        }
                        "properties" => {
                            let n = s2.read_count()?;
                            s2.expect_eol()?;
                            node.properties = self.parse_properties(indent + 2, n)?;
                        }
                        "children" => {
                            let n = s2.read_count()?;
                            s2.expect_eol()?;
                            node.nullable_children = self.parse_exprs(indent + 2, n)?;
                        }
                        _ => return Err(s2.err(format!("unexpected EJSXElement sub-field: {k}"))),
                    }
                }
                E::EJSXElement(self.alloc.new_box(node))
            }
            "EObject" => {
                let mut node = EObject::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "comma_after_spread=" => {
                            node.comma_after_spread = Loc { start: sc.read_i32()? };
                        }
                        "close_brace_loc=" => {
                            node.close_brace_loc = Loc { start: sc.read_i32()? };
                        }
                        "is_single_line" => node.is_single_line = true,
                        "is_parenthesized" => node.is_parenthesized = true,
                        _ => return Err(sc.err(format!("unexpected EObject token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("properties")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    node.properties = self.parse_properties(indent + 2, n)?;
                }
                E::EObject(self.alloc.new_box(node))
            }
            "ESpread" => {
                sc.expect_eol()?;
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                E::ESpread(self.alloc.new_box(ESpread { value }))
            }
            "ETemplate" => {
                let mut node = ETemplate::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "head_loc=" => node.head_loc = Loc { start: sc.read_i32()? },
                        "legacy_octal_loc=" => {
                            node.legacy_octal_loc = Loc { start: sc.read_i32()? };
                        }
                        "can_be_unwrapped_if_unused" => node.can_be_unwrapped_if_unused = true,
                        "tag_was_originally_property_access" => {
                            node.tag_was_originally_property_access = true;
                        }
                        _ => return Err(sc.err(format!("unexpected ETemplate token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "tag:" => {
                            node.tag_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                        }
                        "head_raw:" => {
                            let b = s2.read_bytes_lit()?;
                            s2.expect_eol()?;
                            node.head_raw = self.alloc_bytes(&b);
                        }
                        "head_cooked:" => {
                            let u = s2.read_utf16_lit()?;
                            s2.expect_eol()?;
                            node.head_cooked = self.alloc_utf16(&u);
                        }
                        "parts" => {
                            let n = s2.read_count()?;
                            s2.expect_eol()?;
                            let mut parts = Vec::with_capacity(n);
                            for _ in 0..n {
                                let pl = self.next_line(indent + 2)?;
                                let mut s3 = Scanner::new(pl, self.pos);
                                s3.expect_word("TemplatePart")?;
                                let tail_loc = s3.read_at_loc()?;
                                s3.expect_eol()?;
                                let mut tp = TemplatePart { tail_loc, ..Default::default() };
                                while let Some(fl) = self.peek_at(indent + 3)? {
                                    self.pos += 1;
                                    let mut s4 = Scanner::new(fl, self.pos);
                                    let fk = s4.read_key_or_word()?;
                                    match fk {
                                        "value:" => {
                                            tp.value = self.parse_expr_from_header(s4.rest(), indent + 3)?;
                                        }
                                        "tail_raw:" => {
                                            let b = s4.read_bytes_lit()?;
                                            s4.expect_eol()?;
                                            tp.tail_raw = self.alloc_bytes(&b);
                                        }
                                        "tail_cooked:" => {
                                            let u = s4.read_utf16_lit()?;
                                            s4.expect_eol()?;
                                            tp.tail_cooked = self.alloc_utf16(&u);
                                        }
                                        _ => {
                                            return Err(s4.err(format!("unexpected TemplatePart field: {fk}")));
                                        }
                                    }
                                }
                                parts.push(tp);
                            }
                            node.parts = self.alloc.vec_from_std(parts);
                        }
                        _ => return Err(s2.err(format!("unexpected ETemplate sub-field: {k}"))),
                    }
                }
                E::ETemplate(self.alloc.new_box(node))
            }
            "EInlinedEnum" => {
                let comment = sc.read_bytes_lit()?;
                sc.expect_eol()?;
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                E::EInlinedEnum(self.alloc.new_box(EInlinedEnum { value, comment: self.alloc_bytes(&comment) }))
            }
            "EAnnotation" => {
                let mut flags = AnnotationFlags::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "flags=" {
                        let fw = sc.read_word()?;
                        let bits = parse_flags(fw, ANNOTATION_FLAG_NAMES, u8::MAX as u64)
                            .ok_or_else(|| sc.err(format!("invalid AnnotationFlags: {fw}")))?;
                        flags = AnnotationFlags(bits as u8);
                    } else {
                        return Err(sc.err(format!("unexpected EAnnotation token: {w}")));
                    }
                }
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                E::EAnnotation(self.alloc.new_box(EAnnotation { value, flags }))
            }
            "EAwait" => {
                sc.expect_eol()?;
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                E::EAwait(self.alloc.new_box(EAwait { value }))
            }
            "EYield" => {
                let mut is_star = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_star" {
                        is_star = true;
                    } else {
                        return Err(sc.err(format!("unexpected EYield token: {w}")));
                    }
                }
                let mut value_or_nil = None;
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("value:")?;
                    value_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                }
                E::EYield(self.alloc.new_box(EYield { value_or_nil, is_star }))
            }
            "EIf" => {
                sc.expect_eol()?;
                let tl = self.next_line(indent + 1)?;
                let mut st = Scanner::new(tl, self.pos);
                st.expect_word("test:")?;
                let test = self.parse_expr_from_header(st.rest(), indent + 1)?;
                let yl = self.next_line(indent + 1)?;
                let mut sy = Scanner::new(yl, self.pos);
                sy.expect_word("yes:")?;
                let yes = self.parse_expr_from_header(sy.rest(), indent + 1)?;
                let nl = self.next_line(indent + 1)?;
                let mut sn = Scanner::new(nl, self.pos);
                sn.expect_word("no:")?;
                let no = self.parse_expr_from_header(sn.rest(), indent + 1)?;
                E::EIf(self.alloc.new_box(EIf { test, yes, no }))
            }
            _ => return Err(sc.err(format!("unknown expr tag: {tag}"))),
        };
        Ok(Expr { data, loc })
    }

    fn parse_stmt_from_header(&mut self, header: &'s str, indent: usize) -> Result<Stmt<'a>, LoadError> {
        let mut sc = Scanner::new(header, self.pos);
        let tag = sc.read_word()?;
        let loc = sc.read_at_loc()?;
        let data = match tag {
            "SEmpty" => {
                sc.expect_eol()?;
                S::SEmpty(SEmpty)
            }
            "SDebugger" => {
                sc.expect_eol()?;
                S::SDebugger(SDebugger)
            }
            "STypeScript" => {
                let mut was_declare_class = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "was_declare_class" {
                        was_declare_class = true;
                    } else {
                        return Err(sc.err(format!("unexpected STypeScript token: {w}")));
                    }
                }
                S::STypeScript(STypeScript { was_declare_class })
            }
            "SComment" => {
                let b = sc.read_bytes_lit()?;
                let mut is_legal_comment = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_legal_comment" {
                        is_legal_comment = true;
                    } else {
                        return Err(sc.err(format!("unexpected SComment token: {w}")));
                    }
                }
                S::SComment(self.alloc.new_box(SComment { text: self.alloc_bytes(&b), is_legal_comment }))
            }
            "SDirective" => {
                let u = sc.read_utf16_lit()?;
                let mut legacy_octal_loc = Loc::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "legacy_octal_loc=" {
                        legacy_octal_loc = Loc { start: sc.read_i32()? };
                    } else {
                        return Err(sc.err(format!("unexpected SDirective token: {w}")));
                    }
                }
                S::SDirective(self.alloc.new_box(SDirective { value: self.alloc_utf16(&u), legacy_octal_loc }))
            }
            "SBlock" => {
                let mut node = SBlock::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "close_brace_loc=" {
                        node.close_brace_loc = Loc { start: sc.read_i32()? };
                    } else {
                        return Err(sc.err(format!("unexpected SBlock token: {w}")));
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("stmts")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    node.stmts = self.parse_stmts(indent + 2, n)?;
                }
                S::SBlock(self.alloc.new_box(node))
            }
            "SExportClause" => {
                let mut node = SExportClause::default();
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_single_line" {
                        node.is_single_line = true;
                    } else {
                        return Err(sc.err(format!("unexpected SExportClause token: {w}")));
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("items")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    node.items = self.parse_clause_items(indent + 2, n)?;
                }
                S::SExportClause(self.alloc.new_box(node))
            }
            "SExportFrom" => {
                let mut node = SExportFrom::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "namespace=" => node.namespace_ref = sc.read_ref()?,
                        "import_record=" => node.import_record_index = sc.read_u32()?,
                        "is_single_line" => node.is_single_line = true,
                        _ => return Err(sc.err(format!("unexpected SExportFrom token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("items")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    node.items = self.parse_clause_items(indent + 2, n)?;
                }
                S::SExportFrom(self.alloc.new_box(node))
            }
            "SExportDefault" => {
                let mut default_name = LocRef::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "default_name=" {
                        default_name = sc.read_loc_ref()?;
                    } else {
                        return Err(sc.err(format!("unexpected SExportDefault token: {w}")));
                    }
                }
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_stmt_from_header(s2.rest(), indent + 1)?;
                S::SExportDefault(self.alloc.new_box(SExportDefault { value, default_name }))
            }
            "SExportStar" => {
                let mut node = SExportStar::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "namespace=" => node.namespace_ref = sc.read_ref()?,
                        "import_record=" => node.import_record_index = sc.read_u32()?,
                        "alias=" => {
                            let orig = sc.read_quoted_str()?;
                            let aloc = sc.read_at_loc_no_ws()?;
                            node.alias = Some(
                                self.alloc.new_box(ExportStarAlias { original_name: self.alloc_str(&orig), loc: aloc }),
                            );
                        }
                        _ => return Err(sc.err(format!("unexpected SExportStar token: {w}"))),
                    }
                }
                S::SExportStar(self.alloc.new_box(node))
            }
            "SExportEquals" => {
                sc.expect_eol()?;
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                S::SExportEquals(self.alloc.new_box(SExportEquals { value }))
            }
            "SLazyExport" => {
                sc.expect_eol()?;
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                S::SLazyExport(self.alloc.new_box(SLazyExport { value }))
            }
            "SExpr" => {
                let mut is_from = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_from_class_or_fn_that_can_be_removed_if_unused" {
                        is_from = true;
                    } else {
                        return Err(sc.err(format!("unexpected SExpr token: {w}")));
                    }
                }
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                S::SExpr(
                    self.alloc.new_box(SExpr { value, is_from_class_or_fn_that_can_be_removed_if_unused: is_from }),
                )
            }
            "SEnum" => {
                let mut node = SEnum::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "name=" => node.name = sc.read_loc_ref()?,
                        "arg=" => node.arg = sc.read_ref()?,
                        "is_export" => node.is_export = true,
                        _ => return Err(sc.err(format!("unexpected SEnum token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("values")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    let mut vals = Vec::with_capacity(n);
                    for _ in 0..n {
                        let vl = self.next_line(indent + 2)?;
                        let mut s3 = Scanner::new(vl, self.pos);
                        s3.expect_word("EnumValue")?;
                        let vloc = s3.read_at_loc()?;
                        let name = s3.read_utf16_lit()?;
                        let r#ref = s3.read_ref()?;
                        s3.expect_eol()?;
                        let mut value_or_nil = None;
                        if let Some(sub4) = self.peek_at(indent + 3)? {
                            self.pos += 1;
                            let mut s4 = Scanner::new(sub4, self.pos);
                            s4.expect_word("value:")?;
                            value_or_nil = Some(self.parse_expr_from_header(s4.rest(), indent + 3)?);
                        }
                        vals.push(EnumValue { value_or_nil, name: self.alloc_utf16(&name), r#ref, loc: vloc });
                    }
                    node.values = self.alloc.vec_from_std(vals);
                }
                S::SEnum(self.alloc.new_box(node))
            }
            "SNamespace" => {
                let mut node = SNamespace::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "name=" => node.name = sc.read_loc_ref()?,
                        "arg=" => node.arg = sc.read_ref()?,
                        "is_export" => node.is_export = true,
                        _ => return Err(sc.err(format!("unexpected SNamespace token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("stmts")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    node.stmts = self.parse_stmts(indent + 2, n)?;
                }
                S::SNamespace(self.alloc.new_box(node))
            }
            "SFunction" => {
                let mut is_export = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_export" {
                        is_export = true;
                    } else {
                        return Err(sc.err(format!("unexpected SFunction token: {w}")));
                    }
                }
                let fl = self.next_line(indent + 1)?;
                let mut sf = Scanner::new(fl, self.pos);
                sf.expect_word("fn:")?;
                let r#fn = self.parse_fn(sf, indent + 1)?;
                S::SFunction(self.alloc.new_box(SFunction { r#fn, is_export }))
            }
            "SClass" => {
                let mut is_export = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_export" {
                        is_export = true;
                    } else {
                        return Err(sc.err(format!("unexpected SClass token: {w}")));
                    }
                }
                let cl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(cl, self.pos);
                s2.expect_word("class:")?;
                let class = self.parse_class(s2, indent + 1)?;
                S::SClass(self.alloc.new_box(SClass { class, is_export }))
            }
            "SLabel" => {
                let mut node = SLabel::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "name=" => node.name = sc.read_loc_ref()?,
                        "is_single_line_stmt" => node.is_single_line_stmt = true,
                        _ => return Err(sc.err(format!("unexpected SLabel token: {w}"))),
                    }
                }
                let sl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(sl, self.pos);
                s2.expect_word("stmt:")?;
                node.stmt = self.parse_stmt_from_header(s2.rest(), indent + 1)?;
                S::SLabel(self.alloc.new_box(node))
            }
            "SIf" => {
                let mut node = SIf::default();
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    match w {
                        "is_single_line_yes" => node.is_single_line_yes = true,
                        "is_single_line_no" => node.is_single_line_no = true,
                        _ => return Err(sc.err(format!("unexpected SIf token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "test:" => {
                            node.test = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                        }
                        "yes:" => {
                            node.yes = self.parse_stmt_from_header(s2.rest(), indent + 1)?;
                        }
                        "no:" => {
                            node.no_or_nil = Some(self.parse_stmt_from_header(s2.rest(), indent + 1)?);
                        }
                        _ => return Err(s2.err(format!("unexpected SIf sub-field: {k}"))),
                    }
                }
                S::SIf(self.alloc.new_box(node))
            }
            "SFor" => {
                let mut node = SFor::default();
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    match w {
                        "is_single_line_body" => node.is_single_line_body = true,
                        "is_lowered_for_await" => node.is_lowered_for_await = true,
                        _ => return Err(sc.err(format!("unexpected SFor token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "init:" => {
                            node.init_or_nil = Some(self.parse_stmt_from_header(s2.rest(), indent + 1)?);
                        }
                        "test:" => {
                            node.test_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                        }
                        "update:" => {
                            node.update_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                        }
                        "body:" => {
                            node.body = self.parse_stmt_from_header(s2.rest(), indent + 1)?;
                        }
                        _ => return Err(s2.err(format!("unexpected SFor sub-field: {k}"))),
                    }
                }
                S::SFor(self.alloc.new_box(node))
            }
            "SForIn" => {
                let mut node = SForIn::default();
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_single_line_body" {
                        node.is_single_line_body = true;
                    } else {
                        return Err(sc.err(format!("unexpected SForIn token: {w}")));
                    }
                }
                let il = self.next_line(indent + 1)?;
                let mut si = Scanner::new(il, self.pos);
                si.expect_word("init:")?;
                node.init = self.parse_stmt_from_header(si.rest(), indent + 1)?;
                let vl = self.next_line(indent + 1)?;
                let mut sv = Scanner::new(vl, self.pos);
                sv.expect_word("value:")?;
                node.value = self.parse_expr_from_header(sv.rest(), indent + 1)?;
                let bl = self.next_line(indent + 1)?;
                let mut sb = Scanner::new(bl, self.pos);
                sb.expect_word("body:")?;
                node.body = self.parse_stmt_from_header(sb.rest(), indent + 1)?;
                S::SForIn(self.alloc.new_box(node))
            }
            "SForOf" => {
                let mut node = SForOf::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "await=" => node.r#await = sc.read_range()?,
                        "is_single_line_body" => node.is_single_line_body = true,
                        _ => return Err(sc.err(format!("unexpected SForOf token: {w}"))),
                    }
                }
                let il = self.next_line(indent + 1)?;
                let mut si = Scanner::new(il, self.pos);
                si.expect_word("init:")?;
                node.init = self.parse_stmt_from_header(si.rest(), indent + 1)?;
                let vl = self.next_line(indent + 1)?;
                let mut sv = Scanner::new(vl, self.pos);
                sv.expect_word("value:")?;
                node.value = self.parse_expr_from_header(sv.rest(), indent + 1)?;
                let bl = self.next_line(indent + 1)?;
                let mut sb = Scanner::new(bl, self.pos);
                sb.expect_word("body:")?;
                node.body = self.parse_stmt_from_header(sb.rest(), indent + 1)?;
                S::SForOf(self.alloc.new_box(node))
            }
            "SDoWhile" => {
                sc.expect_eol()?;
                let bl = self.next_line(indent + 1)?;
                let mut sb = Scanner::new(bl, self.pos);
                sb.expect_word("body:")?;
                let body = self.parse_stmt_from_header(sb.rest(), indent + 1)?;
                let tl = self.next_line(indent + 1)?;
                let mut st = Scanner::new(tl, self.pos);
                st.expect_word("test:")?;
                let test = self.parse_expr_from_header(st.rest(), indent + 1)?;
                S::SDoWhile(self.alloc.new_box(SDoWhile { body, test }))
            }
            "SWhile" => {
                let mut is_single_line_body = false;
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    if w == "is_single_line_body" {
                        is_single_line_body = true;
                    } else {
                        return Err(sc.err(format!("unexpected SWhile token: {w}")));
                    }
                }
                let tl = self.next_line(indent + 1)?;
                let mut st = Scanner::new(tl, self.pos);
                st.expect_word("test:")?;
                let test = self.parse_expr_from_header(st.rest(), indent + 1)?;
                let bl = self.next_line(indent + 1)?;
                let mut sb = Scanner::new(bl, self.pos);
                sb.expect_word("body:")?;
                let body = self.parse_stmt_from_header(sb.rest(), indent + 1)?;
                S::SWhile(self.alloc.new_box(SWhile { test, body, is_single_line_body }))
            }
            "SWith" => {
                let mut node = SWith::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "body_loc=" => node.body_loc = Loc { start: sc.read_i32()? },
                        "is_single_line_body" => node.is_single_line_body = true,
                        _ => return Err(sc.err(format!("unexpected SWith token: {w}"))),
                    }
                }
                let vl = self.next_line(indent + 1)?;
                let mut sv = Scanner::new(vl, self.pos);
                sv.expect_word("value:")?;
                node.value = self.parse_expr_from_header(sv.rest(), indent + 1)?;
                let bl = self.next_line(indent + 1)?;
                let mut sb = Scanner::new(bl, self.pos);
                sb.expect_word("body:")?;
                node.body = self.parse_stmt_from_header(sb.rest(), indent + 1)?;
                S::SWith(self.alloc.new_box(node))
            }
            "STry" => {
                let mut node = STry::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "block_loc=" {
                        node.block_loc = Loc { start: sc.read_i32()? };
                    } else {
                        return Err(sc.err(format!("unexpected STry token: {w}")));
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "block:" => {
                            s2.expect_eol()?;
                            node.block = self.parse_sblock_fields(indent + 2)?;
                        }
                        "catch:" => {
                            let cloc = s2.read_at_loc()?;
                            let mut c = Catch { loc: cloc, ..Default::default() };
                            while !s2.is_eol() {
                                let w = s2.read_word_or_kv_key()?;
                                if w == "block_loc=" {
                                    c.block_loc = Loc { start: s2.read_i32()? };
                                } else {
                                    return Err(s2.err(format!("unexpected catch token: {w}")));
                                }
                            }
                            if let Some(sub3) = self.peek_at(indent + 2)? {
                                if sub3.starts_with("binding:") {
                                    self.pos += 1;
                                    let mut s3 = Scanner::new(sub3, self.pos);
                                    s3.expect_word("binding:")?;
                                    c.binding_or_nil = Some(self.parse_binding_from_header(s3.rest(), indent + 2)?);
                                }
                            }
                            c.block = self.parse_sblock_fields(indent + 2)?;
                            node.catch = Some(self.alloc.new_box(c));
                        }
                        "finally:" => {
                            let floc = s2.read_at_loc()?;
                            s2.expect_eol()?;
                            let block = self.parse_sblock_fields(indent + 2)?;
                            node.finally = Some(self.alloc.new_box(Finally { block, loc: floc }));
                        }
                        _ => return Err(s2.err(format!("unexpected STry sub-field: {k}"))),
                    }
                }
                S::STry(self.alloc.new_box(node))
            }
            "SSwitch" => {
                let mut node = SSwitch::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "body_loc=" => node.body_loc = Loc { start: sc.read_i32()? },
                        "close_brace_loc=" => {
                            node.close_brace_loc = Loc { start: sc.read_i32()? };
                        }
                        _ => return Err(sc.err(format!("unexpected SSwitch token: {w}"))),
                    }
                }
                while let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    let k = s2.read_key_or_word()?;
                    match k {
                        "test:" => {
                            node.test = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                        }
                        "cases" => {
                            let n = s2.read_count()?;
                            s2.expect_eol()?;
                            let mut cases = Vec::with_capacity(n);
                            for _ in 0..n {
                                let cl = self.next_line(indent + 2)?;
                                let mut s3 = Scanner::new(cl, self.pos);
                                s3.expect_word("Case")?;
                                let cloc = s3.read_at_loc()?;
                                s3.expect_eol()?;
                                let mut case = Case { loc: cloc, ..Default::default() };
                                while let Some(fl) = self.peek_at(indent + 3)? {
                                    self.pos += 1;
                                    let mut s4 = Scanner::new(fl, self.pos);
                                    let fk = s4.read_key_or_word()?;
                                    match fk {
                                        "value:" => {
                                            case.value_or_nil =
                                                Some(self.parse_expr_from_header(s4.rest(), indent + 3)?);
                                        }
                                        "body" => {
                                            let m = s4.read_count()?;
                                            s4.expect_eol()?;
                                            case.body = self.parse_stmts(indent + 4, m)?;
                                        }
                                        _ => {
                                            return Err(s4.err(format!("unexpected Case field: {fk}")));
                                        }
                                    }
                                }
                                cases.push(case);
                            }
                            node.cases = self.alloc.vec_from_std(cases);
                        }
                        _ => return Err(s2.err(format!("unexpected SSwitch sub-field: {k}"))),
                    }
                }
                S::SSwitch(self.alloc.new_box(node))
            }
            "SImport" => {
                let mut node = SImport::default();
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    match w {
                        "namespace=" => node.namespace_ref = sc.read_ref()?,
                        "import_record=" => node.import_record_index = sc.read_u32()?,
                        "default_name=" => node.default_name = Some(sc.read_loc_ref()?),
                        "star_name_loc=" => {
                            node.star_name_loc = Some(Loc { start: sc.read_i32()? });
                        }
                        "is_single_line" => node.is_single_line = true,
                        _ => return Err(sc.err(format!("unexpected SImport token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("items")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    node.items = Some(self.parse_clause_items(indent + 2, n)?);
                }
                S::SImport(self.alloc.new_box(node))
            }
            "SReturn" => {
                sc.expect_eol()?;
                let mut value_or_nil = None;
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("value:")?;
                    value_or_nil = Some(self.parse_expr_from_header(s2.rest(), indent + 1)?);
                }
                S::SReturn(self.alloc.new_box(SReturn { value_or_nil }))
            }
            "SThrow" => {
                sc.expect_eol()?;
                let vl = self.next_line(indent + 1)?;
                let mut s2 = Scanner::new(vl, self.pos);
                s2.expect_word("value:")?;
                let value = self.parse_expr_from_header(s2.rest(), indent + 1)?;
                S::SThrow(self.alloc.new_box(SThrow { value }))
            }
            "SLocal" => {
                let kw = sc.read_word()?;
                let kind = parse_local_kind(kw).ok_or_else(|| sc.err(format!("invalid LocalKind: {kw}")))?;
                let mut node = SLocal { kind, ..Default::default() };
                while !sc.is_eol() {
                    let w = sc.read_word()?;
                    match w {
                        "is_export" => node.is_export = true,
                        "was_ts_import_equals" => node.was_ts_import_equals = true,
                        _ => return Err(sc.err(format!("unexpected SLocal token: {w}"))),
                    }
                }
                if let Some(sub) = self.peek_at(indent + 1)? {
                    self.pos += 1;
                    let mut s2 = Scanner::new(sub, self.pos);
                    s2.expect_word("decls")?;
                    let n = s2.read_count()?;
                    s2.expect_eol()?;
                    let mut decls = Vec::with_capacity(n);
                    for _ in 0..n {
                        let dl = self.next_line(indent + 2)?;
                        if dl != "Decl" {
                            return Err(self.err_prev(format!("expected \"Decl\", got {dl:?}")));
                        }
                        let mut decl = Decl::default();
                        while let Some(fl) = self.peek_at(indent + 3)? {
                            self.pos += 1;
                            let mut s3 = Scanner::new(fl, self.pos);
                            let fk = s3.read_key_or_word()?;
                            match fk {
                                "binding:" => {
                                    decl.binding = self.parse_binding_from_header(s3.rest(), indent + 3)?;
                                }
                                "value:" => {
                                    decl.value_or_nil = Some(self.parse_expr_from_header(s3.rest(), indent + 3)?);
                                }
                                _ => return Err(s3.err(format!("unexpected Decl field: {fk}"))),
                            }
                        }
                        decls.push(decl);
                    }
                    node.decls = self.alloc.vec_from_std(decls);
                }
                S::SLocal(self.alloc.new_box(node))
            }
            "SBreak" => {
                let mut label = None;
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "label=" {
                        label = Some(sc.read_loc_ref()?);
                    } else {
                        return Err(sc.err(format!("unexpected SBreak token: {w}")));
                    }
                }
                S::SBreak(self.alloc.new_box(SBreak { label }))
            }
            "SContinue" => {
                let mut label = None;
                while !sc.is_eol() {
                    let w = sc.read_word_or_kv_key()?;
                    if w == "label=" {
                        label = Some(sc.read_loc_ref()?);
                    } else {
                        return Err(sc.err(format!("unexpected SContinue token: {w}")));
                    }
                }
                S::SContinue(self.alloc.new_box(SContinue { label }))
            }
            _ => return Err(sc.err(format!("unknown stmt tag: {tag}"))),
        };
        Ok(Stmt { data, loc })
    }
}

struct Scanner<'s> {
    s: &'s str,
    pos: usize,
    line: usize,
}

impl<'s> Scanner<'s> {
    fn new(s: &'s str, line: usize) -> Self {
        Self { s, pos: 0, line }
    }

    fn err(&self, message: impl Into<String>) -> LoadError {
        LoadError { line: self.line, message: message.into() }
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.s.as_bytes().get(self.pos) {
            if *b == b' ' {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn is_eol(&mut self) -> bool {
        self.skip_ws();
        self.pos >= self.s.len()
    }

    fn expect_eol(&mut self) -> Result<(), LoadError> {
        self.skip_ws();
        if self.pos != self.s.len() {
            return Err(self.err(format!("unexpected trailing text: {:?}", &self.s[self.pos..])));
        }
        Ok(())
    }

    fn rest(&mut self) -> &'s str {
        self.skip_ws();
        let r = &self.s[self.pos..];
        self.pos = self.s.len();
        r
    }

    fn read_word(&mut self) -> Result<&'s str, LoadError> {
        self.skip_ws();
        let start = self.pos;
        while let Some(&b) = self.s.as_bytes().get(self.pos) {
            if b == b' ' {
                break;
            }
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.err("expected token, found end of line"));
        }
        Ok(&self.s[start..self.pos])
    }

    fn read_key_or_word(&mut self) -> Result<&'s str, LoadError> {
        self.read_word()
    }

    /// Reads either `key=` (stopping right after `=`) or a bare flag word (stopping at space).
    fn read_word_or_kv_key(&mut self) -> Result<&'s str, LoadError> {
        self.skip_ws();
        let start = self.pos;
        while let Some(&b) = self.s.as_bytes().get(self.pos) {
            if b == b' ' {
                break;
            }
            self.pos += 1;
            if b == b'=' {
                break;
            }
        }
        if self.pos == start {
            return Err(self.err("expected key or flag, found end of line"));
        }
        Ok(&self.s[start..self.pos])
    }

    fn expect_word(&mut self, expected: &str) -> Result<(), LoadError> {
        let got = self.read_word()?;
        if got != expected {
            return Err(self.err(format!("expected {expected:?}, got {got:?}")));
        }
        Ok(())
    }

    fn expect_char(&mut self, expected: char) -> Result<(), LoadError> {
        let rest = &self.s[self.pos..];
        if let Some(ch) = rest.chars().next() {
            if ch == expected {
                self.pos += ch.len_utf8();
                return Ok(());
            }
        }
        Err(self.err(format!("expected {expected:?} at {rest:?}")))
    }

    fn read_i32(&mut self) -> Result<i32, LoadError> {
        let w = self.read_word()?;
        w.parse::<i32>().map_err(|_| self.err(format!("invalid i32: {w}")))
    }

    fn read_u32(&mut self) -> Result<u32, LoadError> {
        let w = self.read_word()?;
        w.parse::<u32>().map_err(|_| self.err(format!("invalid u32: {w}")))
    }

    fn read_bool(&mut self) -> Result<bool, LoadError> {
        let w = self.read_word()?;
        match w {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(self.err(format!("invalid bool: {w}"))),
        }
    }

    fn read_usize_colon(&mut self) -> Result<usize, LoadError> {
        let w = self.read_word()?;
        let num = w.strip_suffix(':').ok_or_else(|| self.err(format!("expected '<n>:', got {w}")))?;
        num.parse::<usize>().map_err(|_| self.err(format!("invalid index: {num}")))
    }

    fn read_at_loc(&mut self) -> Result<Loc, LoadError> {
        let w = self.read_word()?;
        let num = w.strip_prefix('@').ok_or_else(|| self.err(format!("expected '@<loc>', got {w}")))?;
        let start = num.parse::<i32>().map_err(|_| self.err(format!("invalid loc: {num}")))?;
        Ok(Loc { start })
    }

    fn read_at_loc_no_ws(&mut self) -> Result<Loc, LoadError> {
        self.expect_char('@')?;
        let start = self.pos;
        while let Some(&b) = self.s.as_bytes().get(self.pos) {
            if b == b' ' {
                break;
            }
            self.pos += 1;
        }
        let num = &self.s[start..self.pos];
        let v = num.parse::<i32>().map_err(|_| self.err(format!("invalid loc: {num}")))?;
        Ok(Loc { start: v })
    }

    fn read_range(&mut self) -> Result<Range, LoadError> {
        let w = self.read_word()?;
        let (a, b) = w.split_once('+').ok_or_else(|| self.err(format!("expected '<start>+<len>', got {w}")))?;
        let start = a.parse::<i32>().map_err(|_| self.err(format!("invalid range start: {a}")))?;
        let len = b.parse::<i32>().map_err(|_| self.err(format!("invalid range len: {b}")))?;
        Ok(Range { loc: Loc { start }, len })
    }

    fn parse_ref_str(&self, w: &str) -> Result<Ref, LoadError> {
        if w == "invalid" {
            return Ok(INVALID_REF);
        }
        let (a, b) =
            w.split_once(':').ok_or_else(|| self.err(format!("expected 'invalid' or '<src>:<idx>', got {w}")))?;
        let source_index = a.parse::<u32>().map_err(|_| self.err(format!("invalid ref source_index: {a}")))?;
        let inner_index = b.parse::<u32>().map_err(|_| self.err(format!("invalid ref inner_index: {b}")))?;
        Ok(Ref { source_index, inner_index })
    }

    fn read_ref(&mut self) -> Result<Ref, LoadError> {
        let w = self.read_word()?;
        self.parse_ref_str(w)
    }

    fn read_ref_colon(&mut self) -> Result<Ref, LoadError> {
        let w = self.read_word()?;
        let r = w.strip_suffix(':').ok_or_else(|| self.err(format!("expected '<ref>:', got {w}")))?;
        self.parse_ref_str(r)
    }

    fn read_loc_ref(&mut self) -> Result<LocRef, LoadError> {
        let w = self.read_word()?;
        let (r_str, l_str) = w.split_once('@').ok_or_else(|| self.err(format!("expected '<ref>@<loc>', got {w}")))?;
        let r#ref = self.parse_ref_str(r_str)?;
        let start = l_str.parse::<i32>().map_err(|_| self.err(format!("invalid loc: {l_str}")))?;
        Ok(LocRef { loc: Loc { start }, r#ref })
    }

    fn read_u32_pair(&mut self, sep: char) -> Result<(u32, u32), LoadError> {
        let w = self.read_word()?;
        let (a, b) = w.split_once(sep).ok_or_else(|| self.err(format!("expected pair: {w}")))?;
        let x = a.parse::<u32>().map_err(|_| self.err(format!("invalid u32: {a}")))?;
        let y = b.parse::<u32>().map_err(|_| self.err(format!("invalid u32: {b}")))?;
        Ok((x, y))
    }

    fn read_count(&mut self) -> Result<usize, LoadError> {
        let w = self.read_word()?;
        let inner = w
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or_else(|| self.err(format!("expected '[N]', got {w}")))?;
        inner.parse::<usize>().map_err(|_| self.err(format!("invalid count: {inner}")))
    }

    fn read_bracketed(&mut self) -> Result<&'s str, LoadError> {
        self.skip_ws();
        if !self.s[self.pos..].starts_with('[') {
            return Err(self.err(format!("expected '[', got {:?}", &self.s[self.pos..])));
        }
        let start = self.pos + 1;
        let close = self.s[start..].find(']').ok_or_else(|| self.err("unterminated '['"))?;
        let inner = &self.s[start..start + close];
        self.pos = start + close + 1;
        Ok(inner)
    }

    fn read_u32_slice(&mut self) -> Result<Vec<u32>, LoadError> {
        let inner = self.read_bracketed()?;
        if inner.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for part in inner.split(", ") {
            let v = part.parse::<u32>().map_err(|_| self.err(format!("invalid u32: {part}")))?;
            out.push(v);
        }
        Ok(out)
    }

    fn read_ref_slice(&mut self) -> Result<Vec<Ref>, LoadError> {
        let inner = self.read_bracketed()?;
        if inner.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for part in inner.split(", ") {
            out.push(self.parse_ref_str(part)?);
        }
        Ok(out)
    }

    fn read_i32_array_64(&mut self) -> Result<[i32; 64], LoadError> {
        let inner = self.read_bracketed()?;
        let mut arr = [0i32; 64];
        let mut count = 0;
        for part in inner.split(", ") {
            if count >= 64 {
                return Err(self.err("expected 64 elements in char_freq"));
            }
            arr[count] = part.parse::<i32>().map_err(|_| self.err(format!("invalid i32: {part}")))?;
            count += 1;
        }
        if count != 64 {
            return Err(self.err(format!("expected 64 elements in char_freq, got {count}")));
        }
        Ok(arr)
    }

    fn read_f64(&mut self) -> Result<f64, LoadError> {
        let w = self.read_word()?;
        if let Some(hex) = w.strip_prefix("nan:0x") {
            if hex.len() != 16 {
                return Err(self.err(format!("invalid nan hex: {w}")));
            }
            let bits = u64::from_str_radix(hex, 16).map_err(|_| self.err(format!("invalid nan: {w}")))?;
            let f = f64::from_bits(bits);
            if !f.is_nan() {
                return Err(self.err(format!("hex bits are not NaN: {w}")));
            }
            return Ok(f);
        }
        match w {
            "+Inf" => Ok(f64::INFINITY),
            "-Inf" => Ok(f64::NEG_INFINITY),
            "-0" => Ok(-0.0),
            "0" => Ok(0.0),
            _ => {
                let v = w.parse::<f64>().map_err(|_| self.err(format!("invalid f64: {w}")))?;
                if !v.is_finite() {
                    return Err(self.err(format!("non-finite f64 must use +Inf/-Inf/nan:0x: {w}")));
                }
                Ok(v)
            }
        }
    }

    fn read_quoted_str(&mut self) -> Result<String, LoadError> {
        self.skip_ws();
        let bytes = self.s.as_bytes();
        if bytes.get(self.pos) != Some(&b'"') {
            return Err(self.err(format!("expected '\"', got {:?}", &self.s[self.pos..])));
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < bytes.len() {
            let b = bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                if self.pos >= bytes.len() {
                    return Err(self.err("unterminated escape in string"));
                }
                let esc = bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        if bytes.get(self.pos) != Some(&b'{') {
                            return Err(self.err("expected '{' after \\u in string"));
                        }
                        self.pos += 1;
                        let start = self.pos;
                        while self.pos < bytes.len() && bytes[self.pos] != b'}' {
                            self.pos += 1;
                        }
                        if self.pos >= bytes.len() {
                            return Err(self.err("unterminated \\u{...} in string"));
                        }
                        let hex = &self.s[start..self.pos];
                        self.pos += 1; // '}'
                        let code = u32::from_str_radix(hex, 16)
                            .map_err(|_| self.err(format!("invalid unicode escape: {hex}")))?;
                        let ch = char::from_u32(code)
                            .ok_or_else(|| self.err(format!("invalid unicode scalar: {code:x}")))?;
                        out.push(ch);
                    }
                    _ => return Err(self.err(format!("unknown string escape: \\{}", esc as char))),
                }
            } else if (0x20..=0x7E).contains(&b) {
                out.push(b as char);
            } else {
                return Err(self.err(format!("unexpected raw byte 0x{b:02x} in string")));
            }
        }
        Err(self.err("unterminated string literal"))
    }

    fn read_bytes_lit(&mut self) -> Result<Vec<u8>, LoadError> {
        self.skip_ws();
        let bytes = self.s.as_bytes();
        if !self.s[self.pos..].starts_with("b\"") {
            return Err(self.err(format!("expected b\"...\", got {:?}", &self.s[self.pos..])));
        }
        self.pos += 2;
        let mut out = Vec::new();
        while self.pos < bytes.len() {
            let b = bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                if self.pos >= bytes.len() {
                    return Err(self.err("unterminated escape in bytes"));
                }
                let esc = bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'x' => {
                        if self.pos + 2 > bytes.len() {
                            return Err(self.err("short \\x escape in bytes"));
                        }
                        let hex = &self.s[self.pos..self.pos + 2];
                        self.pos += 2;
                        let val =
                            u8::from_str_radix(hex, 16).map_err(|_| self.err(format!("invalid hex byte: {hex}")))?;
                        out.push(val);
                    }
                    _ => return Err(self.err(format!("unknown bytes escape: \\{}", esc as char))),
                }
            } else if (0x20..=0x7E).contains(&b) {
                out.push(b);
            } else {
                return Err(self.err(format!("unexpected raw byte 0x{b:02x} in bytes")));
            }
        }
        Err(self.err("unterminated bytes literal"))
    }

    fn read_utf16_lit(&mut self) -> Result<Vec<u16>, LoadError> {
        self.skip_ws();
        let bytes = self.s.as_bytes();
        if !self.s[self.pos..].starts_with("u16\"") {
            return Err(self.err(format!("expected u16\"...\", got {:?}", &self.s[self.pos..])));
        }
        self.pos += 4;
        let mut out = Vec::new();
        while self.pos < bytes.len() {
            let b = bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return Ok(out);
            }
            if b == b'\\' {
                if self.pos >= bytes.len() {
                    return Err(self.err("unterminated escape in u16"));
                }
                let esc = bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => out.push(b'"' as u16),
                    b'\\' => out.push(b'\\' as u16),
                    b'n' => out.push(b'\n' as u16),
                    b'r' => out.push(b'\r' as u16),
                    b't' => out.push(b'\t' as u16),
                    b'u' => {
                        if self.pos + 4 > bytes.len() {
                            return Err(self.err("short \\u escape in u16"));
                        }
                        let hex = &self.s[self.pos..self.pos + 4];
                        self.pos += 4;
                        let val =
                            u16::from_str_radix(hex, 16).map_err(|_| self.err(format!("invalid u16 escape: {hex}")))?;
                        out.push(val);
                    }
                    _ => return Err(self.err(format!("unknown u16 escape: \\{}", esc as char))),
                }
            } else if (0x20..=0x7E).contains(&b) {
                out.push(b as u16);
            } else {
                return Err(self.err(format!("unexpected raw byte 0x{b:02x} in u16")));
            }
        }
        Err(self.err("unterminated u16 literal"))
    }
}
