//! Port of esbuild's "internal/js_parser/sourcemap_parser.go".

use go_std::strconv;
use helpers::{utf16_equals_string, utf16_to_string};
use js_ast::{EObject, Expr, E};
use logger::{LineColumnTracker, Loc, Log, Range, Source};
use sourcemap::{decode_vlq_utf16, Mapping, SourceContent, SourceMap};

use crate::{parse_json, JSONOptions};

struct SourceMapSection<'e, 'a> {
    line_offset: i32,
    column_offset: i32,
    source_map: &'e EObject<'a>,
}

// These properties all came from parse_json, so their keys are strings and
// their values are present even when the corresponding JSON value is null.
fn fields<'e, 'a>(obj: &'e EObject<'a>) -> impl Iterator<Item = (&'a [u16], &'e Expr<'a>)> {
    obj.properties.iter().map(|prop| {
        let E::EString(key) = &prop.key.data else { unreachable!() };
        (key.value, prop.value_or_nil.as_ref().unwrap())
    })
}

fn parse_sections<'e, 'a>(
    obj: &'e EObject<'a>,
    log: &Log,
    tracker: &mut LineColumnTracker,
) -> Option<Vec<SourceMapSection<'e, 'a>>> {
    let Some((_, value)) = fields(obj).find(|(key, _)| utf16_equals_string(key, "sections")) else {
        return Some(vec![SourceMapSection { line_offset: 0, column_offset: 0, source_map: obj }]);
    };
    let E::EArray(value) = &value.data else {
        log.add_error(Some(tracker), Range { loc: value.loc, len: 0 }, "Expected \"sections\" to be an array");
        return None;
    };
    let mut sections = Vec::new();
    for item in value.items.iter() {
        let E::EObject(element) = &item.data else { continue };
        let mut line_offset = 0;
        let mut column_offset = 0;
        let mut section_source_map = None;

        for (key, prop) in fields(element) {
            match utf16_to_string(key).as_slice() {
                b"offset" => {
                    let E::EObject(offset) = &prop.data else {
                        log.add_error(
                            Some(tracker),
                            Range { loc: prop.loc, len: 0 },
                            "Expected \"offset\" to be an object",
                        );
                        return None;
                    };
                    for (key, value) in fields(offset) {
                        if let E::ENumber(number) = &value.data {
                            // Note: Saturating casts match Go on arm64 for out-of-range offsets.
                            if utf16_equals_string(key, "line") {
                                line_offset = number.value as i32;
                            } else if utf16_equals_string(key, "column") {
                                column_offset = number.value as i32;
                            }
                        }
                    }
                }
                b"map" => {
                    let E::EObject(map) = &prop.data else {
                        log.add_error(
                            Some(tracker),
                            Range { loc: prop.loc, len: 0 },
                            "Expected \"map\" to be an object",
                        );
                        return None;
                    };
                    section_source_map = Some(&**map);
                }
                _ => {}
            }
        }

        if let Some(source_map) = section_source_map {
            sections.push(SourceMapSection { line_offset, column_offset, source_map });
        }
    }
    Some(sections)
}

#[derive(Default)]
struct Mappings {
    items: Vec<Mapping>,
    generated_line: i32,
    generated_column: i32,
    need_sort: bool,
}

struct MappingError {
    current: usize,
    len: usize,
    text: String,
}

impl Mappings {
    // Parse the mappings
    fn parse(
        &mut self,
        section: &SourceMapSection<'_, '_>,
        raw: &[u16],
        sources: std::ops::Range<i32>,
        names: std::ops::Range<i32>,
    ) -> Result<(), MappingError> {
        let line_offset = section.line_offset;
        let column_offset = section.column_offset;
        if (line_offset, column_offset) < (self.generated_line, self.generated_column) {
            self.need_sort = true;
        }

        self.generated_line = line_offset;
        self.generated_column = column_offset;
        let mut source_index = sources.start;
        let mut original_line = 0i32;
        let mut original_column = 0i32;
        let mut original_name = names.start;
        let mut current = 0;

        while current < raw.len() {
            // Handle a line break
            if raw[current] == b';' as u16 {
                self.generated_line = self.generated_line.wrapping_add(1);
                self.generated_column = 0;
                current += 1;
                continue;
            }

            // Read the generated column
            let (delta, i) = read_field(raw, current, "generated column")?;
            if delta < 0 {
                // This would mess up binary search
                self.need_sort = true;
            }
            self.generated_column = self.generated_column.wrapping_add(delta);
            if (self.generated_line == line_offset && self.generated_column < column_offset)
                || self.generated_column < 0
            {
                return Err(invalid_field(current, i, "generated column", self.generated_column));
            }
            current += i;

            // According to the specification, it's valid for a mapping to have 1,
            // 4, or 5 variable-length fields. Having one field means there's no
            // original location information, which is pretty useless. Just ignore
            // those entries.
            if current == raw.len() {
                break;
            }
            if raw[current] == b',' as u16 {
                current += 1;
                continue;
            }
            if raw[current] == b';' as u16 {
                continue;
            }

            // Read the original source
            let (delta, i) = read_field(raw, current, "source index")?;
            source_index = source_index.wrapping_add(delta);
            if !sources.contains(&source_index) {
                return Err(invalid_field(current, i, "source index", source_index));
            }
            current += i;

            // Read the original line
            let (delta, i) = read_field(raw, current, "original line")?;
            original_line = original_line.wrapping_add(delta);
            if original_line < 0 {
                return Err(invalid_field(current, i, "original line", original_line));
            }
            current += i;

            // Read the original column
            let (delta, i) = read_field(raw, current, "original column")?;
            original_column = original_column.wrapping_add(delta);
            if original_column < 0 {
                return Err(invalid_field(current, i, "original column", original_column));
            }
            current += i;

            // Read the original name
            let mut optional_name = ast::Index32::default();
            if let Some((delta, i)) = decode_vlq_utf16(&raw[current..]) {
                original_name = original_name.wrapping_add(delta);
                if !names.contains(&original_name) {
                    return Err(invalid_field(current, i, "name index", original_name));
                }
                optional_name = ast::make_index32(original_name as u32);
                current += i;
            }

            // Handle the next character
            if current < raw.len() {
                if raw[current] == b',' as u16 {
                    current += 1;
                } else if raw[current] != b';' as u16 {
                    let quoted = strconv::quote(&utf16_to_string(&raw[current..current + 1]));
                    return Err(MappingError {
                        current,
                        len: 1,
                        text: format!("Invalid character after mapping: {quoted}"),
                    });
                }
            }

            self.items.push(Mapping {
                generated_line: self.generated_line,
                generated_column: self.generated_column,
                source_index,
                original_line,
                original_column,
                original_name: optional_name,
            });
        }

        Ok(())
    }
}

fn read_field(raw: &[u16], current: usize, field: &str) -> Result<(i32, usize), MappingError> {
    decode_vlq_utf16(&raw[current..]).ok_or_else(|| MappingError { current, len: 0, text: format!("Missing {field}") })
}

fn invalid_field(current: usize, len: usize, field: &str, value: i32) -> MappingError {
    MappingError { current, len, text: format!("Invalid {field} value: {value}") }
}

mod source_url;

/// New specification: https://tc39.es/ecma426/
/// Old specification: https://sourcemaps.info/spec.html
pub fn parse_source_map(log: Log, source: &Source) -> Option<SourceMap> {
    let arena = arena::Arena::new();
    let options = JSONOptions { error_suffix: " in source map".into(), ..Default::default() };
    let (expr, ok) = parse_json(arena.alloc(), log.clone(), source, options);
    if !ok {
        return None;
    }

    let mut tracker = logger::make_line_column_tracker(Some(source));
    let E::EObject(obj) = &expr.data else {
        log.add_error(Some(&mut tracker), Range { loc: expr.loc, len: 0 }, "Invalid source map");
        return None;
    };
    let sections = parse_sections(obj, &log, &mut tracker)?;
    let mut sources = Vec::new();
    let mut sources_content = Vec::new();
    let mut names = Vec::new();
    let mut mappings = Mappings::default();

    for section in sections {
        let mut sources_array: &[Expr] = &[];
        let mut sources_content_array: &[Expr] = &[];
        let mut names_array: &[Expr] = &[];
        let mut mappings_raw: &[u16] = &[];
        let mut mappings_start = 0;
        let mut source_root = Vec::new();
        let mut has_version = false;

        for (key, prop) in fields(section.source_map) {
            match (utf16_to_string(key).as_slice(), &prop.data) {
                (b"version", E::ENumber(value)) if value.value == 3.0 => has_version = true,
                (b"mappings", E::EString(value)) => {
                    mappings_raw = value.value;
                    mappings_start = prop.loc.start + 1;
                }
                (b"sourceRoot", E::EString(value)) => source_root = utf16_to_string(value.value),
                (b"sources", E::EArray(value)) => sources_array = &value.items,
                (b"sourcesContent", E::EArray(value)) => sources_content_array = &value.items,
                (b"names", E::EArray(value)) => names_array = &value.items,
                _ => {}
            }
        }

        // Silently ignore the section if the version was missing or incorrect
        if !has_version {
            continue;
        }

        // Silently ignore the section if the source map is pointless (i.e. empty)
        if mappings_raw.is_empty() || sources_array.is_empty() {
            continue;
        }

        let source_offset = sources.len() as i32;
        let name_offset = names.len() as i32;
        if let Err(MappingError { current, len, text }) = mappings.parse(
            &section,
            mappings_raw,
            source_offset..source_offset.wrapping_add(sources_array.len() as i32),
            name_offset..name_offset.wrapping_add(names_array.len() as i32),
        ) {
            let loc = Loc { start: mappings_start.wrapping_add(current as i32) };
            log.add_id(
                logger::MSG_ID_SOURCE_MAP_INVALID_SOURCE_MAPPINGS,
                logger::Warning,
                Some(&mut tracker),
                Range { loc, len: len as i32 },
                format!("Bad \"mappings\" data in source map at character {current}: {text}"),
            );
            return None;
        }

        // Try resolving relative source URLs into absolute source URLs.
        // See https://tc39.es/ecma426/#resolving-sources for details.
        let mut source_url_prefix = source_root;
        if !source_url_prefix.is_empty() {
            if let Some(index) = source_url_prefix.iter().rposition(|&c| c == b'/') {
                source_url_prefix.truncate(index + 1);
            } else {
                source_url_prefix.push(b'/');
            }
        }
        let base_url =
            (source.key_path.namespace == "file").then(|| source_url::file_url_from_file_path(&source.key_path.text));

        for item in sources_array {
            if let E::EString(element) = &item.data {
                let mut path = source_url_prefix.clone();
                path.extend(utf16_to_string(element.value));
                // Resolve this URL relative to the enclosing directory.
                // Ignore URL parse errors (such as "%XY" being an invalid escape).
                let url = source_url::resolve(&path, base_url.as_deref()).unwrap_or(path);
                // Note: SourceMap stores paths as String. A lone surrogate can
                // survive in an opaque URL, a raw query or an invalid URL.
                sources.push(
                    String::from_utf8(url).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
                );
            } else {
                sources.push(String::new());
            }
        }

        if !sources_content_array.is_empty() {
            // It's possible that one of the source maps inside "sections" has
            // different lengths for the "sources" and "sourcesContent" arrays.
            // This is bad because we need to use a single index to get the name
            // of the source from "sources[i]" and the content of the source
            // from "sourcesContent[i]".
            //
            // So if a previous source map had a shorter "sourcesContent" array
            // than its "sources" array (or if the previous source map just had
            // no "sourcesContent" array), expand our aggregated array to the
            // right length by padding it out with empty entries.
            sources_content.resize_with(source_offset as usize, SourceContent::default);

            // Make sure we don't ever record more "sourcesContent" entries
            // than there are "sources" entries, which is possible because
            // these are two separate arrays in the source map JSON. We need
            // to avoid this because that would mess up our shared indexing
            // of the "sources" and "sourcesContent" arrays. See the above
            // comment for more details.
            for item in sources_content_array.iter().take(sources_array.len()) {
                if let E::EString(element) = &item.data {
                    sources_content.push(SourceContent {
                        value: Some(element.value.to_vec()),
                        quoted: source.text_for_range(source.range_of_string(item.loc)).to_vec(),
                    });
                } else {
                    sources_content.push(SourceContent::default());
                }
            }
        }

        for item in names_array {
            names.push(match &item.data {
                E::EString(element) => utf16_to_string(element.value),
                _ => Vec::new(),
            });
        }
    }

    // Silently fail if the source map is pointless (i.e. empty)
    if sources.is_empty() || mappings.items.is_empty() {
        return None;
    }

    if mappings.need_sort {
        // If we get here, some mappings are out of order. Lines can't be out of
        // order by construction but columns can. This is a pretty rare situation
        // because almost all source map generators always write out mappings in
        // order as they write the output instead of scrambling the order.
        //
        // Note: Go's mappingArray.Less uses <= for columns, so the later
        // element wins every tie during sort.Stable. Reverse before a stable
        // sort to reproduce this without an inconsistent Rust comparator.
        mappings.items.reverse();
        mappings.items.sort_by_key(|m| (m.generated_line, m.generated_column));
    }

    Some(SourceMap { sources, sources_content, mappings: mappings.items, names })
}
