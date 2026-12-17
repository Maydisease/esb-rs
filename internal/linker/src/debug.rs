//! Port of "internal/linker/debug.go".
#![allow(dead_code)]
use crate::types::LinkerContext;
use std::fmt::Write;

// Set this to true and then load the resulting metafile in "graph-debugger.html"
// to debug graph information.
//
// This is deliberately not exposed in the final binary. It is *very* internal
// and only exists to help debug esbuild itself. Make sure this is always set
// back to false before committing.
pub(crate) const DEBUG_VERBOSE_METAFILE: bool = false;

impl LinkerContext<'_, '_> {
    pub(crate) fn generate_extra_data_for_file_js(&self, source_index: u32) -> String {
        if !DEBUG_VERBOSE_METAFILE {
            return String::new();
        }
        let file = &self.graph.files[source_index as usize];
        let graph::LinkerRepr::JS(repr) = &file.repr else { unreachable!() };
        let mut sb = String::new();
        let mut is_first_part_with_stmts = true;
        let quote = |v: &[u8]| String::from_utf8(helpers::quote_for_json(v, self.options.ascii_only)).unwrap();
        let quote_sym = |r: ast::Ref| {
            let mut name = format!("{}:{} [", r.source_index, r.inner_index).into_bytes();
            name.extend_from_slice(self.graph.symbols.get(r).original_name);
            name.push(b']');
            quote(&name)
        };

        sb.push_str(r#","parts":["#);
        for (part_index, part) in repr.parts.iter().enumerate() {
            if part_index > 0 {
                sb.push(',');
            }
            let mut code: &[u8] = &[];
            write!(sb, r#"{{"isLive":{},"canBeRemovedIfUnused":{}"#, part.is_live, part.can_be_removed_if_unused)
                .unwrap();
            if part_index == js_ast::NS_EXPORT_PART_INDEX as usize {
                sb.push_str(r#","nsExportPartIndex":true"#);
            } else if ast::make_index32(part_index as u32) == repr.meta.wrapper_part_index {
                sb.push_str(r#","wrapperPartIndex":true"#);
            } else if let Some(stmt) = part.stmts.first() {
                let contents = &file.input_file.source.contents;
                let mut start = stmt.loc.start as usize;
                if is_first_part_with_stmts {
                    start = 0;
                    is_first_part_with_stmts = false;
                }
                let mut end = contents.len();
                if let Some(next) = repr.parts.get(part_index + 1).and_then(|next| next.stmts.first()) {
                    if next.loc.start as isize >= start as isize {
                        end = next.loc.start as usize;
                    }
                }
                start = move_before_export(contents, start);
                end = move_before_export(contents, end);
                code = &contents[start..end];
            }

            // importRecords
            sb.push_str(r#","importRecords":["#);
            let mut is_first = true;
            for &i in &part.import_record_indices {
                let record = &repr.import_records[i as usize];
                if !record.source_index.is_valid() {
                    continue;
                }
                if !is_first {
                    sb.push(',');
                }
                is_first = false;
                let path =
                    &self.graph.files[record.source_index.get_index() as usize].input_file.source.pretty_paths.rel;
                write!(sb, r#"{{"source":{}}}"#, quote(path.as_bytes())).unwrap();
            }
            sb.push(']');

            // declaredSymbols
            sb.push_str(r#","declaredSymbols":["#);
            is_first = true;
            for decl_sym in &part.declared_symbols {
                if !decl_sym.is_top_level {
                    continue;
                }
                if !is_first {
                    sb.push(',');
                }
                is_first = false;
                write!(sb, r#"{{"name":{}}}"#, quote_sym(decl_sym.r#ref)).unwrap();
            }
            sb.push(']');

            // symbolUses
            sb.push_str(r#","symbolUses":["#);
            for (i, (&r, uses)) in part.symbol_uses.iter().enumerate() {
                if i > 0 {
                    sb.push(',');
                }
                write!(sb, r#"{{"name":{},"countEstimate":{}}}"#, quote_sym(r), uses.count_estimate).unwrap();
            }
            sb.push(']');

            // dependencies
            sb.push_str(r#","dependencies":["#);
            for (i, dep) in part.dependencies.iter().enumerate() {
                if i > 0 {
                    sb.push(',');
                }
                let path = &self.graph.files[dep.source_index as usize].input_file.source.pretty_paths.rel;
                write!(sb, r#"{{"source":{},"partIndex":{}}}"#, quote(path.as_bytes()), dep.part_index).unwrap();
            }
            sb.push(']');

            // code
            write!(sb, r#","code":{}}}"#, quote(code)).unwrap();
        }
        sb.push(']');
        sb
    }
}

pub(crate) fn move_before_export(contents: &[u8], i: usize) -> usize {
    let mut text = &contents[..i];
    while matches!(text.last(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
        text = &text[..text.len() - 1];
    }
    if let Some(prefix) = text.strip_suffix(b"export") {
        return prefix.len();
    }
    i
}
