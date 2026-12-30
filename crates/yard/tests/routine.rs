//! `yard routine` as an agent runs it: what it sends is a proposal and nothing else.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};

#[test]
fn add_and_change_only_propose_and_name_nobody() {
    for (args, id) in [
        (&["add"][..], json!(null)),
        (&["change", "r-1"], json!("r-1")),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("core.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let core = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let asked: Value = serde_json::from_str(&line).unwrap();
            let answer = json!({"jsonrpc": "2.0", "id": asked["id"], "result": {"id": "r-1"}});
            writeln!(&stream, "{answer}").unwrap();
            asked
        });
        let mut child = Command::new(env!("CARGO_BIN_EXE_yard"))
            .arg("--socket")
            .arg(&socket)
            .arg("routine")
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("SWITCHYARD_SESSION_ID", "s-1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let routine = json!({"name": "Disk watch"});
        let stdin = child.stdin.take().unwrap();
        writeln!(&stdin, "{routine}").unwrap();
        drop(stdin);
        let done = child.wait_with_output().unwrap();
        assert_eq!(done.status.code(), Some(0));
        let out = String::from_utf8(done.stdout).unwrap();
        assert!(out.contains("until the user approves"), "{out}");
        let asked = core.join().unwrap();
        assert_eq!(asked["method"], "routines.propose");
        assert_eq!(asked["params"], json!({"id": id, "routine": routine}));
    }
}
