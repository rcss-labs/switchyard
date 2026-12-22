//! The Runner daemon: a control socket for Core (reached through `bridge` over SSH) and an
//! agent socket for `yard` on this host. It stores nothing; it executes operations for Core
//! and relays a fixed set of calls from local agents up the current Core link.

use crate::peer::{rpc_error, Handler, Peer, WeakPeer};
use crate::programs::ProgramFinder;
use crate::runs::{Hub, NoSweeper, RunTimings, Sweeper};
use crate::secure_socket::{
    bind_secure, current_uid, peer_pid, peer_uid_matches, BindError, SocketGuard,
};
use crate::AGENT_METHODS;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use switchyard_proto::{error_code, RpcError};
use tokio::net::UnixListener;
use tokio::sync::watch;

/// Executes workspace operations on behalf of Core (`runner.exec`). Phase two maps `op` onto the
/// workspace crate (worktrees, scratch); see docs/remote.md for the op names.
#[async_trait]
pub trait Executor: Send + Sync + 'static {
    async fn execute(&self, op: &str, args: Value) -> Result<Value, RpcError>;
}

pub struct NotIntegrated;

#[async_trait]
impl Executor for NotIntegrated {
    async fn execute(&self, op: &str, _args: Value) -> Result<Value, RpcError> {
        Err(rpc_error(
            error_code::INTERNAL,
            format!("not integrated: runner op {op}"),
        ))
    }
}

/// Who may use the control socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkAuth {
    /// Any process of this user (tests only).
    Open,
    /// Only a connection that presents the key whose SHA-256 this is.
    KeyHash(String),
    /// No key is installed: nobody may. `yard host add` installs one.
    Refuse,
}

pub struct RunnerConfig {
    pub auth: LinkAuth,
    pub agent_socket: PathBuf,
    pub control_socket: PathBuf,
    /// Where `yard run --host` claims its launch.
    pub run_socket: PathBuf,
    pub timings: RunTimings,
    pub sweeper: Arc<dyn Sweeper>,
    /// Looks up the agent programs a launch names.
    pub programs: Option<Arc<ProgramFinder>>,
    /// Refuse `run.sock` callers that carry `SWITCHYARD_SESSION_ID`. Off only in tests that
    /// run inside an agent.
    pub check_marker: bool,
    pub version: String,
    /// Why agents that an earlier version ran in tmux may still work here. Told to Core, which
    /// then does not start their sessions by itself.
    pub old_agents: Option<String>,
    /// How long a relayed agent call may wait for Core.
    pub upstream_timeout: Duration,
    pub expected_uid: u32,
}

impl RunnerConfig {
    pub fn in_dir(dir: &std::path::Path) -> Self {
        Self {
            auth: LinkAuth::Open,
            agent_socket: dir.join("agent.sock"),
            control_socket: dir.join("control.sock"),
            run_socket: dir.join("run.sock"),
            timings: RunTimings::default(),
            sweeper: Arc::new(NoSweeper),
            programs: None,
            check_marker: true,
            version: env!("CARGO_PKG_VERSION").into(),
            old_agents: None,
            upstream_timeout: Duration::from_secs(30),
            expected_uid: current_uid(),
        }
    }
}

/// `$SWITCHYARD_RUNNER_DIR`, else `$XDG_RUNTIME_DIR/switchyard-runner`, else
/// `~/.local/state/switchyard-runner`.
pub fn default_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SWITCHYARD_RUNNER_DIR") {
        return dir.into();
    }
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(dir).join("switchyard-runner");
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/tmp".into());
    home.join(".local/state/switchyard-runner")
}

use crate::agents::{answer_limit, refuse_strangers, AgentSockets, Controller};

/// One control connection. Nothing is served before `runner.hello` has made it the Core of this
/// host.
struct ControlConn {
    hub: Arc<Hub>,
    conn: u64,
    me: WeakPeer,
    executor: Arc<dyn Executor>,
    version: String,
    old_agents: Option<String>,
}

#[async_trait]
impl Handler for ControlConn {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        if method == "runner.hello" {
            let protocol = self.hub.hello(self.conn, self.me.upgrade(), &params)?;
            let mut answer = json!({"runner_version": self.version, "protocol": protocol});
            if let Some(why) = &self.old_agents {
                answer["old_agents"] = json!(why);
            }
            return Ok(answer);
        }
        if !self.hub.controller_calls(self.conn) {
            return Err(rpc_error(
                error_code::POLICY_DENIED,
                "say runner.hello first, and only the Core of this host may call",
            ));
        }
        match method {
            "runner.ping" => Ok(json!({})),
            "runner.exec" => {
                let op = params
                    .get("op")
                    .and_then(Value::as_str)
                    .ok_or_else(|| rpc_error(error_code::INVALID_PARAMS, "op is required"))?
                    .to_owned();
                let args = params.get("args").cloned().unwrap_or(Value::Null);
                self.executor.execute(&op, args).await
            }
            "offer_launch" => self.hub.offer(self.conn, params).await,
            other => Err(rpc_error(
                error_code::METHOD_NOT_FOUND,
                format!("unknown method {other}"),
            )),
        }
    }
}

/// One connection on `run.sock`: a `yard run --host`.
struct RunConn {
    hub: Arc<Hub>,
    conn: u64,
    me: WeakPeer,
    peer_pid: Option<u32>,
}

#[async_trait]
impl Handler for RunConn {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        use switchyard_proto::method;
        match method {
            method::RUNS_CLAIM => {
                let launch = self
                    .hub
                    .claim(self.conn, self.me.clone(), self.peer_pid, params)
                    .await?;
                // The only place a launch leaves the Runner: the answer on this 0600 socket.
                serde_json::to_value(launch)
                    .map_err(|_| rpc_error(error_code::INTERNAL, "launch could not be encoded"))
            }
            method::RUNS_STARTED => self.hub.started(self.conn, params).await,
            method::RUNS_EXITED => self.hub.exited(self.conn, params).await,
            method::RUNS_ADOPT => {
                self.hub
                    .adopt(self.conn, self.me.clone(), self.peer_pid, params)
                    .await
            }
            other => Err(rpc_error(
                error_code::POLICY_DENIED,
                format!("{other} is not served on run.sock"),
            )),
        }
    }
}

/// What to do with a connection that has had its grace period.
enum Keep {
    /// Nothing was asked of it: close it.
    Drop,
    /// Hold it until it closes.
    Hold,
    /// Someone else holds it now (the control link); only watch.
    Release,
}

/// Holds a new connection for `grace`, then keeps, releases or drops it, and tells `on_close`
/// when it ended. A connection nobody holds is closed, which is how a replaced link goes away.
fn supervise_conn(
    peer: Peer,
    grace: Duration,
    keep: impl Fn() -> Keep + Send + 'static,
    on_close: impl FnOnce() + Send + 'static,
) {
    let mut closed = peer.closed_watch();
    tokio::spawn(async move {
        async fn until_closed(rx: &mut watch::Receiver<bool>) {
            loop {
                if *rx.borrow() || rx.changed().await.is_err() {
                    return;
                }
            }
        }
        tokio::select! {
            _ = until_closed(&mut closed) => { on_close(); return; }
            _ = tokio::time::sleep(grace) => {}
        }
        match keep() {
            Keep::Drop => drop(peer),
            Keep::Hold => {
                until_closed(&mut closed).await;
                drop(peer);
            }
            Keep::Release => {
                drop(peer);
                until_closed(&mut closed).await;
            }
        }
        on_close();
    });
}

/// One connection on `agent.sock`, which answers for every session of this host.
struct AgentHandler {
    sockets: Arc<AgentSockets>,
    peer_pid: Option<u32>,
    controller: Controller,
    timeout: Duration,
}

#[async_trait]
impl Handler for AgentHandler {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        if !AGENT_METHODS.contains(&method) {
            return Err(rpc_error(
                error_code::POLICY_DENIED,
                format!("{method} is not available on a remote host"),
            ));
        }
        let session = params.get("session_id").and_then(Value::as_str);
        refuse_strangers(
            &self.sockets.hub(),
            self.peer_pid,
            session.unwrap_or_default(),
        )
        .await?;
        let peer = self.controller.lock().unwrap().clone();
        match peer {
            Some(peer) if !peer.is_closed() => {
                let limit = answer_limit(method, &params, self.timeout);
                peer.call(method, params, limit).await
            }
            _ => Err(rpc_error(
                error_code::INTERNAL,
                "Core is unreachable from this host",
            )),
        }
    }
}

pub struct Runner {
    agent: UnixListener,
    control: UnixListener,
    run: UnixListener,
    hub: Arc<Hub>,
    _guards: (SocketGuard, SocketGuard, SocketGuard),
    controller: Controller,
    sockets: Arc<AgentSockets>,
    executor: Arc<dyn Executor>,
    config: RunnerConfig,
}

impl Runner {
    pub fn bind(config: RunnerConfig, executor: Arc<dyn Executor>) -> Result<Runner, BindError> {
        let dir = config
            .control_socket
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        let sockets = AgentSockets::new(dir, config.expected_uid, config.upstream_timeout);
        Self::bind_with(config, executor, sockets)
    }

    /// Like `bind`, with the per-session sockets also given to the executor (so Core can open
    /// and close them through operations).
    pub fn bind_with(
        config: RunnerConfig,
        executor: Arc<dyn Executor>,
        sockets: Arc<AgentSockets>,
    ) -> Result<Runner, BindError> {
        let (control, g1) = bind_secure(&config.control_socket)?;
        let (agent, g2) = bind_secure(&config.agent_socket)?;
        let (run, g3) = bind_secure(&config.run_socket)?;
        let hub = Hub::new(
            sockets.clone(),
            config.sweeper.clone(),
            config.programs.clone(),
            config.timings.clone(),
            config.check_marker,
        );
        Ok(Runner {
            agent,
            control,
            run,
            hub,
            _guards: (g1, g2, g3),
            controller: sockets.controller(),
            sockets,
            executor,
            config,
        })
    }

    /// Serves until `shutdown` turns true.
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        let uid = self.config.expected_uid;
        let hub = self.hub.clone();
        hub.start();
        // Not served until hello: a control connection that never says it is dropped.
        let hello_grace = Duration::from_secs(10);
        let run_grace = Duration::from_secs(30);
        loop {
            tokio::select! {
                _ = shutdown.changed() => break,
                accepted = self.control.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    if !peer_uid_matches(&stream, uid) { continue }
                    let Some(stream) = authenticate(stream, &self.config.auth).await else { continue };
                    let (r, w) = stream.into_split();
                    let conn = hub.new_conn();
                    let (executor, version, conn_hub) =
                        (self.executor.clone(), self.config.version.clone(), hub.clone());
                    let old_agents = self.config.old_agents.clone();
                    // The newest Core with the same identity wins: after a network drop the old
                    // connection can look alive for minutes, and Core must be able to reconnect
                    // at once. A different Core is refused while this one is alive (see Hub).
                    let peer = Peer::start_cyclic(r, w, move |me| {
                        Arc::new(ControlConn { hub: conn_hub, conn, me, executor, version, old_agents })
                    }, None);
                    let (keep_hub, close_hub) = (hub.clone(), hub.clone());
                    supervise_conn(
                        peer,
                        hello_grace,
                        move || if keep_hub.is_controller(conn) { Keep::Release } else { Keep::Drop },
                        move || close_hub.connection_closed(conn),
                    );
                }
                accepted = self.run.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    if !peer_uid_matches(&stream, uid) { continue }
                    let peer_pid = peer_pid(&stream);
                    let (r, w) = stream.into_split();
                    let conn = hub.new_conn();
                    let conn_hub = hub.clone();
                    let peer = Peer::start_cyclic(r, w, move |me| {
                        Arc::new(RunConn { hub: conn_hub, conn, me, peer_pid })
                    }, None);
                    let (keep_hub, close_hub) = (hub.clone(), hub.clone());
                    supervise_conn(
                        peer,
                        run_grace,
                        move || if keep_hub.holds_run(conn) { Keep::Hold } else { Keep::Drop },
                        move || close_hub.connection_closed(conn),
                    );
                }
                accepted = self.agent.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    if !peer_uid_matches(&stream, uid) { continue }
                    let handler = Arc::new(AgentHandler {
                        sockets: self.sockets.clone(),
                        peer_pid: peer_pid(&stream),
                        controller: self.controller.clone(),
                        timeout: self.config.upstream_timeout,
                    });
                    let (r, w) = stream.into_split();
                    let peer = Peer::start(r, w, handler, None);
                    tokio::spawn(async move {
                        peer.closed().await;
                    });
                }
            }
        }
        self.controller.lock().unwrap().take();
    }
}

/// Reads the `AUTH <key>` line the bridge sends first and checks it. The key is read one byte at
/// a time so nothing after the line is consumed, and never logged.
async fn authenticate(
    mut stream: tokio::net::UnixStream,
    auth: &LinkAuth,
) -> Option<tokio::net::UnixStream> {
    use tokio::io::AsyncReadExt;
    let hash = match auth {
        LinkAuth::Open => return Some(stream),
        LinkAuth::Refuse => {
            tracing::warn!("control connection refused: no link key is installed on this host");
            return None;
        }
        LinkAuth::KeyHash(hash) => hash,
    };
    let read = async {
        let mut line = Vec::new();
        let mut byte = [0u8; 1];
        while line.len() < 128 {
            stream.read_exact(&mut byte).await.ok()?;
            if byte[0] == b'\n' {
                return String::from_utf8(line).ok();
            }
            line.push(byte[0]);
        }
        None
    };
    let line = tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .ok()??;
    let key = line.strip_prefix("AUTH ")?;
    if crate::linkkey::matches(key, hash) {
        Some(stream)
    } else {
        tracing::warn!("control connection refused: wrong link key");
        None
    }
}
