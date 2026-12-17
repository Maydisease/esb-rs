//! Checks the operators against the Go source code itself, which is simpler
//! than running it: the order of the operators and the contents of the table
//! are what matters, and both are plain lists in "js_ast.go".

use esbuild_js_ast::*;

const GO: &str = include_str!("../../../reference/esbuild/internal/js_ast/js_ast.go");

// The names in a Go "const ( ... )" block that starts with the given line
fn go_const_names(first_line: &str) -> Vec<&'static str> {
    let start = GO.find(first_line).unwrap_or_else(|| panic!("{first_line:?} not found"));
    let end = start + GO[start..].find("\n)\n").unwrap();
    GO[start..end]
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .map(|line| line.split_whitespace().next().unwrap())
        .collect()
}

#[test]
fn operators_match_the_go_source() {
    let ops = go_const_names("\tUnOpPos OpCode = iota");
    assert_eq!(ops.len(), OP_TABLE.len());
    assert_eq!(ops.len(), 53);

    // The entries of the table, in order
    let start = GO.find("var OpTable = []OpTableEntry{").unwrap();
    let end = start + GO[start..].find("\n}\n").unwrap();
    let entries: Vec<&str> = GO[start..end].lines().map(str::trim).filter(|line| line.starts_with('{')).collect();
    assert_eq!(entries.len(), ops.len());

    // The values of the operators are 0, 1, 2, and so on, so this means that
    // every index into the table is the value of an operator
    assert_eq!(BinOpLogicalAndAssign as usize, ops.len() - 1);

    for (index, (name, entry)) in ops.iter().zip(&entries).enumerate() {
        // Every operator has the same name and the same value as in Go
        // SAFETY: See the check above
        let op: OpCode = unsafe { std::mem::transmute(index as u8) };
        assert_eq!(format!("{op:?}"), *name);

        // And the same table entry, e.g. {"instanceof", LCompare, true},
        let actual = op.entry();
        let expected = format!("{{\"{}\", {:?}, {}}},", actual.text, actual.level, actual.is_keyword);
        assert!(entry.starts_with(&expected), "{name}: Go has {entry} and Rust has {expected}");
    }

    let levels = go_const_names("\tLLowest L = iota");
    assert_eq!(levels.len(), 23);
    assert_eq!(LMember as usize, levels.len() - 1);
    for (index, name) in levels.iter().enumerate() {
        // SAFETY: The values of the levels are 0, 1, 2, and so on up to the one checked above
        let level: L = unsafe { std::mem::transmute(index as u8) };
        assert_eq!(format!("{level:?}"), *name);
    }
}

#[test]
fn operator_classification() {
    assert!(UnOpTypeof.is_prefix() && UnOpPreInc.is_prefix());
    assert!(!UnOpPostDec.is_prefix() && !BinOpAdd.is_prefix());

    assert_eq!(UnOpPreDec.unary_assign_target(), AssignTargetUpdate);
    assert_eq!(UnOpPostInc.unary_assign_target(), AssignTargetUpdate);
    assert_eq!(UnOpDelete.unary_assign_target(), AssignTargetNone);

    assert!(BinOpAdd.is_left_associative() && BinOpBitwiseXor.is_left_associative());
    assert!(!BinOpPow.is_left_associative() && !BinOpComma.is_left_associative() && !BinOpAssign.is_left_associative());
    assert!(BinOpPow.is_right_associative() && BinOpAssign.is_right_associative());
    assert!(BinOpLogicalAndAssign.is_right_associative());
    assert!(!BinOpComma.is_right_associative() && !BinOpAdd.is_right_associative());

    assert_eq!(BinOpAssign.binary_assign_target(), AssignTargetReplace);
    assert_eq!(BinOpAddAssign.binary_assign_target(), AssignTargetUpdate);
    assert_eq!(BinOpLogicalAndAssign.binary_assign_target(), AssignTargetUpdate);
    assert_eq!(BinOpComma.binary_assign_target(), AssignTargetNone);

    for op in [BinOpLogicalOr, BinOpLogicalOrAssign, BinOpLogicalAnd, BinOpLogicalAndAssign] {
        assert!(op.is_short_circuit());
    }
    assert!(BinOpNullishCoalescing.is_short_circuit() && BinOpNullishCoalescingAssign.is_short_circuit());
    assert!(!BinOpBitwiseOr.is_short_circuit() && !BinOpAssign.is_short_circuit());

    assert_eq!(BinOpInstanceof.entry(), &OpTableEntry { text: "instanceof", level: LCompare, is_keyword: true });
    assert_eq!(UnOpPostInc.entry().level, LPostfix);
    assert_eq!(BinOpPow.entry().level, LExponentiation);
}
