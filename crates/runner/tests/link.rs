//! Runner transport tested locally: real daemon, real sockets, and a fake `ssh` script that
//! runs the real `switchyard-runner bridge` as the "remote command".

use async_trait::async_trait;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{error_code, RpcError};
use switchyard_runner::link::{supervise, supervise_as, LinkHandle, LinkStatus, LinkTimings};
use switchyard_runner::peer::{rpc_error, Handler, Peer};
use switchyard_runner::runs::{RunTimings, Sweeper};
use switchyard_runner::server::{Executor, Runner, RunnerConfig};
use switchyard_runner::ssh::{Connector, SshConnector, SshOptions, UnixConnector};
use tokio::net::UnixStream;
use tokio::sync::watch;

const T: Duration = Duration::from_secs(5);
const CORE_A: &str = "core-aaaaaaaaaaaaaaaa";
const CORE_B: &str = "core-bbbbbbbbbbbbbbbb";

/// A Core that speaks the protocol by hand, so a test decides when it pings and when it leaves.
async fn raw_core(dir: &Path, core_id: &str) -> Peer {
    try_raw_core(dir, core_id, 2).await.unwrap()
}

async fn try_raw_core(dir: &Path, core_id: &str, protocol: u32) -> Result<Peer, RpcError> {
    let stream = UnixStream::connect(dir.join("control.sock")).await.unwrap();
    let (r, w) = stream.into_split();
    let peer = Peer::start(r, w, Arc::new(switchyard_runner::peer::NoIncoming), None);
    peer.call(
        "runner.hello",
        json!({"protocol": protocol, "core_id": core_id}),
        T,
    )
    .await?;
    Ok(peer)
}

struct FakeCore {
    seen: Mutex<Vec<(String, Value)>>,
    /// What `runs.adopt` answers; `None` accepts.
    adopt_answer: Mutex<Option<RpcError>>,
    /// Shared with the sweeper, to see what happened in which order.
    log: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl Handler for FakeCore {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.seen
            .lock()
            .unwrap()
            .push((method.into(), params.clone()));
        match method {
            "hook.check" => Ok(json!({"mode": "allow"})),
            "creds.git" => {
                tokio::time::sleep(Duration::from_millis(900)).await;
                Ok(json!({}))
            }
            "hook.permission" => {
                tokio::time::sleep(Duration::from_millis(900)).await;
                Ok(json!({"answer": "allow"}))
            }
            "runs.started" => Ok(json!({})),
            "runs.exited" => {
                self.log.lock().unwrap().push(format!(
                    "core:exited:{}",
                    params["cause"].as_str().unwrap_or("?")
                ));
                Ok(json!({}))
            }
            "runs.adopt" => match self.adopt_answer.lock().unwrap().clone() {
                Some(e) => Err(e),
                None => Ok(json!({})),
            },
            _ => Err(rpc_error(error_code::NOT_FOUND, "no such thing")),
        }
    }
}

struct EchoExecutor;
#[async_trait]
impl Executor for EchoExecutor {
    async fn execute(&self, op: &str, args: Value) -> Result<Value, RpcError> {
        Ok(json!({"op": op, "args": args}))
    }
}

fn timings() -> LinkTimings {
    LinkTimings {
        backoff_initial: Duration::from_millis(20),
        backoff_max: Duration::from_millis(100),
        handshake_timeout: Duration::from_secs(3),
        ping_interval: Duration::from_millis(100),
        ping_timeout: Duration::from_secs(1),
    }
}

struct Fixture {
    dir: tempfile::TempDir,
    stop: watch::Sender<bool>,
    core: Arc<FakeCore>,
}

fn start_runner() -> Fixture {
    start_runner_with(|_| {})
}

fn start_runner_with(tweak: impl FnOnce(&mut RunnerConfig)) -> Fixture {
    let dir = tempfile::Builder::new()
        .prefix("sr")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut config = RunnerConfig::in_dir(dir.path());
    // These tests may themselves run inside an agent, which carries the session marker.
    config.check_marker = false;
    tweak(&mut config);
    let runner = Runner::bind(config, Arc::new(EchoExecutor)).unwrap();
    let (stop, rx) = watch::channel(false);
    tokio::spawn(runner.run(rx));
    Fixture {
        dir,
        stop,
        core: Arc::new(FakeCore {
            seen: Mutex::new(vec![]),
            adopt_answer: Mutex::new(None),
            log: Arc::new(Mutex::new(vec![])),
        }),
    }
}

fn link_to(f: &Fixture, connector: Arc<dyn Connector>) -> LinkHandle {
    supervise(connector, f.core.clone(), timings(), Arc::new(|_| {}))
}

async fn agent_call(dir: &Path, method: &str, params: Value) -> Result<Value, RpcError> {
    let stream = UnixStream::connect(dir.join("agent.sock")).await.unwrap();
    let (r, w) = stream.into_split();
    let peer = Peer::start(r, w, Arc::new(switchyard_runner::peer::NoIncoming), None);
    peer.call(method, params, T).await
}

async fn connected(link: &mut LinkHandle) {
    assert!(
        link.wait_for(T, |s| matches!(s, LinkStatus::Connected { .. }))
            .await,
        "link never connected, status {:?}",
        link.status()
    );
}

#[tokio::test]
async fn core_runs_operations_on_the_runner() {
    let f = start_runner();
    let mut link = link_to(
        &f,
        Arc::new(UnixConnector {
            path: f.dir.path().join("control.sock"),
        }),
    );
    connected(&mut link).await;
    let out = link
        .call(
            "runner.exec",
            json!({"op": "read_file", "args": {"n": 1}}),
            T,
        )
        .await
        .unwrap();
    assert_eq!(out, json!({"op": "read_file", "args": {"n": 1}}));
}

#[tokio::test]
async fn agent_hook_calls_are_relayed_to_core() {
    let f = start_runner();
    let mut link = link_to(
        &f,
        Arc::new(UnixConnector {
            path: f.dir.path().join("control.sock"),
        }),
    );
    connected(&mut link).await;
    let verdict = agent_call(f.dir.path(), "hook.check", json!({"session_id": "s1"}))
        .await
        .unwrap();
    assert_eq!(verdict, json!({"mode": "allow"}));
    assert_eq!(f.core.seen.lock().unwrap()[0].0, "hook.check");
    // Core's own errors pass through unchanged.
    let err = agent_call(f.dir.path(), "creds.aws", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err.code, error_code::NOT_FOUND);
}

#[tokio::test]
async fn runner_refuses_methods_outside_the_agent_allowlist() {
    let f = start_runner();
    let mut link = link_to(
        &f,
        Arc::new(UnixConnector {
            path: f.dir.path().join("control.sock"),
        }),
    );
    connected(&mut link).await;
    for method in ["sessions.list", "admin.unlock", "hosts.add", "runner.exec"] {
        let err = agent_call(f.dir.path(), method, json!({}))
            .await
            .unwrap_err();
        assert_eq!(err.code, error_code::POLICY_DENIED, "{method}");
    }
    assert!(
        f.core.seen.lock().unwrap().is_empty(),
        "nothing may reach Core"
    );
}

#[tokio::test]
async fn agent_calls_fail_closed_when_core_is_not_connected() {
    let f = start_runner();
    let err = agent_call(f.dir.path(), "hook.check", json!({}))
        .await
        .unwrap_err();
    assert_eq!(err.code, error_code::INTERNAL);
}

#[tokio::test]
async fn disconnect_is_reported_and_the_link_reconnects() {
    let f = start_runner();
    let mut link = supervise_as(
        CORE_A.into(),
        Arc::new(UnixConnector {
            path: f.dir.path().join("control.sock"),
        }),
        f.core.clone(),
        timings(),
        Arc::new(|_| {}),
    );
    connected(&mut link).await;
    // The same Core connecting again replaces its old link, which drops the first link.
    let _usurper = raw_core(f.dir.path(), CORE_A).await;
    assert!(
        link.wait_for(T, |s| matches!(s, LinkStatus::Disconnected { .. }))
            .await,
        "disconnect not noticed"
    );
    // The supervisor then takes control back and calls work again.
    connected(&mut link).await;
    assert!(link.call("runner.ping", Value::Null, T).await.is_ok());
}

#[tokio::test]
async fn calls_fail_fast_while_disconnected() {
    let f = start_runner();
    let dead = f.dir.path().join("missing.sock");
    let link = link_to(&f, Arc::new(UnixConnector { path: dead }));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let err = link.call("runner.ping", Value::Null, T).await.unwrap_err();
    assert!(err.message.contains("disconnected"));
}

#[tokio::test]
async fn runner_shutdown_removes_its_sockets() {
    let f = start_runner();
    assert!(f.dir.path().join("agent.sock").exists());
    f.stop.send(true).unwrap();
    for _ in 0..50 {
        if !f.dir.path().join("agent.sock").exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("socket still present after shutdown");
}

/// Writes an `ssh` stand-in that logs its argv, skips ssh's own options up to `--`, drops the
/// target and runs the remote command locally, as sshd would.
fn fake_ssh(dir: &Path, runner_dir: &Path) -> std::path::PathBuf {
    let bin = env!("CARGO_BIN_EXE_switchyard-runner");
    let script = dir.join("ssh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{log}'\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nshift\nSWITCHYARD_RUNNER_DIR='{rd}' exec '{bin}' \"$@\"\n",
            log = dir.join("argv.log").display(),
            rd = runner_dir.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[tokio::test]
async fn link_works_through_an_ssh_child_process_running_the_real_bridge() {
    let f = start_runner();
    let tools = tempfile::tempdir().unwrap();
    let ssh = fake_ssh(tools.path(), f.dir.path());
    let options = SshOptions {
        program: ssh.display().to_string(),
        remote_command: vec!["bridge".into()],
    };
    let connector = SshConnector::new("sam@build-box", &options).unwrap();
    let mut link = link_to(&f, Arc::new(connector));
    connected(&mut link).await;
    let out = link
        .call("runner.exec", json!({"op": "x"}), T)
        .await
        .unwrap();
    assert_eq!(out["op"], "x");
    let logged = std::fs::read_to_string(tools.path().join("argv.log")).unwrap();
    assert!(logged.contains("StrictHostKeyChecking=yes"));
    assert!(logged.contains("sam@build-box"));
    assert!(!logged.contains("StrictHostKeyChecking=no"));
    // And a remote agent call travels back up the same channel.
    let v = agent_call(f.dir.path(), "hook.check", json!({}))
        .await
        .unwrap();
    assert_eq!(v["mode"], "allow");
}

#[tokio::test]
async fn ssh_failure_is_a_disconnect_not_a_hang() {
    let f = start_runner();
    let tools = tempfile::tempdir().unwrap();
    let script = tools.path().join("ssh");
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'Host key verification failed.' >&2\nexit 255\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let options = SshOptions {
        program: script.display().to_string(),
        remote_command: vec!["bridge".into()],
    };
    let link = link_to(&f, Arc::new(SshConnector::new("host", &options).unwrap()));
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(matches!(
        link.status(),
        LinkStatus::Disconnected { .. } | LinkStatus::Connecting
    ));
    assert!(link.call("runner.ping", Value::Null, T).await.is_err());
}

#[tokio::test]
async fn each_session_has_its_own_agent_socket_and_cannot_speak_for_another() {
    use switchyard_runner::agents::AgentSockets;
    let dir = tempfile::Builder::new()
        .prefix("sr")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut config = RunnerConfig::in_dir(dir.path());
    config.check_marker = false;
    let sockets = AgentSockets::new(
        dir.path().to_path_buf(),
        config.expected_uid,
        Duration::from_secs(5),
    );
    let runner = Runner::bind_with(config, Arc::new(EchoExecutor), sockets.clone()).unwrap();
    let (_stop, rx) = watch::channel(false);
    tokio::spawn(runner.run(rx));
    let core = Arc::new(FakeCore {
        seen: Mutex::new(vec![]),
        adopt_answer: Mutex::new(None),
        log: Arc::new(Mutex::new(vec![])),
    });
    let mut link = supervise(
        Arc::new(UnixConnector {
            path: dir.path().join("control.sock"),
        }),
        core.clone(),
        timings(),
        Arc::new(|_| {}),
    );
    connected(&mut link).await;

    let one = sockets.open("session-one").unwrap();
    let two = sockets.open("session-two").unwrap();
    assert_ne!(one, two);
    let call = |socket: std::path::PathBuf, session: &'static str| async move {
        let stream = UnixStream::connect(socket).await.unwrap();
        let (r, w) = stream.into_split();
        let peer = Peer::start(r, w, Arc::new(switchyard_runner::peer::NoIncoming), None);
        peer.call("hook.check", json!({"session_id": session}), T)
            .await
    };
    assert_eq!(
        call(one.clone(), "session-one").await.unwrap(),
        json!({"mode": "allow"})
    );
    // Another session's id on this socket never reaches Core.
    let refused = call(one.clone(), "session-two").await.unwrap_err();
    assert_eq!(refused.code, error_code::NOT_FOUND);
    let refused = call(two.clone(), "session-one").await.unwrap_err();
    assert_eq!(refused.code, error_code::NOT_FOUND);
    assert_eq!(
        core.seen.lock().unwrap().len(),
        1,
        "only the first call travelled up"
    );

    sockets.close("session-one");
    assert!(
        UnixStream::connect(&one).await.is_err(),
        "closed with the session"
    );
    assert!(UnixStream::connect(&two).await.is_ok());
}

#[tokio::test]
async fn an_agent_may_wait_for_the_owner_longer_than_for_other_answers() {
    use switchyard_runner::agents::AgentSockets;
    let dir = tempfile::Builder::new()
        .prefix("sr")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut config = RunnerConfig::in_dir(dir.path());
    config.upstream_timeout = Duration::from_millis(200);
    config.check_marker = false;
    let sockets = AgentSockets::new(
        dir.path().to_path_buf(),
        config.expected_uid,
        config.upstream_timeout,
    );
    let shared = config.agent_socket.clone();
    let runner = Runner::bind_with(config, Arc::new(EchoExecutor), sockets.clone()).unwrap();
    let (_stop, rx) = watch::channel(false);
    tokio::spawn(runner.run(rx));
    let core = Arc::new(FakeCore {
        seen: Mutex::new(vec![]),
        adopt_answer: Mutex::new(None),
        log: Arc::new(Mutex::new(vec![])),
    });
    let mut link = supervise(
        Arc::new(UnixConnector {
            path: dir.path().join("control.sock"),
        }),
        core,
        timings(),
        Arc::new(|_| {}),
    );
    connected(&mut link).await;
    for socket in [sockets.open("s1").unwrap(), shared] {
        let stream = UnixStream::connect(&socket).await.unwrap();
        let (r, w) = stream.into_split();
        let peer = Peer::start(r, w, Arc::new(switchyard_runner::peer::NoIncoming), None);
        let answer = peer
            .call(
                "hook.permission",
                json!({"session_id": "s1", "wait_seconds": 5}),
                T,
            )
            .await;
        assert_eq!(answer.unwrap(), json!({"answer": "allow"}), "{socket:?}");
    }

    // One agent that asks without end holds up only itself.
    let busy = sockets.open("busy").unwrap();
    let mut asked = tokio::task::JoinSet::new();
    let mut peers = Vec::new();
    for method in [
        "creds.git",
        "creds.git",
        "hook.permission",
        "hook.permission",
    ] {
        let (r, w) = UnixStream::connect(&busy).await.unwrap().into_split();
        let peer = Peer::start(r, w, Arc::new(switchyard_runner::peer::NoIncoming), None);
        for _ in 0..30 {
            let peer = peer.clone();
            let params = json!({"session_id": "busy", "wait_seconds": 5});
            asked.spawn(async move { peer.call(method, params, T).await });
        }
        peers.push(peer);
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    let (r, w) = UnixStream::connect(sockets.path_for("s1"))
        .await
        .unwrap()
        .into_split();
    let other = Peer::start(r, w, Arc::new(switchyard_runner::peer::NoIncoming), None);
    let quick = Duration::from_millis(400);
    let answer = other
        .call("hook.check", json!({"session_id": "s1"}), quick)
        .await;
    assert_eq!(answer.unwrap(), json!({"mode": "allow"}));
    // What it cannot ask any more is refused in words for the owner.
    let refused = peers[3]
        .call("hook.permission", json!({"session_id": "busy"}), quick)
        .await
        .unwrap_err();
    assert!(
        refused.message.contains("Answer them in Switchyard"),
        "{}",
        refused.message
    );
    asked.shutdown().await;
}

#[tokio::test]
async fn the_control_socket_serves_only_the_holder_of_the_link_key() {
    use switchyard_runner::linkkey;
    use switchyard_runner::server::LinkAuth;
    use tokio::io::AsyncWriteExt;
    let dir = tempfile::Builder::new()
        .prefix("sr")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let key = linkkey::generate().unwrap();
    let mut config = RunnerConfig::in_dir(dir.path());
    config.auth = LinkAuth::KeyHash(linkkey::sha256_hex(key.as_bytes()));
    let runner = Runner::bind(config, Arc::new(EchoExecutor)).unwrap();
    let (_stop, rx) = watch::channel(false);
    tokio::spawn(runner.run(rx));
    let tools = tempfile::tempdir().unwrap();
    let ssh = fake_ssh(tools.path(), dir.path());
    let options = SshOptions {
        program: ssh.display().to_string(),
        remote_command: vec!["bridge".into()],
    };
    let core = Arc::new(FakeCore {
        seen: Mutex::new(vec![]),
        adopt_answer: Mutex::new(None),
        log: Arc::new(Mutex::new(vec![])),
    });
    let with = |key: Option<String>| {
        let connector = SshConnector::new("u@box", &options)
            .unwrap()
            .with_key(Arc::new(move || key.clone()));
        supervise(
            Arc::new(connector),
            core.clone(),
            timings(),
            Arc::new(|_| {}),
        )
    };

    // No key and a wrong key never connect.
    for bad in [None, Some(linkkey::generate().unwrap())] {
        let mut link = with(bad);
        assert!(
            !link
                .wait_for(Duration::from_millis(1200), |s| matches!(
                    s,
                    LinkStatus::Connected { .. }
                ))
                .await
        );
    }
    // A bare process of the same user, speaking straight to the socket, is refused too.
    let mut raw = UnixStream::connect(dir.path().join("control.sock"))
        .await
        .unwrap();
    raw.write_all(
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"runner.exec\",\"params\":{\"op\":\"x\"}}\n",
    )
    .await
    .unwrap();
    let mut buf = [0u8; 16];
    let n = tokio::io::AsyncReadExt::read(&mut raw, &mut buf)
        .await
        .unwrap_or(0);
    assert_eq!(n, 0, "no answer for an unauthenticated peer");

    // The right key connects, and a later stranger cannot displace the live link.
    let mut good = with(Some(key));
    connected(&mut good).await;
    let mut stranger = UnixStream::connect(dir.path().join("control.sock"))
        .await
        .unwrap();
    stranger.write_all(b"AUTH nope\n").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let out = good
        .call("runner.exec", json!({"op": "still-here"}), T)
        .await
        .unwrap();
    assert_eq!(out["op"], "still-here");
}

// ---------------------------------------------------------------------------------------------
// Launches and runs (docs/direct-terminal.md, section 7). `FakeRun` stands in for the
// `yard run --host` that T2 builds: it speaks the same lines on run.sock.
// ---------------------------------------------------------------------------------------------

use switchyard_runner::peer::NoIncoming;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;

struct FakeRun {
    writer: tokio::net::unix::OwnedWriteHalf,
    lines: mpsc::UnboundedReceiver<Value>,
    notes: std::collections::VecDeque<Value>,
    next: u64,
}

impl FakeRun {
    async fn connect(dir: &Path) -> FakeRun {
        let stream = UnixStream::connect(dir.join("run.sock")).await.unwrap();
        let (r, writer) = stream.into_split();
        let (tx, lines) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            let mut r = BufReader::new(r).lines();
            while let Ok(Some(line)) = r.next_line().await {
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = tx.send(v);
                }
            }
        });
        FakeRun {
            writer,
            lines,
            notes: Default::default(),
            next: 0,
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.next += 1;
        let id = self.next;
        let line = format!(
            "{}\n",
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})
        );
        self.writer.write_all(line.as_bytes()).await.unwrap();
        loop {
            let v = tokio::time::timeout(T, self.lines.recv())
                .await
                .expect("no answer on run.sock")
                .expect("run.sock closed");
            if v.get("id").and_then(Value::as_u64) == Some(id) {
                return match v.get("error") {
                    Some(e) => Err(serde_json::from_value(e.clone()).unwrap()),
                    None => Ok(v["result"].clone()),
                };
            }
            self.notes.push_back(v);
        }
    }

    async fn claim(&mut self, session: &str) -> Result<Value, RpcError> {
        self.call("runs.claim", json!({"session_id": session}))
            .await
    }

    async fn started(&mut self, run_id: &str, pid: u32) -> Result<Value, RpcError> {
        self.call(
            "runs.started",
            json!({"run_id": run_id, "pid": pid, "pgid": pid, "process_start_time": 1_000_000}),
        )
        .await
    }

    async fn exited(
        &mut self,
        session: &str,
        run_id: &str,
        cause: &str,
    ) -> Result<Value, RpcError> {
        self.call(
            "runs.exited",
            json!({"session_id": session, "run_id": run_id, "exit_code": 0, "cause": cause}),
        )
        .await
    }

    /// The next notification (no id) of this method, within `within`.
    async fn note(&mut self, method: &str, within: Duration) -> bool {
        if let Some(i) = self.notes.iter().position(|n| n["method"] == method) {
            self.notes.remove(i);
            return true;
        }
        let deadline = tokio::time::Instant::now() + within;
        while let Ok(Some(v)) = tokio::time::timeout_at(deadline, self.lines.recv()).await {
            if v.get("id").is_none() && v["method"] == method {
                return true;
            }
            self.notes.push_back(v);
        }
        false
    }
}

/// A pid no process has: the run's CLI in tests that are not about who may claim.
const CLI_PID: u32 = 3_999_999;

fn launch_json(run_id: &str, generation: u64, secret: &str) -> Value {
    json!({
        "run_id": run_id, "generation": generation, "kind": "local",
        "argv": ["/bin/sh", "-c", "true"], "env": {"API_TOKEN": secret}, "cwd": "/tmp",
        "stop": {"term_wait_ms": 200, "kill_wait_ms": 100}
    })
}

async fn offer(
    link: &LinkHandle,
    session: &str,
    run_id: &str,
    generation: u64,
) -> Result<Value, RpcError> {
    offer_with(
        link,
        session,
        launch_json(run_id, generation, "s3cret-value"),
        generation,
    )
    .await
}

async fn offer_with(
    link: &LinkHandle,
    session: &str,
    launch: Value,
    generation: u64,
) -> Result<Value, RpcError> {
    link.call(
        "offer_launch",
        json!({"session_id": session, "generation": generation, "launch": launch}),
        T,
    )
    .await
}

fn fast() -> impl FnOnce(&mut RunnerConfig) {
    |c| {
        c.timings = RunTimings {
            offer_ttl: Duration::from_secs(30),
            link_loss_stop: Duration::from_millis(600),
            stale_controller: Duration::from_millis(400),
            adoption_window: Duration::from_millis(150),
            stop_margin: Duration::from_millis(400),
        }
    }
}

/// For the tests of an offer that nobody claims in time.
fn short_offers() -> impl FnOnce(&mut RunnerConfig) {
    |c| {
        fast()(c);
        c.timings.offer_ttl = Duration::from_millis(500);
    }
}

async fn linked(f: &Fixture, core_id: &str) -> LinkHandle {
    let mut link = supervise_as(
        core_id.into(),
        Arc::new(UnixConnector {
            path: f.dir.path().join("control.sock"),
        }),
        f.core.clone(),
        LinkTimings {
            // The link and the test share a thread: starting a program on a busy machine must not
            // look like a lost link, which takes the offers away.
            ping_timeout: Duration::from_secs(30),
            ..timings()
        },
        Arc::new(|_| {}),
    );
    connected(&mut link).await;
    link
}

fn seen(f: &Fixture, method: &str) -> Vec<Value> {
    f.core
        .seen
        .lock()
        .unwrap()
        .iter()
        .filter(|(m, _)| m == method)
        .map(|(_, p)| p.clone())
        .collect()
}

#[derive(Default)]
struct FakeSweeper {
    log: Arc<Mutex<Vec<String>>>,
}

/// Something of the session is there for as long as this is true, whatever is done to it.
struct Stuck(Arc<std::sync::atomic::AtomicBool>);

impl Sweeper for Stuck {
    fn sweep_session(&self, _: &str, _: &std::collections::HashSet<String>) -> usize {
        1
    }
    fn sweep_all(&self, _: &std::collections::HashSet<String>) -> usize {
        0
    }
    fn remains(&self, _: &str) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[tokio::test]
async fn no_launch_is_handed_out_while_something_of_the_earlier_run_does_not_end() {
    let stuck = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let f = start_runner_with(|c| {
        fast()(c);
        c.sweeper = Arc::new(Stuck(stuck.clone()));
    });
    let link = linked(&f, CORE_A).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    let mut run = FakeRun::connect(f.dir.path()).await;
    let err = run.claim("s1").await.unwrap_err();
    assert_eq!(err.code, error_code::CONFLICT); // `yard run` claims again after this one
    assert!(err.message.contains("does not end"), "{}", err.message);
    // The offer waits for it.
    stuck.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(run.claim("s1").await.unwrap()["run_id"], "r1");
}

impl Sweeper for FakeSweeper {
    fn sweep_session(&self, id: &str, live: &std::collections::HashSet<String>) -> usize {
        let mut live: Vec<_> = live.iter().cloned().collect();
        live.sort();
        self.log
            .lock()
            .unwrap()
            .push(format!("session:{id}:live={}", live.join(",")));
        0
    }
    fn sweep_all(&self, live: &std::collections::HashSet<String>) -> usize {
        let mut live: Vec<_> = live.iter().cloned().collect();
        live.sort();
        self.log
            .lock()
            .unwrap()
            .push(format!("all:live={}", live.join(",")));
        0
    }
}

/// A runner whose sweeper and Core write to one log.
fn start_with_sweeper() -> (Fixture, Arc<Mutex<Vec<String>>>) {
    let log = Arc::new(Mutex::new(vec![]));
    let sweeper = Arc::new(FakeSweeper { log: log.clone() });
    let mut f = start_runner_with(|c| {
        fast()(c);
        c.sweeper = sweeper;
    });
    f.core = Arc::new(FakeCore {
        seen: Mutex::new(vec![]),
        adopt_answer: Mutex::new(None),
        log: log.clone(),
    });
    (f, log)
}

#[tokio::test]
async fn host_side_claims_once_within_30s() {
    let f = start_runner_with(short_offers());
    let link = linked(&f, CORE_A).await;
    let mut run = FakeRun::connect(f.dir.path()).await;

    offer(&link, "s1", "r1", 1).await.unwrap();
    let launch = run.claim("s1").await.unwrap();
    assert_eq!(launch["run_id"], "r1");
    assert_eq!(launch["env"]["API_TOKEN"], "s3cret-value");
    assert_eq!(launch["argv"][0], "/bin/sh");
    // Once: a second claim, from here or from another connection, finds nothing.
    let again = run.claim("s1").await.unwrap_err();
    assert_eq!(again.code, error_code::CONFLICT);
    let mut other = FakeRun::connect(f.dir.path()).await;
    assert_eq!(
        other.claim("s1").await.unwrap_err().code,
        error_code::CONFLICT
    );

    // Within the time (here 0.5 s instead of 30 s): claimed. After it: gone, and not claimable.
    offer(&link, "s2", "r2", 1).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    let late = other.claim("s2").await.unwrap_err();
    assert_eq!(late.code, error_code::CONFLICT);
    assert!(
        late.message.contains("nothing is offered"),
        "{}",
        late.message
    );
}

#[tokio::test]
async fn a_launch_offered_twice_is_not_started_twice() {
    let f = start_runner_with(short_offers());
    let link = linked(&f, CORE_A).await;
    let mut run = FakeRun::connect(f.dir.path()).await;

    offer(&link, "s1", "r1", 5).await.unwrap();
    // The same offer again (its answer was lost): fine, and the time is not extended.
    tokio::time::sleep(Duration::from_millis(300)).await;
    offer(&link, "s1", "r1", 5).await.unwrap();
    // An older generation, or another launch with the same generation, is refused.
    assert_eq!(
        offer(&link, "s1", "r0", 4).await.unwrap_err().code,
        error_code::CONFLICT
    );
    assert_eq!(
        offer(&link, "s1", "rX", 5).await.unwrap_err().code,
        error_code::CONFLICT
    );
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(
        run.claim("s1").await.unwrap_err().code,
        error_code::CONFLICT,
        "expired from the first offer"
    );

    // A newer generation replaces an unclaimed offer: only the newer one can be claimed.
    offer(&link, "s2", "a", 1).await.unwrap();
    offer(&link, "s2", "b", 2).await.unwrap();
    assert_eq!(run.claim("s2").await.unwrap()["run_id"], "b");
    // And once claimed, the same generation is not accepted again.
    assert_eq!(
        offer(&link, "s2", "b", 2).await.unwrap_err().code,
        error_code::CONFLICT
    );
    let mut second = FakeRun::connect(f.dir.path()).await;
    assert_eq!(
        second.claim("s2").await.unwrap_err().code,
        error_code::CONFLICT
    );
}

#[tokio::test]
async fn a_refused_offer_never_repeats_what_it_was_sent() {
    let f = start_runner_with(fast());
    let link = linked(&f, CORE_A).await;
    let secret = "hunter2-do-not-echo";
    let bad = [
        // Wrong types where the secret sits.
        json!({"session_id": "s1", "generation": secret, "launch": launch_json("r", 1, secret)}),
        json!({"session_id": "s1", "generation": 1, "launch": {"run_id": 7, "argv": secret, "env": {"K": secret}}}),
        json!({"session_id": "s1", "generation": 1, "launch": {"run_id": "r", "generation": 1, "kind": secret, "argv": ["/bin/sh"], "env": {"K": secret}}}),
        json!({"session_id": "s1", "generation": 1, "launch": {"run_id": "r", "generation": 1, "kind": "local", "argv": ["/bin/sh"], "env": {"K": 5, "S": secret}}}),
        // Mismatched generation, an ssh launch and a relative program.
        json!({"session_id": "s1", "generation": 2, "launch": launch_json("r", 1, secret)}),
        json!({"session_id": "s1", "generation": 1, "launch": {"run_id": "r", "generation": 1, "kind": "ssh", "argv": ["ssh"], "env": {"K": secret}}}),
        json!({"session_id": "s1", "generation": 1, "launch": {"run_id": "r", "generation": 1, "kind": "local", "argv": ["claude"], "env": {"K": secret}}}),
    ];
    for params in bad {
        let err = link.call("offer_launch", params, T).await.unwrap_err();
        assert!(
            !err.message.contains(secret),
            "error repeats a secret: {}",
            err.message
        );
        assert_ne!(err.code, error_code::INTERNAL, "{}", err.message);
    }
    // Nothing of the refused offers was kept.
    let mut run = FakeRun::connect(f.dir.path()).await;
    assert_eq!(
        run.claim("s1").await.unwrap_err().code,
        error_code::CONFLICT
    );
}

#[tokio::test]
async fn link_down_60s_stops_runs() {
    // 60 s is 0.6 s here.
    let f = start_runner_with(fast());
    let link = linked(&f, CORE_A).await;
    let mut run = FakeRun::connect(f.dir.path()).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    run.claim("s1").await.unwrap();
    run.started("r1", CLI_PID).await.unwrap();
    assert_eq!(seen(&f, "runs.started").len(), 1, "relayed up the link");

    drop(link);
    assert!(
        !run.note("stop", Duration::from_millis(300)).await,
        "not before the time"
    );
    assert!(
        run.note("stop", Duration::from_secs(2)).await,
        "stopped once the time passed"
    );
    run.exited("s1", "r1", "stopped").await.unwrap();

    // Core is told when it is back, with the cause that explains it.
    let _again = linked(&f, CORE_A).await;
    for _ in 0..50 {
        if !seen(&f, "runs.exited").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let exited = seen(&f, "runs.exited");
    assert_eq!(exited.len(), 1);
    assert_eq!(exited[0]["cause"], "connection");
    assert_eq!(exited[0]["session_id"], "s1");
}

#[tokio::test]
async fn a_link_back_in_time_keeps_the_run_and_tells_core_it_is_alive() {
    let f = start_runner_with(fast());
    let link = linked(&f, CORE_A).await;
    let mut run = FakeRun::connect(f.dir.path()).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    run.claim("s1").await.unwrap();
    run.started("r1", CLI_PID).await.unwrap();

    drop(link);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let _back = linked(&f, CORE_A).await;
    assert!(
        !run.note("stop", Duration::from_millis(1200)).await,
        "no stop: the link was back in time"
    );
    let adopts = seen(&f, "runs.adopt");
    assert_eq!(adopts.len(), 1);
    assert_eq!(adopts[0]["run_id"], "r1");
}

#[tokio::test]
async fn a_link_back_while_the_stop_runs_does_not_undo_it() {
    let f = start_runner_with(fast());
    let link = linked(&f, CORE_A).await;
    let mut run = FakeRun::connect(f.dir.path()).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    run.claim("s1").await.unwrap();
    run.started("r1", CLI_PID).await.unwrap();

    drop(link);
    assert!(run.note("stop", Duration::from_secs(2)).await);
    // The stop is on its way; the link returns before the run has ended.
    let back = linked(&f, CORE_A).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        seen(&f, "runs.adopt").is_empty(),
        "a run that is stopping is not announced as alive"
    );
    // A new launch for the session waits for the old run, as always.
    offer(&back, "s1", "r2", 2).await.unwrap();
    let mut next = FakeRun::connect(f.dir.path()).await;
    let waiting = tokio::spawn(async move { (next.claim("s1").await, next) });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !waiting.is_finished(),
        "the claim waits for the old run to end"
    );
    run.exited("s1", "r1", "stopped").await.unwrap();
    let (claimed, _next) = waiting.await.unwrap();
    assert_eq!(claimed.unwrap()["run_id"], "r2");
    let exited = seen(&f, "runs.exited");
    assert_eq!(exited.len(), 1);
    assert_eq!(exited[0]["cause"], "connection");
}

#[tokio::test]
async fn new_launch_stops_the_old_run_first() {
    let (f, log) = start_with_sweeper();
    let link = linked(&f, CORE_A).await;
    let mut old = FakeRun::connect(f.dir.path()).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    old.claim("s1").await.unwrap();
    old.started("r1", CLI_PID).await.unwrap();

    offer(&link, "s1", "r2", 2).await.unwrap();
    let mut new = FakeRun::connect(f.dir.path()).await;
    let claim = tokio::spawn(async move { (new.claim("s1").await, new) });
    assert!(
        old.note("stop", Duration::from_secs(2)).await,
        "the old run is told to stop"
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !claim.is_finished(),
        "the new launch is not handed out while the old run is alive"
    );
    old.exited("s1", "r1", "stopped").await.unwrap();
    let (launch, _new) = claim.await.unwrap();
    assert_eq!(launch.unwrap()["run_id"], "r2");
    // The old run's leftovers were swept first, and the report said it was a restart.
    let log = log.lock().unwrap().clone();
    assert!(log.iter().any(|l| l == "session:s1:live="), "{log:?}");
    assert_eq!(seen(&f, "runs.exited")[0]["cause"], "restart");
}

#[tokio::test]
async fn an_old_run_that_will_not_stop_blocks_the_new_launch_and_keeps_the_offer() {
    let f = start_runner_with(fast());
    let link = linked(&f, CORE_A).await;
    let mut old = FakeRun::connect(f.dir.path()).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    old.claim("s1").await.unwrap();
    old.started("r1", CLI_PID).await.unwrap();
    offer(&link, "s1", "r2", 2).await.unwrap();
    let mut new = FakeRun::connect(f.dir.path()).await;
    // The old run ignores `stop`: 200 ms + 100 ms + margin 400 ms, then the claim is refused.
    let err = new.claim("s1").await.unwrap_err();
    assert_eq!(err.code, error_code::CONFLICT);
    assert!(err.message.contains("still ending"), "{}", err.message);
    // Nothing was killed on a guess, and the offer is still there for the next try.
    old.exited("s1", "r1", "stopped").await.unwrap();
    assert_eq!(new.claim("s1").await.unwrap()["run_id"], "r2");
}

#[tokio::test]
async fn the_end_of_a_run_that_nobody_adopted_is_reported() {
    let (f, log) = start_with_sweeper();
    let link = linked(&f, CORE_A).await;
    let mut run = FakeRun::connect(f.dir.path()).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    run.claim("s1").await.unwrap();
    run.started("r1", CLI_PID).await.unwrap();
    drop(run); // connection gone, nothing reported, and nobody comes back
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while seen(&f, "runs.exited").is_empty() && std::time::Instant::now() < until {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        seen(&f, "runs.exited").first().map(|e| e["run_id"].clone()),
        Some(json!("r1")),
        "Core waits for a run that is over"
    );
    assert!(log.lock().unwrap().iter().any(|l| l == "session:s1:live="));
}

#[tokio::test]
async fn an_old_run_whose_yard_run_vanished_is_swept_before_the_new_launch() {
    let (f, log) = start_with_sweeper();
    let link = linked(&f, CORE_A).await;
    let old = {
        let mut old = FakeRun::connect(f.dir.path()).await;
        offer(&link, "s1", "r1", 1).await.unwrap();
        old.claim("s1").await.unwrap();
        old.started("r1", CLI_PID).await.unwrap();
        old
    };
    drop(old); // connection gone, nothing reported
    tokio::time::sleep(Duration::from_millis(50)).await;
    offer(&link, "s1", "r2", 2).await.unwrap();
    let mut new = FakeRun::connect(f.dir.path()).await;
    assert_eq!(new.claim("s1").await.unwrap()["run_id"], "r2");
    assert!(log
        .lock()
        .unwrap()
        .iter()
        .any(|l| l.starts_with("session:s1:")));
}

#[tokio::test]
async fn leftovers_are_swept_before_the_exit_is_reported_and_live_sessions_are_left_alone() {
    let (f, log) = start_with_sweeper();
    let link = linked(&f, CORE_A).await;
    let mut a = FakeRun::connect(f.dir.path()).await;
    let mut b = FakeRun::connect(f.dir.path()).await;
    offer(&link, "sa", "ra", 1).await.unwrap();
    offer(&link, "sb", "rb", 1).await.unwrap();
    a.claim("sa").await.unwrap();
    b.claim("sb").await.unwrap();
    a.exited("sa", "ra", "exited").await.unwrap();
    for _ in 0..50 {
        if !seen(&f, "runs.exited").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let log = log.lock().unwrap().clone();
    let swept = log
        .iter()
        .position(|l| l == "session:sa:live=sb")
        .expect("swept with sb live");
    let told = log
        .iter()
        .position(|l| l.starts_with("core:exited"))
        .expect("Core told");
    assert!(swept < told, "{log:?}");
}

#[tokio::test]
async fn a_reconnect_sweeps_what_belongs_to_no_live_run() {
    let (f, log) = start_with_sweeper();
    let link = linked(&f, CORE_A).await;
    let mut a = FakeRun::connect(f.dir.path()).await;
    offer(&link, "sa", "ra", 1).await.unwrap();
    a.claim("sa").await.unwrap();
    drop(link);
    let _again = linked(&f, CORE_A).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let log = log.lock().unwrap().clone();
    assert!(log.iter().any(|l| l == "all:live=sa"), "{log:?}");
}

#[tokio::test]
async fn agent_cannot_reach_run_sock() {
    let f = start_runner_with(fast());
    let link = linked(&f, CORE_A).await;
    offer(&link, "s1", "r1", 1).await.unwrap();

    // The agent sockets never serve runs, whatever they are asked.
    for method in [
        "runs.claim",
        "runs.started",
        "runs.exited",
        "runs.adopt",
        "offer_launch",
    ] {
        let err = agent_call(f.dir.path(), method, json!({"session_id": "s1"}))
            .await
            .unwrap_err();
        assert_eq!(err.code, error_code::POLICY_DENIED, "{method}");
    }
    // run.sock serves nothing but the four run methods.
    let mut run = FakeRun::connect(f.dir.path()).await;
    for method in ["hook.check", "runner.exec", "sessions.list"] {
        let err = run.call(method, json!({})).await.unwrap_err();
        assert_eq!(err.code, error_code::POLICY_DENIED, "{method}");
    }
    // A process under a registered run's CLI (here: the test process is that CLI) is an agent.
    let mut legit = FakeRun::connect(f.dir.path()).await;
    offer(&link, "s2", "r2", 1).await.unwrap();
    legit.claim("s2").await.unwrap();
    legit.started("r2", std::process::id()).await.unwrap();
    let mut agent = FakeRun::connect(f.dir.path()).await;
    let err = agent.claim("s1").await.unwrap_err();
    assert_eq!(err.code, error_code::POLICY_DENIED, "{}", err.message);
    let err = agent
        .call("runs.adopt", json!({"session_id": "s9", "run_id": "x", "generation": 1, "pid": 1, "pgid": 1, "process_start_time": 1}))
        .await
        .unwrap_err();
    assert_eq!(err.code, error_code::POLICY_DENIED);
    // The refused claim left the offer where it was.
    assert_eq!(seen(&f, "runs.adopt").len(), 0);
}

#[tokio::test]
async fn only_the_core_of_the_host_can_offer_or_exec() {
    let f = start_runner_with(fast());
    let stream = UnixStream::connect(f.dir.path().join("control.sock"))
        .await
        .unwrap();
    let (r, w) = stream.into_split();
    let peer = Peer::start(r, w, Arc::new(NoIncoming), None);
    for (method, params) in [
        ("offer_launch", json!({})),
        ("runner.exec", json!({"op": "home"})),
        ("runner.ping", json!({})),
    ] {
        let err = peer.call(method, params, T).await.unwrap_err();
        assert_eq!(err.code, error_code::POLICY_DENIED, "{method} before hello");
    }
}

#[tokio::test]
async fn started_and_exited_are_scoped_to_their_host() {
    let f = start_runner_with(fast());
    let link = linked(&f, CORE_A).await;
    let mut a = FakeRun::connect(f.dir.path()).await;
    let mut b = FakeRun::connect(f.dir.path()).await;
    offer(&link, "sa", "ra", 1).await.unwrap();
    offer(&link, "sb", "rb", 1).await.unwrap();
    a.claim("sa").await.unwrap();
    b.claim("sb").await.unwrap();

    // One run cannot speak for another, for a session it does not hold, or for no run at all.
    assert_eq!(
        a.started("rb", 1).await.unwrap_err().code,
        error_code::NOT_FOUND
    );
    assert_eq!(
        a.exited("sb", "rb", "exited").await.unwrap_err().code,
        error_code::NOT_FOUND
    );
    assert_eq!(
        a.exited("sb", "ra", "exited").await.unwrap_err().code,
        error_code::NOT_FOUND
    );
    assert_eq!(
        a.exited("sa", "nope", "exited").await.unwrap_err().code,
        error_code::NOT_FOUND
    );
    assert_eq!(
        a.exited("sz", "nope", "exited").await.unwrap_err().code,
        error_code::NOT_FOUND
    );
    assert!(seen(&f, "runs.started").is_empty() && seen(&f, "runs.exited").is_empty());

    // Their own reports go up, with the session and run they belong to.
    a.started("ra", CLI_PID).await.unwrap();
    a.exited("sa", "ra", "terminal_closed").await.unwrap();
    for _ in 0..50 {
        if !seen(&f, "runs.exited").is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(seen(&f, "runs.started")[0]["run_id"], "ra");
    let exited = seen(&f, "runs.exited");
    assert_eq!(
        (
            exited[0]["session_id"].as_str(),
            exited[0]["run_id"].as_str()
        ),
        (Some("sa"), Some("ra"))
    );
}

#[tokio::test]
async fn adopting_a_run_the_runner_does_not_know_is_checked_with_core() {
    let f = start_runner_with(fast());
    let _link = linked(&f, CORE_A).await;
    let mut run = FakeRun::connect(f.dir.path()).await;
    let params = json!({"session_id": "s1", "run_id": "r1", "generation": 3, "pid": CLI_PID, "pgid": CLI_PID, "process_start_time": 7});
    // Core says it does not know the run: the answer is passed on, so `yard run` stops its CLI.
    *f.core.adopt_answer.lock().unwrap() = Some(rpc_error(error_code::CONFLICT, "unknown run"));
    let err = run.call("runs.adopt", params.clone()).await.unwrap_err();
    assert_eq!(err.code, error_code::CONFLICT);
    // Core knows it: it is a live run again, and a new launch for the session has to wait for it.
    *f.core.adopt_answer.lock().unwrap() = None;
    run.call("runs.adopt", params).await.unwrap();
    let link = linked(&f, CORE_A).await;
    offer(&link, "s1", "r2", 4).await.unwrap();
    let mut next = FakeRun::connect(f.dir.path()).await;
    // The adopted run has the default stop plan, so the claim waits for it.
    let claim = tokio::spawn(async move { next.claim("s1").await });
    assert!(run.note("stop", Duration::from_secs(1)).await);
    run.exited("s1", "r1", "stopped").await.unwrap();
    assert_eq!(claim.await.unwrap().unwrap()["run_id"], "r2");
}

#[tokio::test]
async fn a_second_core_cannot_take_a_host_that_is_in_use() {
    let f = start_runner_with(fast());
    let a = linked(&f, CORE_A).await;
    let mut run = FakeRun::connect(f.dir.path()).await;
    offer(&a, "s1", "r1", 1).await.unwrap();
    run.claim("s1").await.unwrap();
    run.started("r1", CLI_PID).await.unwrap();
    offer(&a, "s2", "r2", 1).await.unwrap();

    // Core B is turned away, and nothing of A's is touched.
    let err = try_raw_core(f.dir.path(), CORE_B, 2)
        .await
        .map(|_| ())
        .unwrap_err();
    assert_eq!(err.code, error_code::CONFLICT);
    assert!(err.message.contains("another Core"), "{}", err.message);
    assert!(a.call("runner.ping", Value::Null, T).await.is_ok());
    assert!(!run.note("stop", Duration::from_millis(300)).await);
    let mut other = FakeRun::connect(f.dir.path()).await;
    assert_eq!(
        other.claim("s2").await.unwrap()["run_id"],
        "r2",
        "A's offer is still A's"
    );
}

#[tokio::test]
async fn a_core_that_went_silent_loses_the_host_and_its_runs_are_not_inherited() {
    let f = start_runner_with(fast());
    // Core A talks by hand and then stops answering: its link looks alive but is not.
    let a = raw_core(f.dir.path(), CORE_A).await;
    a.call(
        "offer_launch",
        json!({"session_id": "s1", "generation": 1, "launch": launch_json("r1", 1, "x")}),
        T,
    )
    .await
    .unwrap();
    let mut run = FakeRun::connect(f.dir.path()).await;
    run.claim("s1").await.unwrap();
    a.call(
        "offer_launch",
        json!({"session_id": "s2", "generation": 1, "launch": launch_json("r2", 1, "x")}),
        T,
    )
    .await
    .unwrap();

    tokio::time::sleep(Duration::from_millis(500)).await; // longer than the stale time
    let b = linked(&f, CORE_B).await;
    // B owns nothing of A's: A's run is stopped, A's offer is gone, and B hears nothing of them.
    assert!(run.note("stop", Duration::from_secs(1)).await);
    let mut other = FakeRun::connect(f.dir.path()).await;
    assert_eq!(
        other.claim("s2").await.unwrap_err().code,
        error_code::CONFLICT
    );
    run.exited("s1", "r1", "stopped").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        seen(&f, "runs.exited").is_empty(),
        "B is not told about A's run"
    );
    assert!(seen(&f, "runs.adopt").is_empty());
    drop(b);
}

#[tokio::test]
async fn a_core_that_speaks_protocol_1_is_told_to_update() {
    let f = start_runner();
    let err = match try_raw_core(f.dir.path(), CORE_A, 1).await {
        Err(e) => e,
        Ok(_) => panic!("an old Core was accepted"),
    };
    assert!(err.message.contains("update Switchyard"), "{}", err.message);
}

/// A Runner of the first protocol, as an old host would run it.
struct OldRunner;

#[async_trait]
impl Handler for OldRunner {
    async fn handle(&self, method: &str, _params: Value) -> Result<Value, RpcError> {
        match method {
            "runner.hello" => Ok(json!({"runner_version": "0.1.1", "protocol": 1})),
            "runner.ping" => Ok(json!({})),
            _ => Err(rpc_error(error_code::METHOD_NOT_FOUND, "unknown")),
        }
    }
}

#[tokio::test]
async fn protocol_1_runner_is_reported_as_needing_update() {
    let dir = tempfile::Builder::new()
        .prefix("sr")
        .tempdir_in("/tmp")
        .unwrap();
    let path = dir.path().join("old.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            let (r, w) = stream.into_split();
            let peer = Peer::start(r, w, Arc::new(OldRunner), None);
            tokio::spawn(async move { peer.closed().await });
        }
    });
    let mut link = supervise(
        Arc::new(UnixConnector { path }),
        Arc::new(NoIncoming),
        timings(),
        Arc::new(|_| {}),
    );
    assert!(
        link.wait_for(
            T,
            |s| matches!(s, LinkStatus::NeedsUpdate { runner_version } if runner_version == "0.1.1")
        )
        .await,
        "status {:?}",
        link.status()
    );
    // Nothing is sent to it.
    let err = link
        .call("runner.exec", json!({"op": "home"}), T)
        .await
        .unwrap_err();
    assert!(err.message.contains("disconnected"), "{}", err.message);
}

// ---------------------------------------------------------------------------------------------
// End to end with the real `yard run --host` (the runner binary called as `yard`, as on a host),
// a fake ssh that only runs the remote command, and a fake CLI. The pty is what sshd would make.
// ---------------------------------------------------------------------------------------------

struct HostTerminal {
    child: std::process::Child,
    master: i32,
    output: Arc<Mutex<Vec<u8>>>,
}

impl HostTerminal {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.output.lock().unwrap()).into_owned()
    }
}

impl Drop for HostTerminal {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("terminal showed: {}", self.text());
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        // SAFETY: closing the master this struct opened.
        unsafe { libc::close(self.master) };
    }
}

/// Starts `program args` with a new pty as its controlling terminal.
fn on_a_pty(program: &Path, args: &[String], env: &[(&str, String)]) -> HostTerminal {
    use std::os::fd::FromRawFd;
    use std::os::unix::process::CommandExt;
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
    // SAFETY: duplicates of a descriptor we own, wrapped once each.
    let dup =
        |fd| unsafe { std::process::Stdio::from(std::os::fd::OwnedFd::from_raw_fd(libc::dup(fd))) };
    let mut cmd = std::process::Command::new(program);
    cmd.args(args).env_clear();
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(dup(slave)).stdout(dup(slave)).stderr(dup(slave));
    // SAFETY: only async-signal-safe calls.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let child = cmd.spawn().unwrap();
    // SAFETY: the parent does not need the slave.
    unsafe { libc::close(slave) };
    let output = Arc::new(Mutex::new(Vec::new()));
    let sink = output.clone();
    // SAFETY: duplicate of the master for the reader thread, which closes it.
    let reader = unsafe { libc::dup(master) };
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            // SAFETY: valid buffer.
            let n = unsafe { libc::read(reader, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                break;
            }
            sink.lock().unwrap().extend_from_slice(&buf[..n as usize]);
        }
        // SAFETY: closing our duplicate.
        unsafe { libc::close(reader) };
    });
    HostTerminal {
        child,
        master,
        output,
    }
}

struct HostKit {
    tools: tempfile::TempDir,
}

impl HostKit {
    fn new() -> Self {
        let tools = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(
            env!("CARGO_BIN_EXE_switchyard-runner"),
            tools.path().join("yard"),
        )
        .unwrap();
        // The remote command is what follows the target; options before `--` are ssh's own.
        let ssh = tools.path().join("ssh");
        std::fs::write(
            &ssh,
            "#!/bin/sh\nwhile [ \"$1\" != \"--\" ]; do shift; done\nshift\nshift\nexec \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { tools }
    }

    fn cli(&self, name: &str, body: &str) -> String {
        let p = self.tools.path().join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.display().to_string()
    }

    /// What the local `yard run` would start for a host session: ssh, then `yard run --host`.
    fn host_terminal(&self, runner_dir: &Path, session: &str) -> HostTerminal {
        let args = [
            "-tt".to_string(),
            "--".into(),
            "user@box".into(),
            self.tools.path().join("yard").display().to_string(),
            "run".into(),
            "--host".into(),
            session.into(),
        ];
        on_a_pty(
            &self.tools.path().join("ssh"),
            &args,
            &[
                ("PATH", "/usr/bin:/bin".into()),
                ("HOME", self.tools.path().display().to_string()),
                ("TERM", "xterm".into()),
                ("SWITCHYARD_RUNNER_DIR", runner_dir.display().to_string()),
            ],
        )
    }
}

async fn wait_for(what: &str, cond: impl FnMut() -> bool) {
    wait_for_showing(what, "", cond).await
}

async fn wait_for_showing(what: &str, shown: &str, mut cond: impl FnMut() -> bool) {
    for _ in 0..200 {
        if cond() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what} {shown}");
}

#[tokio::test]
async fn the_real_yard_run_host_runs_the_cli_and_reports_through_the_runner() {
    let f = start_runner_with(|c| {
        fast()(c);
    });
    let kit = HostKit::new();
    let link = linked(&f, CORE_A).await;
    let out = kit.tools.path().join("cli-saw");
    let cli = kit.cli(
        "fake-claude",
        &format!("printf '%s' \"$API_TOKEN\" > '{}'\nexit 3", out.display()),
    );
    let mut launch = launch_json("r1", 1, "e2e-secret-token");
    launch["argv"] = json!([cli]);
    offer_with(&link, "s1", launch, 1).await.unwrap();

    let term = kit.host_terminal(f.dir.path(), "s1");
    wait_for("the exit report", || !seen(&f, "runs.exited").is_empty()).await;
    let started = seen(&f, "runs.started");
    let exited = seen(&f, "runs.exited");
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(started[0]["pid"].as_u64().unwrap() > 1);
    assert_eq!(
        (
            exited[0]["session_id"].as_str(),
            exited[0]["exit_code"].as_i64()
        ),
        (Some("s1"), Some(3))
    );
    assert_eq!(exited[0]["cause"], "exited");
    // The CLI got the environment Core sent; the terminal and the logs never showed it.
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "e2e-secret-token");
    assert!(!term.text().contains("e2e-secret-token"), "{}", term.text());
    // The offer was used up: the same claim again finds nothing.
    let mut again = FakeRun::connect(f.dir.path()).await;
    assert_eq!(
        again.claim("s1").await.unwrap_err().code,
        error_code::CONFLICT
    );
}

#[tokio::test]
async fn the_real_yard_run_host_is_stopped_when_the_link_is_gone_for_good() {
    let f = start_runner_with(|c| {
        fast()(c);
    });
    let kit = HostKit::new();
    let link = linked(&f, CORE_A).await;
    let cli = kit.cli("fake-codex", "exec sleep 60");
    let mut launch = launch_json("r1", 1, "x");
    launch["argv"] = json!([cli]);
    offer_with(&link, "s1", launch, 1).await.unwrap();
    let mut term = kit.host_terminal(f.dir.path(), "s1");
    wait_for("the start report", || !seen(&f, "runs.started").is_empty()).await;

    drop(link); // the link goes; the Runner waits 0.6 s (60 s in production) and stops the run
    let started = std::time::Instant::now();
    loop {
        if term.child.try_wait().unwrap().is_some() {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "yard run was not stopped: {}",
            term.text()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        started.elapsed() >= Duration::from_millis(400),
        "not before the time"
    );
    let _back = linked(&f, CORE_A).await;
    wait_for("the exit report", || !seen(&f, "runs.exited").is_empty()).await;
    assert_eq!(seen(&f, "runs.exited")[0]["cause"], "connection");
}

/// The claim of another session's launch by a process an agent started: here the "agent" is the
/// real `yard run --host s2` started by the fake CLI of session s1, so it is a real grandchild of
/// the registered run's CLI.
#[tokio::test]
async fn a_real_grandchild_of_a_run_cli_cannot_claim_a_launch() {
    let f = start_runner_with(|c| {
        fast()(c);
    });
    let kit = HostKit::new();
    let link = linked(&f, CORE_A).await;
    let result = kit.tools.path().join("grandchild-result");
    let cli = kit.cli(
        "fake-claude",
        &format!(
            "SWITCHYARD_RUNNER_DIR='{}' '{}' run --host s2\necho \"code=$?\" > '{}'\nexit 0",
            f.dir.path().display(),
            kit.tools.path().join("yard").display(),
            result.display()
        ),
    );
    let mut first = launch_json("r1", 1, "x");
    first["argv"] = json!([cli]);
    offer_with(&link, "s1", first, 1).await.unwrap();
    offer(&link, "s2", "r2", 1).await.unwrap();

    let term = kit.host_terminal(f.dir.path(), "s1");
    wait_for("the CLI to have tried", || result.exists()).await;
    let outcome = std::fs::read_to_string(&result).unwrap();
    assert_ne!(
        outcome.trim(),
        "code=0",
        "the grandchild must not get a launch"
    );
    assert!(
        term.text().contains("agent cannot start or adopt"),
        "{}",
        term.text()
    );
    // The launch of s2 was not taken: its rightful claimer still gets it.
    let mut legit = FakeRun::connect(f.dir.path()).await;
    wait_for("s1 to be reported ended", || {
        !seen(&f, "runs.exited").is_empty()
    })
    .await;
    assert_eq!(legit.claim("s2").await.unwrap()["run_id"], "r2");
}

/// The CLI works before its start is reported: what it starts in between is an agent too.
#[tokio::test]
async fn what_a_run_starts_before_its_start_report_cannot_claim_a_launch() {
    let f = start_runner_with(|c| c.timings = patient());
    let kit = HostKit::new();
    let link = linked(&f, CORE_A).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    offer(&link, "s2", "r2", 1).await.unwrap();
    // This process is the `yard run` of s1 and has not said which process its CLI is.
    let mut run = FakeRun::connect(f.dir.path()).await;
    run.claim("s1").await.unwrap();
    let mut below = kit.host_terminal(f.dir.path(), "s2");
    assert_ne!(exit_code(&mut below).await, Some(0));
    let said = below.text();
    assert!(said.contains("agent cannot start or adopt"), "{said}");
    // The `yard run` itself is no agent.
    let mut own = FakeRun::connect(f.dir.path()).await;
    assert_eq!(own.claim("s2").await.unwrap()["run_id"], "r2");
}

/// Also after a Runner restart, for a run that is held until Core confirms it.
#[tokio::test]
async fn what_a_run_that_is_only_held_starts_cannot_claim() {
    use std::os::unix::process::CommandExt;
    let mut runner = Restartable::start(patient());
    runner.crash().await;
    runner.start_again();
    let kit = HostKit::new();
    let mut run = FakeRun::connect(runner.f.dir.path()).await;
    // A CLI that is not above the caller, so that only the `yard run` can tell.
    let mut cli = std::process::Command::new("/bin/sleep")
        .arg("60")
        .process_group(0)
        .spawn()
        .unwrap();
    run.call(
        "runs.adopt",
        json!({"session_id": "s1", "run_id": "r1", "generation": 1, "pid": cli.id(),
               "pgid": cli.id(), "process_start_time": 1_000_000}),
    )
    .await
    .unwrap();
    let mut below = kit.host_terminal(runner.f.dir.path(), "s2");
    assert_ne!(exit_code(&mut below).await, Some(0));
    let said = below.text();
    cli.kill().unwrap();
    cli.wait().unwrap();
    assert!(said.contains("agent cannot start or adopt"), "{said}");
}

/// And before it is held: the new Runner knows it from its first moment.
#[tokio::test]
async fn what_a_run_starts_cannot_claim_right_after_a_runner_restart() {
    let mut runner = Restartable::start(patient());
    let kit = HostKit::new();
    let link = linked(&runner.f, CORE_A).await;
    offer(&link, "s1", "r1", 1).await.unwrap();
    let mut run = FakeRun::connect(runner.f.dir.path()).await;
    run.claim("s1").await.unwrap();
    drop(link);
    runner.crash().await;
    runner.start_again();
    let link = linked(&runner.f, CORE_A).await;
    offer(&link, "s2", "r2", 1).await.unwrap();
    // The `yard run` of s1 (this process) has not come back yet.
    let mut below = kit.host_terminal(runner.f.dir.path(), "s2");
    assert_ne!(exit_code(&mut below).await, Some(0));
    let said = below.text();
    assert!(said.contains("agent cannot start or adopt"), "{said}");
    let mut own = FakeRun::connect(runner.f.dir.path()).await;
    assert_eq!(own.claim("s2").await.unwrap()["run_id"], "r2");
}

/// A Runner that can be ended like its process, with every connection it holds.
struct Restartable {
    f: Fixture,
    runtime: Option<tokio::runtime::Runtime>,
    timings: RunTimings,
}

impl Restartable {
    fn start(timings: RunTimings) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("sr")
            .tempdir_in("/tmp")
            .unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut runner = Restartable {
            f: Fixture {
                dir,
                stop: watch::channel(false).0,
                core: Arc::new(FakeCore {
                    seen: Mutex::new(vec![]),
                    adopt_answer: Mutex::new(None),
                    log: Arc::new(Mutex::new(vec![])),
                }),
            },
            runtime: None,
            timings,
        };
        runner.start_again();
        runner
    }

    fn start_again(&mut self) {
        let mut config = RunnerConfig::in_dir(self.f.dir.path());
        config.check_marker = false;
        config.timings = self.timings.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (stop, stopped) = watch::channel(false);
        {
            let _inside = runtime.enter();
            let runner = Runner::bind(config, Arc::new(EchoExecutor)).unwrap();
            runtime.spawn(runner.run(stopped));
        }
        self.f.stop = stop;
        self.runtime = Some(runtime);
    }

    async fn crash(&mut self) {
        self.runtime.take().unwrap().shutdown_background();
        let run = self.f.dir.path().join("run.sock");
        let control = self.f.dir.path().join("control.sock");
        wait_for("the Runner to be gone", || {
            !run.exists() && !control.exists()
        })
        .await;
    }
}

impl Drop for Restartable {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}

fn patient() -> RunTimings {
    RunTimings {
        offer_ttl: Duration::from_secs(20),
        ..RunTimings::default()
    }
}

/// Offers `cli` as the agent of s1 and starts the real `yard run --host` for it.
async fn agent_on_host(f: &Fixture, kit: &HostKit, link: &LinkHandle, cli: String) -> HostTerminal {
    let mut launch = launch_json("r1", 1, "x");
    launch["argv"] = json!([cli]);
    offer_with(link, "s1", launch, 1).await.unwrap();
    let term = kit.host_terminal(f.dir.path(), "s1");
    wait_for("the start report", || !seen(f, "runs.started").is_empty()).await;
    term
}

fn cli_pid(f: &Fixture) -> i32 {
    seen(f, "runs.started")[0]["pid"].as_i64().unwrap() as i32
}

/// It can still do something. One that has ended stays on the list until its parent collects it,
/// and signal 0 finds it there; on Linux its command line is empty then.
fn alive(pid: i32) -> bool {
    #[cfg(target_os = "linux")]
    if std::fs::read(format!("/proc/{pid}/cmdline")).is_ok_and(|c| c.is_empty()) {
        return false;
    }
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// What ssh passes on to the `yard run` at the other end.
async fn exit_code(term: &mut HostTerminal) -> Option<i32> {
    for _ in 0..400 {
        if let Some(status) = term.child.try_wait().unwrap() {
            return status.code();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("yard run --host did not end: {}", term.text());
}

#[tokio::test]
async fn an_agent_the_runner_stopped_ends_like_a_lost_connection() {
    // How the CLI takes the stop does not matter, also when it ends cleanly.
    for body in [
        "exec sleep 60",
        "trap 'exit 0' TERM\nwhile :; do sleep 0.05; done",
    ] {
        let f = start_runner_with(|c| {
            fast()(c);
        });
        let kit = HostKit::new();
        let link = linked(&f, CORE_A).await;
        let mut term = agent_on_host(&f, &kit, &link, kit.cli("fake-codex", body)).await;
        drop(link);
        assert_eq!(exit_code(&mut term).await, Some(255), "{body}");
    }
}

#[tokio::test]
async fn an_agent_that_ended_by_itself_never_looks_like_a_lost_connection() {
    for (own, passed_on) in [(0, 0), (143, 143), (255, 1)] {
        let f = start_runner_with(|c| c.timings = patient());
        let kit = HostKit::new();
        let link = linked(&f, CORE_A).await;
        let cli = kit.cli("fake-codex", &format!("sleep 0.3\nexit {own}"));
        let mut term = agent_on_host(&f, &kit, &link, cli).await;
        assert_eq!(exit_code(&mut term).await, Some(passed_on), "{own}");
        wait_for("the exit report", || !seen(&f, "runs.exited").is_empty()).await;
        let exited = &seen(&f, "runs.exited")[0];
        assert_eq!(exited["cause"], "exited");
        assert_eq!(exited["exit_code"], own, "Core hears the real one");
    }
}

#[tokio::test]
async fn a_launch_that_cannot_be_claimed_now_is_not_the_end_of_the_agent() {
    let f = start_runner_with(|c| c.timings = patient());
    let kit = HostKit::new();
    // The link is down, then it is up and the offer has run out.
    let mut term = kit.host_terminal(f.dir.path(), "s1");
    assert_eq!(exit_code(&mut term).await, Some(255), "{}", term.text());
    let _link = linked(&f, CORE_A).await;
    let mut term = kit.host_terminal(f.dir.path(), "s1");
    assert_eq!(exit_code(&mut term).await, Some(255), "{}", term.text());
}

#[tokio::test]
async fn a_runner_restart_does_not_stop_the_agent() {
    let mut runner = Restartable::start(patient());
    let kit = HostKit::new();
    let link = linked(&runner.f, CORE_A).await;
    let mut term = agent_on_host(
        &runner.f,
        &kit,
        &link,
        kit.cli("fake-codex", "exec sleep 60"),
    )
    .await;
    drop(link);
    runner.crash().await;
    runner.start_again();
    // `yard run --host` finds the new Runner long before Core does.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(term.child.try_wait().unwrap().is_none(), "{}", term.text());

    let link = linked(&runner.f, CORE_A).await;
    wait_for("Core to be asked about the run", || {
        !seen(&runner.f, "runs.adopt").is_empty()
    })
    .await;
    let adopt = &seen(&runner.f, "runs.adopt")[0];
    assert_eq!(adopt["run_id"], "r1");
    assert_eq!(adopt["pid"], seen(&runner.f, "runs.started")[0]["pid"]);
    // Its socket is back at the same path, or every hook would be refused from now on.
    assert!(runner.f.dir.path().join("agents/s1.sock").exists());
    assert!(term.child.try_wait().unwrap().is_none(), "{}", term.text());
    // The Runner holds the run again: a newer launch stops it first.
    offer(&link, "s1", "r2", 2).await.unwrap();
    let mut next = FakeRun::connect(runner.f.dir.path()).await;
    assert_eq!(next.claim("s1").await.unwrap()["run_id"], "r2");
    assert_eq!(exit_code(&mut term).await, Some(255));
}

#[tokio::test]
async fn after_a_runner_restart_an_agent_core_does_not_want_is_stopped() {
    let mut runner = Restartable::start(patient());
    let kit = HostKit::new();
    let link = linked(&runner.f, CORE_A).await;
    let cli = kit.cli("fake-codex", "exec sleep 60");
    let mut term = agent_on_host(&runner.f, &kit, &link, cli).await;
    drop(link);
    runner.crash().await;
    runner.start_again();
    tokio::time::sleep(Duration::from_secs(3)).await;
    *runner.f.core.adopt_answer.lock().unwrap() =
        Some(rpc_error(error_code::CONFLICT, "unknown run"));
    let _link = linked(&runner.f, CORE_A).await;
    assert_eq!(exit_code(&mut term).await, Some(255));
}

#[tokio::test]
async fn after_a_runner_restart_an_agent_is_stopped_when_core_stays_away() {
    let mut runner = Restartable::start(RunTimings {
        link_loss_stop: Duration::from_secs(4),
        ..patient()
    });
    let kit = HostKit::new();
    let link = linked(&runner.f, CORE_A).await;
    let cli = kit.cli("fake-codex", "exec sleep 60");
    let mut term = agent_on_host(&runner.f, &kit, &link, cli).await;
    drop(link);
    runner.crash().await;
    runner.start_again();
    let since = std::time::Instant::now();
    assert_eq!(exit_code(&mut term).await, Some(255));
    assert!(since.elapsed() > Duration::from_secs(3), "not at once");
    assert!(!alive(cli_pid(&runner.f)), "the CLI itself is gone");
}

#[tokio::test]
async fn after_an_update_an_agent_is_stopped_when_core_is_too_old_for_the_runner() {
    let mut runner = Restartable::start(RunTimings {
        link_loss_stop: Duration::from_secs(4),
        ..patient()
    });
    let kit = HostKit::new();
    let link = linked(&runner.f, CORE_A).await;
    let cli = kit.cli("fake-codex", "exec sleep 60");
    let mut term = agent_on_host(&runner.f, &kit, &link, cli).await;
    drop(link);
    runner.crash().await;
    runner.start_again();
    // That Core tries again and again and is refused each time: nobody can tell the agent's hooks
    // anything, so it must not go on for good.
    let mut ended = None;
    for _ in 0..60 {
        let core = try_raw_core(runner.f.dir.path(), CORE_A, 1).await;
        assert!(core.is_err());
        ended = term.child.try_wait().unwrap();
        if ended.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(ended.and_then(|s| s.code()), Some(255), "{}", term.text());
    assert!(!alive(cli_pid(&runner.f)));
}

/// Only on Linux: there the Runner knows what a dead `yard run --host` left behind by its mark.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_agent_of_a_killed_yard_run_is_gone_before_its_successor_is_handed_out() {
    let f = start_runner_with(|c| {
        c.timings = patient();
        let agents = c.control_socket.parent().unwrap().join("agents");
        // As it is once an agent's socket was opened. Without it nothing is known to be an agent's.
        std::fs::create_dir(&agents).unwrap();
        c.sweeper = Arc::new(switchyard_runner::runs::MarkerSweeper::new(agents));
    });
    let kit = HostKit::new();
    let link = linked(&f, CORE_A).await;
    // The sweep takes nothing for a session that has no real id.
    let id = "5d0f8c3e-1b2a-4c4d-8e6f-7a8b9c0d1e2f";
    let mut launch = launch_json("r1", 1, "x");
    // It ignores the hangup of its terminal and, on Linux, the signal for the death of its parent.
    let stubborn = kit.cli("fake-codex", "trap '' HUP TERM\nexec sleep 60");
    launch["argv"] = json!([stubborn]);
    launch["env"]["SWITCHYARD_SESSION_ID"] = json!(id);
    launch["env"]["SWITCHYARD_SOCKET"] = json!(f.dir.path().join("agents/s1.sock"));
    offer_with(&link, id, launch, 1).await.unwrap();
    let mut term = kit.host_terminal(f.dir.path(), id);
    wait_for("the start report", || !seen(&f, "runs.started").is_empty()).await;
    let old = cli_pid(&f);
    assert!(alive(old));
    term.child.kill().unwrap();
    term.child.wait().unwrap();
    assert!(alive(old), "nothing ended it with its parent");
    offer(&link, id, "r2", 2).await.unwrap();
    let mut next = FakeRun::connect(f.dir.path()).await;
    assert_eq!(next.claim(id).await.unwrap()["run_id"], "r2");
    let state = std::fs::read_to_string(format!("/proc/{old}/stat"));
    assert!(!alive(old), "{state:?}");
}

/// On Linux a sandbox lets an agent connect to every socket it can see. The name of the socket and
/// of the session say nothing about who asks.
#[tokio::test]
async fn an_agent_on_a_host_cannot_speak_for_another_one() {
    use switchyard_runner::agents::AgentSockets;
    let dir = tempfile::Builder::new()
        .prefix("sr")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut config = RunnerConfig::in_dir(dir.path());
    config.check_marker = false;
    config.timings = patient();
    let (uid, limit) = (config.expected_uid, config.upstream_timeout);
    let sockets = AgentSockets::new(dir.path().to_path_buf(), uid, limit);
    let own = sockets.open("s1").unwrap();
    let shared = config.agent_socket.clone();
    let runner = Runner::bind_with(config, Arc::new(EchoExecutor), sockets).unwrap();
    let (stop, stopped) = watch::channel(false);
    tokio::spawn(runner.run(stopped));
    let f = Fixture {
        dir,
        stop,
        core: Arc::new(FakeCore {
            seen: Mutex::new(vec![]),
            adopt_answer: Mutex::new(None),
            log: Arc::new(Mutex::new(vec![])),
        }),
    };
    let kit = HostKit::new();
    let link = linked(&f, CORE_A).await;
    let script = kit.tools.path().join("ask.py");
    std::fs::write(
        &script,
        r#"
import socket, sys
for path in sys.argv[1:]:
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(10)
    s.connect(path)
    s.sendall(b'{"jsonrpc":"2.0","id":1,"method":"hook.check","params":{"session_id":"s1"}}\n')
    print(s.makefile().readline().strip(), flush=True)
"#,
    )
    .unwrap();
    let mut answers = Vec::new();
    let mut terminals = Vec::new();
    for session in ["s1", "s2"] {
        let said = kit.tools.path().join(session);
        let mut launch = launch_json(session, 1, "x");
        launch["argv"] = json!([kit.cli(
            &format!("cli-{session}"),
            &format!(
                "python3 '{}' '{}' '{}' > '{3}.tmp' 2>&1\nmv '{3}.tmp' '{3}'\nexec sleep 60",
                script.display(),
                own.display(),
                shared.display(),
                said.display(),
            ),
        )]);
        offer_with(&link, session, launch, 1).await.unwrap();
        terminals.push(kit.host_terminal(f.dir.path(), session));
        wait_for("the CLI to have asked", || said.exists()).await;
        answers.push(std::fs::read_to_string(&said).unwrap());
    }
    assert_eq!(answers[0].matches("\"allow\"").count(), 2, "{answers:?}");
    let denied = error_code::POLICY_DENIED.to_string();
    assert_eq!(answers[1].matches(&denied).count(), 2, "{answers:?}");
    assert_eq!(
        seen(&f, "hook.check").len(),
        2,
        "nothing of it reaches Core"
    );
}
