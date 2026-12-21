//! One agent socket per session on a remote host.
//!
//! A session's socket answers only for that session: a call that names another session id is
//! refused here, before it travels up the link, so an agent on the host cannot ask for another
//! agent's credentials or answer its hooks. Core still checks every call independently.

use crate::peer::{rpc_error, Handler, Peer};
use crate::secure_socket::{bind_secure, peer_uid_matches, SocketGuard};
use crate::AGENT_METHODS;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_proto::{error_code, RpcError};
use tokio::task::JoinHandle;

/// The current Core link, shared by the control socket and every agent socket.
pub type Controller = Arc<Mutex<Option<Peer>>>;

struct Open {
    task: JoinHandle<()>,
    _guard: SocketGuard,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct AgentSockets {
    dir: PathBuf,
    uid: u32,
    timeout: Duration,
    controller: Controller,
    open: Mutex<HashMap<String, Open>>,
}

impl AgentSockets {
    pub fn new(dir: PathBuf, uid: u32, timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            dir,
            uid,
            timeout,
            controller: Arc::new(Mutex::new(None)),
            open: Mutex::new(HashMap::new()),
        })
    }

    pub(crate) fn controller(&self) -> Controller {
        self.controller.clone()
    }

    /// `<dir>/agents/<first 16 alphanumerics of the id>.sock`: short enough for `sun_path`.
    pub fn path_for(&self, session_id: &str) -> PathBuf {
        let short: String = session_id
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(16)
            .collect();
        self.dir.join("agents").join(format!("{short}.sock"))
    }

    /// Opens (or reopens) the session's socket and returns its path. Must run inside the runtime.
    pub fn open(&self, session_id: &str) -> std::io::Result<PathBuf> {
        if session_id.is_empty() || session_id.len() > 256 {
            return Err(std::io::Error::other("bad session id"));
        }
        let path = self.path_for(session_id);
        let mut open = self.open.lock().unwrap();
        open.remove(session_id);
        let (listener, guard) =
            bind_secure(&path).map_err(|e| std::io::Error::other(e.to_string()))?;
        let handler: Arc<dyn Handler> = Arc::new(SessionHandler {
            session_id: session_id.to_string(),
            controller: self.controller.clone(),
            timeout: self.timeout,
        });
        let uid = self.uid;
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                if !peer_uid_matches(&stream, uid) {
                    continue;
                }
                let (r, w) = stream.into_split();
                let peer = Peer::start(r, w, handler.clone(), None);
                tokio::spawn(async move {
                    peer.closed().await;
                });
            }
        });
        open.insert(
            session_id.to_string(),
            Open {
                task,
                _guard: guard,
            },
        );
        Ok(path)
    }

    pub fn close(&self, session_id: &str) {
        self.open.lock().unwrap().remove(session_id);
    }
}

struct SessionHandler {
    session_id: String,
    controller: Controller,
    timeout: Duration,
}

#[async_trait]
impl Handler for SessionHandler {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        if !AGENT_METHODS.contains(&method) {
            return Err(rpc_error(
                error_code::POLICY_DENIED,
                format!("{method} is not available on a remote host"),
            ));
        }
        if params.get("session_id").and_then(Value::as_str) != Some(self.session_id.as_str()) {
            return Err(rpc_error(
                error_code::NOT_FOUND,
                "this socket belongs to another session",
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
