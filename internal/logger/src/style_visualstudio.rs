//! Port of esbuild's "internal/logger/style_visualstudio.go". The table of
//! Visual Studio IDs from that file is in the generated "vs_ids.rs".

use crate::{msg_id_to_info, Msg, MsgKind, OutputOptions, TerminalInfo};

/// This log style is intended to help integrate esbuild with Visual Studio's
/// built-in problem matcher. More information:
///
/// - https://learn.microsoft.com/en-us/cpp/build/formatting-the-output-of-a-custom-build-step-or-build-event
/// - https://learn.microsoft.com/en-us/visualstudio/msbuild/msbuild-diagnostic-format-for-tasks
pub(crate) fn msg_to_string_visual_studio(
    msg: &Msg,
    _options: &OutputOptions,
    _terminal_info: TerminalInfo,
) -> Vec<u8> {
    let mut text = String::new();

    // Write the origin
    if let Some(loc) = &msg.data.location {
        // Potentially this needs to always be an absolute path?
        text.push_str(&loc.file.abs);

        // Note: Need to adjust the column from 0-based to 1-based
        if loc.line > 0 {
            text.push_str(&format!("({},{})", loc.line, loc.column + 1));
        }
        text.push_str(": ");
    } else {
        // If there is no file, then we must write a tool name
        text.push_str("esbuild: ");
    }

    // The code appears to be required, so make something up
    let code = format!("ES{:04}", msg_id_to_info(msg.id).vs_id);

    // The only valid options for the category seem to be "error" and "warning"
    if msg.kind == MsgKind::Error {
        text.push_str(&format!("error {code}: "));
    } else {
        text.push_str(&format!("warning {code}: "));
    }

    text.push_str(&msg.data.text);
    text.push('\n');
    text.into_bytes()
}
