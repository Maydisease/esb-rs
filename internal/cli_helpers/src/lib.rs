//! This package contains internal CLI-related code that must be shared with
//! other internal code outside of the CLI package.

// Note: pkg/api hasn't been ported yet. Keep its Loader type here for now
// (pkg/api/api.go, lines 141-161). internal/config.Loader has different values.
#[repr(u16)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum Loader {
    #[default]
    LoaderNone,
    LoaderBase64,
    LoaderBinary,
    LoaderCopy,
    LoaderCSS,
    LoaderDataURL,
    LoaderDefault,
    LoaderEmpty,
    LoaderFile,
    LoaderGlobalCSS,
    LoaderJS,
    LoaderJSON,
    LoaderJSX,
    LoaderLocalCSS,
    LoaderText,
    LoaderTS,
    LoaderTSX,
}

pub use Loader::*;

#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub struct ErrorWithNote {
    pub text: String,
    pub note: String,
}

pub fn make_error_with_note(text: impl Into<String>, note: impl Into<String>) -> ErrorWithNote {
    ErrorWithNote { text: text.into(), note: note.into() }
}

// Note: Err carries Go's non-nil error, whose accompanying loader is always LoaderNone.
pub fn parse_loader(text: impl AsRef<[u8]>) -> Result<Loader, ErrorWithNote> {
    let text = text.as_ref();
    Ok(match text {
        b"base64" => LoaderBase64,
        b"binary" => LoaderBinary,
        b"copy" => LoaderCopy,
        b"css" => LoaderCSS,
        b"dataurl" => LoaderDataURL,
        b"default" => LoaderDefault,
        b"empty" => LoaderEmpty,
        b"file" => LoaderFile,
        b"global-css" => LoaderGlobalCSS,
        b"js" => LoaderJS,
        b"json" => LoaderJSON,
        b"jsx" => LoaderJSX,
        b"local-css" => LoaderLocalCSS,
        b"text" => LoaderText,
        b"ts" => LoaderTS,
        b"tsx" => LoaderTSX,
        _ => {
            return Err(make_error_with_note(
                format!("Invalid loader value: {}", go_std::strconv::quote(text)),
                r#"Valid values are "base64", "binary", "copy", "css", "dataurl", "empty", "file", "global-css", "js", "json", "jsx", "local-css", "text", "ts", or "tsx"."#,
            ));
        }
    })
}
