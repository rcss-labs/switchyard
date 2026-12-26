//! The stand-in for OpenCode (`fixtures/fake-opencode`), as `yard run`'s tests drive it: its
//! server, its screen, and the switches for failures.

use base64::Engine as _;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

const PASSWORD: &str = "pw-invented";
const OURS: &str = "ses_0123456789abcdef0123456789abcdef";

fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-opencode/fake-opencode.py")
}

fn command(record: &tempfile::TempDir, switches: &[(&str, &str)]) -> Command {
    let mut command = Command::new(program());
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("OPENCODE_PASSWORD", PASSWORD)
        .env("FAKE_OPENCODE_RECORD", record.path())
        .envs(switches.iter().copied());
    command
}

fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !cond() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The first line a process prints, however long it takes it to say nothing.
fn first_line(child: &mut Child) -> String {
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(out).read_line(&mut line);
        let _ = tx.send(line);
    });
    rx.recv_timeout(Duration::from_secs(10))
        .expect("the stand-in said nothing")
}

/// A process of the stand-in that is killed when the test ends.
struct Running(Child);

impl Running {
    fn exit(&mut self) -> std::process::ExitStatus {
        let mut status = None;
        wait_until("the stand-in to end", || {
            status = self.0.try_wait().unwrap();
            status.is_some()
        });
        status.unwrap()
    }

    fn terminate(&self) {
        // SAFETY: the child is ours and not yet waited for.
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    process: Running,
    address: String,
    record: tempfile::TempDir,
}

impl Server {
    fn start(switches: &[(&str, &str)]) -> Server {
        Server::start_in(tempfile::tempdir().unwrap(), switches)
    }

    fn start_in(record: tempfile::TempDir, switches: &[(&str, &str)]) -> Server {
        let mut child = command(&record, switches)
            .args(["serve", "--hostname", "127.0.0.1", "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let line = first_line(&mut child);
        let address = line.trim().rsplit('/').next().unwrap().to_owned();
        assert!(address.starts_with("127.0.0.1:"), "it said {line:?}");
        Server {
            process: Running(child),
            address,
            record,
        }
    }

    fn open(&self, method: &str, path: &str, password: &str, body: &str) -> BufReader<TcpStream> {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let basic =
            base64::engine::general_purpose::STANDARD.encode(format!("opencode:{password}"));
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Basic {basic}\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        BufReader::new(stream)
    }

    fn call(&self, method: &str, path: &str, body: &str) -> (u16, Value) {
        self.call_as(PASSWORD, method, path, body)
    }

    fn call_as(&self, password: &str, method: &str, path: &str, body: &str) -> (u16, Value) {
        let mut reader = self.open(method, path, password, body);
        let (status, headers) = head(&mut reader);
        let length = headers
            .iter()
            .find_map(|h| h.strip_prefix("content-length: "))
            .map_or(0, |n| n.parse().unwrap());
        let mut raw = vec![0; length];
        reader.read_exact(&mut raw).unwrap();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    fn get(&self, path: &str) -> Value {
        let (status, body) = self.call("GET", path, "");
        assert_eq!(status, 200, "GET {path}: {body}");
        body["data"].clone()
    }

    fn session(&self, id: &str) -> (u16, Value) {
        self.call("POST", "/api/session", &json!({ "id": id }).to_string())
    }

    fn prompt(&self, id: &str) {
        let path = format!("/api/session/{id}/prompt");
        assert_eq!(self.call("POST", &path, r#"{"text":"hello"}"#).0, 200);
    }

    fn reply(&self, session: &str, request: &str, body: &str) -> u16 {
        let path = format!("/api/session/{session}/permission/{request}/reply");
        self.call("POST", &path, body).0
    }

    fn events(&self, query: &str) -> Events {
        let mut reader = self.open("GET", &format!("/api/event{query}"), PASSWORD, "");
        let (status, headers) = head(&mut reader);
        assert_eq!(status, 200);
        assert!(headers.contains(&"transfer-encoding: chunked".to_owned()));
        let mut events = Events {
            reader,
            text: String::new(),
        };
        assert_eq!(events.next().unwrap()["type"], "server.connected");
        events
    }

    fn records(&self, file: &str) -> Vec<Value> {
        std::fs::read_to_string(self.record.path().join(file))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

fn head(reader: &mut BufReader<TcpStream>) -> (u16, Vec<String>) {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        lines.push(line.trim().to_ascii_lowercase());
    }
    let status = lines[0].split(' ').nth(1).unwrap().parse().unwrap();
    (status, lines)
}

struct Events {
    reader: BufReader<TcpStream>,
    text: String,
}

impl Events {
    /// The next event, or `None` when the stream was cut.
    fn next(&mut self) -> Option<Value> {
        loop {
            if let Some(end) = self.text.find("\n\n") {
                let event: String = self.text.drain(..end + 2).collect();
                let data = event.trim().strip_prefix("data: ").unwrap();
                return Some(serde_json::from_str(data).unwrap());
            }
            let mut size = String::new();
            if self.reader.read_line(&mut size).unwrap() == 0 {
                return None;
            }
            let size = usize::from_str_radix(size.trim(), 16).unwrap();
            let mut chunk = vec![0; size + 2];
            self.reader.read_exact(&mut chunk).unwrap();
            self.text
                .push_str(std::str::from_utf8(&chunk[..size]).unwrap());
        }
    }

    /// Reads up to and including the next event of this type.
    fn until(&mut self, kind: &str) -> Value {
        loop {
            let event = self.next().expect(kind);
            if event["type"] == kind {
                return event;
            }
        }
    }

    fn says_nothing(&mut self) -> bool {
        let socket = self.reader.get_ref();
        socket
            .set_read_timeout(Some(Duration::from_millis(400)))
            .unwrap();
        let quiet = self.text.is_empty() && self.reader.fill_buf().is_err();
        self.reader
            .get_ref()
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        quiet
    }
}

#[test]
fn the_stand_in_refuses_a_wrong_password() {
    let server = Server::start(&[]);
    for path in ["/api/info", "/api/session/active", "/api/event"] {
        assert_eq!(server.call_as("wrong", "GET", path, "").0, 401, "{path}");
    }
    assert_eq!(server.call("GET", "/api/info", "").0, 200);
    let started = &server.records("processes.jsonl")[0];
    assert_eq!(started["face"], "serve");
    assert_eq!(started["argv"][0], "serve");
    assert_eq!(started["env"]["OPENCODE_PASSWORD"], PASSWORD);
}

#[test]
fn a_session_takes_our_id_and_refuses_one_without_ses() {
    let server = Server::start(&[("FAKE_OPENCODE_CASE", "turn")]);
    let (status, error) = server.session("11111111-2222");
    assert_eq!(status, 400);
    assert!(error["message"].as_str().unwrap().contains("\"ses\""));
    let mut events = server.events("");
    let (status, made) = server.session(OURS);
    assert_eq!((status, &made["data"]["id"]), (200, &json!(OURS)));
    assert_eq!(events.until("session.created")["data"]["sessionID"], OURS);
    assert_eq!(server.session(OURS), (200, made));
    assert!(events.says_nothing());
    assert_eq!(
        server.call("GET", "/api/session/ses_none", "").1["_tag"],
        "SessionNotFoundError"
    );
}

#[test]
fn a_recording_is_sent_in_order_and_waits_for_its_reply() {
    let server = Server::start(&[("FAKE_OPENCODE_CASE", "permission_api")]);
    server.session(OURS);
    assert_eq!(
        server.get(&format!("/api/session/{OURS}/message")),
        json!([])
    );
    let mut events = server.events("");
    server.prompt(OURS);
    let recorded = include_str!("fixtures/opencode/permission_api.jsonl");
    let wanted: Vec<String> = recorded
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .skip(2)
        .map(|event| event["type"].as_str().unwrap().to_owned())
        .collect();
    let mut seen = Vec::new();
    let asked = loop {
        let event = events.next().unwrap();
        seen.push(event["type"].as_str().unwrap().to_owned());
        if event["type"] == "permission.asked" {
            break event["data"].clone();
        }
    };
    assert_eq!(seen, wanted[..seen.len()]);
    assert_eq!(asked["sessionID"], OURS);
    assert!(events.says_nothing(), "it did not wait");
    assert_eq!(
        server.get("/api/session/active"),
        json!({ OURS: { "type": "running" } })
    );
    let open = server.get(&format!("/api/session/{OURS}/permission"));
    assert_eq!(open, json!([asked]));

    let request = asked["id"].as_str().unwrap();
    assert_eq!(server.reply(OURS, request, r#"{"decision":"always"}"#), 204);
    // The event says what was posted, not what the trial had posted.
    let replied = events.until("permission.replied");
    assert_eq!(replied["data"]["reply"], "always");
    events.until("session.execution.succeeded");
    assert!(events.says_nothing(), "one turn for one prompt");
    assert_eq!(server.get("/api/session/active"), json!({}));
    let told = server.get(&format!("/api/session/{OURS}"));
    assert_eq!(told["outcome"], "succeeded");
    assert_eq!(told["tokens"]["input"], 1800);
    assert!(told["time"]["idle"].is_number());
    let messages = server.get(&format!("/api/session/{OURS}/message"));
    assert_eq!(messages[0]["type"], "user");
    assert_eq!(messages[0]["text"], "hello");

    server.prompt(OURS);
    events.until("permission.asked");
}

#[test]
fn a_reply_is_recorded_with_its_request() {
    let server = Server::start(&[("FAKE_OPENCODE_CASE", "permission_api")]);
    server.session(OURS);
    let mut events = server.events("");
    server.prompt(OURS);
    let asked = events.until("permission.asked");
    let request = asked["data"]["id"].as_str().unwrap();
    assert_eq!(server.reply(OURS, request, r#"{"reply":"once"}"#), 400);
    assert_eq!(
        server.reply(OURS, "per_none", r#"{"decision":"once"}"#),
        404
    );
    assert_eq!(server.reply(OURS, request, r#"{"decision":"once"}"#), 204);
    assert_eq!(server.reply(OURS, request, r#"{"decision":"once"}"#), 404);
    let posted: Vec<Value> = server
        .records("requests.jsonl")
        .into_iter()
        .filter(|r| r["path"].as_str().unwrap().ends_with("/reply"))
        .collect();
    assert_eq!(posted.len(), 4);
    assert_eq!(posted[2]["method"], "POST");
    assert_eq!(
        posted[2]["path"],
        format!("/api/session/{OURS}/permission/{request}/reply")
    );
    assert_eq!(posted[2]["body"], r#"{"decision":"once"}"#);
    assert_eq!(posted[2]["status"], 204);
}

#[test]
fn a_child_asks_while_its_parent_has_ended() {
    let server = Server::start(&[("FAKE_OPENCODE_CASE", "child")]);
    server.session(OURS);
    let mut events = server.events("");
    server.prompt(OURS);
    let made = events.until("session.created");
    assert_eq!(made["data"]["parentID"], OURS);
    let child = made["data"]["sessionID"].as_str().unwrap().to_owned();
    let asked = events.until("permission.asked");
    assert_eq!(asked["data"]["sessionID"], child.as_str());
    assert_eq!(
        server.get("/api/session/active"),
        json!({ &child: { "type": "running" } })
    );
    assert_eq!(
        server.get(&format!("/api/session/{OURS}/permission")),
        json!([])
    );
    let children = server.get(&format!("/api/session?parentID={OURS}"));
    assert_eq!(children[0]["id"], child.as_str());
    assert_eq!(children[0]["parentID"], OURS);
    let request = asked["data"]["id"].as_str().unwrap();
    assert_eq!(server.reply(OURS, request, r#"{"decision":"once"}"#), 404);
    assert_eq!(server.reply(&child, request, r#"{"decision":"once"}"#), 204);
    events.until("session.execution.succeeded");
    events.until("session.execution.succeeded");
    assert_eq!(server.get("/api/session/active"), json!({}));
}

#[test]
fn a_stream_gets_the_types_it_names_and_nothing_again() {
    let server = Server::start(&[("FAKE_OPENCODE_CASE", "turn")]);
    server.session(OURS);
    let mut two =
        server.events("?types=session.execution.started&types=session.execution.succeeded");
    // two names with a comma are one name that nothing has
    let comma = "/api/event?types=session.execution.started,session.execution.succeeded";
    assert_eq!(server.call("GET", comma, "").0, 400);
    server.prompt(OURS);
    assert_eq!(two.next().unwrap()["type"], "session.execution.started");
    assert_eq!(two.next().unwrap()["type"], "session.execution.succeeded");
    assert!(server.events("").says_nothing());
}

#[test]
fn a_stream_refuses_a_type_that_the_real_one_refuses() {
    let server = Server::start(&[]);
    for name in ["server.connected", "session.idle"] {
        let path = format!("/api/event?types=session.execution.started&types={name}");
        assert_eq!(server.call("GET", &path, "").0, 400, "{name}");
    }
}

/// The screen, its input and the file with what it was started with.
fn screen(server: &Server, switches: &[(&str, &str)]) -> (Running, ChildStdin) {
    let url = format!("http://{}", server.address);
    let mut child = command(&server.record, switches)
        .args(["--server", &url, "--session", OURS])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let line = first_line(&mut child);
    assert!(line.contains("fake-opencode"), "it said {line:?}");
    let input = child.stdin.take().unwrap();
    (Running(child), input)
}

#[test]
fn the_screen_records_itself_prompts_and_answers() {
    let server = Server::start(&[("FAKE_OPENCODE_CASE", "permission_screen")]);
    server.session(OURS);
    let mut events = server.events("");
    let (mut process, mut input) = screen(&server, &[]);
    let started = &server.records("processes.jsonl")[1];
    assert_eq!(started["face"], "screen");
    assert_eq!(started["argv"][3], OURS);
    assert_eq!(started["env"]["OPENCODE_PASSWORD"], PASSWORD);

    writeln!(input, "prompt").unwrap();
    events.until("permission.asked");
    assert!(events.says_nothing());
    writeln!(input, "answer").unwrap();
    events.until("permission.replied");
    events.until("session.execution.succeeded");
    assert_eq!(
        server.get(&format!("/api/session/{OURS}/permission")),
        json!([])
    );
    process.terminate();
    assert_eq!(process.exit().signal(), Some(libc::SIGTERM));
}

#[test]
fn the_screen_refuses_a_prompt_argument_and_takes_standalone() {
    let record = tempfile::tempdir().unwrap();
    let prompts: [&[&str]; 2] = [&["--prompt", "hello"], &["--prompt=hello"]];
    for prompt in prompts {
        let mut refused = Running(
            command(&record, &[])
                .args(["--standalone", "--session", OURS])
                .args(prompt)
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        assert_eq!(refused.exit().code(), Some(1), "{prompt:?}");
    }
    let mut alone = Running(
        command(&record, &[])
            .args(["--standalone", "--session", OURS])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    first_line(&mut alone.0);
    std::thread::sleep(Duration::from_millis(200));
    assert!(alone.0.try_wait().unwrap().is_none(), "it waits");
}

#[test]
fn each_failure_switch_does_what_it_says() {
    let spawn = |record: &tempfile::TempDir, switch: (&str, &str)| {
        Running(
            command(record, &[switch])
                .args(["serve", "--hostname", "127.0.0.1", "--port", "0"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        )
    };

    // never listens
    let record = tempfile::tempdir().unwrap();
    let mut never = spawn(&record, ("FAKE_OPENCODE_NEVER_LISTENS", "1"));
    std::thread::sleep(Duration::from_millis(700));
    assert!(never.0.try_wait().unwrap().is_none());
    never.terminate();
    never.exit();
    let mut said = String::new();
    never
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert_eq!(said, "");

    // listens after a while
    let before = Instant::now();
    let late = Server::start(&[("FAKE_OPENCODE_LISTEN_AFTER", "0.7")]);
    assert!(before.elapsed() >= Duration::from_millis(700));
    assert_eq!(late.call("GET", "/api/info", "").0, 200);

    // answers 401
    let locked = Server::start(&[("FAKE_OPENCODE_401", "1")]);
    assert_eq!(locked.call("GET", "/api/info", "").0, 401);

    // exits at the first start only
    let record = tempfile::tempdir().unwrap();
    let mut first = spawn(&record, ("FAKE_OPENCODE_FIRST_START_FAILS", "1"));
    assert_eq!(first.exit().code(), Some(1));
    let second = Server::start_in(record, &[("FAKE_OPENCODE_FIRST_START_FAILS", "1")]);
    assert_eq!(second.call("GET", "/api/info", "").0, 200);

    // cuts the stream once, and what follows is lost
    let cut = Server::start(&[
        ("FAKE_OPENCODE_CASE", "turn"),
        ("FAKE_OPENCODE_CUT_AFTER", "3"),
        ("FAKE_OPENCODE_STREAM_DOWN", "0.5"),
    ]);
    cut.session(OURS);
    let mut events = cut.events("");
    cut.prompt(OURS);
    for _ in 0..3 {
        assert!(events.next().is_some());
    }
    assert_eq!(events.next(), None);
    assert_eq!(cut.call("GET", "/api/event", "").0, 503);
    wait_until("the turn to end", || {
        cut.get(&format!("/api/session/{OURS}"))["outcome"] == "succeeded"
    });
    std::thread::sleep(Duration::from_millis(600));
    assert!(cut.events("").says_nothing());

    // exits after K events, with no end of the turn
    let mut dies = Server::start(&[
        ("FAKE_OPENCODE_CASE", "turn"),
        ("FAKE_OPENCODE_EXIT_AFTER", "14"),
    ]);
    dies.session(OURS);
    let mut events = dies.events("");
    dies.prompt(OURS);
    let mut kinds = Vec::new();
    while let Some(event) = events.next() {
        kinds.push(event["type"].as_str().unwrap().to_owned());
    }
    assert_eq!(kinds.len(), 14);
    assert!(!kinds.contains(&"session.execution.succeeded".to_owned()));
    assert_eq!(dies.process.exit().code(), Some(1));

    // ends on SIGTERM, saying nothing
    let mut stopped = Server::start(&[("FAKE_OPENCODE_CASE", "permission_api")]);
    stopped.session(OURS);
    let mut events = stopped.events("");
    stopped.prompt(OURS);
    events.until("permission.asked");
    stopped.process.terminate();
    assert_eq!(events.next(), None);
    assert_eq!(stopped.process.exit().signal(), Some(libc::SIGTERM));
    assert_eq!(stopped.records("signals.jsonl")[0]["face"], "serve");

    // ignores SIGTERM
    let mut deaf = Server::start(&[("FAKE_OPENCODE_IGNORE_TERM", "serve")]);
    deaf.process.terminate();
    wait_until("the signal", || deaf.records("signals.jsonl").len() == 1);
    assert_eq!(deaf.call("GET", "/api/info", "").0, 200);
    assert!(deaf.process.0.try_wait().unwrap().is_none());
    let (mut deaf_screen, _input) = screen(&deaf, &[("FAKE_OPENCODE_IGNORE_TERM", "screen")]);
    deaf_screen.terminate();
    std::thread::sleep(Duration::from_millis(300));
    assert!(deaf_screen.0.try_wait().unwrap().is_none());
}

#[test]
fn a_recording_of_a_tests_own_is_sent_as_it_is_and_totals_last() {
    let record = tempfile::tempdir().unwrap();
    let case = record.path().join("own.jsonl");
    std::fs::write(
        &case,
        concat!(
            r#"{"type":"session.usage.updated","data":{"sessionID":"ses_a","cost":0.5,"tokens":{"input":7}}}"#,
            "\nnot json\n",
        ),
    )
    .unwrap();
    let case = case.to_str().unwrap().to_owned();
    let first = Server::start_in(record, &[("FAKE_OPENCODE_CASE", &case)]);
    first.session(OURS);
    let mut reader = first.open("GET", "/api/event", PASSWORD, "");
    head(&mut reader);
    first.prompt(OURS);
    let mut line = String::new();
    while line != "data: not json\n" {
        line.clear();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
    }
    // A new server keeps the sessions, their messages and totals, as the database does.
    let Server {
        process, record, ..
    } = first;
    drop(process);
    let second = Server::start_in(record, &[]);
    let told = second.get(&format!("/api/session/{OURS}"));
    assert_eq!(
        (&told["cost"], &told["tokens"]["input"]),
        (&json!(0.5), &json!(7))
    );
    let messages = second.get(&format!("/api/session/{OURS}/message"));
    assert_eq!(messages.as_array().unwrap().len(), 1);
}

/// One turn of `permission_api`, the permission answered with `body`: the events after the answer.
fn after_the_answer(body: &str, turns_before: usize) -> Vec<Value> {
    let server = Server::start(&[("FAKE_OPENCODE_CASE", "permission_api")]);
    server.session(OURS);
    let mut events = server.events("");
    for _ in 0..=turns_before {
        server.prompt(OURS);
        let asked = events.until("permission.asked");
        let request = asked["data"]["id"].as_str().unwrap().to_owned();
        if allow_first(turns_before, &server) {
            assert_eq!(server.reply(OURS, &request, r#"{"decision":"once"}"#), 204);
            events.until("session.execution.succeeded");
            continue;
        }
        assert_eq!(server.reply(OURS, &request, body), 204);
        let mut after = Vec::new();
        loop {
            let event = events.next().unwrap();
            let kind = event["type"].as_str().unwrap().to_owned();
            after.push(event);
            if kind.starts_with("session.execution.") {
                assert_eq!(after[0]["type"], "permission.replied");
                assert_eq!(after[0]["data"]["requestID"], request.as_str());
                assert!(after
                    .iter()
                    .all(|e| e["data"]["sessionID"].as_str().is_none_or(|id| id == OURS)));
                assert_eq!(server.get("/api/session/active"), json!({}));
                return after;
            }
        }
    }
    unreachable!()
}

/// Whether this is a turn to pass by allowing it: every prompt before the one under test.
fn allow_first(turns_before: usize, server: &Server) -> bool {
    server
        .records("requests.jsonl")
        .iter()
        .filter(|r| r["path"].as_str().unwrap().ends_with("/prompt"))
        .count()
        <= turns_before
}

fn find<'a>(events: &'a [Value], kind: &str) -> &'a Value {
    events.iter().find(|e| e["type"] == kind).expect(kind)
}

#[test]
fn a_reject_without_a_message_ends_the_turn_and_with_one_it_goes_on() {
    // The first turn was recorded as allowed: a reject there has the other ending too.
    for turns_before in [0, 1, 2] {
        let bare = after_the_answer(r#"{"decision":"reject"}"#, turns_before);
        assert_eq!(bare[0]["data"]["reply"], "reject");
        assert_eq!(
            find(&bare, "session.tool.failed")["data"]["error"]["type"],
            "aborted"
        );
        assert_eq!(
            bare.last().unwrap()["type"],
            "session.execution.interrupted"
        );

        let said = after_the_answer(
            r#"{"decision":"reject","message":"The owner said no."}"#,
            turns_before,
        );
        let failed = &find(&said, "session.tool.failed")["data"]["error"];
        assert_eq!(failed["type"], "permission.rejected");
        assert_eq!(failed["message"], "The owner said no.");
        assert_eq!(said.last().unwrap()["type"], "session.execution.succeeded");
    }
}

#[test]
fn a_child_refused_without_a_message_ends_interrupted() {
    let server = Server::start(&[("FAKE_OPENCODE_CASE", "child")]);
    server.session(OURS);
    let mut events = server.events("");
    server.prompt(OURS);
    let asked = events.until("permission.asked");
    let child = asked["data"]["sessionID"].as_str().unwrap().to_owned();
    let request = asked["data"]["id"].as_str().unwrap();
    assert_eq!(
        server.reply(&child, request, r#"{"decision":"reject"}"#),
        204
    );
    let ended = events.until("session.execution.interrupted");
    assert_eq!(ended["data"]["sessionID"], child.as_str());
    // what the recording holds for the parent still comes
    let parent = events.until("session.execution.succeeded");
    assert_eq!(parent["data"]["sessionID"], OURS);
}

#[test]
fn an_event_with_a_missing_field_is_sent_and_the_play_goes_on() {
    let record = tempfile::tempdir().unwrap();
    let case = record.path().join("own.jsonl");
    let broken = [
        r#"{"type":"permission.asked","data":{"sessionID":"ses_a"}}"#,
        r#"{"type":"form.created","data":{"sessionID":"ses_a"}}"#,
        r#"{"type":"permission.replied","data":{}}"#,
        r#"{"type":"form.replied"}"#,
        r#"{"type":"session.inbox.enqueued","data":{"sessionID":"ses_a"}}"#,
        r#"{"type":"session.execution.started","data":{}}"#,
        r#"{"type":"session.created","data":7}"#,
        "7",
        r#"{"type":"session.execution.succeeded","data":{"sessionID":"ses_a"}}"#,
    ];
    std::fs::write(&case, broken.join("\n")).unwrap();
    let case = case.to_str().unwrap().to_owned();
    let server = Server::start_in(record, &[("FAKE_OPENCODE_CASE", &case)]);
    server.session(OURS);
    let mut reader = server.open("GET", "/api/event", PASSWORD, "");
    head(&mut reader);
    server.prompt(OURS);
    let mut sent = 0;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).unwrap(), 0);
        if line.starts_with("data: ") && !line.contains("server.connected") {
            sent += 1;
        }
        if line.contains("session.execution.succeeded") {
            break;
        }
    }
    assert_eq!(sent, broken.len());
    assert_eq!(server.get("/api/session/active"), json!({}));
}

#[test]
fn only_the_loopback_address_is_served() {
    let record = tempfile::tempdir().unwrap();
    let others: [&[&str]; 3] = [
        &["--hostname", "0.0.0.0"],
        &["--hostname=0.0.0.0"],
        &["--hostname", "localhost"],
    ];
    for hostname in others {
        let mut refused = Running(
            command(&record, &[])
                .args(["serve", "--port", "0"])
                .args(hostname)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        );
        assert_eq!(refused.exit().code(), Some(1), "{hostname:?}");
    }
}

/// The process group of a process, `None` when it is gone or only waits to be collected.
fn group(pid: i32) -> Option<i32> {
    let out = Command::new("ps")
        .args(["-o", "stat=,pgid=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let mut words = text.split_whitespace();
    let state = words.next()?;
    let pgid = words.next()?.parse().unwrap();
    (!state.starts_with('Z')).then_some(pgid)
}

#[test]
fn a_child_of_the_server_is_in_its_group() {
    for (kind, survives) in [("1", false), ("deaf", true)] {
        let mut server = Server::start(&[("FAKE_OPENCODE_CHILD", kind)]);
        let child = server.records("processes.jsonl")[1].clone();
        assert_eq!(child["face"], "child");
        let pid = child["pid"].as_i64().unwrap() as i32;
        // SAFETY: only asks for the group of a process.
        let ours = unsafe { libc::getpgid(server.process.0.id() as i32) };
        assert_eq!(group(pid), Some(ours));
        // SAFETY: the child of the stand-in, which was just seen running.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(group(pid).is_some(), survives, "{kind}");
        // SAFETY: as above; nothing else ends it.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        server.process.terminate();
        server.process.exit();
    }
}

#[test]
fn the_stand_in_ends_by_itself_after_a_while() {
    let mut old = Server::start(&[("FAKE_OPENCODE_MAX_AGE", "1")]);
    assert_eq!(old.process.exit().signal(), Some(libc::SIGALRM));
}

#[test]
fn a_first_start_cannot_fail_without_a_folder_to_remember_it() {
    let record = tempfile::tempdir().unwrap();
    let mut refused = Running(
        command(&record, &[("FAKE_OPENCODE_FIRST_START_FAILS", "1")])
            .env_remove("FAKE_OPENCODE_RECORD")
            .args(["serve", "--port", "0"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    assert_eq!(refused.exit().code(), Some(1));
    let mut said = String::new();
    refused
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert!(said.contains("FAKE_OPENCODE_RECORD"), "{said}");
}
