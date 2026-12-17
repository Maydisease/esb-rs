//! Replay the public Go CLI in a fresh directory for each case. The child
//! test isolates real process streams, working directory, and NODE_PATH.
use super::{cli, decode_args, unhex, GOLDEN};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CHILD: &str = "ESBUILD_CLI_EXEC_CASE";

#[test]
fn run_child() {
    let Ok(index) = std::env::var(CHILD) else { return };
    let row = GOLDEN.lines().nth(index.parse().unwrap()).unwrap();
    let fields: Vec<_> = row.split('\t').collect();
    assert!(matches!(fields[0], "exec" | "watch"));
    let args: Vec<_> = decode_args(fields[2]).into_iter().map(|s| s.replace("<NUL>", "\0")).collect();

    // Delimit the test harness's own stdout and bypass its trailing summary.
    std::io::stdout().write_all(b"\0").unwrap();
    std::io::stdout().flush().unwrap();
    let code = if fields[1] == "plugin" {
        let plugin = api::Plugin {
            name: "custom".into(),
            setup: Arc::new(|build| {
                build.initial_options.define = [("PLUGIN".into(), "42".into())].into();
                build.on_end(|result| {
                    if let Some(cache) = result.mangle_cache.as_mut() {
                        cache.insert(b"fromPlugin".to_vec(), Some(b"p".to_vec()));
                    }
                    let error = if result.errors.is_empty() {
                        None
                    } else {
                        Some(Arc::new(std::io::Error::other("custom failure")) as api::Error)
                    };
                    (api::OnEndResult::default(), error)
                });
            }),
        };
        cli::run_with_plugins(&args, vec![plugin])
    } else {
        cli::run(&args)
    };
    std::io::stdout().flush().unwrap();
    std::process::exit(code);
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("esbuild-cli-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn files(encoded: &str) -> BTreeMap<String, Vec<u8>> {
    if encoded == "0" {
        return BTreeMap::new();
    }
    let (count, pairs) = encoded.split_once(':').unwrap();
    let pairs: Vec<_> = pairs.split(',').collect();
    assert_eq!(pairs.len(), count.parse::<usize>().unwrap());
    pairs.chunks(2).map(|pair| (super::unhex_str(pair[0]), unhex(pair[1]))).collect()
}

fn collect(dir: &Path, root: &Path, files: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, root, files);
        } else {
            files.insert(path.strip_prefix(root).unwrap().to_str().unwrap().into(), fs::read(&path).unwrap());
        }
    }
}

#[test]
fn golden_run() {
    let mut cases = 0;
    for (i, row) in GOLDEN.lines().enumerate().filter(|(_, l)| l.starts_with("exec\t")) {
        let f: Vec<_> = row.split('\t').collect();
        let ctx = format!("cli.tsv line {} {:?} {:?}", i + 1, f[1], decode_args(f[2]));
        let dir = TempDir::new(&i.to_string());
        for (name, bytes) in files(f[3]) {
            let path = dir.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
        let stdin = if f[1] == "read-error" { Stdio::from(fs::File::open(&dir.0).unwrap()) } else { Stdio::piped() };
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "execution::run_child", "--nocapture"])
            .current_dir(&dir.0)
            .env(CHILD, i.to_string())
            .env("NODE_PATH", "absent:modules")
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(&unhex(f[4])).unwrap();
        }
        // An accidental transition to serve/watch mode must not hang the suite.
        let start = Instant::now();
        while child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(10) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{ctx}: timed out");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let output = child.wait_with_output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(f[5].parse().unwrap()), "{ctx}: exit code\n{stderr}");
        let start = output.stdout.iter().position(|&b| b == 0).expect("child did not run") + 1;
        assert_eq!(&output.stdout[start..], unhex(f[6]), "{ctx}: stdout");
        let mut expected = unhex(f[7]);
        if let Some(i) = expected.windows(5).position(|s| s == b"<cwd>") {
            expected.splice(i..i + 5, dir.0.as_os_str().as_encoded_bytes().iter().copied());
        }
        assert_eq!(
            output.stderr,
            expected,
            "{ctx}: stderr\n{stderr}\nexpected:\n{}",
            String::from_utf8_lossy(&expected)
        );
        let mut actual = BTreeMap::new();
        collect(&dir.0, &dir.0, &mut actual);
        assert_eq!(actual, files(f[8]), "{ctx}: file tree");
        cases += 1;
    }
    assert!(cases >= 63);
}

#[test]
fn golden_watch() {
    // Even an assertion failure must reap the long-lived CLI.
    struct Watch(std::process::Child);
    impl Drop for Watch {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let (i, row) = GOLDEN.lines().enumerate().find(|(_, l)| l.starts_with("watch\t")).unwrap();
    let f: Vec<_> = row.split('\t').collect();
    let dir = TempDir::new("watch");
    let root = dir.0.join("src");
    fs::create_dir(&root).unwrap();
    let source = root.join("in.js");
    fs::write(&source, unhex(f[3])).unwrap();
    let log = dir.0.join("stderr");
    let mut watch = Watch(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "execution::run_child", "--nocapture"])
            .current_dir(&root)
            .env(CHILD, i.to_string())
            .env("NODE_PATH", "")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );

    let mut expected = Vec::new();
    for step in 0..2 {
        if step == 1 {
            fs::write(&source, unhex(f[4])).unwrap();
        }
        expected.extend(unhex(f[5 + step]));
        let start = Instant::now();
        loop {
            let got = fs::read(&log).unwrap();
            assert!(watch.0.try_wait().unwrap().is_none(), "watch exited: {}", String::from_utf8_lossy(&got));
            if !expected.starts_with(&got) || got.len() == expected.len() || start.elapsed() > Duration::from_secs(10) {
                assert_eq!(got, expected, "watch step {step}: {}", String::from_utf8_lossy(&got));
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut actual = BTreeMap::new();
        collect(&root, &root, &mut actual);
        assert_eq!(actual, files(f[7 + step]), "watch step {step}: file tree");
    }
}
