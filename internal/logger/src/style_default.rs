//! Port of esbuild's "internal/logger/style_default.go".

use crate::style::{format_line_span, linkify_text, wrap_words_in_string};
use crate::{
    msg_id_to_string, Colors, Msg, MsgData, MsgID, MsgKind, OutputOptions, PathStyle, TerminalInfo,
    DEFAULT_TERMINAL_WIDTH, EXTRA_MARGIN_CHARS, MSG_ID_NONE, TERMINAL_COLORS,
};

pub(crate) fn msg_to_string_default(msg: &Msg, options: &OutputOptions, terminal_info: TerminalInfo) -> Vec<u8> {
    // Format the message
    let mut text = msg_string(
        options.include_source,
        options.path_style,
        terminal_info,
        msg.id,
        msg.kind,
        &msg.data,
        &msg.plugin_name,
    );

    // Format the notes
    let mut old_data: Option<&MsgData> = None;
    for (i, note) in msg.notes.iter().enumerate() {
        if options.include_source
            && (i == 0 || old_data.is_some_and(|old_data| old_data.text.contains('\n') || old_data.location.is_some()))
        {
            text.push(b'\n');
        }
        text.extend_from_slice(&msg_string(
            options.include_source,
            options.path_style,
            terminal_info,
            MSG_ID_NONE,
            MsgKind::Note,
            note,
            "",
        ));
        old_data = Some(note);
    }

    // Add extra spacing between messages if source code is present
    if options.include_source {
        text.push(b'\n');
    }
    text
}

fn margin_with_line_text(max_margin: usize, line: isize) -> String {
    let number = line.to_string();
    format!("      {}{} │ ", " ".repeat(max_margin - number.len()), number)
}

fn empty_margin_text(max_margin: usize, is_last: bool) -> String {
    let space = " ".repeat(max_margin);
    if is_last {
        return format!("      {space} ╵ ");
    }
    format!("      {space} │ ")
}

fn msg_string(
    include_source: bool,
    path_style: PathStyle,
    terminal_info: TerminalInfo,
    id: MsgID,
    kind: MsgKind,
    data: &MsgData,
    plugin_name: &str,
) -> Vec<u8> {
    if !include_source {
        if let Some(loc) = &data.location {
            return format!("{}: {}: {}\n", loc.file.select(path_style), kind.string(), data.text).into_bytes();
        }
        return format!("{}: {}\n", kind.string(), data.text).into_bytes();
    }

    let colors = if terminal_info.use_color_escapes { TERMINAL_COLORS } else { Colors::default() };

    let icon_color;
    let kind_color_brackets;
    let kind_color_text;

    let mut location: Vec<u8> = Vec::new();

    if let Some(loc) = &data.location {
        let max_margin = loc.line.to_string().len();
        let margin = margin_with_line_text(max_margin, loc.line);
        let mut width_limit = terminal_info.width;
        if width_limit < 1 {
            width_limit = DEFAULT_TERMINAL_WIDTH;
        }
        width_limit -= max_margin as isize + EXTRA_MARGIN_CHARS;

        let span = format_line_span(&loc.line_text, loc.line, loc.column, loc.length, width_limit);
        let path = loc.file.select(path_style);

        location.extend_from_slice(format!("\n    {}:{}:{}:\n", path, loc.line, loc.column).as_bytes());
        location.extend_from_slice(colors.dim.as_bytes());
        location.extend_from_slice(margin.as_bytes());
        location.extend_from_slice(&span.first_line_before);
        location.extend_from_slice(colors.green.as_bytes());
        location.extend_from_slice(&span.first_line_marked);
        location.extend_from_slice(colors.dim.as_bytes());
        location.extend_from_slice(&span.first_line_after);
        location.push(b'\n');

        if !loc.suggestion.is_empty() {
            location.extend_from_slice(
                format!(
                    "{}{}{}{}{}\n{}{}{}{}{}\n",
                    empty_margin_text(max_margin, false),
                    span.indent,
                    colors.green,
                    span.marker,
                    colors.dim,
                    empty_margin_text(max_margin, true),
                    span.indent,
                    colors.green,
                    loc.suggestion,
                    colors.reset,
                )
                .as_bytes(),
            );
        } else {
            location.extend_from_slice(
                format!(
                    "{}{}{}{}{}\n",
                    empty_margin_text(max_margin, true),
                    span.indent,
                    colors.green,
                    span.marker,
                    colors.reset,
                )
                .as_bytes(),
            );
        }
        location.extend_from_slice(&span.after_first_line);
    }

    match kind {
        MsgKind::Verbose => {
            icon_color = colors.cyan;
            kind_color_brackets = colors.cyan_bg_cyan;
            kind_color_text = colors.cyan_bg_black;
        }

        MsgKind::Debug => {
            icon_color = colors.green;
            kind_color_brackets = colors.green_bg_green;
            kind_color_text = colors.green_bg_white;
        }

        MsgKind::Info => {
            icon_color = colors.blue;
            kind_color_brackets = colors.blue_bg_blue;
            kind_color_text = colors.blue_bg_white;
        }

        MsgKind::Error => {
            icon_color = colors.red;
            kind_color_brackets = colors.red_bg_red;
            kind_color_text = colors.red_bg_white;
        }

        MsgKind::Warning => {
            icon_color = colors.yellow;
            kind_color_brackets = colors.yellow_bg_yellow;
            kind_color_text = colors.yellow_bg_black;
        }

        MsgKind::Note => {
            let mut sb: Vec<u8> = Vec::new();

            for line in data.text.split('\n') {
                // Special-case word wrapping
                let mut wrap_width = terminal_info.width;
                if wrap_width > 2 {
                    if !data.disable_maximum_width && wrap_width > 100 {
                        wrap_width = 100; // Enforce a maximum paragraph width for readability
                    }
                    for run in wrap_words_in_string(line, wrap_width - 2) {
                        sb.extend_from_slice(b"  ");
                        sb.extend_from_slice(linkify_text(run, colors.underline, colors.reset).as_bytes());
                        sb.push(b'\n');
                    }
                    continue;
                }

                // Otherwise, just write an indented line
                sb.extend_from_slice(b"  ");
                sb.extend_from_slice(linkify_text(line, colors.underline, colors.reset).as_bytes());
                sb.push(b'\n');
            }

            sb.extend_from_slice(&location);
            return sb;
        }
    }

    let mut plugin_name = plugin_name.to_string();
    if !plugin_name.is_empty() {
        plugin_name = format!(" {}{}[plugin {}]{}", colors.bold, colors.magenta, plugin_name, colors.reset);
    }

    let mut msg_id = msg_id_to_string(id).to_string();
    if !msg_id.is_empty() {
        msg_id = format!(" [{msg_id}]");
    }

    let mut result = format!(
        "{}{} {}[{}{}{}]{} {}{}{}{}{}\n",
        icon_color,
        kind.icon(),
        kind_color_brackets,
        kind_color_text,
        kind.string(),
        kind_color_brackets,
        colors.reset,
        colors.bold,
        data.text,
        colors.reset,
        plugin_name,
        msg_id,
    )
    .into_bytes();
    result.extend_from_slice(&location);
    result
}
