fn builtin_types_lower(ext: &str) -> &'static str {
    match ext {
        // Text
        ".css" => "text/css; charset=utf-8",
        ".htm" => "text/html; charset=utf-8",
        ".html" => "text/html; charset=utf-8",
        ".js" => "text/javascript; charset=utf-8",
        ".json" => "application/json; charset=utf-8",
        ".markdown" => "text/markdown; charset=utf-8",
        ".md" => "text/markdown; charset=utf-8",
        ".mjs" => "text/javascript; charset=utf-8",
        ".xhtml" => "application/xhtml+xml; charset=utf-8",
        ".xml" => "text/xml; charset=utf-8",

        // Images
        ".avif" => "image/avif",
        ".gif" => "image/gif",
        ".jpeg" => "image/jpeg",
        ".jpg" => "image/jpeg",
        ".png" => "image/png",
        ".svg" => "image/svg+xml",
        ".webp" => "image/webp",

        // Audio
        ".mp3" => "audio/mpeg",

        // Fonts
        ".eot" => "application/vnd.ms-fontobject",
        ".otf" => "font/otf",
        ".sfnt" => "font/sfnt",
        ".ttf" => "font/ttf",
        ".woff" => "font/woff",
        ".woff2" => "font/woff2",

        // Other
        ".pdf" => "application/pdf",
        ".wasm" => "application/wasm",
        ".webmanifest" => "application/manifest+json",

        _ => "",
    }
}

/// This is used instead of a platform-provided table of MIME types because
/// the output shouldn't depend on the machine that esbuild is run on.
pub fn mime_type_by_extension(ext: &str) -> &'static str {
    let mut content_type = builtin_types_lower(ext);
    if content_type.is_empty() {
        content_type = builtin_types_lower(&go_std::strings::to_lower(ext));
    }
    content_type
}
