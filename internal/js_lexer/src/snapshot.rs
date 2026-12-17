//! Note: Go backtracks by copying the lexer. Copying the Rust lexer would
//! clone every comment in the file so far, as well as the last UTF-16 string.
//! Keep a reusable stack of positions in the lexer instead.

use super::{CommentBefore, Lexer, Loc, MaybeSubstring, Range, Span, T};

/// A position saved by `Lexer::snapshot`. Only valid on the originating lexer
/// until this position or an enclosing one is restored or committed.
#[derive(Clone, Copy, Debug)]
#[must_use = "restore or commit this position after the speculative scan"]
pub struct Snapshot(usize);

// Keep the list of scalar fields in one place so that the two directions
// can't get out of sync. The source and options are constant for the life of
// the lexer, and the line/column tracker is just a cache.
macro_rules! position {
    ($($name:ident: $ty:ty,)*) => {
        #[derive(Clone, Copy, Default)]
        struct Position<'a> {
            $($name: $ty,)*
        }

        impl<'a> Position<'a> {
            fn save(lexer: &Lexer<'a>) -> Self {
                Self { $($name: lexer.$name,)* }
            }

            fn restore(self, lexer: &mut Lexer<'a>) {
                $(lexer.$name = self.$name;)*
            }
        }
    };
}

position! {
    encoded_string_literal_text: &'a [u8],
    encoded_string_literal_start: usize,
    number: f64,
    current: usize,
    start: usize,
    end: usize,
    approximate_newline_count: usize,
    could_be_bad_arrow_in_tsx: isize,
    bad_arrow_in_tsx_range: Range,
    legacy_octal_loc: Loc,
    await_keyword_loc: Loc,
    fn_or_arrow_start_loc: Loc,
    previous_backslash_quote_in_jsx: Range,
    legacy_html_comment_range: Range,
    code_point: Option<char>,
    prev_error_loc: Loc,
    token: T,
    has_newline_before: bool,
    has_comment_before: CommentBefore,
    is_legacy_octal_literal: bool,
    prev_token_was_await_keyword: bool,
    rescan_close_brace_as_template_token: bool,
    is_log_disabled: bool,
}

#[derive(Clone, Default)]
struct Frame<'a> {
    position: Position<'a>,
    all_comments_len: usize,
    comments: [Vec<Range>; 2],
    comment_capacity: [usize; 2],
    pragmas: [Range; 5],
    bad_arrow_in_tsx_suggestion: String,

    // The previous value is moved here only when it would be overwritten.
    // None means it hasn't changed. Some(None) is an undecoded literal.
    identifier: Option<MaybeSubstring<'a>>,
    decoded: Option<Option<Vec<u16>>>,
}

#[derive(Clone, Default)]
pub(super) struct Backtracking<'a> {
    frames: Vec<Frame<'a>>,
    depth: usize,
    comment_capacity: [usize; 2],
}

impl<'a> Lexer<'a> {
    /// Save the current state without copying the source, the comment history,
    /// or the text of the current identifier or string literal.
    pub fn snapshot(&mut self) -> Snapshot {
        let position = Position::save(self);
        let stack = &mut self.backtracking;
        let depth = stack.depth;
        if depth == stack.frames.len() {
            stack.frames.push(Frame::default());
        }
        stack.depth += 1;
        let frame = &mut stack.frames[depth];
        frame.position = position;
        frame.all_comments_len = self.all_comments.len();
        frame.comments[0].clone_from(&self.comments_before_token);
        frame.comments[1].clone_from(&self.legal_comments_before_token);
        frame.comment_capacity = stack.comment_capacity;
        frame.pragmas = [
            self.jsx_factory_pragma_comment.range,
            self.jsx_fragment_pragma_comment.range,
            self.jsx_runtime_pragma_comment.range,
            self.jsx_import_source_pragma_comment.range,
            self.source_mapping_url.range,
        ];
        frame.bad_arrow_in_tsx_suggestion.clone_from(&self.bad_arrow_in_tsx_suggestion);
        Snapshot(depth)
    }

    /// Undo a speculative scan, including any nested scans still in progress.
    pub fn restore(&mut self, Snapshot(depth): Snapshot) {
        let stack = &mut self.backtracking;
        for frame in stack.frames[depth..stack.depth].iter_mut().rev() {
            if let Some(saved) = frame.identifier.take() {
                self.identifier = saved;
            }
            if let Some(saved) = frame.decoded.take() {
                self.decoded_string_literal_or_nil = saved;
            }
        }
        stack.depth = depth;
        let frame = &mut stack.frames[depth];
        self.all_comments.truncate(frame.all_comments_len);
        self.comments_before_token.clone_from(&frame.comments[0]);
        self.legal_comments_before_token.clone_from(&frame.comments[1]);
        stack.comment_capacity = frame.comment_capacity;
        let spans = [
            &mut self.jsx_factory_pragma_comment,
            &mut self.jsx_fragment_pragma_comment,
            &mut self.jsx_runtime_pragma_comment,
            &mut self.jsx_import_source_pragma_comment,
            &mut self.source_mapping_url,
        ];
        for (span, range) in spans.into_iter().zip(frame.pragmas) {
            // Pragma arguments are slices of the source, see scan_for_pragma_arg.
            if span.range != range {
                let text = &self.contents[range.loc.start as usize..range.end() as usize];
                *span = Span { range, text: String::from_utf8_lossy(text).into_owned() };
            }
        }
        self.bad_arrow_in_tsx_suggestion.clone_from(&frame.bad_arrow_in_tsx_suggestion);
        let position = frame.position;
        position.restore(self);
    }

    /// Keep a successful scan. Restore the old log flag because this scan may
    /// itself have been inside another speculative scan with logging disabled.
    pub fn commit(&mut self, Snapshot(depth): Snapshot) {
        let stack = &mut self.backtracking;
        self.is_log_disabled = stack.frames[depth].position.is_log_disabled;
        let (parents, nested) = stack.frames[..stack.depth].split_at_mut(depth);
        for frame in nested {
            let identifier = frame.identifier.take();
            let decoded = frame.decoded.take();
            // The enclosing scan must still be able to undo these changes.
            if let Some(parent) = parents.last_mut() {
                if parent.identifier.is_none() {
                    parent.identifier = identifier;
                }
                if parent.decoded.is_none() {
                    parent.decoded = decoded;
                }
            }
        }
        stack.depth = depth;
    }

    #[inline]
    pub(super) fn set_identifier(&mut self, value: MaybeSubstring<'a>) {
        let stack = &mut self.backtracking;
        if stack.depth != 0 {
            let frame = &mut stack.frames[stack.depth - 1];
            if frame.identifier.is_none() {
                frame.identifier = Some(std::mem::take(&mut self.identifier));
            }
        }
        self.identifier = value;
    }

    #[inline]
    pub(super) fn set_decoded(&mut self, value: Option<Vec<u16>>) {
        let stack = &mut self.backtracking;
        if stack.depth != 0 {
            let frame = &mut stack.frames[stack.depth - 1];
            if frame.decoded.is_none() {
                frame.decoded = Some(self.decoded_string_literal_or_nil.take());
            }
        }
        self.decoded_string_literal_or_nil = value;
    }

    pub(super) fn push_comment(&mut self, legal: bool) {
        let range = self.range();
        let comments = if legal { &mut self.legal_comments_before_token } else { &mut self.comments_before_token };
        let index = comments.len();
        comments.push(range);

        // Go clears these two slices with [:0]. A saved copy still points to
        // the same backing array, so it sees overwrites up to the first grow.
        // After a grow, earlier copies keep pointing to the old array.
        let stack = &mut self.backtracking;
        let which = legal as usize;
        let capacity = &mut stack.comment_capacity[which];
        if index == *capacity {
            *capacity = next_comment_capacity(index);
        } else {
            for frame in &mut stack.frames[..stack.depth] {
                if frame.comment_capacity[which] == *capacity {
                    if let Some(old) = frame.comments[which].get_mut(index) {
                        *old = range;
                    }
                }
            }
        }
    }
}

// Note: The observable aliasing above depends on the capacity of Go's
// []logger.Range (8 bytes per element). These are the capacities through
// the last small allocation in Go 1.26. Larger allocations use 8 KiB pages.
// See runtime.nextslicecap and runtime.roundupsize.
fn next_comment_capacity(old: usize) -> usize {
    match old {
        0 => 1,
        1 | 2 | 4 | 8 | 16 | 32 | 64 | 128 | 256 => old * 2,
        512 => 848,
        848 => 1280,
        1280 => 1792,
        1792 => 2560,
        2560 => 3408,
        _ => (old + ((old + 3 * 256) >> 2)).next_multiple_of(1024),
    }
}
