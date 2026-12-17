//! The state scripts in golden.rs compare behavior with Go. These tests also
//! check Rust-specific storage and fields supplied by the parser itself.

use config::TSOptions;
use esbuild_js_lexer::{new_lexer, Snapshot};
use logger::{Loc, Range};

#[test]
fn moves_buffers_instead_of_copying_them() {
    fn assert_copy<T: Copy>() {}
    assert_copy::<Snapshot>();
    assert_eq!(size_of::<Snapshot>(), size_of::<usize>());

    let contents = format!("{}\\u0061 '{}' other 'next'", "/* x */".repeat(1024), "abc".repeat(1024));
    let source = test_util::source_for_test(&contents);
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let mut lexer = new_lexer(log, &source, TSOptions::default()).unwrap();
    let comments = lexer.all_comments.as_ptr();
    let escaped = lexer.identifier.string.as_ptr();
    let outer = lexer.snapshot();
    lexer.next().unwrap();
    let decoded = lexer.string_literal().unwrap().as_ptr();
    let inner = lexer.snapshot();
    lexer.next().unwrap();
    lexer.next().unwrap();
    lexer.restore(inner);
    assert_eq!(lexer.string_literal().unwrap().as_ptr(), decoded);
    lexer.restore(outer);
    assert_eq!(lexer.identifier.string.as_ptr(), escaped);
    assert_eq!(lexer.all_comments.as_ptr(), comments);
}

#[test]
fn restores_parser_supplied_state() {
    let source = test_util::source_for_test("foo bar");
    let log = logger::new_defer_log(logger::DeferLogAll, None);
    let mut lexer = new_lexer(log, &source, TSOptions::default()).unwrap();
    lexer.could_be_bad_arrow_in_tsx = 2;
    lexer.bad_arrow_in_tsx_range = Range { loc: Loc { start: 1 }, len: 2 };
    lexer.bad_arrow_in_tsx_suggestion = "<foo,>".into();
    lexer.await_keyword_loc = Loc { start: 2 };
    lexer.fn_or_arrow_start_loc = Loc { start: 1 };
    lexer.prev_token_was_await_keyword = true;
    let old = lexer.snapshot();
    lexer.next().unwrap();
    lexer.could_be_bad_arrow_in_tsx = 1;
    lexer.bad_arrow_in_tsx_range = lexer.range();
    lexer.bad_arrow_in_tsx_suggestion = "<bar,>".into();
    lexer.await_keyword_loc = lexer.loc();
    lexer.fn_or_arrow_start_loc = lexer.loc();
    lexer.restore(old);
    assert_eq!(lexer.could_be_bad_arrow_in_tsx, 2);
    assert_eq!(lexer.bad_arrow_in_tsx_range, Range { loc: Loc { start: 1 }, len: 2 });
    assert_eq!(lexer.bad_arrow_in_tsx_suggestion, "<foo,>");
    assert_eq!(lexer.await_keyword_loc.start, 2);
    assert_eq!(lexer.fn_or_arrow_start_loc.start, 1);
    assert!(lexer.prev_token_was_await_keyword);
}
