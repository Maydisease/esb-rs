//! Install the final import records without modifying the parser caches.
//!
//! Note: Go copies slices of import records on the parser thread. Here the
//! graph stores a frozen tree alongside an optional `Arc<[ImportRecord]>`
//! override so resolved import records are installed in O(1) without cloning
//! the cached AST.

use graph::InputFileRepr;
use std::sync::Arc;

pub(super) fn install_records(repr: &mut InputFileRepr, records: Vec<ast::ImportRecord>) {
    let Some(old) = repr.import_records() else { return };
    if old.len() == records.len()
        && old.iter().zip(&records).all(|(a, b)| {
            a.path == b.path
                && a.flags == b.flags
                && a.source_index == b.source_index
                && a.copy_source_index == b.copy_source_index
        })
    {
        return;
    }
    let records: Arc<[ast::ImportRecord]> = Arc::from(records);
    match repr {
        InputFileRepr::JS(js) => js.import_records = Some(records),
        InputFileRepr::CSS(css) => css.import_records = Some(records),
        InputFileRepr::Copy(_) | InputFileRepr::None => {}
    }
}
