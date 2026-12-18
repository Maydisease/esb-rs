use std::collections::HashMap;
use std::fmt::Write as _;

use ast::{ImportItemStatus, LocRef, Ref, SlotCounts, INVALID_REF};
use go_std::strconv;
use js_ast::{
    Arg, Binding, Class, ClauseItem, Decorator, Expr, Fn, FnBody, ModuleType, OptionalChain, Property, SBlock, ScopeId,
    ScopeTree, Stmt, TSNamespaceMemberData, TSNamespaceMembersId, AST, B, E, S,
};
use logger::{Path, Range};

use crate::tables::{
    assert_or_with_keyword_name, call_kind_name, const_value_kind_name, exports_kind_name, format_flags,
    glob_wildcard_name, import_item_status_name, import_kind_name, import_phase_name, local_kind_name,
    module_type_name, op_code_name, optional_chain_name, property_kind_name, scope_kind_name, strict_mode_kind_name,
    symbol_kind_name, ANNOTATION_FLAG_NAMES, IMPORT_RECORD_FLAG_NAMES, PATH_FLAG_NAMES, PROPERTY_FLAG_NAMES,
    SYMBOL_FLAG_NAMES,
};

/// Serializes a complete `js_ast::AST` to a lossless, deterministic,
/// line-oriented text representation matching the Go oracle's `DumpAST`.
pub fn dump(ast: &AST<'_>) -> String {
    dump_with_import_records(ast, &ast.import_records)
}

pub fn dump_with_import_records(ast: &AST<'_>, import_records: &[ast::ImportRecord]) -> String {
    let mut d = Dumper {
        out: String::new(),
        scope_to_id: HashMap::new(),
        scopes: Vec::new(),
        ns_to_id: HashMap::new(),
        ns_members: Vec::new(),
    };
    d.collect_scopes_and_namespaces(ast);
    d.write_ast(ast, import_records);
    d.out
}

struct Dumper {
    out: String,
    scope_to_id: HashMap<ScopeId, usize>,
    scopes: Vec<ScopeId>,
    ns_to_id: HashMap<TSNamespaceMembersId, usize>,
    ns_members: Vec<TSNamespaceMembersId>,
}

impl Dumper {
    fn visit_scope(&mut self, tree: &ScopeTree<'_>, id: ScopeId) {
        if self.scope_to_id.contains_key(&id) {
            return;
        }
        let canonical = self.scopes.len();
        self.scope_to_id.insert(id, canonical);
        self.scopes.push(id);
        for &child in &tree[id].children {
            self.visit_scope(tree, child);
        }
    }

    fn visit_ns_members(&mut self, tree: &ScopeTree<'_>, id: TSNamespaceMembersId) -> usize {
        if let Some(&canonical) = self.ns_to_id.get(&id) {
            return canonical;
        }
        let canonical = self.ns_members.len();
        self.ns_to_id.insert(id, canonical);
        self.ns_members.push(id);

        let m = &tree[id];
        let mut keys: Vec<&[u8]> = m.keys().copied().collect();
        keys.sort_unstable();
        for k in keys {
            if let TSNamespaceMemberData::TSNamespaceMemberNamespace(ns) = m[k].data {
                self.visit_ns_members(tree, ns.exported_members);
            }
        }
        canonical
    }

    fn collect_scopes_and_namespaces(&mut self, ast: &AST<'_>) {
        if (ast.module_scope.0 as usize) < ast.scopes.scopes.len() {
            self.visit_scope(&ast.scopes, ast.module_scope);
        }
        for part in &ast.parts {
            for &s in &part.scopes {
                self.visit_scope(&ast.scopes, s);
            }
        }
        let mut i = 0;
        while i < self.scopes.len() {
            let sid = self.scopes[i];
            if let Some(parent) = ast.scopes[sid].parent {
                self.visit_scope(&ast.scopes, parent);
            }
            i += 1;
        }
        for i in 0..self.scopes.len() {
            let sid = self.scopes[i];
            if let Some(ns) = &ast.scopes[sid].ts_namespace {
                self.visit_ns_members(&ast.scopes, ns.exported_members);
            }
        }
    }

    fn indent(&mut self, level: usize) {
        for _ in 0..level {
            self.out.push_str("  ");
        }
    }

    fn write_str(&mut self, s: &str) {
        self.out.push('"');
        for r in s.chars() {
            match r {
                '"' => self.out.push_str(r#"\""#),
                '\\' => self.out.push_str(r"\\"),
                '\n' => self.out.push_str(r"\n"),
                '\r' => self.out.push_str(r"\r"),
                '\t' => self.out.push_str(r"\t"),
                c if (c as u32) >= 0x20 && (c as u32) <= 0x7E => self.out.push(c),
                c => {
                    let _ = write!(self.out, "\\u{{{:x}}}", c as u32);
                }
            }
        }
        self.out.push('"');
    }

    fn write_bytes(&mut self, b: &[u8]) {
        self.out.push_str("b\"");
        for &c in b {
            match c {
                b'"' => self.out.push_str(r#"\""#),
                b'\\' => self.out.push_str(r"\\"),
                b'\n' => self.out.push_str(r"\n"),
                b'\r' => self.out.push_str(r"\r"),
                b'\t' => self.out.push_str(r"\t"),
                0x20..=0x7E => self.out.push(c as char),
                _ => {
                    let _ = write!(self.out, "\\x{c:02x}");
                }
            }
        }
        self.out.push('"');
    }

    fn write_utf16(&mut self, u: &[u16]) {
        self.out.push_str("u16\"");
        for &c in u {
            match c {
                0x22 => self.out.push_str(r#"\""#),
                0x5C => self.out.push_str(r"\\"),
                0x0A => self.out.push_str(r"\n"),
                0x0D => self.out.push_str(r"\r"),
                0x09 => self.out.push_str(r"\t"),
                0x20..=0x7E => self.out.push(c as u8 as char),
                _ => {
                    let _ = write!(self.out, "\\u{c:04x}");
                }
            }
        }
        self.out.push('"');
    }

    fn write_f64(&mut self, v: f64) {
        if v.is_nan() {
            let _ = write!(self.out, "nan:0x{:016x}", v.to_bits());
            return;
        }
        if v.is_infinite() {
            if v.is_sign_positive() {
                self.out.push_str("+Inf");
            } else {
                self.out.push_str("-Inf");
            }
            return;
        }
        let bits = v.to_bits();
        if bits == 0x8000_0000_0000_0000 {
            self.out.push_str("-0");
            return;
        }
        if bits == 0 {
            self.out.push('0');
            return;
        }
        self.out.push_str(&strconv::format_float_g(v));
    }

    fn write_ref(&mut self, r: Ref) {
        if r == INVALID_REF {
            self.out.push_str("invalid");
            return;
        }
        let _ = write!(self.out, "{}:{}", r.source_index, r.inner_index);
    }

    fn write_range(&mut self, r: Range) {
        let _ = write!(self.out, "{}+{}", r.loc.start, r.len);
    }

    fn write_loc_ref(&mut self, lr: LocRef) {
        self.write_ref(lr.r#ref);
        let _ = write!(self.out, "@{}", lr.loc.start);
    }

    fn write_u32_slice(&mut self, xs: &[u32]) {
        self.out.push('[');
        for (i, &x) in xs.iter().enumerate() {
            if i > 0 {
                self.out.push_str(", ");
            }
            let _ = write!(self.out, "{x}");
        }
        self.out.push(']');
    }

    fn write_usize_slice(&mut self, xs: &[usize]) {
        self.out.push('[');
        for (i, &x) in xs.iter().enumerate() {
            if i > 0 {
                self.out.push_str(", ");
            }
            let _ = write!(self.out, "{x}");
        }
        self.out.push(']');
    }

    fn write_path(&mut self, indent: usize, field: &str, p: &Path) {
        self.indent(indent);
        let _ = write!(self.out, "{field}: text=");
        self.write_bytes(&p.text);
        if !p.namespace.is_empty() {
            self.out.push_str(" namespace=");
            self.write_str(&p.namespace);
        }
        if !p.ignored_suffix.is_empty() {
            self.out.push_str(" ignored_suffix=");
            self.write_str(&p.ignored_suffix);
        }
        if p.flags.0 != 0 {
            let _ = write!(self.out, " flags={}", format_flags(p.flags.0 as u64, PATH_FLAG_NAMES));
        }
        self.out.push('\n');
        let attrs = p.import_attributes.decode_into_array();
        if !attrs.is_empty() {
            self.indent(indent + 1);
            let _ = writeln!(self.out, "import_attributes [{}]", attrs.len());
            for attr in &attrs {
                self.indent(indent + 2);
                self.write_str(&attr.key);
                self.out.push_str(": ");
                self.write_str(&attr.value);
                self.out.push('\n');
            }
        }
    }

    fn write_ast(&mut self, ast: &AST<'_>, import_records: &[ast::ImportRecord]) {
        self.out.push_str("AST\n");
        self.indent(1);
        let _ = writeln!(self.out, "exports_kind: {}", exports_kind_name(ast.exports_kind));
        self.indent(1);
        self.out.push_str("exports_ref: ");
        self.write_ref(ast.exports_ref);
        self.out.push('\n');
        self.indent(1);
        self.out.push_str("module_ref: ");
        self.write_ref(ast.module_ref);
        self.out.push('\n');
        self.indent(1);
        self.out.push_str("wrapper_ref: ");
        self.write_ref(ast.wrapper_ref);
        self.out.push('\n');

        if ast.approximate_line_count != 0 {
            self.indent(1);
            let _ = writeln!(self.out, "approximate_line_count: {}", ast.approximate_line_count);
        }
        if ast.nested_scope_slot_counts != SlotCounts::default() {
            self.indent(1);
            let c = ast.nested_scope_slot_counts.0;
            let _ = writeln!(self.out, "nested_scope_slot_counts: [{}, {}, {}, {}]", c[0], c[1], c[2], c[3]);
        }
        if ast.has_lazy_export {
            self.indent(1);
            self.out.push_str("has_lazy_export\n");
        }
        if ast.uses_exports_ref {
            self.indent(1);
            self.out.push_str("uses_exports_ref\n");
        }
        if ast.uses_module_ref {
            self.indent(1);
            self.out.push_str("uses_module_ref\n");
        }
        if ast.export_keyword != Range::default() {
            self.indent(1);
            self.out.push_str("export_keyword: ");
            self.write_range(ast.export_keyword);
            self.out.push('\n');
        }
        if ast.top_level_await_keyword != Range::default() {
            self.indent(1);
            self.out.push_str("top_level_await_keyword: ");
            self.write_range(ast.top_level_await_keyword);
            self.out.push('\n');
        }
        if ast.live_top_level_await_keyword != Range::default() {
            self.indent(1);
            self.out.push_str("live_top_level_await_keyword: ");
            self.write_range(ast.live_top_level_await_keyword);
            self.out.push('\n');
        }
        if !ast.source_map_comment.text.is_empty() || ast.source_map_comment.range != Range::default() {
            self.indent(1);
            self.out.push_str("source_map_comment: ");
            self.write_range(ast.source_map_comment.range);
            self.out.push(' ');
            self.write_str(&ast.source_map_comment.text);
            self.out.push('\n');
        }
        if !ast.hashbang.is_empty() {
            self.indent(1);
            self.out.push_str("hashbang: ");
            self.write_bytes(ast.hashbang);
            self.out.push('\n');
        }
        if !ast.url_for_css.is_empty() {
            self.indent(1);
            self.out.push_str("url_for_css: ");
            self.write_str(&ast.url_for_css);
            self.out.push('\n');
        }
        if !ast.directives.is_empty() {
            self.indent(1);
            let _ = writeln!(self.out, "directives [{}]", ast.directives.len());
            for dir in &ast.directives {
                self.indent(2);
                self.write_bytes(dir);
                self.out.push('\n');
            }
        }
        if ast.module_type_data.r#type != ModuleType::ModuleUnknown
            || ast.module_type_data.range != Range::default()
            || ast.module_type_data.source.is_some()
        {
            self.indent(1);
            let _ = write!(self.out, "module_type_data: {} ", module_type_name(ast.module_type_data.r#type));
            self.write_range(ast.module_type_data.range);
            self.out.push('\n');
            if let Some(src) = &ast.module_type_data.source {
                self.indent(2);
                self.out.push_str("source:\n");
                self.indent(3);
                let _ = writeln!(self.out, "index: {}", src.index);
                self.indent(3);
                self.out.push_str("identifier_name: ");
                self.write_str(&src.identifier_name);
                self.out.push('\n');
                self.indent(3);
                self.out.push_str("pretty_paths: ");
                self.write_str(&src.pretty_paths.abs);
                self.out.push(' ');
                self.write_str(&src.pretty_paths.rel);
                self.out.push('\n');
                self.indent(3);
                self.out.push_str("contents: ");
                self.write_bytes(&src.contents);
                self.out.push('\n');
                self.write_path(3, "key_path", &src.key_path);
            }
        }
        if let Some(cf) = &ast.char_freq {
            self.indent(1);
            self.out.push_str("char_freq: [");
            for (i, &c) in cf.0.iter().enumerate() {
                if i > 0 {
                    self.out.push_str(", ");
                }
                let _ = write!(self.out, "{c}");
            }
            self.out.push_str("]\n");
        }
        if let Some(expr) = &ast.manifest_for_yarn_pnp {
            self.indent(1);
            self.out.push_str("manifest_for_yarn_pnp: ");
            self.write_expr_inline(1, expr);
        }
        if !ast.expr_comments.is_empty() {
            let mut locs: Vec<_> = ast.expr_comments.keys().copied().collect();
            locs.sort_unstable();
            self.indent(1);
            let _ = writeln!(self.out, "expr_comments [{}]", locs.len());
            for loc in locs {
                let comments = &ast.expr_comments[&loc];
                self.indent(2);
                let _ = writeln!(self.out, "@{} [{}]", loc.start, comments.len());
                for c in comments {
                    self.indent(3);
                    self.write_bytes(c);
                    self.out.push('\n');
                }
            }
        }
        if !ast.top_level_symbol_to_parts_from_parser.is_empty() {
            let mut refs: Vec<Ref> = ast.top_level_symbol_to_parts_from_parser.keys().copied().collect();
            refs.sort_unstable();
            self.indent(1);
            let _ = writeln!(self.out, "top_level_symbol_to_parts [{}]", refs.len());
            for r in refs {
                self.indent(2);
                self.write_ref(r);
                self.out.push_str(": ");
                self.write_u32_slice(&ast.top_level_symbol_to_parts_from_parser[&r]);
                self.out.push('\n');
            }
        }
        if !ast.ts_enums.is_empty() {
            let mut refs: Vec<Ref> = ast.ts_enums.keys().copied().collect();
            refs.sort_unstable();
            self.indent(1);
            let _ = writeln!(self.out, "ts_enums [{}]", refs.len());
            for r in refs {
                let inner = &ast.ts_enums[&r];
                let mut keys: Vec<&[u8]> = inner.keys().copied().collect();
                keys.sort_unstable();
                self.indent(2);
                self.write_ref(r);
                let _ = writeln!(self.out, " [{}]", keys.len());
                for k in keys {
                    let val = inner[k];
                    self.indent(3);
                    self.write_bytes(k);
                    self.out.push(':');
                    let mut wrote_any = false;
                    if let Some(s) = val.string {
                        self.out.push_str(" string=");
                        self.write_utf16(s);
                        wrote_any = true;
                    }
                    if val.number.to_bits() != 0 {
                        self.out.push_str(" number=");
                        self.write_f64(val.number);
                        wrote_any = true;
                    }
                    if !wrote_any {
                        self.out.push_str(" empty");
                    }
                    self.out.push('\n');
                }
            }
        }
        if !ast.const_values.is_empty() {
            let mut refs: Vec<Ref> = ast.const_values.keys().copied().collect();
            refs.sort_unstable();
            self.indent(1);
            let _ = writeln!(self.out, "const_values [{}]", refs.len());
            for r in refs {
                let cv = ast.const_values[&r];
                self.indent(2);
                self.write_ref(r);
                let _ = write!(self.out, ": {}", const_value_kind_name(cv.kind));
                if cv.number.to_bits() != 0 {
                    self.out.push_str(" number=");
                    self.write_f64(cv.number);
                }
                if !cv.string.is_empty() {
                    self.out.push_str(" string=");
                    self.write_utf16(cv.string);
                }
                self.out.push('\n');
            }
        }
        if !ast.mangled_props.is_empty() {
            let mut keys: Vec<&[u8]> = ast.mangled_props.keys().copied().collect();
            keys.sort_unstable();
            self.indent(1);
            let _ = writeln!(self.out, "mangled_props [{}]", keys.len());
            for k in keys {
                self.indent(2);
                self.write_bytes(k);
                self.out.push_str(": ");
                self.write_ref(ast.mangled_props[k]);
                self.out.push('\n');
            }
        }
        if !ast.reserved_props.is_empty() {
            let mut keys: Vec<&[u8]> = ast.reserved_props.keys().copied().collect();
            keys.sort_unstable();
            self.indent(1);
            let _ = writeln!(self.out, "reserved_props [{}]", keys.len());
            for k in keys {
                self.indent(2);
                self.write_bytes(k);
                let _ = writeln!(self.out, ": {}", ast.reserved_props[k]);
            }
        }
        if !ast.named_imports.is_empty() {
            let mut refs: Vec<Ref> = ast.named_imports.keys().copied().collect();
            refs.sort_unstable();
            self.indent(1);
            let _ = writeln!(self.out, "named_imports [{}]", refs.len());
            for r in refs {
                let ni = &ast.named_imports[&r];
                self.indent(2);
                self.write_ref(r);
                self.out.push_str(": alias=");
                self.write_bytes(ni.alias);
                self.out.push_str(" namespace=");
                self.write_ref(ni.namespace_ref);
                let _ = write!(self.out, " import_record={}", ni.import_record_index);
                if ni.alias_loc.start != 0 {
                    let _ = write!(self.out, " alias_loc={}", ni.alias_loc.start);
                }
                if ni.alias_is_star {
                    self.out.push_str(" alias_is_star");
                }
                if ni.is_exported {
                    self.out.push_str(" is_exported");
                }
                if !ni.local_parts_with_uses.is_empty() {
                    self.out.push_str(" local_parts=");
                    self.write_u32_slice(&ni.local_parts_with_uses);
                }
                self.out.push('\n');
            }
        }
        if !ast.named_exports.is_empty() {
            let mut keys: Vec<&str> = ast.named_exports.keys().copied().collect();
            keys.sort_unstable();
            self.indent(1);
            let _ = writeln!(self.out, "named_exports [{}]", keys.len());
            for k in keys {
                let ne = ast.named_exports[k];
                self.indent(2);
                self.write_str(k);
                self.out.push_str(": ");
                self.write_ref(ne.r#ref);
                if ne.alias_loc.start != 0 {
                    let _ = write!(self.out, " alias_loc={}", ne.alias_loc.start);
                }
                self.out.push('\n');
            }
        }
        if !ast.export_star_import_records.is_empty() {
            self.indent(1);
            self.out.push_str("export_star_import_records: ");
            self.write_u32_slice(&ast.export_star_import_records);
            self.out.push('\n');
        }

        // Symbols
        self.indent(1);
        let _ = writeln!(self.out, "symbols [{}]", ast.symbols.len());
        for (i, sym) in ast.symbols.iter().enumerate() {
            self.indent(2);
            let _ = write!(self.out, "{i}: Symbol ");
            self.write_bytes(sym.original_name);
            let _ = write!(self.out, " kind={} link=", symbol_kind_name(sym.kind));
            self.write_ref(sym.link());
            if sym.use_count_estimate != 0 {
                let _ = write!(self.out, " uses={}", sym.use_count_estimate);
            }
            if sym.chunk_index.is_valid() {
                let _ = write!(self.out, " chunk_index={}", sym.chunk_index.get_index());
            }
            if sym.nested_scope_slot.is_valid() {
                let _ = write!(self.out, " nested_scope_slot={}", sym.nested_scope_slot.get_index());
            }
            if sym.flags.0 != 0 {
                let _ = write!(self.out, " flags={}", format_flags(sym.flags.0 as u64, SYMBOL_FLAG_NAMES));
            }
            if sym.import_item_status != ImportItemStatus::ImportItemNone {
                let _ = write!(self.out, " import_item_status={}", import_item_status_name(sym.import_item_status));
            }
            if let Some(na) = &sym.namespace_alias {
                self.out.push_str(" namespace_alias=");
                self.write_ref(na.namespace_ref);
                self.out.push(' ');
                self.write_bytes(na.alias);
            }
            self.out.push('\n');
        }

        // TSNamespaceMembers
        if !self.ns_members.is_empty() {
            self.indent(1);
            let _ = writeln!(self.out, "ts_namespace_members [{}]", self.ns_members.len());
            for i in 0..self.ns_members.len() {
                let nsid = self.ns_members[i];
                let m = &ast.scopes[nsid];
                let mut keys: Vec<&[u8]> = m.keys().copied().collect();
                keys.sort_unstable();
                self.indent(2);
                let _ = writeln!(self.out, "{i}: [{}]", keys.len());
                for k in keys {
                    let member = m[k];
                    self.indent(3);
                    self.write_bytes(k);
                    self.out.push_str(": ");
                    match member.data {
                        TSNamespaceMemberData::TSNamespaceMemberProperty(_) => {
                            self.out.push_str("Property");
                        }
                        TSNamespaceMemberData::TSNamespaceMemberNamespace(ns) => {
                            let target = self.ns_to_id[&ns.exported_members];
                            let _ = write!(self.out, "Namespace {target}");
                        }
                        TSNamespaceMemberData::TSNamespaceMemberEnumNumber(n) => {
                            self.out.push_str("EnumNumber ");
                            self.write_f64(n.value);
                        }
                        TSNamespaceMemberData::TSNamespaceMemberEnumString(s) => {
                            self.out.push_str("EnumString ");
                            self.write_utf16(s.value);
                        }
                    }
                    if member.loc.start != 0 {
                        let _ = write!(self.out, " loc={}", member.loc.start);
                    }
                    if member.is_enum_value {
                        self.out.push_str(" is_enum_value");
                    }
                    self.out.push('\n');
                }
            }
        }

        // Scopes
        self.indent(1);
        if let Some(&ms_id) = self.scope_to_id.get(&ast.module_scope) {
            let _ = writeln!(self.out, "scopes [{}] module_scope={ms_id}", self.scopes.len());
        } else {
            let _ = writeln!(self.out, "scopes [{}]", self.scopes.len());
        }
        for i in 0..self.scopes.len() {
            let sid = self.scopes[i];
            let s = &ast.scopes[sid];
            self.indent(2);
            let _ = write!(
                self.out,
                "{i}: Scope kind={} strict={}",
                scope_kind_name(s.kind),
                strict_mode_kind_name(s.strict_mode)
            );
            if let Some(parent) = s.parent {
                let _ = write!(self.out, " parent={}", self.scope_to_id[&parent]);
            }
            if s.use_strict_loc.start != 0 {
                let _ = write!(self.out, " use_strict_loc={}", s.use_strict_loc.start);
            }
            if s.label != LocRef::default() {
                self.out.push_str(" label=");
                self.write_loc_ref(s.label);
            }
            if s.label_stmt_is_loop {
                self.out.push_str(" label_stmt_is_loop");
            }
            if s.contains_direct_eval {
                self.out.push_str(" contains_direct_eval");
            }
            if s.forbid_arguments {
                self.out.push_str(" forbid_arguments");
            }
            if s.is_after_const_local_prefix {
                self.out.push_str(" is_after_const_local_prefix");
            }
            self.out.push('\n');

            if !s.children.is_empty() {
                let ids: Vec<usize> = s.children.iter().map(|c| self.scope_to_id[c]).collect();
                self.indent(3);
                self.out.push_str("children: ");
                self.write_usize_slice(&ids);
                self.out.push('\n');
            }
            if !s.members.is_empty() {
                let mut keys: Vec<&[u8]> = s.members.keys().copied().collect();
                keys.sort_unstable();
                self.indent(3);
                let _ = writeln!(self.out, "members [{}]", keys.len());
                for k in keys {
                    let m = s.members[k];
                    self.indent(4);
                    self.write_bytes(k);
                    self.out.push_str(": ");
                    self.write_ref(m.r#ref);
                    let _ = writeln!(self.out, "@{}", m.loc.start);
                }
            }
            if !s.replaced.is_empty() {
                self.indent(3);
                let _ = writeln!(self.out, "replaced [{}]", s.replaced.len());
                for m in &s.replaced {
                    self.indent(4);
                    self.write_ref(m.r#ref);
                    let _ = writeln!(self.out, "@{}", m.loc.start);
                }
            }
            if !s.generated.is_empty() {
                self.indent(3);
                self.out.push_str("generated: [");
                for (j, &r) in s.generated.iter().enumerate() {
                    if j > 0 {
                        self.out.push_str(", ");
                    }
                    self.write_ref(r);
                }
                self.out.push_str("]\n");
            }
            if let Some(ns) = &s.ts_namespace {
                self.indent(3);
                let _ =
                    write!(self.out, "ts_namespace: exported_members={} arg_ref=", self.ns_to_id[&ns.exported_members]);
                self.write_ref(ns.arg_ref);
                if ns.is_enum_scope {
                    self.out.push_str(" is_enum_scope");
                }
                self.out.push('\n');
                if !ns.lazily_generated_propery_accesses.is_empty() {
                    let mut keys: Vec<&[u8]> = ns.lazily_generated_propery_accesses.keys().copied().collect();
                    keys.sort_unstable();
                    self.indent(4);
                    let _ = writeln!(self.out, "lazily_generated_propery_accesses [{}]", keys.len());
                    for k in keys {
                        self.indent(5);
                        self.write_bytes(k);
                        self.out.push_str(": ");
                        self.write_ref(ns.lazily_generated_propery_accesses[k]);
                        self.out.push('\n');
                    }
                }
            }
        }

        // ImportRecords
        if !import_records.is_empty() {
            self.indent(1);
            let _ = writeln!(self.out, "import_records [{}]", import_records.len());
            for (i, rec) in import_records.iter().enumerate() {
                self.indent(2);
                let _ = write!(
                    self.out,
                    "{i}: ImportRecord kind={} phase={} range=",
                    import_kind_name(rec.kind),
                    import_phase_name(rec.phase)
                );
                self.write_range(rec.range);
                if rec.error_handler_loc.start != 0 {
                    let _ = write!(self.out, " error_handler_loc={}", rec.error_handler_loc.start);
                }
                if rec.source_index.is_valid() {
                    let _ = write!(self.out, " source_index={}", rec.source_index.get_index());
                }
                if rec.copy_source_index.is_valid() {
                    let _ = write!(self.out, " copy_source_index={}", rec.copy_source_index.get_index());
                }
                if rec.flags.0 != 0 {
                    let _ = write!(self.out, " flags={}", format_flags(rec.flags.0 as u64, IMPORT_RECORD_FLAG_NAMES));
                }
                self.out.push('\n');
                self.write_path(3, "path", &rec.path);
                if let Some(aw) = &rec.assert_or_with {
                    self.indent(3);
                    let _ = write!(self.out, "assert_or_with: {}", assert_or_with_keyword_name(aw.keyword));
                    if aw.keyword_loc.start != 0 {
                        let _ = write!(self.out, " keyword_loc={}", aw.keyword_loc.start);
                    }
                    if aw.inner_open_brace_loc.start != 0 {
                        let _ = write!(self.out, " inner_open={}", aw.inner_open_brace_loc.start);
                    }
                    if aw.inner_close_brace_loc.start != 0 {
                        let _ = write!(self.out, " inner_close={}", aw.inner_close_brace_loc.start);
                    }
                    if aw.outer_open_brace_loc.start != 0 {
                        let _ = write!(self.out, " outer_open={}", aw.outer_open_brace_loc.start);
                    }
                    if aw.outer_close_brace_loc.start != 0 {
                        let _ = write!(self.out, " outer_close={}", aw.outer_close_brace_loc.start);
                    }
                    self.out.push('\n');
                    if !aw.entries.is_empty() {
                        self.indent(4);
                        let _ = writeln!(self.out, "entries [{}]", aw.entries.len());
                        for e in &aw.entries {
                            self.indent(5);
                            self.write_utf16(&e.key);
                            self.out.push_str(" = ");
                            self.write_utf16(&e.value);
                            if e.key_loc.start != 0 {
                                let _ = write!(self.out, " key_loc={}", e.key_loc.start);
                            }
                            if e.value_loc.start != 0 {
                                let _ = write!(self.out, " value_loc={}", e.value_loc.start);
                            }
                            if e.prefer_quoted_key {
                                self.out.push_str(" prefer_quoted_key");
                            }
                            self.out.push('\n');
                        }
                    }
                }
                if let Some(gp) = &rec.glob_pattern {
                    self.indent(3);
                    let _ = write!(self.out, "glob_pattern: kind={}", import_kind_name(gp.kind));
                    if !gp.export_alias.is_empty() {
                        self.out.push_str(" export_alias=");
                        self.write_str(&gp.export_alias);
                    }
                    self.out.push('\n');
                    if !gp.parts.is_empty() {
                        self.indent(4);
                        let _ = writeln!(self.out, "parts [{}]", gp.parts.len());
                        for part in &gp.parts {
                            self.indent(5);
                            let _ = write!(self.out, "{} ", glob_wildcard_name(part.wildcard));
                            self.write_str(&part.prefix);
                            self.out.push('\n');
                        }
                    }
                }
            }
        }

        // Parts
        self.indent(1);
        let _ = writeln!(self.out, "parts [{}]", ast.parts.len());
        for (i, part) in ast.parts.iter().enumerate() {
            self.indent(2);
            let _ = write!(self.out, "{i}: Part");
            if part.can_be_removed_if_unused {
                self.out.push_str(" can_be_removed_if_unused");
            }
            if part.force_tree_shaking {
                self.out.push_str(" force_tree_shaking");
            }
            if part.is_live {
                self.out.push_str(" is_live");
            }
            self.out.push('\n');

            if !part.scopes.is_empty() {
                let ids: Vec<usize> = part.scopes.iter().map(|s| self.scope_to_id[s]).collect();
                self.indent(3);
                self.out.push_str("scopes: ");
                self.write_usize_slice(&ids);
                self.out.push('\n');
            }
            if !part.import_record_indices.is_empty() {
                self.indent(3);
                self.out.push_str("import_record_indices: ");
                self.write_u32_slice(&part.import_record_indices);
                self.out.push('\n');
            }
            if !part.declared_symbols.is_empty() {
                self.indent(3);
                let _ = writeln!(self.out, "declared_symbols [{}]", part.declared_symbols.len());
                for ds in &part.declared_symbols {
                    self.indent(4);
                    self.write_ref(ds.r#ref);
                    if ds.is_top_level {
                        self.out.push_str(" top_level");
                    }
                    self.out.push('\n');
                }
            }
            if !part.symbol_uses.is_empty() {
                let mut refs: Vec<Ref> = part.symbol_uses.keys().copied().collect();
                refs.sort_unstable();
                self.indent(3);
                let _ = writeln!(self.out, "symbol_uses [{}]", refs.len());
                for r in refs {
                    self.indent(4);
                    self.write_ref(r);
                    let _ = writeln!(self.out, ": {}", part.symbol_uses[&r].count_estimate);
                }
            }
            if !part.symbol_call_uses.is_empty() {
                let mut refs: Vec<Ref> = part.symbol_call_uses.keys().copied().collect();
                refs.sort_unstable();
                self.indent(3);
                let _ = writeln!(self.out, "symbol_call_uses [{}]", refs.len());
                for r in refs {
                    let u = part.symbol_call_uses[&r];
                    self.indent(4);
                    self.write_ref(r);
                    let _ = writeln!(
                        self.out,
                        ": {} {}",
                        u.call_count_estimate, u.single_arg_non_spread_call_count_estimate
                    );
                }
            }
            if !part.import_symbol_property_uses.is_empty() {
                let mut refs: Vec<Ref> = part.import_symbol_property_uses.keys().copied().collect();
                refs.sort_unstable();
                self.indent(3);
                let _ = writeln!(self.out, "import_symbol_property_uses [{}]", refs.len());
                for r in refs {
                    let inner = &part.import_symbol_property_uses[&r];
                    let mut keys: Vec<&[u8]> = inner.keys().copied().collect();
                    keys.sort_unstable();
                    self.indent(4);
                    self.write_ref(r);
                    let _ = writeln!(self.out, " [{}]", keys.len());
                    for k in keys {
                        self.indent(5);
                        self.write_bytes(k);
                        let _ = writeln!(self.out, ": {}", inner[k].count_estimate);
                    }
                }
            }
            if !part.dependencies.is_empty() {
                self.indent(3);
                let _ = writeln!(self.out, "dependencies [{}]", part.dependencies.len());
                for dep in &part.dependencies {
                    self.indent(4);
                    let _ = writeln!(self.out, "{}:{}", dep.source_index, dep.part_index);
                }
            }
            self.indent(3);
            let _ = writeln!(self.out, "stmts [{}]", part.stmts.len());
            for stmt in &part.stmts {
                self.write_stmt(4, stmt);
            }
        }
    }

    fn write_decorators(&mut self, indent: usize, decs: &[Decorator<'_>]) {
        if decs.is_empty() {
            return;
        }
        self.indent(indent);
        let _ = writeln!(self.out, "decorators [{}]", decs.len());
        for dec in decs {
            self.indent(indent + 1);
            let _ = write!(self.out, "Decorator @{}", dec.at_loc.start);
            if dec.omit_newline_after {
                self.out.push_str(" omit_newline_after");
            }
            self.out.push('\n');
            self.indent(indent + 2);
            self.out.push_str("value: ");
            self.write_expr_inline(indent + 2, &dec.value);
        }
    }

    fn write_sblock_fields(&mut self, indent: usize, block: &SBlock<'_>) {
        if block.close_brace_loc.start != 0 {
            self.indent(indent);
            let _ = writeln!(self.out, "close_brace_loc: {}", block.close_brace_loc.start);
        }
        self.indent(indent);
        let _ = writeln!(self.out, "stmts [{}]", block.stmts.len());
        for s in &block.stmts {
            self.write_stmt(indent + 1, s);
        }
    }

    fn write_fn_body(&mut self, indent: usize, body: &FnBody<'_>) {
        self.indent(indent);
        let _ = write!(self.out, "body: FnBody @{}", body.loc.start);
        if body.block.close_brace_loc.start != 0 {
            let _ = write!(self.out, " close_brace_loc={}", body.block.close_brace_loc.start);
        }
        self.out.push('\n');
        self.indent(indent + 1);
        let _ = writeln!(self.out, "stmts [{}]", body.block.stmts.len());
        for s in &body.block.stmts {
            self.write_stmt(indent + 2, s);
        }
    }

    fn write_args(&mut self, indent: usize, args: &[Arg<'_>]) {
        if args.is_empty() {
            return;
        }
        self.indent(indent);
        let _ = writeln!(self.out, "args [{}]", args.len());
        for arg in args {
            self.indent(indent + 1);
            self.out.push_str("Arg");
            if arg.is_type_script_ctor_field {
                self.out.push_str(" is_ts_ctor_field");
            }
            self.out.push('\n');
            self.write_decorators(indent + 2, &arg.decorators);
            self.indent(indent + 2);
            self.out.push_str("binding: ");
            self.write_binding_inline(indent + 2, &arg.binding);
            if let Some(def) = &arg.default_or_nil {
                self.indent(indent + 2);
                self.out.push_str("default: ");
                self.write_expr_inline(indent + 2, def);
            }
        }
    }

    fn write_fn(&mut self, indent: usize, f: &Fn<'_>) {
        self.indent(indent);
        self.out.push_str("fn: Fn arguments_ref=");
        self.write_ref(f.arguments_ref);
        if let Some(name) = f.name {
            self.out.push_str(" name=");
            self.write_loc_ref(name);
        }
        if f.open_paren_loc.start != 0 {
            let _ = write!(self.out, " open_paren_loc={}", f.open_paren_loc.start);
        }
        if f.is_async {
            self.out.push_str(" is_async");
        }
        if f.is_generator {
            self.out.push_str(" is_generator");
        }
        if f.has_rest_arg {
            self.out.push_str(" has_rest_arg");
        }
        if f.has_if_scope {
            self.out.push_str(" has_if_scope");
        }
        if f.has_no_side_effects_comment {
            self.out.push_str(" has_no_side_effects_comment");
        }
        if f.is_unique_formal_parameters {
            self.out.push_str(" is_unique_formal_parameters");
        }
        self.out.push('\n');
        self.write_args(indent + 1, &f.args);
        self.write_fn_body(indent + 1, &f.body);
    }

    fn write_properties(&mut self, indent: usize, props: &[Property<'_>]) {
        if props.is_empty() {
            return;
        }
        self.indent(indent);
        let _ = writeln!(self.out, "properties [{}]", props.len());
        for prop in props {
            self.indent(indent + 1);
            let _ = write!(self.out, "Property @{} kind={}", prop.loc.start, property_kind_name(prop.kind));
            if prop.close_bracket_loc.start != 0 {
                let _ = write!(self.out, " close_bracket_loc={}", prop.close_bracket_loc.start);
            }
            if prop.flags.0 != 0 {
                let _ = write!(self.out, " flags={}", format_flags(prop.flags.0 as u64, PROPERTY_FLAG_NAMES));
            }
            self.out.push('\n');
            self.write_decorators(indent + 2, &prop.decorators);
            if let Some(sb) = &prop.class_static_block {
                self.indent(indent + 2);
                let _ = write!(self.out, "class_static_block: @{}", sb.loc.start);
                if sb.block.close_brace_loc.start != 0 {
                    let _ = write!(self.out, " close_brace_loc={}", sb.block.close_brace_loc.start);
                }
                self.out.push('\n');
                self.indent(indent + 3);
                let _ = writeln!(self.out, "stmts [{}]", sb.block.stmts.len());
                for s in &sb.block.stmts {
                    self.write_stmt(indent + 4, s);
                }
            }
            self.indent(indent + 2);
            self.out.push_str("key: ");
            self.write_expr_inline(indent + 2, &prop.key);
            if let Some(v) = &prop.value_or_nil {
                self.indent(indent + 2);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 2, v);
            }
            if let Some(init) = &prop.initializer_or_nil {
                self.indent(indent + 2);
                self.out.push_str("initializer: ");
                self.write_expr_inline(indent + 2, init);
            }
        }
    }

    fn write_class(&mut self, indent: usize, class: &Class<'_>) {
        self.indent(indent);
        self.out.push_str("class: Class");
        if let Some(name) = class.name {
            self.out.push_str(" name=");
            self.write_loc_ref(name);
        }
        if class.class_keyword != Range::default() {
            self.out.push_str(" class_keyword=");
            self.write_range(class.class_keyword);
        }
        if class.body_loc.start != 0 {
            let _ = write!(self.out, " body_loc={}", class.body_loc.start);
        }
        if class.close_brace_loc.start != 0 {
            let _ = write!(self.out, " close_brace_loc={}", class.close_brace_loc.start);
        }
        if class.should_lower_standard_decorators {
            self.out.push_str(" should_lower_standard_decorators");
        }
        if class.use_define_for_class_fields {
            self.out.push_str(" use_define_for_class_fields");
        }
        self.out.push('\n');
        self.write_decorators(indent + 1, &class.decorators);
        if let Some(ext) = &class.extends_or_nil {
            self.indent(indent + 1);
            self.out.push_str("extends: ");
            self.write_expr_inline(indent + 1, ext);
        }
        self.write_properties(indent + 1, &class.properties);
    }

    fn write_clause_items(&mut self, indent: usize, field: &str, items: &[ClauseItem<'_>]) {
        self.indent(indent);
        let _ = writeln!(self.out, "{field} [{}]", items.len());
        for item in items {
            self.indent(indent + 1);
            self.out.push_str("ClauseItem alias=");
            self.write_str(item.alias);
            if !item.original_name.is_empty() {
                self.out.push_str(" original_name=");
                self.write_str(item.original_name);
            }
            if item.alias_loc.start != 0 {
                let _ = write!(self.out, " alias_loc={}", item.alias_loc.start);
            }
            self.out.push_str(" name=");
            self.write_loc_ref(item.name);
            self.out.push('\n');
        }
    }

    fn write_binding_inline(&mut self, indent: usize, binding: &Binding<'_>) {
        match &binding.data {
            B::BMissing(_) => {
                let _ = writeln!(self.out, "BMissing @{}", binding.loc.start);
            }
            B::BIdentifier(b) => {
                let _ = write!(self.out, "BIdentifier @{} ", binding.loc.start);
                self.write_ref(b.r#ref);
                self.out.push('\n');
            }
            B::BArray(b) => {
                let _ = write!(self.out, "BArray @{}", binding.loc.start);
                if b.close_bracket_loc.start != 0 {
                    let _ = write!(self.out, " close_bracket_loc={}", b.close_bracket_loc.start);
                }
                if b.has_spread {
                    self.out.push_str(" has_spread");
                }
                if b.is_single_line {
                    self.out.push_str(" is_single_line");
                }
                self.out.push('\n');
                if !b.items.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "items [{}]", b.items.len());
                    for item in &b.items {
                        self.indent(indent + 2);
                        let _ = writeln!(self.out, "ArrayBinding @{}", item.loc.start);
                        self.indent(indent + 3);
                        self.out.push_str("binding: ");
                        self.write_binding_inline(indent + 3, &item.binding);
                        if let Some(def) = &item.default_value_or_nil {
                            self.indent(indent + 3);
                            self.out.push_str("default: ");
                            self.write_expr_inline(indent + 3, def);
                        }
                    }
                }
            }
            B::BObject(b) => {
                let _ = write!(self.out, "BObject @{}", binding.loc.start);
                if b.close_brace_loc.start != 0 {
                    let _ = write!(self.out, " close_brace_loc={}", b.close_brace_loc.start);
                }
                if b.is_single_line {
                    self.out.push_str(" is_single_line");
                }
                self.out.push('\n');
                if !b.properties.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "properties [{}]", b.properties.len());
                    for prop in &b.properties {
                        self.indent(indent + 2);
                        let _ = write!(self.out, "PropertyBinding @{}", prop.loc.start);
                        if prop.close_bracket_loc.start != 0 {
                            let _ = write!(self.out, " close_bracket_loc={}", prop.close_bracket_loc.start);
                        }
                        if prop.is_computed {
                            self.out.push_str(" is_computed");
                        }
                        if prop.is_spread {
                            self.out.push_str(" is_spread");
                        }
                        if prop.prefer_quoted_key {
                            self.out.push_str(" prefer_quoted_key");
                        }
                        self.out.push('\n');
                        self.indent(indent + 3);
                        self.out.push_str("key: ");
                        self.write_expr_inline(indent + 3, &prop.key);
                        self.indent(indent + 3);
                        self.out.push_str("value: ");
                        self.write_binding_inline(indent + 3, &prop.value);
                        if let Some(def) = &prop.default_value_or_nil {
                            self.indent(indent + 3);
                            self.out.push_str("default: ");
                            self.write_expr_inline(indent + 3, def);
                        }
                    }
                }
            }
        }
    }

    fn write_expr(&mut self, indent: usize, expr: &Expr<'_>) {
        self.indent(indent);
        self.write_expr_inline(indent, expr);
    }

    fn write_expr_inline(&mut self, indent: usize, expr: &Expr<'_>) {
        match &expr.data {
            E::EMissing(_) => {
                let _ = writeln!(self.out, "EMissing @{}", expr.loc.start);
            }
            E::ESuper(_) => {
                let _ = writeln!(self.out, "ESuper @{}", expr.loc.start);
            }
            E::ENull(_) => {
                let _ = writeln!(self.out, "ENull @{}", expr.loc.start);
            }
            E::EUndefined(_) => {
                let _ = writeln!(self.out, "EUndefined @{}", expr.loc.start);
            }
            E::EThis(_) => {
                let _ = writeln!(self.out, "EThis @{}", expr.loc.start);
            }
            E::EBoolean(e) => {
                let _ = writeln!(self.out, "EBoolean @{} {}", expr.loc.start, e.value);
            }
            E::ENumber(e) => {
                let _ = write!(self.out, "ENumber @{} ", expr.loc.start);
                self.write_f64(e.value);
                self.out.push('\n');
            }
            E::EBigInt(e) => {
                let _ = write!(self.out, "EBigInt @{} ", expr.loc.start);
                self.write_str(e.value);
                self.out.push('\n');
            }
            E::ERegExp(e) => {
                let _ = write!(self.out, "ERegExp @{} ", expr.loc.start);
                self.write_bytes(e.value);
                self.out.push('\n');
            }
            E::EJSXText(e) => {
                let _ = write!(self.out, "EJSXText @{} ", expr.loc.start);
                self.write_bytes(e.raw);
                self.out.push('\n');
            }
            E::ENewTarget(e) => {
                let _ = write!(self.out, "ENewTarget @{} ", expr.loc.start);
                self.write_range(e.range);
                self.out.push('\n');
            }
            E::EImportMeta(e) => {
                let _ = writeln!(self.out, "EImportMeta @{} {}", expr.loc.start, e.range_len);
            }
            E::EIdentifier(e) => {
                let _ = write!(self.out, "EIdentifier @{} ", expr.loc.start);
                self.write_ref(e.r#ref);
                if e.must_keep_due_to_with_stmt {
                    self.out.push_str(" must_keep_due_to_with_stmt");
                }
                if e.can_be_removed_if_unused {
                    self.out.push_str(" can_be_removed_if_unused");
                }
                if e.call_can_be_unwrapped_if_unused {
                    self.out.push_str(" call_can_be_unwrapped_if_unused");
                }
                self.out.push('\n');
            }
            E::EImportIdentifier(e) => {
                let _ = write!(self.out, "EImportIdentifier @{} ", expr.loc.start);
                self.write_ref(e.r#ref);
                if e.prefer_quoted_key {
                    self.out.push_str(" prefer_quoted_key");
                }
                if e.was_originally_identifier {
                    self.out.push_str(" was_originally_identifier");
                }
                self.out.push('\n');
            }
            E::EPrivateIdentifier(e) => {
                let _ = write!(self.out, "EPrivateIdentifier @{} ", expr.loc.start);
                self.write_ref(e.r#ref);
                self.out.push('\n');
            }
            E::ENameOfSymbol(e) => {
                let _ = write!(self.out, "ENameOfSymbol @{} ", expr.loc.start);
                self.write_ref(e.r#ref);
                if e.has_property_key_comment {
                    self.out.push_str(" has_property_key_comment");
                }
                self.out.push('\n');
            }
            E::EString(e) => {
                let _ = write!(self.out, "EString @{} ", expr.loc.start);
                self.write_utf16(e.value);
                if e.legacy_octal_loc.start != 0 {
                    let _ = write!(self.out, " legacy_octal_loc={}", e.legacy_octal_loc.start);
                }
                if e.prefer_template {
                    self.out.push_str(" prefer_template");
                }
                if e.has_property_key_comment {
                    self.out.push_str(" has_property_key_comment");
                }
                if e.contains_unique_key {
                    self.out.push_str(" contains_unique_key");
                }
                self.out.push('\n');
            }
            E::ERequireString(e) => {
                let _ = write!(self.out, "ERequireString @{} {}", expr.loc.start, e.import_record_index);
                if e.close_paren_loc.start != 0 {
                    let _ = write!(self.out, " close_paren_loc={}", e.close_paren_loc.start);
                }
                self.out.push('\n');
            }
            E::ERequireResolveString(e) => {
                let _ = write!(self.out, "ERequireResolveString @{} {}", expr.loc.start, e.import_record_index);
                if e.close_paren_loc.start != 0 {
                    let _ = write!(self.out, " close_paren_loc={}", e.close_paren_loc.start);
                }
                self.out.push('\n');
            }
            E::EImportString(e) => {
                let _ = write!(self.out, "EImportString @{} {}", expr.loc.start, e.import_record_index);
                if e.close_paren_loc.start != 0 {
                    let _ = write!(self.out, " close_paren_loc={}", e.close_paren_loc.start);
                }
                self.out.push('\n');
            }
            E::EImportCall(e) => {
                let _ = write!(self.out, "EImportCall @{} phase={}", expr.loc.start, import_phase_name(e.phase));
                if e.close_paren_loc.start != 0 {
                    let _ = write!(self.out, " close_paren_loc={}", e.close_paren_loc.start);
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("expr: ");
                self.write_expr_inline(indent + 1, &e.expr);
                if let Some(opts) = &e.options_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("options: ");
                    self.write_expr_inline(indent + 1, opts);
                }
            }
            E::EArray(e) => {
                let _ = write!(self.out, "EArray @{}", expr.loc.start);
                if e.comma_after_spread.start != 0 {
                    let _ = write!(self.out, " comma_after_spread={}", e.comma_after_spread.start);
                }
                if e.close_bracket_loc.start != 0 {
                    let _ = write!(self.out, " close_bracket_loc={}", e.close_bracket_loc.start);
                }
                if e.is_single_line {
                    self.out.push_str(" is_single_line");
                }
                if e.is_parenthesized {
                    self.out.push_str(" is_parenthesized");
                }
                self.out.push('\n');
                if !e.items.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "items [{}]", e.items.len());
                    for item in &e.items {
                        self.write_expr(indent + 2, item);
                    }
                }
            }
            E::EUnary(e) => {
                let _ = write!(self.out, "EUnary @{} {}", expr.loc.start, op_code_name(e.op));
                if e.was_originally_typeof_identifier {
                    self.out.push_str(" was_originally_typeof_identifier");
                }
                if e.was_originally_delete_of_identifier_or_property_access {
                    self.out.push_str(" was_originally_delete_of_identifier_or_property_access");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &e.value);
            }
            E::EBinary(e) => {
                let _ = write!(self.out, "EBinary @{} {}", expr.loc.start, op_code_name(e.op));
                if e.is_parenthesized {
                    self.out.push_str(" is_parenthesized");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("left: ");
                self.write_expr_inline(indent + 1, &e.left);
                self.indent(indent + 1);
                self.out.push_str("right: ");
                self.write_expr_inline(indent + 1, &e.right);
            }
            E::ENew(e) => {
                let _ = write!(self.out, "ENew @{}", expr.loc.start);
                if e.close_paren_loc.start != 0 {
                    let _ = write!(self.out, " close_paren_loc={}", e.close_paren_loc.start);
                }
                if e.is_multi_line {
                    self.out.push_str(" is_multi_line");
                }
                if e.can_be_unwrapped_if_unused {
                    self.out.push_str(" can_be_unwrapped_if_unused");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("target: ");
                self.write_expr_inline(indent + 1, &e.target);
                if !e.args.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "args [{}]", e.args.len());
                    for arg in &e.args {
                        self.write_expr(indent + 2, arg);
                    }
                }
            }
            E::ECall(e) => {
                let _ = write!(self.out, "ECall @{}", expr.loc.start);
                if e.close_paren_loc.start != 0 {
                    let _ = write!(self.out, " close_paren_loc={}", e.close_paren_loc.start);
                }
                if e.optional_chain != OptionalChain::OptionalChainNone {
                    let _ = write!(self.out, " optional_chain={}", optional_chain_name(e.optional_chain));
                }
                if e.kind != js_ast::CallKind::NormalCall {
                    let _ = write!(self.out, " kind={}", call_kind_name(e.kind));
                }
                if e.is_multi_line {
                    self.out.push_str(" is_multi_line");
                }
                if e.can_be_unwrapped_if_unused {
                    self.out.push_str(" can_be_unwrapped_if_unused");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("target: ");
                self.write_expr_inline(indent + 1, &e.target);
                if !e.args.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "args [{}]", e.args.len());
                    for arg in &e.args {
                        self.write_expr(indent + 2, arg);
                    }
                }
            }
            E::EDot(e) => {
                let _ = write!(self.out, "EDot @{} ", expr.loc.start);
                self.write_str(e.name);
                if e.name_loc.start != 0 {
                    let _ = write!(self.out, " name_loc={}", e.name_loc.start);
                }
                if e.optional_chain != OptionalChain::OptionalChainNone {
                    let _ = write!(self.out, " optional_chain={}", optional_chain_name(e.optional_chain));
                }
                if e.can_be_removed_if_unused {
                    self.out.push_str(" can_be_removed_if_unused");
                }
                if e.call_can_be_unwrapped_if_unused {
                    self.out.push_str(" call_can_be_unwrapped_if_unused");
                }
                if e.is_symbol_instance {
                    self.out.push_str(" is_symbol_instance");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("target: ");
                self.write_expr_inline(indent + 1, &e.target);
            }
            E::EIndex(e) => {
                let _ = write!(self.out, "EIndex @{}", expr.loc.start);
                if e.close_bracket_loc.start != 0 {
                    let _ = write!(self.out, " close_bracket_loc={}", e.close_bracket_loc.start);
                }
                if e.optional_chain != OptionalChain::OptionalChainNone {
                    let _ = write!(self.out, " optional_chain={}", optional_chain_name(e.optional_chain));
                }
                if e.can_be_removed_if_unused {
                    self.out.push_str(" can_be_removed_if_unused");
                }
                if e.call_can_be_unwrapped_if_unused {
                    self.out.push_str(" call_can_be_unwrapped_if_unused");
                }
                if e.is_symbol_instance {
                    self.out.push_str(" is_symbol_instance");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("target: ");
                self.write_expr_inline(indent + 1, &e.target);
                self.indent(indent + 1);
                self.out.push_str("index: ");
                self.write_expr_inline(indent + 1, &e.index);
            }
            E::EArrow(e) => {
                let _ = write!(self.out, "EArrow @{}", expr.loc.start);
                if e.is_async {
                    self.out.push_str(" is_async");
                }
                if e.has_rest_arg {
                    self.out.push_str(" has_rest_arg");
                }
                if e.prefer_expr {
                    self.out.push_str(" prefer_expr");
                }
                if e.is_parenthesized {
                    self.out.push_str(" is_parenthesized");
                }
                if e.has_no_side_effects_comment {
                    self.out.push_str(" has_no_side_effects_comment");
                }
                self.out.push('\n');
                self.write_args(indent + 1, &e.args);
                self.write_fn_body(indent + 1, &e.body);
            }
            E::EFunction(e) => {
                let _ = write!(self.out, "EFunction @{}", expr.loc.start);
                if e.is_parenthesized {
                    self.out.push_str(" is_parenthesized");
                }
                self.out.push('\n');
                self.write_fn(indent + 1, &e.r#fn);
            }
            E::EClass(e) => {
                let _ = writeln!(self.out, "EClass @{}", expr.loc.start);
                self.write_class(indent + 1, &e.class);
            }
            E::EJSXElement(e) => {
                let _ = write!(self.out, "EJSXElement @{}", expr.loc.start);
                if e.close_loc.start != 0 {
                    let _ = write!(self.out, " close_loc={}", e.close_loc.start);
                }
                if e.is_tag_single_line {
                    self.out.push_str(" is_tag_single_line");
                }
                self.out.push('\n');
                if let Some(tag) = &e.tag_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("tag: ");
                    self.write_expr_inline(indent + 1, tag);
                }
                self.write_properties(indent + 1, &e.properties);
                if !e.nullable_children.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "children [{}]", e.nullable_children.len());
                    for child in &e.nullable_children {
                        self.write_expr(indent + 2, child);
                    }
                }
            }
            E::EObject(e) => {
                let _ = write!(self.out, "EObject @{}", expr.loc.start);
                if e.comma_after_spread.start != 0 {
                    let _ = write!(self.out, " comma_after_spread={}", e.comma_after_spread.start);
                }
                if e.close_brace_loc.start != 0 {
                    let _ = write!(self.out, " close_brace_loc={}", e.close_brace_loc.start);
                }
                if e.is_single_line {
                    self.out.push_str(" is_single_line");
                }
                if e.is_parenthesized {
                    self.out.push_str(" is_parenthesized");
                }
                self.out.push('\n');
                self.write_properties(indent + 1, &e.properties);
            }
            E::ESpread(e) => {
                let _ = writeln!(self.out, "ESpread @{}", expr.loc.start);
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &e.value);
            }
            E::ETemplate(e) => {
                let _ = write!(self.out, "ETemplate @{}", expr.loc.start);
                if e.head_loc.start != 0 {
                    let _ = write!(self.out, " head_loc={}", e.head_loc.start);
                }
                if e.legacy_octal_loc.start != 0 {
                    let _ = write!(self.out, " legacy_octal_loc={}", e.legacy_octal_loc.start);
                }
                if e.can_be_unwrapped_if_unused {
                    self.out.push_str(" can_be_unwrapped_if_unused");
                }
                if e.tag_was_originally_property_access {
                    self.out.push_str(" tag_was_originally_property_access");
                }
                self.out.push('\n');
                if let Some(tag) = &e.tag_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("tag: ");
                    self.write_expr_inline(indent + 1, tag);
                }
                if !e.head_raw.is_empty() {
                    self.indent(indent + 1);
                    self.out.push_str("head_raw: ");
                    self.write_bytes(e.head_raw);
                    self.out.push('\n');
                }
                if !e.head_cooked.is_empty() {
                    self.indent(indent + 1);
                    self.out.push_str("head_cooked: ");
                    self.write_utf16(e.head_cooked);
                    self.out.push('\n');
                }
                if !e.parts.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "parts [{}]", e.parts.len());
                    for part in &e.parts {
                        self.indent(indent + 2);
                        let _ = writeln!(self.out, "TemplatePart @{}", part.tail_loc.start);
                        self.indent(indent + 3);
                        self.out.push_str("value: ");
                        self.write_expr_inline(indent + 3, &part.value);
                        if !part.tail_raw.is_empty() {
                            self.indent(indent + 3);
                            self.out.push_str("tail_raw: ");
                            self.write_bytes(part.tail_raw);
                            self.out.push('\n');
                        }
                        if !part.tail_cooked.is_empty() {
                            self.indent(indent + 3);
                            self.out.push_str("tail_cooked: ");
                            self.write_utf16(part.tail_cooked);
                            self.out.push('\n');
                        }
                    }
                }
            }
            E::EInlinedEnum(e) => {
                let _ = write!(self.out, "EInlinedEnum @{} ", expr.loc.start);
                self.write_bytes(e.comment);
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &e.value);
            }
            E::EAnnotation(e) => {
                let _ = write!(self.out, "EAnnotation @{}", expr.loc.start);
                if e.flags.0 != 0 {
                    let _ = write!(self.out, " flags={}", format_flags(e.flags.0 as u64, ANNOTATION_FLAG_NAMES));
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &e.value);
            }
            E::EAwait(e) => {
                let _ = writeln!(self.out, "EAwait @{}", expr.loc.start);
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &e.value);
            }
            E::EYield(e) => {
                let _ = write!(self.out, "EYield @{}", expr.loc.start);
                if e.is_star {
                    self.out.push_str(" is_star");
                }
                self.out.push('\n');
                if let Some(v) = &e.value_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("value: ");
                    self.write_expr_inline(indent + 1, v);
                }
            }
            E::EIf(e) => {
                let _ = writeln!(self.out, "EIf @{}", expr.loc.start);
                self.indent(indent + 1);
                self.out.push_str("test: ");
                self.write_expr_inline(indent + 1, &e.test);
                self.indent(indent + 1);
                self.out.push_str("yes: ");
                self.write_expr_inline(indent + 1, &e.yes);
                self.indent(indent + 1);
                self.out.push_str("no: ");
                self.write_expr_inline(indent + 1, &e.no);
            }
        }
    }

    fn write_stmt(&mut self, indent: usize, stmt: &Stmt<'_>) {
        self.indent(indent);
        self.write_stmt_inline(indent, stmt);
    }

    fn write_stmt_inline(&mut self, indent: usize, stmt: &Stmt<'_>) {
        match &stmt.data {
            S::SEmpty(_) => {
                let _ = writeln!(self.out, "SEmpty @{}", stmt.loc.start);
            }
            S::SDebugger(_) => {
                let _ = writeln!(self.out, "SDebugger @{}", stmt.loc.start);
            }
            S::STypeScript(s) => {
                let _ = write!(self.out, "STypeScript @{}", stmt.loc.start);
                if s.was_declare_class {
                    self.out.push_str(" was_declare_class");
                }
                self.out.push('\n');
            }
            S::SComment(s) => {
                let _ = write!(self.out, "SComment @{} ", stmt.loc.start);
                self.write_bytes(s.text);
                if s.is_legal_comment {
                    self.out.push_str(" is_legal_comment");
                }
                self.out.push('\n');
            }
            S::SDirective(s) => {
                let _ = write!(self.out, "SDirective @{} ", stmt.loc.start);
                self.write_utf16(s.value);
                if s.legacy_octal_loc.start != 0 {
                    let _ = write!(self.out, " legacy_octal_loc={}", s.legacy_octal_loc.start);
                }
                self.out.push('\n');
            }
            S::SBlock(s) => {
                let _ = write!(self.out, "SBlock @{}", stmt.loc.start);
                if s.close_brace_loc.start != 0 {
                    let _ = write!(self.out, " close_brace_loc={}", s.close_brace_loc.start);
                }
                self.out.push('\n');
                if !s.stmts.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "stmts [{}]", s.stmts.len());
                    for child in &s.stmts {
                        self.write_stmt(indent + 2, child);
                    }
                }
            }
            S::SExportClause(s) => {
                let _ = write!(self.out, "SExportClause @{}", stmt.loc.start);
                if s.is_single_line {
                    self.out.push_str(" is_single_line");
                }
                self.out.push('\n');
                if !s.items.is_empty() {
                    self.write_clause_items(indent + 1, "items", &s.items);
                }
            }
            S::SExportFrom(s) => {
                let _ = write!(self.out, "SExportFrom @{} namespace=", stmt.loc.start);
                self.write_ref(s.namespace_ref);
                let _ = write!(self.out, " import_record={}", s.import_record_index);
                if s.is_single_line {
                    self.out.push_str(" is_single_line");
                }
                self.out.push('\n');
                if !s.items.is_empty() {
                    self.write_clause_items(indent + 1, "items", &s.items);
                }
            }
            S::SExportDefault(s) => {
                let _ = write!(self.out, "SExportDefault @{} default_name=", stmt.loc.start);
                self.write_loc_ref(s.default_name);
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_stmt_inline(indent + 1, &s.value);
            }
            S::SExportStar(s) => {
                let _ = write!(self.out, "SExportStar @{} namespace=", stmt.loc.start);
                self.write_ref(s.namespace_ref);
                let _ = write!(self.out, " import_record={}", s.import_record_index);
                if let Some(alias) = &s.alias {
                    self.out.push_str(" alias=");
                    self.write_str(alias.original_name);
                    let _ = write!(self.out, "@{}", alias.loc.start);
                }
                self.out.push('\n');
            }
            S::SExportEquals(s) => {
                let _ = writeln!(self.out, "SExportEquals @{}", stmt.loc.start);
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &s.value);
            }
            S::SLazyExport(s) => {
                let _ = writeln!(self.out, "SLazyExport @{}", stmt.loc.start);
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &s.value);
            }
            S::SExpr(s) => {
                let _ = write!(self.out, "SExpr @{}", stmt.loc.start);
                if s.is_from_class_or_fn_that_can_be_removed_if_unused {
                    self.out.push_str(" is_from_class_or_fn_that_can_be_removed_if_unused");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &s.value);
            }
            S::SEnum(s) => {
                let _ = write!(self.out, "SEnum @{} name=", stmt.loc.start);
                self.write_loc_ref(s.name);
                self.out.push_str(" arg=");
                self.write_ref(s.arg);
                if s.is_export {
                    self.out.push_str(" is_export");
                }
                self.out.push('\n');
                if !s.values.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "values [{}]", s.values.len());
                    for v in &s.values {
                        self.indent(indent + 2);
                        let _ = write!(self.out, "EnumValue @{} ", v.loc.start);
                        self.write_utf16(v.name);
                        self.out.push(' ');
                        self.write_ref(v.r#ref);
                        self.out.push('\n');
                        if let Some(val) = &v.value_or_nil {
                            self.indent(indent + 3);
                            self.out.push_str("value: ");
                            self.write_expr_inline(indent + 3, val);
                        }
                    }
                }
            }
            S::SNamespace(s) => {
                let _ = write!(self.out, "SNamespace @{} name=", stmt.loc.start);
                self.write_loc_ref(s.name);
                self.out.push_str(" arg=");
                self.write_ref(s.arg);
                if s.is_export {
                    self.out.push_str(" is_export");
                }
                self.out.push('\n');
                if !s.stmts.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "stmts [{}]", s.stmts.len());
                    for child in &s.stmts {
                        self.write_stmt(indent + 2, child);
                    }
                }
            }
            S::SFunction(s) => {
                let _ = write!(self.out, "SFunction @{}", stmt.loc.start);
                if s.is_export {
                    self.out.push_str(" is_export");
                }
                self.out.push('\n');
                self.write_fn(indent + 1, &s.r#fn);
            }
            S::SClass(s) => {
                let _ = write!(self.out, "SClass @{}", stmt.loc.start);
                if s.is_export {
                    self.out.push_str(" is_export");
                }
                self.out.push('\n');
                self.write_class(indent + 1, &s.class);
            }
            S::SLabel(s) => {
                let _ = write!(self.out, "SLabel @{} name=", stmt.loc.start);
                self.write_loc_ref(s.name);
                if s.is_single_line_stmt {
                    self.out.push_str(" is_single_line_stmt");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("stmt: ");
                self.write_stmt_inline(indent + 1, &s.stmt);
            }
            S::SIf(s) => {
                let _ = write!(self.out, "SIf @{}", stmt.loc.start);
                if s.is_single_line_yes {
                    self.out.push_str(" is_single_line_yes");
                }
                if s.is_single_line_no {
                    self.out.push_str(" is_single_line_no");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("test: ");
                self.write_expr_inline(indent + 1, &s.test);
                self.indent(indent + 1);
                self.out.push_str("yes: ");
                self.write_stmt_inline(indent + 1, &s.yes);
                if let Some(no) = &s.no_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("no: ");
                    self.write_stmt_inline(indent + 1, no);
                }
            }
            S::SFor(s) => {
                let _ = write!(self.out, "SFor @{}", stmt.loc.start);
                if s.is_single_line_body {
                    self.out.push_str(" is_single_line_body");
                }
                if s.is_lowered_for_await {
                    self.out.push_str(" is_lowered_for_await");
                }
                self.out.push('\n');
                if let Some(init) = &s.init_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("init: ");
                    self.write_stmt_inline(indent + 1, init);
                }
                if let Some(test) = &s.test_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("test: ");
                    self.write_expr_inline(indent + 1, test);
                }
                if let Some(update) = &s.update_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("update: ");
                    self.write_expr_inline(indent + 1, update);
                }
                self.indent(indent + 1);
                self.out.push_str("body: ");
                self.write_stmt_inline(indent + 1, &s.body);
            }
            S::SForIn(s) => {
                let _ = write!(self.out, "SForIn @{}", stmt.loc.start);
                if s.is_single_line_body {
                    self.out.push_str(" is_single_line_body");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("init: ");
                self.write_stmt_inline(indent + 1, &s.init);
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &s.value);
                self.indent(indent + 1);
                self.out.push_str("body: ");
                self.write_stmt_inline(indent + 1, &s.body);
            }
            S::SForOf(s) => {
                let _ = write!(self.out, "SForOf @{}", stmt.loc.start);
                if s.r#await != Range::default() {
                    self.out.push_str(" await=");
                    self.write_range(s.r#await);
                }
                if s.is_single_line_body {
                    self.out.push_str(" is_single_line_body");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("init: ");
                self.write_stmt_inline(indent + 1, &s.init);
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &s.value);
                self.indent(indent + 1);
                self.out.push_str("body: ");
                self.write_stmt_inline(indent + 1, &s.body);
            }
            S::SDoWhile(s) => {
                let _ = writeln!(self.out, "SDoWhile @{}", stmt.loc.start);
                self.indent(indent + 1);
                self.out.push_str("body: ");
                self.write_stmt_inline(indent + 1, &s.body);
                self.indent(indent + 1);
                self.out.push_str("test: ");
                self.write_expr_inline(indent + 1, &s.test);
            }
            S::SWhile(s) => {
                let _ = write!(self.out, "SWhile @{}", stmt.loc.start);
                if s.is_single_line_body {
                    self.out.push_str(" is_single_line_body");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("test: ");
                self.write_expr_inline(indent + 1, &s.test);
                self.indent(indent + 1);
                self.out.push_str("body: ");
                self.write_stmt_inline(indent + 1, &s.body);
            }
            S::SWith(s) => {
                let _ = write!(self.out, "SWith @{}", stmt.loc.start);
                if s.body_loc.start != 0 {
                    let _ = write!(self.out, " body_loc={}", s.body_loc.start);
                }
                if s.is_single_line_body {
                    self.out.push_str(" is_single_line_body");
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &s.value);
                self.indent(indent + 1);
                self.out.push_str("body: ");
                self.write_stmt_inline(indent + 1, &s.body);
            }
            S::STry(s) => {
                let _ = write!(self.out, "STry @{}", stmt.loc.start);
                if s.block_loc.start != 0 {
                    let _ = write!(self.out, " block_loc={}", s.block_loc.start);
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("block:\n");
                self.write_sblock_fields(indent + 2, &s.block);
                if let Some(catch) = &s.catch {
                    self.indent(indent + 1);
                    let _ = write!(self.out, "catch: @{}", catch.loc.start);
                    if catch.block_loc.start != 0 {
                        let _ = write!(self.out, " block_loc={}", catch.block_loc.start);
                    }
                    self.out.push('\n');
                    if let Some(binding) = &catch.binding_or_nil {
                        self.indent(indent + 2);
                        self.out.push_str("binding: ");
                        self.write_binding_inline(indent + 2, binding);
                    }
                    self.write_sblock_fields(indent + 2, &catch.block);
                }
                if let Some(finally) = &s.finally {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "finally: @{}", finally.loc.start);
                    self.write_sblock_fields(indent + 2, &finally.block);
                }
            }
            S::SSwitch(s) => {
                let _ = write!(self.out, "SSwitch @{}", stmt.loc.start);
                if s.body_loc.start != 0 {
                    let _ = write!(self.out, " body_loc={}", s.body_loc.start);
                }
                if s.close_brace_loc.start != 0 {
                    let _ = write!(self.out, " close_brace_loc={}", s.close_brace_loc.start);
                }
                self.out.push('\n');
                self.indent(indent + 1);
                self.out.push_str("test: ");
                self.write_expr_inline(indent + 1, &s.test);
                if !s.cases.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "cases [{}]", s.cases.len());
                    for c in &s.cases {
                        self.indent(indent + 2);
                        let _ = writeln!(self.out, "Case @{}", c.loc.start);
                        if let Some(v) = &c.value_or_nil {
                            self.indent(indent + 3);
                            self.out.push_str("value: ");
                            self.write_expr_inline(indent + 3, v);
                        }
                        if !c.body.is_empty() {
                            self.indent(indent + 3);
                            let _ = writeln!(self.out, "body [{}]", c.body.len());
                            for bs in &c.body {
                                self.write_stmt(indent + 4, bs);
                            }
                        }
                    }
                }
            }
            S::SImport(s) => {
                let _ = write!(self.out, "SImport @{} namespace=", stmt.loc.start);
                self.write_ref(s.namespace_ref);
                let _ = write!(self.out, " import_record={}", s.import_record_index);
                if let Some(dn) = s.default_name {
                    self.out.push_str(" default_name=");
                    self.write_loc_ref(dn);
                }
                if let Some(sl) = s.star_name_loc {
                    let _ = write!(self.out, " star_name_loc={}", sl.start);
                }
                if s.is_single_line {
                    self.out.push_str(" is_single_line");
                }
                self.out.push('\n');
                if let Some(items) = &s.items {
                    self.write_clause_items(indent + 1, "items", items);
                }
            }
            S::SReturn(s) => {
                let _ = writeln!(self.out, "SReturn @{}", stmt.loc.start);
                if let Some(v) = &s.value_or_nil {
                    self.indent(indent + 1);
                    self.out.push_str("value: ");
                    self.write_expr_inline(indent + 1, v);
                }
            }
            S::SThrow(s) => {
                let _ = writeln!(self.out, "SThrow @{}", stmt.loc.start);
                self.indent(indent + 1);
                self.out.push_str("value: ");
                self.write_expr_inline(indent + 1, &s.value);
            }
            S::SLocal(s) => {
                let _ = write!(self.out, "SLocal @{} {}", stmt.loc.start, local_kind_name(s.kind));
                if s.is_export {
                    self.out.push_str(" is_export");
                }
                if s.was_ts_import_equals {
                    self.out.push_str(" was_ts_import_equals");
                }
                self.out.push('\n');
                if !s.decls.is_empty() {
                    self.indent(indent + 1);
                    let _ = writeln!(self.out, "decls [{}]", s.decls.len());
                    for decl in &s.decls {
                        self.indent(indent + 2);
                        self.out.push_str("Decl\n");
                        self.indent(indent + 3);
                        self.out.push_str("binding: ");
                        self.write_binding_inline(indent + 3, &decl.binding);
                        if let Some(v) = &decl.value_or_nil {
                            self.indent(indent + 3);
                            self.out.push_str("value: ");
                            self.write_expr_inline(indent + 3, v);
                        }
                    }
                }
            }
            S::SBreak(s) => {
                let _ = write!(self.out, "SBreak @{}", stmt.loc.start);
                if let Some(label) = s.label {
                    self.out.push_str(" label=");
                    self.write_loc_ref(label);
                }
                self.out.push('\n');
            }
            S::SContinue(s) => {
                let _ = write!(self.out, "SContinue @{}", stmt.loc.start);
                if let Some(label) = s.label {
                    self.out.push_str(" label=");
                    self.write_loc_ref(label);
                }
                self.out.push('\n');
            }
        }
    }
}
