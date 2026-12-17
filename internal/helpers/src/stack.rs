use std::backtrace::Backtrace;

/// The Go version reformats the output of "debug.Stack()" to be more compact.
/// A Rust backtrace has a different shape, so this can't produce the same
/// text. It's only used to describe an internal error (a panic) to the user.
pub fn pretty_printed_stack() -> String {
    let stack = Backtrace::force_capture().to_string();
    let mut sb = String::new();

    for line in stack.lines() {
        let line = line.trim();

        // Lines starting with "at " are source locations
        if let Some(location) = line.strip_prefix("at ") {
            sb.push_str(" (");
            sb.push_str(location);
            sb.push(')');
            continue;
        }

        // Other lines are function calls, prefixed by the frame number
        if !sb.is_empty() {
            sb.push('\n');
        }
        match line.split_once(": ") {
            Some((_, function)) => sb.push_str(function),
            None => sb.push_str(line),
        }
    }

    sb
}
