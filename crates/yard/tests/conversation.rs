//! `yard conversation`: the messages of a stopped OpenCode session, read from OpenCode's own
//! server. The server is the stand-in fake-opencode.py, run through a small script that sets its
//! switches, since the command gives the server an empty environment.

use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const FAKE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/fake-opencode/fake-opencode.py"
);
const SESSION: &str = "ses_0123456789abcdef0123456789abcdef";
const OTHER_SESSION: &str = "ses_fedcba9876543210fedcba9876543210";
const EXIT_FAILURE: i32 = 1;
const EXIT_UNKNOWN_SESSION: i32 = 4;
const EXIT_STOPPED: i32 = 128 + libc::SIGTERM;

/// A folder with the program to give `--opencode`, and the stand-in's records in it.
struct Rig {
    dir: tempfile::TempDir,
    program: PathBuf,
}

impl Rig {
    /// `switches` are the names after `FAKE_OPENCODE_`, set for the stand-in.
    fn new(switches: &[(&str, &str)]) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("record")).unwrap();
        let mut script = format!(
            "#!/bin/sh\nexport FAKE_OPENCODE_RECORD='{}'\nexport FAKE_OPENCODE_MAX_AGE=90\n",
            dir.path().join("record").display()
        );
        for (name, value) in switches {
            script += &format!("export FAKE_OPENCODE_{name}='{value}'\n");
        }
        script += &format!("exec '{FAKE}' \"$@\"\n");
        let program = dir.path().join("opencode");
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        Rig { dir, program }
    }

    /// The stand-in's database: the session SESSION with these messages, as a real one keeps them.
    fn seed(&self, messages: &[Value]) {
        let database = json!({
            "sessions": {SESSION: {"id": SESSION}},
            "messages": {SESSION: messages},
            "inbox": {},
        });
        fs::write(self.records().join("db.json"), database.to_string()).unwrap();
    }

    fn records(&self) -> PathBuf {
        self.dir.path().join("record")
    }

    fn command(&self, session: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yard"));
        command
            .args(["conversation", "--opencode"])
            .arg(&self.program)
            .args(["--id", session])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.dir.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, session: &str) -> Output {
        self.command(session).output().unwrap()
    }

    /// What the stand-in's server recorded at its start: its pid and its environment.
    fn server(&self) -> Option<Value> {
        let records = fs::read_to_string(self.records().join("processes.jsonl")).ok()?;
        records
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .find(|record| record["face"] == "serve")
    }

    fn server_pid(&self) -> i32 {
        self.server().expect("the server started")["pid"]
            .as_i64()
            .unwrap() as i32
    }

    fn password(&self) -> String {
        self.server().expect("the server started")["env"]["OPENCODE_PASSWORD"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn message_requests(&self) -> usize {
        let requests = fs::read_to_string(self.records().join("requests.jsonl")).unwrap();
        requests
            .lines()
            .filter(|line| line.contains("/message"))
            .count()
    }
}

fn user_message(index: i64) -> Value {
    json!({
        "id": format!("msg_{index}"),
        "type": "user",
        "text": format!("line {index}"),
        "time": {"created": 1_798_287_111_496i64 + index},
    })
}

fn lines_of(output: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(output)
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect()
}

/// Runs the command, and kills it when it does not end within `limit`.
fn run_within(rig: &Rig, session: &str, limit: Duration) -> Output {
    let mut child = rig.command(session).spawn().unwrap();
    let end = Instant::now() + limit;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            panic!("yard conversation did not end within {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    child.wait_with_output().unwrap()
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

fn wait_until_gone(pid: i32) {
    let end = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        assert!(Instant::now() < end, "the server {pid} is still running");
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn a_conversation_of_two_pages_is_printed_whole() {
    let rig = Rig::new(&[]);
    let messages: Vec<Value> = (0..250).map(user_message).collect();
    rig.seed(&messages);

    let output = rig.run(SESSION);

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let entries = lines_of(&output.stdout);
    assert_eq!(entries.len(), 250);
    assert_eq!(entries[0]["text"], "line 0");
    assert_eq!(entries[249]["text"], "line 249");
    assert!(entries.iter().all(|entry| entry["who"] == "owner"));
}

#[test]
fn an_unknown_session_is_exit_4() {
    let rig = Rig::new(&[]);
    rig.seed(&[user_message(0)]);

    let output = rig.run(OTHER_SESSION);

    assert_eq!(output.status.code(), Some(EXIT_UNKNOWN_SESSION));
    assert!(output.stdout.is_empty());
}

#[test]
fn the_server_is_gone_afterwards() {
    let rig = Rig::new(&[]);
    rig.seed(&[user_message(0)]);

    let output = rig.run(SESSION);

    assert_eq!(output.status.code(), Some(0));
    wait_until_gone(rig.server_pid());
}

#[test]
fn the_password_is_in_no_output() {
    let rig = Rig::new(&[]);
    rig.seed(&[user_message(0)]);

    let read = rig.run(SESSION);
    let password = rig.password();
    let unknown = rig.run(OTHER_SESSION);

    for output in [read, unknown] {
        for stream in [&output.stdout, &output.stderr] {
            let text = String::from_utf8_lossy(stream);
            assert!(!text.contains(&password));
            assert!(!text.contains("127.0.0.1"));
        }
    }
}

#[test]
fn a_cursor_that_repeats_fails_the_reading() {
    let rig = Rig::new(&[("REPEAT_CURSOR", "1")]);
    rig.seed(&(0..3).map(user_message).collect::<Vec<_>>());

    let output = run_within(&rig, SESSION, Duration::from_secs(20));

    assert_eq!(output.status.code(), Some(EXIT_FAILURE));
    assert_eq!(rig.message_requests(), 2);
}

#[test]
fn a_sigterm_ends_the_reading_and_the_server() {
    // The stand-in waits this long before it listens, so the term comes while the server starts.
    let rig = Rig::new(&[("LISTEN_AFTER", "30")]);
    rig.seed(&[user_message(0)]);
    let mut child = rig.command(SESSION).spawn().unwrap();
    let started = Instant::now() + Duration::from_secs(10);
    while rig.server().is_none() {
        assert!(Instant::now() < started, "the server did not start");
        std::thread::sleep(Duration::from_millis(25));
    }

    // SAFETY: the child is our own process, still running.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let status = child.wait().unwrap();

    assert_eq!(status.code(), Some(EXIT_STOPPED));
    wait_until_gone(rig.server_pid());
}
