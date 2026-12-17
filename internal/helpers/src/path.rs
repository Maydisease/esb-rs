// TODO: "IsFileURL", "FileURLFromFilePath", and "FilePathFromFileURL" from
// the Go file aren't here yet. They need a port of Go's "net/url" (the
// output depends on its exact parsing and escaping rules) and the "fs"
// package, neither of which exists yet.

pub fn is_inside_node_modules(path: &str) -> bool {
    let mut path = path;
    loop {
        // This is written in a platform-independent manner because it's run on
        // user-specified paths which can be arbitrary non-file-system things. So
        // for example Windows paths may end up being used on Unix or URLs may end
        // up being used on Windows. Be consistently agnostic to which kind of
        // slash is used on all platforms.
        let Some(slash) = path.rfind(['/', '\\']) else {
            return false;
        };
        let (dir, base) = (&path[..slash], &path[slash + 1..]);
        if base == "node_modules" {
            return true;
        }
        path = dir;
    }
}
