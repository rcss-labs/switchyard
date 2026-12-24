//! `yard plan` as an agent runs it: the plan on stdin, the words on stdout and stderr.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Stdio};

/// (stdout, stderr, the exit code)
fn yard(socket: &Path, args: &[&str], input: &str) -> (String, String, Option<i32>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yard"))
        .arg("--socket")
        .arg(socket)
        .arg("plan")
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("SWITCHYARD_SESSION_ID", "s-1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // It may end before it has read everything.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let done = child.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(done.stdout), text(done.stderr), done.status.code())
}

/// A Core that answers one request with `answer`, and what it was asked.
fn core(socket: &Path, answer: Value) -> std::thread::JoinHandle<Value> {
    let listener = UnixListener::bind(socket).unwrap();
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        let request: Value = serde_json::from_str(&line).unwrap();
        let mut answer = answer;
        answer["jsonrpc"] = json!("2.0");
        answer["id"] = request["id"].clone();
        writeln!(&stream, "{answer}").unwrap();
        request
    })
}

#[test]
fn plan_set_prints_the_reason_and_ends_with_two() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let place = "groups[0].goals[0].steps[1].title";
    let said = core(
        &socket,
        json!({"error": {"code": -32602, "message": "no", "data":
            {"path": place, "reason": "at most 200 characters"}}}),
    );
    let (out, err, code) = yard(&socket, &["set"], r#"{"groups": []}"#);
    assert_eq!((out.as_str(), code), ("", Some(2)), "{err}");
    assert!(err.contains(place) && err.contains("at most 200"), "{err}");
    let asked = said.join().unwrap();
    assert_eq!(asked["method"], "plan.report");
    assert_eq!(
        asked["params"],
        json!({"session_id": "s-1", "plan": {"groups": []}})
    );

    // What is not JSON never reaches Core.
    let (_, err, code) = yard(&dir.path().join("none"), &["set"], "{\"groups\": [}");
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("line 1"), "{err}");
    let long = format!("\"{}\"", "x".repeat(2 * 1024 * 1024));
    let (_, err, code) = yard(&dir.path().join("none"), &["set"], &long);
    assert_eq!(code, Some(2), "{err}");
    assert!(err.contains("2 MB"), "{err}");
}

#[test]
fn an_older_core_is_said_and_ends_with_zero() {
    for args in [&["set"][..], &["step", "a", "done"], &["show"]] {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("core.sock");
        let unknown = json!({"error": {"code": -32601, "message": "unknown method"}});
        let said = core(&socket, unknown);
        let (out, err, code) = yard(&socket, args, "{}");
        assert_eq!(code, Some(0), "{args:?}: {err}");
        assert!(out.contains("does not keep plans"), "{args:?}: {out}");
        said.join().unwrap();
    }
}

#[test]
fn a_step_and_the_plan_go_to_core_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let said = core(&socket, json!({"result": {}}));
    let args = [
        "step",
        "tests",
        "waiting",
        "--waiting-for",
        "you",
        "--note",
        "Which bucket?",
    ];
    let (_, err, code) = yard(&socket, &args, "");
    assert_eq!(code, Some(0), "{err}");
    let asked = said.join().unwrap();
    assert_eq!(asked["method"], "plan.step");
    assert_eq!(
        asked["params"],
        json!({"session_id": "s-1", "id": "tests", "state": "waiting",
            "waiting_for": "you", "note": "Which bucket?"})
    );
    let (_, err, code) = yard(&socket, &["step", "tests", "finished"], "");
    assert_eq!(code, Some(2), "{err}");

    let socket = dir.path().join("show.sock");
    let said = core(&socket, json!({"result": {"plan": {"groups": []}}}));
    let (out, err, code) = yard(&socket, &["show"], "");
    assert_eq!(code, Some(0), "{err}");
    let shown: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(shown, json!({"groups": []}));
    assert_eq!(said.join().unwrap()["method"], "plan.show");
}

#[test]
fn a_plan_without_steps_is_said_to_be_taken_back() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let said = core(&socket, json!({"result": {"steps": 0}}));
    let (out, err, code) = yard(&socket, &["set"], r#"{"groups": []}"#);
    assert_eq!(code, Some(0), "{err}");
    assert!(out.contains("taken back"), "{out}");
    said.join().unwrap();
}
