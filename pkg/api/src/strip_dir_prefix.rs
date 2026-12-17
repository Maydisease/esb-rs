// Port of stripDirPrefix from "pkg/api/api_impl.go".
pub(crate) fn strip_dir_prefix<'a>(path: &'a str, prefix: &str, allowed_slashes: &str) -> Option<&'a str> {
    if path.starts_with(prefix) {
        let path_len = path.len();
        let prefix_len = prefix.len();

        // Just return the path if there is no prefix
        if prefix_len == 0 {
            return Some(path);
        }

        // Return the empty string if the path equals the prefix
        if path_len == prefix_len {
            return Some("");
        }

        let allowed = allowed_slashes.as_bytes();
        if allowed.contains(&prefix.as_bytes()[prefix_len - 1]) {
            // Return the suffix if the prefix ends in a slash. Examples:
            //
            //   stripDirPrefix(`/foo`, `/`, `/`) => `foo`
            //   stripDirPrefix(`C:\foo`, `C:\`, `\/`) => `foo`
            //
            return Some(&path[prefix_len..]);
        } else if allowed.contains(&path.as_bytes()[prefix_len]) {
            // Return the suffix if there's a slash after the prefix. Examples:
            //
            //   stripDirPrefix(`/foo/bar`, `/foo`, `/`) => `bar`
            //   stripDirPrefix(`C:\foo\bar`, `C:\foo`, `\/`) => `bar`
            //
            return Some(&path[prefix_len + 1..]);
        }
    }

    None
}
