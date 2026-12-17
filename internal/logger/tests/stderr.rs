//! Checks the parts of the logger that write directly to stderr against
//! output captured from the real Go implementation. Regenerate the data with
//! "tools/run_oracle.sh logger".
//!
//! The logger always writes to the real stderr, so each case is run in a
//! child process (this same test binary) with stderr redirected to a pipe.

use std::collections::HashMap;
use std::process::Command;
use std::sync::Arc;

use esbuild_logger as logger;

const CASE_VAR: &str = "ESBUILD_LOGGER_STDERR_CASE";

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn unhex_str(text: &str) -> String {
    String::from_utf8(unhex(text)).unwrap()
}

fn log_level(value: &str) -> logger::LogLevel {
    match value {
        "0" => logger::LogLevel::LevelNone,
        "1" => logger::LogLevel::LevelVerbose,
        "2" => logger::LogLevel::LevelDebug,
        "3" => logger::LogLevel::LevelInfo,
        "4" => logger::LogLevel::LevelWarning,
        "5" => logger::LogLevel::LevelError,
        "6" => logger::LogLevel::LevelSilent,
        _ => panic!("invalid log level"),
    }
}

fn msg_kind(value: &str) -> logger::MsgKind {
    match value {
        "0" => logger::MsgKind::Error,
        "1" => logger::MsgKind::Warning,
        "2" => logger::MsgKind::Info,
        "3" => logger::MsgKind::Note,
        "4" => logger::MsgKind::Debug,
        "5" => logger::MsgKind::Verbose,
        _ => panic!("invalid kind"),
    }
}

/// Runs in the child process. Returns what Go returned from the log, if anything.
fn run_case(line: &str) -> String {
    let mut f = line.split('\t');
    let mut next = || f.next().expect("missing field");

    match next() {
        "stderrlog" => {
            let mut options = logger::OutputOptions {
                message_limit: next().parse().unwrap(),
                log_level: log_level(next()),
                include_source: next() == "1",
                color: logger::UseColor::ColorNever,
                ..Default::default()
            };
            let mut overrides = HashMap::new();
            for _ in 0..next().parse::<usize>().unwrap() {
                overrides.insert(logger::MsgID(next().parse().unwrap()), log_level(next()));
            }
            options.overrides = Some(Arc::new(overrides));

            let log = logger::new_stderr_log(options);
            for j in 0..next().parse::<usize>().unwrap() {
                let id = logger::MsgID(next().parse().unwrap());
                let kind = msg_kind(next());
                log.add_id(id, kind, None, logger::Range::default(), format!("message {j}"));
            }
            let has_errors = log.has_errors();
            let order: Vec<String> =
                log.done().iter().map(|msg| format!("{}:{}:{}", msg.id.0, msg.kind as u8, msg.data.text)).collect();
            format!("{}:{}", has_errors as u8, order.join(","))
        }

        "summary" => {
            let mut table = logger::SummaryTable::new();
            for _ in 0..next().parse::<usize>().unwrap() {
                table.push(logger::SummaryTableEntry {
                    dir: unhex_str(next()),
                    base: unhex_str(next()),
                    size: unhex_str(next()),
                    bytes: next().parse().unwrap(),
                    is_source_map: next() == "1",
                });
            }
            logger::print_summary(logger::UseColor::ColorNever, table, None);
            String::new()
        }

        kind => panic!("unknown kind {kind:?}"),
    }
}

#[test]
fn child() {
    // This only does something when it's run as a child of the test below
    if let Ok(line) = std::env::var(CASE_VAR) {
        println!("RESULT:{}", run_case(&line));
    }
}

#[test]
fn stderr_matches_go() {
    let golden = include_str!("golden/logger.tsv");
    let exe = std::env::current_exe().unwrap();
    let mut count = 0;

    for (line_index, line) in golden.lines().enumerate() {
        let is_log = line.starts_with("stderrlog\t");
        if !is_log && !line.starts_with("summary\t") {
            continue;
        }
        let context = format!("golden line {}", line_index + 1);
        let fields: Vec<&str> = line.split('\t').collect();

        let output = Command::new(&exe)
            .args(["--exact", "child", "--nocapture", "--test-threads=1"])
            .env(CASE_VAR, line)
            .env_remove("NO_COLOR")
            .output()
            .unwrap();
        assert!(output.status.success(), "{context}: child failed: {}", String::from_utf8_lossy(&output.stderr));
        let stdout = String::from_utf8(output.stdout).unwrap();
        let result = stdout.lines().find_map(|l| l.split("RESULT:").nth(1)).expect("child printed no result");

        if is_log {
            let expected_stderr = unhex(fields[fields.len() - 3]);
            let expected_result = format!("{}:{}", fields[fields.len() - 2], unhex_str(fields[fields.len() - 1]));
            assert!(
                output.stderr == expected_stderr,
                "{context}\n--- expected ---\n{}\n--- actual ---\n{}",
                String::from_utf8_lossy(&expected_stderr),
                String::from_utf8_lossy(&output.stderr),
            );
            assert_eq!(result, expected_result, "{context}");
        } else {
            let expected_stderr = unhex(fields[fields.len() - 1]);
            assert!(
                output.stderr == expected_stderr,
                "{context}\n--- expected ---\n{}\n--- actual ---\n{}",
                String::from_utf8_lossy(&expected_stderr),
                String::from_utf8_lossy(&output.stderr),
            );
        }
        count += 1;
    }

    assert!(count >= 210, "not enough cases");
}
