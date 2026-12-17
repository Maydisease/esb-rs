//! Compare against the real net/url package. Regenerate with tools/run_oracle.sh go_url.
use esbuild_go_url as url;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn result(text: &str) -> Result<Vec<u8>, String> {
    match text.strip_prefix('!') {
        Some(err) => Err(String::from_utf8(unhex(err)).unwrap()),
        None => Ok(unhex(text.strip_prefix('+').unwrap())),
    }
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/go_url.tsv");
    let mut counts = std::collections::HashMap::new();
    for (i, line) in golden.lines().enumerate() {
        let f: Vec<_> = line.split('\t').collect();
        *counts.entry(f[0]).or_insert(0) += 1;
        let n = i + 1;
        let input = unhex(f[1]);
        match f[0] {
            "resolve" => {
                let base = url::parse(&input).unwrap();
                let reference = unhex(f[2]);
                check_url(base.parse(&reference), &f[3..], n);
            }
            "print" => {
                let raw = unhex(f[2]);
                let u = url::URL {
                    path: input.clone(),
                    raw_path: raw.clone(),
                    fragment: input,
                    raw_fragment: raw,
                    ..Default::default()
                };
                check_url(Ok(u), &f[3..], n);
            }
            "parse" => check_url(url::parse(&input), &f[2..], n),
            "request" => check_url(url::parse_request_uri(&input), &f[2..], n),
            "escape" => {
                assert_eq!(url::path_escape(&input), f[2], "path_escape line {n}");
                assert_eq!(url::query_escape(&input), f[3], "query_escape line {n}");
                assert_eq!(url::path_unescape(&input), result(f[4]), "path_unescape line {n}");
                assert_eq!(url::query_unescape(&input), result(f[5]), "query_unescape line {n}");
            }
            _ => panic!("unknown case on line {n}"),
        }
    }
    // Ensure the corpus was not truncated, especially the cross product.
    for (kind, minimum) in [("escape", 1033), ("parse", 7800), ("request", 40), ("resolve", 30 * 75), ("print", 168)] {
        assert!(counts[kind] >= minimum, "too few {kind} cases");
    }
}

fn check_url(actual: Result<url::URL, url::Error>, f: &[&str], n: usize) {
    if f[0] == "error" {
        assert_eq!(actual.unwrap_err().to_string().as_bytes(), unhex(f[1]), "error line {n}");
        return;
    }
    let u = actual.unwrap_or_else(|err| panic!("line {n}: {err}"));
    assert_eq!(f[0], "ok");
    let username = unhex(f[4]);
    let user = match (f[3], f[5]) {
        ("0", "0") => None,
        ("1", "0") => Some(url::user(username)),
        ("1", "1") => Some(url::user_password(username, unhex(f[6]))),
        _ => panic!("bad user line {n}"),
    };
    let want = url::URL {
        scheme: String::from_utf8(unhex(f[1])).unwrap(),
        opaque: unhex(f[2]),
        user,
        host: unhex(f[8]),
        path: unhex(f[9]),
        fragment: unhex(f[10]),
        raw_query: unhex(f[11]),
        raw_path: unhex(f[12]),
        raw_fragment: unhex(f[13]),
        force_query: f[14] == "1",
        omit_host: f[15] == "1",
    };
    assert_eq!(u, want, "all fields line {n}");
    assert_eq!(u.is_abs(), f[19] == "1", "IsAbs line {n}");
    assert_eq!(u.escaped_path().as_ref(), unhex(f[16]), "EscapedPath line {n}");
    assert_eq!(u.escaped_fragment().as_ref(), unhex(f[17]), "EscapedFragment line {n}");
    assert_eq!(u.string(), unhex(f[18]), "String line {n}");
    assert_eq!(u.user.as_ref().map(url::Userinfo::string).unwrap_or_default(), unhex(f[7]), "user line {n}");
}
