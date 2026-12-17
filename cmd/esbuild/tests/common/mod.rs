// Build the pinned reference once per test executable. Use the Cargo output
// directory so concurrent test binaries and independent worktrees never race.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub fn go_binary() -> &'static Path {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let mut path = std::env::current_exe().unwrap();
        path.set_extension(if cfg!(windows) { "go.exe" } else { "go" });
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut go = Command::new("go");
        if std::env::var_os("GOCACHE").is_none() {
            go.env("GOCACHE", root.join("target/gocache"));
        }
        let output = go
            .current_dir(root.join("reference/esbuild"))
            .args(["build", "-buildvcs=false", "-o"])
            .arg(&path)
            .arg("./cmd/esbuild")
            .output()
            .expect("building the Go reference requires the Go toolchain");
        assert!(output.status.success(), "go build failed: {}", String::from_utf8_lossy(&output.stderr));
        path
    })
}
