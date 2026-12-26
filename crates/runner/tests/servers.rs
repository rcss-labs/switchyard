//! The servers of an agent, as far as the Runner has a part in them: the four calls of `yard` are
//! relayed to Core, and Core's "try" starts `yard` on this computer. Stand-ins for Core and for
//! `yard`; temporary folders only; no `ssh` is started.

use async_trait::async_trait;
use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{error_code, RpcError};
use switchyard_runner::link::{supervise, LinkHandle, LinkStatus, LinkTimings};
use switchyard_runner::ops::{LocalBackend, OpExecutor, Workspace};
use switchyard_runner::peer::{Handler, NoIncoming, Peer};
use switchyard_runner::programs::ProgramFinder;
use switchyard_runner::server::{Executor, Runner, RunnerConfig};
use switchyard_runner::ssh::UnixConnector;
use tokio::net::UnixStream;
use tokio::sync::watch;

const T: Duration = Duration::from_secs(5);
const SECRET: &str = "correct-horse-battery-staple";
const FOR_YARD: [&str; 4] = [
    "servers.list",
    "servers.secret",
    "servers.host_key",
    "servers.result",
];

#[derive(Default)]
struct FakeCore {
    seen: Mutex<Vec<String>>,
}

#[async_trait]
impl Handler for FakeCore {
    async fn handle(&self, method: &str, _params: Value) -> Result<Value, RpcError> {
        self.seen.lock().unwrap().push(method.into());
        Ok(match method {
            "servers.secret" => json!({"secret": SECRET}),
            _ => json!({}),
        })
    }
}

struct NoOps;

#[async_trait]
impl Executor for NoOps {
    async fn execute(&self, _op: &str, _args: Value) -> Result<Value, RpcError> {
        Ok(json!({}))
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    _stop: watch::Sender<bool>,
    core: Arc<FakeCore>,
}

fn temp() -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix("sr")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

fn start_runner() -> Fixture {
    let dir = temp();
    let config = RunnerConfig::in_dir(dir.path());
    let runner = Runner::bind(config, Arc::new(NoOps)).unwrap();
    let (stop, rx) = watch::channel(false);
    tokio::spawn(runner.run(rx));
    Fixture {
        dir,
        _stop: stop,
        core: Arc::default(),
    }
}

async fn linked(f: &Fixture) -> LinkHandle {
    let connector = Arc::new(UnixConnector {
        path: f.dir.path().join("control.sock"),
    });
    let timings = LinkTimings {
        backoff_initial: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        handshake_timeout: Duration::from_secs(3),
        ping_interval: Duration::from_millis(100),
        ping_timeout: Duration::from_secs(1),
    };
    let mut link = supervise(connector, f.core.clone(), timings, Arc::new(|_| {}));
    assert!(
        link.wait_for(T, |s| matches!(s, LinkStatus::Connected { .. }))
            .await,
        "link never connected, status {:?}",
        link.status()
    );
    link
}

async fn agent_call(dir: &Path, method: &str, params: Value) -> Result<Value, RpcError> {
    let stream = UnixStream::connect(dir.join("agent.sock")).await.unwrap();
    let (r, w) = stream.into_split();
    let peer = Peer::start(r, w, Arc::new(NoIncoming), None);
    peer.call(method, params, T).await
}

#[tokio::test]
async fn the_four_server_calls_reach_core_and_no_other_does() {
    let f = start_runner();
    let _link = linked(&f).await;
    for method in FOR_YARD {
        agent_call(f.dir.path(), method, json!({"session_id": "s1"}))
            .await
            .unwrap_or_else(|e| panic!("{method}: {e:?}"));
        assert_eq!(f.core.seen.lock().unwrap().last().unwrap(), method);
    }
    for method in [
        "servers.save",
        "servers.accept_key",
        "servers.try",
        "servers.open",
        "servers.remove",
    ] {
        let err = agent_call(f.dir.path(), method, json!({"session_id": "s1"}))
            .await
            .unwrap_err();
        assert_eq!(err.code, error_code::METHOD_NOT_FOUND, "{method}");
    }
    assert_eq!(*f.core.seen.lock().unwrap(), FOR_YARD);
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// The test's runtime has one thread, so a subscriber of this thread sees what every task says.
#[tokio::test]
async fn a_secret_passes_through_and_is_in_no_log_of_the_runner() {
    let log = Log::default();
    let writer = log.clone();
    let _logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish(),
    );
    tracing::trace!("the log is heard");
    let f = start_runner();
    let _link = linked(&f).await;
    let answer = agent_call(
        f.dir.path(),
        "servers.secret",
        json!({"session_id": "s1", "id": "x", "prompt": "password:"}),
    )
    .await
    .unwrap();
    assert_eq!(answer, json!({"secret": SECRET}));
    let said = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(said.contains("the log is heard"));
    assert!(!said.contains(SECRET));
    // And nothing of it is written beside the sockets.
    for entry in std::fs::read_dir(f.dir.path()).unwrap().flatten() {
        if entry.file_type().unwrap().is_file() {
            let held = std::fs::read(entry.path()).unwrap();
            assert!(!String::from_utf8_lossy(&held).contains(SECRET));
        }
    }
}

#[tokio::test]
async fn without_a_core_link_the_calls_fail_at_once() {
    let f = start_runner();
    for method in FOR_YARD {
        let started = Instant::now();
        let err = agent_call(f.dir.path(), method, json!({"session_id": "s1"}))
            .await
            .unwrap_err();
        assert_eq!(err.message, "Core is unreachable from this host");
        assert!(started.elapsed() < Duration::from_secs(2), "{method}");
    }
}

/// A stand-in `yard` that does `body` in its folder. Another process writes it: a file that this
/// one holds open for writing cannot be started by a test that forks at the same moment.
fn fake_yard(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("yard");
    let mut writer = Command::new("/bin/sh")
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let text = format!("#!/bin/sh\ncd '{}' || exit 99\n{body}\n", dir.display());
    writer
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    assert!(writer.wait().unwrap().success());
    path
}

/// A backend with no shell to ask, so that the environment is the test's own.
fn backend(dir: &Path, yard: PathBuf) -> LocalBackend {
    let home = dir.join("home");
    let programs = ProgramFinder::new(&home, None, "/usr/bin:/bin:/of/the/launch".into());
    LocalBackend::new(home)
        .with_programs(Arc::new(programs))
        .with_agent_socket(dir.join("agent.sock"))
        .with_yard(yard)
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap()
}

#[tokio::test]
async fn a_check_runs_yard_for_that_session_and_answers_its_code() {
    let dir = temp();
    let yard = fake_yard(
        dir.path(),
        r#"printf '%s\n' "$@" > args
printf '%s\n' "$SWITCHYARD_SOCKET" "$SWITCHYARD_SESSION_ID" "$PATH" "$HOME" > env
cat > stdin
echo out; echo err >&2
exit 7"#,
    );
    let local = backend(dir.path(), yard);
    let code = Workspace(Arc::new(local.clone()))
        .server_check("s-1", "db1")
        .await
        .unwrap();
    assert_eq!(code, 7);
    assert_eq!(read(dir.path(), "args"), "connect\ndb1\n--check\n");
    let env = read(dir.path(), "env");
    let mut env = env.lines();
    let socket = dir.path().join("agent.sock");
    assert_eq!(env.next(), socket.to_str());
    assert_eq!(env.next(), Some("s-1"));
    assert!(env
        .next()
        .unwrap()
        .split(':')
        .any(|d| d == "/of/the/launch"));
    assert_eq!(env.next(), dir.path().join("home").to_str());
    assert_eq!(read(dir.path(), "stdin"), "");

    // As Core asks a host for it.
    let answer = OpExecutor(Arc::new(local))
        .execute("server_check", json!({"session_id": "s-1", "name": "db1"}))
        .await
        .unwrap();
    assert_eq!(answer, json!(7));
}

#[tokio::test]
async fn a_check_ends_after_its_time() {
    let dir = temp();
    // It ignores the polite request, and so does what it started.
    let yard = fake_yard(
        dir.path(),
        "trap 'echo asked > asked' TERM\n(trap '' TERM; exec sleep 30) &\necho $! > child\nwait\nwait",
    );
    let local = backend(dir.path(), yard).with_check_limit(Duration::from_millis(500));
    let started = Instant::now();
    let err = Workspace(Arc::new(local))
        .server_check("s1", "db1")
        .await
        .unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(err.0.contains("did not end"), "{err}");
    assert_eq!(read(dir.path(), "asked"), "asked\n");
    let child: i32 = read(dir.path(), "child").trim().parse().unwrap();
    for _ in 0..100 {
        // SAFETY: signal 0 only asks whether the process is there.
        if unsafe { libc::kill(child, 0) } != 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("what the check started still runs");
}

#[tokio::test]
async fn a_name_that_is_not_a_plain_name_starts_nothing() {
    let dir = temp();
    let yard = fake_yard(dir.path(), "echo ran > ran");
    let workspace = Workspace(Arc::new(backend(dir.path(), yard)));
    let long = "a".repeat(41);
    for name in ["", "--check", "-x", "a b", "a/b", "../x", "db1\nx", &long] {
        let err = workspace.server_check("s1", name).await.unwrap_err();
        assert!(err.0.contains("name"), "{name:?}: {err}");
    }
    for session in ["", "../s", "s 1"] {
        let err = workspace.server_check(session, "db1").await.unwrap_err();
        assert!(err.0.contains("session"), "{session:?}: {err}");
    }
    assert!(!dir.path().join("ran").exists());
}
