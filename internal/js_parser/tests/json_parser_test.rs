//! Port of esbuild's "internal/js_parser/json_parser_test.go".
//!
//! Note: The Go tests print a JavaScript statement containing the expression.
//! Until js_printer is ported, compare the actual tree including its locations.

mod common;

use esbuild_js_parser::{is_valid_json, parse_json, JSONOptions};

#[track_caller]
fn expect_json(input: &str, expected: &str, warning: &str) {
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let arena = arena::Arena::new();
    let (expr, ok) = parse_json(arena.alloc(), log.clone(), &test_util::source_for_test(input), JSONOptions::default());
    assert_eq!(common::messages(&log.done()), warning, "{input:?}");
    assert!(ok, "{input:?}");
    let mut actual = String::new();
    common::expr_text(&mut actual, &expr);
    assert_eq!(actual, expected, "{input:?}");
}

#[track_caller]
fn expect_parse_error_json(input: &str, expected: &str) {
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let arena = arena::Arena::new();
    let _ = parse_json(arena.alloc(), log.clone(), &test_util::source_for_test(input), JSONOptions::default());
    assert_eq!(common::messages(&log.done()), expected, "{input:?}");
}

#[test]
fn test_json_atom() {
    expect_json("false", "0:bool(false)", "");
    expect_json("true", "0:bool(true)", "");
    expect_json("null", "0:null", "");
    expect_parse_error_json("undefined", "<stdin>: ERROR: Unexpected \"undefined\" in JSON\n");
}

#[test]
fn test_json_string() {
    expect_json("\"x\"", "0:str(78)", "");
    expect_parse_error_json("'x'", "<stdin>: ERROR: JSON strings must use double quotes\n");
    expect_parse_error_json("`x`", "<stdin>: ERROR: Unexpected \"`x`\" in JSON\n");

    // Newlines
    expect_json("\"\u{2028}\"", "0:str(2028)", "");
    expect_json("\"\u{2029}\"", "0:str(2029)", "");
    expect_parse_error_json("\"\r\"", "<stdin>: ERROR: Unterminated string literal\n");
    expect_parse_error_json("\"\n\"", "<stdin>: ERROR: Unterminated string literal\n");

    // Control characters
    for c in 0..0x20u8 {
        if c != b'\r' && c != b'\n' {
            expect_parse_error_json(
                &format!("\"{}\"", c as char),
                &format!("<stdin>: ERROR: Syntax error \"\\x{c:02X}\"\n"),
            );
        }
    }

    // Valid escapes
    expect_json("\"\\\"\"", "0:str(22)", "");
    expect_json("\"\\\\\"", "0:str(5c)", "");
    expect_json("\"\\/\"", "0:str(2f)", "");
    expect_json("\"\\b\"", "0:str(8)", "");
    expect_json("\"\\f\"", "0:str(c)", "");
    expect_json("\"\\n\"", "0:str(a)", "");
    expect_json("\"\\r\"", "0:str(d)", "");
    expect_json("\"\\t\"", "0:str(9)", "");
    expect_json("\"\\u0000\"", "0:str(0)", "");
    expect_json("\"\\u0078\"", "0:str(78)", "");
    expect_json("\"\\u1234\"", "0:str(1234)", "");
    expect_json("\"\\uD800\"", "0:str(d800)", "");
    expect_json("\"\\uDC00\"", "0:str(dc00)", "");

    // Invalid escapes
    expect_parse_error_json("\"\\", "<stdin>: ERROR: Unterminated string literal\n");
    expect_parse_error_json("\"\\0\"", "<stdin>: ERROR: Syntax error \"0\"\n");
    expect_parse_error_json("\"\\1\"", "<stdin>: ERROR: Syntax error \"1\"\n");
    expect_parse_error_json("\"\\'\"", "<stdin>: ERROR: Syntax error \"'\"\n");
    expect_parse_error_json("\"\\a\"", "<stdin>: ERROR: Syntax error \"a\"\n");
    expect_parse_error_json("\"\\v\"", "<stdin>: ERROR: Syntax error \"v\"\n");
    expect_parse_error_json("\"\\\n\"", "<stdin>: ERROR: Syntax error \"\\x0A\"\n");
    expect_parse_error_json("\"\\x78\"", "<stdin>: ERROR: Syntax error \"x\"\n");
    expect_parse_error_json("\"\\u{1234}\"", "<stdin>: ERROR: Syntax error \"{\"\n");
    expect_parse_error_json("\"\\uG\"", "<stdin>: ERROR: Syntax error \"G\"\n");
    expect_parse_error_json("\"\\uDG\"", "<stdin>: ERROR: Syntax error \"G\"\n");
    expect_parse_error_json("\"\\uDEG\"", "<stdin>: ERROR: Syntax error \"G\"\n");
    expect_parse_error_json("\"\\uDEFG\"", "<stdin>: ERROR: Syntax error \"G\"\n");
    expect_parse_error_json("\"\\u\"", "<stdin>: ERROR: Syntax error '\"'\n");
    expect_parse_error_json("\"\\uD\"", "<stdin>: ERROR: Syntax error '\"'\n");
    expect_parse_error_json("\"\\uDE\"", "<stdin>: ERROR: Syntax error '\"'\n");
    expect_parse_error_json("\"\\uDEF\"", "<stdin>: ERROR: Syntax error '\"'\n");
}

#[test]
fn test_json_number() {
    expect_json("0", "0:num(0000000000000000)", "");
    expect_json("-0", "0:num(8000000000000000)", "");
    expect_json("123", "0:num(405ec00000000000)", "");
    expect_json("123.456", "0:num(405edd2f1a9fbe77)", "");
    expect_json("123e20", "0:num(4484d64651fe74c6)", "");
    expect_json("123e-20", "0:num(3c36b082c2148b8e)", "");
    expect_parse_error_json("123.", "<stdin>: ERROR: Unexpected \"123.\" in JSON\n");
    expect_parse_error_json("-123.", "<stdin>: ERROR: Unexpected \"123.\" in JSON\n");
    expect_parse_error_json(".123", "<stdin>: ERROR: Unexpected \".123\" in JSON\n");
    expect_parse_error_json("-.123", "<stdin>: ERROR: Unexpected \".123\" in JSON\n");
    expect_parse_error_json("NaN", "<stdin>: ERROR: Unexpected \"NaN\" in JSON\n");
    expect_parse_error_json("Infinity", "<stdin>: ERROR: Unexpected \"Infinity\" in JSON\n");
    expect_parse_error_json("-Infinity", "<stdin>: ERROR: Unexpected \"-\" in JSON\n");
    expect_parse_error_json("+1", "<stdin>: ERROR: Unexpected \"+\" in JSON\n");
    expect_parse_error_json("- 1", "<stdin>: ERROR: Unexpected \"-\" in JSON\n");
    expect_parse_error_json("01", "<stdin>: ERROR: Unexpected \"01\" in JSON\n");
    expect_parse_error_json("0b1", "<stdin>: ERROR: Unexpected \"0b1\" in JSON\n");
    expect_parse_error_json("0o1", "<stdin>: ERROR: Unexpected \"0o1\" in JSON\n");
    expect_parse_error_json("0x1", "<stdin>: ERROR: Unexpected \"0x1\" in JSON\n");
    expect_parse_error_json("0n", "<stdin>: ERROR: Unexpected \"0n\" in JSON\n");
    expect_parse_error_json("-01", "<stdin>: ERROR: Unexpected \"01\" in JSON\n");
    expect_parse_error_json("-0b1", "<stdin>: ERROR: Unexpected \"0b1\" in JSON\n");
    expect_parse_error_json("-0o1", "<stdin>: ERROR: Unexpected \"0o1\" in JSON\n");
    expect_parse_error_json("-0x1", "<stdin>: ERROR: Unexpected \"0x1\" in JSON\n");
    expect_parse_error_json("-0n", "<stdin>: ERROR: Expected number in JSON but found \"0n\"\n");
    expect_parse_error_json("1_2", "<stdin>: ERROR: Unexpected \"1_2\" in JSON\n");
    expect_parse_error_json("1.e2", "<stdin>: ERROR: Unexpected \"1.e2\" in JSON\n");
}

#[test]
fn test_json_object() {
    expect_json("{\"x\":0}", "0:object(6,true,1:prop(0,0,1:str(78),5:num(0000000000000000)))", "");
    expect_json("{\"x\":0,\"y\":1}","0:object(12,true,1:prop(0,0,1:str(78),5:num(0000000000000000)),7:prop(0,0,7:str(79),11:num(3ff0000000000000)))","");
    expect_json("{\"x\":0,\"x\":1}","0:object(12,true,1:prop(0,0,1:str(78),5:num(0000000000000000)),7:prop(0,0,7:str(78),11:num(3ff0000000000000)))","<stdin>: WARNING: Duplicate key \"x\" in object literal\n<stdin>: NOTE: The original key \"x\" is here:\n");
    expect_parse_error_json("{\"x\":0,}", "<stdin>: ERROR: JSON does not support trailing commas\n");
    expect_parse_error_json("{x:0}", "<stdin>: ERROR: Expected string in JSON but found \"x\"\n");
    expect_parse_error_json("{1:0}", "<stdin>: ERROR: Expected string in JSON but found \"1\"\n");
    expect_parse_error_json("{[\"x\"]:0}", "<stdin>: ERROR: Expected string in JSON but found \"[\"\n");
}

#[test]
fn test_json_array() {
    expect_json("[]", "0:array(1,true)", "");
    expect_json("[1]", "0:array(2,true,1:num(3ff0000000000000))", "");
    expect_json("[1,2]", "0:array(4,true,1:num(3ff0000000000000),3:num(4000000000000000))", "");
    expect_parse_error_json("[,]", "<stdin>: ERROR: Unexpected \",\" in JSON\n");
    expect_parse_error_json("[,1]", "<stdin>: ERROR: Unexpected \",\" in JSON\n");
    expect_parse_error_json("[1,]", "<stdin>: ERROR: JSON does not support trailing commas\n");
    expect_parse_error_json("[1,,2]", "<stdin>: ERROR: Unexpected \",\" in JSON\n");
}

#[test]
fn test_json_invalid() {
    expect_parse_error_json("({\"x\":0})", "<stdin>: ERROR: Unexpected \"(\" in JSON\n");
    expect_parse_error_json("{\"x\":(0)}", "<stdin>: ERROR: Unexpected \"(\" in JSON\n");
    expect_parse_error_json("#!/usr/bin/env node\n{}", "<stdin>: ERROR: Unexpected \"#!/usr/bin/env node\" in JSON\n");
    expect_parse_error_json("{\"x\":0}{\"y\":1}", "<stdin>: ERROR: Expected end of file in JSON but found \"{\"\n");
}

#[test]
fn test_json_comments() {
    expect_parse_error_json("/*comment*/{}", "<stdin>: ERROR: JSON does not support comments\n");
    expect_parse_error_json("//comment\n{}", "<stdin>: ERROR: JSON does not support comments\n");
    expect_parse_error_json("{/*comment*/}", "<stdin>: ERROR: JSON does not support comments\n");
    expect_parse_error_json("{//comment\n}", "<stdin>: ERROR: JSON does not support comments\n");
    expect_parse_error_json("{}/*comment*/", "<stdin>: ERROR: JSON does not support comments\n");
    expect_parse_error_json("{}//comment\n", "<stdin>: ERROR: JSON does not support comments\n");
}

#[test]
fn is_valid_json_rejects_non_json_properties() {
    use js_ast::{PropertyField, PropertyGetter, E};
    let arena = arena::Arena::new();
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let (mut expr, ok) =
        parse_json(arena.alloc(), log, &test_util::source_for_test(r#"{"x":1}"#), JSONOptions::default());
    assert!(ok && is_valid_json(&expr));
    let E::EObject(e) = &mut expr.data else { panic!() };
    e.properties[0].kind = PropertyGetter;
    assert!(!is_valid_json(&expr));
    let E::EObject(e) = &mut expr.data else { panic!() };
    e.properties[0].kind = PropertyField;
    let key = e.properties[0].key.take();
    assert!(!is_valid_json(&expr));
    let E::EObject(e) = &mut expr.data else { panic!() };
    e.properties[0].key = key;
    e.properties[0].value_or_nil = None;
    assert!(!is_valid_json(&expr));
}

#[test]
fn deeply_nested_arrays_and_objects() {
    use js_ast::E;
    let depth = 10_000;
    let arena = arena::Arena::new();
    let log = logger::new_defer_log(logger::DeferLogNoVerboseOrDebug, None);
    let text = format!("{}true{}", r#"[{"x":"#.repeat(depth), "}]".repeat(depth));
    let source = test_util::source_for_test(&text);
    let (mut expr, ok) = parse_json(arena.alloc(), log.clone(), &source, JSONOptions::default());
    assert!(ok && is_valid_json(&expr));
    assert!(log.done().is_empty());
    // Note: Dismantle the owned tree as we go so this tests the parser's
    // stack use independently of the AST's recursive heap destructor.
    for _ in 0..depth {
        let E::EArray(mut array) = expr.data else { panic!() };
        let E::EObject(mut object) = array.items.pop().unwrap().data else { panic!() };
        expr = object.properties.pop().unwrap().value_or_nil.unwrap();
    }
    assert!(matches!(expr.data, E::EBoolean(ref b) if b.value));

    let incomplete = test_util::source_for_test(&"[".repeat(depth));
    let (_, ok) = parse_json(arena.alloc(), log.clone(), &incomplete, JSONOptions::default());
    assert!(!ok);
    assert_eq!(common::messages(&log.done()), "<stdin>: ERROR: Unexpected end of file in JSON\n");
}
