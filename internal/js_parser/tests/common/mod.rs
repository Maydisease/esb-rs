use js_ast::{Expr, E};
use std::fmt::Write;

pub fn utf16(b: &mut String, text: &[u16]) {
    for (i, c) in text.iter().enumerate() {
        if i > 0 {
            b.push('.');
        }
        write!(b, "{c:x}").unwrap();
    }
}

// See oracleExpr in tools/oracle/js_parser/oracle_test.go.
pub fn expr_text(b: &mut String, expr: &Expr<'_>) {
    write!(b, "{}:", expr.loc.start).unwrap();
    match &expr.data {
        E::EMissing(_) => b.push_str("missing"),
        E::ENull(_) => b.push_str("null"),
        E::EBoolean(e) => write!(b, "bool({})", e.value).unwrap(),
        E::ENumber(e) => write!(b, "num({:016x})", e.value.to_bits()).unwrap(),
        E::EBigInt(e) => write!(b, "big({})", e.value).unwrap(),
        E::EString(e) => {
            b.push_str("str(");
            utf16(b, e.value);
            b.push(')');
        }
        E::EArray(e) => {
            write!(b, "array({},{}", e.close_bracket_loc.start, e.is_single_line).unwrap();
            for item in e.items.iter() {
                b.push(',');
                expr_text(b, item);
            }
            b.push(')');
        }
        E::EObject(e) => {
            write!(b, "object({},{}", e.close_brace_loc.start, e.is_single_line).unwrap();
            for p in e.properties.iter() {
                write!(b, ",{}:prop({},{},", p.loc.start, p.kind as u8, p.flags.0).unwrap();
                expr_text(b, &p.key);
                b.push(',');
                expr_text(b, p.value_or_nil.as_ref().unwrap());
                b.push(')');
            }
            b.push(')');
        }
        _ => panic!("unexpected JSON expression {expr:?}"),
    }
}

#[allow(dead_code)]
pub fn messages(msgs: &[logger::Msg]) -> String {
    msgs.iter().map(|msg| msg.string(&logger::OutputOptions::default(), logger::TerminalInfo::default())).collect()
}
