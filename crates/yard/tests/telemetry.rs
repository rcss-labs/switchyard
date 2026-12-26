//! `yard telemetry` against a fake Core on a temp socket (the same stand-in as tests/cli.rs).

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::Arc;

/// How the fake Core answers one request.
enum Reply {
    Result(Value),
    Error(i64, &'static str),
}

const METHOD_NOT_FOUND: i64 = -32601;

struct FakeCore {
    _dir: tempfile::TempDir,
    socket: PathBuf,
}

fn fake_core(handler: impl Fn(&Value) -> Reply + Send + Sync + 'static) -> FakeCore {
    let dir = tempfile::Builder::new().prefix("yt").tempdir().unwrap();
    let socket = dir.path().join("c.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let handler = handler.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut writer = stream;
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let req: Value = serde_json::from_str(&line).unwrap();
                    line.clear();
                    let out = match handler(&req) {
                        Reply::Result(r) => {
                            json!({"jsonrpc": "2.0", "id": req["id"], "result": r}).to_string()
                        }
                        Reply::Error(c, m) => json!({"jsonrpc": "2.0", "id": req["id"], "error": {"code": c, "message": m}})
                            .to_string(),
                    };
                    let _ = writeln!(writer, "{out}");
                }
            });
        }
    });
    FakeCore { _dir: dir, socket }
}

fn yard(socket: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_yard"))
        .args(args)
        .env("SWITCHYARD_SOCKET", socket)
        .env_remove("SWITCHYARD_SESSION_ID")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn status_with_a_problem() -> Value {
    json!({
        "state": "waiting",
        "problem": "The collector does not answer. The figures are kept; next try 14:06.",
        "last_sent_at": "2026-12-26T14:05:10Z",
        "last_answer": "503",
        "figures": 212,
        "without_names": false,
        "next_try_at": "2026-12-26T14:06:10Z",
        "tools": [
            {"agent": "claude", "sends_itself": true,
             "why": "settings.json: CLAUDE_CODE_ENABLE_TELEMETRY",
             "leaves": ["tokens", "cost"]},
            {"agent": "codex", "sends_itself": false,
             "why": "config.toml: no [otel] exporter",
             "leaves": []}
        ]
    })
}

#[test]
fn status_says_off() {
    let core = fake_core(|req| match req["method"].as_str() {
        Some("telemetry.status") => Reply::Result(json!({
            "state": "off", "figures": 0, "without_names": false, "tools": []
        })),
        _ => Reply::Error(METHOD_NOT_FOUND, "unknown method"),
    });
    let out = yard(&core.socket, &["telemetry", "status"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(
        stdout(&out).lines().any(|l| l == "Telemetry: off"),
        "{}",
        stdout(&out)
    );
    assert!(
        stdout(&out).contains("Last send: none yet"),
        "{}",
        stdout(&out)
    );
}

#[test]
fn status_shows_a_problem_and_the_tools() {
    let core = fake_core(|req| match req["method"].as_str() {
        Some("telemetry.status") => Reply::Result(status_with_a_problem()),
        _ => Reply::Error(METHOD_NOT_FOUND, "unknown method"),
    });
    let out = yard(&core.socket, &["telemetry", "status"]);
    let text = stdout(&out);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(text.contains("Telemetry: waiting"), "{text}");
    assert!(
        text.contains("Problem: The collector does not answer."),
        "{text}"
    );
    assert!(text.contains("212 figures"), "{text}");
    assert!(text.contains("the collector said 503"), "{text}");
    assert!(text.contains("Next try: 2026-12-26 14:06:10 UTC"), "{text}");
    let claude = text
        .lines()
        .find(|l| l.contains("claude"))
        .unwrap_or_default();
    assert!(claude.contains("sends its own"), "{text}");
    assert!(claude.contains("CLAUDE_CODE_ENABLE_TELEMETRY"), "{text}");
    assert!(claude.contains("leaves out: tokens, cost"), "{text}");
    let codex = text
        .lines()
        .find(|l| l.contains("codex"))
        .unwrap_or_default();
    assert!(codex.contains("does not send its own"), "{text}");
    assert!(codex.contains("leaves out: nothing"), "{text}");
}

#[test]
fn preview_prints_the_body_unchanged() {
    let body = r#"{"resourceMetrics":[{"scopeMetrics":[]}],"note":"é \u001b[0m"}"#;
    let core = fake_core(move |req| match req["method"].as_str() {
        Some("telemetry.preview") => Reply::Result(json!({"path": "/v1/metrics", "body": body})),
        _ => Reply::Error(METHOD_NOT_FOUND, "unknown method"),
    });
    let out = yard(&core.socket, &["telemetry", "preview"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), format!("{body}\n"));
}

#[test]
fn test_fails_with_the_collectors_answer() {
    let core = fake_core(|req| match req["method"].as_str() {
        Some("telemetry.test") => Reply::Result(json!({"ok": false, "answer": "401 Unauthorized"})),
        _ => Reply::Error(METHOD_NOT_FOUND, "unknown method"),
    });
    let out = yard(&core.socket, &["telemetry", "test"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(
        stdout(&out).contains("401 Unauthorized"),
        "{}",
        stdout(&out)
    );
    assert!(stderr(&out).contains("the test failed"), "{}", stderr(&out));
}

#[test]
fn an_older_core_is_said_plainly() {
    let core = fake_core(|_| Reply::Error(METHOD_NOT_FOUND, "unknown method"));
    for args in [
        &["telemetry", "status"][..],
        &["telemetry", "preview"][..],
        &["telemetry", "test"][..],
    ] {
        let out = yard(&core.socket, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", stderr(&out));
        assert_eq!(
            stderr(&out).trim_end(),
            "yard: This Switchyard has no telemetry.",
            "{args:?}"
        );
        assert!(stdout(&out).is_empty(), "{args:?}");
    }
}

#[test]
fn control_characters_are_removed_from_the_collectors_answer() {
    let core = fake_core(|req| match req["method"].as_str() {
        Some("telemetry.test") => Reply::Result(json!({
            "ok": true,
            "answer": "200 hello\u{1b}[31m red\u{7}\u{0}"
        })),
        _ => Reply::Error(METHOD_NOT_FOUND, "unknown method"),
    });
    let out = yard(&core.socket, &["telemetry", "test"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), "200 hello[31m red\n");
}
