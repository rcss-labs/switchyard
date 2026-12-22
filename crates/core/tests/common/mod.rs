#![allow(dead_code)]
pub mod direct;
#[path = "../../src/engine/machine/docker/fake.rs"]
pub mod docker_fake;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::api::{Api, Scope};
use switchyard_core::bus::EventBus;
use switchyard_core::call::Call;
use switchyard_core::dispatch::Conn;
use switchyard_core::server::{Server, ServerConfig, ShutdownHandle};
use switchyard_proto::RpcError;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// Records every call it receives and answers a few methods.
#[derive(Default)]
pub struct FakeApi {
    pub calls: Mutex<Vec<(Scope, String)>>,
    pub hosts: Mutex<HashMap<String, String>>,
}

#[async_trait]
impl Api for FakeApi {
    async fn call(&self, scope: &Scope, call: Call) -> Result<Value, RpcError> {
        self.calls
            .lock()
            .unwrap()
            .push((scope.clone(), call.method().into()));
        match call {
            Call::SessionsList => Ok(json!([])),
            Call::HookCheck(_) => {
                Ok(json!({"mode": "allow", "capability": "workspace_files", "reason": "ok"}))
            }
            Call::SessionsGet(p) if p.id == "slow" => {
                tokio::time::sleep(Duration::from_millis(400)).await;
                Ok(json!({"slow": true}))
            }
            Call::SessionsGet(p) => Ok(json!({"id": p.id})),
            Call::PoliciesDelete(_) => Ok(json!({})),
            other => Err(RpcError {
                code: switchyard_proto::error_code::INTERNAL,
                message: format!("fake: {}", other.method()),
            }),
        }
    }
    async fn session_host(&self, id: &str) -> Option<String> {
        self.hosts.lock().unwrap().get(id).cloned()
    }
    async fn is_agent(&self, _conn: &Conn) -> bool {
        false
    }
    async fn speaks_for(&self, _conn: &Conn, _session_id: &str) -> bool {
        false
    }
}

pub struct Harness {
    pub dir: tempfile::TempDir,
    pub socket: PathBuf,
    pub api: Arc<FakeApi>,
    pub bus: EventBus,
    pub stop: ShutdownHandle,
    pub task: tokio::task::JoinHandle<()>,
}

pub fn private_tempdir() -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix("sc")
        .tempdir_in("/tmp")
        .unwrap();
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    dir
}

pub fn start() -> Harness {
    start_with(|_| {})
}

pub fn start_with(tweak: impl FnOnce(&mut ServerConfig)) -> Harness {
    let dir = private_tempdir();
    let socket = dir.path().join("core.sock");
    let api = Arc::new(FakeApi::default());
    let bus = EventBus::new();
    let mut config = ServerConfig::new(socket.clone());
    tweak(&mut config);
    let server = Server::bind(config, api.clone(), bus.clone()).unwrap();
    let stop = server.shutdown_handle();
    let task = tokio::spawn(server.run());
    Harness {
        dir,
        socket,
        api,
        bus,
        stop,
        task,
    }
}

/// How long a test waits for something that has to happen. A wait ends as soon as it did, so a long
/// limit costs a fast machine nothing, and a slow one (GitHub's Intel Macs) needs it.
pub const PATIENCE: Duration = Duration::from_secs(40);

/// Not a test: stands between a test and an agent's socket, as a process of that agent (its mark
/// is in a readable environment; macOS hides the one of its own programs).
#[test]
#[ignore = "started by Client::connect_as"]
fn relay() {
    let (Ok(from), Ok(to)) = (std::env::var("RELAY_FROM"), std::env::var("RELAY_TO")) else {
        return;
    };
    let mut test = std::os::unix::net::UnixStream::connect(from).unwrap();
    let mut core = std::os::unix::net::UnixStream::connect(to).unwrap();
    let (mut up, mut down) = (test.try_clone().unwrap(), core.try_clone().unwrap());
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut down, &mut up);
        std::process::exit(0);
    });
    let _ = std::io::copy(&mut test, &mut core);
    std::process::exit(0);
}

pub struct Client {
    reader: BufReader<tokio::net::unix::OwnedReadHalf>,
    writer: tokio::net::unix::OwnedWriteHalf,
    partial: Vec<u8>,
    /// Ends when the connection does.
    relay: Option<std::process::Child>,
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Some(mut relay) = self.relay.take() {
            let _ = relay.kill();
            let _ = relay.wait();
        }
    }
}

impl Client {
    /// Connects through a process that carries the mark of `session`.
    pub async fn connect_as(session: &str, path: &std::path::Path) -> Client {
        let dir = private_tempdir();
        let own = dir.path().join("relay.sock");
        let listener = tokio::net::UnixListener::bind(&own).unwrap();
        let relay = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "common::relay"])
            .env("SWITCHYARD_SESSION_ID", session)
            .env("RELAY_FROM", &own)
            .env("RELAY_TO", path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let (stream, _) = tokio::time::timeout(PATIENCE, listener.accept())
            .await
            .expect("the relay did not start")
            .unwrap();
        let mut client = Self::on(stream);
        client.relay = Some(relay);
        client
    }
    pub async fn connect(path: &std::path::Path) -> Client {
        Self::on(UnixStream::connect(path).await.unwrap())
    }
    fn on(stream: UnixStream) -> Client {
        let (r, w) = stream.into_split();
        Client {
            reader: BufReader::new(r),
            writer: w,
            partial: Vec::new(),
            relay: None,
        }
    }
    pub async fn send_raw(&mut self, line: &str) {
        self.writer.write_all(line.as_bytes()).await.unwrap();
        self.writer.write_all(b"\n").await.unwrap();
    }
    /// Writes bytes and a newline, ignoring a peer that closes while we are still writing.
    pub async fn send_raw_lossy(&mut self, line: &str) {
        let _ = self.writer.write_all(line.as_bytes()).await;
        let _ = self.writer.write_all(b"\n").await;
    }
    pub async fn send(&mut self, id: u64, method: &str, params: Value) {
        let line =
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string();
        self.send_raw(&line).await;
    }
    pub async fn recv(&mut self) -> Option<Value> {
        let mut line = String::new();
        let n = tokio::time::timeout(PATIENCE, self.reader.read_line(&mut line))
            .await
            .expect("timed out waiting for a line")
            .unwrap_or(0);
        (n > 0).then(|| serde_json::from_str(&line).unwrap())
    }
    /// Waits for the next line however long it takes; safe to cancel.
    pub async fn recv_forever(&mut self) -> Option<Value> {
        let n = self.reader.read_until(b'\n', &mut self.partial).await;
        match n {
            Ok(0) | Err(_) => None,
            Ok(_) => serde_json::from_slice(&std::mem::take(&mut self.partial)).ok(),
        }
    }
    pub async fn call(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(id, method, params).await;
        loop {
            let v = self.recv().await.expect("connection closed");
            if v.get("id") == Some(&json!(id)) {
                return v;
            }
        }
    }
}

/// One running container called "web" in a fake Docker, and what Core asks about it.
pub fn one_container(d: &docker_fake::FakeDocker) {
    use docker_fake::Answer;
    let id = "ab".repeat(32);
    let list = json!([{"Id": id, "Names": ["/web"], "Image": "web:1", "State": "running",
        "Status": "Up 1 minute", "Labels": {}, "Ports": [], "Mounts": [],
        "Command": "sh -c SECRETCMD"}]);
    d.route("/containers/json", Answer::json(&list.to_string()));
    d.route(
        &format!("/containers/{id}/json"),
        Answer::json(
            &json!({"State": {"StartedAt": "2026-03-04T10:00:00Z"}, "RestartCount": 0,
                    "HostConfig": {"Memory": 0},
                    "Config": {"Env": ["TOKEN=SUPERSECRET"], "Cmd": ["SECRETCMD"]}})
            .to_string(),
        ),
    );
    d.route(
        &format!("/containers/{id}/stats"),
        Answer::json(
            &json!({"cpu_stats": {"cpu_usage": {"total_usage": 1}, "system_cpu_usage": 10, "online_cpus": 2},
                    "memory_stats": {"usage": 5000, "stats": {"inactive_file": 1000}}})
            .to_string(),
        ),
    );
    d.route(
        "/version",
        Answer::json(r#"{"Version":"29.0.0","Platform":{"Name":"Docker Engine - Community"}}"#),
    );
    d.route("/info", Answer::json(r#"{"NCPU":2}"#));
    d.route(
        "/system/df",
        Answer::json(r#"{"LayersSize":1000,"Volumes":[]}"#),
    );
}

pub fn docker_config(
    d: &docker_fake::FakeDocker,
    linger: Duration,
    idle_every: Duration,
) -> switchyard_core::config::DockerConfig {
    use switchyard_core::config::{DockerConfig, DockerSocketChoice};
    DockerConfig {
        socket: DockerSocketChoice::Only(d.socket.clone()),
        rhythm: Duration::from_millis(150),
        linger,
        idle_every,
    }
}
