//! The Runner daemon: a control socket for Core (reached through `bridge` over SSH) and an
//! agent socket for `yard` on this host. It stores nothing; it executes operations for Core
//! and relays the calls of local agents up the current Core link.

use crate::caller;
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
use std::sync::{Arc, Mutex};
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
    pub version: String,
    /// Why agents that an earlier version ran in tmux may still work here. Told to Core, which
    /// then does not start their sessions by itself.
    pub old_agents: Option<String>,
    /// How long a relayed agent call may wait for Core.
    pub upstream_timeout: Duration,
    /// How long the writing of a history waits for the agent's run to end.
    pub history_wait: Duration,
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
            version: env!("CARGO_PKG_VERSION").into(),
            old_agents: None,
            upstream_timeout: Duration::from_secs(30),
            history_wait: Duration::from_secs(15),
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

/// The current Core link, shared by the control socket and the agent socket.
pub type Controller = Arc<Mutex<Option<Peer>>>;

/// One control connection. Nothing is served before `runner.hello` has made it the Core of this
/// host.
struct ControlConn {
    hub: Arc<Hub>,
    conn: u64,
    me: WeakPeer,
    executor: Arc<dyn Executor>,
    version: String,
    old_agents: Option<String>,
    history_wait: Duration,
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
                error_code::CONFLICT,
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
                // A conversation is read for another engine only once its own is gone.
                if op == "write_handover" {
                    let session = args.get("session_id").and_then(Value::as_str);
                    if let Some(session) = session {
                        if !self.hub.gone_within(session, self.history_wait).await {
                            return Err(rpc_error(
                                error_code::CONFLICT,
                                "The agent's earlier program still runs on this computer.",
                            ));
                        }
                    }
                }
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
}

#[async_trait]
impl Handler for RunConn {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        use switchyard_proto::method;
        match method {
            method::RUNS_CLAIM => {
                let launch = self.hub.claim(self.conn, self.me.clone(), params).await?;
                // The only place a launch leaves the Runner: the answer on this 0600 socket.
                serde_json::to_value(launch)
                    .map_err(|_| rpc_error(error_code::INTERNAL, "launch could not be encoded"))
            }
            method::RUNS_STARTED => self.hub.started(self.conn, params).await,
            method::RUNS_EXITED => self.hub.exited(self.conn, params).await,
            method::RUNS_ADOPT => self.hub.adopt(self.conn, self.me.clone(), params).await,
            other => Err(rpc_error(
                error_code::METHOD_NOT_FOUND,
                format!("unknown method {other}"),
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
    controller: Controller,
    timeout: Duration,
    /// The process at the other end of this connection, when the system named it.
    asker: Option<u32>,
    hub: Arc<Hub>,
}

impl AgentHandler {
    /// Core cannot tell the callers of this host apart, so the run of the session is checked
    /// here: a waiting or closing `hook.answer` comes only from that run or a process below it.
    /// A session with no known run is not checked, as before.
    fn may_answer(&self, params: &Value) -> bool {
        run_may_answer(self.session_run(params), self.asker)
    }

    /// The run pid of the session named in `params`, when the hub knows it.
    fn session_run(&self, params: &Value) -> Option<u32> {
        params
            .get("session_id")
            .and_then(Value::as_str)
            .and_then(|session| self.hub.run_pid(session))
    }
}

/// Whether the caller `asker` may answer for a session whose run is `run`. A caller with no pid
/// is not the run and is refused; a session with no known run is not checked.
fn run_may_answer(run: Option<u32>, asker: Option<u32>) -> bool {
    let Some(run) = run else { return true };
    asker.is_some_and(|pid| switchyard_proto::process::at_or_below(pid, run))
}

/// Whether `params` is a `hook.event` that says the agent is blind or sees again.
fn is_run_notice(method: &str, params: &Value) -> bool {
    method == "hook.event"
        && params.get("event").and_then(Value::as_str) == Some("Notification")
        && matches!(
            params["payload"]["notification_type"].as_str(),
            Some("blind" | "seeing")
        )
}

/// Whether the caller `asker` may say that the session of `run` is blind or sees. Only the run
/// itself counts: a process below it does not. A session with no known run is not checked.
fn run_may_say_seeing(run: Option<u32>, asker: Option<u32>) -> bool {
    match run {
        None => true,
        Some(run) => asker == Some(run),
    }
}

#[async_trait]
impl Handler for AgentHandler {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        if !AGENT_METHODS.contains(&method) {
            return Err(rpc_error(
                error_code::METHOD_NOT_FOUND,
                format!("unknown method {method}"),
            ));
        }
        if !(params.is_object() || params.is_null()) {
            return Err(rpc_error(
                error_code::INVALID_PARAMS,
                "The parameters must be an object, given by name.",
            ));
        }
        if is_run_notice(method, &params)
            && !run_may_say_seeing(self.session_run(&params), self.asker)
        {
            let session = params
                .get("session_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            tracing::warn!(
                session,
                pid = ?self.asker,
                "blind or seeing refused: caller is not the session's run"
            );
            return Ok(json!({}));
        }
        if method == "hook.answer" && !self.may_answer(&params) {
            let session = params
                .get("session_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            tracing::warn!(
                session,
                pid = ?self.asker,
                "answer refused: caller is not the session's run"
            );
            return Err(rpc_error(
                error_code::CALLER_REFUSED,
                "Only the agent's own run can wait for this answer.",
            ));
        }
        let peer = self.controller.lock().unwrap().clone();
        match peer {
            // A call that is not waited for here is not waited for at Core either.
            Some(peer) if !peer.is_closed() => tokio::select! {
                answer = peer.call(method, params, self.timeout) => answer,
                () = caller::gone() => Err(rpc_error(error_code::INTERNAL, "the caller is gone")),
            },
            _ => Err(rpc_error(
                error_code::INTERNAL,
                if method.starts_with("plan.") {
                    "not connected, try again"
                } else {
                    "Core is unreachable from this host"
                },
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
    executor: Arc<dyn Executor>,
    config: RunnerConfig,
}

impl Runner {
    pub fn bind(config: RunnerConfig, executor: Arc<dyn Executor>) -> Result<Runner, BindError> {
        let (control, g1) = bind_secure(&config.control_socket)?;
        let (agent, g2) = bind_secure(&config.agent_socket)?;
        let (run, g3) = bind_secure(&config.run_socket)?;
        let controller = Controller::default();
        let hub = Hub::new(
            controller.clone(),
            config.sweeper.clone(),
            config.programs.clone(),
            config.timings.clone(),
        );
        Ok(Runner {
            agent,
            control,
            run,
            hub,
            _guards: (g1, g2, g3),
            controller,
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
                    let history_wait = self.config.history_wait;
                    // The newest Core with the same identity wins: after a network drop the old
                    // connection can look alive for minutes, and Core must be able to reconnect
                    // at once. A different Core is refused while this one is alive (see Hub).
                    let peer = Peer::start_cyclic(r, w, move |me| {
                        Arc::new(ControlConn { hub: conn_hub, conn, me, executor, version, old_agents, history_wait })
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
                    let pid = peer_pid(&stream);
                    let (r, w) = stream.into_split();
                    let conn = hub.new_conn();
                    hub.conn_started_by(conn, pid);
                    let conn_hub = hub.clone();
                    let peer = Peer::start_cyclic(r, w, move |me| {
                        Arc::new(RunConn { hub: conn_hub, conn, me })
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
                        controller: self.controller.clone(),
                        timeout: self.config.upstream_timeout,
                        asker: peer_pid(&stream),
                        hub: hub.clone(),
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

#[cfg(test)]
mod tests {
    use super::run_may_answer;

    #[test]
    fn a_caller_without_a_pid_is_refused_for_a_session_with_a_known_run() {
        assert!(!run_may_answer(Some(100), None));
    }

    #[test]
    fn the_run_itself_may_answer() {
        let own = std::process::id();
        assert!(run_may_answer(Some(own), Some(own)));
    }

    #[test]
    fn a_session_without_a_known_run_is_not_checked() {
        assert!(run_may_answer(None, None));
    }
}
