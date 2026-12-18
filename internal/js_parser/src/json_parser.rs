//! Port of esbuild's "internal/js_parser/json_parser.go".

use go_std::FxHashMap as HashMap;
use std::collections::hash_map::Entry;

use arena::Alloc;
use go_std::strconv;
use js_ast::{EArray, EBigInt, EBoolean, ENull, ENumber, EObject, EString, Expr, Property, PropertyField, E};
use js_lexer::{JSONFlavor, LexResult, Lexer, T, T::*};
use logger::{LineColumnTracker, Log, Range, Source};

struct JsonParser<'a, 's> {
    alloc: Alloc<'a>,
    log: Log,
    tracker: LineColumnTracker,
    lexer: Lexer<'s>,
    options: JSONOptions,
    suppress_warnings_about_weird_code: bool,
}

impl<'a> JsonParser<'a, '_> {
    fn parse_maybe_trailing_comma(&mut self, close_token: T) -> LexResult<bool> {
        let comma_range = self.lexer.range();
        self.lexer.expect(TComma)?;

        if self.lexer.token == close_token {
            if self.options.flavor == js_lexer::JSON {
                self.log.add_error(Some(&mut self.tracker), comma_range, "JSON does not support trailing commas");
            }
            return Ok(false);
        }
        Ok(true)
    }

    fn parse_expr(&mut self) -> LexResult<Expr<'a>> {
        // Note: Go grows the goroutine stack. Keep unfinished containers on
        // an explicit stack so deeply nested input also works on fixed stacks.
        let mut parents: Vec<(Expr<'a>, HashMap<Vec<u8>, Range>)> = Vec::new();
        let mut value = None;
        loop {
            if let Some((parent, duplicates)) = parents.last_mut() {
                let after_value = value.is_some();
                let (close, close_loc, single_line) = match &mut parent.data {
                    E::EArray(array) => {
                        let array = &mut **array;
                        if let Some(item) = value.take() {
                            array.items.push(self.alloc, item);
                        }
                        (TCloseBracket, &mut array.close_bracket_loc, &mut array.is_single_line)
                    }
                    E::EObject(object) => {
                        let object = &mut **object;
                        if let Some(item) = value.take() {
                            object.properties.last_mut().unwrap().value_or_nil = Some(item);
                        }
                        (TCloseBrace, &mut object.close_brace_loc, &mut object.is_single_line)
                    }
                    _ => unreachable!(),
                };

                *single_line &= !self.lexer.has_newline_before;
                if self.lexer.token == close || (after_value && !self.parse_maybe_trailing_comma(close)?) {
                    *single_line &= !self.lexer.has_newline_before;
                    *close_loc = self.lexer.loc();
                    self.lexer.expect(close)?;
                    value = Some(parents.pop().unwrap().0);
                    continue;
                }

                *single_line &= !self.lexer.has_newline_before;
                if let E::EObject(object) = &mut parent.data {
                    let property = self.parse_property_key(duplicates)?;
                    object.properties.push(self.alloc, property);
                }
            } else if let Some(result) = value {
                return Ok(result);
            }

            let loc = self.lexer.loc();
            let data = match self.lexer.token {
                TOpenBracket => E::EArray(self.alloc.new_box(EArray { is_single_line: true, ..Default::default() })),
                TOpenBrace => E::EObject(self.alloc.new_box(EObject { is_single_line: true, ..Default::default() })),
                _ => {
                    value = Some(self.parse_atom()?);
                    continue;
                }
            };
            self.lexer.next()?;
            parents.push((Expr { loc, data }, HashMap::default()));
        }
    }

    fn parse_atom(&mut self) -> LexResult<Expr<'a>> {
        let loc = self.lexer.loc();
        let data = match self.lexer.token {
            TFalse | TTrue => {
                let value = self.lexer.token == TTrue;
                self.lexer.next()?;
                E::EBoolean(EBoolean { value })
            }
            TNull => {
                self.lexer.next()?;
                E::ENull(ENull)
            }
            TStringLiteral => {
                let value = self.alloc.slice(self.lexer.string_literal()?);
                self.lexer.next()?;
                E::EString(self.alloc.new_box(EString { value, ..Default::default() }))
            }
            TNumericLiteral => {
                let value = self.lexer.number;
                self.lexer.next()?;
                E::ENumber(ENumber { value })
            }
            TMinus => {
                self.lexer.next()?;
                let value = self.lexer.number;
                self.lexer.expect(TNumericLiteral)?;
                E::ENumber(ENumber { value: -value })
            }
            TBigIntegerLiteral if self.options.is_for_define => {
                let value = self.alloc.str(&self.lexer.identifier.string);
                self.lexer.next()?;
                E::EBigInt(self.alloc.new_box(EBigInt { value }))
            }
            _ => return Err(self.lexer.unexpected()),
        };
        Ok(Expr { loc, data })
    }

    fn parse_property_key(&mut self, duplicates: &mut HashMap<Vec<u8>, Range>) -> LexResult<Property<'a>> {
        let key_string = self.alloc.slice(self.lexer.string_literal()?);
        let key_range = self.lexer.range();
        let key = Expr {
            loc: key_range.loc,
            data: E::EString(self.alloc.new_box(EString { value: key_string, ..Default::default() })),
        };
        self.lexer.expect(TStringLiteral)?;

        // Warn about duplicate keys
        if !self.suppress_warnings_about_weird_code {
            match duplicates.entry(helpers::utf16_to_string(key_string)) {
                Entry::Occupied(prev) => {
                    let quoted = strconv::quote(prev.key());
                    let note = self.tracker.msg_data(*prev.get(), format!("The original key {quoted} is here:"));
                    self.log.add_id_with_notes(
                        logger::MSG_ID_JS_DUPLICATE_OBJECT_KEY,
                        logger::Warning,
                        Some(&mut self.tracker),
                        key_range,
                        format!("Duplicate key {quoted} in object literal"),
                        vec![note],
                    );
                }
                Entry::Vacant(entry) => {
                    entry.insert(key_range);
                }
            }
        }

        self.lexer.expect(TColon)?;
        let mut property = Property { kind: PropertyField, loc: key_range.loc, key, ..Default::default() };

        // The key "__proto__" must not be a string literal in JavaScript because
        // that actually modifies the prototype of the object. This can be
        // avoided by using a computed property key instead of a string literal.
        if helpers::utf16_equals_string(key_string, "__proto__")
            && !self.options.unsupported_js_features.has(compat::OBJECT_EXTENSIONS)
        {
            property.flags |= js_ast::PROPERTY_IS_COMPUTED;
        }

        Ok(property)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct JSONOptions {
    pub unsupported_js_features: compat::JSFeature,
    pub flavor: JSONFlavor,
    pub error_suffix: String,
    pub is_for_define: bool,
}

impl Default for JSONOptions {
    fn default() -> Self {
        Self {
            unsupported_js_features: Default::default(),
            flavor: js_lexer::JSON,
            error_suffix: String::new(),
            is_for_define: false,
        }
    }
}

pub fn parse_json<'a>(alloc: Alloc<'a>, log: Log, source: &Source, mut options: JSONOptions) -> (Expr<'a>, bool) {
    // Note: Preserve the named Go result if the final EOF check fails. Some
    // callers (such as the Yarn PnP parser) use it even when ok is false.
    let mut result = Expr::default();
    let parse = || -> LexResult<()> {
        if options.error_suffix.is_empty() {
            options.error_suffix = " in JSON".into();
        }
        let mut p = JsonParser {
            alloc,
            tracker: logger::make_line_column_tracker(Some(source)),
            lexer: js_lexer::new_lexer_json(log.clone(), source, options.flavor, &options.error_suffix)?,
            log,
            options,
            suppress_warnings_about_weird_code: helpers::is_inside_node_modules(&source.key_path.text),
        };
        result = p.parse_expr()?;
        p.lexer.expect(TEndOfFile)
    };
    let ok = parse().is_ok();
    (result, ok)
}

pub fn is_valid_json(value: &Expr<'_>) -> bool {
    // Note: Traverse deeply nested trees without recursive calls, as above.
    let mut pending = Vec::new();
    let mut current = value;
    loop {
        match &current.data {
            E::ENull(_) | E::EBoolean(_) | E::EString(_) | E::ENumber(_) => {}
            E::EArray(e) => pending.extend(e.items.iter().rev()),
            E::EObject(e) => {
                for property in e.properties.iter().rev() {
                    if property.kind != PropertyField
                        || property.flags.has(js_ast::PROPERTY_IS_COMPUTED)
                        || !matches!(property.key.data, E::EString(_))
                    {
                        return false;
                    }
                    let Some(item) = property.value_or_nil.as_ref() else { return false };
                    pending.push(item);
                }
            }
            _ => return false,
        }
        let Some(next) = pending.pop() else { return true };
        current = next;
    }
}
