//! `yard run` for an OpenCode agent: the stand-in of OpenCode, a stand-in Core and a real pty.

use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const FAKE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/fake-opencode/fake-opencode.py"
);
const RECORDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/opencode");
const SESSION: &str = "s1";
const CONVERSATION: &str = "ses_0123456789abcdef0123456789abcdef";
const MESSAGE: &str = "Words of Switchyard. Do the thing the owner asked.";

fn wait_until(what: &str, secs: u64, mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

/// Alive and not only waiting to be collected.
fn alive(pid: i64) -> bool {
    // SAFETY: signal 0 only checks existence.
    let there = unsafe { libc::kill(pid as i32, 0) == 0 };
    #[cfg(target_os = "linux")]
    {
        there
            && std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .is_ok_and(|s| !s[s.rfind(')').unwrap_or(0)..].starts_with(") Z"))
    }
    #[cfg(not(target_os = "linux"))]
    there
}

// ---------------------------------------------------------------- stand-in Core

#[derive(Default)]
struct CoreState {
    /// Method, params and when it came.
    requests: Mutex<Vec<(String, Value, f64)>>,
    claims: Mutex<VecDeque<Value>>,
    conns: Mutex<Vec<UnixStream>>,
    /// What `hook.answer` gives, by question; none yet means it is held.
    answers: Mutex<HashMap<String, Value>>,
    over: Mutex<HashSet<String>>,
    /// What an agent reports is not answered, as when Core is away.
    away: AtomicBool,
    /// What an agent reports is taken and never answered.
    hangs: AtomicBool,
    /// Core takes a permission request and gives it no question id.
    no_question: AtomicBool,
    changed: Condvar,
    questions: Mutex<u32>,
}

fn epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn serve(stream: UnixStream, state: Arc<CoreState>) {
    state
        .conns
        .lock()
        .unwrap()
        .push(stream.try_clone().unwrap());
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            let req: Value = serde_json::from_str(&line).unwrap();
            line.clear();
            let method = req["method"].as_str().unwrap().to_string();
            let params = req["params"].clone();
            if method.starts_with("hook.") && state.away.load(Ordering::SeqCst) {
                // `conns` holds a copy: only this closes it.
                let _ = writer.shutdown(std::net::Shutdown::Both);
                break;
            }
            if method.starts_with("hook.") && state.hangs.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_secs(60));
                break;
            }
            state
                .requests
                .lock()
                .unwrap()
                .push((method.clone(), params.clone(), epoch()));
            let result = match method.as_str() {
                "runs.claim" => match state.claims.lock().unwrap().pop_front() {
                    Some(launch) => launch,
                    None => {
                        let error = json!({"code": -32005, "message": "nothing is offered"});
                        let reply = json!({"jsonrpc": "2.0", "id": req["id"], "error": error});
                        let _ = writeln!(writer, "{reply}");
                        continue;
                    }
                },
                "hook.event"
                    if params["event"] == "PermissionRequest"
                        && state.no_question.load(Ordering::SeqCst) =>
                {
                    json!({})
                }
                "hook.event" if params["event"] == "PermissionRequest" => {
                    let mut n = state.questions.lock().unwrap();
                    *n += 1;
                    json!({"question_id": format!("q{n}")})
                }
                "hook.answer" => held_answer(&state, &params),
                _ => json!({}),
            };
            let reply = json!({"jsonrpc": "2.0", "id": req["id"], "result": result});
            if writeln!(writer, "{reply}").is_err() {
                break;
            }
        }
    });
}

fn held_answer(state: &CoreState, params: &Value) -> Value {
    let question = params["question_id"].as_str().unwrap().to_string();
    if params["over"] == true {
        state.over.lock().unwrap().insert(question);
        state.changed.notify_all();
        return json!({"gone": true});
    }
    let end = Instant::now() + Duration::from_secs(5);
    let mut over = state.over.lock().unwrap();
    loop {
        if over.contains(&question) {
            return json!({"gone": true});
        }
        if let Some(answer) = state.answers.lock().unwrap().get(&question) {
            return answer.clone();
        }
        if Instant::now() >= end {
            return json!({});
        }
        over = state
            .changed
            .wait_timeout(over, Duration::from_millis(50))
            .unwrap()
            .0;
    }
}

// ---------------------------------------------------------------- pty and yard

/// A copy that other processes spawned by parallel tests do not inherit.
fn dup(fd: RawFd) -> OwnedFd {
    // SAFETY: duplicating a valid descriptor.
    unsafe { OwnedFd::from_raw_fd(libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3)) }
}

struct Yard {
    child: Child,
    master: RawFd,
    out: Arc<Mutex<Vec<u8>>>,
    stop: Arc<AtomicBool>,
}

impl Yard {
    fn pid(&self) -> i32 {
        self.child.id() as i32
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.out.lock().unwrap()).into_owned()
    }
    fn type_line(&self, line: &str) {
        let line = format!("{line}\n");
        // SAFETY: writing a valid buffer to our own master end.
        unsafe { libc::write(self.master, line.as_ptr().cast(), line.len()) };
    }
    fn wait(&mut self, secs: u64) -> std::process::ExitStatus {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                return s;
            }
            assert!(
                Instant::now() < end,
                "yard run did not end; it showed: {:?}",
                self.text()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
    /// Ends it as the app does, so that nothing is left behind.
    fn end(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            // SAFETY: our own child.
            unsafe { libc::kill(self.pid(), libc::SIGTERM) };
            self.wait(20);
        }
    }
}

impl Drop for Yard {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            // SAFETY: our own child.
            unsafe { libc::kill(self.pid(), libc::SIGTERM) };
            let end = Instant::now() + Duration::from_secs(10);
            while Instant::now() < end && self.child.try_wait().ok().flatten().is_none() {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn spawn_yard(socket: &Path, args: &[&str], env: &[(String, String)]) -> Yard {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: out-pointers are valid; null termios and winsize are allowed.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut::<u8>() as _,
            std::ptr::null_mut::<u8>() as _,
        )
    };
    assert_eq!(rc, 0);
    // SAFETY: marking our own descriptors close-on-exec, so no child holds the master.
    unsafe {
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_yard"));
    cmd.arg("--socket").arg(socket).args(args);
    cmd.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    cmd.stdin(Stdio::from(dup(slave)))
        .stdout(Stdio::from(dup(slave)))
        .stderr(Stdio::from(dup(slave)));
    // SAFETY: only async-signal-safe calls (setsid, ioctl).
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let child = cmd.spawn().unwrap();
    // SAFETY: the parent no longer needs the slave.
    unsafe { libc::close(slave) };
    let out = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let reader_fd = dup(master);
    let (o, s) = (out.clone(), stop.clone());
    std::thread::spawn(move || {
        use std::os::fd::AsRawFd;
        let fd = reader_fd.as_raw_fd();
        let mut buf = [0u8; 4096];
        while !s.load(Ordering::SeqCst) {
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: valid pollfd.
            let n = unsafe { libc::poll(&mut p, 1, 50) };
            if n > 0 {
                // SAFETY: buffer is valid for its length.
                let r = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if r > 0 {
                    o.lock().unwrap().extend_from_slice(&buf[..r as usize]);
                } else {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    });
    Yard {
        child,
        master,
        out,
        stop,
    }
}

// ---------------------------------------------------------------- the rig

struct Rig {
    dir: tempfile::TempDir,
    core: Arc<CoreState>,
    socket: PathBuf,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("yo")
            .tempdir_in("/tmp")
            .unwrap();
        std::fs::create_dir(dir.path().join("record")).unwrap();
        let socket = dir.path().join("c.sock");
        let core = Arc::new(CoreState::default());
        let listener = UnixListener::bind(&socket).unwrap();
        let state = core.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream, state.clone());
            }
        });
        Self { dir, core, socket }
    }

    fn launch(&self, run: &str, message: Option<&str>, switches: &[(&str, &str)]) -> Value {
        let mut env = json!({
            "PATH": "/usr/bin:/bin",
            "SWITCHYARD_SESSION_ID": SESSION,
            "A_CREDENTIAL": "of-a-binding",
            "FAKE_OPENCODE_RECORD": self.dir.path().join("record"),
            "FAKE_OPENCODE_MAX_AGE": "90",
        });
        for (name, value) in switches {
            env[format!("FAKE_OPENCODE_{name}")] = json!(value);
        }
        let mut helper = json!({
            "kind": "opencode_server",
            "argv": [FAKE, "serve", "--hostname", "127.0.0.1"],
        });
        if let Some(message) = message {
            helper["first_message"] = json!(message);
        }
        json!({
            "run_id": run, "generation": 1, "kind": "local",
            "argv": [FAKE, "--session", CONVERSATION],
            "env": env, "cwd": self.dir.path(),
            "stop": {"term_wait_ms": 2000, "kill_wait_ms": 500},
            "helper": helper,
        })
    }

    fn env(&self) -> Vec<(String, String)> {
        let dir = self.dir.path().to_str().unwrap();
        [
            ("PATH", "/usr/bin:/bin"),
            ("HOME", dir),
            ("XDG_RUNTIME_DIR", dir),
            ("TERM", "xterm-256color"),
            ("LANG", "C"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    fn start(&self) -> Yard {
        spawn_yard(&self.socket, &["run", SESSION], &self.env())
    }

    /// An agent with a first message playing `case`.
    fn play(&self, case: &str, switches: &[(&str, &str)]) -> Yard {
        let mut all = vec![("CASE", case)];
        all.extend_from_slice(switches);
        self.queue(self.launch("r1", Some(MESSAGE), &all));
        self.start()
    }

    /// What Core pushes to `yard run`: its connection is the first one, it claimed.
    fn push(&self, method: &str, params: Value) {
        let conns = self.core.conns.lock().unwrap();
        let mut w = &conns[0];
        let notice = json!({"jsonrpc": "2.0", "method": method, "params": params});
        writeln!(w, "{notice}").unwrap();
    }

    fn queue(&self, launch: Value) {
        self.core.claims.lock().unwrap().push_back(launch);
    }

    fn all(&self, method: &str) -> Vec<Value> {
        self.core
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(m, ..)| m == method)
            .map(|(_, p, _)| p.clone())
            .collect()
    }

    /// The hook events Core heard: name and payload.
    fn events(&self) -> Vec<(String, Value)> {
        self.all("hook.event")
            .iter()
            .map(|p| {
                assert_eq!(p["session_id"], SESSION, "{p}");
                (
                    p["event"].as_str().unwrap().to_string(),
                    p["payload"].clone(),
                )
            })
            .collect()
    }

    /// The names, without the totals.
    fn names(&self) -> Vec<String> {
        self.events()
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| name != "Usage")
            .collect()
    }

    fn count(&self, name: &str) -> usize {
        self.events().iter().filter(|(n, _)| n == name).count()
    }

    fn wait_event(&self, name: &str, n: usize) -> Value {
        wait_until(name, 25, || self.count(name) >= n);
        let events = self.events();
        let mut found = events.into_iter().filter(|(e, _)| e == name);
        found.nth(n - 1).unwrap().1
    }

    fn answer(&self, question: &str, reply: &str) {
        let mut answers = self.core.answers.lock().unwrap();
        answers.insert(question.into(), json!({"reply": reply}));
        self.core.changed.notify_all();
    }

    fn away(&self, away: bool) {
        self.core.away.store(away, Ordering::SeqCst);
    }

    /// Core no longer knows the question, as after a restart of it.
    fn forget(&self, question: &str) {
        self.core.over.lock().unwrap().insert(question.into());
        self.core.changed.notify_all();
    }

    fn over(&self) -> Vec<String> {
        let mut over: Vec<String> = self.core.over.lock().unwrap().iter().cloned().collect();
        over.sort();
        over
    }

    fn recorded(&self, file: &str) -> Vec<Value> {
        std::fs::read_to_string(self.dir.path().join("record").join(file))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn processes(&self, face: &str) -> Vec<Value> {
        let all = self.recorded("processes.jsonl");
        all.into_iter().filter(|p| p["face"] == face).collect()
    }

    fn process(&self, face: &str) -> Value {
        wait_until(face, 25, || !self.processes(face).is_empty());
        self.processes(face)[0].clone()
    }

    fn posts(&self, end: &str) -> Vec<Value> {
        let all = self.recorded("requests.jsonl");
        all.into_iter()
            .filter(|r| r["method"] == "POST" && r["path"].as_str().unwrap().ends_with(end))
            .collect()
    }

    fn replies(&self) -> Vec<(String, Value)> {
        self.posts("/reply")
            .iter()
            .map(|r| {
                (
                    r["path"].as_str().unwrap().to_string(),
                    serde_json::from_str(r["body"].as_str().unwrap()).unwrap(),
                )
            })
            .collect()
    }

    /// The texts sent to the conversation, in order.
    fn prompts(&self) -> Vec<Value> {
        self.posts("/prompt")
            .iter()
            .map(|r| serde_json::from_str(r["body"].as_str().unwrap()).unwrap())
            .collect()
    }

    fn all_gone(&self) {
        for p in self.recorded("processes.jsonl") {
            let pid = p["pid"].as_i64().unwrap();
            wait_until(&format!("{} {pid} gone", p["face"]), 10, || !alive(pid));
        }
    }

    /// A rule file of the folder the agent works in, which is also its home.
    fn rule(&self, name: &str) -> String {
        let path = self.dir.path().canonicalize().unwrap().join(name);
        std::fs::write(&path, "rule").unwrap();
        path.to_str().unwrap().to_string()
    }

    /// The server's and the screen's process of an agent whose launch and `yard` have these
    /// variables more, once both run.
    fn both_with(&self, launch: &[(&str, &str)], own: &[(&str, &str)]) -> (Yard, Value, Value) {
        let mut claim = self.launch("r1", Some(MESSAGE), &[("CASE", "turn")]);
        for (name, value) in launch {
            claim["env"][name] = json!(value);
        }
        self.queue(claim);
        let mut env = self.env();
        env.extend(own.iter().map(|(k, v)| (k.to_string(), v.to_string())));
        let yard = spawn_yard(&self.socket, &["run", SESSION], &env);
        (yard, self.process("serve"), self.process("screen"))
    }

    /// A case of the test's own.
    fn case(&self, lines: &[String]) -> String {
        let path = self.dir.path().join("case.jsonl");
        std::fs::write(&path, lines.join("\n")).unwrap();
        path.to_string_lossy().into_owned()
    }
}

/// An event of the recordings' shape; `ses_root` stands for the agent's session.
fn event(kind: &str, data: Value) -> String {
    json!({"id": "evt", "type": kind, "data": data}).to_string()
}

fn of_root(kind: &str) -> String {
    event(kind, json!({"sessionID": "ses_root"}))
}

fn asked(request: &str, session: &str) -> String {
    event(
        "permission.asked",
        json!({"id": request, "sessionID": session, "action": "shell", "resources": ["ls"]}),
    )
}

/// The turn of a recording, as far as the first event of `kind`, counted as the stream carries
/// it: `session.created`, then the kinds `yard run` asks for.
fn carried_up_to(case: &str, kind: &str) -> usize {
    let text = std::fs::read_to_string(format!("{RECORDINGS}/{case}.jsonl")).unwrap();
    let wanted = [
        "session.created",
        "session.execution.",
        "session.tool.input.started",
        "session.tool.called",
        "session.tool.success",
        "session.tool.failed",
        "session.text.ended",
        "session.step.started",
        "session.usage.updated",
        "permission.",
        "form.",
    ];
    let mut carried = 0;
    for line in text.lines() {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(name) = event["type"].as_str() else {
            continue;
        };
        if wanted.iter().any(|w| name.starts_with(w)) {
            carried += 1;
        }
        if name == kind {
            return carried;
        }
    }
    panic!("{case} has no {kind}");
}

// ---------------------------------------------------------------- tests

#[test]
fn the_server_starts_before_the_screen_and_the_screen_joins_it() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[]);
    let screen = rig.process("screen");
    let server = rig.process("serve");
    // the server chooses its port: none is picked for it that somebody else could take first
    assert_eq!(
        server["argv"],
        json!(["serve", "--hostname", "127.0.0.1", "--port", "0"])
    );
    assert_eq!(
        screen["argv"].as_array().unwrap()[..3],
        [json!("--session"), json!(CONVERSATION), json!("--server")]
    );
    let url = screen["argv"][3].as_str().unwrap();
    let port: u16 = url
        .strip_prefix("http://127.0.0.1:")
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(port, 0);
    assert!(server["at"].as_f64() < screen["at"].as_f64());
    let made = &rig.posts("/api/session")[0];
    let body: Value = serde_json::from_str(made["body"].as_str().unwrap()).unwrap();
    assert_eq!(body["id"], CONVERSATION);
    assert_eq!(body["location"]["directory"], json!(rig.dir.path()));
    // the stream is read before the session is made
    let requests = rig.recorded("requests.jsonl");
    let at = |what: &str| {
        requests
            .iter()
            .position(|r| r["path"].as_str().unwrap().starts_with(what))
            .unwrap()
    };
    assert!(at("/api/info") < at("/api/event"));
    assert!(at("/api/event") < at("/api/session"));
    wait_until("started", 10, || !rig.all("runs.started").is_empty());
    let started = rig.all("runs.started");
    assert_eq!(started[0]["pid"], screen["pid"], "it names the screen");
    yard.type_line("exit");
    assert_eq!(yard.wait(20).code(), Some(0));
    rig.all_gone();
}

#[test]
fn the_password_is_only_in_the_two_environments() {
    let mut passwords = Vec::new();
    for _ in 0..2 {
        let rig = Rig::new();
        let mut yard = rig.play("permission_api", &[]);
        rig.wait_event("PermissionRequest", 1);
        rig.answer("q1", "once");
        rig.wait_event("Stop", 1);
        rig.process("serve");
        // the last one: a start that lost its port is tried once more, with a password of its own
        let server = rig.processes("serve").pop().unwrap();
        let password = server["env"]["OPENCODE_PASSWORD"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(password.len() >= 43, "32 random bytes");
        assert_eq!(
            rig.process("screen")["env"]["OPENCODE_PASSWORD"],
            json!(password)
        );
        for p in rig.recorded("processes.jsonl") {
            assert!(!p["argv"].to_string().contains(&password));
        }
        #[cfg(target_os = "linux")]
        {
            let own = std::fs::read(format!("/proc/{}/environ", yard.pid())).unwrap();
            assert!(!String::from_utf8_lossy(&own).contains(&password));
        }
        yard.end();
        for (method, params, _) in rig.core.requests.lock().unwrap().iter() {
            assert!(!params.to_string().contains(&password), "{method}");
        }
        assert!(!yard.text().contains(&password));
        assert!(!rig
            .recorded("requests.jsonl")
            .iter()
            .any(|r| r.to_string().contains(&password)));
        rig.all_gone();
        passwords.push(password);
    }
    assert_ne!(passwords[0], passwords[1]);
}

#[test]
fn a_proxy_of_the_environment_gets_nothing() {
    let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let url = format!("http://{}", proxy.local_addr().unwrap());
    let rig = Rig::new();
    let mut env = rig.env();
    for name in [
        "HTTP_PROXY",
        "http_proxy",
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
    ] {
        env.push((name.into(), url.clone()));
    }
    rig.queue(rig.launch("r1", Some(MESSAGE), &[("CASE", "permission_api")]));
    let mut yard = spawn_yard(&rig.socket, &["run", SESSION], &env);
    rig.wait_event("PermissionRequest", 1);
    rig.answer("q1", "once");
    rig.wait_event("Stop", 1);
    // the screen is told not to ask a proxy for the server either
    let screen = rig.process("screen");
    for name in ["NO_PROXY", "no_proxy"] {
        let list = screen["env"][name].as_str().unwrap();
        assert!(list.split(',').any(|h| h == "127.0.0.1"), "{name}={list}");
    }
    yard.end();
    assert_eq!(
        proxy.accept().err().map(|e| e.kind()),
        Some(std::io::ErrorKind::WouldBlock),
        "the proxy was asked"
    );
    rig.all_gone();
}

#[test]
fn the_server_gets_the_sessions_environment() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[]);
    let server = rig.process("serve");
    assert_eq!(server["env"]["SWITCHYARD_SESSION_ID"], SESSION);
    assert_eq!(server["env"]["A_CREDENTIAL"], "of-a-binding");
    assert_eq!(server["env"]["TERM"], "xterm-256color");
    yard.end();
    rig.all_gone();
}

/// The content of the configuration a process got, `Null` when it got none.
fn content(process: &Value) -> Value {
    match process["env"]["OPENCODE_CONFIG_CONTENT"].as_str() {
        Some(text) => serde_json::from_str(text).unwrap(),
        None => Value::Null,
    }
}

fn switched_off(process: &Value) {
    for name in [
        "OPENCODE_CONFIG_PROJECT_DISABLE",
        "OPENCODE_DISABLE_PROJECT_CONFIG",
    ] {
        assert_eq!(process["env"][name], "1", "{name} of {}", process["face"]);
    }
}

#[test]
fn the_folders_own_configuration_is_off_and_its_rules_are_handed_over() {
    let rig = Rig::new();
    let rule = rig.rule("AGENTS.md");
    // Neither the launch nor the environment of `yard` switches it on again.
    let (mut yard, server, screen) = rig.both_with(
        &[("OPENCODE_CONFIG_PROJECT_DISABLE", "0")],
        &[("OPENCODE_DISABLE_PROJECT_CONFIG", "false")],
    );
    switched_off(&server);
    switched_off(&screen);
    assert_eq!(content(&server), json!({"instructions": [rule]}));
    assert_eq!(content(&screen), Value::Null);
    yard.end();
    rig.all_gone();
}

#[test]
fn a_linked_start_folder_is_walked_where_it_leads() {
    let rig = Rig::new();
    let dir = rig.dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(dir.join("real/p")).unwrap();
    std::os::unix::fs::symlink(dir.join("real/p"), dir.join("link")).unwrap();
    let rule = rig.rule("real/AGENTS.md");
    let mut claim = rig.launch("r1", Some(MESSAGE), &[("CASE", "turn")]);
    claim["cwd"] = json!(dir.join("link"));
    rig.queue(claim);
    let mut yard = rig.start();
    let server = rig.process("serve");
    assert_eq!(content(&server), json!({"instructions": [rule]}));
    yard.end();
    rig.all_gone();
}

#[test]
fn without_rules_and_content_no_content_is_set() {
    let rig = Rig::new();
    let (mut yard, server, screen) = rig.both_with(&[], &[]);
    switched_off(&server);
    assert_eq!(content(&server), Value::Null);
    assert_eq!(content(&screen), Value::Null);
    yard.end();
    rig.all_gone();
}

#[test]
fn the_content_the_server_would_have_seen_is_added_to() {
    const VARIABLE: &str = "OPENCODE_CONFIG_CONTENT";
    let own = (
        VARIABLE,
        r#"{"model":"of/yard","instructions":["/mine.md"]}"#,
    );
    let launched = (VARIABLE, r#"{"model":"of/launch"}"#);

    let rig = Rig::new();
    let rule = rig.rule("AGENTS.md");
    let (mut yard, server, screen) = rig.both_with(&[], &[own]);
    let expected = json!({"model": "of/yard", "instructions": ["/mine.md", rule]});
    assert_eq!(content(&server), expected);
    assert_eq!(screen["env"][VARIABLE], own.1, "the screen's is left alone");
    yard.end();
    rig.all_gone();

    // The launch's goes over the one of `yard`'s own environment.
    let rig = Rig::new();
    let rule = rig.rule("AGENTS.md");
    let (mut yard, server, _) = rig.both_with(&[launched], &[own]);
    let expected = json!({"model": "of/launch", "instructions": [rule]});
    assert_eq!(content(&server), expected);
    yard.end();
    rig.all_gone();
}

#[test]
fn content_that_cannot_be_read_stays_and_is_said() {
    let rig = Rig::new();
    rig.rule("AGENTS.md");
    let broken = "{\"model\":\"a/b\",}";
    let (mut yard, server, _) = rig.both_with(&[("OPENCODE_CONFIG_CONTENT", broken)], &[]);
    assert_eq!(server["env"]["OPENCODE_CONFIG_CONTENT"], broken);
    switched_off(&server);
    wait_until("the line", 10, || {
        yard.text().contains("OPENCODE_CONFIG_CONTENT")
    });
    assert!(!yard.text().contains("a/b"), "the content is not shown");
    yard.end();
    rig.all_gone();
}

#[test]
fn claude_md_is_not_handed_over_where_opencode_is_told_to_leave_it() {
    for name in [
        "OPENCODE_DISABLE_CLAUDE_CODE",
        "OPENCODE_DISABLE_CLAUDE_CODE_PROMPT",
    ] {
        for (value, read) in [("1", false), ("TRUE", false), ("0", true)] {
            let rig = Rig::new();
            let rule = rig.rule("CLAUDE.md");
            let (mut yard, server, _) = rig.both_with(&[], &[(name, value)]);
            let expected = match read {
                true => json!({"instructions": [rule]}),
                false => Value::Null,
            };
            assert_eq!(content(&server), expected, "{name}={value}");
            yard.end();
            rig.all_gone();
        }
    }
}

#[test]
fn every_row_of_the_table_reaches_core_under_its_name() {
    struct Case {
        name: &'static str,
        /// What the owner does, in order: after this many of an event, this is typed.
        acts: &'static [(&'static str, usize, &'static str)],
        told: &'static [&'static str],
    }
    let turn: &[&str] = &["SessionStart", "UserPromptSubmit", "Stop"];
    let cases = [
        Case {
            name: "turn",
            acts: &[],
            told: turn,
        },
        Case {
            name: "failed_turn",
            acts: &[],
            told: &["SessionStart", "UserPromptSubmit", "StopFailure"],
        },
        Case {
            name: "interrupted",
            acts: &[],
            told: &["SessionStart", "UserPromptSubmit", "Interrupt"],
        },
        Case {
            name: "usage",
            acts: &[("Stop", 1, "prompt"), ("PermissionRequest", 1, "answer")],
            told: &[
                "SessionStart",
                "UserPromptSubmit",
                "Stop",
                "UserPromptSubmit",
                "PreToolUse",
                "PermissionRequest",
                "PostToolUse",
                "Stop",
            ],
        },
        Case {
            name: "permission_screen",
            acts: &[("PermissionRequest", 1, "answer")],
            told: &[
                "SessionStart",
                "UserPromptSubmit",
                "PreToolUse",
                "PermissionRequest",
                "PostToolUse",
                "Stop",
            ],
        },
        Case {
            name: "form",
            acts: &[
                ("Notification", 1, "answer"),
                ("Stop", 1, "prompt"),
                ("Notification", 2, "answer"),
            ],
            told: &[
                "SessionStart",
                "UserPromptSubmit",
                "PreToolUse",
                "Notification",
                "UserPromptSubmit",
                "PostToolUse",
                "Stop",
                "UserPromptSubmit",
                "PreToolUse",
                "Notification",
                "UserPromptSubmit",
                "PostToolUseFailure",
                "Interrupt",
            ],
        },
        Case {
            name: "child",
            acts: &[("PermissionRequest", 1, "answer")],
            told: &[
                "SessionStart",
                "UserPromptSubmit",
                "PreToolUse",
                "SubagentStart",
                "PostToolUse",
                "PreToolUse",
                "PermissionRequest",
                "PostToolUse",
                "SubagentStop",
                "UserPromptSubmit",
                "Stop",
            ],
        },
    ];
    for case in cases {
        let rig = Rig::new();
        let mut yard = rig.play(case.name, &[]);
        for (event, n, typed) in case.acts {
            rig.wait_event(event, *n);
            yard.type_line(typed);
        }
        let end = Instant::now() + Duration::from_secs(20);
        while rig.names().len() < case.told.len() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(25));
        }
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(rig.names(), case.told, "{}", case.name);
        yard.end();
        rig.all_gone();
    }
}

#[test]
fn the_payloads_carry_what_core_reads() {
    let rig = Rig::new();
    let mut yard = rig.play("child", &[]);
    let request = rig.wait_event("PermissionRequest", 1);
    assert_eq!(request["tool_name"], "shell");
    assert_eq!(request["tool_input"]["command"], "echo trial-shell-ran");
    let child = request["agent_id"].as_str().unwrap().to_string();
    assert_ne!(child, CONVERSATION);
    assert_eq!(request["agent_type"], "general");
    assert_eq!(request["model"], "trial/scripted");
    assert_eq!(rig.wait_event("SubagentStart", 1)["agent_id"], json!(child));
    assert_eq!(
        rig.wait_event("SessionStart", 1)["session_id"],
        CONVERSATION
    );
    yard.type_line("answer");
    let stop = rig.wait_event("Stop", 1);
    assert_eq!(stop["last_assistant_message"], "Finished the case child.");
    assert_eq!(stop["model"], "trial/scripted");
    assert!(stop.get("agent_id").is_none());
    yard.end();

    let rig = Rig::new();
    let mut yard = rig.play("failed_turn", &[]);
    let failure = rig.wait_event("StopFailure", 1);
    assert_eq!(failure["error"], "the stand-in refuses this one");
    yard.end();
    rig.all_gone();
}

#[test]
fn a_parent_that_ends_while_its_child_asks_is_not_idle() {
    let rig = Rig::new();
    let mut yard = rig.play("child", &[]);
    rig.wait_event("PermissionRequest", 1);
    std::thread::sleep(Duration::from_secs(3));
    for end in ["Stop", "StopFailure", "Interrupt"] {
        assert_eq!(rig.count(end), 0, "{end} while the child asks");
    }
    yard.end();
    rig.all_gone();
}

#[test]
fn a_childs_end_waits_for_the_parent_before_stop() {
    let rig = Rig::new();
    let mut yard = rig.play("child", &[("STEP", "0.1")]);
    rig.wait_event("PermissionRequest", 1);
    yard.type_line("answer");
    rig.wait_event("SubagentStop", 1);
    assert_eq!(rig.count("Stop"), 0);
    rig.wait_event("Stop", 1);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(rig.count("Stop"), 1);
    yard.end();
    rig.all_gone();
}

#[test]
fn an_interrupt_ends_the_open_questions() {
    let rig = Rig::new();
    let case = rig.case(&[
        of_root("session.execution.started"),
        asked("per_1", "ses_root"),
        of_root("session.execution.interrupted"),
    ]);
    let mut yard = rig.play(&case, &[("STEP", "0.3")]);
    rig.wait_event("Interrupt", 1);
    wait_until("over", 10, || rig.over() == ["q1"]);
    assert!(rig.replies().is_empty());
    yard.end();
    rig.all_gone();
}

#[test]
fn an_event_that_cannot_be_read_is_dropped_and_the_next_one_arrives() {
    let rig = Rig::new();
    let case = rig.case(&[
        of_root("session.execution.started"),
        "{this is no JSON".into(),
        event("permission.asked", json!({"sessionID": "ses_root"})),
        event("session.execution.started", json!({"sessionID": "../x"})),
        "[1, 2]".into(),
        of_root("session.execution.succeeded"),
    ]);
    let mut yard = rig.play(&case, &[]);
    rig.wait_event("Stop", 1);
    assert_eq!(rig.names(), ["SessionStart", "UserPromptSubmit", "Stop"]);
    yard.end();
    rig.all_gone();
}

#[test]
fn a_long_text_is_capped() {
    let rig = Rig::new();
    let long = "é".repeat(200_000);
    let case = rig.case(&[
        of_root("session.execution.started"),
        event(
            "session.tool.input.started",
            json!({"sessionID": "ses_root", "id": "c1", "name": "shell"}),
        ),
        event(
            "session.tool.called",
            json!({"sessionID": "ses_root", "id": "c1", "input": {"command": long}}),
        ),
        event(
            "session.text.ended",
            json!({"sessionID": "ses_root", "text": long}),
        ),
        of_root("session.execution.succeeded"),
    ]);
    let mut yard = rig.play(&case, &[]);
    let stop = rig.wait_event("Stop", 1);
    let text = stop["last_assistant_message"].as_str().unwrap();
    assert!(text.len() <= 65_536 && text.len() > 60_000);
    let call = rig.wait_event("PreToolUse", 1);
    assert!(call["tool_input"]["command"].as_str().unwrap().len() <= 65_536);
    yard.end();
    rig.all_gone();
}

#[test]
fn allow_posts_once_and_deny_posts_reject_to_that_request() {
    for (reply, body) in [
        ("once", json!({"decision": "once"})),
        (
            "reject",
            json!({"decision": "reject", "message": "The owner said no."}),
        ),
    ] {
        let rig = Rig::new();
        let mut yard = rig.play("permission_api", &[]);
        rig.wait_event("PermissionRequest", 1);
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            rig.replies().is_empty(),
            "nothing before the owner's answer"
        );
        rig.answer("q1", reply);
        wait_until("the reply", 10, || !rig.replies().is_empty());
        std::thread::sleep(Duration::from_millis(800));
        let replies = rig.replies();
        assert_eq!(replies.len(), 1, "{replies:?}");
        let (path, sent) = &replies[0];
        assert!(
            path.starts_with(&format!("/api/session/{CONVERSATION}/permission/per_")),
            "{path}"
        );
        assert_eq!(*sent, body);
        assert_eq!(rig.posts("/reply")[0]["status"], 204);
        yard.end();
        rig.all_gone();
    }
}

#[test]
fn an_answer_on_the_screen_ends_the_wait_and_posts_nothing() {
    let rig = Rig::new();
    let mut yard = rig.play("permission_screen", &[]);
    rig.wait_event("PermissionRequest", 1);
    wait_until("the wait", 10, || !rig.all("hook.answer").is_empty());
    yard.type_line("answer");
    wait_until("over", 10, || rig.over() == ["q1"]);
    rig.wait_event("Stop", 1);
    assert!(rig.replies().is_empty());
    yard.end();
    rig.all_gone();
}

fn form_notices(rig: &Rig) -> usize {
    let events = rig.events();
    let asks = |p: &Value| p["notification_type"] == "elicitation_dialog";
    events
        .iter()
        .filter(|(name, payload)| name == "Notification" && asks(payload))
        .count()
}

/// A form that stays open while a permission is asked and ends.
#[test]
fn an_open_form_is_told_again_when_a_request_is_over() {
    let of_form = event(
        "form.created",
        json!({"form": {"id": "frm_1", "sessionID": "ses_root"}}),
    );
    let replied = event(
        "permission.replied",
        json!({"requestID": "per_1", "sessionID": "ses_root", "reply": "once"}),
    );
    for on_screen in [false, true] {
        let rig = Rig::new();
        let lines = [
            of_root("session.execution.started"),
            of_form.clone(),
            asked("per_1", "ses_root"),
            replied.clone(),
        ];
        let case = rig.case(&lines);
        let mut yard = rig.play(&case, &[]);
        rig.wait_event("PermissionRequest", 1);
        wait_until("the form", 10, || form_notices(&rig) == 1);
        wait_until("the wait", 10, || !rig.all("hook.answer").is_empty());
        match on_screen {
            true => yard.type_line("answer"),
            false => rig.answer("q1", "once"),
        }
        if on_screen {
            // The recording's own reply follows the screen's.
            wait_until("over", 15, || rig.over() == ["q1"]);
        }
        wait_until("the form again", 15, || form_notices(&rig) >= 2);
        if on_screen {
            let requests = rig.core.requests.lock().unwrap();
            let over = requests.iter().position(|(_, p, _)| p["over"] == true);
            let told = requests
                .iter()
                .rposition(|(_, p, _)| p["payload"]["notification_type"] == "elicitation_dialog");
            assert!(over < told, "Core drops a form while a question is open");
        }
        yard.end();
        rig.all_gone();
    }
}

#[test]
fn a_cut_stream_is_joined_again_and_the_state_is_asked() {
    // A turn that ended while the stream was cut is told as ended.
    let rig = Rig::new();
    let mut yard = rig.play(
        "turn",
        &[("CUT_AFTER", "2"), ("STREAM_DOWN", "1"), ("STEP", "0.05")],
    );
    rig.wait_event("UserPromptSubmit", 1);
    rig.wait_event("Stop", 1);
    let totals = rig.wait_event("Usage", 1);
    assert_eq!(totals["input_tokens"], 1200);
    assert_eq!(rig.count("UserPromptSubmit"), 1);
    yard.end();
    rig.all_gone();

    let case = "permission_api";
    let with = carried_up_to(case, "permission.asked").to_string();
    let before = (carried_up_to(case, "permission.asked") - 1).to_string();

    // One answered meanwhile is told as over.
    let rig = Rig::new();
    let mut yard = rig.play(case, &[("CUT_AFTER", &with), ("STREAM_DOWN", "2")]);
    rig.wait_event("PermissionRequest", 1);
    std::thread::sleep(Duration::from_millis(500));
    yard.type_line("answer");
    wait_until("over", 20, || rig.over() == ["q1"]);
    rig.wait_event("Stop", 1);
    assert_eq!(rig.count("PermissionRequest"), 1);
    assert!(rig.replies().is_empty());
    yard.end();
    rig.all_gone();

    // One that is still open is asked once, not twice, and can still be answered.
    let rig = Rig::new();
    let mut yard = rig.play(case, &[("CUT_AFTER", &with), ("STREAM_DOWN", "1")]);
    rig.wait_event("PermissionRequest", 1);
    std::thread::sleep(Duration::from_secs(8));
    assert_eq!(rig.count("PermissionRequest"), 1);
    assert!(rig.over().is_empty());
    rig.answer("q1", "once");
    rig.wait_event("Stop", 1);
    assert_eq!(rig.replies().len(), 1);
    yard.end();
    rig.all_gone();

    // One asked while the stream was cut is asked.
    let rig = Rig::new();
    let mut yard = rig.play(case, &[("CUT_AFTER", &before), ("STREAM_DOWN", "1")]);
    let request = rig.wait_event("PermissionRequest", 1);
    assert_eq!(request["tool_name"], "shell");
    rig.answer("q1", "once");
    rig.wait_event("Stop", 1);
    assert_eq!(rig.count("PermissionRequest"), 1);
    yard.end();
    rig.all_gone();
}

#[test]
fn thirty_seconds_without_a_stream_say_blind() {
    let rig = Rig::new();
    let mut yard = rig.play(
        "turn",
        &[("CUT_AFTER", "2"), ("STREAM_DOWN", "32"), ("STEP", "0.05")],
    );
    rig.wait_event("UserPromptSubmit", 1);
    let cut = Instant::now();
    std::thread::sleep(Duration::from_secs(27));
    assert_eq!(rig.count("Notification"), 0, "too early");
    wait_until("blind", 8, || rig.count("Notification") == 1);
    let blind = rig.wait_event("Notification", 1);
    assert_eq!(blind["notification_type"], "blind");
    assert!(blind.get("unsent").is_none());
    assert_eq!(blind["until_seeing"], true);
    assert!(cut.elapsed() >= Duration::from_secs(29));
    // the stream is back: the word of seeing takes it back
    let seeing = rig.wait_event("Notification", 2);
    assert_eq!(seeing["notification_type"], "seeing");
    yard.end();
    rig.all_gone();
}

#[test]
fn a_request_whose_list_cannot_be_read_is_asked_at_a_later_try() {
    let rig = Rig::new();
    let case = "permission_api";
    let before = (carried_up_to(case, "permission.asked") - 1).to_string();
    let mut yard = rig.play(
        case,
        &[
            ("CUT_AFTER", &before),
            ("STREAM_DOWN", "1"),
            ("PERMISSION_FAILS", "2"),
        ],
    );
    assert_eq!(rig.wait_event("PermissionRequest", 1)["tool_name"], "shell");
    assert_eq!(rig.count("Notification"), 0, "{:?}", rig.events());
    rig.answer("q1", "once");
    rig.wait_event("Stop", 1);
    yard.end();
    rig.all_gone();
}

#[test]
fn a_list_that_is_never_read_leaves_the_warning_and_the_events() {
    let rig = Rig::new();
    let case = "permission_api";
    let before = (carried_up_to(case, "permission.asked") - 1).to_string();
    let mut yard = rig.play(
        case,
        &[
            ("CUT_AFTER", &before),
            ("STREAM_DOWN", "1"),
            ("PERMISSION_FAILS", "1000000"),
        ],
    );
    wait_until("blind", 45, || rig.count("Notification") >= 1);
    assert_eq!(
        rig.wait_event("Notification", 1)["notification_type"],
        "blind"
    );
    // the stream is followed again in the end: what happens now is heard
    std::thread::sleep(Duration::from_secs(15));
    yard.type_line("answer");
    rig.wait_event("Stop", 1);
    let notices: Vec<Value> = rig
        .events()
        .into_iter()
        .filter(|(name, _)| name == "Notification")
        .map(|(_, payload)| payload["notification_type"].clone())
        .collect();
    assert!(!notices.contains(&json!("seeing")), "{notices:?}");
    yard.end();
    rig.all_gone();
}

#[test]
fn blind_is_told_until_core_has_heard_it_and_again_after_an_adopt() {
    let rig = Rig::new();
    rig.away(true);
    // a server that refuses every request: the screen runs alone at once
    let mut yard = rig.play("turn", &[("401", "1")]);
    wait_until("screen", 25, || !rig.processes("screen").is_empty());
    std::thread::sleep(Duration::from_secs(2));
    assert!(rig.events().is_empty());
    rig.away(false);
    let blind = rig.wait_event("Notification", 1);
    assert_eq!(blind["notification_type"], "blind");
    assert_eq!(blind["unsent"], true);
    std::thread::sleep(Duration::from_secs(7));
    assert_eq!(rig.count("Notification"), 1, "heard once is enough");

    let _ = rig.core.conns.lock().unwrap()[0].shutdown(std::net::Shutdown::Both);
    wait_until("adopted", 10, || !rig.all("runs.adopt").is_empty());
    assert_eq!(rig.wait_event("Notification", 2), blind);
    yard.end();
    rig.all_gone();
}

#[test]
fn nothing_is_sent_to_an_address_that_is_not_the_line_of_the_server() {
    let trap = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    trap.set_nonblocking(true).unwrap();
    let port = trap.local_addr().unwrap().port();
    let lines = [
        format!("server listening on http://localhost:{port}"),
        format!("server listening on http://0.0.0.0:{port}"),
        format!("server listening on http://127.0.0.1:{port}/x"),
        format!("server listening on http://127.0.0.1:{port}@192.0.2.1"),
        format!("see http://127.0.0.1:{port}"),
        format!(" server listening on http://127.0.0.1:{port}"),
    ]
    .join("\n");
    // the right words, but not on its stdout
    let elsewhere = format!("server listening on http://127.0.0.1:{port}");
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[("SAY", &lines), ("SAY_ERR", &elsewhere)]);
    assert_eq!(rig.wait_event("Notification", 1)["unsent"], true);
    assert!(rig.process("screen")["argv"]
        .to_string()
        .contains("--standalone"));
    assert_eq!(
        trap.accept().err().map(|e| e.kind()),
        Some(std::io::ErrorKind::WouldBlock),
        "something was sent there"
    );
    yard.end();
    rig.all_gone();
}

#[test]
fn a_server_that_never_listens_starts_the_screen_alone() {
    let rig = Rig::new();
    let rule = rig.rule("AGENTS.md");
    let began = Instant::now();
    let mut yard = rig.play("turn", &[("NEVER_LISTENS", "1")]);
    wait_until("screen", 25, || !rig.processes("screen").is_empty());
    assert!(began.elapsed() >= Duration::from_secs(14));
    let screen = rig.process("screen");
    assert_eq!(
        screen["argv"],
        json!(["--session", CONVERSATION, "--standalone"])
    );
    assert!(screen["env"].get("OPENCODE_PASSWORD").is_none());
    // This screen has a server of its own inside.
    switched_off(&screen);
    assert_eq!(content(&screen), json!({"instructions": [rule]}));
    let notice = rig.wait_event("Notification", 1);
    assert_eq!(notice["notification_type"], "blind");
    assert_eq!(notice["unsent"], true);
    assert_eq!(notice["until_seeing"], true);
    assert_eq!(rig.names(), ["Notification"]);
    assert_eq!(rig.processes("serve").len(), 1, "no second try");
    assert!(yard.text().contains("Waiting for OpenCode's server"));
    wait_until("the server gone", 10, || {
        !alive(rig.process("serve")["pid"].as_i64().unwrap())
    });
    yard.end();
    rig.all_gone();
}

#[test]
fn the_first_message_is_posted_before_the_screen_and_only_once() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[]);
    rig.wait_event("Stop", 1);
    assert_eq!(rig.prompts(), [json!({"text": MESSAGE})]);
    let posted = rig.posts("/prompt");
    assert!(posted[0]["at"].as_f64() < rig.process("screen")["at"].as_f64());
    for p in rig.recorded("processes.jsonl") {
        assert!(!p["argv"].to_string().contains("Words of Switchyard"));
    }
    yard.type_line("exit");
    yard.wait(20);
    // the same agent again: the session holds its message already
    rig.queue(rig.launch("r2", Some(MESSAGE), &[("CASE", "turn")]));
    let mut again = rig.start();
    rig.wait_event("SessionStart", 2);
    wait_until("the screen", 10, || rig.processes("screen").len() == 2);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(rig.prompts().len(), 1);
    // its totals are asked for at a resume
    assert_eq!(rig.wait_event("Usage", 2)["input_tokens"], 1200);
    assert!(!yard.text().contains("Words of Switchyard"));
    again.end();
    rig.all_gone();
}

#[test]
fn a_next_message_is_posted_once_to_a_conversation_that_exists() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[]);
    rig.wait_event("Stop", 1);
    yard.type_line("exit");
    yard.wait(20);
    let mut launch = rig.launch("r2", None, &[("CASE", "turn")]);
    launch["helper"]["next_message"] = json!("continue, please");
    rig.queue(launch);
    let mut again = rig.start();
    wait_until("the message", 20, || rig.prompts().len() == 2);
    wait_until("the screen", 10, || rig.processes("screen").len() == 2);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(rig.prompts()[1], json!({"text": "continue, please"}));
    assert_eq!(rig.prompts().len(), 2);
    let posted = rig.posts("/prompt");
    assert!(posted[1]["at"].as_f64() < rig.processes("screen")[1]["at"].as_f64());
    for p in rig.recorded("processes.jsonl") {
        assert!(!p["argv"].to_string().contains("continue, please"));
    }
    again.end();
    assert!(!again.text().contains("continue, please"));
    for (method, params, _) in rig.core.requests.lock().unwrap().iter() {
        assert!(!params.to_string().contains("continue, please"), "{method}");
    }
    rig.all_gone();

    // without a server it cannot be sent, and the owner is told
    let rig = Rig::new();
    let mut launch = rig.launch("r1", None, &[("CASE", "turn"), ("401", "1")]);
    launch["helper"]["next_message"] = json!("continue, please");
    rig.queue(launch);
    let mut alone = rig.start();
    assert_eq!(rig.wait_event("Notification", 1)["unsent"], true);
    assert!(rig.process("screen")["argv"]
        .to_string()
        .contains("--standalone"));
    alone.end();
    rig.all_gone();
}

/// What the report of the end of run `run` says became of its message.
fn said_of_the_message(rig: &Rig, run: &str) -> Value {
    wait_until("the end of the run", 20, || {
        rig.all("runs.exited").iter().any(|p| p["run_id"] == run)
    });
    let exits = rig.all("runs.exited");
    let exit = exits.iter().find(|p| p["run_id"] == run).unwrap();
    exit["next_message"].clone()
}

#[test]
fn the_exit_says_taken_when_the_server_took_the_message() {
    for how in ["", "taken", "not_begun"] {
        let rig = Rig::new();
        let mut yard = goes_on_with(&rig, &[("PROMPT", how)]);
        yard.end();
        assert_eq!(said_of_the_message(&rig, "r2"), "taken", "{how}");
        rig.all_gone();
    }
}

#[test]
fn the_exit_says_not_sent_when_the_server_refused_it() {
    // no server to take it, and a post that nothing was kept of
    for switch in [("401", "1"), ("PROMPT", "lost")] {
        let rig = Rig::new();
        let mut yard = goes_on_with(&rig, &[switch]);
        yard.end();
        assert_eq!(said_of_the_message(&rig, "r2"), "not_sent", "{switch:?}");
        rig.all_gone();
    }
}

#[test]
fn the_exit_says_nothing_of_a_message_whose_fate_is_not_known() {
    let rig = Rig::new();
    let mut yard = goes_on_with(&rig, &[("PROMPT", "lists_refused")]);
    yard.end();
    assert_eq!(said_of_the_message(&rig, "r2"), Value::Null);
    rig.all_gone();

    // stopped while the server has the message and has not answered
    let rig = Rig::new();
    let mut launch = rig.launch("r1", None, &[("CASE", "turn"), ("PROMPT_DELAY", "20")]);
    launch["helper"]["next_message"] = json!("continue, please");
    rig.queue(launch);
    let mut yard = rig.start();
    wait_until("the server", 30, || !rig.processes("serve").is_empty());
    std::thread::sleep(Duration::from_secs(4));
    rig.push("stop", json!({}));
    assert_eq!(said_of_the_message(&rig, "r1"), Value::Null);
    yard.wait(30);
    rig.all_gone();
}

/// A next message into a conversation that already holds one.
fn goes_on_with(rig: &Rig, switches: &[(&str, &str)]) -> Yard {
    let mut yard = rig.play("turn", &[]);
    rig.wait_event("Stop", 1);
    yard.type_line("exit");
    yard.wait(20);
    let mut all = vec![("CASE", "turn")];
    all.extend_from_slice(switches);
    let mut launch = rig.launch("r2", None, &all);
    launch["helper"]["next_message"] = json!("continue, please");
    rig.queue(launch);
    let again = rig.start();
    wait_until("the screen", 45, || rig.processes("screen").len() == 2);
    again
}

/// The screen's arguments of the run that was started last.
fn last_screen(rig: &Rig) -> String {
    rig.processes("screen").pop().unwrap()["argv"].to_string()
}

#[test]
fn a_message_taken_without_an_answer_is_not_said_to_be_unsent() {
    // into a conversation with nothing, and into one that holds a message already
    for again in [false, true] {
        for how in ["taken", "not_begun"] {
            let rig = Rig::new();
            let mut yard = match again {
                true => goes_on_with(&rig, &[("PROMPT", how)]),
                false => rig.play("turn", &[("PROMPT", how)]),
            };
            wait_until("a screen", 25, || {
                rig.processes("screen").len() == 1 + usize::from(again)
            });
            std::thread::sleep(Duration::from_millis(500));
            let screen = last_screen(&rig);
            assert!(screen.contains("--server"), "{how} {again}: {screen}");
            assert_eq!(rig.count("Notification"), 0, "{how} {again}");
            assert_eq!(rig.prompts().len(), 1 + usize::from(again));
            yard.end();
            rig.all_gone();
        }
    }
}

#[test]
fn a_message_is_unsent_only_when_it_is_known_not_to_be_there() {
    for again in [false, true] {
        for (how, unsent) in [("lost", json!(true)), ("lists_refused", Value::Null)] {
            let rig = Rig::new();
            let mut yard = match again {
                true => goes_on_with(&rig, &[("PROMPT", how)]),
                false => rig.play("turn", &[("PROMPT", how)]),
            };
            let notice = rig.wait_event("Notification", 1);
            assert_eq!(notice["notification_type"], "blind");
            assert_eq!(notice["unsent"], unsent, "{how} {again}");
            wait_until("a screen", 25, || {
                rig.processes("screen").len() == 1 + usize::from(again)
            });
            assert!(last_screen(&rig).contains("--standalone"), "{how}");
            assert_eq!(rig.prompts().len(), 1 + usize::from(again));
            yard.end();
            rig.all_gone();
        }
    }
}

#[test]
fn a_start_whose_first_message_is_left_out_says_that_the_agent_waits() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[]);
    rig.wait_event("Stop", 1);
    assert_eq!(rig.count("Notification"), 0);
    yard.type_line("exit");
    yard.wait(20);
    rig.queue(rig.launch("r2", Some(MESSAGE), &[("CASE", "turn")]));
    let mut again = rig.start();
    let notice = rig.wait_event("Notification", 1);
    assert_eq!(notice["notification_type"], "idle_prompt");
    let names = rig.names();
    assert_eq!(names[names.len() - 2..], ["SessionStart", "Notification"]);
    again.end();
    rig.all_gone();
}

#[test]
fn a_message_that_waits_to_be_run_is_not_sent_again() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[("PROMPT", "not_begun")]);
    wait_until("the screen", 25, || !rig.processes("screen").is_empty());
    yard.type_line("exit");
    yard.wait(20);
    rig.queue(rig.launch("r2", Some(MESSAGE), &[("CASE", "turn")]));
    let mut again = rig.start();
    wait_until("the screen", 25, || rig.processes("screen").len() == 2);
    assert_eq!(rig.prompts().len(), 1);
    again.end();
    rig.all_gone();
}

#[test]
fn a_message_that_is_slow_to_be_taken_is_waited_for() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[("PROMPT_DELAY", "8")]);
    rig.wait_event("Stop", 1);
    wait_until("the screen", 10, || !rig.processes("screen").is_empty());
    assert!(last_screen(&rig).contains("--server"));
    assert_eq!(rig.count("Notification"), 0);
    assert_eq!(rig.prompts().len(), 1);
    yard.end();
    rig.all_gone();
}

#[test]
fn what_core_missed_is_told_when_it_is_back() {
    let rig = Rig::new();
    rig.away(true);
    let mut yard = rig.play("turn", &[]);
    wait_until("the message", 20, || !rig.prompts().is_empty());
    std::thread::sleep(Duration::from_secs(3));
    assert!(rig.events().is_empty());
    rig.away(false);
    // where the agent stands, the end of its turn too
    rig.wait_event("SessionStart", 1);
    let stop = rig.wait_event("Stop", 1);
    assert_eq!(
        stop["last_assistant_message"],
        "Hello from the stand-in provider."
    );
    assert_eq!(rig.wait_event("Usage", 1)["input_tokens"], 1200);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(rig.count("Stop"), 1, "once");
    yard.end();
    rig.all_gone();
}

#[test]
fn a_request_that_core_did_not_hear_is_asked_when_it_is_back() {
    let rig = Rig::new();
    rig.away(true);
    let mut yard = rig.play("permission_api", &[]);
    wait_until("the message", 20, || !rig.prompts().is_empty());
    std::thread::sleep(Duration::from_secs(2));
    rig.away(false);
    rig.wait_event("PermissionRequest", 1);
    rig.answer("q1", "once");
    rig.wait_event("Stop", 1);
    assert_eq!(rig.replies().len(), 1);
    yard.end();
    rig.all_gone();
}

#[test]
fn an_answer_still_arrives_after_core_was_away_during_the_wait() {
    let rig = Rig::new();
    let mut yard = rig.play("permission_api", &[]);
    rig.wait_event("PermissionRequest", 1);
    wait_until("the wait", 10, || !rig.all("hook.answer").is_empty());
    rig.away(true);
    // the held call runs out, and the next ones are not answered
    std::thread::sleep(Duration::from_secs(8));
    rig.away(false);
    rig.answer("q1", "once");
    wait_until("the reply", 15, || rig.replies().len() == 1);
    assert_eq!(rig.count("PermissionRequest"), 1);
    yard.end();
    rig.all_gone();
}

#[test]
fn a_request_that_core_forgot_is_asked_again() {
    let rig = Rig::new();
    let mut yard = rig.play("permission_api", &[]);
    rig.wait_event("PermissionRequest", 1);
    wait_until("the wait", 10, || !rig.all("hook.answer").is_empty());
    rig.forget("q1");
    let again = rig.wait_event("PermissionRequest", 2);
    assert_eq!(again["tool_name"], "shell");
    rig.answer("q2", "once");
    wait_until("the reply", 15, || rig.replies().len() == 1);
    rig.wait_event("Stop", 1);
    assert_eq!(rig.count("PermissionRequest"), 2);
    yard.end();
    rig.all_gone();
}

#[test]
fn the_pause_before_asking_again_is_counted_from_the_loss() {
    let rig = Rig::new();
    let mut yard = rig.play("permission_api", &[]);
    rig.wait_event("PermissionRequest", 1);
    wait_until("the wait", 10, || !rig.all("hook.answer").is_empty());
    std::thread::sleep(Duration::from_secs(3));
    let lost = Instant::now();
    rig.forget("q1");
    rig.wait_event("PermissionRequest", 2);
    let paused = lost.elapsed();
    assert!(paused >= Duration::from_millis(900), "{paused:?}");
    yard.end();
    rig.all_gone();
}

#[test]
fn a_core_that_adopts_the_run_hears_where_the_agent_stands() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[]);
    rig.wait_event("Stop", 1);
    wait_until("started", 10, || !rig.all("runs.started").is_empty());
    let _ = rig.core.conns.lock().unwrap()[0].shutdown(std::net::Shutdown::Both);
    wait_until("adopted", 10, || !rig.all("runs.adopt").is_empty());
    rig.wait_event("Stop", 2);
    assert_eq!(rig.count("SessionStart"), 2);
    yard.end();
    rig.all_gone();
}

#[test]
fn an_answer_of_core_that_cannot_be_read_is_not_asked_for_in_a_loop() {
    let rig = Rig::new();
    let mut yard = rig.play("permission_api", &[]);
    rig.wait_event("PermissionRequest", 1);
    rig.answer("q1", "perhaps");
    std::thread::sleep(Duration::from_secs(3));
    let asked = rig.all("hook.answer").len();
    assert!((2..=6).contains(&asked), "{asked}");
    assert!(rig.replies().is_empty());
    yard.end();
    rig.all_gone();
}

/// Threads of the `yard run` process (Linux only: the count is read from /proc).
#[cfg(target_os = "linux")]
fn threads_of(yard: &Yard) -> usize {
    std::fs::read_dir(format!("/proc/{}/task", yard.pid()))
        .unwrap()
        .count()
}

#[test]
fn many_requests_are_asked_sixteen_at_a_time() {
    let rig = Rig::new();
    let case = rig.case(&[of_root("session.execution.started")]);
    let mut yard = rig.play(&case, &[("REQUESTS", "500")]);
    rig.wait_event("PermissionRequest", 16);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(rig.count("PermissionRequest"), 16);
    #[cfg(target_os = "linux")]
    assert!(threads_of(&yard) < 60, "{} threads", threads_of(&yard));
    let began = Instant::now();
    // SAFETY: our own child.
    unsafe { libc::kill(yard.pid(), libc::SIGTERM) };
    yard.wait(20);
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "{:?}",
        began.elapsed()
    );
    rig.all_gone();
}

#[test]
fn when_one_is_answered_the_next_is_asked() {
    let rig = Rig::new();
    let case = rig.case(&[of_root("session.execution.started")]);
    let mut yard = rig.play(&case, &[("REQUESTS", "20")]);
    rig.wait_event("PermissionRequest", 16);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(rig.count("PermissionRequest"), 16);
    rig.answer("q1", "once");
    let next = rig.wait_event("PermissionRequest", 17);
    assert_eq!(next["tool_input"]["resources"], json!(["per_17"]));
    yard.end();
    rig.all_gone();
}

#[test]
fn all_requests_are_asked_in_the_end() {
    let rig = Rig::new();
    let case = rig.case(&[of_root("session.execution.started")]);
    let mut yard = rig.play(&case, &[("REQUESTS", "250")]);
    rig.wait_event("PermissionRequest", 16);
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(rig.count("PermissionRequest"), 16);
    #[cfg(target_os = "linux")]
    assert!(threads_of(&yard) < 60, "{} threads", threads_of(&yard));
    for n in 1..=250 {
        rig.wait_event("PermissionRequest", n);
        rig.answer(&format!("q{n}"), "once");
    }
    wait_until("every reply", 60, || rig.replies().len() == 250);
    yard.end();
    rig.all_gone();
}

#[test]
fn a_request_core_takes_without_a_question_is_told_once() {
    let rig = Rig::new();
    rig.core.no_question.store(true, Ordering::SeqCst);
    let case = rig.case(&[of_root("session.execution.started")]);
    let mut yard = rig.play(&case, &[("REQUESTS", "1")]);
    rig.wait_event("PermissionRequest", 1);
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(rig.count("PermissionRequest"), 1);
    yard.end();
    rig.all_gone();
}

#[test]
fn a_dead_server_stops_the_screen() {
    let rig = Rig::new();
    let case = rig.case(&[
        of_root("session.execution.started"),
        asked("per_1", "ses_root"),
        of_root("session.execution.succeeded"),
    ]);
    // the server ends after two events of the turn, holding a request
    let mut yard = rig.play(&case, &[("STEP", "0.5"), ("EXIT_AFTER", "2")]);
    rig.wait_event("PermissionRequest", 1);
    yard.wait(20);
    assert_eq!(rig.over(), ["q1"]);
    let exited = rig.all("runs.exited");
    assert_eq!(exited.len(), 1);
    assert_eq!(exited[0]["cause"], "stopped");
    let screen = rig.process("screen")["pid"].as_i64().unwrap();
    assert!(rig
        .recorded("signals.jsonl")
        .iter()
        .any(|s| s["face"] == "screen" && s["pid"] == screen));
    let order: Vec<String> = {
        let requests = rig.core.requests.lock().unwrap();
        requests
            .iter()
            .filter(|(m, p, _)| m == "runs.exited" || p["over"] == true)
            .map(|(m, ..)| m.clone())
            .collect()
    };
    assert_eq!(order, ["hook.answer", "runs.exited"]);
    rig.all_gone();
}

#[test]
fn starts_are_one_at_a_time_and_a_dead_first_start_is_tried_again() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[("FIRST_START_FAILS", "1")]);
    rig.wait_event("Stop", 1);
    assert_eq!(rig.processes("serve").len(), 2);
    assert!(rig.process("screen")["argv"]
        .to_string()
        .contains("--server"));
    yard.end();
    rig.all_gone();

    // two agents of one user: the second server starts when the first one answers
    let rig = Rig::new();
    let slow = [("CASE", "turn"), ("LISTEN_AFTER", "3")];
    rig.queue(rig.launch("r1", None, &slow));
    let mut first = rig.start();
    wait_until("the first server", 10, || rig.processes("serve").len() == 1);
    rig.queue(rig.launch("r2", None, &slow));
    let mut second = rig.start();
    wait_until("the second server", 20, || {
        rig.processes("serve").len() == 2
    });
    let servers = rig.processes("serve");
    let apart = servers[1]["at"].as_f64().unwrap() - servers[0]["at"].as_f64().unwrap();
    assert!(apart >= 2.8, "{apart}");
    assert!(
        second.text().contains("Waiting for another OpenCode agent"),
        "{:?}",
        second.text()
    );
    wait_until("both screens", 20, || rig.processes("screen").len() == 2);
    first.end();
    second.end();
    rig.all_gone();
}

#[test]
fn stopping_ends_the_screen_then_the_server() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[("IGNORE_TERM", "serve"), ("CHILD", "deaf")]);
    rig.wait_event("Stop", 1);
    rig.process("screen");
    let began = Instant::now();
    // SAFETY: our own child.
    unsafe { libc::kill(yard.pid(), libc::SIGTERM) };
    yard.wait(20);
    assert!(
        began.elapsed() >= Duration::from_secs(3),
        "3 s for the server"
    );
    assert!(began.elapsed() < Duration::from_secs(10));
    let signals = rig.recorded("signals.jsonl");
    let at = |face: &str| {
        signals
            .iter()
            .find(|s| s["face"] == face)
            .unwrap_or_else(|| panic!("no SIGTERM for {face}: {signals:?}"))["at"]
            .as_f64()
            .unwrap()
    };
    assert!(at("screen") < at("serve"));
    rig.all_gone();
    assert_eq!(rig.all("runs.exited").len(), 1);
}

#[test]
fn screen_server_and_reporter_stop_within_the_time_core_waits() {
    let rig = Rig::new();
    rig.core.hangs.store(true, Ordering::SeqCst);
    let mut launch = rig.launch(
        "r1",
        Some(MESSAGE),
        &[("CASE", "turn"), ("IGNORE_TERM", "both")],
    );
    launch["stop"] = json!({"term_wait_ms": 5000, "kill_wait_ms": 2000});
    rig.queue(launch);
    let mut yard = rig.start();
    rig.process("screen");
    std::thread::sleep(Duration::from_millis(500));
    let began = Instant::now();
    // SAFETY: our own child.
    unsafe { libc::kill(yard.pid(), libc::SIGTERM) };
    yard.wait(20);
    assert!(
        began.elapsed() >= Duration::from_secs(5),
        "the screen's time"
    );
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "{:?}",
        began.elapsed()
    );
    rig.all_gone();
}

#[cfg(target_os = "linux")]
#[test]
fn a_killed_yard_leaves_no_server() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[]);
    rig.wait_event("Stop", 1);
    rig.process("screen");
    // SAFETY: our own child.
    unsafe { libc::kill(yard.pid(), libc::SIGKILL) };
    yard.wait(10);
    rig.all_gone();
}

/// Core's `stop` while the start is at one of its waits: nothing more is done.
fn stopped_at(rig: &Rig, mut yard: Yard, what: &str) {
    let began = Instant::now();
    rig.push("stop", json!({}));
    assert_eq!(yard.wait(20).code(), Some(128 + libc::SIGTERM), "{what}");
    assert!(began.elapsed() < Duration::from_secs(5), "{what}");
    assert!(rig.processes("screen").is_empty(), "{what}");
    let exited = rig.all("runs.exited");
    assert_eq!(exited.len(), 1, "{what}");
    assert_eq!(exited[0]["cause"], "stopped", "{what}");
    assert_eq!(rig.count("Notification"), 0, "{what}");
    rig.all_gone();
}

#[test]
fn core_stops_a_start_that_waits_for_the_lock() {
    let rig = Rig::new();
    let lock =
        std::fs::File::create(rig.dir.path().join(".switchyard-opencode-start.lock")).unwrap();
    // SAFETY: flock on a file that is open.
    assert_eq!(
        unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX) },
        0
    );
    let yard = rig.play("turn", &[]);
    wait_until("the wait", 10, || {
        yard.text().contains("Waiting for another")
    });
    stopped_at(&rig, yard, "lock");
    assert!(rig.recorded("processes.jsonl").is_empty());
}

#[test]
fn core_stops_a_start_that_waits_for_the_server() {
    let rig = Rig::new();
    let yard = rig.play("turn", &[("LISTEN_AFTER", "12")]);
    rig.process("serve");
    stopped_at(&rig, yard, "server");
    assert!(rig.prompts().is_empty());
}

#[test]
fn core_stops_or_restarts_a_start_that_waits_for_the_message() {
    for method in ["stop", "restart"] {
        let rig = Rig::new();
        let yard = rig.play("turn", &[("PROMPT_DELAY", "25")]);
        wait_until("the session", 10, || !rig.posts("/api/session").is_empty());
        std::thread::sleep(Duration::from_millis(500));
        if method == "stop" {
            stopped_at(&rig, yard, "message");
            continue;
        }
        let mut yard = yard;
        let mut next = rig.launch("r2", None, &[("CASE", "turn")]);
        next["generation"] = json!(2);
        rig.queue(next);
        rig.push("restart", json!({"generation": 1}));
        wait_until("the next screen", 10, || {
            !rig.processes("screen").is_empty()
        });
        assert_eq!(rig.processes("serve").len(), 2);
        assert!(!alive(rig.processes("serve")[0]["pid"].as_i64().unwrap()));
        assert_eq!(rig.all("runs.exited")[0]["cause"], "restart");
        yard.end();
        rig.all_gone();
    }
}

#[test]
fn an_interrupt_typed_during_the_start_cleans_up() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[("LISTEN_AFTER", "12")]);
    rig.process("serve");
    // Ctrl-C: the terminal is still `yard run`'s
    yard.type_line("\u{3}");
    assert_eq!(yard.wait(20).code(), Some(128 + libc::SIGTERM));
    assert!(rig.processes("screen").is_empty());
    assert_eq!(rig.all("runs.exited")[0]["cause"], "stopped");
    rig.all_gone();
}

#[test]
fn a_restart_starts_a_new_server_with_a_new_password() {
    let rig = Rig::new();
    let mut yard = rig.play("turn", &[]);
    rig.wait_event("Stop", 1);
    rig.process("screen");
    wait_until("started", 10, || !rig.all("runs.started").is_empty());
    let mut next = rig.launch("r2", Some(MESSAGE), &[("CASE", "turn")]);
    next["generation"] = json!(2);
    rig.queue(next);
    {
        let conns = rig.core.conns.lock().unwrap();
        // the connection of `yard run` is the first one: it claimed
        let mut w = &conns[0];
        writeln!(
            w,
            "{}",
            json!({"jsonrpc": "2.0", "method": "restart", "params": {"generation": 1}})
        )
        .unwrap();
    }
    wait_until("the second screen", 20, || {
        rig.processes("screen").len() == 2
    });
    let servers = rig.processes("serve");
    assert_eq!(servers.len(), 2);
    assert!(!alive(servers[0]["pid"].as_i64().unwrap()));
    assert_ne!(
        servers[0]["env"]["OPENCODE_PASSWORD"],
        servers[1]["env"]["OPENCODE_PASSWORD"]
    );
    assert_eq!(rig.prompts().len(), 1);
    yard.end();
    rig.all_gone();
}

#[test]
fn a_helper_for_another_address_is_refused() {
    let serve = |more: &[&str]| {
        let mut argv = vec![FAKE, "serve"];
        argv.extend_from_slice(more);
        json!({"kind": "opencode_server", "argv": argv})
    };
    for helper in [
        serve(&["--hostname", "0.0.0.0"]),
        serve(&["--hostname=::"]),
        serve(&["--hostname", "127.0.0.1", "--hostname", "0.0.0.0"]),
        serve(&["--hostname", "127.0.0.1", "--mdns"]),
        serve(&["--hostname", "127.0.0.1", "--port", "4096"]),
        serve(&["--hostname", "127.0.0.1", "--port=4096"]),
        serve(&[]),
        json!({"kind": "something_else", "argv": [FAKE, "serve", "--hostname", "127.0.0.1"]}),
    ] {
        let rig = Rig::new();
        let mut launch = rig.launch("r1", Some(MESSAGE), &[("CASE", "turn")]);
        launch["helper"] = helper.clone();
        rig.queue(launch);
        let mut yard = rig.start();
        assert_eq!(yard.wait(20).code(), Some(1), "{helper}");
        assert!(rig.recorded("processes.jsonl").is_empty(), "{helper}");
        assert_eq!(rig.all("runs.exited")[0]["exit_code"], 127);
        // the last words may still be on their way through the pty
        wait_until("the reason", 5, || yard.text().contains("OpenCode"));
    }
}

#[test]
fn usage_is_told_as_totals() {
    let rig = Rig::new();
    let mut yard = rig.play("usage", &[]);
    rig.wait_event("Stop", 1);
    std::thread::sleep(Duration::from_millis(500));
    let totals: Vec<Value> = rig
        .events()
        .into_iter()
        .filter(|(n, _)| n == "Usage")
        .map(|(_, p)| p)
        .collect();
    let last = totals.last().unwrap();
    assert_eq!(
        *last,
        json!({
            "conversation_id": CONVERSATION,
            "model": last["model"],
            "input_tokens": 1200,
            "output_tokens": 200,
            "cache_read_tokens": 800,
            "cache_write_tokens": 0,
            "cost_usd": last["cost_usd"],
        })
    );
    assert!(last["model"].as_str().unwrap().contains('/'));
    assert!(last["cost_usd"].as_f64().is_some());
    yard.end();
    rig.all_gone();
}

#[test]
fn nothing_reads_the_stored_keys_or_an_experimental_route() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut folders = vec![source];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            for route in ["api/credential", "api/experimental"] {
                assert!(!text.contains(route), "{}: {route}", path.display());
            }
        }
    }
}

/// A program that the server started apart from itself, once the tracker has had a look.
fn with_a_program_apart(rig: &Rig) -> (Yard, i64, i64) {
    let file = rig.dir.path().join("apart.pid");
    let yard = rig.play("turn", &[("DETACH", file.to_str().unwrap())]);
    let server = rig.process("serve")["pid"].as_i64().unwrap();
    wait_until("the program", 25, || file.exists());
    let apart = std::fs::read_to_string(&file).unwrap().parse().unwrap();
    rig.wait_event("Stop", 1);
    std::thread::sleep(Duration::from_millis(2500));
    assert!(alive(apart));
    (yard, server, apart)
}

/// `yard run` has returned: a moment is left only for the system to collect what has ended.
fn both_are_gone(server: i64, apart: i64) {
    wait_until("the server gone", 2, || !alive(server));
    wait_until("the program started apart gone", 2, || !alive(apart));
}

#[test]
fn a_program_the_server_started_apart_ends_with_stop() {
    let rig = Rig::new();
    let (mut yard, server, apart) = with_a_program_apart(&rig);
    rig.push("stop", json!({}));
    yard.wait(20);
    both_are_gone(server, apart);
}

#[test]
fn a_program_the_server_started_apart_ends_when_the_screen_exits() {
    let rig = Rig::new();
    let (mut yard, server, apart) = with_a_program_apart(&rig);
    yard.type_line("exit");
    yard.wait(20);
    both_are_gone(server, apart);
}
