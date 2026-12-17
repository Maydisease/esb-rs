//! The in-crate tests in linker_codegen_tests.rs replay these rows against
//! the private linker. Keep the fixture complete and independently check that
//! it is reproducible with the pinned Go checkout when requested.
use std::collections::BTreeMap;

const GOLDEN: &str = include_str!("golden/linker_codegen.tsv");

#[test]
fn codegen_golden() {
    let mut counts = BTreeMap::new();
    for row in GOLDEN.lines() {
        let (kind, _) = row.split_once('\t').unwrap();
        *counts.entry(kind).or_insert(0) += 1;
    }
    assert_eq!(
        counts,
        BTreeMap::from([
            ("path", 1008),
            ("pieces", 357),
            ("order", 144),
            ("legal", 120),
            ("chunkjs", 624),
            ("js", 862),
            ("css", 196),
            ("error", 3),
        ])
    );
    assert!(GOLDEN.len() < 3_000_000);
    if std::env::var_os("UPDATE_LINKER_CODEGEN").as_deref() == Some(std::ffi::OsStr::new("1")) {
        compare_with_go();
    }
}

fn compare_with_go() {
    use std::{fs, path::Path, process::Command};
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().parent().unwrap();
    let reference = root.join("reference/esbuild");
    let dir = root.join("target").join(format!("codegen-oracle-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let overlay = dir.join("overlay.json");
    let out = dir.join("out.tsv");
    let quote =
        |path: &Path| String::from_utf8(helpers::quote_for_json(path.to_str().unwrap().as_bytes(), false)).unwrap();
    let mut files = Vec::new();
    for entry in fs::read_dir(root.join("tools/oracle/linker")).unwrap() {
        let file = entry.unwrap().path();
        let name = file.file_name().unwrap().to_str().unwrap();
        if name.starts_with("codegen") && name.ends_with("_test.go") {
            // Note: A plain _js_test.go suffix is GOOS-specific.
            let name = format!("zz_{}_oracle_test.go", name.strip_suffix("_test.go").unwrap());
            files.push(format!("{}:{}", quote(&reference.join("internal/linker").join(name)), quote(&file)));
        }
    }
    fs::write(&overlay, format!(r#"{{"Replace":{{{}}}}}"#, files.join(","))).unwrap();
    let result = Command::new("go")
        .current_dir(&reference)
        .env("ORACLE_OUT", &out)
        .args(["test", "-overlay"])
        .arg(&overlay)
        .args(["./internal/linker", "-run", "^TestZZOracleCodegen$", "-count=1", "-timeout=120s"])
        .status()
        .unwrap();
    assert!(result.success());
    let actual = fs::read(&out).unwrap();
    fs::remove_dir_all(dir).unwrap();
    assert!(actual == GOLDEN.as_bytes(), "Regenerate linker_codegen.tsv using codegen_pass_test.go");
}
