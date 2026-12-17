//! Shared types and helpers from "internal/bundler/bundler.go" also used by "internal/linker".

#[derive(Default, Debug)]
pub struct DataForSourceMap {
    // This data is for the printer. It maps from byte offsets in the file (which
    // are stored at every AST node) to UTF-16 column offsets (required by source
    // maps).
    pub line_offset_tables: Vec<sourcemap::LineOffsetTable>,

    // This contains the quoted contents of the original source file. It's what
    // needs to be embedded in the "sourcesContent" array in the final source
    // map. Quoting is precomputed because it's somewhat expensive.
    pub quoted_contents: Vec<Vec<u8>>,
}

pub fn hash_for_file_name(hash_bytes: &[u8]) -> String {
    let encoded = go_std::base32::std_encode_to_string(hash_bytes);
    encoded[..8].to_string()
}

// Returns the path of this file relative to "outbase", which is then ready to
// be joined with the absolute output directory path. The directory and name
// components are returned separately for convenience.
pub fn path_relative_to_outbase(
    input_file: &graph::InputFile,
    options: &config::Options<'_>,
    fs: &dyn fs::FS,
    avoid_index: bool,
    custom_file_path: &[u8],
) -> (Vec<u8>, Vec<u8>) {
    let mut rel_dir = b"/".to_vec();
    let mut abs_path = input_file.source.key_path.text.clone();

    if !custom_file_path.is_empty() {
        // Use the configured output path if present
        abs_path = custom_file_path.to_vec();
        if !fs.is_abs(&abs_path) {
            abs_path = fs.join(&[options.abs_output_base.as_bytes(), &abs_path]);
        }
    } else if input_file.source.key_path.namespace != "file" {
        // Come up with a path for virtual paths (i.e. non-file-system paths)
        let abs_text = go_std::utf8::to_string_like_go(&abs_path);
        let (dir, mut base, _) = logger::platform_independent_path_dir_base_ext(&abs_text);
        if avoid_index && base == "index" {
            let (_, parent_base, _) = logger::platform_independent_path_dir_base_ext(dir);
            base = parent_base;
        }
        let base_name = sanitize_file_path_for_virtual_module_path(base.as_bytes());
        return (rel_dir, base_name);
    } else {
        // Heuristic: If the file is named something like "index.js", then use
        // the name of the parent directory instead. This helps avoid the
        // situation where many chunks are named "index" because of people
        // dynamically-importing npm packages that make use of node's implicit
        // "index" file name feature.
        if avoid_index {
            let base = fs.base(&abs_path);
            let ext = fs.ext(&base);
            let stem = &base[..base.len() - ext.len()];
            if stem == b"index" {
                abs_path = fs.dir(&abs_path);
            }
        }
    }

    // Try to get a relative path to the base directory
    let mut base_name = if let Some(rel_path) = fs.rel(options.abs_output_base.as_bytes(), &abs_path) {
        // Now we finally have a relative path
        rel_dir = fs.dir(&rel_path);
        rel_dir.push(b'/');
        let base_name = fs.base(&rel_path);

        // Use platform-independent slashes
        for b in &mut rel_dir {
            if *b == b'\\' {
                *b = b'/';
            }
        }

        // Replace leading "../" so we don't try to write outside of the output
        // directory. This normally can't happen because "AbsOutputBase" is
        // automatically computed to contain all entry point files, but it can
        // happen if someone sets it manually via the "outbase" API option.
        //
        // Note that we can't just strip any leading "../" because that could
        // cause two separate entry point paths to collide. For example, there
        // could be both "src/index.js" and "../src/index.js" as entry points.
        let mut dot_dot_count = 0;
        while rel_dir[dot_dot_count * 3..].starts_with(b"../") {
            dot_dot_count += 1;
        }
        if dot_dot_count > 0 {
            // The use of "_.._" here is somewhat arbitrary but it is unlikely to
            // collide with a folder named by a human and it works on Windows
            // (Windows doesn't like names that end with a "."). And not starting
            // with a "." means that it will not be hidden on Unix.
            let mut next = Vec::with_capacity(dot_dot_count * 5 + rel_dir.len() - dot_dot_count * 3);
            for _ in 0..dot_dot_count {
                next.extend_from_slice(b"_.._/");
            }
            next.extend_from_slice(&rel_dir[dot_dot_count * 3..]);
            rel_dir = next;
        }
        while rel_dir.ends_with(b"/") {
            rel_dir.pop();
        }
        let mut prefixed = Vec::with_capacity(rel_dir.len() + 1);
        prefixed.push(b'/');
        prefixed.extend_from_slice(&rel_dir);
        rel_dir = prefixed;
        if rel_dir.ends_with(b"/.") {
            rel_dir.truncate(rel_dir.len() - 1);
        }
        base_name
    } else {
        // This can fail in some situations such as on different drives on
        // Windows. In that case we just use the file name.
        fs.base(&abs_path)
    };

    // Strip the file extension if the output path is an input file
    if custom_file_path.is_empty() {
        let ext = fs.ext(&base_name);
        base_name.truncate(base_name.len() - ext.len());
    }
    (rel_dir, base_name)
}

pub fn sanitize_file_path_for_virtual_module_path(path: &[u8]) -> Vec<u8> {
    // Convert it to a safe file path. See: https://stackoverflow.com/a/31976060
    let mut sb = Vec::with_capacity(path.len());
    let mut needs_gap = false;
    for (_, c) in go_std::utf8::runes(path) {
        match c {
            '\0' => {
                // These characters are forbidden on Unix and Windows
            }
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => {
                // These characters are forbidden on Windows
            }
            c if (c as u32) < 0x20 => {
                // These characters are forbidden on Windows
            }
            c => {
                // Turn runs of invalid characters into a '_'
                if needs_gap {
                    sb.push(b'_');
                    needs_gap = false;
                }
                let mut buf = [0u8; 4];
                sb.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                continue;
            }
        }
        if !sb.is_empty() {
            needs_gap = true;
        }
    }

    // Make sure the name isn't empty
    if sb.is_empty() {
        return b"_".to_vec();
    }

    // Note: An extension will be added to this base name, so there is no need to
    // avoid forbidden file names such as ".." since ".js" is a valid file name.
    sb
}
