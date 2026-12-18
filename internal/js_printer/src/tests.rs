//! Private helper tests from tools/oracle/js_printer/private_test.go.
use super::*;

const LEVELS: &[L] = &[
    LLowest,
    LComma,
    LSpread,
    LYield,
    LAssign,
    LConditional,
    LNullishCoalescing,
    LLogicalOr,
    LLogicalAnd,
    LBitwiseOr,
    LBitwiseXor,
    LBitwiseAnd,
    LEquals,
    LCompare,
    LShift,
    LAdd,
    LMultiply,
    LExponentiation,
    LPrefix,
    LPostfix,
    LNew,
    LCall,
    LMember,
];

#[test]
fn private_helpers() {
    let data = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/js_printer.tsv")).unwrap();
    let arena = Arena::new();
    let mut tree = None;
    let mut counts = [0; 3];
    for (index, line) in data.lines().enumerate() {
        if !line.starts_with("H\t") || line.starts_with("H\ti\t") {
            continue;
        }
        let fields: Vec<_> = line.split('\t').collect();
        let expr = fields[1] == "e";
        if expr && !fields[5].is_empty() {
            // Only the fixed helper fixture (no escapes in names or strings).
            tree = Some(js_ast_text::load(&fields[5].replace("\\n", "\n"), arena.alloc()));
        }
        let tree = tree.as_ref().unwrap();
        let mask = fields[2].parse::<usize>().unwrap();
        let mut symbols = ast::new_symbol_map(1);
        symbols.symbols_for_source[0] = tree.symbols.clone();
        let renamer = renamer::new_no_op_renamer(&symbols);
        let scratch = Arena::new();
        let names = HashMap::default();
        let mut p = Printer::new(
            scratch.alloc(),
            tree,
            &symbols,
            &renamer,
            Options::default(),
            make_helper_context(&|_| false),
            &names,
        );
        if fields[1] == "b" {
            counts[2] += 1;
            let i = mask;
            p.print(&b"x<!"[3 - i..]);
            p.prev_op = UnOpNot;
            p.prev_op_end = i as isize;
            p.print_space_before_operator(UnOpPreDec);
            let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
            assert_eq!(hex(&p.js), fields[3]);
            p.js.clear();
            p.print(&b"x//"[3 - i..]);
            p.print_expr(
                &Expr { data: E::ERegExp(p.alloc.new_box(ERegExp { value: b"/x/" })), ..Default::default() },
                LLowest,
                Default::default(),
            );
            assert_eq!(hex(&p.js), fields[4]);
            assert_eq!(numbers::small_int_to_bytes(&mut p.int_to_bytes_buffer, i as isize - 1), fields[5].as_bytes());
            continue;
        }
        if expr {
            counts[0] += 1;
            p.options.minify_syntax = mask & 1 != 0;
            p.options.minify_whitespace = mask & 2 != 0;
            p.options.unsupported_features = compat::BIGINT;
            p.with_nesting = mask >> 2;
            let level = LEVELS[fields[3].parse::<usize>().unwrap()];
            for stmt in &tree.parts[0].stmts {
                let S::SExpr(s) = &stmt.data else { panic!("expected SExpr") };
                p.print_expr(&s.value, level, Default::default());
                p.print(";");
            }
        } else {
            counts[1] += 1;
            p.options.ascii_only = mask & 1 != 0;
            p.options.minify_syntax = mask & 2 != 0;
            let data = u32::from_str_radix(fields[3], 16).unwrap();
            let units = [(data >> 16) as u16, data as u16];
            p.print_identifier_utf16(&units);
            p.print("|");
            p.print_quoted_utf16(&units, PRINT_QUOTED_ALLOW_BACKTICK);
            p.print("|");
            p.print_unquoted_utf16(&units, b'`', Default::default());
        }
        let hash = p.js.iter().fold(0xcbf29ce484222325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100000001b3));
        assert_eq!(
            hash,
            u64::from_str_radix(fields[4], 16).unwrap(),
            "tools/oracle/js_printer/transcript.sh {}\nJS={:?}",
            index + 1,
            String::from_utf8_lossy(&p.js)
        );
    }
    assert_eq!(counts, [8 * LEVELS.len(), 22 * 23 * 4, 4]);
}
