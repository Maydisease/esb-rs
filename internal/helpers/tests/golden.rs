//! Compares this crate against output captured from the real Go
//! implementation. Regenerate the data with "tools/run_oracle.sh helpers".

use std::collections::HashMap;

use esbuild_helpers as helpers;

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn u16s(text: &str) -> Vec<u16> {
    text.split(',').filter(|part| !part.is_empty()).map(|part| part.parse().unwrap()).collect()
}

fn float(text: &str) -> helpers::F64 {
    helpers::new_f64(f64::from_bits(u64::from_str_radix(text, 16).unwrap()))
}

// The original arithmetic chains compare NaNs by class. The math oracle
// below compares every bit, including NaN signs and payloads.
fn bits(value: helpers::F64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    format!("{:016x}", value.value().to_bits())
}

fn expected_bits(text: &str) -> String {
    bits(float(text))
}

fn decode_wtf8(text: &[u8]) -> String {
    let mut decoded = Vec::new();
    let mut j = 0;
    while j < text.len() {
        let (c, width) = helpers::decode_wtf8_rune(&text[j..]);
        decoded.push(format!("{c}:{width}"));
        if width == 0 {
            break;
        }
        j += width;
    }
    decoded.join(",")
}

#[test]
fn matches_go() {
    let golden = include_str!("golden/helpers.tsv");
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let unix = fs::mock_fs(Vec::<(String, Vec<u8>)>::new(), fs::MockUnix, "/work");
    let windows = fs::mock_fs(Vec::<(String, Vec<u8>)>::new(), fs::MockWindows, "C:\\work");

    for (line_index, line) in golden.lines().enumerate() {
        let context = format!("golden line {}", line_index + 1);
        let f: Vec<&str> = line.split('\t').collect();
        *counts.entry(f[0]).or_default() += 1;

        match f[0] {
            "filepath" | "fileurl" => {
                let input = unhex(f[1]);
                let url = if f[0] == "filepath" {
                    helpers::file_url_from_file_path(&input)
                } else {
                    go_url::parse(&input).unwrap()
                };
                assert_eq!(helpers::is_file_url(&url), f[6] == "1", "{context}");
                assert_eq!(url.path, unhex(f[2]), "{context}");
                assert_eq!(url.string(), unhex(f[3]), "{context}");
                for (fs, field) in [(&unix, f[4]), (&windows, f[5])] {
                    let path = unhex(field);
                    assert_eq!(helpers::file_path_from_file_url_bytes(fs.as_ref(), &url), path, "{context}");
                    assert_eq!(
                        helpers::file_path_from_file_url(fs.as_ref(), &url),
                        String::from_utf8_lossy(&path),
                        "{context}"
                    );
                }
            }
            "quote" => {
                let text = unhex(f[1]);
                let ascii_only = f[2] == "1";
                assert_eq!(hex(&helpers::quote_single(&text, ascii_only)), f[3], "{context}: {text:x?}");
                assert_eq!(hex(&helpers::quote_for_json(&text, ascii_only)), f[4], "{context}: {text:x?}");
            }

            "utf16" => {
                let text = unhex(f[1]);
                let utf16 = helpers::string_to_utf16(&text);
                assert_eq!(utf16, u16s(f[2]), "{context}: {text:x?}");
                assert_eq!(hex(&helpers::utf16_to_string(&utf16)), f[3], "{context}");
                assert_eq!(helpers::contains_non_bmp_code_point(&text), f[4] == "1", "{context}");
                assert_eq!(helpers::contains_non_bmp_code_point_utf16(&utf16), f[5] == "1", "{context}");
                let seed: u32 = f[7].parse().unwrap();
                assert_eq!(helpers::hash_combine_string(seed, &text).to_string(), f[6], "{context}");
            }

            "utf16raw" => {
                let utf16 = u16s(f[1]);
                let text = helpers::utf16_to_string(&utf16);
                assert_eq!(hex(&text), f[2], "{context}: {utf16:x?}");
                match helpers::utf16_to_string_with_validation(&utf16) {
                    Ok(valid) => {
                        assert_eq!(f[3], "1", "{context}");
                        assert_eq!(hex(valid.as_bytes()), f[4], "{context}");
                    }
                    Err(bad) => {
                        assert_eq!(f[3], "0", "{context}");
                        assert_eq!(bad.to_string(), f[5], "{context}");
                    }
                }
                assert_eq!(helpers::utf16_equals_string(&utf16, &text), f[6] == "1", "{context}");
                assert_eq!(helpers::utf16_equals_string(&utf16, unhex(f[7])), f[8] == "1", "{context}");
                let mut longer = text.clone();
                longer.push(b'x');
                assert_eq!(helpers::utf16_equals_string(&utf16, &longer), f[9] == "1", "{context}");
                assert!(helpers::utf16_equals_utf16(&utf16, &utf16.clone()));
            }

            "wtf8" => {
                let text = unhex(f[1]);
                assert_eq!(decode_wtf8(&text), f[2], "{context}: {text:x?}");
            }

            "closingtag" => {
                let text = unhex(f[1]);
                let tag = unhex_str(f[2]);
                assert_eq!(hex(&helpers::escape_closing_tag(&text, &tag)), f[3], "{context}: {text:x?}");
            }

            "dataurl" => {
                let text = unhex(f[1]);
                assert_eq!(
                    hex(helpers::encode_string_as_shortest_data_url("text/plain", &text).as_bytes()),
                    f[2],
                    "{context}: {text:x?}"
                );
                match helpers::encode_string_as_percent_escaped_data_url("text/plain", &text) {
                    Some(url) => {
                        assert_eq!(f[3], "1", "{context}");
                        assert_eq!(hex(url.as_bytes()), f[4], "{context}");
                    }
                    None => assert_eq!(f[3], "0", "{context}: {text:x?}"),
                }
            }

            "glob" => {
                let text = unhex_str(f[1]);
                let pattern = helpers::parse_glob_pattern(&text);
                let parts: Vec<String> = pattern
                    .iter()
                    .map(|part| format!("{}:{}", hex(part.prefix.as_bytes()), part.wildcard as u8))
                    .collect();
                assert_eq!(parts.join(","), f[2], "{context}: {text:?}");
                assert_eq!(hex(helpers::glob_pattern_to_string(&pattern).as_bytes()), f[3], "{context}");
                assert_eq!(helpers::is_inside_node_modules(&text), f[4] == "1", "{context}: {text:?}");
            }

            "mime" => {
                let ext = unhex_str(f[1]);
                assert_eq!(hex(helpers::mime_type_by_extension(&ext).as_bytes()), f[2], "{context}: {ext:?}");
            }

            "typo" => {
                let valid = unhex_str(f[1]);
                let valid: Vec<&str> = valid.split(',').collect();
                let detector = helpers::make_typo_detector(&valid);
                let typo = unhex_str(f[2]);
                match detector.maybe_correct_typo(&typo) {
                    Some(corrected) => {
                        assert_eq!(f[3], "1", "{context}: {typo:?}");
                        assert_eq!(hex(corrected.as_bytes()), f[4], "{context}: {typo:?}");
                    }
                    None => assert_eq!(f[3], "0", "{context}: {typo:?}"),
                }
            }

            "floatblock" => check_float_block(&f),

            "float" => {
                let (x, y, z) = (float(f[1]), float(f[2]), float(f[3]));
                let actual = [
                    bits(helpers::min2(x, y)),
                    bits(helpers::max2(x, y)),
                    bits(helpers::min3(x, y, z)),
                    bits(helpers::max3(x, y, z)),
                    bits(helpers::lerp(x, y, z)),
                    bits(x.round()),
                    bits(x.floor()),
                    bits(x.ceil()),
                    bits(x.abs().sqrt()),
                    bits(x.neg()),
                    bits(x.with_sign_from(y)),
                    bits(x.add(y).mul(z)),
                    bits(x.sub(y).div(z)),
                    bits(x.squared()),
                    bits(x.cubed()),
                ];
                let expected: Vec<String> = f[4..19].iter().map(|text| expected_bits(text)).collect();
                assert_eq!(actual.to_vec(), expected, "{context}: {x:?} {y:?} {z:?}");
                assert_eq!(x.is_nan(), f[19] == "1", "{context}");
            }

            "quotedlist" => {
                let items: Vec<String> = f[1..f.len() - 1].iter().map(|item| unhex_str(item)).collect();
                assert_eq!(
                    hex(helpers::string_array_to_quoted_comma_separated_string(&items).as_bytes()),
                    f[f.len() - 1],
                    "{context}: {items:?}"
                );
            }

            "joiner" => {
                let count: usize = f[1].parse().unwrap();
                let pieces: Vec<(bool, Vec<u8>, bool)> =
                    (0..count).map(|k| (f[2 + k * 3] == "1", unhex(f[3 + k * 3]), f[4 + k * 3] == "1")).collect();
                let mut j = helpers::Joiner::default();
                for (k, (is_string, text, newline)) in pieces.iter().enumerate() {
                    // Alternate between borrowed and owned pieces
                    match (*is_string, k % 2 == 0) {
                        // Strings in the oracle can be invalid UTF-8, which only a byte piece can hold
                        (true, _) if std::str::from_utf8(text).is_err() => j.add_bytes(&text[..]),
                        (true, true) => j.add_string(std::str::from_utf8(text).unwrap()),
                        (true, false) => j.add_string(String::from_utf8(text.clone()).unwrap()),
                        (false, true) => j.add_bytes(&text[..]),
                        (false, false) => j.add_bytes(text.clone()),
                    }
                    if *newline {
                        j.ensure_newline_at_end();
                    }
                }
                let rest = &f[2 + count * 3..];
                assert_eq!(j.length().to_string(), rest[0], "{context}");
                assert_eq!(j.last_byte().to_string(), rest[1], "{context}");
                assert_eq!(j.contains("foo", b"foo"), rest[2] == "1", "{context}");
                assert_eq!(hex(&j.done()), rest[3], "{context}");
            }

            "bitset" => {
                let count: usize = f[1].parse().unwrap();
                let mut a = helpers::new_bit_set(count);
                for bit in f[2].split(',').filter(|bit| !bit.is_empty()) {
                    a.set_bit(bit.parse().unwrap());
                }
                let has: String = (0..count).map(|bit| if a.has_bit(bit) { '1' } else { '0' }).collect();
                assert_eq!(has, f[3], "{context}");
                assert_eq!(hex(a.string()), f[4], "{context}");
                assert!(a.equals(&a.clone()));
            }

            kind => panic!("{context}: unknown kind {kind:?}"),
        }
    }

    // Make sure the data wasn't accidentally truncated
    for (kind, minimum) in [
        ("filepath", 154),
        ("fileurl", 578),
        ("quote", 3000),
        ("utf16", 2000),
        ("utf16raw", 2000),
        ("wtf8", 3500),
        ("closingtag", 1500),
        ("dataurl", 1500),
        ("glob", 600),
        ("mime", 12),
        ("typo", 21),
        ("float", 600),
        ("floatblock", 321),
        ("quotedlist", 100),
        ("joiner", 200),
        ("bitset", 100),
    ] {
        assert!(counts.get(kind).copied().unwrap_or(0) >= minimum, "not enough {kind:?} cases");
    }
}

#[test]
fn quoting_truncated_text_terminates() {
    // The Go code loops forever on these. That's the one deliberate difference.
    for ascii_only in [false, true] {
        assert_eq!(helpers::quote_for_json(b"a\xF0\x9F", ascii_only).first(), Some(&b'"'));
        assert_eq!(helpers::quote_single(b"\xE2\x82", ascii_only).last(), Some(&b'\''));
        assert!(helpers::quote_for_json(b"\xC3", ascii_only).len() >= 3);
    }
}

#[test]
fn concurrency_helpers() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    // Each "enter(i)" has to wait for "leave(i - 1)"
    let serializer = Arc::new(helpers::make_serializer(8));
    let order = Arc::new(std::sync::Mutex::new(Vec::new()));
    let threads: Vec<_> = (0..8)
        .rev()
        .map(|i| {
            let (serializer, order) = (serializer.clone(), order.clone());
            std::thread::spawn(move || {
                serializer.enter(i);
                order.lock().unwrap().push(i);
                serializer.leave(i);
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(*order.lock().unwrap(), (0..8).collect::<Vec<_>>());

    // "wait" returns once the counter drops back to zero
    let wait_group = Arc::new(helpers::make_thread_safe_wait_group());
    let finished = Arc::new(AtomicUsize::new(0));
    wait_group.add(1);
    for _ in 0..16 {
        wait_group.add(1);
        let (wait_group, finished) = (wait_group.clone(), finished.clone());
        std::thread::spawn(move || {
            finished.fetch_add(1, Ordering::SeqCst);
            wait_group.done();
        });
    }
    wait_group.done();
    wait_group.wait();
    assert_eq!(finished.load(Ordering::SeqCst), 16);
}

#[test]
fn timer_logs_nested_timings() {
    let log = logger::new_defer_log(logger::DeferLogKind::DeferLogAll, None);

    // A disabled timer (nil in Go) does nothing
    let disabled = helpers::Timer::default();
    disabled.begin("a");
    disabled.end("a");
    assert!(!disabled.fork().is_enabled());
    disabled.log(&log);
    assert!(log.peek().is_empty());

    let timer = helpers::Timer::new();
    timer.begin("outer");
    let fork = timer.fork();
    fork.begin("inner");
    fork.end("inner");
    timer.join(&fork);
    timer.end("outer");
    timer.log(&log);

    let msgs = log.done();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].kind, logger::MsgKind::Info);
    assert_eq!(msgs[0].notes.len(), 2);
    assert!(msgs[0].notes[0].text.starts_with("outer: "), "{:?}", msgs[0].notes[0].text);
    assert!(msgs[0].notes[1].text.starts_with("  inner: "), "{:?}", msgs[0].notes[1].text);
    assert!(msgs[0].notes.iter().all(|note| note.text.ends_with("ms") && note.disable_maximum_width));
}

// ORACLE_TRANSCRIPT=N prints the raw bits for the same block as
// ORACLE_TRANSCRIPT=N tools/run_oracle.sh helpers.
fn check_float_block(fields: &[&str]) {
    let id = fields[1];
    let trace = std::env::var("ORACLE_TRANSCRIPT").is_ok_and(|v| v == id);
    let mut h = 14695981039346656037_u64;
    let mut record = |x: helpers::F64, y: helpers::F64, z: helpers::F64| {
        let row = [
            x,
            y,
            z,
            x.sin(),
            x.cos(),
            x.log2(),
            x.cbrt(),
            x.pow(y),
            x.pow_const(y.value()),
            x.atan2(y),
            x.round(),
            x.floor(),
            x.ceil(),
            x.sqrt(),
            x.abs(),
            x.neg(),
            x.with_sign_from(y),
            helpers::min2(x, y),
            helpers::max2(x, y),
            helpers::min3(x, y, z),
            helpers::max3(x, y, z),
        ];
        let mut hash = |f: helpers::F64| {
            if trace {
                eprint!("{:016x} ", f.value().to_bits());
            }
            for byte in f.value().to_le_bytes() {
                h = (h ^ u64::from(byte)).wrapping_mul(1099511628211);
            }
        };
        for f in row {
            hash(f);
        }
        if id != "1" && !x.is_nan() && !y.is_nan() && !z.is_nan() {
            for f in [
                x.add(y),
                x.sub(y),
                x.mul(y),
                x.div(y),
                x.add_const(y.value()),
                x.sub_const(y.value()),
                x.mul_const(y.value()),
                x.div_const(y.value()),
                x.squared(),
                x.cubed(),
                helpers::lerp(x, y, z),
            ] {
                hash(f);
            }
        }
        if trace {
            eprintln!();
        }
    };
    match fields[3] {
        "grid" => {
            let edge: Vec<_> = fields[4..].iter().map(|s| float(s)).collect();
            for &a in &edge {
                for (&b, &c) in edge.iter().zip(edge.iter().rev()) {
                    record(a, b, c);
                }
            }
        }
        "random" => {
            let mut state = u64::from_str_radix(fields[4], 16).unwrap();
            let mut next = || {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state
            };
            for i in 0..1024 {
                let (a, b, c) = (next(), next(), next());
                let (a, b, c) = if i % 5 == 0 {
                    ((a % 36001) as f64 / 100.0, b as i64 as f64 / (1_u64 << 60) as f64, (c % 256) as f64 / 255.0)
                } else {
                    (f64::from_bits(a), f64::from_bits(b), f64::from_bits(c))
                };
                record(helpers::new_f64(a), helpers::new_f64(b), helpers::new_f64(c));
            }
        }
        kind => panic!("unknown float block {kind}"),
    }
    assert_eq!(h, u64::from_str_radix(fields[2], 16).unwrap(), "float block {id}, rerun with ORACLE_TRANSCRIPT={id}");
}
