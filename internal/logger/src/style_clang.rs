//! Port of esbuild's "internal/logger/style_clang.go".

use crate::style::format_line_span;
use crate::{
    msg_id_to_string, Colors, Msg, MsgData, MsgID, MsgKind, OutputOptions, TerminalInfo, DEFAULT_TERMINAL_WIDTH,
    MSG_ID_NONE, TERMINAL_COLORS,
};

/// This log style is intended to help integrate esbuild with tools that expect
/// clang's output style. More information:
///
/// - https://clang.llvm.org/docs/UsersManual.html#formatting-of-diagnostics
/// - https://clang.llvm.org/diagnostics.html
pub(crate) fn msg_to_string_clang(msg: &Msg, options: &OutputOptions, terminal_info: TerminalInfo) -> Vec<u8> {
    let mut text = Vec::new();
    write_msg_data_clang(&mut text, msg.id, &msg.data, options, terminal_info, msg.kind);
    for note in &msg.notes {
        if note.location.is_some() {
            write_msg_data_clang(&mut text, MSG_ID_NONE, note, options, terminal_info, MsgKind::Note);
        }
    }
    text
}

fn write_msg_data_clang(
    text: &mut Vec<u8>,
    id: MsgID,
    data: &MsgData,
    options: &OutputOptions,
    terminal_info: TerminalInfo,
    kind: MsgKind,
) {
    let colors = if terminal_info.use_color_escapes { TERMINAL_COLORS } else { Colors::default() };
    text.extend_from_slice(colors.bold.as_bytes());

    if let Some(loc) = &data.location {
        text.extend_from_slice(loc.file.select(options.path_style).as_bytes());

        // Note: Need to adjust the column from 0-based to 1-based
        if loc.line > 0 {
            text.extend_from_slice(format!(":{}:{}", loc.line, loc.column + 1).as_bytes());
        }
        text.extend_from_slice(b": ");
    }

    let (kind_color, kind_text) = match kind {
        MsgKind::Error => (colors.red, "error"),
        MsgKind::Note => (colors.dim, "note"),
        _ => (colors.magenta, "warning"),
    };

    let mut msg_id = msg_id_to_string(id).to_string();
    if !msg_id.is_empty() {
        msg_id = format!(" [{msg_id}]");
    }

    text.extend_from_slice(
        format!(
            "{}{}:{} {}{}{}{}\n",
            kind_color, kind_text, colors.reset, colors.bold, data.text, msg_id, colors.reset
        )
        .as_bytes(),
    );

    if let Some(loc) = &data.location {
        if loc.line > 0 {
            let mut width_limit = terminal_info.width;
            if width_limit < 1 {
                width_limit = DEFAULT_TERMINAL_WIDTH;
            }

            let span = format_line_span(&loc.line_text, loc.line, loc.column, loc.length, width_limit);
            text.extend_from_slice(colors.dim.as_bytes());
            text.extend_from_slice(&span.first_line_before);
            text.extend_from_slice(colors.green.as_bytes());
            text.extend_from_slice(&span.first_line_marked);
            text.extend_from_slice(colors.dim.as_bytes());
            text.extend_from_slice(&span.first_line_after);
            text.push(b'\n');
            text.extend_from_slice(span.indent.as_bytes());
            text.extend_from_slice(colors.green.as_bytes());
            text.extend_from_slice(span.marker.as_bytes());
            text.extend_from_slice(colors.reset.as_bytes());
            text.push(b'\n');

            if !loc.suggestion.is_empty() {
                text.extend_from_slice(
                    format!("{}{}{}{}\n", colors.green, span.indent, loc.suggestion, colors.reset).as_bytes(),
                );
            }
        }
    }
}
