//! Runner transport tested locally: real daemon, real sockets, and a fake `ssh` script that
//! runs the real `switchyard-runner bridge` as the "remote command".

use async_trait::async_trait;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{error_code, RpcError};
use switchyard_runner::link::{supervise, LinkHandle, LinkStatus, LinkTimings};
use switchyard_runner::peer::{rpc_error, Handler, Peer};
use switchyard_runner::server::{Executor, Runner, RunnerConfig};
use switchyard_runner::ssh::{Connector, SshConnector, SshOptions, UnixConnector};
use tokio::net::UnixStream;
use tokio::sync::watch;

const T: Duration = Duration::from_secs(5);

struct FakeCore {
    seen: Mutex<Vec<(String, Value)>>,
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
    let dir = tempfile::Builder::new()
        .prefix("sr")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let runner = Runner::bind(RunnerConfig::in_dir(dir.path()), Arc::new(EchoExecutor)).unwrap();
    let (stop, rx) = watch::channel(false);
    tokio::spawn(runner.run(rx));
    Fixture {
        dir,
        stop,
        core: Arc::new(FakeCore {
            seen: Mutex::new(vec![]),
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
            json!({"op": "tmux_new", "args": {"n": 1}}),
            T,
        )
        .await
        .unwrap();
    assert_eq!(out, json!({"op": "tmux_new", "args": {"n": 1}}));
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
    let mut link = link_to(
        &f,
        Arc::new(UnixConnector {
            path: f.dir.path().join("control.sock"),
        }),
    );
    connected(&mut link).await;
    // A second controller replaces the first, which drops the first link.
    let _usurper = UnixStream::connect(f.dir.path().join("control.sock"))
        .await
        .unwrap();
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
    let connector = SshConnector::new("pavel@build-box", &options).unwrap();
    let mut link = link_to(&f, Arc::new(connector));
    connected(&mut link).await;
    let out = link
        .call("runner.exec", json!({"op": "x"}), T)
        .await
        .unwrap();
    assert_eq!(out["op"], "x");
    let logged = std::fs::read_to_string(tools.path().join("argv.log")).unwrap();
    assert!(logged.contains("StrictHostKeyChecking=yes"));
    assert!(logged.contains("pavel@build-box"));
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
    let config = RunnerConfig::in_dir(dir.path());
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
