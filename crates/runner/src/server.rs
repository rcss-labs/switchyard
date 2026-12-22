//! The Runner daemon: a control socket for Core (reached through `bridge` over SSH) and an
//! agent socket for `yard` on this host. It stores nothing; it executes operations for Core
//! and relays a fixed set of calls from local agents up the current Core link.

use crate::peer::{rpc_error, Handler, Peer};
use crate::secure_socket::{bind_secure, current_uid, peer_uid_matches, BindError, SocketGuard};
use crate::{AGENT_METHODS, LINK_PROTOCOL};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use switchyard_proto::{error_code, RpcError};
use tokio::net::UnixListener;
use tokio::sync::watch;

/// Executes workspace operations on behalf of Core (`runner.exec`). Phase two maps `op` onto the
/// workspace crate (worktrees, scratch, tmux); see docs/remote.md for the op names.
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
    pub version: String,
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
            version: env!("CARGO_PKG_VERSION").into(),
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

use crate::agents::{AgentSockets, Controller};

struct ControlHandler {
    executor: Arc<dyn Executor>,
    version: String,
}

#[async_trait]
impl Handler for ControlHandler {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        match method {
            "runner.hello" => {
                Ok(json!({"runner_version": self.version, "protocol": LINK_PROTOCOL}))
            }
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
            other => Err(rpc_error(
                error_code::METHOD_NOT_FOUND,
                format!("unknown method {other}"),
            )),
        }
    }
}

struct AgentHandler {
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
        let peer = self.controller.lock().unwrap().clone();
        match peer {
            Some(peer) if !peer.is_closed() => peer.call(method, params, self.timeout).await,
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
    _guards: (SocketGuard, SocketGuard),
    controller: Controller,
    _sockets: Arc<AgentSockets>,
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
        Ok(Runner {
            agent,
            control,
            _guards: (g1, g2),
            controller: sockets.controller(),
            _sockets: sockets,
            executor,
            config,
        })
    }

    /// Serves until `shutdown` turns true.
    pub async fn run(self, mut shutdown: watch::Receiver<bool>) {
        let control_handler: Arc<dyn Handler> = Arc::new(ControlHandler {
            executor: self.executor.clone(),
            version: self.config.version.clone(),
        });
        let agent_handler: Arc<dyn Handler> = Arc::new(AgentHandler {
            controller: self.controller.clone(),
            timeout: self.config.upstream_timeout,
        });
        let uid = self.config.expected_uid;
        loop {
            tokio::select! {
                _ = shutdown.changed() => break,
                accepted = self.control.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    if !peer_uid_matches(&stream, uid) { continue }
                    let Some(stream) = authenticate(stream, &self.config.auth).await else { continue };
                    let (r, w) = stream.into_split();
                    // The newest authenticated controller wins: after a network drop the old
                    // connection can look alive for minutes, and Core must be able to reconnect at
                    // once. Only a connection that proved it is Core gets this far, so no other
                    // process of this user can displace a live link.
                    let peer = Peer::start(r, w, control_handler.clone(), None);
                    *self.controller.lock().unwrap() = Some(peer);
                }
                accepted = self.agent.accept() => {
                    let Ok((stream, _)) = accepted else { continue };
                    if !peer_uid_matches(&stream, uid) { continue }
                    let (r, w) = stream.into_split();
                    let peer = Peer::start(r, w, agent_handler.clone(), None);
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
